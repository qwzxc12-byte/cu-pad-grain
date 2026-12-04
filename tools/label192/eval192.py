"""Score baselines and trained models on 192 px label splits, and on the previous 32 px paper test set when present.

Usage: eval192.py NAME=ds-head NAME=path/to/best.pt ... [--splits tune test]
The 32 px test (old32) runs only when the folder synthetic-add900-round2/release sits next to the workspace.
"""
import argparse
import csv
import importlib
import sys
from pathlib import Path

import torch

from common192 import ROOT, RUNNER, evaluate, load_model, write_json

OLD_RELEASE = ROOT.parent / "synthetic-add900-round2" / "release"


def old_test(model, tag):
    """Previous release's paper test fields (60 partial-label patches) with its own scoring code."""
    sys.path.insert(0, str(OLD_RELEASE))
    train_paper = importlib.import_module("train_paper")
    train_paper.OUT = ROOT / "eval" / "old-test-work" / tag
    # The old release expects to sit two folders below the repository. Point it at the current runner.
    train_paper.RUNNER = RUNNER
    manifest = train_paper.read(train_paper.DATA / "manifest.json")
    result = train_paper.eval_regions(manifest, "test", model, tag, True)
    return dict(s4_f1=result["s4"]["f1"], s5_f1=result["s5"]["f1"], s5_weak_recall=result["s5"]["weak_recall"])


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("models", nargs="+", help="name=ds-head or name=path/to/checkpoint.pt")
    parser.add_argument("--splits", nargs="+", default=["tune", "test"])
    args = parser.parse_args()
    out = ROOT / "eval"
    out.mkdir(exist_ok=True)
    rows = []
    for spec in args.models:
        name, _, source = spec.partition("=")
        model, threshold = load_model(source if source == "ds-head" else str(Path(source).resolve()))
        record = dict(model=name, source=source, threshold=threshold)
        with torch.no_grad():
            for split in args.splits:
                result = evaluate(model, threshold, split, product=True, watershed=True,
                                  out=out / "work" / name / split)
                write_json(out / f"{name}-{split}.json", result)
                record.update({f"{split}_tiles": result["tiles"],
                               f"{split}_s4_f1": result["s4"]["f1"], f"{split}_s4_macro": result["s4_doi_macro_f1"],
                               f"{split}_s5_f1": result["s5"]["f1"], f"{split}_s5_macro": result["s5_doi_macro_f1"],
                               f"{split}_s5_precision": result["s5"]["precision"], f"{split}_s5_recall": result["s5"]["recall"],
                               f"{split}_s5_weak_recall": result["s5"]["weak_recall"]})
            if OLD_RELEASE.is_dir():
                old = old_test(model, name)
                record.update({f"old32_{k}": v for k, v in old.items()})
        rows.append(record)
        print(record, flush=True)
        del model
        torch.cuda.empty_cache()
    table = out / "summary.csv"
    existing = []
    if table.exists():
        with table.open(encoding="utf-8-sig", newline="") as handle:
            existing = [r for r in csv.DictReader(handle) if r["model"] not in {row["model"] for row in rows}]
    fields = list(dict.fromkeys([k for r in existing + rows for k in r]))
    with table.open("w", encoding="utf-8-sig", newline="") as handle:
        writer = csv.DictWriter(handle, fieldnames=fields)
        writer.writeheader()
        writer.writerows(existing + rows)


if __name__ == "__main__":
    main()

