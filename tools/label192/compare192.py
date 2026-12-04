"""Per-paper S5 F1 on one split and a paired paper bootstrap of each model's macro F1 against a reference model.

Usage: compare192.py REFERENCE MODEL [MODEL ...] [--split test]. Reads eval/<model>-<split>.json written by eval192.py.
"""
import argparse
import collections
import json

import numpy as np

from common192 import ROOT


def paper_f1(model, split):
    detail = json.loads((ROOT / "eval" / f"{model}-{split}.json").read_text(encoding="utf-8"))["detail"]
    sums = collections.defaultdict(lambda: np.zeros(4))
    for field in detail:
        s5 = field["s5"]
        sums[field["doi"]] += [s5["precision"] * s5["positives"], s5["positives"], s5["recall"] * s5["reference"], s5["reference"]]
    scores = {}
    for doi, (hits_p, positives, hits_r, reference) in sums.items():
        precision = hits_p / positives if positives else 0.0
        recall = hits_r / reference if reference else 0.0
        scores[doi] = 2 * precision * recall / (precision + recall) if precision + recall else 0.0
    return scores


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("reference")
    parser.add_argument("models", nargs="+")
    parser.add_argument("--split", default="test")
    parser.add_argument("--draws", type=int, default=10000)
    args = parser.parse_args()
    reference = paper_f1(args.reference, args.split)
    papers = sorted(reference)
    rng = np.random.default_rng(0)
    draws = rng.integers(0, len(papers), size=(args.draws, len(papers)))
    print("model".ljust(14), " ".join(p.split("/")[-1][-10:].rjust(10) for p in papers), "   macro  diff  95% CI (paper bootstrap)  P(better)")
    base = np.array([reference[p] for p in papers])
    for model in [args.reference, *args.models]:
        scores = paper_f1(model, args.split)
        values = np.array([scores[p] for p in papers])
        diff = values - base
        boot = diff[draws].mean(axis=1)
        low, high = np.percentile(boot, [2.5, 97.5])
        print(model.ljust(14), " ".join(f"{v:10.3f}" for v in values),
              f"  {values.mean():.3f} {diff.mean():+.3f}  [{low:+.3f}, {high:+.3f}]  {(boot > 0).mean():.2f}")


if __name__ == "__main__":
    main()
