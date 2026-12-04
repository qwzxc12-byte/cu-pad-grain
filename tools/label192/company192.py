"""Add company micrographs to a label192 workspace and coordinate LLM annotators and reviewers.

Commands (run with the training Python and CU_LABEL192_WORKSPACE set):
  init                     create tiles/, fields/ and splits.json in an empty workspace folder
  add IMAGE --die ID --split SPLIT [--roi ROI.png] [--crop X Y W H] [--px-nm W H] [--max-tiles N]
      [--min-cu F] [--condition TEXT]
                           register one image region as a field, run the preprocessing runner and cut 192 px tiles.
                           SPLIT is company_train, company_tune or company_test. One Die and one original image
                           belong to one split only.
  claim ROLE AGENT [--split SPLIT]
                           claim the next company tile to label (ROLE astra) or review (ROLE review) and print its id,
                           or NONE. A reviewer never receives a tile it labeled.
  release TILE ROLE        remove a claim left by a stopped agent so another agent can take the tile
  status [--json]          tile counts and quality flags per company split. Exit code 1 while flags remain.

Image conversion matches the analyzer: 8-bit values are used as they are, 16-bit values are windowed to 8 bit at the
0.1 and 99.9 percentiles of the analysed area (after --crop), and colour images are converted to gray.
"""
import argparse
import hashlib
import json
import os
import re
import subprocess
import sys
import time
from pathlib import Path

import numpy as np
from PIL import Image

from common192 import ROOT, RUNNER, read_json, write_json

COMPANY_SPLITS = ("company_train", "company_tune", "company_test")
ROLES = ("astra", "review")
TILE = 192
MARGIN = 32
OPEN_END_NOTE = re.compile(r"open end\s+(-?\d+(?:\.\d+)?)\s*,\s*(-?\d+(?:\.\d+)?)")


def load_splits():
    path = ROOT / "splits.json"
    return read_json(path) if path.is_file() else {}


def read_gray(path):
    with Image.open(path) as image:
        if image.mode in ("RGB", "RGBA", "P", "LA", "CMYK"):
            image = image.convert("L")
        values = np.array(image)
    if values.ndim != 2:
        raise SystemExit(f"Unsupported image layout {values.shape}: {path}")
    return values


def window8(values):
    if values.dtype == np.uint8:
        return values
    low, high = np.percentile(values, [0.1, 99.9])
    if high <= low:
        raise SystemExit("The analysed area has no contrast.")
    return np.clip((values.astype(np.float64) - low) * 255 / (high - low), 0, 255).round().astype(np.uint8)


def grid(cu, min_cu):
    """Non-overlapping tile grid with the most tiles whose Cu (ROI) fraction is at least min_cu."""
    h, w = cu.shape
    th = min(TILE, h)
    if th < 96 or w < TILE:
        return []
    integral = np.pad(cu.astype(np.int64).cumsum(0).cumsum(1), ((1, 0), (1, 0)))
    best = []
    for dy in range(0, TILE if h >= TILE else 1, 16):
        for dx in range(0, TILE, 16):
            found = []
            for y in range(dy, h - th + 1, th):
                for x in range(dx, w - TILE + 1, TILE):
                    area = integral[y + th, x + TILE] - integral[y, x + TILE] - integral[y + th, x] + integral[y, x]
                    if area >= min_cu * TILE * th:
                        found.append((x, y, TILE, th))
            if len(found) > len(best):
                best = found
    return best


def spread(found, count):
    """Keep at most count tiles, spread evenly over the grid order (top to bottom, left to right)."""
    if len(found) <= count:
        return found
    picks = sorted(set(np.linspace(0, len(found) - 1, count).round().astype(int).tolist()))
    return [found[i] for i in picks]


def company_fields():
    for path in sorted((ROOT / "fields").glob("*/field.json")):
        field = read_json(path)
        if field.get("die") is not None:
            yield field


def init(_args):
    (ROOT / "tiles").mkdir(exist_ok=True)
    (ROOT / "fields").mkdir(exist_ok=True)
    if not (ROOT / "splits.json").exists():
        write_json(ROOT / "splits.json", {})
    print(json.dumps({"workspace": str(ROOT), "splits": sorted(load_splits())}))


def add(args):
    if not RUNNER.is_file():
        raise SystemExit(f"Preprocessing runner not found: {RUNNER}. Set CU_GRAIN_RUNNER.")
    die = args.die.strip()
    slug = re.sub(r"[^A-Za-z0-9_-]", "-", die)
    if not slug.strip("-"):
        raise SystemExit("--die needs letters or digits, for example D07 or W3-D12.")
    data = Path(args.image).read_bytes()
    sha = hashlib.sha256(data).hexdigest()
    image = read_gray(args.image)
    roi_full = read_gray(args.roi) > 0 if args.roi else np.ones(image.shape, bool)
    if roi_full.shape != image.shape:
        raise SystemExit(f"ROI size {roi_full.shape[::-1]} differs from the image size {image.shape[::-1]}.")
    cx, cy, cw, ch = args.crop or (0, 0, image.shape[1], image.shape[0])
    if cx < 0 or cy < 0 or cw < 1 or ch < 1 or cx + cw > image.shape[1] or cy + ch > image.shape[0]:
        raise SystemExit("--crop X Y W H must lie inside the image.")
    for field in company_fields():
        if field["die"] == die and field["split"] != args.split:
            raise SystemExit(f"Die {die} is already in {field['split']}. One Die belongs to one split.")
        if field["source_sha256"] == sha and field["split"] != args.split:
            raise SystemExit(f"This image is already in {field['split']}. One original image belongs to one split.")
        if field["source_sha256"] == sha and field["xywh"] == [cx, cy, cw, ch]:
            raise SystemExit(f"This image region is already the field {field['key']}.")
    gray = window8(image[cy:cy + ch, cx:cx + cw])
    roi = roi_full[cy:cy + ch, cx:cx + cw]
    tiles = spread(grid(roi, args.min_cu), args.max_tiles)
    if not tiles:
        raise SystemExit("No 192 px tile has enough Cu. Give --roi or --crop around the Cu pad, or lower --min-cu.")
    key = f"co-{slug}-{sha[:8]}-x{cx:04d}-y{cy:04d}"
    field_dir = ROOT / "fields" / key
    source = field_dir / "input"
    source.mkdir(parents=True, exist_ok=False)
    Image.fromarray(gray).save(source / "image.pgm")
    Image.fromarray(roi.astype(np.uint8) * 255).save(source / "roi.pgm")
    pw, ph = args.px_nm or (1.0, 1.0)
    (source / "sample.json").write_text(json.dumps({"px_w_nm": pw, "px_h_nm": ph}), encoding="utf-8")
    subprocess.run([str(RUNNER), "prepare", str(source), str(field_dir)], check=True, stdout=subprocess.DEVNULL)
    group = f"company-die:{die}"
    write_json(field_dir / "field.json", {"key": key, "doi": group, "xywh": [cx, cy, cw, ch],
                                          "source_path": Path(args.image).name, "source_sha256": sha, "die": die,
                                          "split": args.split, "condition": args.condition, "px_nm": [pw, ph]})
    added = []
    for x, y, w, h in tiles:
        tile_id = f"{key}-tx{x:04d}-ty{y:04d}"
        out = ROOT / "tiles" / tile_id
        out.mkdir(parents=True, exist_ok=False)
        left, top = max(0, x - MARGIN), max(0, y - MARGIN)
        right, bottom = min(gray.shape[1], x + w + MARGIN), min(gray.shape[0], y + h + MARGIN)
        Image.fromarray(gray[y:y + h, x:x + w]).save(out / "raw.png")
        Image.fromarray(gray[top:bottom, left:right]).save(out / "context.png")
        Image.fromarray(roi[y:y + h, x:x + w].astype(np.uint8) * 255).save(out / "cu-hint.png")
        write_json(out / "meta.json", {"id": tile_id, "split": args.split, "field": key, "doi": group, "die": die,
                                       "condition": args.condition, "license": "company internal",
                                       "source_path": Path(args.image).name, "source_sha256": sha,
                                       "source_xywh": [cx + x, cy + y, w, h], "context_offset": [x - left, y - top]})
        added.append(tile_id)
    splits = load_splits()
    splits.setdefault(args.split, []).extend(added)
    write_json(ROOT / "splits.json", splits)
    print(json.dumps({"field": key, "split": args.split, "die": die, "tiles": added}, ensure_ascii=False, indent=1))


def needs_work(tile, role):
    folder = ROOT / "tiles" / tile
    labeled = (folder / "astra" / "done.json").exists()
    return not labeled if role == "astra" else labeled and not (folder / "review" / "review.json").exists()


def claim(args):
    names = [args.split] if args.split else COMPANY_SPLITS
    splits = load_splits()
    for tile in [t for name in names for t in splits.get(name, [])]:
        folder = ROOT / "tiles" / tile
        if not needs_work(tile, args.role):
            continue
        label_claim = folder / "astra.claim"
        if args.role == "review" and label_claim.exists() and read_json(label_claim)["agent"] == args.agent:
            continue
        try:
            handle = os.open(folder / f"{args.role}.claim", os.O_CREAT | os.O_EXCL | os.O_WRONLY)
        except FileExistsError:
            continue
        with os.fdopen(handle, "w", encoding="utf-8") as stream:
            json.dump({"tile": tile, "role": args.role, "agent": args.agent,
                       "claimed": time.strftime("%Y-%m-%d %H:%M:%S")}, stream)
        print(tile)
        return
    print("NONE")


def release(args):
    lock = ROOT / "tiles" / args.tile / f"{args.role}.claim"
    if not lock.exists():
        raise SystemExit(f"No {args.role} claim on {args.tile}.")
    lock.unlink()
    print(f"released {args.role} claim on {args.tile}")


def tile_flags(tile):
    """Problems that block training on a reviewed company tile."""
    folder = ROOT / "tiles" / tile / "review"
    verdict = read_json(folder / "review.json").get("verdict")
    if verdict not in ("accept", "corrected", "reject"):
        return [f"{tile}: review verdict must be accept, corrected or reject"]
    if verdict == "reject":
        return []
    if not (folder / "boundary.png").exists() or not (folder / "stats.json").exists():
        return [f"{tile}: run render --role review"]
    stats = read_json(folder / "stats.json")
    notes = [(float(x), float(y)) for x, y in OPEN_END_NOTE.findall((folder / "design.txt").read_text(encoding="utf-8"))]
    unexplained = [p for p in stats["open_ends"] if not any(abs(p[0] - x) <= 2 and abs(p[1] - y) <= 2 for x, y in notes)]
    flags = []
    if unexplained:
        flags.append(f"{tile}: {len(unexplained)} open ends without an '# open end x,y' note, first {unexplained[0]}")
    if stats["warnings"]:
        flags.append(f"{tile}: {stats['warnings'][0]}")
    if stats["uncertain_fraction"] > 0.3:
        flags.append(f"{tile}: uncertain area {stats['uncertain_fraction']:.0%} (over 30%)")
    if stats["boundary_px"] == 0:
        flags.append(f"{tile}: no boundary traced")
    return flags


def status(args):
    splits = load_splits()
    report, flags, seen = {}, [], {}
    for name in COMPANY_SPLITS:
        row = {"tiles": 0, "labeled": 0, "reviewed": 0, "verdicts": {}, "dies": [], "in_progress": []}
        dies = set()
        for tile in splits.get(name, []):
            folder = ROOT / "tiles" / tile
            die = read_json(folder / "meta.json").get("die")
            dies.add(die)
            if seen.setdefault(die, name) != name:
                flags.append(f"Die {die} appears in {seen[die]} and {name}")
            row["tiles"] += 1
            row["labeled"] += (folder / "astra" / "done.json").exists()
            if (folder / "review" / "review.json").exists():
                row["reviewed"] += 1
                verdict = read_json(folder / "review" / "review.json").get("verdict")
                row["verdicts"][verdict] = row["verdicts"].get(verdict, 0) + 1
                flags.extend(tile_flags(tile))
            for role in ROLES:
                if (folder / f"{role}.claim").exists() and needs_work(tile, role):
                    row["in_progress"].append(read_json(folder / f"{role}.claim"))
        row["dies"] = sorted(dies)
        report[name] = row
    unreviewed = sum(r["tiles"] - r["reviewed"] for r in report.values())
    ready = not flags and unreviewed == 0 and report["company_train"]["reviewed"] > 0 and report["company_tune"]["reviewed"] > 0
    result = {"workspace": str(ROOT), "splits": report, "unreviewed": unreviewed, "flags": flags,
              "ready_for_training": ready}
    if args.json:
        print(json.dumps(result, ensure_ascii=False, indent=1))
    else:
        for name, row in report.items():
            print(f"{name}: {row['tiles']} tiles, {len(row['dies'])} Dies, labeled {row['labeled']}, "
                  f"reviewed {row['reviewed']} {row['verdicts']}, in progress {len(row['in_progress'])}")
        for flag in flags:
            print("FLAG", flag)
        print("ready_for_training", ready)
    sys.exit(0 if not flags else 1)


def main():
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    sub = parser.add_subparsers(dest="command", required=True)
    sub.add_parser("init")
    a = sub.add_parser("add")
    a.add_argument("image")
    a.add_argument("--die", required=True)
    a.add_argument("--split", required=True, choices=COMPANY_SPLITS)
    a.add_argument("--roi", help="PNG/TIFF mask of the Cu region, same size as IMAGE, nonzero = Cu")
    a.add_argument("--crop", type=int, nargs=4, metavar=("X", "Y", "W", "H"), help="analysed area, for example without the data bar")
    a.add_argument("--px-nm", type=float, nargs=2, metavar=("W", "H"), help="pixel size in nm (default 1 1)")
    a.add_argument("--max-tiles", type=int, default=6)
    a.add_argument("--min-cu", type=float, default=0.9, help="minimum Cu fraction of a tile")
    a.add_argument("--condition", default=None, help="process condition label kept in the metadata")
    c = sub.add_parser("claim")
    c.add_argument("role", choices=ROLES)
    c.add_argument("agent")
    c.add_argument("--split", choices=COMPANY_SPLITS)
    r = sub.add_parser("release")
    r.add_argument("tile")
    r.add_argument("role", choices=ROLES)
    s = sub.add_parser("status")
    s.add_argument("--json", action="store_true")
    args = parser.parse_args()
    {"init": init, "add": add, "claim": claim, "release": release, "status": status}[args.command](args)


if __name__ == "__main__":
    main()
