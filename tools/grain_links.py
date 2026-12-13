"""Directional, multi-distance evidence for R3. Only raw intensities and the R3 output enter inference."""
from copy import deepcopy

import numpy as np
import torch
from torch import nn
from torch.nn import functional as F

POLICY = "r3-multiscale-links/v1"
STEPS = (1, 3, 6, 12)
CHANNELS = len(STEPS) * 2
HALO = 96


def block(inputs, outputs):
    return nn.Sequential(nn.Conv2d(inputs, outputs, 3, padding=1, bias=False),
                         nn.BatchNorm2d(outputs), nn.SiLU(),
                         nn.Conv2d(outputs, outputs, 3, padding=1, bias=False),
                         nn.BatchNorm2d(outputs), nn.SiLU())


class GrainLinks(nn.Module):
    """Two directions per distance. A high value means different grain IDs."""
    def __init__(self):
        super().__init__()
        self.first = block(10, 24)
        self.second = block(24, 48)
        self.third = block(48, 72)
        self.fourth = block(72, 96)
        self.mid = block(96, 96)
        self.up3 = block(72 + 96, 72)
        self.up2 = block(72 + 48, 48)
        self.up1 = block(48 + 24, 32)
        self.final = nn.Sequential(nn.Conv2d(32, 32, 3, padding=1), nn.SiLU(), nn.Conv2d(32, CHANNELS, 1))

    def forward(self, gray):
        x = (gray - 127.5) / 32
        padded = F.pad(x, (1, 1, 1, 1), mode="replicate")
        offsets = torch.cat((padded[:, :, 1:-1, 2:], padded[:, :, 2:, 1:-1],
                             padded[:, :, 1:-1, :-2], padded[:, :, :-2, 1:-1]), dim=1) - x
        residual = x - F.avg_pool2d(x, 7, stride=1, padding=3, count_include_pad=False)
        z1 = self.first(torch.cat((x, residual, offsets, offsets.abs()), dim=1))
        z2 = self.second(F.max_pool2d(z1, 2))
        z3 = self.third(F.max_pool2d(z2, 2))
        z4 = self.fourth(F.max_pool2d(z3, 2))
        z4 = z4 + self.mid(z4)

        def up(v, prior):
            return torch.cat((F.interpolate(v, scale_factor=2, mode="bilinear", align_corners=False), prior), dim=1)
        z3 = self.up3(up(z4, z3))
        return self.final(self.up1(up(self.up2(up(z3, z2)), z1)))


def link_loss(model, gray, labels, valid, density, weak=None):
    logits = model(gray)
    amount, count = logits.sum() * 0., valid.sum() * 0.
    for level, (step, scale) in enumerate(zip(STEPS, (1., .4, .25, .15), strict=True)):
        for direction, axis in enumerate((-1, -2)):
            width = gray.shape[axis] - step
            if width <= 0:
                continue
            a, b = labels.narrow(axis, 0, width), labels.narrow(axis, step, width)
            # Construct targets after the flips. Reject links crossing even one unreviewed pixel.
            kernel = (1, step+1) if direction == 0 else (step+1, 1)
            gate = 1 - F.max_pool2d(1-valid, kernel, stride=1)
            if step == 1:
                inv = torch.maximum(density.narrow(axis, 0, width), density.narrow(axis, 1, width))
                boost = (.5 * torch.maximum(weak.narrow(axis, 0, width), weak.narrow(axis, 1, width))
                         if weak is not None else 0.)
                gate = gate * (1 + 1.25 * inv.sqrt() + boost)
            channel = 2*level + direction
            score = logits[:, channel:channel+1].narrow(axis, 0, width)
            loss = F.binary_cross_entropy_with_logits(score, (a != b).float(), reduction="none")
            amount = amount + scale * (loss*gate).sum()
            count = count + scale * gate.sum()
    return amount / count.clamp_min(1)


class LinkAverage:
    """Smooth the trainable link head and its batch statistics. Never average over validation data."""
    def __init__(self, model):
        self.model = deepcopy(model).eval().requires_grad_(False)
        self.updates = 0

    @torch.no_grad()
    def add(self, current):
        self.updates += 1
        # Skip the cold-start bias for short runs. Update less often on long runs.
        if self.updates > 4 and self.updates % 4:
            return
        weight = 1. if self.updates == 1 else (.5 if self.updates <= 100 else .04)
        for average, param in zip(self.model.state_dict().values(), current.state_dict().values(), strict=True):
            if average.is_floating_point():
                average.lerp_(param, weight)
            else:
                average.copy_(param)


def _native_scores(model, gray, tile):
    h, w = gray.shape
    # Match the pooling grid at tile boundaries. Both padded sides are cropped on return.
    padded = np.pad(gray, ((0, -h % 8), (0, -w % 8)), mode="edge")
    device = next(model.parameters()).device
    out = np.empty((CHANNELS, h, w), dtype=np.float32)
    for y in range(0, h, tile):
        for x in range(0, w, tile):
            y0, x0 = max(y-HALO, 0), max(x-HALO, 0)
            y1, x1 = min(h, y+tile), min(w, x+tile)
            part = padded[y0:y1+HALO, x0:x1+HALO].copy()
            data = torch.from_numpy(part).to(device, dtype=torch.float32)[None, None]
            score = model(data).sigmoid()[0, :, y-y0:y1-y0, x-x0:x1-x0]
            out[:, y:y1, x:x1] = score.cpu().numpy()
    return out


def _align_flips(prediction, dy, dx):
    # Flipping a directed edge swaps its two endpoints. Move its origin back by its span.
    oriented = prediction[:, ::dy, ::dx]
    for i, d in enumerate(STEPS):
        if dx < 0:
            oriented[2*i, :, :-d] = oriented[2*i, :, d:].copy()
        if dy < 0:
            oriented[2*i+1, :-d, :] = oriented[2*i+1, d:, :].copy()
        # No such edge exists beyond the right or lower border.
        oriented[2*i, :, -d:] = 0
        oriented[2*i+1, -d:, :] = 0
    return oriented


@torch.inference_mode()
def link_scores(model, gray, tile=512):
    if gray.dtype != np.uint8 or gray.ndim != 2 or not gray.size or tile <= 0 or tile % 8:
        raise ValueError("원본 8비트 영상과 8의 배수인 타일 크기가 필요합니다.")
    result = np.zeros((CHANNELS, *gray.shape), np.float32)
    model.eval()
    with torch.backends.cudnn.flags(benchmark=False, deterministic=True, enabled=True,
                                    allow_tf32=torch.backends.cudnn.allow_tf32):
        for dy, dx in ((1, 1), (1, -1), (-1, 1), (-1, -1)):
            out = _native_scores(model, gray[::dy, ::dx], tile)
            result += _align_flips(out, dy, dx) * .25
    if not np.isfinite(result).all():
        raise ValueError("화소 간 경계 확률을 계산할 수 없습니다.")
    return result


def supported_interfaces(base, scores, adjacent):
    """Keep a well-supported shared border intact even where a single link has low confidence."""
    pairs, evidence = [], []
    for axis, (a, b, _) in enumerate(adjacent):
        u, v = base[a], base[b]
        shared = (u != v) & (u > 0) & (v > 0)
        # Sorted IDs, including both directions of a curved interface.
        low = np.minimum(u[shared], v[shared]).astype(np.uint64)
        high = np.maximum(u[shared], v[shared]).astype(np.uint64)
        pairs.append((low << 32) | high)
        evidence.append(scores[axis][a][shared])
    _, index, counts = np.unique(np.concatenate(pairs), return_inverse=True, return_counts=True)
    total = np.bincount(index, weights=np.concatenate(evidence))
    keep = (total >= .25 * counts)[index]
    return keep[:len(pairs[0])], keep[len(pairs[0]):]


def _cores(base, scores, *, core=.10, singleton=.56):
    """Put crossing costs between pixel centres. Do not cut across a background pixel."""
    from scipy import ndimage
    from skimage.segmentation import watershed

    roi = base > 0
    h, w = base.shape
    surface = np.full((h*2-1, w*2-1), np.inf, np.float32)
    surface[::2, ::2][roi] = 0
    adjacent = ((np.s_[:, :-1], np.s_[:, 1:], np.s_[::2, 1::2]),
                (np.s_[:-1, :], np.s_[1:, :], np.s_[1::2, ::2]))
    # Align three-pixel evidence to the central bond. Never wrap across image borders.
    near = scores[:2]
    wide = near.copy()
    np.copyto(wide[0, :, 1:-2], scores[2, :, :-3], where=roi[:, :-3] & roi[:, 3:])
    np.copyto(wide[1, 1:-2, :], scores[3, :-3, :], where=roi[:-3, :] & roi[3:, :])
    supported = supported_interfaces(base, near, adjacent)
    for axis, (a, b, mid) in enumerate(adjacent):
        valid = roi[a] & roi[b]
        cut = near[axis][a]
        prior = base[a] != base[b]
        confidence = np.minimum(1., cut/.02)
        shared = valid & prior
        confidence[shared] = np.where(supported[axis], 1., confidence[shared])
        cost = cut + .15 * (wide[axis][a]-cut) + .14 * prior * confidence
        surface[mid][valid] = cost[valid]
    markers, count = ndimage.label(surface < core)
    centres = markers[::2, ::2]
    areas = np.bincount(centres.ravel(), minlength=count+1)
    boundary = np.zeros(count+1)
    length = np.zeros(count+1)
    for axis, (a, b, mid) in enumerate(adjacent):
        valid = roi[a] & roi[b]
        shared = valid & (centres[a] != centres[b])
        values = near[axis][a][shared]
        for side in (a, b):
            ids = centres[side][shared]
            length += np.bincount(ids, minlength=count+1)
            boundary += np.bincount(ids, weights=values, minlength=count+1)
        # Flood at native resolution. Wider evidence should not move a sharp boundary.
        cost = near[axis][a] + .04 * (base[a] != base[b])
        surface[mid][valid] = cost[valid]
    # A tiny isolated island without an observable perimeter carries no merge evidence.
    keep = (areas >= 6) | ((areas >= 2) & (length > 0)) | (boundary >= singleton * np.maximum(1., length))
    keep[0] = False
    if not keep.any():
        return np.zeros_like(base, dtype=np.int32)
    markers[~keep[markers]] = 0
    labels = watershed(surface, markers, mask=np.isfinite(surface))[::2, ::2].copy()
    present = labels > 0
    labels[present] = 1 + np.unique(labels[present], return_inverse=True)[1]
    return labels


def _contacts(cores, base, scores):
    """Count evidence by unordered pair, direction-independent. Storage scales with observed pairs."""
    from scipy.ndimage import minimum_filter1d

    n = int(cores.max()) + 1
    # Only level zero (touching cores) will be allowed to initiate a merge.
    # Longer spans cast votes, including votes against a bridge between distinct grains.
    pairs = []
    counts, probabilities, prior_votes = [], [], []
    for j, step in enumerate(STEPS):
        keys, values, priors = [], [], []
        for axis, (a, b) in enumerate(((np.s_[:, :-step], np.s_[:, step:]),
                                       (np.s_[:-step, :], np.s_[step:, :]))):
            left, right = cores[a], cores[b]
            active = (left != right) & (left > 0) & (right > 0)
            if step > 1 and active.any():
                span = minimum_filter1d(cores > 0, size=step+1, axis=1-axis, origin=-((step+1)//2))
                active &= span[a]
            u, v = left[active], right[active]
            keys.append(np.minimum(u, v).astype(np.int64)*n + np.maximum(u, v))
            values.append(scores[2*j+axis][a][active])
            if j == 0:
                priors.append((base[a][active] != base[b][active]))
        key, indexes, num = np.unique(np.concatenate(keys), return_inverse=True, return_counts=True)
        pairs.append(key)
        counts.append(num)
        probabilities.append(np.bincount(indexes, weights=np.concatenate(values)))
        if j == 0:
            prior_votes = np.bincount(indexes, weights=np.concatenate(priors))
            if len(key) == 0:
                return None
    indexes = np.union1d(pairs[0], np.concatenate(pairs[1:]))
    columns = np.zeros((2*len(STEPS)+1, len(indexes)))
    for j, key in enumerate(pairs):
        location = np.searchsorted(indexes, key)
        columns[j, location] = counts[j]
        columns[len(STEPS)+j, location] = probabilities[j]
        if j == 0:
            columns[-1, location] = prior_votes
    return (*np.divmod(indexes, n), columns)


def _mutual_pairs(a, b, cost, n):
    """Mutual lowest-cost neighbours only. An exact tie never causes a chain of simultaneous merges."""
    best = np.full(n, np.inf)
    np.minimum.at(best, a, cost)
    np.minimum.at(best, b, cost)
    eligible = (best[a] == cost) & (best[b] == cost)
    a, b = a[eligible], b[eligible]
    chosen = np.full(n, n, dtype=np.int64)
    np.minimum.at(chosen, a, b)
    np.minimum.at(chosen, b, a)
    both = (chosen[a] == b) & (chosen[b] == a)
    return a[both], b[both]


def _join(cores, contacts):
    """Merge supported touching pairs and recompute every affected interface before continuing."""
    if contacts is None:
        return cores
    area = np.bincount(cores.ravel())
    n = len(area)
    lookup = np.arange(n)
    u, v, columns = contacts
    # Limit propagation through long chains of individually ambiguous boundaries.
    for _ in range(40):
        touching = columns[0] > 0
        if not touching.any():
            break
        a, b = u[touching], v[touching]
        count = columns[:len(STEPS), touching]
        total = columns[len(STEPS):-1, touching]
        probabilities = total / np.maximum(1., count)
        weights = np.array([1., 1., .6, .3])[:, None] * np.minimum(1., count/count[0])
        cost = (weights * probabilities).sum(0) / weights.sum(0)
        cost += .04 * columns[-1, touching]/count[0]
        smaller = np.minimum(area[a], area[b])
        # Stronger evidence is needed to collapse two established grains. Tiny, confident
        # grains can survive even at one pixel. No cutoff expressed in physical nm is assumed.
        cost += .08 * np.maximum(0., np.log(smaller/50.))
        allowed = cost < np.where(smaller < 3, .60, .40)
        if not allowed.any():
            break
        left, right = _mutual_pairs(a[allowed], b[allowed], cost[allowed], n)
        group = np.arange(n)
        group[right] = left
        area = np.bincount(group, weights=area, minlength=n)
        lookup = group[lookup]
        x, y = group[u], group[v]
        active = x != y
        x, y = x[active], y[active]
        pairs, idx = np.unique(np.minimum(x, y)*n + np.maximum(x, y), return_inverse=True)
        u, v = np.divmod(pairs, n)
        columns = np.stack([np.bincount(idx, weights=c[active], minlength=len(pairs)) for c in columns])
    return lookup[cores]


def refine_regions(base, scores):
    if (base.ndim != 2 or not base.size or scores.shape != (CHANNELS, *base.shape) or
            base.dtype.kind not in "iu" or base.min() < 0 or base.max() > np.iinfo(np.uint32).max):
        raise ValueError("결정립 지도와 가로·세로 경계 점수의 크기 및 형식을 확인하세요.")
    if not np.isfinite(scores).all() or scores.min() < 0 or scores.max() > 1:
        raise ValueError("화소 간 경계 확률이 올바르지 않습니다.")
    roi = base > 0
    if not roi.any():
        return np.zeros_like(base, dtype=np.uint32)
    cores = _cores(base, scores)
    labels = _join(cores, _contacts(cores, base, scores))
    # Disconnected regions without a reliable core keep their R3 segmentation.
    missing = (labels == 0) & roi
    if missing.any():
        labels[missing] = int(labels.max()) + 1 + np.unique(base[missing], return_inverse=True)[1]
    labels[roi] = 1 + np.unique(labels[roi], return_inverse=True)[1]
    return labels.astype(np.uint32)


def unsupported_split(base, candidate):
    """Flag a jump in region count without spatial support from the independent R3 edges."""
    from grain_nn import label_boundaries, distances
    old = np.count_nonzero(np.unique(base))
    new = np.count_nonzero(np.unique(candidate))
    if new <= max(12, 3*old):
        return False
    new_edges = label_boundaries(candidate)
    if not new_edges.any():
        return False
    support = np.mean(distances(label_boundaries(base))[new_edges] <= 2)
    return support < .45 or (new > 8*old and support < .65)


def refine(model, base, raw, *, contrast=None, trace=None):
    """Use a starting decoder on unsupported fields. No review mask or label enters this decision."""
    from grain_annotation import texture_level
    from r3_pair import segment
    if trace is None:
        trace = {}
    if model is None or not base.any():
        trace["route"] = "standard"
        return base
    roi = base > 0
    reference = getattr(model, "reference", None)
    if reference is not None:
        level = texture_level(raw, roi)
        trace["texture"] = level
        if not reference.accepts(level):
            trace["route"] = "reference_texture"
            probability = reference.probability(contrast, next(model.parameters()).device)
            return segment(probability, raw, roi)
    labels = refine_regions(base, link_scores(model, raw))
    if reference is not None and unsupported_split(base, labels):
        trace["route"] = "reference_fragmentation"
        probability = reference.probability(contrast, next(model.parameters()).device)
        return segment(probability, raw, roi)
    trace["route"] = "multiscale"
    return labels
