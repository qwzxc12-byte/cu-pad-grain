"""Region adjacency graph of an over-segmentation: shared-boundary pixels, pair features and merging.

Every pair of touching regions is one edge. An edge keeps the 4-neighbour pixel pairs that straddle the shared
boundary (one pixel on each side), the band pixels 3-6 px beside the boundary on each side, and the 2 x 2 pixel
blocks where a third region (or the outside) meets the boundary. Merging two regions concatenates these lists,
so the features of a merged region and its neighbours are recomputed with the same function that computes the
features of the initial basins.

Inference copy of target/grain-r3-384/pair/pairgraph.py (sha256 512a39a6..., the version bound by the Phase 6 lock
and recorded in the fold-0 model). Only the training targets (reviewed pixels, pair labels) are removed; features,
edge bookkeeping and merge order are unchanged.
"""
import math

import numpy as np
from scipy import ndimage

SCORE_QUANTILES = (0.10, 0.25, 0.50, 0.75, 0.90)
SCORE_CUTOFFS = (0.20, 0.35, 0.50, 0.65)
# Band probes: 3-6 px from a boundary pixel in eight directions. A probe joins the band when it lies in the same
# region and at least BAND_CLEAR px from every basin boundary and from the ROI edge.
BAND_OFFSETS = ([(dy * d, dx * d) for dy, dx in ((0, 1), (0, -1), (1, 0), (-1, 0)) for d in (3, 4, 5, 6)]
                + [(dy * k, dx * k) for dy, dx in ((1, 1), (1, -1), (-1, 1), (-1, -1)) for k in (2, 3, 4)])
BAND_CLEAR = 2
MIN_BAND_PX = 3
RUN_GAP = 3        # missing line samples tolerated inside one straight run
RUN_REACH = 256    # how far a straight run is followed beyond the ends of the boundary (px)
PROBE_SIDE = 3     # distance of the side probes that count regions along a straight run (px)

FEATURES = (
    "score_mean", "score_q10", "score_q25", "score_q50", "score_q75", "score_q90",
    "score_above_020", "score_above_035", "score_above_050", "score_above_065",
    "region_gray_diff", "region_std_diff", "region_tex_diff",
    "band_gray_diff", "band_tex_diff", "band_log_welch_t", "band_missing",
    "log_length", "extent_ratio", "straight_rms",
    "log_area_small", "log_area_large", "shared_of_small", "shared_of_large",
    "junction_regions", "touches_outside", "is_loop", "junction_score",
    "stripe_alignment", "stripe_strength", "stripe_aligned_strength",
    "line_run_ratio", "log_line_run", "line_run_regions",
    "field_prob_p95", "field_snr",
)


def edge_key(a, b):
    return (a, b) if a < b else (b, a)


class Edge:
    """Shared boundary of two regions. pix[r][i] and pix[s][i] are the two pixels of boundary pair i."""
    __slots__ = ("pix", "band", "blocks", "summary")

    def __init__(self, pix, band, blocks, summary=None):
        self.pix = pix
        self.band = band
        self.blocks = blocks
        self.summary = summary  # cached boundary-only quantities (RegionGraph._summary)


def combine(first, second, a, b):
    """One edge from two edges between the same regions a and b (after a merge)."""
    return Edge({r: np.concatenate([first.pix[r], second.pix[r]]) for r in (a, b)},
                {r: np.union1d(first.band[r], second.band[r]) for r in (a, b)},
                np.union1d(first.blocks, second.blocks))


def pixel_pairs(labels):
    """4-neighbour pixel pairs with two different non-zero labels: (lo, hi, pixel on lo side, pixel on hi side),
    sorted by (lo, hi)."""
    h, w = labels.shape
    flat = labels.ravel()
    index = np.arange(h * w, dtype=np.int64).reshape(h, w)
    firsts, seconds = [], []
    for one, two in ((index[:, :-1], index[:, 1:]), (index[:-1, :], index[1:, :])):
        a, b = flat[one], flat[two]
        cut = (a != b) & (a > 0) & (b > 0)
        firsts.append(one[cut])
        seconds.append(two[cut])
    p, q = np.concatenate(firsts), np.concatenate(seconds)
    lp, lq = flat[p], flat[q]
    flip = lp > lq
    lo, hi = np.where(flip, lq, lp), np.where(flip, lp, lq)
    side_lo, side_hi = np.where(flip, q, p), np.where(flip, p, q)
    order = np.lexsort((side_lo, hi, lo))
    return lo[order], hi[order], side_lo[order], side_hi[order]


def boundary_clearance(labels):
    """True where a pixel lies at least BAND_CLEAR px from every pixel that touches another label or the outside."""
    padded = np.pad(labels, 1)
    centre = padded[1:-1, 1:-1]
    touching = ((centre != padded[:-2, 1:-1]) | (centre != padded[2:, 1:-1])
                | (centre != padded[1:-1, :-2]) | (centre != padded[1:-1, 2:]))
    return ndimage.distance_transform_edt(~touching) >= BAND_CLEAR


def band_pixels(flat_labels, shape, sides, side_pixels, clear):
    """Unique band pixels per edge side. sides[i] numbers the edge side of side_pixels[i]."""
    h, w = shape
    ys, xs = np.divmod(side_pixels, w)
    own = flat_labels[side_pixels]
    found = []
    for dy, dx in BAND_OFFSETS:
        yy, xx = ys + dy, xs + dx
        ok = (yy >= 0) & (yy < h) & (xx >= 0) & (xx < w)
        candidate = yy[ok] * w + xx[ok]
        good = (flat_labels[candidate] == own[ok]) & clear[candidate]
        found.append(sides[ok][good] * (h * w) + candidate[good])
    keys = np.unique(np.concatenate(found))
    side, pixel = np.divmod(keys, h * w)
    starts = np.searchsorted(side, np.arange(int(sides.max(initial=-1)) + 2))
    return [pixel[starts[i]:starts[i + 1]] for i in range(len(starts) - 1)]


def junction_blocks(labels, keys):
    """2 x 2 blocks (numbered on the 1 px zero-padded map) holding at least three labels, per existing edge."""
    padded = np.pad(labels, 1)
    corners = np.stack([padded[:-1, :-1], padded[:-1, 1:], padded[1:, :-1], padded[1:, 1:]]).reshape(4, -1)
    ordered = np.sort(corners, axis=0)
    distinct = 1 + (np.diff(ordered, axis=0) != 0).sum(axis=0)
    blocks = {}
    for block in np.flatnonzero(distinct >= 3):
        present = sorted({int(v) for v in ordered[:, block] if v > 0})
        for i, a in enumerate(present):
            for b in present[i + 1:]:
                if (a, b) in keys:
                    blocks.setdefault((a, b), []).append(block)
    return blocks


def reach(present):
    """Index where a straight run ends. present[0] is the end of the boundary itself and counts as present."""
    hits = np.flatnonzero(present)
    hits = np.r_[0, hits[hits > 0]]
    gaps = np.diff(hits) - 1
    stop = np.flatnonzero(gaps > RUN_GAP)
    return int(hits[stop[0]] if stop.size else hits[-1])


class RegionGraph:
    """Regions start as the over-segmentation (field region numbers, 0 outside the ROI) and are merged in place."""

    def __init__(self, regions, ctx):
        labels = np.asarray(regions).astype(np.int64)
        if labels.shape != ctx.shape:
            raise ValueError("Regions and field context differ in shape")
        self.shape = h, w = labels.shape
        self.ctx = ctx
        self.labels0 = labels.ravel()
        n = int(labels.max()) + 1
        self.owner = np.arange(n, dtype=np.int64)
        self.members = [[r] for r in range(n)]
        inside = self.labels0 > 0
        own = self.labels0[inside]
        self.area = np.bincount(own, minlength=n).astype(np.float64)
        self.sum_gray = np.bincount(own, weights=ctx.gray[inside], minlength=n)
        self.sum_gray2 = np.bincount(own, weights=ctx.gray[inside] ** 2, minlength=n)
        self.sum_tex = np.bincount(own, weights=ctx.tex[inside], minlength=n)
        self.perimeter = self._perimeters(labels, n)
        self.padded_labels = np.pad(labels, 1).ravel()
        self.padded_prob = np.pad(ctx.prob.reshape(self.shape), 1).ravel()
        lo, hi, side_lo, side_hi = pixel_pairs(labels)
        starts = np.flatnonzero(np.r_[True, (lo[1:] != lo[:-1]) | (hi[1:] != hi[:-1])][:len(lo)])
        ends = np.r_[starts[1:], len(lo)]
        count = len(starts)
        edge_of_pair = np.repeat(np.arange(count), ends - starts)
        sides = np.concatenate([2 * edge_of_pair, 2 * edge_of_pair + 1])
        bands = band_pixels(self.labels0, self.shape, sides, np.concatenate([side_lo, side_hi]),
                            boundary_clearance(labels).ravel())
        bands += [np.zeros(0, np.int64)] * (2 * count - len(bands))
        keys = {(int(lo[s]), int(hi[s])) for s in starts}
        blocks = junction_blocks(labels, keys)
        self.edges = {}
        self.neighbors = [set() for _ in range(n)]
        empty = np.zeros(0, np.int64)
        for i, (s, e) in enumerate(zip(starts, ends)):
            a, b = int(lo[s]), int(hi[s])
            self.edges[(a, b)] = Edge({a: side_lo[s:e], b: side_hi[s:e]}, {a: bands[2 * i], b: bands[2 * i + 1]},
                                      np.asarray(blocks.get((a, b), empty), np.int64))
            self.neighbors[a].add(b)
            self.neighbors[b].add(a)

    def _perimeters(self, labels, n):
        """4-neighbour sides of each region that face another label, the outside or the image edge."""
        padded = np.pad(labels, 1)
        centre = padded[1:-1, 1:-1]
        total = np.zeros(n, np.float64)
        for other in (padded[:-2, 1:-1], padded[2:, 1:-1], padded[1:-1, :-2], padded[1:-1, 2:]):
            cut = (centre != other) & (centre > 0)
            total += np.bincount(centre[cut], minlength=n)
        return total

    # ---- features -----------------------------------------------------------------------------------------
    def _region(self, r):
        n = self.area[r]
        mean = self.sum_gray[r] / n
        std = math.sqrt(max(self.sum_gray2[r] / n - mean * mean, 0.0))
        return mean, std, self.sum_tex[r] / n

    def _block_corners(self, blocks):
        """Indices of the four pixels of each 2 x 2 block in the zero-padded label and probability maps."""
        w = self.shape[1]
        base = (blocks // (w + 1)) * (w + 2) + blocks % (w + 1)
        return base[:, None] + np.array([0, 1, w + 2, w + 3])

    def _junctions(self, a, b, blocks):
        if blocks.size == 0:
            return 0, 0, 0.0
        corners = self._block_corners(blocks)
        current = self.owner[self.padded_labels[corners]]
        other = (current != a) & (current != b)
        third = np.unique(current[other])
        active = other.any(axis=1)
        score = float(self.padded_prob[corners[active]].max(axis=1).mean()) if active.any() else 0.0
        return int(np.count_nonzero(third > 0)), int(np.any(third == 0)), score

    def _run_extent(self, cy, cx, uy, ux, t_min, t_max):
        """Ends (t along the boundary axis) of the straight CNN line run that contains the boundary."""
        h, w = self.shape
        t = np.arange(math.floor(t_min) - RUN_REACH, math.ceil(t_max) + RUN_REACH + 1, dtype=np.float64)
        ys = np.rint(cy + t * uy).astype(np.int64)
        xs = np.rint(cx + t * ux).astype(np.int64)
        inside = (ys >= 0) & (ys < h) & (xs >= 0) & (xs < w)
        present = np.zeros(t.size, bool)
        present[inside] = self.ctx.lines[ys[inside] * w + xs[inside]]
        first = RUN_REACH
        last = t.size - 1 - RUN_REACH
        end = last + reach(present[last:])
        start = first - reach(present[:first + 1][::-1])
        return float(t[start]), float(t[end])

    def _run_regions(self, summary):
        """Current regions met by side probes along the straight run (the larger count of the two sides)."""
        h, w = self.shape
        cy, cx, uy, ux = summary["cy"], summary["cx"], summary["uy"], summary["ux"]
        along = np.arange(summary["run_start"], summary["run_end"] + 1.0, 2.0)
        regions = 0
        for side in (1.0, -1.0):
            py = np.rint(cy + along * uy + side * PROBE_SIDE * ux).astype(np.int64)
            px = np.rint(cx + along * ux - side * PROBE_SIDE * uy).astype(np.int64)
            ok = (py >= 0) & (py < h) & (px >= 0) & (px < w)
            found = self.owner[self.labels0[py[ok] * w + px[ok]]]
            regions = max(regions, len(np.unique(found[found > 0])))
        return regions

    def _summary(self, edge, a, b):
        """Quantities that depend only on the shared boundary pixels. They are symmetric in a and b and cached on
        the edge until a merge joins it with another edge."""
        ctx = self.ctx
        pa, pb = edge.pix[a], edge.pix[b]
        score = np.sort(np.maximum(ctx.prob[pa], ctx.prob[pb]).astype(np.float64))
        n = score.size
        position = np.asarray(SCORE_QUANTILES) * (n - 1)
        lower = np.floor(position).astype(np.int64)
        upper = np.minimum(lower + 1, n - 1)
        fraction = position - lower
        quantiles = score[lower] * (1.0 - fraction) + score[upper] * fraction  # numpy's default "linear" quantile
        above = (n - np.searchsorted(score, SCORE_CUTOFFS, side="left")) / n
        band_a, band_b = edge.band[a], edge.band[b]
        band = None
        if band_a.size >= MIN_BAND_PX and band_b.size >= MIN_BAND_PX:
            ga, gb = ctx.gray[band_a], ctx.gray[band_b]
            band = (abs(float(ga.mean()) - float(gb.mean())),
                    abs(float(ctx.tex[band_a].mean()) - float(ctx.tex[band_b].mean())),
                    float(ga.var()) / ga.size + float(gb.var()) / gb.size)
        w = self.shape[1]
        y = (pa // w + pb // w) * 0.5
        x = (pa % w + pb % w) * 0.5
        cy, cx = float(y.mean()), float(x.mean())
        dy, dx = y - cy, x - cx
        vxx, vyy, vxy = float((dx * dx).mean()), float((dy * dy).mean()), float((dx * dy).mean())
        angle = 0.5 * math.atan2(2.0 * vxy, vxx - vyy)
        ux, uy = math.cos(angle), math.sin(angle)
        along = dx * ux + dy * uy
        t_min, t_max = float(along.min()), float(along.max())
        root = math.sqrt((vxx - vyy) ** 2 + 4.0 * vxy * vxy)
        run_start, run_end = self._run_extent(cy, cx, uy, ux, t_min, t_max)
        return dict(score=[float(score.mean()), *quantiles.tolist(), *above.tolist()], band=band, length=float(n),
                    extent=t_max - t_min + 1.0, minor=max(0.5 * (vxx + vyy - root), 0.0), angle=angle,
                    cy=cy, cx=cx, uy=uy, ux=ux, run_start=run_start, run_end=run_end)

    def features(self, key):
        a, b = key
        edge = self.edges[key]
        if edge.summary is None:
            edge.summary = self._summary(edge, a, b)
        s = edge.summary
        ctx = self.ctx
        mean_a, std_a, tex_a = self._region(a)
        mean_b, std_b, tex_b = self._region(b)
        if s["band"] is None:
            band_step, band_tex = abs(mean_a - mean_b), abs(tex_a - tex_b)
            spread2 = (std_a ** 2) / self.area[a] + (std_b ** 2) / self.area[b]
            missing = 1.0
        else:
            band_step, band_tex, spread2 = s["band"]
            missing = 0.0
        # Welch t of the band means. The noise term keeps the statistic finite on flat, noise-free bands.
        welch = band_step / math.sqrt(spread2 + ctx.noise ** 2 / 100.0)
        length, extent = s["length"], s["extent"]
        small, large = (a, b) if self.area[a] <= self.area[b] else (b, a)
        regions, outside, junction_score = self._junctions(a, b, edge.blocks)
        alignment = abs(math.cos(s["angle"] - ctx.stripe_angle))
        run = s["run_end"] - s["run_start"] + 1.0
        return np.array([
            *s["score"],
            abs(mean_a - mean_b) / ctx.spread, abs(std_a - std_b) / ctx.spread, abs(tex_a - tex_b) / ctx.spread,
            band_step / ctx.spread, band_tex / ctx.spread, math.log1p(welch), missing,
            math.log(length), extent / length, math.sqrt(s["minor"]) / extent,
            math.log(self.area[small]), math.log(self.area[large]),
            length / self.perimeter[small], length / self.perimeter[large],
            min(regions, 4), outside, float(regions == 0 and not outside), junction_score,
            alignment, ctx.stripe_strength, alignment * ctx.stripe_strength,
            run / extent, math.log1p(run), min(self._run_regions(s), 10),
            ctx.prob_p95, ctx.spread / ctx.noise,
        ], dtype=np.float64)

    # ---- merging ------------------------------------------------------------------------------------------
    def merge(self, a, b):
        """Join regions a and b. Returns (kept id, keys of edges whose features changed)."""
        keep, gone = (a, b) if len(self.members[a]) >= len(self.members[b]) else (b, a)
        # Edges between regions that met both a and b (common neighbours, and regions in the junction blocks of the
        # removed boundary) may have counted a and b as two junction regions.
        common = self.neighbors[a] & self.neighbors[b]
        shared = self.edges.pop(edge_key(keep, gone))
        self.owner[self.members[gone]] = keep
        self.members[keep].extend(self.members[gone])
        self.members[gone] = []
        self.perimeter[keep] += self.perimeter[gone] - 2 * len(shared.pix[keep])
        self.perimeter[gone] = 0
        for values in (self.area, self.sum_gray, self.sum_gray2, self.sum_tex):
            values[keep] += values[gone]
            values[gone] = 0
        self.neighbors[keep].discard(gone)
        for c in self.neighbors[gone]:
            if c == keep:
                continue
            moved = self.edges.pop(edge_key(gone, c))
            moved = Edge({keep: moved.pix[gone], c: moved.pix[c]}, {keep: moved.band[gone], c: moved.band[c]},
                         moved.blocks, moved.summary)
            existing = self.edges.get(edge_key(keep, c))
            self.edges[edge_key(keep, c)] = moved if existing is None else combine(existing, moved, keep, c)
            self.neighbors[c].discard(gone)
            self.neighbors[c].add(keep)
            self.neighbors[keep].add(c)
        self.neighbors[gone] = set()
        if shared.blocks.size:
            met = np.unique(self.owner[self.padded_labels[self._block_corners(shared.blocks)]])
            common |= {int(c) for c in met if c != 0 and c != keep}
        around = self.neighbors[keep]
        changed = {edge_key(keep, c) for c in around}
        changed |= {(c, d) for c in common for d in self.neighbors[c] & common if c < d}
        return keep, changed

    def current_labels(self):
        return self.owner[self.labels0].reshape(self.shape).astype(np.uint32)
