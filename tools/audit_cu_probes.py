"""Blind point-pair diagnostic on two new Cu papers.

A pair is one local question, not an entire segmented grain or an independent die.
Raw images are used only for label review and prediction. Ground truth is looked
up after single-field inference. No points are inputs to the segmenter.
"""
import argparse
from collections import Counter
import hashlib
import json
from pathlib import Path
import sys

import numpy as np
from scipy import ndimage

sys.path.insert(0, str(Path(__file__).resolve().parent))
from cu_microscopy import BOOK, source_fields, sha
from grain_splits import merge, lineage

CATEGORIES = ("same", "strong", "weak")


def inputs(spec, coordinates):
    fields = {k: v for k, v in spec["fields"].items() if v["role"] == "test"}
    if set(coordinates["origins"]) != {k+"-check" for k in fields}:
        raise ValueError("Unexpected holdout field")
    checked = {k: [] for k in fields}
    ids, pairs = set(), set()
    for p in coordinates["points"]:
        key = p["id"].partition("-")[0]
        if key not in fields or p["id"] in ids:
            raise ValueError("Unexpected or repeated point ID")
        ids.add(p["id"])
        _, _, cols, rows = fields[key]["xywh"]
        x, y, width, height = coordinates["origins"][key+"-check"]
        if (x != (cols-width)//2 or y != (rows-height)//2 or
                (width, height) != (192, min(192, rows))):
            raise ValueError("Expected a central diagnostic window")
        a,b,c,d = p["xyxy"]
        if (min(a,b,c,d) < 2 or max(a,c) >= width-2 or max(b,d) >= height-2 or
                any(type(v) is not int for v in p["xyxy"]) or (a-c)**2+(b-d)**2 < 16):
            raise ValueError(p["id"])
        pair = (key, *sorted(((a,b), (c,d))))
        if pair in pairs:
            raise ValueError("Repeated probe")
        pairs.add(pair)
        if p["initial"] not in CATEGORIES:
            raise ValueError("Unknown review category")
        if p["decision"] == "exclude" and p.get("reason"):
            continue
        if p["decision"] not in CATEGORIES:
            raise ValueError("Ambiguous decision")
        checked[key].append(dict(id=p["id"], category=p["decision"], xyxy=[x+a,y+b,x+c,y+d]))
    if any(set(r["category"] for r in group) != set(CATEGORIES) for group in checked.values()):
        raise ValueError("Missing diagnostic category")
    return checked


def field_data(folder, key, item):
    with np.load(folder/(key+".npz"), allow_pickle=False) as z:
        raw, contrast = z["raw"], z["contrast"]
    if (hashlib.sha256(raw.tobytes()).hexdigest() != item["pixels"] or
            raw.shape != contrast.shape or raw.dtype != np.uint8 or contrast.dtype != np.uint8):
        raise ValueError(f"Invalid field {key}")
    return raw, contrast


def review(checked, spec, folder):
    values = []
    for key, points in checked.items():
        gray, _ = field_data(folder, key, spec["fields"][key])
        smooth = ndimage.gaussian_filter(gray.astype("f"), 1.5)
        for p in points:
            x,y,u,v = p["xyxy"]
            diff = abs(float(smooth[y,x])-float(smooth[v,u]))
            values.append(dict(**p, key=key, contrast_dn=diff, length_px=float(np.hypot(u-x,v-y))))
    return values


def relation(image, coords, radius):
    def sample(x, y):
        if not radius:
            return int(image[y,x])
        p = image[y-radius:y+radius+1, x-radius:x+radius+1]
        val, n = np.unique(p, return_counts=True)
        return int(val[n.argmax()]) if n.max()*2 > p.size else 0
    a,b,c,d = coords
    u,v = sample(a,b), sample(c,d)
    return "unknown" if min(u, v) <= 0 else "same" if u == v else "different"


def summarize(values, method):
    output = {}
    for category in (*CATEGORIES, "different"):
        rows = [p for p in values if (p["category"] != "same" if category == "different"
                                     else p["category"] == category)]
        correct = "same" if category == "same" else "different"
        error = "different" if correct == "same" else "same"
        counter = Counter(p[method] for p in rows)
        output[category] = dict(n=len(rows), correct=counter[correct], errors=counter[error],
                                unknown=counter["unknown"], fraction=counter[correct]/len(rows))
    return output


def evaluate(folder, dest, models, device):
    from grain_annotation import boundary_scores, trained_model
    from r3_pair import segment
    spec = json.loads((BOOK/"sources.json").read_text("utf8"))
    coordinates = json.loads((BOOK/"contacts.json").read_text("utf8"))
    checked = inputs(spec, coordinates)
    holdout = lineage([r for r in source_fields(spec) if r["split"]=="test"])
    dest.mkdir(parents=True, exist_ok=False)
    result = dict(probes_sha256=sha(BOOK/"contacts.json"), inventory_sha256=sha(BOOK/"sources.json"),
                  review=review(checked, spec, folder), results={})
    for tag, path in models.items():
        if not tag.isalnum():
            raise ValueError("Expected a short model ID")
        model, _ = trained_model(path, device, fingerprint=True)
        if not model.pair_compatible:
            raise ValueError("Incompatible DS checkpoint")
        merge(model.split_lineage, holdout)
        rows, routes = [], {}
        for key in checked:
            raw, contrast = field_data(folder, key, spec["fields"][key])
            trace = {}
            labels = segment(boundary_scores(model, contrast), raw, np.ones_like(raw, bool), contrast=contrast,
                             links=getattr(model, "grain_links", None), trace=trace)
            np.savez_compressed(dest/f"{tag}-{key}.npz", labels=labels)
            routes[key] = trace
            for p in checked[key]:
                rows.append(dict(id=p["id"], key=key, category=p["category"],
                                 center=relation(labels, p["xyxy"], 0), majority=relation(labels, p["xyxy"], 1)))
        detail = dict(sha256=model.starting_checkpoint_sha256, routes=routes, rows=rows,
                      center=summarize(rows, "center"), majority=summarize(rows, "majority"),
                      by_field={k:summarize([r for r in rows if r["key"]==k], "center") for k in checked})
        result["results"][tag] = detail
        print(tag, detail["center"], flush=True)
        del model
    (dest/"contacts.json").write_text(json.dumps(result, indent=2, allow_nan=False), encoding="utf8")


if __name__ == "__main__":
    cli = argparse.ArgumentParser(description=__doc__)
    cli.add_argument("--fields", type=Path, required=True)
    cli.add_argument("--output", type=Path, required=True)
    cli.add_argument("--device", choices=("cpu", "cuda"), default="cuda")
    cli.add_argument("--model", nargs=2, action="append", required=True)
    opt = cli.parse_args()
    if len(dict(opt.model)) != len(opt.model):
        cli.error("Repeated model ID")
    evaluate(opt.fields, opt.output, {k:Path(v) for k,v in opt.model}, opt.device)
