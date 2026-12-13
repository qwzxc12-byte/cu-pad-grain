"""Shared loaders, inference and boundary scoring for the 192 px label workspace.

Locations
  CU_LABEL192_WORKSPACE  label workspace folder (splits.json, tiles/, fields/). Required.
  CU_GRAIN_RUNNER        preprocessing runner. Default: the newest cu-grain-preprocess-*.exe in dist/ or the release folder.
  CU_GRAIN_MODEL_DIR     folder with DS.pt and best-head.pt. Default: dist/cu-ds-model or cu-ds-model.
The toolkit lives in tools/label192 of a repository checkout or of the release ZIP, so the folder two levels up
holds tools/grain_*.py and the executables.
"""
import collections
import json
import os
import subprocess
import sys
from pathlib import Path

os.environ.setdefault("CUBLAS_WORKSPACE_CONFIG", ":4096:8")
import numpy as np
from PIL import Image
from scipy.ndimage import distance_transform_edt
from skimage.morphology import skeletonize

REPO = Path(__file__).resolve().parents[2]
sys.path.insert(0, str(REPO / "tools"))
from grain_splits import check_label_splits, history, label_role


def _workspace():
    value = os.environ.get("CU_LABEL192_WORKSPACE")
    if not value:
        raise SystemExit("Set CU_LABEL192_WORKSPACE to the label workspace folder (the unpacked label192 dataset).")
    path = Path(value).resolve()
    if not path.is_dir():
        raise SystemExit(f"Label workspace not found: {path}")
    return path


def _runner():
    value = os.environ.get("CU_GRAIN_RUNNER")
    if value:
        return Path(value).resolve()
    found = [*REPO.glob("dist/cu-grain-preprocess-*.exe"), *REPO.glob("cu-grain-preprocess-*.exe")]
    # Pick the highest version number, for example 0.4.26 over 0.4.9.
    version = lambda p: tuple(int(n) for n in p.stem.rsplit("-", 1)[1].split(".") if n.isdigit())
    return max(found, key=version) if found else REPO / "cu-grain-preprocess.exe"


def _weights():
    value = os.environ.get("CU_GRAIN_MODEL_DIR")
    if value:
        return Path(value).resolve()
    for folder in (REPO / "dist" / "cu-ds-model", REPO / "cu-ds-model"):
        if (folder / "DS.pt").is_file():
            return folder
    return REPO / "cu-ds-model"


ROOT = _workspace()
RUNNER = _runner()
WEIGHTS = _weights()
TOL = 2
THRESHOLD = 0.65


def gray(path):
    return np.array(Image.open(path))


def read_json(path):
    return json.loads(Path(path).read_text(encoding="utf-8"))


def write_json(path, data):
    path = Path(path)
    pending = path.with_suffix(".pending")
    pending.write_text(json.dumps(data, ensure_ascii=False, indent=1), encoding="utf-8")
    pending.replace(path)


def final_role(tile):
    """Reviewed labels are final. Rejected tiles are skipped. Unreviewed tiles are not used."""
    folder = ROOT / "tiles" / tile
    review = folder / "review" / "review.json"
    if not review.exists() or not (folder / "review" / "boundary.png").exists():
        return None
    return None if read_json(review)["verdict"] == "reject" else "review"


def tile_labels(tile, role):
    folder = ROOT / "tiles" / tile / role
    names = ("boundary", "weak", "valid", "cu")
    return {n: gray(folder / f"{n}.png") > 0 for n in names}


def split_tiles(split):
    """Tile ids of one split, or of several joined with '+', for example 'tune+tune2'."""
    path = ROOT / "splits.json"
    splits = read_json(path) if path.is_file() else {}
    return [tile for name in split.split("+") for tile in splits.get(name, [])]


def field_sets(split):
    """Group labeled tiles of one split by field, with labels placed in field coordinates."""
    fields = collections.OrderedDict()
    for tile in split_tiles(split):
        role = final_role(tile)
        if role is None:
            continue
        meta = read_json(ROOT / "tiles" / tile / "meta.json")
        key = meta["field"]
        if key not in fields:
            field = read_json(ROOT / "fields" / key / "field.json")
            contrast = gray(ROOT / "fields" / key / "contrast.pgm")
            shape = contrast.shape
            fields[key] = dict(key=key, doi=field["doi"], contrast=contrast,
                               roi=gray(ROOT / "fields" / key / "input" / "roi.pgm") > 0,
                               truth=np.zeros(shape, bool), weak=np.zeros(shape, bool),
                               valid=np.zeros(shape, bool), core=np.zeros(shape, bool), tiles=[], origin=field["xywh"][:2])
        f = fields[key]
        x = meta["source_xywh"][0] - f["origin"][0]
        y = meta["source_xywh"][1] - f["origin"][1]
        w, h = meta["source_xywh"][2:]
        labels = tile_labels(tile, role)
        f["truth"][y:y + h, x:x + w] = labels["boundary"]
        f["weak"][y:y + h, x:x + w] = labels["weak"]
        f["valid"][y:y + h, x:x + w] = labels["valid"]
        f["core"][y:y + h, x:x + w] = True
        f["tiles"].append(dict(id=tile, xywh=[x, y, w, h]))
    return list(fields.values())


def near(mask):
    return distance_transform_edt(~mask) <= TOL if mask.any() else np.zeros(mask.shape, bool)


def counts(pred, truth, valid, weak, core):
    pr = pred & valid
    gt = truth & valid
    wk = weak & gt
    npr = near(pr)
    p, t, w = pr & core, gt & core, wk & core
    flags = [p & near(gt), p, t & npr, t, w & npr, w, core & valid, core]
    return np.array([np.count_nonzero(m) for m in flags], dtype=np.int64)


def metrics(c):
    ph, p, th, t, wh, w, v, a = map(int, c)
    pre = ph / p if p else float(t == 0)
    rec = th / t if t else float(p == 0)
    return dict(f1=2 * pre * rec / (pre + rec) if pre + rec else 0.0, precision=pre, recall=rec,
                weak_recall=wh / w if w else None, positives=p, reference=t, weak_reference=w)


def load_model(name):
    """name: 'ds-head' for DS.pt + best-head.pt, otherwise a full GrainBoundaryDS checkpoint path."""
    import torch
    from grain_annotation import starting_model, trained_model
    if name == "ds-head":
        model, threshold = starting_model(WEIGHTS / "DS.pt", WEIGHTS / "best-head.pt")
    else:
        import hashlib
        with Path(name).open("rb") as f:
            digest = hashlib.file_digest(f, "sha256").hexdigest()
        state = torch.load(name, weights_only=True, map_location="cpu")
        architecture = str(state.get("architecture"))
        previous = history(digest, state.get("split_lineage"), state.get("starting_checkpoint_sha256"))
        del state
        if architecture.startswith("arch192:"):
            from arch192 import load
            model, threshold = load(Path(name))
        else:
            model, threshold = trained_model(Path(name), "cuda")
        model.split_lineage = previous
    return model.eval(), threshold


def score_map(model, image, product):
    from grain_zpr19 import averaged_scores, network_scores
    scores = averaged_scores(model, image) if product else network_scores(model, image)
    if not np.isfinite(scores).all():
        raise ValueError("nonfinite boundary scores")
    return scores


def s4_mask(scores, roi, threshold, product):
    from grain_nn import calibrated_centerlines
    return calibrated_centerlines(scores, roi, threshold) if product else skeletonize((scores >= threshold) & roi)


def evaluate(model, threshold, split, *, product=False, watershed=False, out=None):
    """Field-level inference, scored only inside labeled tiles. Macro F1 averages papers (DOIs)."""
    role = label_role(split.split("+")[0])
    check_label_splits(ROOT, [(role, split)], getattr(model, "split_lineage", None))
    per_field, by_doi_s4, by_doi_s5 = [], collections.defaultdict(list), collections.defaultdict(list)
    total4 = np.zeros(8, np.int64)
    total5 = np.zeros(8, np.int64)
    for f in field_sets(split):
        scores = score_map(model, f["contrast"], product)
        pred = s4_mask(scores, f["roi"], threshold, product)
        c4 = counts(pred, f["truth"], f["valid"], f["weak"], f["core"])
        record = dict(field=f["key"], doi=f["doi"], tiles=len(f["tiles"]), s4=metrics(c4))
        total4 += c4
        by_doi_s4[f["doi"]].append(c4)
        if watershed:
            dest = Path(out) / f["key"]
            dest.mkdir(parents=True, exist_ok=True)
            Image.fromarray(pred.astype(np.uint8) * 255).save(dest / "s4.pgm")
            subprocess.run([str(RUNNER), "score", str(ROOT / "fields" / f["key"] / "input"), str(dest), "mask",
                            str(dest / "s4.pgm")], check=True, stdout=subprocess.DEVNULL)
            final = gray(dest / "final.pgm") != 0
            c5 = counts(final, f["truth"], f["valid"], f["weak"], f["core"])
            record["s5"] = metrics(c5)
            total5 += c5
            by_doi_s5[f["doi"]].append(c5)
        per_field.append(record)
    result = dict(split=split, fields=len(per_field), tiles=sum(r["tiles"] for r in per_field),
                  s4=metrics(total4), s4_doi_macro_f1=float(np.mean([metrics(sum(c))["f1"] for c in by_doi_s4.values()])),
                  detail=per_field)
    if watershed:
        result["s5"] = metrics(total5)
        result["s5_doi_macro_f1"] = float(np.mean([metrics(sum(c))["f1"] for c in by_doi_s5.values()]))
    return result

