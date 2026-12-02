"""Offline tests of the Zhao et al. DS checkpoint (Zenodo 17986530) against the project's detectors."""

import argparse
import csv
import hashlib
from pathlib import Path
from types import SimpleNamespace

import cv2
import numpy as np
from PIL import Image, ImageDraw, ImageFont
from skimage.morphology import skeletonize
import torch
from torch import nn
from torch.nn import functional as F

from grain_nn import (
    build_unet, choose, evaluate, json_read, json_write, manifest, nn_score, overlay,
    probability, read_gray, reference_for, run_rust, summarize,
)


DS_INPUTS = ("raw", "contrast")
DS_SCALES = (0.5, 1.0, 1.5, 2.0, 3.0, 4.0, 6.0)
DS_THRESHOLDS = (0.05, 0.10, 0.20, 0.30, 0.45, 0.60)
# ModelEval.ThreshVal in the authors' code gives 0.10 for a single raw image at its native size.
AUTHOR_SETTING = {"input": "raw", "scale": 1.0, "threshold": 0.10}
# Context kept around the Cu ROI box, and the tile layout that keeps 6x inputs within 6 GB of GPU memory.
ROI_MARGIN = 16
TILE = 1024
TILE_OVERLAP = 128
# Crop origins in the CC BY 4.0 source figures, recovered by matching each reference overlay.
PUBLIC_SAMPLES = {
    "m14g2_b_ion": {"figure": "materials-14-06394-g002.png", "origin": (2566, 325), "px_nm": 10.0, "split": "tune"},
    "k5_fg": {"figure": "nanomaterials-16-01424-g005.png", "origin": (260, 135), "px_nm": 6.6, "split": "tune"},
    "juang18_f4c": {"figure": None, "origin": None, "px_nm": 44.0, "split": "test"},
}
REPORT_KEYS = (
    "detected_f1", "detected_precision", "detected_recall", "detected_weak_recall",
    "final_f1", "final_precision", "final_recall", "final_weak_recall",
    "final_false_in_large_px", "over_split", "merged", "intercept_error", "ecd_error",
    "bif_error", "gpd_error",
)


def convolution_stack(in_channels, out_channels, depth, normalize=False):
    layers = []
    for index in range(depth):
        channels = in_channels if index == 0 else out_channels
        layers.append(nn.Conv2d(channels, out_channels, kernel_size=3, padding=1))
        if normalize:
            layers.append(nn.BatchNorm2d(out_channels))
        layers.append(nn.ReLU(inplace=True))
    return nn.Sequential(*layers)


class GrainBoundaryDS(nn.Module):
    """Same layers as UNetVGG19_DS in the authors' Models.py, so the released state dict loads strictly."""

    def __init__(self):
        super().__init__()
        widths = (64, 128, 256, 512, 512)
        depths = (2, 2, 4, 4, 4)
        previous = 3
        for level, (width, depth) in enumerate(zip(widths, depths, strict=True), start=1):
            self.add_module(f"encoderconv{level}", convolution_stack(previous, width, depth))
            previous = width
        self.bottleneck = nn.Sequential(
            nn.Conv2d(512, 1024, 3, padding=1), nn.ReLU(inplace=True),
            nn.Conv2d(1024, 1024, 3, padding=1), nn.ReLU(inplace=True),
        )
        previous = 1024
        for level in range(len(widths), 0, -1):
            width = widths[level - 1]
            self.add_module(f"up{level}", nn.Sequential(nn.ConvTranspose2d(previous, width, 2, stride=2)))
            self.add_module(f"decoder{level}", convolution_stack(2 * width, width, depths[level - 1], True))
            previous = width
        self.sideout3 = nn.Conv2d(256, 1, 1)
        self.sideout2 = nn.Conv2d(128, 1, 1)
        self.final_conv = nn.Conv2d(64, 1, 1)

    def forward(self, gray):
        batch = gray.expand(-1, 3, -1, -1)
        skip = []
        for level in range(1, 6):
            batch = getattr(self, f"encoderconv{level}")(batch)
            skip.append(batch)
            batch = F.max_pool2d(batch, 2)
        batch = self.bottleneck(batch)
        side = {}
        for level in range(5, 0, -1):
            batch = getattr(self, f"up{level}")(batch)
            batch = getattr(self, f"decoder{level}")(torch.cat((batch, skip[level - 1]), dim=1))
            head = getattr(self, f"sideout{level}", None)
            if head is not None:
                side[level] = F.interpolate(head(batch), size=gray.shape[-2:], mode="bilinear", align_corners=False)
        full = self.final_conv(batch)
        # Test.py fuses the deep-supervision outputs over probabilities with these weights.
        return (full.sigmoid() + 0.5 * side[2].sigmoid() + 0.25 * side[3].sigmoid()) / 1.75


def checkpoint_hash(path):
    with path.open("rb") as handle:
        return hashlib.file_digest(handle, "sha256").hexdigest()


def load_model(checkpoint, model, wrapped=False, device="cuda"):
    state = torch.load(checkpoint, weights_only=True, map_location="cpu")
    model.load_state_dict(state["state_dict"] if wrapped else state, strict=True)
    return model.eval().to(device)


def network_scores(model, image):
    """Run DS over overlapping tiles and keep each tile's centre."""
    rows, columns = image.shape
    padded = np.pad(image, ((0, -rows % 32), (0, -columns % 32)), mode="edge")
    height, width = padded.shape
    step = TILE - 2 * TILE_OVERLAP
    result = np.zeros(padded.shape, np.float32)
    device = next(model.parameters()).device
    for top in range(0, height, step):
        for left in range(0, width, step):
            y0, x0 = max(0, top - TILE_OVERLAP), max(0, left - TILE_OVERLAP)
            y1, x1 = min(height, top + step + TILE_OVERLAP), min(width, left + step + TILE_OVERLAP)
            tensor = torch.from_numpy(padded[y0:y1, x0:x1]).to(device, dtype=torch.float32)[None, None] / 255
            with torch.inference_mode():
                scores = model(tensor)[0, 0].cpu().numpy()
            bottom, right = min(height, top + step), min(width, left + step)
            result[top:bottom, left:right] = scores[top - y0:bottom - y0, left - x0:right - x0]
    return result[:rows, :columns]


def averaged_scores(model, image):
    """Mean DS scores over the 8 rotations and mirror images of the input (test-time augmentation).

    Paper-grouped cross-validation over 19 publications raised boundary F1 with this average.
    """
    total = np.zeros(image.shape, np.float64)
    for mirrored in (False, True):
        source = image[:, ::-1] if mirrored else image
        for turns in range(4):
            scores = np.rot90(network_scores(model, np.ascontiguousarray(np.rot90(source, turns))), -turns)
            total += scores[:, ::-1] if mirrored else scores
    return (total / 8).astype(np.float32)


def predict(model, image, scale, roi):
    """Run DS on the resized Cu ROI box and return probabilities at the input resolution (0 outside the box)."""
    ys, xs = np.nonzero(roi)
    top, left = max(0, ys.min() - ROI_MARGIN), max(0, xs.min() - ROI_MARGIN)
    bottom, right = min(image.shape[0], ys.max() + 1 + ROI_MARGIN), min(image.shape[1], xs.max() + 1 + ROI_MARGIN)
    box = image[top:bottom, left:right]
    height, width = box.shape
    size = (max(32, round(width * scale)), max(32, round(height * scale)))
    resized = cv2.resize(box, size, interpolation=cv2.INTER_AREA if scale < 1 else cv2.INTER_LINEAR)
    scores = cv2.resize(network_scores(model, resized), (width, height), interpolation=cv2.INTER_LINEAR)
    if not np.isfinite(scores).all():
        raise ValueError("DS predictions must be finite")
    result = np.zeros(image.shape, np.float32)
    result[top:bottom, left:right] = scores
    return result


def setting_name(setting):
    return f"ds-{setting['input']}-x{setting['scale']:g}-t{setting['threshold']:.2f}"


def ds_input(row, work, source):
    return read_gray(row["path"] / "image.pgm" if source == "raw" else work / "contrast.pgm")


def ds_roi(row):
    return read_gray(row["path"] / "roi.pgm") != 0


def ds_score(context, row, work, model, setting, reference, name=None):
    score = predict(model, ds_input(row, work, setting["input"]), setting["scale"], ds_roi(row))
    name = name or setting_name(setting)
    np.save(work / f"{name}-probability.npy", score, allow_pickle=False)
    return nn_score(context, row, work, name, setting["threshold"], score, reference)


def ds_grid(model, rows, run, runner):
    """Score every input, scale and threshold combination on calibration samples."""
    context = SimpleNamespace(runner=runner)
    settings, results = {}, {}
    for row in rows:
        work = run / row["id"]
        run_rust(runner, "prepare", row["path"], work)
        reference = reference_for(runner, row, work)
        roi = ds_roi(row)
        for source in DS_INPUTS:
            image = ds_input(row, work, source)
            for scale in DS_SCALES:
                score = predict(model, image, scale, roi)
                for threshold in DS_THRESHOLDS:
                    setting = {"input": source, "scale": scale, "threshold": threshold}
                    name = setting_name(setting)
                    settings[name] = setting
                    results.setdefault(name, []).append(nn_score(context, row, work, name, threshold, score, reference))
        print(f"DS calibration sample {row['id']} complete", flush=True)
    return settings, results


def public_rows(path):
    data = json_read(path)
    for row in data["samples"]:
        row["path"] = (path.parent / row["dir"]).resolve(strict=True)
    return data["samples"]


def build_public(args):
    """Write scorer-ready sample folders for the reference masks outside the project."""
    args.run.mkdir(parents=True, exist_ok=False)
    samples = []
    for name, source in PUBLIC_SAMPLES.items():
        reference = args.references / name
        labels = np.load(reference / "ref_labels.npy").astype(np.uint32)
        if source["figure"] is None:
            image = read_gray(reference / "roi.pgm")
            roi = read_gray(reference / "roi_mask.pgm") != 0
        else:
            x, y = source["origin"]
            height, width = labels.shape
            figure = np.array(Image.open(args.figures / source["figure"]).convert("L"))
            image = figure[y:y + height, x:x + width]
            # Pixels without a grain ID are suspected voids in the reference draft.
            roi = labels != 0
        uncertain = np.load(reference / "ref_uncertain.npy") != 0
        if not image.shape == roi.shape == labels.shape == uncertain.shape:
            raise ValueError(f"Reference arrays do not align: {name}")
        directory = args.run / name
        directory.mkdir()
        Image.fromarray(image).save(directory / "image.pgm")
        Image.fromarray(roi.astype(np.uint8) * 255).save(directory / "roi.pgm")
        Image.fromarray(uncertain.astype(np.uint8) * 255).save(directory / "uncertain.pgm")
        (labels * roi).astype("<u4").tofile(directory / "labels.u32")
        json_write(directory / "sample.json", {"px_w_nm": source["px_nm"], "px_h_nm": source["px_nm"]})
        samples.append({"id": name, "dir": name, "die": name, "split": source["split"], "group": "public-ion"})
    json_write(args.run / "manifest.json", {"source": "real", "samples": samples})
    print(args.run / "manifest.json", flush=True)


def tune(args):
    source, samples = manifest(args.dataset)
    if source != "synthetic":
        raise ValueError("Calibrate DS on the independent synthetic tuning split first")
    args.run.mkdir(parents=True, exist_ok=False)
    model = load_model(args.checkpoint, GrainBoundaryDS())
    settings, results = ds_grid(model, [r for r in samples if r["split"] == "tune"], args.run, args.runner)
    selected = choose(results, "intercept_error")
    json_write(args.run / "calibration.json", {
        "model": "ZPR19 DS", "source": "synthetic tune", "objective": "intercept_error",
        "setting": settings[selected], "checkpoint_sha256": checkpoint_hash(args.checkpoint),
        "metrics": {name: summarize(rows) for name, rows in results.items()},
    })
    print(f"Selected {selected} using synthetic tuning only", flush=True)


def calibrated_model(args):
    calibration = json_read(args.calibration)
    if checkpoint_hash(args.checkpoint) != calibration["checkpoint_sha256"]:
        raise ValueError("DS checkpoint differs from the calibrated weights")
    return load_model(args.checkpoint, GrainBoundaryDS()), calibration["setting"]


def write_report(run, results, extra):
    summaries = {method: summarize(rows) for method, rows in results.items()}
    groups = sorted({row["group"] for rows in results.values() for row in rows})
    report = {
        **extra,
        "comparison": summaries,
        "groups": {group: {method: summarize([r for r in rows if r["group"] == group])
                           for method, rows in results.items()} for group in groups},
    }
    json_write(run / "report.json", report)
    flat = [{"id": row["id"], "group": row["group"], "method": method, **row["metrics"]}
            for method, rows in results.items() for row in rows]
    keys = sorted(set().union(*(item.keys() for item in flat)) - {"id", "group", "method"})
    with (run / "per_sample.csv").open("w", encoding="utf-8", newline="") as handle:
        writer = csv.DictWriter(handle, ["id", "group", "method", *keys])
        writer.writeheader()
        writer.writerows(flat)
    for method, summary in summaries.items():
        print(method, {key: summary.get(key) for key in REPORT_KEYS}, flush=True)


def test(args):
    """Evaluate the frozen DS settings next to the pilot's frozen detectors on the synthetic test split."""
    source, samples = manifest(args.dataset)
    if source != "synthetic":
        raise ValueError("The held-out comparison uses the synthetic manifest")
    classical = json_read(args.pilot / "classical.json")
    if classical["dataset"] != str(args.dataset):
        raise ValueError("The pilot run was prepared from a different dataset")
    frozen = json_read(args.pilot / "frozen.json")
    own = load_model(args.pilot / "unet.pt", build_unet(torch), wrapped=True)
    model, calibrated = calibrated_model(args)
    args.run.mkdir(parents=True, exist_ok=False)
    context = SimpleNamespace(runner=args.runner)
    results = {name: [] for name in ("canny-40", "classical-tuned", "local-unet", "ds-author", "ds-calibrated")}
    for row in (r for r in samples if r["split"] == "test"):
        work = args.run / row["id"]
        run_rust(args.runner, "prepare", row["path"], work)
        reference = reference_for(args.runner, row, work)
        results["canny-40"].append(evaluate(args.runner, row, work, "canny-40", "canny", 40, reference))
        results["classical-tuned"].append(evaluate(args.runner, row, work, "classical-tuned", *classical["best"], reference))
        score = probability(own, read_gray(work / "contrast.pgm"), torch)
        results["local-unet"].append(nn_score(context, row, work, "local-unet", frozen["unet_threshold"], score, reference))
        results["ds-author"].append(ds_score(context, row, work, model, AUTHOR_SETTING, reference, "ds-author"))
        results["ds-calibrated"].append(ds_score(context, row, work, model, calibrated, reference, "ds-calibrated"))
        overlay(work, row, ("truth", "canny-40", "classical-tuned", "local-unet", "ds-calibrated"))
    write_report(args.run, results, {
        "source": "synthetic held-out", "gpu": torch.cuda.get_device_name(0),
        "classical": classical["best"], "local_unet_threshold": frozen["unet_threshold"],
        "ds_author": AUTHOR_SETTING, "ds_calibrated": calibrated,
        "overlay_panels": ["truth", "canny-40", "classical-tuned", "local-unet", "ds-calibrated"],
    })


def labeled_overlay(path, raw, panels):
    height, width = raw.shape
    columns = 2 if width > 480 else len(panels)
    rows = (len(panels) + columns - 1) // columns
    panel_height = height + 27
    image = Image.new("RGB", (columns * width, rows * panel_height), (26, 31, 39))
    draw = ImageDraw.Draw(image)
    font = ImageFont.load_default(size=15)
    for index, (name, edges) in enumerate(panels):
        rgb = np.repeat(raw[:, :, None], 3, axis=2)
        if edges is not None:
            rgb[edges] = (245, 65, 44)
        y, x = divmod(index, columns)
        left, top = x * width, y * panel_height
        image.paste(Image.fromarray(rgb), (left, top + 27))
        draw.text((left + 8, top + 6), name, fill=(255, 255, 255), font=font)
    image.save(path)


def public(args):
    """Calibrate DS on the public tuning masks, then compare every frozen method on all public masks."""
    rows = public_rows(args.dataset)
    classical = json_read(args.pilot / "classical.json")
    frozen = json_read(args.pilot / "frozen.json")
    own = load_model(args.pilot / "unet.pt", build_unet(torch), wrapped=True)
    model, synthetic_setting = calibrated_model(args)
    args.run.mkdir(parents=True, exist_ok=False)
    settings, grid = ds_grid(model, [r for r in rows if r["split"] == "tune"], args.run / "calibration", args.runner)
    # The public masks exclude uncertain regions, so final boundary F1 is the calibration objective here.
    selected = max(grid, key=lambda name: summarize(grid[name])["final_f1"])
    public_setting = settings[selected]
    json_write(args.run / "calibration.json", {
        "source": "public tune", "objective": "final_f1", "setting": public_setting,
        "metrics": {name: summarize(items) for name, items in grid.items()},
    })
    print(f"Selected {selected} on the public tuning masks", flush=True)
    context = SimpleNamespace(runner=args.runner)
    methods = ("canny-40", "classical-tuned", "local-unet", "ds-author", "ds-synthetic", "ds-public")
    results = {name: [] for name in methods}
    for row in rows:
        work = args.run / row["id"]
        run_rust(args.runner, "prepare", row["path"], work)
        reference = reference_for(args.runner, row, work)
        row_results = {
            "canny-40": evaluate(args.runner, row, work, "canny-40", "canny", 40, reference),
            "classical-tuned": evaluate(args.runner, row, work, "classical-tuned", *classical["best"], reference),
            "local-unet": nn_score(context, row, work, "local-unet", frozen["unet_threshold"],
                                   probability(own, read_gray(work / "contrast.pgm"), torch), reference),
            "ds-author": ds_score(context, row, work, model, AUTHOR_SETTING, reference, "ds-author"),
            "ds-synthetic": ds_score(context, row, work, model, synthetic_setting, reference, "ds-synthetic"),
            "ds-public": ds_score(context, row, work, model, public_setting, reference, "ds-public"),
        }
        for name, result in row_results.items():
            result["group"] = row["split"]
            results[name].append(result)
        raw = read_gray(row["path"] / "image.pgm")
        panels = [("Input", None), ("Reference (draft)", read_gray(work / "truth" / "final.pgm") != 0)]
        panels += [(name, read_gray(work / name / "final.pgm") != 0)
                   for name in ("canny-40", "ds-author", "ds-public")]
        labeled_overlay(work / "comparison.png", raw, panels)
    write_report(args.run, results, {
        "source": "public ion-channelling figures with AI-drafted reference masks",
        "gpu": torch.cuda.get_device_name(0), "ds_author": AUTHOR_SETTING,
        "ds_synthetic": synthetic_setting, "ds_public": public_setting,
        "groups_meaning": "tune = used to choose ds-public, test = held out from ds-public",
    })


def apply(args):
    """Write DS and comparison overlays for samples without grain IDs."""
    rows = public_rows(args.dataset)
    frozen = json_read(args.own_settings)
    own = load_model(args.own_checkpoint, build_unet(torch), wrapped=True)
    model, setting = calibrated_model(args)
    args.run.mkdir(parents=True, exist_ok=True)
    for row in rows:
        work = args.run / row["id"]
        run_rust(args.runner, "prepare", row["path"], work)
        raw = read_gray(row["path"] / "image.pgm")
        roi = read_gray(row["path"] / "roi.pgm") != 0
        contrast = read_gray(work / "contrast.pgm")
        networks = [("local-unet", frozen["unet_threshold"], probability(own, contrast, torch)),
                    ("ds", setting["threshold"], predict(model, ds_input(row, work, setting["input"]), setting["scale"], roi))]
        canny = work / "canny-40"
        run_rust(args.runner, "score", row["path"], canny, "canny", "40")
        panels = [("Input", None), ("Canny 40", read_gray(canny / "final.pgm") != 0)]
        for name, cutoff, scores in networks:
            mask = skeletonize((scores >= cutoff) & roi)
            mask_path = work / f"{name}-mask.pgm"
            Image.fromarray(mask.astype(np.uint8) * 255).save(mask_path)
            run_rust(args.runner, "score", row["path"], work / name, "mask", str(mask_path))
            panels.append((name, read_gray(work / name / "final.pgm") != 0))
        labeled_overlay(work / "comparison.png", raw, panels)
        print(f"{row['id']}: {work / 'comparison.png'}", flush=True)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("action", choices=("build-public", "tune", "test", "public", "apply"))
    parser.add_argument("--runner", type=Path)
    parser.add_argument("--dataset", type=Path)
    parser.add_argument("--run", type=Path, required=True)
    parser.add_argument("--checkpoint", type=Path)
    parser.add_argument("--calibration", type=Path)
    parser.add_argument("--pilot", type=Path, help="grain_nn.py run holding classical.json, frozen.json and unet.pt")
    parser.add_argument("--references", type=Path, help="folder holding the reference mask drafts")
    parser.add_argument("--figures", type=Path, help="folder holding the CC BY source figures")
    parser.add_argument("--own-checkpoint", type=Path)
    parser.add_argument("--own-settings", type=Path)
    args = parser.parse_args()
    for key, value in vars(args).items():
        if isinstance(value, Path):
            setattr(args, key, value.resolve())
    if args.action == "build-public":
        if args.references is None or args.figures is None:
            parser.error("build-public requires --references and --figures")
        build_public(args)
        return
    if args.runner is None or args.dataset is None or args.checkpoint is None:
        parser.error(f"{args.action} requires --runner, --dataset and --checkpoint")
    if not torch.cuda.is_available():
        parser.error("The CUDA experiment requires a working GPU runtime")
    torch.backends.cudnn.benchmark = False
    torch.backends.cudnn.deterministic = True
    if args.action == "tune":
        tune(args)
        return
    if args.calibration is None:
        parser.error(f"{args.action} requires the frozen synthetic calibration")
    if args.action in ("test", "public") and args.pilot is None:
        parser.error(f"{args.action} requires --pilot")
    if args.action == "apply" and (args.own_checkpoint is None or args.own_settings is None):
        parser.error("apply requires the local comparison checkpoint and settings")
    {"test": test, "public": public, "apply": apply}[args.action](args)


if __name__ == "__main__":
    main()
