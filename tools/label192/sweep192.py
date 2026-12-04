"""Pick the S4 cutoff on a tune split and score single models and score-averaged ensembles on a test split.

Usage: sweep192.py CANDIDATE [CANDIDATE ...] [--thresholds 0.35 0.45 ...] [--tune-split tune] [--test-split test+test_add]
A candidate is one model or several models joined with '+', whose 8-fold averaged score maps are averaged pixel
by pixel. A model is a run name (runs/<name>/best.pt) or NAME=path/to/checkpoint.pt.
Score maps are cached in eval/scores/<name>/<field>.npy.
The cutoff with the highest tune S5 paper-macro F1 is applied unchanged to the test split. Test scores at every
cutoff are also written so the transfer of the tune choice can be checked. Results: eval/sweep-<candidate>.json.
"""
import argparse
import collections
import subprocess
from concurrent.futures import ThreadPoolExecutor
from pathlib import Path

import numpy as np
import torch
from PIL import Image

from common192 import ROOT, RUNNER, THRESHOLD, counts, field_sets, gray, load_model, metrics, s4_mask, score_map, write_json


def cached_scores(member, fields):
    """Field key -> 8-fold averaged score map of one model, computed once and kept on disk."""
    name, _, source = member.partition("=")
    checkpoint = Path(source).resolve() if source else ROOT / "runs" / name / "best.pt"
    folder = ROOT / "eval" / "scores" / name
    folder.mkdir(parents=True, exist_ok=True)
    missing = [f for f in fields if not (folder / f"{f['key']}.npy").exists()]
    if missing:
        model, _ = load_model(str(checkpoint))
        with torch.no_grad():
            for f in missing:
                np.save(folder / f"{f['key']}.npy", score_map(model, f["contrast"], True))
        del model
        torch.cuda.empty_cache()
    return {f["key"]: np.load(folder / f"{f['key']}.npy") for f in fields}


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
    tune_fields, test_fields = field_sets(args.tune_split), field_sets(args.test_split)
    every_field = tune_fields + test_fields
    for candidate in args.candidates:
        members = candidate.split("+")
        label = "+".join(m.partition("=")[0] for m in members)
        member_maps = [cached_scores(m, every_field) for m in members]
        maps = {f["key"]: np.mean([m[f["key"]] for m in member_maps], axis=0) for f in every_field}
        work = ROOT / "eval" / "work" / "sweep" / label
        tune = [score_split(tune_fields, maps, t, work / "tune" / f"{t:.2f}") for t in args.thresholds]
        test = [score_split(test_fields, maps, t, work / "test" / f"{t:.2f}") for t in args.thresholds]
        chosen = max(range(len(args.thresholds)), key=lambda i: tune[i]["s5_doi_macro_f1"])
        default = args.thresholds.index(THRESHOLD) if THRESHOLD in args.thresholds else None
        result = dict(candidate=label, tune_split=args.tune_split, test_split=args.test_split,
                      chosen_threshold=args.thresholds[chosen], tune=tune, test=test,
                      test_at_chosen=test[chosen], test_at_default=test[default] if default is not None else None)
        write_json(ROOT / "eval" / f"sweep-{label}.json", result)
        print(label, "tune-chosen cutoff %.2f" % args.thresholds[chosen],
              "test S5 macro %.3f pooled %.3f" % (test[chosen]["s5_doi_macro_f1"], test[chosen]["s5"]["f1"]),
              "| every cutoff", " ".join("%.2f:%.3f" % (t, r["s5_doi_macro_f1"]) for t, r in zip(args.thresholds, test)),
              flush=True)


if __name__ == "__main__":
    main()
