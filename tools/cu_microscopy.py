"""Fixed input preparation. No downloads or model inference."""
import argparse
import hashlib
import json
import os
from pathlib import Path
import sys
from tempfile import TemporaryDirectory

import numpy as np
from PIL import Image

HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE))
from grain_splits import lineage
from prepare_public_cu import preprocess

BOOK = HERE.parent/"research"/"cu-0.4.33"
TRAIN = {"10.3390/met11111864", "10.3390/ma17225458", "10.3390/cryst13070989"}
CHECK = {"10.3390/nano13172448", "10.3390/ma17133245"}


def sha(path):
    with path.open("rb") as f:
        return hashlib.file_digest(f, "sha256").hexdigest()


def source_fields(spec):
    tokens = []
    for key, item in spec["fields"].items():
        doi = item["doi"]
        paper = spec["papers"][doi]
        source = spec["sources"][item["figure"]]
        which = item["role"]
        if (not key.isalnum() or source["doi"] != doi or paper["role"] != which or
                doi not in {"train": TRAIN, "test": CHECK}.get(which, set())):
            raise ValueError(f"Unexpected paper assignment for {key}")
        tokens.append(dict(split=which, doi=doi, field="cu33-"+key, die=doi,
                           source_sha256=source["source_sha256"], pixel_sha256=item["pixels"]))
    return tokens


def build(spec, raw, runner, destination):
    lineage(source_fields(spec))
    destination.mkdir(parents=True, exist_ok=True)
    for key, item in spec["fields"].items():
        name = item["figure"]
        src = spec["sources"][name]
        if Path(name).name != name or not name.isascii() or not name.replace("-", "").isalnum():
            raise ValueError("Unexpected source name")
        file = raw/(name+".png")
        if sha(file) != src["source_sha256"]:
            raise ValueError(f"Modified public source {name}")
        x, y, w, h = item["xywh"]
        with Image.open(file) as image:
            if x < 0 or y < 0 or w < 128 or h < 128 or x+w > image.width or y+h > image.height:
                raise ValueError(f"Invalid crop {key}")
            pixels = np.array(image.convert("L").crop((x, y, x+w, y+h)))
        if hashlib.sha256(pixels.tobytes()).hexdigest() != item["pixels"]:
            raise ValueError(f"Grayscale crop differs for {key}")
        with TemporaryDirectory(dir=destination) as tmp:
            contrast = preprocess(runner, pixels, Path(tmp))
        np.savez_compressed(destination/(key+".npz"), raw=pixels, contrast=contrast)
        print(key, w, h, round(float(pixels.std()), 2), flush=True)


def lower_resolution(arrays, runner, directory, factor):
    """Optional anti-aliased training view of one large panel. Never split scales."""
    import cv2
    if factor not in (2, 3):
        raise ValueError("Invalid training scale")
    h, w = arrays.shape
    # Retain only complete averaging cells.
    small = cv2.resize(arrays[:h//factor*factor, :w//factor*factor], (w//factor, h//factor),
                       interpolation=cv2.INTER_AREA)
    with TemporaryDirectory(dir=directory) as tmp:
        contrast = preprocess(runner, small, Path(tmp))
    return small, contrast


def prepare_scales(work, spec, runner):
    for key, item in spec["fields"].items():
        if item["role"] != "train":
            continue
        with np.load(work/(key+".npz"), allow_pickle=False) as f:
            raw = f["raw"]
        for factor in (2, 3):
            if min(raw.shape)//factor < 120 or max(raw.shape)//factor < 195:
                continue
            gray, contrast = lower_resolution(raw, runner, work, factor)
            np.savez_compressed(work/f"{key}x{factor}.npz", raw=gray, contrast=contrast)


def setup_labels(work):
    os.environ["CU_LABEL192_WORKSPACE"] = str(work.resolve())
    sys.path.insert(0, str(HERE/"label192"))
    import label192 as tool
    tool.TILES = work/"tiles"
    return tool


def stage(work, key, name, x, y, w=192, h=192):
    if not (key.isalnum() and name.replace("-", "").isalnum()):
        raise ValueError("Unexpected tile name")
    with np.load(work/(key+".npz"), allow_pickle=False) as p:
        raw = p["raw"]
    rows, cols = raw.shape
    if min(x, y) < 0 or x+w > cols or y+h > rows or max(w, h) > 192 or min(w, h) < 96:
        raise ValueError(f"Invalid tile {name} in field {key} of size {cols}x{rows}")
    target = work/"tiles"/name
    (target/"astra").mkdir(parents=True, exist_ok=True)
    a, b = max(0, x-32), max(0, y-32)
    Image.fromarray(raw[b:y+h+32, a:x+w+32]).save(target/"context.png")
    info = dict(field=key, source_xywh=[x, y, w, h], context_offset=[x-a, y-b])
    (target/"meta.json").write_text(json.dumps(info), encoding="utf8")
    return target


def supervision(work, spec, annotations, role):
    """Re-render the coordinates. Do not replace unreviewed pixels with background."""
    from contextlib import redirect_stdout
    import io
    tool = setup_labels(work)
    used = {}
    for name, item in sorted(annotations.items()):
        key = item["key"]
        root, _, scale = key.partition("x")
        factor = int(scale or 1)
        field = spec["fields"][root]
        if factor not in (1, 2, 3) or field["role"] != role or (role == "test" and factor != 1):
            raise ValueError(f"Invalid field role or scale {name}")
        with np.load(work/(key+".npz"), allow_pickle=False) as f:
            raw, contrast = f["raw"], f["contrast"]
        if factor == 1 and hashlib.sha256(raw.tobytes()).hexdigest() != field["pixels"]:
            raise ValueError(f"Modified crop for {key}")
        x, y, w, h = item["xy"]
        x1, y1, x2, y2 = x*factor, y*factor, (x+w)*factor, (y+h)*factor
        for l, t, r, b in used.get(root, []):
            if l < x2 and x1 < r and t < y2 and y1 < b:
                raise ValueError(f"Overlapping label blocks in {root}")
        used.setdefault(root, []).append((x1, y1, x2, y2))
        dst = stage(work, key, name, x, y, w, h)
        folder = dst/"astra"
        (folder/"design.txt").write_bytes(item["design"].encode("utf8"))
        with redirect_stdout(io.StringIO()):
            tool.render(name, "astra")
        stats = json.loads((folder/"stats.json").read_text("utf8"))
        if stats["open_ends"] or stats["warnings"]:
            raise ValueError(f"Unresolved endpoint or invalid coordinate in {name}")
        def mask(k):
            with Image.open(folder/(k+".png")) as img:
                return np.array(img) > 0
        valid = mask("valid")
        target = mask("boundary") & valid
        weak = mask("weak") & target
        if not target.any() or valid.mean() < .70:
            raise ValueError(f"Insufficient reviewed area in {name}")
        yield dict(name=name, root=root, x=x, y=y, width=w, height=h, factor=factor, raw=raw,
                   contrast=contrast, target=target, valid=valid, weak=weak)


def credits(spec, role):
    text = ["# Cu grain 0.4.33 · Public copper micrographs", "",
            "Source illustrations are by their respective authors under [CC BY 4.0]"
            "(https://creativecommons.org/licenses/by/4.0/). Cropped, converted to grayscale and "
            "locally preprocessed. Some training panels are area-averaged at 1/2 or 1/3 resolution. "
            "New annotations are AI traces of visible boundaries, including twin lamellae. "
            "These annotations were made for this study. No author endorsement is implied.", ""]
    for doi, paper in spec["papers"].items():
        if paper["role"] != role:
            continue
        figures = sorted(k for k, r in spec["sources"].items() if r["doi"] == doi)
        text += [f"## {paper['title'].replace('<', '&lt;')}", "",
                 " · ".join(paper["authors"]), "", f"[{doi}]({paper['article']})", "",
                 ", ".join(figures), ""]
    return "\n".join(text)


def pack(work, spec, dest):
    import io
    import zipfile
    from grain_nn import EXISTING_FORMAT, read_existing_patches
    from grain_splits import add900_rows, merge, INDEX

    annotations = json.loads((BOOK/"annotations.json").read_text("utf8"))
    all_rows = source_fields(spec)
    tokens = lineage([r for r in all_rows if r["split"] == "train"])
    for known in json.loads(INDEX.read_text("utf8")).values():
        merge(known, lineage(all_rows))
    rows, tiles, parents, blocks, full, seen = [], [], {}, [], [], set()
    for item in supervision(work, spec, annotations, "train"):
        root, name = item["root"], item["name"]
        ref = spec["fields"][root]
        source = spec["sources"][ref["figure"]]
        x, y, w, h = (item[k] for k in ("x", "y", "width", "height"))
        raw, contrast = item["raw"], item["contrast"]
        factor = item["factor"]
        field_id = "cu33-"+root
        parent = dict(id=field_id, folder="fields/"+field_id, split="train", doi=ref["doi"],
                      source_sha256=source["source_sha256"], original_hash=ref["pixels"],
                      license="CC BY 4.0", source_url=source["url"], source_xywh=ref["xywh"])
        parents[field_id] = parent
        label = np.stack([item[k] for k in ("target", "valid", "weak")]).astype(np.uint8)
        pad = ((0, 192-h), (0, 192-w))
        context = np.pad(contrast[y:y+h, x:x+w], pad, mode="reflect")
        planes = np.pad(label, ((0, 0), *pad))
        full.append(np.concatenate((context[None], planes)))
        tiles.append(dict(name=name, pixels=hashlib.sha256(full[-1].tobytes()).hexdigest(),
                          parent=field_id, factor=factor, field_xywh=[x*factor,y*factor,w*factor,h*factor],
                          valid_px=int(label[1].sum()), boundary_px=int(label[0].sum()), weak_px=int(label[2].sum())))
        padded = np.pad(contrast, 32, mode="reflect")
        for dy in range(0, h-31, 32):
            for dx in range(0, w-31, 32):
                b, v, weak = label[:, dy:dy+32, dx:dx+32]
                if v.sum() < 512:
                    continue
                a, c = x+dx, y+dy
                block = padded[c:c+96, a:a+96]
                sig = hashlib.sha256(raw[c:c+32, a:a+32].tobytes()).hexdigest()
                if sig in seen:
                    raise ValueError("Repeated Cu patch")
                seen.add(sig)
                rows.append(dict(id=f"{name}-{dy}-{dx}", tile=name, parent=field_id, field=field_id,
                                 split="train", group="published", doi=ref["doi"], shard="micrographs.npz",
                                 offset=len(rows), pixel_sha256=sig, image_pixels_sha256=ref["pixels"],
                                 xywh=[a*factor,c*factor,32*factor,32*factor], scale_factor=factor,
                                 valid_px=int(v.sum()), boundary_px=int(b.sum()), weak_px=int(weak.sum())))
                blocks.append((block, b, v, weak))
    manifest = dict(format=EXISTING_FORMAT, version="public-cu-0.4.33", patch_size=32, context_size=96,
                    parents=list(parents.values()), samples=rows, training_tiles=tiles, lineage=tokens)
    merge(lineage(list(add900_rows(manifest))), tokens)
    stream = io.BytesIO()
    np.savez(stream, **{k: np.stack(v) for k, v in zip(("contrast","boundary","valid","weak"),
                                                       zip(*blocks, strict=True), strict=True)})
    batch = io.BytesIO()
    np.save(batch, np.stack(full), allow_pickle=False)
    active = {k: {n: v for n, v in spec[k].items() if v.get("role") == "train" or
                  (k == "sources" and v["doi"] in TRAIN)} for k in ("papers", "sources", "fields")}
    active["format"] = spec["format"]
    contents = {"dataset/manifest.json": json.dumps(manifest, indent=1), "dataset/micrographs.npz": stream.getvalue(),
                "dataset/tiles.npy": batch.getvalue(), "CREDITS.md": credits(spec, "train"),
                "sources.json": json.dumps(active, ensure_ascii=False, indent=2),
                "annotations.json": (BOOK/"annotations.json").read_bytes()}
    for key, f in active["fields"].items():
        with np.load(work/(key+".npz"), allow_pickle=False) as pgm:
            gray = pgm["raw"]
        if hashlib.sha256(gray.tobytes()).hexdigest() != f["pixels"]:
            raise ValueError(f"Invalid source {key}")
        raw = io.BytesIO()
        np.save(raw, gray, allow_pickle=False)
        contents[f"fields/cu33-{key}.npy"] = raw.getvalue()
    with zipfile.ZipFile(dest, "x") as z:
        for name, data in contents.items():
            z.writestr(zipfile.ZipInfo(name), data, compress_type=zipfile.ZIP_DEFLATED)
    (images, labels), report = read_existing_patches(dest)
    if (len(images) != len(rows) or np.any(labels[:, 2] > labels[:, 0]) or np.any(labels[:, 0] > labels[:, 1])):
        raise ValueError("Invalid public Cu patch export")
    print(len(full), "training tiles", len(rows), "compatibility patches", report["sha256"])


if __name__ == "__main__":
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument("--sources", type=Path, required=True, help="Original, unmodified article PNGs")
    p.add_argument("--runner", type=Path, default=Path("dist/cu-grain-preprocess-0.4.33.exe"))
    p.add_argument("--staging", type=Path, required=True)
    p.add_argument("--inventory", type=Path, default=BOOK/"sources.json")
    p.add_argument("--output", type=Path, help="Create a new training ZIP")
    args = p.parse_args()
    book = json.loads(args.inventory.read_text("utf8"))
    build(book, args.sources, args.runner, args.staging)
    if args.output:
        prepare_scales(args.staging, book, args.runner)
        pack(args.staging, book, args.output)
