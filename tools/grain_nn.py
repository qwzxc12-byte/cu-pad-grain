"""Train a local CUDA U-Net and compare it with the project's classical watershed runs."""

import argparse
import csv
import hashlib
import io
import json
import os
from pathlib import Path
import subprocess
import shutil
import sys
import zipfile
from statistics import mean, variance
from typing import NamedTuple

sys.path.insert(0, str(Path(__file__).resolve().parent))
from grain_splits import check_held_out, SampleRegistry, add900_rows, lineage, merge, normalize

import numpy as np
from PIL import Image
from scipy import ndimage, sparse, stats
from scipy.sparse.csgraph import maximum_bipartite_matching
from skimage.morphology import skeletonize


METHODS = ("canny", "scharr", "farid", "morphological", "marr_hildreth", "two_scale")
SENSITIVITIES = (25, 40, 55, 70)
THRESHOLDS = (0.30, 0.45, 0.60, 0.75, 0.85)
VALIDATION_THRESHOLDS = (0.30, 0.45, 0.55, 0.65, 0.75, 0.85)
TILE = 128
TOLERANCE = 2
# Weak-image cutoff rule for DS U-Net scores, chosen by paper-grouped cross-validation over 19 publications.
WEAK_IMAGE_QUANTILE = 0.95
WEAK_IMAGE_FACTOR = 0.8
WEAK_IMAGE_FLOOR = 0.2
CALIBRATED_CUTOFF = 0.65
EXISTING_FORMAT = "astra-reviewed-centerline-patches/v1"
PUBLIC_CU_SHA256 = "180417fcd72ee30a063ac697a3cc26adea8fa34bc7975f04b39dd7aa6bea564c"
MICRO_CU_SHA256 = "90dea72b5562bdd681ecbf8c1e41bf3bf59a8e4b521caec639a36f67ee987db2"
SIZE_WEIGHTS = {"small": 2, "middle": 1, "large": 1}
SELECTION = (
    "complete tune measurements only. Minimize weighted loss: 20% final boundary F1 deficit at 2 px, "
    "10% at 1 px, 15% weak-boundary recall deficit at 2 px, 12% merge excess and 8% split excess "
    "per reviewed grain, 15% pooled IoU50 recall deficit (small:middle:large = 2:1:1), "
    "10% instance F1 deficit and 10% mean count/ECD error. Use equal die weights for image metrics. "
    "Omit and renormalize missing weak labels and empty size bands. Ties prefer small recall, "
    "lower count/ECD error, instance F1, boundary F1, earliest epoch"
)
COMPANY_SELECTION = "tune/runner-default-S5, " + SELECTION + ". Within an epoch prefer nearest starting cutoff then lower"
PAIR_MODE = "r3_ds_pair"
PAIR_SELECTION = "tune/r3_ds_pair, fixed merge threshold, " + SELECTION


def selection_metrics(summary):
    keys = ("count_error", "size_error", "instance_f1_50", "final_f1")
    metrics = {key: summary.get(key) for key in keys}
    complete = summary["complete_size_count"] == summary["images"]
    for key in ("images", "ecd_measured", "ecd_missing", "no_detection", "ecd_coverage"):
        metrics[key] = summary.get(key)
    error = (metrics["count_error"] + metrics["size_error"]) / 2 if complete else None
    metrics["mean_count_size_error"] = error
    if "size_recall" in summary:
        s = summary["size_recall"]
        metrics["size_recall"] = s
        metrics["final_f1_1px"] = summary["final_f1_1px"]
        metrics["final_weak_recall"] = weak = summary.get("final_weak_recall")
        metrics["weak_dies"] = summary.get("final_weak_recall_n", 0)
        metrics["weak_pixels"] = summary.get("weak_pixels", 0)
        metrics["selection_loss"] = None
        if complete:
            loss = (.20 * (1 - metrics["final_f1"]) + .10 * (1 - metrics["final_f1_1px"])
                    + .12 * s["merge_excess_rate"] + .08 * s["split_excess_rate"]
                    + .15 * (1 - s["weighted_recall"]) + .10 * (1 - metrics["instance_f1_50"]) + .10 * error)
            metrics["selection_loss"] = loss/.85 if weak is None else loss + .15*(1-weak)
    return metrics


def error_rank(metrics):
    """The 0.4.31 rule for replaying a saved history."""
    error = metrics["mean_count_size_error"]
    def higher(key):
        return metrics[key] if metrics[key] is not None else -1.
    return (-error if error is not None else -np.inf, higher("instance_f1_50"), higher("final_f1"))


def selection_rank(metrics):
    if "size_recall" not in metrics:
        return error_rank(metrics)
    loss = metrics["selection_loss"]
    eligible = metrics["mean_count_size_error"] is not None and loss is not None and np.isfinite(loss)
    small = metrics["size_recall"]["small"]["recall"]
    return (-loss if eligible else -np.inf, small if small is not None else -1., *error_rank(metrics))


def json_read(path):
    return json.loads(path.read_text(encoding="utf-8"))


def json_write(path, value):
    path.write_text(json.dumps(value, indent=2, allow_nan=False) + "\n", encoding="utf-8")


def read_gray(path):
    with Image.open(path) as image:
        return np.array(image.convert("L"))


def save_checkpoint(torch, checkpoint, path):
    pending = path.with_suffix(".partial")
    try:
        torch.save(checkpoint, pending)
        pending.replace(path)
    finally:
        pending.unlink(missing_ok=True)


def optional_mask(path, shape):
    if not path.is_file():
        return np.zeros(shape, dtype=bool)
    mask = read_gray(path) != 0
    if mask.shape != shape:
        raise ValueError(f"Mask shape does not match ROI: {path}")
    return mask


def read_labels(path, shape):
    labels = np.fromfile(path, dtype="<u4").reshape(shape)
    if labels.max(initial=0) > labels.size:
        raise ValueError(f"Grain IDs must be no greater than the number of pixels: {path}")
    return labels


def manifest(path):
    return validate_manifest(path, json_read(path))


def validate_manifest(path, data, require_all_splits=True):
    if data["source"] not in {"synthetic", "real"}:
        raise ValueError("Manifest source must be synthetic or real")
    samples = data["samples"]
    seen_ids, seen_inputs, dies, conditions, originals = set(), set(), {}, {}, {}
    registry = SampleRegistry()
    for row in samples:
        sample_id = row["id"]
        if not sample_id or Path(sample_id).name != sample_id or sample_id in {".", ".."}:
            raise ValueError("Sample IDs must be single path components")
        row["path"] = (path.parent / row["dir"]).resolve(strict=True)
        input_key = os.path.normcase(str(row["path"]))
        id_key = os.path.normcase(sample_id)
        if id_key in seen_ids or input_key in seen_inputs:
            raise ValueError("A sample ID or directory occurs more than once")
        seen_ids.add(id_key)
        seen_inputs.add(input_key)
        split = row["split"]
        if split not in {"train", "tune", "test"} or not row["die"] or not row["group"]:
            raise ValueError("Each sample needs a train/tune/test split, die, and group")
        row["die"] = row["die"].strip()
        if not row["die"] or dies.setdefault(normalize(row["die"]), split) != split:
            raise ValueError("The same die occurs in multiple splits")
        original = row.get("original", row["die"])
        if not normalize(original) or originals.setdefault(normalize(original), split) != split:
            raise ValueError("The same original occurs in multiple splits")
        condition = row.get("condition")
        if conditions.setdefault(normalize(row["die"]), condition) != condition:
            raise ValueError("A die must have a single process condition")
        meta_path = row["path"] / "sample.json"
        if not meta_path.is_file() and data["source"] == "real":
            raise ValueError("실측 샘플에는 검수 및 원본 식별 기록이 필요합니다.")
        if meta_path.is_file():
            meta = json_read(meta_path)
            if data["source"] == "real" or "original_sha256" in meta:
                if meta.get("source") != data["source"]:
                    raise ValueError("목록과 샘플의 자료 출처가 다릅니다.")
                registry.add(row, meta)
                for field in ("source_sha256", "field", "doi", "image_pixels_sha256"):
                    if meta.get(field):
                        row[field] = meta[field]
    lineage(samples)
    if require_all_splits and {r["split"] for r in samples} != {"train", "tune", "test"}:
        raise ValueError("All three splits must contain at least one sample")
    return data["source"], samples


def index_reviewed_samples(path):
    """Build one dataset manifest beside the sample directories extracted from the editor."""
    entries = []
    sources = set()
    for entry_path in sorted(path.parent.glob("*/manifest-entry.json")):
        row = json_read(entry_path)
        meta = json_read(entry_path.with_name("sample.json"))
        if meta.get("reviewed") is not True or row.get("original") != meta.get("original_sha256"):
            raise ValueError(f"Review or source identity is missing: {entry_path}")
        row["dir"] = entry_path.parent.name
        entries.append(row)
        sources.add(meta["source"])
    if len(sources) != 1:
        raise ValueError("Extract reviewed samples of a single source type beside the dataset manifest")
    data = {"source": sources.pop(), "samples": entries}
    # The loader attaches absolute Path objects. Keep the portable manifest separate.
    validate_manifest(path, {**data, "samples": [row.copy() for row in entries]})
    encoded = json.dumps(data, ensure_ascii=False, allow_nan=False, indent=2) + "\n"
    with path.open("x", encoding="utf-8") as handle:
        handle.write(encoded)
    print(f"{len(entries)} reviewed samples: {path}")


def run_rust(runner, *args):
    subprocess.run([runner, *args], check=True)


def score_method(runner, row, work, method, value=None):
    work.mkdir(parents=True, exist_ok=True)
    args = ("score", row["path"], work, method)
    run_rust(runner, *args) if value is None else run_rust(runner, *args, str(value))
    return json_read(work / "metrics.json")


def label_boundaries(labels):
    target = np.zeros(labels.shape, dtype=bool)
    target[:, :-1] |= (
        (labels[:, :-1] != 0) & (labels[:, 1:] != 0) & (labels[:, :-1] != labels[:, 1:])
    )
    target[:-1, :] |= (
        (labels[:-1, :] != 0) & (labels[1:, :] != 0) & (labels[:-1, :] != labels[1:, :])
    )
    return target


def labeled_region(row):
    directory = row["path"]
    roi = read_gray(directory / "roi.pgm") != 0
    valid = ndimage.binary_erosion(roi, iterations=TOLERANCE)
    valid &= ~optional_mask(directory / "uncertain.pgm", roi.shape)
    label_path = directory / "labels.u32"
    labels = read_labels(label_path, roi.shape) if label_path.exists() else None
    if labels is not None and not np.array_equal(labels != 0, roi):
        raise ValueError(f"Reference grain IDs must cover the Cu ROI: {row['id']}")
    return roi, valid, labels


def distances(mask):
    if not mask.any():
        return np.full(mask.shape, np.inf)
    return ndimage.distance_transform_edt(~mask)


def boundary_prf(pred, target, target_dist):
    pred_dist = distances(pred)
    pred_count = int(pred.sum())
    target_count = int(target.sum())

    def at(radius):
        precision = (float((pred & (target_dist <= radius)).sum() / pred_count)
                     if pred_count else float(not target_count))
        recall = (float(((pred_dist <= radius) & target).sum() / target_count)
                  if target_count else float(not pred_count))
        return precision, recall, 2*precision*recall / (precision + recall) if precision + recall else 0.

    precision, recall, f1 = at(TOLERANCE)
    p1, r1, f1_1px = at(1)
    return pred_dist <= TOLERANCE, dict(precision=precision, recall=recall, f1=f1,
                                       precision_1px=p1, recall_1px=r1, f1_1px=f1_1px)


def strict_boundary_f1(pred, target):
    """Maximum one-to-one matching in the same 2 px Euclidean disk as the legacy F1.

    Each source-to-sink path uses one predicted and one reference pixel. Capacities of one
    prevent either from being reused. The sparse Dinic implementation avoids long searches
    for an augmenting path on nearly identical contours.
    """
    if pred.shape != target.shape or pred.ndim != 2 or pred.dtype != bool or target.dtype != bool:
        raise ValueError("경계 지도 크기와 형식을 확인하세요.")
    n, m = int(pred.sum()), int(target.sum())
    if not n or not m:
        return 1. if n+m == 0 else 0.
    if n == m and np.array_equal(pred, target):
        return 1.
    if n > m:
        pred, target, n, m = target, pred, m, n
    y, x = np.nonzero(pred)
    r = TOLERANCE
    lookup = np.full(tuple(length + 2*r for length in target.shape), -1, np.int32)
    lookup[r:-r, r:-r][target] = np.arange(m, dtype=np.int32)
    shifts = sorted((i*i+j*j, i, j) for i in range(-r, r+1) for j in range(-r, r+1) if i*i+j*j <= r*r)
    neighbours = []
    indptr = np.zeros(n+1, dtype=np.int64)
    for _, i, j in shifts:
        other = lookup[y+r+i, x+r+j]
        found = np.flatnonzero(other >= 0).astype(np.int32)
        neighbours.append((found, other[found]))
        indptr[found+1] += 1
    np.cumsum(indptr, out=indptr)
    cursor = indptr[:-1].copy()
    indices = np.empty(indptr[-1], dtype=np.int32)
    for found, values in neighbours:
        indices[cursor[found]] = values
        cursor[found] += 1
    del neighbours, cursor, lookup, y, x
    # Node 0 is the source, then n pixels, then m pixels and finally the sink.
    # The CSR row pointers include the sink's empty row.
    offset = n + 1
    sink = n + m + 1
    row_ptr = np.concatenate(([0], n+indptr, n+indptr[-1]+np.arange(1,m+1), [n+indptr[-1]+m]))
    to = np.concatenate((np.arange(1,n+1,dtype=np.int32),offset+indices,np.full(m,sink,np.int32)))
    graph = sparse.csr_matrix((np.ones(len(to),dtype=np.int32),to,row_ptr),shape=(sink+1,sink+1))
    del indices, indptr, to, row_ptr
    matches = sparse.csgraph.maximum_flow(graph,0,sink,method="dinic").flow_value
    return 2*int(matches)/(n+m)


def weak_metrics(near, mask):
    n = int(mask.sum())
    hits = int((near & mask).sum())
    return dict(weak_recall=hits / n if n else None, weak_pixels=n, weak_hits=hits)


def boundary_metrics(pred, target, valid, weak, large, target_dist):
    pred = pred & valid
    near, metrics = boundary_prf(pred, target, target_dist)
    metrics.update(weak_metrics(near, weak & target))
    metrics["false_in_large_px"] = int((pred & large & (target_dist > TOLERANCE)).sum())
    return metrics


class GrainOverlap(NamedTuple):
    truth_ids: np.ndarray
    pred_ids: np.ndarray
    truth_area: np.ndarray
    pred_area: np.ndarray
    truth_index: np.ndarray
    pred_index: np.ndarray
    intersection: np.ndarray
    matched: np.ndarray
    truth_xy: np.ndarray | None
    pred_xy: np.ndarray | None


def grain_overlap(pred, truth, valid, *, locate=False):
    """One sparse IoU matching for both headline F1 and individual grain errors."""
    if pred.shape != truth.shape or truth.shape != valid.shape or truth.ndim != 2 or valid.dtype != bool:
        raise ValueError("결정립 번호 지도와 유효 영역의 크기 및 형식을 확인하세요.")
    if not valid.any():
        raise ValueError("검수한 영역에 유효한 화소가 없습니다.")
    # Compress IDs before counting overlaps, so memory does not grow with max ID or the product of counts.
    tids, ti, ta = np.unique(truth[valid], return_inverse=True, return_counts=True)
    pids, pi, pa = np.unique(pred[valid], return_inverse=True, return_counts=True)
    pairs, intersection = np.unique(ti.astype(np.int64) * len(pids) + pi, return_counts=True)
    t, p = np.divmod(pairs, len(pids))
    union = ta[t] + pa[p] - intersection
    eligible = (tids[t] != 0) & (pids[p] != 0) & (2 * intersection >= union)
    graph = sparse.csr_matrix((np.ones(eligible.sum(), dtype=bool), (t[eligible], p[eligible])),
                              shape=(len(tids), len(pids)))
    matched = maximum_bipartite_matching(graph, perm_type="column")
    txy = pxy = None
    if locate:
        y, x = np.nonzero(valid)
        def centers(idx, area):
            return np.column_stack([np.bincount(idx, weights=v) / area for v in (x, y)])
        txy, pxy = centers(ti, ta), centers(pi, pa)
    return GrainOverlap(tids, pids, ta, pa, t, p, intersection, matched, txy, pxy)


def instance_metrics(pred, truth, valid, *, overlap=None):
    """Compare positive grain IDs on the same reviewed pixels; zero predictions count as missing area."""
    if not valid.any() and pred.shape == truth.shape == valid.shape and valid.dtype == bool and truth.ndim == 2:
        return dict(count_error=None, size_error=None, instance_f1_50=None)
    o = overlap if overlap is not None else grain_overlap(pred, truth, valid)
    truth_areas = o.truth_area[o.truth_ids != 0]
    pred_areas = o.pred_area[o.pred_ids != 0]
    ntruth, npred = len(truth_areas), len(pred_areas)
    matches = int(np.count_nonzero(o.matched >= 0))
    # Both maps have the same pixel area, which cancels in the ratio of median ECDs.
    size_error = (abs(float(np.median(np.sqrt(pred_areas)) / np.median(np.sqrt(truth_areas))) - 1)
                  if ntruth and npred else None)
    return dict(count_error=abs(npred - ntruth) / ntruth if ntruth else None, size_error=size_error,
                predicted_count=npred, reviewed_count=ntruth,
                instance_f1_50=2 * matches / (npred + ntruth) if ntruth + npred else None)


def pixel_area_nm2(row):
    meta = json_read(row["path"] / "sample.json")
    width_nm, height_nm = float(meta["px_w_nm"]), float(meta["px_h_nm"])
    if not all(np.isfinite(x) and x > 0 for x in (width_nm, height_nm)):
        raise ValueError(f"{row['id']}: 가로·세로 화소 크기를 확인하세요.")
    return width_nm * height_nm


def region_metrics(pred, truth, valid, pixel_area, *, weak=None, overlap=None):
    if not np.isfinite(pixel_area) or pixel_area <= 0:
        raise ValueError("화소 면적은 유한한 양수여야 합니다.")
    if truth is None or truth.shape != valid.shape or pred.shape != valid.shape or valid.dtype != bool:
        raise ValueError("검수 라벨, 예측 라벨과 유효 영역의 크기를 확인하세요.")
    if not np.any(valid & (truth > 0)):
        raise ValueError("불확실 영역과 ROI 가장자리를 제외하면 검수된 결정립이 없습니다.")
    o = overlap if overlap is not None else grain_overlap(pred, truth, valid)
    values = instance_metrics(pred, truth, valid, overlap=o)
    truth_edge = label_boundaries(truth) & valid
    pred_edge = label_boundaries(pred) & valid
    near, boundary = boundary_prf(pred_edge, truth_edge, distances(truth_edge))
    values["boundary_f1_2px"] = boundary["f1"]
    values["boundary_f1_1px"] = values["final_f1_1px"] = boundary["f1_1px"]
    values["boundary_precision_2px"] = boundary["precision"]
    values["boundary_recall_2px"] = boundary["recall"]
    if weak is not None:
        if weak.shape != truth.shape:
            raise ValueError("약한 경계 표시의 크기를 확인하세요.")
        values.update({"final_"+k: v for k, v in weak_metrics(near, weak & truth_edge).items()})
    for prefix, counts in (("reviewed", o.truth_area[o.truth_ids > 0]), ("predicted", o.pred_area[o.pred_ids > 0])):
        values[prefix+"_count"] = len(counts)
        values[prefix+"_median_ecd_nm"] = float(np.median(2*np.sqrt(counts*pixel_area/np.pi))) if len(counts) else None
    return values


def significant_parts(o, *, include_contained=False):
    """At least four pixels and 10% of the parent. Optionally include wholly contained fragments."""
    t, p = o.truth_index, o.pred_index
    both = (o.truth_ids[t] > 0) & (o.pred_ids[p] > 0)
    def counts(index, areas, other, other_areas):
        substantial = 10 * o.intersection >= areas[index]
        if include_contained:
            # A single region covering a dozen whole grains can have no individual 10% share.
            substantial |= o.intersection == other_areas[other]
        mask = both & (o.intersection >= 4) & substantial
        return np.bincount(index[mask], minlength=len(areas))
    return counts(t, o.truth_area, p, o.pred_area), counts(p, o.pred_area, t, o.truth_area)


def small_boundary_mask(ids, valid):
    """Place crop centres on either side of a small grain, using training labels alone."""
    # Pixel area is constant within a field. Its bottom area decile is also its bottom ECD decile.
    areas = np.bincount(ids[valid].astype(np.int64))
    positive = areas[1:][areas[1:] > 0]
    mask = np.zeros_like(valid)
    if len(positive) < 2 or positive.min() == positive.max():
        return mask
    small = np.flatnonzero((areas > 0) & (areas <= np.percentile(positive, 10)))
    focus = np.isin(ids, small)
    for a, b in ((np.s_[:, :-1], np.s_[:, 1:]), (np.s_[:-1, :], np.s_[1:, :])):
        mask[a] |= (valid[a] & valid[b] & (ids[a] != ids[b]) & (ids[a] > 0) & (ids[b] > 0)
                    & (focus[a] | focus[b]))
    return mask


def tune_size_limits(rows):
    """Freeze physical cut points from reviewed tune labels before the first epoch."""
    if not rows or any(row["split"] != "tune" for row in rows):
        raise ValueError("크기별 검증에는 검증용(tune) 샘플만 사용할 수 있습니다.")
    diameters = []
    for row in rows:
        _, valid, labels = labeled_region(row)
        if labels is None or not valid.any():
            raise ValueError("각 검증용(tune) 샘플에 유효한 Cu 영역과 grain 번호 지도가 필요합니다.")
        _, areas = np.unique(labels[valid], return_counts=True)
        diameters.append(2 * np.sqrt(areas * pixel_area_nm2(row) / np.pi))
    return tuple(map(float, np.percentile(np.concatenate(diameters), [10, 90], method="linear")))


def size_masks(diameters, limits):
    low, high = limits
    return {"small": diameters < low, "middle": (diameters >= low) & (diameters <= high),
            "large": diameters > high}


def topology_counts(tparts, pparts):
    return dict(merged=int(np.count_nonzero(pparts >= 2)), over_split=int(np.count_nonzero(tparts >= 2)),
                merge_excess=int(np.maximum(pparts - 1, 0).sum()),
                split_excess=int(np.maximum(tparts - 1, 0).sum()))


def topology_rates(counts, reviewed, predicted):
    return dict(merge_excess_rate=counts["merge_excess"]/reviewed,
                split_excess_rate=counts["split_excess"]/reviewed,
                merged_rate=counts["merged"]/predicted if predicted else None,
                over_split_rate=counts["over_split"]/reviewed)


def size_counts(o, pixel_area, limits):
    """Reuse the sparse one-to-one IoU assignment. Only keep small integer totals between fields."""
    valid = o.truth_ids > 0
    diameters = 2 * np.sqrt(o.truth_area[valid] * pixel_area / np.pi)
    hit = o.matched[valid] >= 0
    counts = topology_counts(*significant_parts(o, include_contained=True))
    for name, mask in size_masks(diameters, limits).items():
        counts[name] = dict(reviewed=int(mask.sum()), matched=int((mask & hit).sum()))
    return dict(d10_nm=limits[0], d90_nm=limits[1], predicted=int((o.pred_ids > 0).sum()), **counts)


def pool_sizes(groups):
    limits = {(s["d10_nm"], s["d90_nm"]) for s in groups}
    if len(limits) != 1:
        raise ValueError("같은 검증에서 크기 구간이 서로 다릅니다.")
    lo, hi = limits.pop()
    result = dict(d10_nm=lo, d90_nm=hi)
    for field in ("predicted", "merged", "over_split", "merge_excess", "split_excess"):
        result[field] = sum(s[field] for s in groups)
    reviewed = weight = weighted = 0
    for name, w in SIZE_WEIGHTS.items():
        n = sum(s[name]["reviewed"] for s in groups)
        matched = sum(s[name]["matched"] for s in groups)
        result[name] = dict(reviewed=n, matched=matched, recall=matched/n if n else None)
        if n:
            reviewed += n
            weighted += w * (matched/n)
            weight += w
    if not reviewed:
        raise ValueError("검증용(tune) 결정립이 없습니다.")
    result.update(reviewed=reviewed, weighted_recall=weighted/weight,
                  **topology_rates(result, reviewed, result["predicted"]))
    return result


def topology(pred, truth, valid, *, overlap=None):
    if not valid.any():
        return 0, 0
    o = overlap if overlap is not None else grain_overlap(pred, truth, valid)
    return tuple(int((counts >= 2).sum()) for counts in significant_parts(o))


def reference_for(runner, row, work):
    roi, valid, labels = labeled_region(row)
    reference = {"parts": []}
    if labels is not None:
        reference = score_method(runner, row, work / "truth", "truth")
    manual = json_read(row["path"] / "sample.json").get("manual_intercept_nm", {})
    if manual:
        by_part = {p["part"]: p for p in reference["parts"]}
        for part, number in manual.items():
            if part not in {"single", "upper", "lower"} or number <= 0:
                raise ValueError(f"Invalid manual intercept: {row['id']} {part}")
            by_part.setdefault(part, {"part": part})["intercept_nm"] = number
        reference["parts"] = list(by_part.values())
    reference["manual_parts"] = sorted(manual)
    if "size_limits_nm" in row:
        reference["size_limits_nm"] = row["size_limits_nm"]
        reference["pixel_area_nm2"] = pixel_area_nm2(row)
    boundary_ref = None
    if labels is not None:
        target = label_boundaries(labels) & valid
        weak = optional_mask(row["path"] / "weak.pgm", roi.shape) & target
        areas = np.bincount(labels[roi])
        large = areas[labels] >= np.quantile(areas[areas > 0], 0.75)
        boundary_ref = (labels, valid, target, weak, large, distances(target))
    return reference, boundary_ref, float(valid.sum() / roi.sum())


def metrics_for(output, actual, reference, boundary_ref, coverage):
    by_part = {part["part"]: part for part in actual["parts"]}
    def errors(key):
        part_errors = []
        for ref in reference["parts"]:
            expected = ref.get(key)
            if expected is None or expected <= 0:
                continue
            measured = by_part.get(ref["part"], {}).get(key)
            if measured is None:
                return None
            part_errors.append(abs(measured / expected - 1.0))
        return mean(part_errors) if part_errors else None

    ratios = []
    for ref in reference["parts"]:
        if ref["part"] in reference["manual_parts"]:
            observed = by_part.get(ref["part"], {}).get("intercept_nm")
            ratios.append(observed / ref["intercept_nm"] if observed is not None else None)
    if any(v is None for v in ratios):
        ratios = []
    result = {
        "intercept_error": errors("intercept_nm"),
        "auto_manual_ratio": mean(ratios) if ratios else None,
        "ecd_error": errors("ecd_nm"),
        "coverage": coverage,
    }
    for key in ("bif", "gpd"):
        observed, expected = actual.get(key), reference.get(key)
        result[f"{key}_error"] = abs(observed - expected) if observed is not None and expected is not None else None
        if key in actual or key in reference:
            result[f"{key}_measured"] = observed
            result[f"{key}_reference"] = expected
    if "bridge_ranges" in actual and "bridge_ranges" in reference:
        pred_cols = {x for start, end in actual["bridge_ranges"] for x in range(start, end)}
        ref_cols = {x for start, end in reference["bridge_ranges"] for x in range(start, end)}
        result["false_bridge_cols"] = len(pred_cols - ref_cols)
        result["missing_bridge_cols"] = len(ref_cols - pred_cols)
    if boundary_ref is not None:
        labels, valid, target, weak, large, target_dist = boundary_ref
        for stage in ("detected", "final"):
            pred = read_gray(output / f"{stage}.pgm") != 0
            result.update({f"{stage}_{k}": v for k, v in boundary_metrics(
                pred, target, valid, weak, large, target_dist
            ).items()})
        final = read_labels(output / "labels.u32", labels.shape)
        o = grain_overlap(final, labels, valid) if valid.any() else None
        if "size_limits_nm" in reference:
            result["size_recall"] = size_counts(o, reference["pixel_area_nm2"], reference["size_limits_nm"])
            for key in ("over_split", "merged"):
                result[key] = result["size_recall"][key]
        else:
            result["over_split"], result["merged"] = topology(final, labels, valid, overlap=o)
        result.update(instance_metrics(final, labels, valid, overlap=o))
    return result


def summarize(rows):
    result = {"images": len(rows), "dies": len({normalize(r["die"]) for r in rows})}
    keys = sorted(set().union(*(row["metrics"] for row in rows)))
    if "size_recall" in keys:
        keys.remove("size_recall")
        result["size_recall"] = pool_sizes([r["metrics"]["size_recall"] for r in rows])
    if "final_weak_pixels" in keys:
        result["weak_pixels"] = sum(r["metrics"].get("final_weak_pixels", 0) for r in rows)
        result["weak_hits"] = sum(r["metrics"].get("final_weak_hits", 0) for r in rows)
        result["weak_images"] = sum(r["metrics"].get("final_weak_pixels", 0) > 0 for r in rows)
    for key in keys:
        dies = {}
        for row in rows:
            value = row["metrics"].get(key)
            if value is not None and not np.isfinite(value):
                raise ValueError(f"유한하지 않은 평가값입니다. ({key})")
            if value is not None:
                dies.setdefault(normalize(row["die"]), []).append(value)
        result[key] = mean(mean(vals) for vals in dies.values()) if dies else None
        result[key + "_n"] = len(dies)
        if key in ("size_error", "ecd_error", "predicted_median_ecd_nm", "count_error"):
            measured = sum(map(len, dies.values()))
            if measured != len(rows):
                result[key] = None
            if key == "size_error":
                result["complete_size_count"] = sum(
                    r["metrics"].get("count_error") is not None and r["metrics"].get("size_error") is not None
                    for r in rows)
                result.update(ecd_measured=measured, ecd_missing=len(rows)-measured,
                              ecd_coverage=measured / len(rows),
                              no_detection=sum(r["metrics"].get("predicted_count") == 0 for r in rows))
    return result


def paired_ecd(before, after):
    """Compare exactly the same samples and weight each represented Die equally."""
    def keyed(items):
        values = {(normalize(r["die"]), r["id"]): r["metrics"].get("size_error") for r in items}
        if len(values) != len(items):
            raise ValueError("ECD 비교에 중복된 샘플이 있습니다.")
        return values
    left, right = keyed(before), keyed(after)
    if not left or left.keys() != right.keys():
        raise ValueError("ECD 비교의 평가 Die와 샘플이 서로 다릅니다.")
    common = [key for key in left if left[key] is not None and right[key] is not None]
    def macro(values):
        by_die = {}
        for key in common:
            by_die.setdefault(key[0], []).append(values[key])
        return mean(mean(v) for v in by_die.values()) if by_die else None
    return dict(images=len(left), common_images=len(common), common_dies=len({k[0] for k in common}),
                complete=len(common) == len(left), before=macro(left), after=macro(right))


def choose(results, objective):
    def rank(item):
        summary = summarize(item[1])
        value = summary.get(objective)
        f1 = summary.get("final_f1")
        return -summary.get(objective + "_n", 0), value if value is not None else np.inf, -(f1 or 0)
    return min(results.items(), key=rank)[0]


def evaluate(runner, row, work, name, method, value, reference):
    output = work / name
    actual = score_method(runner, row, output, method, value)
    metrics = metrics_for(output, actual, *reference)
    return {"id": row["id"], "die": row["die"], "group": row["group"],
            "condition": row.get("condition"), "metrics": metrics}


def prepare(args, rows):
    args.run.mkdir(parents=True, exist_ok=False)
    candidates = [(m, s) for m in METHODS for s in SENSITIVITIES]
    tuning = {f"{m}-{s}": [] for m, s in candidates}
    for row in rows:
        if row["split"] == "test":
            continue
        work = args.run / row["id"]
        run_rust(args.runner, "prepare", row["path"], work)
        if row["split"] == "tune":
            reference = reference_for(args.runner, row, work)
            for method, sensitivity in candidates:
                name = f"{method}-{sensitivity}"
                tuning[name].append(evaluate(args.runner, row, work, name, method, sensitivity, reference))
            print(f"Classical tuning sample {row['id']} complete", flush=True)
    if not any(r["metrics"]["intercept_error"] is not None for r in tuning["canny-40"]):
        raise ValueError("Tuning requires measured or labeled reference intercepts")
    best = choose(tuning, "intercept_error")
    method, sensitivity = best.rsplit("-", 1)
    json_write(args.run / "classical.json", {
        "dataset": str(args.dataset), "best": [method, int(sensitivity)],
        "tuning": {name: summarize(results) for name, results in tuning.items()},
    })
    print(f"Best classical detector on tuning data: {best}", flush=True)


def build_unet(torch):
    nn = torch.nn

    def block(inputs, outputs):
        return nn.Sequential(
            nn.Conv2d(inputs, outputs, 3, padding=1), nn.GroupNorm(4, outputs), nn.SiLU(),
            nn.Conv2d(outputs, outputs, 3, padding=1), nn.GroupNorm(4, outputs), nn.SiLU(),
        )

    class UNet(nn.Module):
        def __init__(self):
            super().__init__()
            self.first = block(1, 16)
            self.second = block(16, 32)
            self.middle = block(32, 64)
            self.up_second = block(96, 32)
            self.up_first = block(48, 16)
            self.logits = nn.Conv2d(16, 1, 1)

        def forward(self, image):
            pool = nn.functional.max_pool2d
            resize = nn.functional.interpolate
            first = self.first(image)
            second = self.second(pool(first, 2))
            middle = self.middle(pool(second, 2))
            up_second = self.up_second(torch.cat((resize(middle, scale_factor=2), second), dim=1))
            up_first = self.up_first(torch.cat((resize(up_second, scale_factor=2), first), dim=1))
            return self.logits(up_first)

    return UNet()


def train_unet(args, train_rows, torch, model_factory=build_unet, *, validate_epoch=None):
    nn = torch.nn

    def load_image(row):
        raw = read_gray(args.run / row["id"] / "contrast.pgm")
        _, valid, labels = labeled_region(row)
        if labels is None:
            raise ValueError(f"Training requires grain IDs: {row['id']}")
        shape = raw.shape
        pad = ((0, max(0, TILE - shape[0])), (0, max(0, TILE - shape[1])))
        image = np.pad(raw, pad, mode="edge")
        target = np.pad(label_boundaries(labels), pad)
        small = np.argwhere(small_boundary_mask(labels, valid)) if validate_epoch else ()
        valid = np.pad(valid, pad)
        return image, target, valid, np.argwhere(target & valid), np.argwhere(valid), small

    torch.manual_seed(args.seed)
    torch.backends.cudnn.benchmark = False
    torch.backends.cudnn.deterministic = True
    rng = np.random.default_rng(args.seed)
    device = torch.device("cuda")
    model = model_factory(torch).to(device)
    optimizer = torch.optim.AdamW(model.parameters(), lr=0.001)
    bce = nn.BCEWithLogitsLoss(reduction="none", pos_weight=torch.tensor(8.0, device=device))
    images = [load_image(row) for row in train_rows]
    if not any(len(edges) for _, _, _, edges, _, _ in images):
        raise ValueError("Training requires at least one labeled boundary")
    if any(not len(roi) for _, _, _, _, roi, _ in images):
        raise ValueError("A training image contains no scoreable pixels")

    def patch(index, slot):
        image, target, valid, edges, roi, small = images[index]
        points = edges if slot % 4 != 0 and len(edges) else roi
        if slot % 4 == 1 and len(small):
            points = small
        c = points[int(rng.integers(len(points)))] + rng.integers(-20, 21, size=2)
        y, x = np.clip(c - TILE // 2, 0, np.array(image.shape) - TILE)
        result = np.stack([a[y:y + TILE, x:x + TILE] for a in (image, target, valid)]).astype(np.float32)
        if rng.random() < 0.5:
            result = result[:, :, ::-1].copy()
        if rng.random() < 0.5:
            result = result[:, ::-1, :].copy()
        result[0] = np.clip((result[0] - 127.5) * rng.uniform(0.9, 1.1) + 127.5 + rng.uniform(-8, 8), 0, 255) / 255
        return result

    history, validations = [], []
    best, weights = None, None
    for epoch in range(args.epochs):
        model.train()
        order = rng.permutation(len(images) * 8) if validate_epoch else rng.permutation(np.repeat(np.arange(len(images)), 8))
        running = torch.zeros((), device=device)
        batches = 0
        for start in range(0, len(order), args.batch):
            batch = order[start:start + args.batch]
            patches = ([patch(i // 8, i % 8) for i in batch] if validate_epoch else
                       [patch(i, j) for j, i in enumerate(batch)])
            pixels = torch.from_numpy(np.stack(patches)).to(device)
            image, target, valid = pixels.split(1, dim=1)
            optimizer.zero_grad(set_to_none=True)
            logits = model(image)
            prob = logits.sigmoid()
            bce_loss = (bce(logits, target) * valid).sum() / valid.sum().clamp_min(1)
            dice_loss = 1 - (2 * (prob * target * valid).sum() + 1) / (((prob + target) * valid).sum() + 1)
            loss = bce_loss + dice_loss
            loss.backward()
            optimizer.step()
            running += loss.detach()
            batches += 1
        average = float(running.item() / batches)
        if not np.isfinite(average):
            raise RuntimeError("Nonfinite training loss")
        history.append(average)
        print(f"U-Net epoch {epoch + 1:02d}/{args.epochs} loss {average:.4f}", flush=True)
        if validate_epoch is not None:
            with torch.inference_mode():
                item = dict(epoch=epoch+1, **validate_epoch(model.eval()))
            validations.append(item)
            if item["mean_count_size_error"] is not None and (best is None or selection_rank(item) > selection_rank(best)):
                best = item
                weights = {key: tensor.detach().cpu().clone() for key, tensor in model.state_dict().items()}
    checkpoint = dict(seed=args.seed, epochs=args.epochs, tile=TILE, loss=history, torch_version=str(torch.__version__))
    if validate_epoch is not None:
        if best is None:
            raise ValueError("모든 epoch에서 검증 개수 또는 ECD가 누락되어 가중치를 선정하지 않았습니다.")
        model.load_state_dict(weights, strict=True)
        checkpoint.update(best_epoch=best["epoch"], validation_history=validations, selection_criterion=COMPANY_SELECTION,
                          threshold=best["threshold"])
        return model.eval(), checkpoint
    save_checkpoint(torch, dict(state_dict=model.state_dict(), **checkpoint), args.run / "unet.pt")
    return model.eval(), history


def probability(model, image, torch):
    size = image.shape
    pad = ((24, max(24, TILE - size[0] - 24)), (24, max(24, TILE - size[1] - 24)))
    padded = np.pad(image, pad, mode="edge")
    def starts(length):
        last = length - TILE
        return sorted(set(range(0, last + 1, 96)) | {last})
    origins = [(y, x) for y in starts(padded.shape[0]) for x in starts(padded.shape[1])]
    weight = np.outer(np.hanning(TILE + 2)[1:-1], np.hanning(TILE + 2)[1:-1]).astype(np.float32)
    merged = np.zeros(padded.shape, np.float32)
    total = np.zeros_like(merged)
    with torch.inference_mode():
        for start in range(0, len(origins), 8):
            batch = origins[start:start + 8]
            pixels = np.stack([padded[y:y + TILE, x:x + TILE] for y, x in batch]).astype(np.float32) / 255
            scores = model(torch.from_numpy(pixels[:, None]).to("cuda")).sigmoid()[:, 0].cpu().numpy()
            for (y, x), score in zip(batch, scores, strict=True):
                merged[y:y + TILE, x:x + TILE] += score * weight
                total[y:y + TILE, x:x + TILE] += weight
    return (merged / total)[24:24 + size[0], 24:24 + size[1]]


def calibrated_centerlines(score, roi, threshold):
    """DS U-Net S4 step: lower the cutoff on images with weak responses, then thin to 1 px.

    The cutoff is multiplied by min(1, max(0.2, 0.8 x P95) / 0.65), where P95 is the 95th percentile of
    the ROI scores. Sensitivity 40 (cutoff 0.65) therefore uses min(0.65, max(0.2, 0.8 x P95)), and
    images whose strong responses reach the usual range keep the requested cutoff.
    """
    values = score[roi]
    if values.size:
        strength = max(WEAK_IMAGE_FLOOR, WEAK_IMAGE_FACTOR * float(np.quantile(values, WEAK_IMAGE_QUANTILE)))
        threshold = threshold * min(1.0, strength / CALIBRATED_CUTOFF)
    return skeletonize((score >= threshold) & roi)


def nn_score(args, row, work, name, threshold, score, reference, calibrated=False):
    roi = read_gray(row["path"] / "roi.pgm") != 0
    mask = calibrated_centerlines(score, roi, threshold) if calibrated else skeletonize((score >= threshold) & roi)
    path = work / f"{name}-input.pgm"
    Image.fromarray(mask.astype(np.uint8) * 255).save(path)
    return evaluate(args.runner, row, work, name, "mask", path, reference)


def overlay(work, row, modes):
    image = read_gray(row["path"] / "image.pgm")
    panels = []
    for mode in modes:
        edge = work / mode / "final.pgm"
        if edge.is_file():
            rgb = np.repeat(image[:, :, None], 3, axis=2)
            rgb[read_gray(edge) != 0] = (240, 60, 40)
            panels.append(rgb)
    if panels:
        Image.fromarray(np.concatenate(panels, axis=1)).save(work / "overlay.png")


def condition_comparison(rows):
    conditions = sorted({row["condition"] for row in rows if row["condition"] is not None})
    if len(conditions) != 2:
        return None
    groups = []
    for condition in conditions:
        by_die = {}
        for row in rows:
            ratio = row["metrics"].get("auto_manual_ratio")
            if row["condition"] == condition and ratio is not None:
                by_die.setdefault(row["die"], []).append(ratio)
        groups.append([mean(v) for v in by_die.values()])
    if any(len(group) < 2 for group in groups):
        return None
    a, b = groups
    terms = [variance(a) / len(a), variance(b) / len(b)]
    diff = mean(a) - mean(b)
    denom = sum(term**2 / (len(group) - 1) for term, group in zip(terms, groups, strict=True))
    if denom:
        margin = float(stats.t.ppf(0.95, sum(terms)**2 / denom) * sum(terms)**0.5)
    else:
        margin = 0.0
    lo, hi = diff - margin, diff + margin
    return {"conditions": conditions, "dies": [len(a), len(b)], "difference": diff,
            "ci90": [lo, hi], "within_0_10": lo >= -0.10 and hi <= 0.10}


def finish(args, data_source, rows):
    import torch

    if not torch.cuda.is_available():
        raise RuntimeError("CUDA is required for this experiment")
    classical = json_read(args.run / "classical.json")
    if classical["dataset"] != str(args.dataset):
        raise ValueError("The dataset path must match the prepared run")
    gpu = torch.cuda.get_device_name(0)
    print(f"Training on {gpu}, PyTorch {torch.__version__}, CUDA {torch.version.cuda}", flush=True)
    model, loss = train_unet(args, [row for row in rows if row["split"] == "train"], torch)
    tuning = {threshold: [] for threshold in THRESHOLDS}
    for row in (r for r in rows if r["split"] == "tune"):
        work = args.run / row["id"]
        score = probability(model, read_gray(work / "contrast.pgm"), torch)
        reference = reference_for(args.runner, row, work)
        for threshold in THRESHOLDS:
            tuning[threshold].append(nn_score(args, row, work, f"unet-{threshold:.2f}", threshold, score, reference))
    selected = choose(tuning, "intercept_error")
    json_write(args.run / "frozen.json", {
        "unet_threshold": selected, "unet_tuning": {str(k): summarize(v) for k, v in tuning.items()},
        "classical": classical["best"], "seed": args.seed, "epochs": args.epochs, "batch": args.batch,
    })
    print(f"Frozen U-Net threshold: {selected:.2f}. Opening held-out split.", flush=True)
    results = {"canny-40": [], "classical-tuned": [], "unet": []}
    for row in (r for r in rows if r["split"] == "test"):
        work = args.run / row["id"]
        run_rust(args.runner, "prepare", row["path"], work)
        reference = reference_for(args.runner, row, work)
        results["canny-40"].append(evaluate(args.runner, row, work, "canny-40", "canny", 40, reference))
        results["classical-tuned"].append(evaluate(
            args.runner, row, work, "classical-tuned", *classical["best"], reference
        ))
        score = probability(model, read_gray(work / "contrast.pgm"), torch)
        np.save(work / "unet-probability.npy", score, allow_pickle=False)
        results["unet"].append(nn_score(args, row, work, "unet", selected, score, reference))
        overlay(work, row, ("truth", "canny-40", "classical-tuned", "unet"))
    summaries = {method: summarize(items) for method, items in results.items()}
    groups = {
        group: {method: summarize([r for r in items if r["group"] == group])
                for method, items in results.items()}
        for group in sorted({r["group"] for r in rows if r["split"] == "test"})
    }
    report = {
        "source": data_source, "phase": "held-out", "gpu": gpu, "torch": str(torch.__version__),
        "cuda": torch.version.cuda, "training_loss": loss, "comparison": summaries, "groups": groups,
        "manual_condition_comparison": {key: condition_comparison(val) for key, val in results.items()},
        "split_sizes": {split: sum(r["split"] == split for r in rows) for split in ("train", "tune", "test")},
        "overlays": ["truth", "canny-40", "classical-tuned", "unet"],
    }
    json_write(args.run / "report.json", report)
    flat_rows = [{**{k: v for k, v in row.items() if k != "metrics"}, "method": method, **row["metrics"]}
                 for method, items in results.items() for row in items]
    identifiers = ["id", "die", "group", "condition", "method"]
    keys = sorted(set().union(*(r.keys() for r in flat_rows)) - set(identifiers))
    with (args.run / "per_sample.csv").open("w", encoding="utf-8", newline="") as handle:
        writer = csv.DictWriter(handle, identifiers + keys)
        writer.writeheader()
        writer.writerows(flat_rows)
    for method, summary in summaries.items():
        print(method, {k: summary.get(k) for k in ("intercept_error", "ecd_error", "final_f1", "final_weak_recall")})
    print(args.run / "report.json", flush=True)


def unpack_reviewed_zip(archive, destination, *, include_test=True, include_development=True, registry=None):
    """Read only the known sample files. Never use archive paths as filesystem destinations."""
    names = {"image.pgm", "roi.pgm", "labels.u32", "sample.json", "manifest-entry.json",
             "uncertain.pgm", "weak.pgm", "voids.pgm"}
    required = {"image.pgm", "roi.pgm", "labels.u32", "sample.json", "manifest-entry.json"}
    with zipfile.ZipFile(archive) as z:
        groups = {}
        manifest_data = None
        for member in z.infolist():
            if member.is_dir():
                continue
            parts = member.filename.split("/")
            if parts == ["manifest.json"]:
                if manifest_data is not None or member.file_size > 1024*1024:
                    raise ValueError("데이터셋 목록을 확인하세요.")
                manifest_data = json.loads(z.read(member))
                continue
            name = parts[-1]
            if len(parts) != 2 or not parts[0] or name not in names:
                raise ValueError("편집기에서 저장한 학습 샘플 ZIP을 선택하세요.")
            members = groups.setdefault(parts[0], {})
            if name in members:
                raise ValueError("동일한 샘플 파일이 두 번 들어 있습니다.")
            members[name] = member
        if not groups or len(groups)>500 or (manifest_data is None and len(groups)!=1):
            raise ValueError("데이터셋의 샘플 수 또는 목록을 확인하세요.")
        index = {r["dir"]:r for r in manifest_data["samples"]} if manifest_data is not None else {}
        if manifest_data is not None and (set(groups)!=index.keys() or len(index)!=len(manifest_data["samples"])):
            raise ValueError("데이터셋 목록과 샘플이 일치하지 않습니다.")
        result = []
        registry = registry or SampleRegistry()
        for i,(folder,members) in enumerate(groups.items()):
            if not required.issubset(members):
                raise ValueError("학습 ZIP에 원본, ROI, grain 라벨 또는 검토 기록이 없습니다.")
            out = destination.with_name(f"{destination.name}-{i}")
            out.mkdir()
            for name, member in members.items():
                limit = 256_000_000 if name == "labels.u32" else 64_000_128
                if name.endswith(".json"):
                    limit = 64 * 1024
                if member.file_size > limit or (manifest_data is not None and member.compress_type != zipfile.ZIP_STORED):
                    raise ValueError(f"학습 샘플의 {name} 형식 또는 크기를 확인하세요.")
            row = json.loads(z.read(members["manifest-entry.json"]))
            meta = json.loads(z.read(members["sample.json"]))
            registry.add(row, meta)
            if meta.get("reviewed") is not True or not row.get("original") or row["original"] != meta.get("original_sha256"):
                raise ValueError("사람이 확정한 원본과 라벨이 필요합니다.")
            if index and (row != index[folder] or manifest_data["source"]!=meta["source"]):
                raise ValueError("샘플의 출처 또는 분할이 데이터셋 목록과 다릅니다.")
            for field in ("source_sha256", "field", "doi", "image_pixels_sha256"):
                if meta.get(field):
                    row[field] = meta[field]
            # Check identities across all roles, and extract only the pixels required by this operation.
            pixels = include_test if row["split"] == "test" else include_development
            for name, member in members.items():
                if not pixels and name != "sample.json":
                    continue
                with z.open(member) as src, (out / name).open("xb") as dst:
                    shutil.copyfileobj(src, dst)
            row["dir"] = out.name
            result.append((meta["source"],row))
    return result


def read_existing_patches(archive, *, bundled=False):
    """Load the train split of the published centerline patch ZIP as extra training data.

    Only dataset/manifest.json and the shards it names are read, without extracting files.
    Tune and test rows are ignored, so validation stays on the company tune split.
    """
    digest = hashlib.sha256()
    with archive.open("rb") as handle:
        source = archive
        if bundled:
            payload = handle.read((8 << 20)+1)
            digest.update(payload)
            allowed = {MICRO_CU_SHA256} if bundled == "microscope" else {MICRO_CU_SHA256, PUBLIC_CU_SHA256}
            if len(payload) > 8 << 20 or digest.hexdigest() not in allowed:
                raise ValueError("배포한 공개 구리 학습 ZIP과 SHA-256이 다릅니다. 배포 파일을 확인하세요.")
            source = io.BytesIO(payload)
        else:
            for block in iter(lambda: handle.read(1 << 20), b""):
                digest.update(block)
    with zipfile.ZipFile(source) as z:
        members = {member.filename: member for member in z.infolist()}
        listing = members.get("dataset/manifest.json")
        if listing is None or listing.file_size > 64 * 1024 * 1024:
            raise ValueError("기존 학습 데이터 ZIP(dataset/manifest.json 포함)을 선택하세요.")
        data = json.loads(z.read(listing))
        if data.get("format") != EXISTING_FORMAT or data.get("patch_size") != 32 or data.get("context_size") != 96:
            raise ValueError("기존 학습 데이터의 형식(32 px 라벨 · 96 px 주변 영상)을 확인하세요.")
        all_rows = list(add900_rows(data))
        archive_lineage = lineage(all_rows)
        from grain_splits import INDEX
        merge(json_read(INDEX)["add900"], archive_lineage)
        rows = [row for row in all_rows if row["split"] == "train"]
        if not rows:
            raise ValueError("기존 학습 데이터에 train 샘플이 없습니다.")
        by_shard = {}
        for j, row in enumerate(rows):
            by_shard.setdefault(row["shard"], []).append((j, int(row["offset"])))
        images = np.empty((len(rows), 96, 96), np.uint8)
        labels = np.empty((len(rows), 3, 32, 32), np.uint8)
        for shard, pairs in by_shard.items():
            member = members.get(f"dataset/{shard}")
            if member is None or member.file_size > 256 * 1024 * 1024:
                raise ValueError(f"기존 학습 데이터의 {shard} 파일을 확인하세요.")
            with np.load(io.BytesIO(z.read(member)), allow_pickle=False) as arrays:
                contrast = arrays["contrast"]
                planes = [arrays[key] for key in ("boundary", "valid", "weak")]
                count = len(contrast)
                where, offsets = (np.asarray(values) for values in zip(*pairs))
                if (contrast.shape != (count, 96, 96) or contrast.dtype != np.uint8
                        or any(p.shape != (count, 32, 32) or p.dtype != np.uint8 or p.max() > 1 for p in planes)
                        or offsets.min() < 0 or offsets.max() >= count):
                    raise ValueError(f"기존 학습 데이터 {shard}의 배열 형식을 확인하세요.")
                images[where] = contrast[offsets]
                labels[where] = np.stack(planes, axis=1)[offsets]
    groups = {}
    for row in rows:
        groups[row["group"]] = groups.get(row["group"], 0) + 1
    summary = {"file": archive.name, "sha256": digest.hexdigest(), "train_count": len(rows), "groups": groups,
               "split_lineage": archive_lineage}
    if data.get("version") in ("public-cu-0.4.32", "public-cu-0.4.33"):
        if (any(s["split"] != "train" for s in all_rows) or np.any(labels[:, 0] > labels[:, 1]) or
                np.any(labels[:, 2] > labels[:, 0]) or not labels[:, 0].any()):
            raise ValueError("공개 구리 경계 자료의 학습 분할, 유효 영역과 약한 경계 표시를 확인하세요.")
        summary["version"] = data["version"]
    return (images, labels), summary


def prepare_validation(args, rows):
    limits = tune_size_limits(rows)
    prepared = []
    for i, row in enumerate(rows):
        work = args.run / f"validation-{i}"
        run_rust(args.runner, "prepare", row["path"], work)
        prepared.append(({**row, "size_limits_nm": limits}, work))
        print(f"검증 자료 전처리 {i + 1}/{len(rows)}", flush=True)
    return prepared


def pair_sample(row, work, probability, panel=None, *, links=None, unrefined=None):
    """Use only raw input and ROI for prediction. Apply the review mask to scoring afterwards."""
    from r3_pair import segment
    if row["split"] != "tune":
        raise ValueError("R3 검증은 검증용(tune) 샘플만 사용할 수 있습니다.")
    roi, valid, truth = labeled_region(row)
    raw = read_gray(row["path"] / "image.pgm")
    trace = {"route": "standard"}
    if getattr(links, "cu_profile", None) is not None:
        # Preserve the selected model's full route when scoring a retraining baseline.
        pred = segment(probability, raw, roi, links=links, contrast=read_gray(work/"contrast.pgm"), trace=trace)
        links = None
    else:
        pred = segment(probability, raw, roi)
    weak = optional_mask(row["path"] / "weak.pgm", roi.shape)
    area = pixel_area_nm2(row)

    def score(labels):
        o = grain_overlap(labels, truth, valid)
        values = region_metrics(labels, truth, valid, area, weak=weak, overlap=o)
        values["final_f1"] = values["boundary_f1_2px"]
        if "size_limits_nm" in row:
            values["size_recall"] = size_counts(o, area, row["size_limits_nm"])
        return {"id": row["id"], "die": row["die"], "metrics": values}

    if links is not None:
        from grain_links import refine
        if unrefined is not None:
            unrefined.append(score(pred))
        pred = refine(links, pred, raw, contrast=read_gray(work/"contrast.pgm"), trace=trace)
    if panel:
        for name, labels in (("truth", truth), (panel, pred)):
            folder = work / name
            folder.mkdir(exist_ok=True)
            Image.fromarray((label_boundaries(labels) & valid).astype(np.uint8) * 255).save(folder / "final.pgm")
    return {**score(pred), "inference": trace}


def pair_pass(checks, scorer, preview, name, links=None):
    return [pair_sample(row, work, scorer(read_gray(work / "contrast.pgm")), name if work == preview else None,
                        links=links) for row, work in checks]


def compare_epoch_choices(history, best_epoch):
    """Rank S5 independently, then assess its chosen epoch on the same R3 metric scale."""
    chosen = next(item for item in history if item["epoch"] == best_epoch)
    eligible = [item for item in history if item["s5"]["mean_count_size_error"] is not None]
    other = max(eligible, key=lambda item: selection_rank(item["s5"]), default=None)
    error = chosen["mean_count_size_error"]
    previous = max(history, key=error_rank)
    loss = chosen.get("selection_loss")
    other_loss = other.get("selection_loss") if other else None
    other_error = other["mean_count_size_error"] if other else None
    return {"r3_best_epoch": best_epoch, "s5_best_epoch": other["epoch"] if other else None,
            "error_only_best_epoch": previous["epoch"],
            "r3_loss_at_r3_best": loss, "r3_loss_at_s5_best": other_loss,
            "r3_loss_reduction": other_loss - loss if loss is not None and other_loss is not None else None,
            "r3_error_at_r3_best": error, "r3_error_at_s5_best": other_error,
            "r3_error_reduction": other_error - error if other_error is not None else None,
            "s5_best_is_r3_optimal": (selection_rank(other) == selection_rank(chosen)
                                      if other_error is not None else None)}


def pair_result(run, checks, scorer, baseline, preview, checkpoint, links=None):
    row, work = preview
    trained = pair_pass(checks, scorer, work, "trained", links)
    methods = {"before": summarize(baseline), "trained": summarize(trained)}
    history, best = checkpoint["validation_history"], checkpoint["best_epoch"]
    selected = next(item for item in history if item["epoch"] == best)
    if any(selected[k] != v for k, v in selection_metrics(methods["trained"]).items()):
        raise ValueError("복원한 R3 가중치의 검증 점수가 선택한 epoch과 다릅니다. 저장을 중단합니다.")
    panels = ["truth", "before", "trained"]
    overlay(work, row, panels)
    shutil.copyfile(work / "overlay.png", run / "validation-overlay.png")
    return {"count": len(checks), "dies": methods["trained"]["dies"], "methods": methods,
            "paired_ecd": paired_ecd(baseline, trained), "postprocessing": PAIR_MODE,
            "threshold": None, "before_threshold": None, "pair_threshold": selected["pair_threshold"],
            "pair_refinement": checkpoint.get("pair_refinement", "none"),
            "selection_criterion": PAIR_SELECTION, "epoch_comparison": compare_epoch_choices(history, best),
            "overlay": panels, "overlay_sample": row["id"]}


def validate_window(args, prepared, scorer, before_threshold, calibrated=False, *, select_epoch=False,
                    pair_threshold=None, links=None):
    """Keep full-resolution predictions and ground truth for one validation image at a time."""
    print("검증 점수 계산 중", flush=True)
    canny, baseline, pair_rows, unrefined = [], [], [], []
    thresholds = sorted(set(VALIDATION_THRESHOLDS) | ({before_threshold} if before_threshold is not None else set()))
    def token(t):
        # Keep old panel names and preserve the exact value of a user checkpoint's additional cutoff.
        return f"{t:.2f}" if t in VALIDATION_THRESHOLDS else str(t)
    scores = {t: [] for t in thresholds}
    for row, work in prepared:
        score = scorer(read_gray(work / "contrast.pgm"))
        if pair_threshold is not None:
            pair_rows.append(pair_sample(row, work, score, links=links, unrefined=unrefined))
        reference = reference_for(args.runner, row, work)
        if calibrated and (reference[1] is None or not reference[1][1].any()):
            raise ValueError("각 검증용(tune) 샘플에 유효한 Cu 영역과 grain 번호 지도가 필요합니다.")
        if not select_epoch:
            canny.append(evaluate(args.runner, row, work, "canny-40", "canny", 40, reference))
            if before_threshold is not None:
                baseline.append(evaluate(args.runner, row, work, "before", "mask", work / "before-input.pgm", reference))
        for t in thresholds:
            scores[t].append(nn_score(args, row, work, "trained-" + token(t), t, score, reference, calibrated))
        del score, reference
    by_threshold = {t: summarize(items) for t, items in scores.items()}
    # Ties keep the threshold closest to the starting DS U-Net threshold (0.5 for a model trained from scratch).
    centre = before_threshold if before_threshold is not None else 0.5
    def rank(t):
        return (*selection_rank(selection_metrics(by_threshold[t])), -abs(t - centre))
    selected = max(thresholds, key=rank)
    if select_epoch:
        s5 = {"threshold": selected, **selection_metrics(by_threshold[selected]),
              "postprocessing": "runner-default-S5", "selection_criterion": COMPANY_SELECTION}
        if pair_threshold is not None:
            metrics = selection_metrics(summarize(pair_rows))
            policy = "none"
            diagnostics = {}
            if unrefined:
                from grain_links import POLICY
                original = selection_metrics(summarize(unrefined))
                # Choose a single mode across all tune fields. Never switch per image using its labels.
                if selection_rank(metrics) > selection_rank(original):
                    policy = POLICY
                    diagnostics["without_refinement"] = original
                else:
                    diagnostics["with_refinement"] = metrics
                    metrics = original
            routes = [s["inference"]["route"] for s in pair_rows]
            diagnostics["refinement_routes"] = {key: routes.count(key) for key in sorted(set(routes))}
            return {"pair_threshold": pair_threshold, "pair_refinement": policy, **metrics, **diagnostics,
                    "postprocessing": PAIR_MODE, "selection_criterion": PAIR_SELECTION, "s5": s5}
        return s5
    methods = {"canny": summarize(canny), "trained": by_threshold[selected]}
    panels = ["truth", "canny-40", "trained-" + token(selected)]
    if before_threshold is not None:
        methods["before"] = summarize(baseline)
        panels.insert(2, "before")
    row, work = max(prepared, key=lambda item: np.count_nonzero(read_gray(item[0]["path"] / "roi.pgm")))
    panels = [name for name in panels if (work / name / "final.pgm").is_file()]
    overlay(work, row, panels)
    shutil.copyfile(work / "overlay.png", args.run / "validation-overlay.png")
    return {"count": len(prepared), "dies": len({row["die"] for row, _ in prepared}), "threshold": selected,
            "paired_ecd": paired_ecd(baseline or canny, scores[selected]),
            "before_threshold": before_threshold, "methods": methods, "postprocessing": "runner-default-S5",
            "selection_criterion": COMPANY_SELECTION,
            "thresholds": {token(t): by_threshold[t] for t in thresholds},
            "overlay": panels, "overlay_sample": row["id"]}


def train_from_window(args):
    import torch
    if not torch.cuda.is_available():
        raise RuntimeError("CUDA GPU를 사용할 수 없습니다. CUDA용 PyTorch 환경을 확인하세요.")
    request = json_read(args.dataset)
    if "manifest" in request:
        manifest_path = Path(request["manifest"])
        source, rows = validate_manifest(manifest_path, json_read(manifest_path), require_all_splits=False)
    else:
        entries, sources = [], set()
        archives = ([Path(request["archive"])] if "archive" in request else
                    [args.run / f"input-{i}.zip" for i in range(request["zip_count"])])
        registry = SampleRegistry()
        for i, archive in enumerate(archives):
            for source, row in unpack_reviewed_zip(archive, args.run / f"sample-{i}", include_test=False, registry=registry):
                sources.add(source)
                entries.append(row)
        if len(sources) != 1:
            raise ValueError("실측 자료와 합성 자료는 따로 학습하세요.")
        # ZIP directories were extracted under --run even if the request JSON lives elsewhere.
        source, rows = validate_manifest(args.run / args.dataset.name, {"source": sources.pop(), "samples": entries},
                                         require_all_splits=False)
    training = [row for row in rows if row["split"] == "train"]
    validation = [row for row in rows if row["split"] == "tune"]
    if not training:
        raise ValueError("학습용(train)으로 저장한 샘플이 한 개 이상 필요합니다.")
    if not validation:
        raise ValueError("훈련과 독립된 검증용(tune) 샘플이 필요합니다.")
    if args.existing_dataset and not (args.ds_checkpoint or (args.ds_base and args.ds_head)):
        raise ValueError("기존 학습자료는 DS 또는 ConvNeXt 전이학습에서만 지원합니다.")
    existing, existing_summary = (read_existing_patches(args.existing_dataset, bundled="microscope" if request.get("public_cu") else False)
                                  if args.existing_dataset
                                  else (None, None))
    split_history = merge(lineage(rows), existing_summary.pop("split_lineage") if existing_summary else {})
    gpu = torch.cuda.get_device_name(0)
    print(f"{gpu} · 훈련 {len(training)}개 · 검증 {len(validation)}개 · {args.epochs} epochs", flush=True)
    if existing_summary:
        draws = len(training) * 8
        if existing_summary.get("version") in ("public-cu-0.4.32", "public-cu-0.4.33"):
            draws = min(len(training) * 2, existing_summary["train_count"])
        existing_summary["draws_per_epoch"] = draws
        print(f"기존 자료 {existing_summary['train_count']}개 중 매 epoch {draws}개를 훈련에만 사용합니다.", flush=True)
    initial = None
    if args.ds_checkpoint:
        from grain_annotation import trained_model
        initial = trained_model(args.ds_checkpoint, "cuda", fingerprint=True)
        model = initial[0]
        split_history = merge(model.split_lineage, split_history)
        check_held_out(model, [r for r in rows if r["split"] == "test"])
    prepared = []
    for i, row in enumerate(training):
        # Output paths are independent of filenames or IDs in a user-provided manifest.
        item = {**row, "id": f"prepared-{i}"}
        run_rust(args.runner, "prepare", row["path"], args.run / item["id"])
        prepared.append(item)
        print(f"전처리 {i + 1}/{len(training)}", flush=True)
    checks = prepare_validation(args, validation)
    before = pair_threshold = None
    if args.ds_checkpoint or (args.ds_base and args.ds_head):
        import sys
        sys.path.insert(0,str(Path(__file__).resolve().parent))
        from grain_annotation import boundary_mask, boundary_scores, starting_model, trained_model, train as train_ds
        if initial is not None:
            model, before = initial
            del initial
        else:
            model, before = starting_model(args.ds_base, args.ds_head)
        model.split_lineage = split_history
        identities = getattr(model, "development_identity_sha256", None) or {}
        def identity_list(key, values):
            return sorted(set(identities.get(key, ())) |
                          {hashlib.sha256(str(v).encode("utf-8")).hexdigest() for v in values})
        development = training + validation
        model.development_identity_sha256 = {
            "dies": identity_list("dies", (r["die"] for r in development)),
            "originals": identity_list("originals", (r.get("original", r["die"]) for r in development)),
        }
        if getattr(model, "pair_compatible", False):
            from r3_pair import default_model
            pair_threshold = default_model()["pair_threshold"]
            print(f"R3 DS 영역 쌍 병합 {pair_threshold:g} 고정 · S5는 epoch 비교용", flush=True)
            preview = max(checks, key=lambda item: np.count_nonzero(read_gray(item[0]["path"] / "roi.pgm")))
            baseline = pair_pass(checks, lambda gray: boundary_scores(model, gray), preview[1], "before",
                                 getattr(model, "grain_links", None))
        else:
            for row, work in checks:
                roi = read_gray(row["path"] / "roi.pgm") != 0
                mask = boundary_mask(model, read_gray(work / "contrast.pgm"), roi, before)
                Image.fromarray(mask.astype(np.uint8) * 255).save(work / "before-input.pgm")
                del mask, roi
        def select_epoch(net):
            return validate_window(args, checks, lambda gray: boundary_scores(net, gray), before,
                                   calibrated=True, select_epoch=True, pair_threshold=pair_threshold,
                                   links=getattr(net, "grain_links", None))
        model, checkpoint = train_ds(args, prepared, args.ds_base, args.ds_head, starting=(model, before),
                                     existing=existing, validate_epoch=select_epoch, supplement=existing_summary)
        loss = checkpoint["loss"]
        scorer = lambda gray: boundary_scores(model, gray)
        calibrated = True
        architecture = "ConvNeXt-T U-Net" if getattr(model, "encoder_name", None) == "convnext_tiny" else "DS U-Net"
    else:
        def select_unet(net):
            return validate_window(args, checks, lambda gray: probability(net, gray, torch), None,
                                   select_epoch=True)
        model, checkpoint = train_unet(args, prepared, torch, validate_epoch=select_unet)
        loss = checkpoint["loss"]
        scorer = lambda gray: probability(model, gray, torch)
        calibrated = False
        architecture = "U-Net"
    if pair_threshold is not None:
        result = pair_result(args.run, checks, scorer, baseline, preview, checkpoint, getattr(model, "grain_links", None))
        checkpoint["pair_threshold"] = pair_threshold
    else:
        result = validate_window(args, checks, scorer, before, calibrated)
        selected = checkpoint["validation_history"][checkpoint["best_epoch"]-1]
        restored = selection_metrics(result["methods"]["trained"])
        if selected["threshold"] != result["threshold"] or any(selected[k] != v for k, v in restored.items()):
            raise ValueError("복원한 S5 가중치의 검증 점수가 선택한 epoch과 다릅니다. 저장을 중단합니다.")
        checkpoint["threshold"] = result["threshold"]
    checkpoint["state_dict"] = model.cpu().state_dict()
    del scorer, model
    checkpoint["split_lineage"] = split_history
    checkpoint["validation"] = {k: v for k, v in result.items() if k not in ("thresholds", "overlay", "overlay_sample")}
    with args.runner.open("rb") as runner_file:
        checkpoint["preprocessing_runner_sha256"] = hashlib.file_digest(runner_file, "sha256").hexdigest()
    save_checkpoint(torch, checkpoint, args.run / "unet.pt")
    with (args.run / "unet.pt").open("rb") as saved_model:
        model_hash = hashlib.file_digest(saved_model, "sha256").hexdigest()
    json_write(args.run / "training-result.json", {"model": "unet.pt", "architecture":architecture, "source": source, "gpu": gpu,
               "model_sha256": model_hash,
               "best_epoch": checkpoint.get("best_epoch"), "validation_history": checkpoint.get("validation_history", []),
               "pair_refinement": checkpoint.get("pair_refinement"), "link_loss": checkpoint.get("link_loss"),
               "texture_limits": checkpoint.get("texture_limits"),
               "selection_criterion": checkpoint.get("selection_criterion"),
               "starting_checkpoint_sha256": checkpoint.get("starting_checkpoint_sha256"),
               "checkpoint_architecture": checkpoint.get("architecture"), "preprocessing": checkpoint.get("preprocessing"),
               "preprocessing_runner_sha256": checkpoint.get("preprocessing_runner_sha256"),
               "threshold_policy": checkpoint.get("threshold_policy"),
               "epochs": args.epochs, "seed": args.seed, "loss": loss, "train_count": len(training),
               "validation_count": len(validation), "existing_dataset": existing_summary, "validation": result,
               "sample_ids": [row["id"] for row in training]})


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("stage", choices=("index", "prepare", "gpu", "window"))
    parser.add_argument("--runner", type=Path)
    parser.add_argument("--ds-base", type=Path)
    parser.add_argument("--ds-head", type=Path)
    parser.add_argument("--ds-checkpoint", type=Path)
    parser.add_argument("--existing-dataset", type=Path,
                        help="published centerline patch ZIP whose train split joins DS U-Net training only")
    parser.add_argument("--dataset", type=Path, required=True)
    parser.add_argument("--run", type=Path)
    parser.add_argument("--epochs", type=int, default=12)
    parser.add_argument("--batch", type=int, default=8)
    parser.add_argument("--seed", type=int, default=20261201)
    parser.add_argument("--watch-parent", action="store_true")
    args = parser.parse_args()
    if args.ds_checkpoint is not None and args.stage != "window":
        parser.error("--ds-checkpoint requires the window transfer-training stage")
    if args.watch_parent:
        import threading
        def stop_on_parent_exit():
            # The supervising EXE owns the only write end, including when using a Windows venv.
            try:
                while os.read(0, 1):
                    pass
            except OSError:
                pass
            os._exit(1)
        threading.Thread(target=stop_on_parent_exit, daemon=True).start()
    if args.stage == "index":
        index_reviewed_samples(args.dataset.resolve())
        return
    if args.runner is None or args.run is None:
        parser.error("--runner and --run are required for prepare and gpu")
    if args.epochs < 1 or args.batch < 1:
        parser.error("epochs and batch must be positive")
    if args.existing_dataset and not (args.ds_checkpoint or (args.ds_base and args.ds_head)):
        parser.error("--existing-dataset requires DS U-Net starting weights")
    args.runner, args.dataset, args.run = (path.resolve() for path in (args.runner, args.dataset, args.run))
    if args.stage == "window":
        train_from_window(args)
        return
    source, rows = manifest(args.dataset)
    if any(args.run.is_relative_to(row["path"]) or row["path"].is_relative_to(args.run) for row in rows):
        parser.error("run outputs must be separate from the input sample directories")
    if args.stage == "prepare":
        prepare(args, rows)
    else:
        if (args.run / "frozen.json").exists():
            parser.error("run already evaluated or opened the held-out split, use a new run directory")
        finish(args, source, rows)


if __name__ == "__main__":
    main()
