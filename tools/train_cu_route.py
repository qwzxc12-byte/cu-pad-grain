"""Train the texture-based branch selector on historical and new train fields.

Report out-of-fold decisions by paper or synthetic field and the untouched
development set. No threshold is inferred from the test distribution.
"""
import argparse
import io
import json
from pathlib import Path
import sys
from zipfile import ZipFile

import numpy as np
from scipy.special import expit
from scipy.optimize import minimize

sys.path.insert(0, str(Path(__file__).resolve().parent))
from grain_cu import spatial_profile, validate_profile, detail_supported
from grain_nn import read_gray, optional_mask, json_write
from train_cu_links import data, digest
from train_cu_decoder import PAPER, ADD, ADD_SHA
from audit_public_boundaries import load_split, SPLITS
from grain_splits import check_label_splits


def collect(work, previous):
    traces = []

    def record(role, domain, group, key, raw, roi):
        obs = spatial_profile(raw, roi)
        if obs is None:
            raise ValueError(f"Too few valid pixels in {key}")
        traces.append(dict(role=role, domain=domain, group=group, key=key, x=obs.tolist()))

    for role in ("train", "tune"):
        original = load_split(PAPER, work, role)
        for field in original.field_sets(SPLITS[role]):
            raw = read_gray(work/"fields"/field["key"]/"input"/"image.pgm")
            record(role, 0, field["doi"], field["key"], raw, field["roi"])
    check_label_splits(work, [("train", SPLITS["train"]), ("tune", SPLITS["tune"])])
    if digest(ADD) != ADD_SHA:
        raise ValueError("Check Cu training archive")
    with ZipFile(ADD) as z:
        for name, entry in json.loads(z.read("sources.json"))["fields"].items():
            if entry["role"] != "train":
                raise ValueError("Unexpected Cu split")
            raw = np.load(io.BytesIO(z.read(f"fields/cu33-{name}.npy")), allow_pickle=False)
            record("train", 0, entry["doi"], name, raw, np.ones_like(raw))

    for rows in data(previous):
        for sample in rows:
            raw = read_gray(sample["path"]/"image.pgm")
            roi = optional_mask(sample["path"]/"roi.pgm", raw.shape)
            record(sample["split"], 1, sample["group"], sample["id"], raw, roi)
    return traces


def estimate(x, y, l2):
    center = x.mean(0)
    scale = x.std(0).clip(.04)
    a = np.column_stack([np.ones(len(y)), np.clip((x-center)/scale, -5, 5)])
    weights = np.where(y == 1, .5/y.sum(), .5/(len(y)-y.sum()))*len(y)

    def loss(w):
        z = a@w
        return (weights@(np.logaddexp(0, z)-y*z)+l2*(w[1:]@w[1:])/2,
                a.T@((expit(z)-y)*weights)+l2*np.r_[0., w[1:]])
    fit = minimize(loss, np.zeros(a.shape[1]), method="L-BFGS-B", jac=True)
    if not fit.success:
        raise ValueError(fit.message)
    return validate_profile(dict(mean=center.tolist(), scale=scale.tolist(), intercept=float(fit.x[0]),
                                 weights=fit.x[1:].tolist(), cutoff=.9, max_norm=12.5))


def model(rows):
    train = np.array([r["role"] == "train" for r in rows])
    d = np.array([r["domain"] for r in rows])
    groups = np.array([r["group"] for r in rows])
    x = np.array([r["x"] for r in rows])
    if (np.bincount(d[train]).tolist() != [88, 720] or np.bincount(d[~train]).tolist() != [4, 18]
            or any(r["role"] not in ("train", "tune") for r in rows)):
        raise ValueError("Check role and domain assignments")
    l2 = .5
    fit = estimate(x[train], d[train], l2)
    heldout = {}
    folds = [train & (groups == paper) for paper in sorted(set(groups[train & (d == 0)]))]
    folds += [(np.arange(len(d)) % 5 == i) & train & (d == 1) for i in range(5)]
    for valid in folds:
        sel = train & ~valid
        provisional = estimate(x[sel], d[sel], l2)
        for i in np.flatnonzero(valid):
            if i in heldout:
                raise ValueError("Repeated cross-validation field")
            heldout[i] = detail_supported(provisional, x[i])
    result = []
    for i, row in enumerate(rows):
        active, s = detail_supported(fit, x[i])
        decision, oof = heldout[i] if train[i] else (None, None)
        result.append(dict(**{k:v for k, v in row.items() if k != "x"}, decision=s, use_detail=active,
                           oof=oof, oof_detail=decision))
    return dict(profile=fit, l2=l2, rows=result)


if __name__ == "__main__":
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument("--staging", type=Path, required=True)
    p.add_argument("--previous", type=Path, default=Path("target/verification-0.4.32"))
    p.add_argument("--output", type=Path, required=True)
    options = p.parse_args()
    result = model(collect(options.staging, options.previous))
    json_write(options.output, result)
    for role, column in (("train", "use_detail"), ("train", "oof_detail"), ("tune", "use_detail")):
        for kind in range(2):
            group = [r for r in result["rows"] if r["domain"] == kind and r["role"] == role]
            print(role, column, kind, sum(r[column] == kind for r in group), len(group))
