"""Full-field development measurements. Never load test data here."""
import argparse
from pathlib import Path
import sys
from time import monotonic

import numpy as np
import torch

sys.path.insert(0, str(Path(__file__).resolve().parent))
from audit_public_boundaries import load_split, score
from grain_annotation import trained_model, boundary_scores, R3_DS_SHA256
from grain_finetune_s4 import restore
from grain_nn import json_read, json_write, read_gray
from grain_splits import check_label_splits
from train_public_reference import key, eligible
from train_cu_decoder import PAPER, R3, ADD_SHA
from train_cu_links import digest
from r3_pair import segment


def rank(row):
    return (row["eligible"], row["objective"], row["paper_macro"]["f1"],
            row["paper_macro"]["precision"], -row["epoch"])


def result_line(label, row):
    m = row["paper_macro"]
    print(label, row["eligible"], *(round(v, 6) for v in (
        row["objective"], m["f1"], m["precision"], m["recall"], m["weak_recall"],
        row["field_unique_f1"])), flush=True)


def evaluate(args):
    start = monotonic()
    work = args.staging
    original = load_split(PAPER, work, "tune")
    fields = original.field_sets("tune")
    if len(fields) != 4 or sum(len(f["tiles"]) for f in fields) != 24:
        raise ValueError("Unexpected development set")
    raw = [read_gray(work/"fields"/f["key"]/"input"/"image.pgm") for f in fields]
    model, _ = trained_model(R3, "cuda", fingerprint=True)
    if model.starting_checkpoint_sha256 != R3_DS_SHA256:
        raise ValueError("Invalid R3 base")
    out = args.output
    out.mkdir(parents=True, exist_ok=True)
    baseline = None
    progress = []
    print("candidate eligible objective F1 P R weak unique")
    jobs = [("baseline", None)]
    for folder in args.candidates:
        run = json_read(folder/"training.json")
        ids = list(run["keep"]) if args.epochs is None else args.epochs
        jobs.extend((f"{folder.name}-{i}", folder/f"epoch-{i}.pt") for i in ids)
    if len({name for name, _ in jobs}) != len(jobs):
        raise ValueError("Duplicate evaluation key")
    for label, path in jobs:
        if path:
            state = torch.load(path, map_location="cpu", weights_only=True)
            config = state["config"]
            if (state["format"] != "cu-real-stage/v1" or config["base"] != R3_DS_SHA256
                    or config["additional_archive"] not in (None, ADD_SHA)):
                raise ValueError("Invalid candidate stage")
            check_label_splits(work, [("tune", "tune")], state["lineage"])
            restore(model, state["decoder"])
        fingerprint = digest(path) if path else R3_DS_SHA256
        file = out/f"{label}.json"
        if file.exists():
            row = json_read(file)
            if row["stage_sha256"] != fingerprint:
                raise ValueError("Stage changed for existing score")
        else:
            labels = []
            for index, (f, gray) in enumerate(zip(fields, raw, strict=True)):
                prob = boundary_scores(model, f["contrast"])
                labels.append(segment(prob, gray, f["roi"], contrast=f["contrast"]))
                if args.cache:
                    args.cache.mkdir(parents=True, exist_ok=True)
                    np.save(args.cache/f"{label}-{index}.npy", prob, allow_pickle=False)
            detail = score(original, fields, labels)
            row = dict(name=label, epoch=state["epoch"] if path else 0, stage_sha256=fingerprint,
                       config=config if path else {}, objective=key(detail),
                       eligible=eligible(detail, baseline) if baseline else True, **detail)
            json_write(file, row)
        if baseline is None:
            baseline = row
        progress.append({k:v for k,v in row.items() if k not in ("fields", "papers")})
        result_line(f"{round(monotonic()-start)}s {label}", row)
    trials = [p for p in progress[1:] if p["config"]["additional_archive"] and not p["config"]["exclude"]]
    if trials:
        chosen = max(trials, key=rank)
        result_line("winner "+chosen["name"], chosen)
        if args.report:
            json_write(args.report, dict(chosen=chosen["name"], history=progress))


if __name__ == "__main__":
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument("--staging", type=Path, required=True)
    p.add_argument("--output", type=Path, required=True)
    p.add_argument("--report", type=Path)
    p.add_argument("--cache", type=Path)
    p.add_argument("--epochs", nargs="+", type=int)
    p.add_argument("candidates", type=Path, nargs="+")
    evaluate(p.parse_args())
