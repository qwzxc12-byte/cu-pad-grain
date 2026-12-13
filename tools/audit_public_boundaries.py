"""Compare R3 checkpoints on the original label192 paper-level, two-pixel metric.

The source only has reviewed polylines. Do not infer true ECD or instance identity from them.
The verification archive is processed locally and only the requested official splits are opened.
"""
import argparse
from collections import defaultdict
import hashlib
import json
import os
from pathlib import Path
import sys
from tempfile import TemporaryDirectory
import zipfile

import numpy as np

sys.path.insert(0, str(Path(__file__).resolve().parent))
from grain_splits import check_label_splits
from grain_annotation import trained_model, boundary_scores
from grain_nn import label_boundaries, json_write, read_gray, strict_boundary_f1
from r3_pair import segment

ARCHIVE_SHA = "c979e290f85a61e706e8b50236fc1933784bda0759281ffb439de1dcecccd0b6"
SPLITS = {"train": "train+train_add", "tune": "tune", "test": "test+test_add"}


def load_split(archive, root, role, *, with_scale=False):
    """Check the release digest and copy only fixed filenames. Do not import scripts from the ZIP."""
    with archive.open("rb") as stream:
        if hashlib.file_digest(stream, "sha256").hexdigest() != ARCHIVE_SHA:
            raise ValueError("기존 label192 배포 자료의 SHA-256이 일치하지 않습니다.")
    root.mkdir(parents=True, exist_ok=True)
    with zipfile.ZipFile(archive) as z:
        known = set(z.namelist())

        def copy(name):
            destination = (root / name).resolve()
            if not destination.is_relative_to(root.resolve()):
                raise ValueError("잘못된 자료 위치입니다.")
            data = z.read("label192/"+name)
            if not destination.exists():
                destination.parent.mkdir(parents=True, exist_ok=True)
                destination.write_bytes(data)
            if destination.read_bytes() != data:
                raise ValueError("이미 푼 자료가 원본과 다릅니다.")
            if name.endswith(".json"):
                return json.loads(data)

        splits = copy("splits.json")
        fields = set()
        for sub in SPLITS[role].split("+"):
            for tile in splits[sub]:
                path = "tiles/"+tile+"/"
                if "label192/"+path+"review/review.json" not in known:
                    continue
                review = copy(path+"review/review.json")
                if review["verdict"] == "reject":
                    continue
                meta = copy(path+"meta.json")
                fields.add(meta["field"])
                for k in ("boundary", "valid", "uncertain", "weak", "cu"):
                    copy(path+"review/"+k+".png")
        for field in sorted(fields):
            for name in ("field.json", "contrast.pgm", "input/roi.pgm", "input/image.pgm"):
                copy("fields/"+field+"/"+name)
            if with_scale:
                copy("fields/"+field+"/input/sample.json")
    os.environ["CU_LABEL192_WORKSPACE"] = str(root.resolve())
    from label192 import common192 as original
    original.ROOT = root.resolve()
    check_label_splits(root, [(role, SPLITS[role])])
    return original


def score(original, fields, predictions):
    """Retain the original hit counting, grouping and aggregation."""
    by_doi = defaultdict(list)
    per_field = []
    for field, labels in zip(fields, predictions, strict=True):
        edge = label_boundaries(labels)
        counts = original.counts(edge, field["truth"], field["valid"], field["weak"], field["core"])
        by_doi[field["doi"]].append(counts)
        valid = field["valid"] & field["core"]
        unique = strict_boundary_f1(edge & valid, field["truth"] & valid)
        per_field.append(dict(key=field["key"], doi=field["doi"], tiles=len(field["tiles"]),
                              unique_f1=unique, counts=counts.tolist(), **original.metrics(counts)))
    by_paper = {name: original.metrics(sum(items)) for name, items in by_doi.items()}
    measures = {}
    for measure in ("f1", "precision", "recall", "weak_recall"):
        values = [paper[measure] for paper in by_paper.values() if paper[measure] is not None]
        measures[measure] = float(np.mean(values)) if values else None
    return dict(paper_macro=measures, pooled=original.metrics(sum(sum(c) for c in by_doi.values())),
                field_unique_f1=float(np.mean([s["unique_f1"] for s in per_field])),
                papers=by_paper, fields=per_field)


def compare(original, role, models, device, destination):
    fields = original.field_sets(SPLITS[role])
    results = {}
    for name, path in models.items():
        model, _ = trained_model(path, device, fingerprint=True)
        if not model.pair_compatible:
            raise ValueError("이 비교는 R3 DS와 호환되는 가중치가 필요합니다.")
        check_label_splits(original.ROOT, [(role, SPLITS[role])], model.split_lineage)

        routes = {}

        def predictions():
            for f in fields:
                raw = read_gray(original.ROOT/"fields"/f["key"]/"input"/"image.pgm")
                probability = boundary_scores(model, f["contrast"])
                trace = {}
                labels = segment(probability, raw, f["roi"], links=getattr(model, "grain_links", None),
                                 contrast=f["contrast"], trace=trace)
                routes[f["key"]] = trace
                yield labels

        detail = score(original, fields, predictions())
        results[name] = dict(sha256=model.starting_checkpoint_sha256, routes=routes, **detail)
        print(name, detail["paper_macro"], "unique", detail["field_unique_f1"], flush=True)
        del model
    report = dict(role=role, split=SPLITS[role], archive_sha256=ARCHIVE_SHA,
                  tiles=sum(len(field["tiles"]) for field in fields), results=results)
    json_write(destination, report)
    return report


def legacy_s5(original, role, models, destination):
    """Re-run the historical fixed-cutoff S5 paper metric. No R3 region-pair refinement."""
    import torch

    results = {}
    with TemporaryDirectory(dir=destination.parent) as tmp:
        for index, (name, path) in enumerate(models.items()):
            with path.open("rb") as stream:
                digest = hashlib.file_digest(stream, "sha256").hexdigest()
            model, cutoff = original.load_model(str(path.resolve()))
            with torch.inference_mode():
                values = original.evaluate(model, cutoff, SPLITS[role], product=True, watershed=True,
                                           out=Path(tmp)/str(index))
            results[name] = dict(sha256=digest, threshold=float(cutoff), **values)
            print(name, "S5", values["s5_doi_macro_f1"], "tiles", values["tiles"], flush=True)
            del model
    with original.RUNNER.open("rb") as stream:
        runner = hashlib.file_digest(stream, "sha256").hexdigest()
    report = dict(role=role, split=SPLITS[role], archive_sha256=ARCHIVE_SHA, runner_sha256=runner,
                  mode="legacy-s5", results=results)
    json_write(destination, report)
    return report


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--archive", type=Path, default=Path("dist/Cu-grain-label192-dataset.zip"))
    parser.add_argument("--split", choices=("tune", "test"), default="tune")
    parser.add_argument("--device", choices=("cpu", "cuda"), default="cuda")
    parser.add_argument("--legacy-s5", action="store_true", help="Run the historical label192 S5 metric on CUDA")
    parser.add_argument("--output", type=Path, required=True)
    parser.add_argument("--model", nargs=2, action="append", required=True, metavar=("NAME","CHECKPOINT"))
    args = parser.parse_args()
    if args.output.exists() or len(dict(args.model)) != len(args.model):
        parser.error("Choose a new output and unique model names.")
    with TemporaryDirectory(dir=args.output.parent) as work:
        original = load_split(args.archive, Path(work), args.split, with_scale=args.legacy_s5)
        paths = {name: Path(p) for name,p in args.model}
        if args.legacy_s5:
            if args.device != "cuda":
                parser.error("The historical S5 scorer requires CUDA.")
            legacy_s5(original, args.split, paths, args.output)
        else:
            compare(original, args.split, paths, args.device, args.output)
