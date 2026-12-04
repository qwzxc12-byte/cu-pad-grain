"""Paper-style synthetic Cu channeling-contrast tiles whose statistics come from reviewed real tiles.

Geometry follows Zhao et al. 2026 (Lloyd-relaxed Voronoi grains with curved boundaries, drawn large and averaged
down), with Cu twin bands added. Each sample copies the measured statistics of one randomly chosen labeled training
tile: intercept and aspect, neighbour contrast, noise level and correlation, edge blur, shading, lamellar orientation,
voids and JPEG compression. Boundaries whose contrast-to-noise ratio is below what reviewers ever traced are left
unlabeled, matching the visible-boundary labeling protocol.
"""
import argparse
import io
import subprocess
import tempfile
from pathlib import Path

import cv2
import numpy as np
from PIL import Image
from scipy import ndimage
from scipy.spatial import cKDTree
from skimage.morphology import skeletonize

from common192 import ROOT, RUNNER, gray, read_json, write_json

SIZE = 192
CANVAS = 224
MARGIN = (CANVAS - SIZE) // 2
SCALE = 4
LAMELLAR_COHERENCE = 0.45
HEX_INTERCEPT = 0.844  # mean intercept of a hexagonal cell divided by the square root of its area


def labels_from_seeds(seeds, xy, aspect, angle):
    t = np.radians(angle)
    rot = np.array([[np.cos(t), np.sin(t)], [-np.sin(t), np.cos(t)]])
    stretch = np.array([1 / np.sqrt(aspect), np.sqrt(aspect)])
    return cKDTree((seeds @ rot.T) * stretch).query((xy @ rot.T) * stretch)[1]


def grains(rng, count, aspect, angle, wobble):
    """Lloyd-relaxed Voronoi grain IDs on the 4x canvas with smoothly curved boundaries."""
    side = CANVAS
    seeds = rng.uniform(-0.1 * side, 1.1 * side, size=(count, 2))
    yy, xx = np.mgrid[0:side, 0:side] + 0.5
    coarse = np.stack([xx.ravel(), yy.ravel()], 1)
    for _ in range(3):
        ids = labels_from_seeds(seeds, coarse, aspect, angle)
        weight = np.bincount(ids, minlength=count)
        moved = weight > 0
        seeds[moved, 0] = np.bincount(ids, coarse[:, 0], count)[moved] / weight[moved]
        seeds[moved, 1] = np.bincount(ids, coarse[:, 1], count)[moved] / weight[moved]
    fine = (np.mgrid[0:side * SCALE, 0:side * SCALE] + 0.5) / SCALE
    shift = []
    for _ in range(2):
        field = cv2.resize(rng.normal(size=(9, 9)).astype(np.float32), (side * SCALE, side * SCALE),
                           interpolation=cv2.INTER_CUBIC)
        shift.append(field * wobble)
    xy = np.stack([(fine[1] + shift[0]).ravel(), (fine[0] + shift[1]).ravel()], 1)
    return labels_from_seeds(seeds, xy, aspect, angle).reshape(side * SCALE, side * SCALE)


def add_bands(rng, ids, chosen, angle_of, spacing_of, single):
    """Split chosen grains into twin bands. single=True inserts one annealing-twin band per grain."""
    side = ids.shape[0]
    yy, xx = np.mgrid[0:side, 0:side] / SCALE
    band = np.zeros_like(ids)
    for g in chosen:
        inside = ids == g
        if inside.sum() < 64 * SCALE * SCALE:
            continue
        t = np.radians(angle_of(g))
        s = (-xx[inside] * np.sin(t) + yy[inside] * np.cos(t))
        lo, hi = s.min(), s.max()
        if single:
            width = spacing_of(g)
            start = rng.uniform(lo, max(lo, hi - width))
            band[inside] = ((s >= start) & (s < start + width)).astype(band.dtype)
        else:
            edges = [lo + rng.uniform(0, spacing_of(g))]
            while edges[-1] < hi:
                edges.append(edges[-1] + spacing_of(g) * rng.lognormal(0, 0.45))
            band[inside] = np.searchsorted(np.array(edges), s)
    return band


def adjacency(ids):
    pairs = set()
    for a, b in ((ids[:, 1:], ids[:, :-1]), (ids[1:], ids[:-1])):
        diff = a != b
        pairs.update(zip(a[diff].tolist(), b[diff].tolist()))
    return {(min(p), max(p)) for p in pairs}


def assign_grays(rng, ids, record):
    """Walk the grain adjacency graph and step gray levels by measured neighbour contrasts."""
    low, high = record["gray_low"], record["gray_high"]
    steps = np.array([d for d, _ in record["pairs"]] or [20.0])
    unique = np.unique(ids)
    neighbours = {g: [] for g in unique}
    for a, b in adjacency(ids[::SCALE, ::SCALE]):
        neighbours[a].append(b)
        neighbours[b].append(a)
    grays = {}
    for start in rng.permutation(unique):
        if start in grays:
            continue
        grays[start] = rng.choice(record["region_gray"]) if record["region_gray"] else (low + high) / 2
        queue = [start]
        while queue:
            g = queue.pop(0)
            for n in rng.permutation(neighbours[g]):
                if n in grays:
                    continue
                value = grays[g] + rng.choice([-1, 1]) * rng.choice(steps)
                if not low <= value <= high:
                    value = 2 * grays[g] - value
                grays[n] = float(np.clip(value, low, high))
                queue.append(n)
    return grays, steps


def noise_field(rng, rho, sigma):
    white = rng.normal(size=(CANVAS, CANVAS))
    corr = np.sqrt(-1 / (4 * np.log(rho))) if 0.05 < rho < 0.95 else 0.0
    field = ndimage.gaussian_filter(white, corr) if corr > 0 else white
    high = field - ndimage.gaussian_filter(field, 3)
    return field * sigma / max(1.4826 * np.median(np.abs(high)), 1e-6)


def sample(rng, record, calibration):
    ih, iv = record["intercept_h"], record["intercept_v"]
    lamellar = record["coherence"] > LAMELLAR_COHERENCE
    if lamellar:
        line = record["line_angle"] + rng.normal(0, 4)
        spacing, width = max(3.0, min(ih, iv)), max(12.0, max(ih, iv))
        aspect = rng.uniform(2.0, 4.0)
        count = int(np.clip(1.44 * CANVAS ** 2 / (width ** 2 * aspect), 3, 400))
        ids = grains(rng, count, aspect, line + 90, 0.06 * width)
        band = add_bands(rng, ids, np.unique(ids), lambda g: line + rng.normal(0, 3), lambda g: spacing, False)
    else:
        mean = np.sqrt(ih * iv)
        aspect = float(np.clip(max(ih, iv) / max(min(ih, iv), 1), 1, 3))
        count = int(np.clip(1.44 * CANVAS ** 2 / (mean / HEX_INTERCEPT) ** 2, 3, 600))
        ids = grains(rng, count, aspect, 0 if ih >= iv else 90, 0.12 * mean)
        twinned = [g for g in np.unique(ids) if rng.random() < 0.3]
        band = add_bands(rng, ids, twinned, lambda g: rng.uniform(0, 180), lambda g: rng.uniform(0.15, 0.4) * mean, True)
    grays, steps = assign_grays(rng, ids, record)
    lookup = np.zeros(ids.max() + 1)
    lookup[list(grays)] = list(grays.values())
    twin_step = rng.choice([-1, 1], size=lookup.size) * rng.choice(steps, size=lookup.size)
    image4 = lookup[ids] + np.where(band % 2 == 1, twin_step[ids], 0)
    image4 = np.clip(image4, record["gray_low"], record["gray_high"])
    final_ids = ids * 4096 + band
    image = image4.reshape(CANVAS, SCALE, CANVAS, SCALE).mean((1, 3))
    shading = cv2.resize(rng.normal(size=(7, 7)).astype(np.float32), (CANVAS, CANVAS), interpolation=cv2.INTER_CUBIC)
    image += shading * record["shading"]
    image = ndimage.gaussian_filter(image, max(record["blur"] - 0.4, 0.2))
    noise = record["noise"]
    image += noise_field(rng, record["rho"], noise)
    if rng.random() < 0.25:
        streak = ndimage.gaussian_filter1d(rng.normal(size=CANVAS), 1.0) * 0.8 * noise
        image += streak[None, :] * ndimage.gaussian_filter1d(rng.uniform(0.3, 1.0, CANVAS), 20)[:, None]
    if rng.random() < 0.2:
        for _ in range(rng.integers(1, 4)):
            p0, p1 = rng.uniform(0, CANVAS, 2), rng.uniform(0, CANVAS, 2)
            scratch = np.zeros((CANVAS, CANVAS), np.float32)
            cv2.line(scratch, tuple(map(int, p0)), tuple(map(int, p1)), 1.0, 1, cv2.LINE_AA)
            image += scratch * rng.choice([-1, 1]) * rng.uniform(1.5, 3) * noise
    cu = np.ones((CANVAS, CANVAS), bool)
    had_voids = record["non_cu"] > 0.01 and record["void_gray"] is not None
    if rng.random() < (0.5 if had_voids else 0.05):
        void_gray = record["void_gray"] if record["void_gray"] is not None else record["gray_low"] * 0.5
        for _ in range(rng.integers(1, 5)):
            center = tuple(int(v) for v in rng.uniform(0, CANVAS, 2))
            axes = tuple(int(v) for v in rng.uniform(2, 8, 2))
            blob = np.zeros((CANVAS, CANVAS), np.uint8)
            cv2.ellipse(blob, center, axes, rng.uniform(0, 180), 0, 360, 1, -1)
            cu &= blob == 0
        image = np.where(cu, image, void_gray + noise_field(rng, record["rho"], noise))
    image = np.clip(image, 0, 255).astype(np.uint8)
    if record["jpeg"]:
        buffer = io.BytesIO()
        Image.fromarray(image).save(buffer, "JPEG", quality=int(rng.integers(70, 96)))
        image = np.array(Image.open(buffer))
    # Labels: 4x boundary pixels with the neighbour contrast, pooled to 1x and thinned to centerlines.
    contrast4 = np.zeros(final_ids.shape, np.float32)
    for axis in (0, 1):
        a = final_ids
        b = np.roll(final_ids, -1, axis=axis)
        diff = np.abs(image4 - np.roll(image4, -1, axis=axis)) * (a != b)
        contrast4 = np.maximum(contrast4, diff)
    pooled = contrast4.reshape(CANVAS, SCALE, CANVAS, SCALE).max((1, 3))
    edge = (final_ids != np.roll(final_ids, -1, 0)) | (final_ids != np.roll(final_ids, -1, 1))
    edge = edge.reshape(CANVAS, SCALE, CANVAS, SCALE).any((1, 3))
    centre = skeletonize(edge)
    cnr = ndimage.maximum_filter(pooled, 3) / max(noise, 0.5)
    boundary = centre & (cnr >= calibration["visible_cnr"]) & cu
    weak = boundary & (cnr < calibration["weak_cnr"])
    return image, cu, boundary, weak


def prepare(image, cu, work):
    source = work / "input"
    source.mkdir(parents=True, exist_ok=True)
    Image.fromarray(image).save(source / "image.pgm")
    Image.fromarray(cu.astype(np.uint8) * 255).save(source / "roi.pgm")
    (source / "sample.json").write_text('{"px_w_nm": 1.0, "px_h_nm": 1.0}', encoding="utf-8")
    subprocess.run([str(RUNNER), "prepare", str(source), str(work)], check=True, stdout=subprocess.DEVNULL)
    return gray(work / "contrast.pgm")


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("split", choices=("train", "val"))
    parser.add_argument("count", type=int)
    parser.add_argument("--seed", type=int, default=20261203)
    parser.add_argument("--shard", type=int, default=250)
    parser.add_argument("--calibration", default="calibration.json")
    parser.add_argument("--out", default="synthetic", help="output folder under label192")
    args = parser.parse_args()
    calibration = read_json(ROOT / args.calibration)
    records = [r for r in calibration["records"] if r["boundary_px"] > 0]
    rng = np.random.default_rng(args.seed + (0 if args.split == "train" else 1_000_000))
    out = ROOT / args.out
    out.mkdir(exist_ok=True)
    crop = slice(MARGIN, MARGIN + SIZE)
    batch, log = {k: [] for k in ("contrast", "raw", "boundary", "weak", "valid")}, []
    shard = 0
    with tempfile.TemporaryDirectory(prefix="synth192-") as scratch:
        for index in range(args.count):
            record = records[rng.integers(len(records))]
            image, cu, boundary, weak = sample(rng, record, calibration)
            contrast = prepare(image, cu, Path(scratch) / f"{index % 4}")
            for key, value in (("contrast", contrast), ("raw", image), ("boundary", boundary), ("weak", weak),
                               ("valid", cu)):
                batch[key].append(value[crop, crop].astype(np.uint8))
            log.append({"index": index, "template": record["tile"]})
            if len(batch["raw"]) == args.shard or index == args.count - 1:
                np.savez_compressed(out / f"{args.split}-{shard:02d}.npz", **{k: np.stack(v) for k, v in batch.items()})
                batch = {k: [] for k in batch}
                shard += 1
                print(f"{args.split} {index + 1}/{args.count}", flush=True)
    write_json(out / f"{args.split}-templates.json", log)


if __name__ == "__main__":
    main()

