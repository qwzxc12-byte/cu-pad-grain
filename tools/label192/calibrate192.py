"""Measure grain geometry, contrast, noise and blur on reviewed training tiles for the synthetic generator."""
import argparse

import numpy as np
from scipy import ndimage

from common192 import ROOT, final_role, gray, read_json, split_tiles, tile_labels, write_json

# Offsets used to find the two regions on either side of a boundary pixel.
SIDES = [(2, 0), (0, 2), (2, 2), (2, -2), (3, 0), (0, 3)]


def intercept(boundary, valid, axis):
    """Mean linear intercept in px along rows (axis=1) or columns (axis=0) inside valid pixels."""
    b, v = (boundary & valid, valid) if axis == 1 else ((boundary & valid).T, valid.T)
    starts = b & ~np.pad(b, ((0, 0), (1, 0)))[:, :-1]
    n = int(starts.sum())
    return float(v.sum() / n) if n else float(2 * max(b.shape))


def tile_stats(tile, role):
    raw = gray(ROOT / "tiles" / tile / "raw.png").astype(np.float32)
    lab = tile_labels(tile, role)
    boundary, weak, valid, cu = lab["boundary"], lab["weak"], lab["valid"], lab["cu"]
    interior = valid & ~ndimage.binary_dilation(boundary)
    regions, n = ndimage.label(interior)
    ids = np.arange(1, n + 1)
    area = ndimage.sum(np.ones_like(raw), regions, ids) if n else np.zeros(0)
    median = np.asarray(ndimage.median(raw, regions, ids)) if n else np.zeros(0)
    core = ndimage.binary_erosion(interior, iterations=2)
    residual = raw - ndimage.gaussian_filter(raw, 3)
    values = residual[core]
    noise = float(1.4826 * np.median(np.abs(values - np.median(values)))) if values.size > 200 else 3.0
    shifted = core[:, 1:] & core[:, :-1]
    a, b = residual[:, 1:][shifted], residual[:, :-1][shifted]
    rho = float(np.corrcoef(a, b)[0, 1]) if a.size > 200 else 0.3
    # Contrast of each adjacent region pair, measured from the region medians on either side of boundary pixels.
    ys, xs = np.nonzero(boundary & valid)
    pair_px, pair_weak = {}, {}
    h, w = raw.shape
    for dx, dy in SIDES:
        y1, x1, y2, x2 = ys + dy, xs + dx, ys - dy, xs - dx
        ok = (y1 >= 0) & (y1 < h) & (x1 >= 0) & (x1 < w) & (y2 >= 0) & (y2 < h) & (x2 >= 0) & (x2 < w)
        r1 = np.zeros_like(ys)
        r2 = np.zeros_like(ys)
        r1[ok], r2[ok] = regions[y1[ok], x1[ok]], regions[y2[ok], x2[ok]]
        for i in np.flatnonzero((r1 > 0) & (r2 > 0) & (r1 != r2)):
            key = (min(r1[i], r2[i]), max(r1[i], r2[i]))
            pair_px[key] = pair_px.get(key, 0) + 1
            pair_weak[key] = pair_weak.get(key, 0) + int(weak[ys[i], xs[i]])
    pairs = []
    for (p, q), count in pair_px.items():
        if count >= 6 and area[p - 1] >= 20 and area[q - 1] >= 20:
            pairs.append([float(abs(median[p - 1] - median[q - 1])), bool(pair_weak[(p, q)] > count / 2)])
    grad = ndimage.gaussian_gradient_magnitude(raw, 0.8)
    strong_px = boundary & valid & ~weak
    steps = [d for d, is_weak in pairs if not is_weak and d > max(10.0, 3 * noise)]
    blur = 1.2
    if steps and strong_px.sum() > 20:
        blur = float(np.clip(np.median(steps) / (np.sqrt(2 * np.pi) * np.median(grad[strong_px])), 0.5, 4.0))
    low = ndimage.gaussian_filter(raw, 5)
    shading = []
    for r in np.flatnonzero(area >= 200) + 1:
        inside = core & (regions == r)
        if inside.sum() > 50:
            shading.append(float(np.std(low[inside])))
    smooth = ndimage.gaussian_filter(boundary.astype(np.float32), 2)
    gy, gx = np.gradient(smooth)
    jxx, jyy, jxy = (gx * gx).sum(), (gy * gy).sum(), (gx * gy).sum()
    coherence = float(np.hypot(jxx - jyy, 2 * jxy) / max(jxx + jyy, 1e-9))
    # Gradient direction is normal to the boundary lines. Store the line direction in degrees.
    line_angle = float((np.degrees(0.5 * np.arctan2(2 * jxy, jxx - jyy)) + 90) % 180)
    meta = read_json(ROOT / "tiles" / tile / "meta.json")
    cu_values = raw[cu]
    return dict(
        tile=tile, doi=meta["doi"], intercept_h=intercept(boundary, valid, 1), intercept_v=intercept(boundary, valid, 0),
        regions=int((area >= 20).sum()), gray_low=float(np.percentile(cu_values, 2)), gray_high=float(np.percentile(cu_values, 98)),
        region_gray=[float(v) for v in median[area >= 20]], pairs=pairs, noise=noise, rho=rho, blur=blur,
        shading=float(np.median(shading)) if shading else 2.0, coherence=coherence, line_angle=line_angle,
        non_cu=float((~cu).mean()), void_gray=float(np.median(raw[~cu])) if (~cu).sum() > 30 else None,
        jpeg=meta["source_path"].lower().endswith((".jpg", ".jpeg")),
        boundary_px=int(boundary.sum()), weak_px=int(weak.sum()))


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("--split", default="train", help="reviewed tiles to measure, for example train+train_add")
    parser.add_argument("--out", default="calibration.json")
    args = parser.parse_args()
    from grain_splits import check_label_splits
    check_label_splits(ROOT, [("train", args.split)])
    records = []
    for tile in split_tiles(args.split):
        role = final_role(tile)
        if role:
            records.append(tile_stats(tile, role))
    cnr = [(d / max(r["noise"], 0.5), wk) for r in records for d, wk in r["pairs"]]
    weak_cnr = np.array([c for c, wk in cnr if wk])
    strong_cnr = np.array([c for c, wk in cnr if not wk])
    all_cnr = np.array([c for c, _ in cnr])
    # Weak if the contrast-to-noise ratio is below the value that best separates the reviewers' weak and strong flags.
    candidates = np.percentile(all_cnr, np.arange(2, 80))
    def balanced(t):
        return ((weak_cnr < t).mean() if weak_cnr.size else 0) + ((strong_cnr >= t).mean() if strong_cnr.size else 0)
    weak_threshold = float(max(candidates, key=balanced)) if weak_cnr.size and strong_cnr.size else float(np.percentile(all_cnr, 20))
    calibration = dict(
        tiles=len(records), visible_cnr=float(np.percentile(all_cnr, 3)), weak_cnr=weak_threshold,
        weak_pair_fraction=float(weak_cnr.size / max(all_cnr.size, 1)),
        lamellar_fraction=float(np.mean([r["coherence"] > 0.45 for r in records])), records=records)
    write_json(ROOT / args.out, calibration)
    print({k: v for k, v in calibration.items() if k != "records"})


if __name__ == "__main__":
    main()

