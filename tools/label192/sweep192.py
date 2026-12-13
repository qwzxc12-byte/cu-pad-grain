"""Pick the S4 cutoff on a tune split and score single models and score-averaged ensembles on a test split.

Usage: sweep192.py CANDIDATE [CANDIDATE ...] [--thresholds 0.35 0.45 ...] [--tune-split tune] [--test-split test+test_add]
A candidate is one model or several models joined with '+', whose 8-fold averaged score maps are averaged pixel
by pixel. A model is a run name (runs/<name>/best.pt) or NAME=path/to/checkpoint.pt.
Score maps are cached by checkpoint and input digest. Only the best tune cutoff is applied to test.
"""
import argparse
import collections
import hashlib
import subprocess
from concurrent.futures import ThreadPoolExecutor
from pathlib import Path

import numpy as np
import torch
from PIL import Image

from common192 import ROOT, RUNNER, THRESHOLD, counts, field_sets, gray, load_model, metrics, s4_mask, score_map, write_json


def cached_scores(member, fields, roles):
    """Field key -> 8-fold averaged score map of one model, computed once and kept on disk."""
    name, _, source = member.partition("=")
    checkpoint = Path(source).resolve() if source else ROOT / "runs" / name / "best.pt"
    from grain_splits import check_label_splits, history
    with checkpoint.open("rb") as f:
        digest = hashlib.file_digest(f, "sha256").hexdigest()
    state = torch.load(checkpoint, weights_only=True, map_location="cpu")
    check_label_splits(ROOT, roles, history(digest, state.get("split_lineage"), state.get("starting_checkpoint_sha256")))
    del state
    folder = ROOT / "eval" / "scores" / digest
    folder.mkdir(parents=True, exist_ok=True)
    def cached(f):
        return folder / (hashlib.sha256(f["contrast"].tobytes() + str(f["contrast"].shape).encode()).hexdigest() + ".npy")
    missing = [f for f in fields if not cached(f).exists()]
    if missing:
        model, _ = load_model(str(checkpoint))
        with torch.no_grad():
            for f in missing:
                np.save(cached(f), score_map(model, f["contrast"], True))
        del model
        torch.cuda.empty_cache()
    return {f["key"]: np.load(cached(f), allow_pickle=False) for f in fields}


def field_counts(field, scores, threshold, dest):
    """S5 pixel counts of one field: calibrated S4 centerlines, then the runner's watershed step."""
    dest.mkdir(parents=True, exist_ok=True)
    pred = s4_mask(scores, field["roi"], threshold, True)
    Image.fromarray(pred.astype(np.uint8) * 255).save(dest / "s4.pgm")
    subprocess.run([str(RUNNER), "score", str(ROOT / "fields" / field["key"] / "input"), str(dest), "mask",
                    str(dest / "s4.pgm")], check=True, stdout=subprocess.DEVNULL)
    final = gray(dest / "final.pgm") != 0
    return counts(final, field["truth"], field["valid"], field["weak"], field["core"])


def score_split(fields, maps, threshold, work):
    with ThreadPoolExecutor(max_workers=6) as pool:
        results = list(pool.map(lambda f: field_counts(f, maps[f["key"]], threshold, work / f["key"]), fields))
    by_doi = collections.defaultdict(list)
    for field, c in zip(fields, results):
        by_doi[field["doi"]].append(c)
    per_doi = {doi: metrics(sum(c)) for doi, c in by_doi.items()}
    return dict(threshold=threshold, s5=metrics(sum(results)),
                s5_doi_macro_f1=float(np.mean([m["f1"] for m in per_doi.values()])),
                per_doi={doi: m["f1"] for doi, m in per_doi.items()})


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("candidates", nargs="+", help="run name or run names joined with '+'")
    parser.add_argument("--thresholds", nargs="+", type=float, default=[0.35, 0.45, 0.55, 0.65, 0.75])
    parser.add_argument("--tune-split", default="tune", help="split (or a+b) that chooses the cutoff")
    parser.add_argument("--test-split", default="test+test_add", help="split (or a+b) that reports the result")
    args = parser.parse_args()
    from grain_splits import check_label_splits
    roles = [("tune", args.tune_split), ("test", args.test_split)]
    check_label_splits(ROOT, roles)
    tune_fields = field_sets(args.tune_split)
    for candidate in args.candidates:
        members = candidate.split("+")
        label = "+".join(m.partition("=")[0] for m in members)
        def maps_for(fields):
            member_maps = [cached_scores(m, fields, roles) for m in members]
            return {f["key"]: np.mean([m[f["key"]] for m in member_maps], axis=0) for f in fields}
        maps = maps_for(tune_fields)
        work = ROOT / "eval" / "work" / "sweep" / label
        tune = [score_split(tune_fields, maps, t, work / "tune" / f"{t:.2f}") for t in args.thresholds]
        chosen = max(range(len(args.thresholds)), key=lambda i: tune[i]["s5_doi_macro_f1"])
        test_fields = field_sets(args.test_split)
        test = score_split(test_fields, maps_for(test_fields), args.thresholds[chosen], work / "test" / "locked")
        result = dict(candidate=label, tune_split=args.tune_split, test_split=args.test_split,
                      chosen_threshold=args.thresholds[chosen], tune=tune, test=[test], test_at_chosen=test)
        write_json(ROOT / "eval" / f"sweep-{label}.json", result)
        print(label, "tune-chosen cutoff %.2f" % args.thresholds[chosen],
              "test S5 macro %.3f pooled %.3f" % (test["s5_doi_macro_f1"], test["s5"]["f1"]),
              flush=True)


if __name__ == "__main__":
    main()
