"""Learn whether to keep visible interfaces in microscope images.

Only original training tiles and the new annotated training tiles are sampled.
This is supervised by coverage of reviewed centrelines, not inferred instance IDs.
"""
import argparse
import hashlib
import io
import json
from pathlib import Path
import sys
import time
import zipfile

import numpy as np
from scipy import ndimage
from scipy.optimize import minimize
from scipy.special import expit

sys.path.insert(0, str(Path(__file__).resolve().parent))
from grain_nn import read_gray
from r3_pair import default_model
from r3_pair.model import RegionGraph, merge_sequence
from r3_pair.regions import field_context, run_lines, watershed_regions


def training_examples(work, control):
    from train_cu_decoder import batches, ADD
    import cv2
    inp, masks, historical, ids, dev = batches(work, control)
    from label192 import common192 as original
    if historical != 109:
        raise ValueError("Check historical data")
    samples = []
    for tile in original.split_tiles("train+train_add"):
        if original.final_role(tile) is None:
            continue
        meta = original.read_json(work/"tiles"/tile/"meta.json")
        root = work/"fields"/meta["field"]
        a, b = original.read_json(root/"field.json")["xywh"][:2]
        x, y, w, h = meta["source_xywh"]
        raw = read_gray(root/"input/image.pgm")[y-b:y-b+h, x-a:x-a+w]
        samples.append((tile, meta["doi"], raw.copy()))
    if not control:
        with zipfile.ZipFile(ADD) as z:
            manifest = json.loads(z.read("dataset/manifest.json"))
            by_key = {k["id"]: k["doi"] for k in manifest["parents"]}
            for t in manifest["training_tiles"]:
                image = np.load(io.BytesIO(z.read("fields/"+t["parent"]+".npy")), allow_pickle=False)
                x, y, w, h = t["field_xywh"]
                r = t["factor"]
                raw = image[y:y+h, x:x+w]
                if r > 1:
                    raw = cv2.resize(raw, (w//r, h//r), interpolation=cv2.INTER_AREA)
                samples.append((t["name"], by_key[t["parent"]], raw.copy()))
    if len(samples) != len(inp):
        raise ValueError("Unmatched training images and masks")
    for (tile, doi, raw), gray, mask in zip(samples, inp, masks, strict=True):
        h, w = raw.shape
        yield tile, doi, raw, gray[:h, :w], mask[:, :h, :w].astype(bool)


def cache(args):
    import torch
    from train_cu_decoder import R3, R3_DS_SHA256
    from grain_annotation import boundary_scores, trained_model
    from grain_finetune_s4 import restore

    start = time.monotonic()
    args.out.mkdir(parents=True, exist_ok=False)
    if args.device == "cpu":
        torch.set_num_threads(4)
    model, _ = trained_model(R3, args.device, fingerprint=True)
    if model.starting_checkpoint_sha256 != R3_DS_SHA256:
        raise ValueError("Invalid DS base")
    if args.decoder:
        stage = torch.load(args.decoder, map_location="cpu", weights_only=True)
        if stage["config"]["base"] != R3_DS_SHA256 or bool(stage["config"]["additional_archive"]) == args.control:
            raise ValueError("Unmatched DS stage")
        restore(model, stage["decoder"])
        with args.decoder.open("rb") as f:
            source = hashlib.file_digest(f, "sha256").hexdigest()
    else:
        source = R3_DS_SHA256
    index = []
    for j, (name, doi, gray, contrast, mask) in enumerate(training_examples(args.work, args.control)):
        # Discard the uncertain margin for coverage, not for scoring the grayscale field.
        pad = ((24, 24), (24, 24))
        p = boundary_scores(model, np.pad(contrast, pad, mode="reflect"))[24:-24, 24:-24].copy()
        np.savez_compressed(args.out/f"tile-{j}.npz", p=p, gray=gray, mask=mask)
        index.append(dict(id=name, doi=doi, i=j))
        if j % 20 == 0:
            print(j, round(time.monotonic()-start), flush=True)
    info = dict(source=source, control=args.control, samples=index)
    (args.out/"index.json").write_text(json.dumps(info, indent=2), encoding="utf8")
    print(len(index), "training maps", flush=True)


def contacts(p, gray, mask):
    flags = default_model()
    target, valid, weak = mask
    valid = ndimage.binary_erosion(valid, iterations=3, border_value=0)
    disk = ndimage.iterate_structure(ndimage.generate_binary_structure(2, 1), 2)
    near = ndimage.binary_dilation(target, structure=disk).ravel()
    near_w = ndimage.binary_dilation(weak, structure=disk).ravel()
    valid = valid.ravel()
    roi = np.ones_like(p, dtype=bool)
    regions = watershed_regions(p, roi, flags["h"], flags["sigma"])
    graph = RegionGraph(regions, field_context(gray, roi, p, run_lines(p, regions)))
    samples, seen = [], set()
    for stop in (1., .85, .55, .4, .2):
        if stop < 1.:
            merge_sequence(graph, flags, stop)
        for a,b in graph.edges:
            edge = graph.edges[a,b]
            u,v = edge.pix[a],edge.pix[b]
            if len(u) < 4:
                continue
            points = np.minimum(u, v)[valid[u] & valid[v]]
            if len(points) < max(4, .55*len(u)):
                continue
            tag = (a, b, len(u), graph.area[a], graph.area[b])
            if tag in seen:
                continue
            seen.add(tag)
            coverage = float(near[points].mean())
            if .25 < coverage < .65:
                continue
            faint = float(near_w[points].mean())
            # Keep means soft. Very short, weakly covered endpoints have less influence.
            samples.append(np.r_[graph.features((a,b)), stop, len(points), coverage, faint])
    if not samples:
        return np.zeros((0, 40), np.float64)
    return np.stack(samples)


def collect(args):
    index = json.loads((args.out/"index.json").read_text("utf8"))
    records = []
    now = time.monotonic()
    for info in index["samples"]:
        i = info["i"]
        with np.load(args.out/f"tile-{i}.npz", allow_pickle=False) as tile:
            vals = contacts(tile["p"], tile["gray"], tile["mask"])
        records.append(np.column_stack([vals, np.full(len(vals), i)]))
        if i%20 == 0:
            print(i, sum(map(len, records)), round(time.monotonic()-now,1), flush=True)
    dataset = np.concatenate(records)
    np.save(args.out/"features.npy", dataset, allow_pickle=False)
    print(dataset.shape, "coverage", float(dataset[:,38].mean()), flush=True)


def fit(values, weak_weight=1., regularization=.01, balance=1.):
    base = default_model()
    scaled = (values[:, :36]-base["mean"])/base["scale"]
    base_logit = ((scaled@base["coef"].ravel()+base["intercept"][0])*base["calibrator_coef"][0,0]
                  +base["calibrator_intercept"][0])
    at_cutoff = base_logit - np.log(.4/.6)
    stop, count, coverage, weak, tile = values[:, 36:].T
    truth = (coverage < .5).astype(float)
    weights = np.minimum(9., np.sqrt(count))*(1+weak_weight*weak)*(1+(balance-1)*(1-truth))
    # Each tile gets approximately square-root influence by the amount of usable context.
    totals = np.bincount(tile.astype(int), weights=weights)
    weights /= np.sqrt(totals[tile.astype(int)])
    weights /= weights.sum()
    x = np.column_stack([np.clip(scaled, -3, 3), np.ones(len(tile))])
    def loss(w):
        z = at_cutoff+x@w
        return (weights@(np.logaddexp(0., z)-truth*z)+.5*regularization*(w@w),
                x.T@(weights*(expit(z)-truth))+regularization*w)
    found = minimize(loss, np.zeros(37), method="L-BFGS-B", jac=True)
    if not found.success or not np.isfinite(found.x).all():
        raise ValueError("Invalid interface fit")
    return dict(weights=found.x[:-1].tolist(), intercept=float(found.x[-1]), strength=1.0)


if __name__ == "__main__":
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument("command", choices=["cache", "collect"])
    p.add_argument("--out", type=Path, required=True)
    p.add_argument("--work", type=Path, default=Path("target/runtime/study33/paper"))
    p.add_argument("--decoder", type=Path)
    p.add_argument("--device", choices=["cuda", "cpu"], default="cuda")
    p.add_argument("--control", action="store_true")
    args = p.parse_args()
    if args.command == "cache":
        cache(args)
    else:
        collect(args)
