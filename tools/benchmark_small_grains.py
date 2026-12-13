"""Recreate the synthetic-only 0.4.32 comparison locally without reassigning the add900 splits."""

import argparse
import hashlib
import json
from pathlib import Path
import subprocess
import sys
import tempfile
import zipfile

import numpy as np

sys.path.insert(0, str(Path(__file__).resolve().parent))
from grain_splits import SampleRegistry, history, lineage, merge


FIELDS = ("image.pgm", "labels.u32", "roi.pgm", "weak.pgm", "uncertain.pgm", "voids.pgm")
SPLITS = {"train": range(640000, 640072), "tune": range(740000, 740018), "test": range(3261000, 3261108)}
W, H = 384, 256
HEADER = b"P5\n384 256\n255\n"


def sha(data):
    return hashlib.sha256(data).hexdigest()


def scenario(index, row, meta):
    """Record the balanced generator's settings, without inferring conditions from pixels.

    pg_eval/examples/grain_nn.rs emits scale, optional bond and preset but no look or case.
    These settings depend on the position in a generated block, not on the seed itself.
    Cross-check any supplied fields and preserve the original metadata.
    """
    design = 5*index % 18
    expected = dict(width=W, height=H, preset=("clean", "normal", "degraded")[design % 3],
                    look=("equiaxed", "nanotwin", "columnar")[design // 6],
                    layout=("single", "bonded")[design // 3 % 2],
                    case=("c1", "c2")[(design + index // 18) % 2])
    if (row["group"] != expected["preset"]
            or (meta.get("bond") is not None) != (expected["layout"] == "bonded")
            or any(k in meta and meta[k] != v for k, v in expected.items())):
        raise ValueError("Unexpected balanced synthetic case or ordering")
    return {**expected, **meta}


def synthetic_row(seed, role, item, read, expected=None):
    sid = f"synthetic-{seed}"
    if item["id"] != sid or item["die"] != sid or item["split"] != role:
        raise ValueError("Unexpected source sample or split")
    files = {filename: read(filename) for filename in FIELDS}
    raw = files["image.pgm"]
    if not raw.startswith(HEADER) or len(raw) != len(HEADER) + W * H:
        raise ValueError(f"Unexpected PGM in {sid}")
    digest = sha(raw[len(HEADER):])
    if expected is not None and expected != digest:
        raise ValueError(f"Source image hash mismatch in {sid}")
    roi = files["roi.pgm"]
    if not roi.startswith(HEADER) or not np.array_equal(np.frombuffer(roi[len(HEADER):], dtype="u1") > 0,
                                                        np.frombuffer(files["labels.u32"], dtype="<u4") > 0):
        raise ValueError(f"Label coverage mismatch in {sid}")
    meta = json.loads(read("sample.json"))
    meta.update(file_name=sid+".pgm", crop_xywh=[0, 0, W, H], image_size=[W, H],
                source="synthetic", label_origin="synthetic_truth", reviewed=True, seed=seed,
                original_sha256=digest, image_pixels_sha256=digest, field=digest)
    row = dict(id=sid, dir=sid, die=sid, group=item["group"], original=digest, split=role)
    return row, meta, files


def write_dataset(destination, addition, runner=None, *, expanded=False, folder=None):
    """Omit every test image until an explicit holdout export after model selection."""
    rows, known, registry = [], [], SampleRegistry()
    def append(sample):
        row, meta, files = sample
        registry.add(row, meta)
        known.append({**row, "field": meta["field"], "image_pixels_sha256": meta["image_pixels_sha256"]})
        rows.append(row)
        files["sample.json"] = json.dumps(meta, sort_keys=True).encode()
        files["manifest-entry.json"] = json.dumps(row).encode()
        if folder is not None:
            (folder / row["id"]).mkdir()
        for name, data in files.items():
            out.writestr(zipfile.ZipInfo(row["id"]+"/"+name), data)
            if folder is not None:
                (folder / row["id"] / name).write_bytes(data)

    prefix = "synthetic-addition/"
    if folder is not None:
        folder.mkdir(parents=True, exist_ok=False)
    with zipfile.ZipFile(addition) as z, zipfile.ZipFile(destination, "x") as out:
        by_seed = {s["seed"]: s for s in json.loads(z.read(prefix+"manifest.json"))["samples"]}
        source = prefix+"originals/"
        originals = {s["seed"]: s for s in json.loads(z.read(source+"manifest.json"))["samples"]}
        for role in ("train", "tune"):
            seeds = range(640000, 640720) if expanded and role == "train" else SPLITS[role]
            for i,seed in enumerate(seeds):
                item, parent = originals[seed], by_seed[seed]
                if parent["split"] != role:
                    raise ValueError("Cannot reassign add900 data")
                row,meta,files = synthetic_row(seed, role, item, lambda name: z.read(source+item["dir"]+"/"+name),
                                              parent["original_hash"])
                append((row,scenario(i,row,meta),files))
        if runner:
            with tempfile.TemporaryDirectory(dir=destination.parent) as staging:
                root = Path(staging) / "holdout"
                seeds = SPLITS["test"]
                subprocess.run([runner, "synthetic-test", root, str(seeds.start), str(len(seeds))], check=True)
                samples = json.loads((root/"manifest.json").read_text(encoding="utf8"))["samples"]
                for i,(seed,item) in enumerate(zip(seeds, samples, strict=True)):
                    row,meta,files = synthetic_row(seed, "test", item, lambda name: (root/item["dir"]/name).read_bytes())
                    append((row,scenario(i,row,meta),files))
        merge(lineage(known), history("70357ab2409928dee973addc546c91f7a0498a9e2327f25f405532950a447e82"))
        manifest = json.dumps(dict(source="synthetic", samples=rows)).encode()
        out.writestr(zipfile.ZipInfo("manifest.json"), manifest)
        if folder is not None:
            (folder / "manifest.json").write_bytes(manifest)
    with destination.open("rb") as f:
        print(destination.name, len(rows), hashlib.file_digest(f, "sha256").hexdigest())


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("destination", type=Path, help="new development dataset ZIP")
    parser.add_argument("--addition", type=Path, default=Path("dist/Cu-grain-training-dataset-add900.zip"))
    parser.add_argument("--holdout-runner", type=Path, help="only after freezing both models, include new test seeds")
    parser.add_argument("--expanded", action="store_true",
                        help="use all 720 originally assigned training fields instead of the 72-field control")
    parser.add_argument("--folder", type=Path,
                        help="new folder for direct manifest.json input, required when over 500 fields")
    args = parser.parse_args()
    if args.expanded and args.folder is None:
        parser.error("--expanded requires --folder for the 738-field manifest input")
    write_dataset(args.destination, args.addition, args.holdout_runner, expanded=args.expanded, folder=args.folder)
