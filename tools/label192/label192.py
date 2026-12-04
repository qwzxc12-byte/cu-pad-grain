"""Complete 192 px Cu grain-boundary labels.

view    writes zoomed, gridded views of a tile (raw, enhanced, and the current labels).
render  rasterizes a design file into one-pixel boundary masks and reports open ends.

Design file syntax, one item per line, tile pixel coordinates (x right, y down, floats allowed):
  S x,y x,y ...      strong boundary polyline (snapped to the local contrast step, radius 2)
  W x,y x,y ...      weak boundary polyline (faint but certain)
  S/0 or W/0 ...     no snapping; S/1, S/3 set the snap radius in pixels
  U x,y x,y x,y ...  uncertain polygon, excluded from training and scoring
  X x,y x,y x,y ...  non-Cu polygon (void, pore, other layer, text, scale bar)
  # comment
"""
import argparse
import json

import cv2
import numpy as np
from PIL import Image, ImageDraw, ImageFont
from scipy.ndimage import convolve, gaussian_filter, gaussian_filter1d, map_coordinates
from skimage.morphology import skeletonize

from common192 import ROOT

TILES = ROOT / "tiles"
try:
    FONT = ImageFont.truetype("C:/Windows/Fonts/consola.ttf", 13)
except OSError:
    FONT = ImageFont.load_default()
ROLES = ("astra", "review")


def load(tile):
    folder = TILES / tile
    meta = json.loads((folder / "meta.json").read_text(encoding="utf-8"))
    context = np.array(Image.open(folder / "context.png"))
    return folder, meta, context


def enhance(gray):
    blurred = cv2.GaussianBlur(gray, (0, 0), 1.0)
    clahe = cv2.createCLAHE(clipLimit=2.5, tileGridSize=(4, 4)).apply(blurred)
    low, high = np.percentile(clahe, [1, 99])
    return np.clip((clahe.astype(float) - low) * 230 / max(high - low, 8) + 12, 0, 255).astype(np.uint8)


def parse(path):
    items = []
    for number, line in enumerate(path.read_text(encoding="utf-8").splitlines(), 1):
        words = line.split("#")[0].split()
        if not words:
            continue
        kind, _, radius = words[0].partition("/")
        if kind not in ("S", "W", "U", "X"):
            raise ValueError(f"line {number}: unknown item {words[0]}")
        points = np.array([[float(v) for v in pair.split(",")] for pair in words[1:]])
        if points.ndim != 2 or points.shape[1] != 2 or len(points) < (3 if kind in "UX" else 2):
            raise ValueError(f"line {number}: too few x,y points")
        items.append((kind, int(radius) if radius else 2, points, number))
    return items


def snap(points, smoothed, radius):
    """Move a hand-placed polyline onto the strongest nearby contrast step along its normal."""
    arc = np.r_[0.0, np.linalg.norm(np.diff(points, axis=0), axis=1).cumsum()]
    path = np.stack([np.interp(np.linspace(0, arc[-1], max(3, round(arc[-1] / 1.5) + 1)), arc, c)
                     for c in points.T], axis=1)
    if radius == 0:
        return path
    tangent = gaussian_filter1d(np.gradient(path, axis=0), 1.2, axis=0, mode="nearest")
    normal = tangent[:, ::-1] * np.array([-1, 1])
    normal /= np.maximum(1e-6, np.linalg.norm(normal, axis=1, keepdims=True))
    offsets = np.arange(-radius, radius + 1)

    def sample(shift):
        coords = path[:, None, :] + normal[:, None, :] * (offsets[None, :, None] + shift)
        return map_coordinates(smoothed, [coords[:, :, 1], coords[:, :, 0]], order=1, mode="nearest")

    contrast = np.abs(sample(1.8) - sample(-1.8))
    score = contrast / (2.0 + contrast.max(axis=1, keepdims=True)) - 0.12 * (np.abs(offsets) / radius) ** 2
    move = -0.2 * (offsets[:, None] - offsets[None, :]) ** 2
    total, back = score[0], []
    for row in score[1:]:
        options = total[:, None] + move
        back.append(options.argmax(axis=0))
        total = row + options.max(axis=0)
    chosen = [total.argmax()]
    for step in reversed(back):
        chosen.append(step[chosen[-1]])
    delta = gaussian_filter1d(offsets[chosen[::-1]].astype(float), 1, mode="nearest")
    # Keep the ends where they were placed so junctions stay joined.
    delta[0] = delta[-1] = 0
    return path + normal * delta[:, None]


def endpoints(skeleton):
    neighbours = convolve(skeleton.astype(np.uint8), np.ones((3, 3), np.uint8), mode="constant") - skeleton
    return np.argwhere(skeleton & (neighbours == 1))


def render(tile, role):
    folder, meta, context = load(tile)
    ox, oy = meta["context_offset"]
    w, h = meta["source_xywh"][2:]
    smoothed = gaussian_filter(context.astype(np.float32), 1.2)
    strong = np.zeros((h, w), np.uint8)
    weak = strong.copy()
    uncertain = strong.copy()
    cu = np.full((h, w), 255, np.uint8)
    warnings = []
    design = folder / role / "design.txt"
    for kind, radius, points, number in parse(design):
        if (points < -2).any() or (points[:, 0] > w + 1).any() or (points[:, 1] > h + 1).any():
            warnings.append(f"line {number}: point outside the tile")
        if kind in "UX":
            cv2.fillPoly(uncertain if kind == "U" else cu, [np.rint(points).astype(np.int32)], 255 if kind == "U" else 0)
            continue
        trace = snap(points + [ox, oy], smoothed, radius) - [ox, oy]
        cv2.polylines(weak if kind == "W" else strong, [np.rint(trace).astype(np.int32)], False, 255, 1, cv2.LINE_8)
    inside = cu > 0
    boundary = skeletonize((strong | weak) > 0) & inside
    weak_mask = boundary & (cv2.dilate(weak, np.ones((3, 3), np.uint8)) > 0) & ~(strong > 0)
    valid = inside & ~(uncertain > 0)
    # Open ends that do not reach the tile edge, non-Cu or an uncertain area usually mean a missed junction.
    allowed = cv2.dilate(((~inside) | (uncertain > 0)).astype(np.uint8), np.ones((5, 5), np.uint8)) > 0
    allowed[:2, :] = allowed[-2:, :] = True
    allowed[:, :2] = allowed[:, -2:] = True
    open_ends = [[int(x), int(y)] for y, x in endpoints(boundary) if not allowed[y, x]]
    count, _ = cv2.connectedComponents((valid & ~boundary).astype(np.uint8), connectivity=4)
    out = folder / role
    for name, mask in (("boundary", boundary), ("weak", weak_mask), ("cu", inside), ("uncertain", uncertain > 0),
                       ("valid", valid)):
        Image.fromarray(mask.astype(np.uint8) * 255).save(out / f"{name}.png")
    stats = {"role": role, "boundary_px": int(boundary.sum()), "weak_px": int(weak_mask.sum()),
             "valid_fraction": round(float(valid.mean()), 3), "uncertain_fraction": round(float((uncertain > 0).mean()), 3),
             "regions": int(count - 1), "open_ends": open_ends, "warnings": warnings}
    (out / "stats.json").write_text(json.dumps(stats, indent=1), encoding="utf-8")
    view(tile, role, None, 4)
    print(json.dumps({k: v for k, v in stats.items() if k != "open_ends"} | {"open_end_count": len(open_ends)}))
    if open_ends:
        print("open ends (x,y):", open_ends[:40])


def panel(image, box, zoom, offset, title, size, labels=None):
    """Zoom a context crop and draw tile-coordinate grid lines every 16 px."""
    x, y, bw, bh = box
    ox, oy = offset
    pad = 12
    left, top = max(0, x + ox - pad), max(0, y + oy - pad)
    right = min(image.shape[1], x + ox + bw + pad)
    bottom = min(image.shape[0], y + oy + bh + pad)
    crop = Image.fromarray(image[top:bottom, left:right]).convert("RGB")
    crop = crop.resize((crop.width * zoom, crop.height * zoom), Image.Resampling.NEAREST if zoom >= 6 else Image.Resampling.LANCZOS)
    frame = Image.new("RGB", (crop.width + 44, crop.height + 40), "#10181d")
    frame.paste(crop, (44, 40))
    draw = ImageDraw.Draw(frame)
    draw.text((44, 2), title, font=FONT, fill="#ffe08a")

    def to_px(tx, ty):
        return 44 + (tx + ox - left) * zoom, 40 + (ty + oy - top) * zoom

    step = 8 if zoom >= 8 else 16
    for tx in range((x // step) * step, x + bw + 1, step):
        px, _ = to_px(tx, 0)
        if 44 <= px <= frame.width:
            draw.line((px, 40, px, frame.height), fill=(90, 220, 255) if tx % 32 == 0 else (60, 120, 140), width=1)
            draw.text((px - 8, 22), str(tx), font=FONT, fill="white")
    for ty in range((y // step) * step, y + bh + 1, step):
        _, py = to_px(0, ty)
        if 40 <= py <= frame.height:
            draw.line((44, py, frame.width, py), fill=(90, 220, 255) if ty % 32 == 0 else (60, 120, 140), width=1)
            draw.text((2, py - 7), str(ty), font=FONT, fill="white")
    tx0, ty0 = to_px(0, 0)
    tx1, ty1 = to_px(*size)
    draw.rectangle((tx0, ty0, tx1, ty1), outline=(255, 120, 0), width=2)
    return frame


def view(tile, role, box, zoom):
    folder, meta, context = load(tile)
    w, h = meta["source_xywh"][2:]
    box = box or (0, 0, w, h)
    offset = meta["context_offset"]
    views = folder / "views"
    views.mkdir(exist_ok=True)
    tag = "full" if box == (0, 0, w, h) else "x{}-y{}-w{}-h{}".format(*box)
    paths = []
    for name, image in (("raw", context), ("enhanced", enhance(context))):
        path = views / f"{tag}-{name}.png"
        panel(image, box, zoom, offset, f"{tile} {name} tile coords", (w, h)).save(path)
        paths.append(path)
    if role and (folder / role / "boundary.png").exists():
        base = np.repeat(enhance(context)[:, :, None], 3, axis=2).astype(np.float32) * 0.85
        ox, oy = offset
        layers = {n: np.array(Image.open(folder / role / f"{n}.png")) > 0 for n in ("boundary", "weak", "cu", "uncertain")}
        region = base[oy:oy + h, ox:ox + w]
        region[~layers["cu"]] *= 0.35
        region[layers["uncertain"]] = region[layers["uncertain"]] * 0.5 + np.array([255, 140, 0]) * 0.5
        region[layers["boundary"]] = [255, 40, 70]
        region[layers["weak"]] = [255, 225, 30]
        base[oy:oy + h, ox:ox + w] = region
        path = views / f"{tag}-{role}-overlay.png"
        panel(base.astype(np.uint8), box, zoom, offset, f"{tile} {role}: red strong, yellow weak, orange uncertain", (w, h), labels=True).save(path)
        paths.append(path)
    for path in paths:
        print(path)


def main():
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    sub = parser.add_subparsers(dest="command", required=True)
    v = sub.add_parser("view")
    v.add_argument("tile")
    v.add_argument("--role", choices=ROLES)
    v.add_argument("--box", type=int, nargs=4, metavar=("X", "Y", "W", "H"))
    v.add_argument("--zoom", type=int, default=4)
    r = sub.add_parser("render")
    r.add_argument("tile")
    r.add_argument("--role", choices=ROLES, required=True)
    args = parser.parse_args()
    if args.command == "view":
        view(args.tile, args.role, tuple(args.box) if args.box else None, args.zoom)
    else:
        render(args.tile, args.role)


if __name__ == "__main__":
    main()

