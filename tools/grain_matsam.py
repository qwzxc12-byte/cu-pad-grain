"""Zero-shot MatSAM grain boundaries scored with the same Rust watershed path as the DS comparison."""

import argparse
import sys
from pathlib import Path
from types import SimpleNamespace

import cv2
import numpy as np
from skimage import morphology
from skimage.measure import label
import torch

from grain_nn import json_read, manifest, nn_score, read_gray, reference_for, run_rust
from grain_zpr19 import ROI_MARGIN, ds_roi, labeled_overlay, public_rows, write_report

# Settings from notebooks/matsam_example.ipynb (polycrystalline example, Canny pre-segmentation).
N_PER_SIDE = 32
PRED_IOU_THRESH = 0.90
STABILITY_SCORE_THRESH = 0.92
NMS_THRESH = 0.80
MASK_AREA_LIMIT = 25000


def prompt_points(gray):
    """PromptGenerator(method_type=1) with centroids normalised by width for x and height for y."""
    edges = cv2.Canny(gray, 80, 130)
    edges = morphology.remove_small_objects(label(edges), min_size=15, connectivity=2)
    edges = morphology.dilation(np.uint8(edges > 0) * 255, morphology.square(5))
    contours, _ = cv2.findContours(edges, cv2.RETR_TREE, cv2.CHAIN_APPROX_TC89_KCOS)
    height, width = gray.shape
    centroids = []
    for contour in contours:
        moments = cv2.moments(contour)
        if moments["m00"] != 0:
            centroids.append([moments["m10"] / moments["m00"] / width, moments["m01"] / moments["m00"] / height])
    offset = 1 / (2 * N_PER_SIDE)
    side = np.linspace(offset, 1 - offset, N_PER_SIDE)
    grid = np.stack(np.meshgrid(side, side), axis=-1).reshape(-1, 2)
    return np.concatenate((grid, np.array(centroids).reshape(-1, 2)), axis=0)


def matsam_boundaries(sam, generator_class, gray):
    """Masks -> Laplacian outlines -> the notebook's skeleton clean-up."""
    rgb = np.repeat(gray[:, :, None], 3, axis=2)
    generator = generator_class(
        model=sam, points_per_side=None, point_grids=[prompt_points(gray)],
        pred_iou_thresh=PRED_IOU_THRESH, stability_score_thresh=STABILITY_SCORE_THRESH,
        crop_n_layers=0, crop_n_points_downscale_factor=3,
        box_nms_thresh=NMS_THRESH, crop_nms_thresh=NMS_THRESH,
        points_per_batch=64, min_mask_region_area=0,
    )
    outlines = np.zeros(gray.shape, np.float64)
    masks = generator.generate(rgb)
    for mask in masks:
        region = np.uint8(mask["segmentation"]) * 255
        if region.astype(bool).sum() <= MASK_AREA_LIMIT:
            edge = cv2.Laplacian(region, cv2.CV_8U)
            outlines += morphology.remove_small_objects(label(edge), min_size=50, connectivity=2)
    result = np.uint8(outlines > 0) * 255
    result = morphology.skeletonize(result, method="lee") * 255
    result = morphology.remove_small_objects(label(result), min_size=200, connectivity=2)
    result = morphology.dilation(np.uint8(result > 0) * 255, morphology.square(5))
    result = morphology.erosion(result, morphology.square(3))
    result = morphology.remove_small_objects(label(result), min_size=200, connectivity=2)
    result = morphology.skeletonize(np.uint8(result > 0), method="lee")
    return result > 0, len(masks)


def roi_boundaries(sam, generator_class, image, roi):
    """Run MatSAM on the same Cu ROI box the DS test uses and paste the boundaries back."""
    ys, xs = np.nonzero(roi)
    top, left = max(0, ys.min() - ROI_MARGIN), max(0, xs.min() - ROI_MARGIN)
    bottom, right = min(image.shape[0], ys.max() + 1 + ROI_MARGIN), min(image.shape[1], xs.max() + 1 + ROI_MARGIN)
    boundaries, count = matsam_boundaries(sam, generator_class, np.ascontiguousarray(image[top:bottom, left:right]))
    result = np.zeros(image.shape, np.float32)
    result[top:bottom, left:right] = boundaries
    return result, count


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--runner", type=Path, required=True)
    parser.add_argument("--synthetic", type=Path, required=True, help="synthetic manifest; its test split is scored")
    parser.add_argument("--public", type=Path, required=True, help="public reference manifest from grain_zpr19.py")
    parser.add_argument("--matsam-code", type=Path, required=True)
    parser.add_argument("--checkpoint", type=Path, required=True)
    parser.add_argument("--run", type=Path, required=True)
    args = parser.parse_args()
    for key, value in vars(args).items():
        setattr(args, key, value.resolve())
    if not torch.cuda.is_available():
        parser.error("MatSAM ViT-H needs the CUDA runtime")
    sys.path.insert(0, str(args.matsam_code))
    from utils.segment_anything_ import SamAutomaticMaskGenerator, sam_model_registry

    sam = sam_model_registry["vit_h"](checkpoint=str(args.checkpoint)).to("cuda").eval()
    _, synthetic = manifest(args.synthetic)
    sets = {
        "synthetic-test": [row for row in synthetic if row["split"] == "test"],
        "public": public_rows(args.public),
    }
    args.run.mkdir(parents=True, exist_ok=False)
    context = SimpleNamespace(runner=args.runner)
    for set_name, rows in sets.items():
        results = {"matsam": []}
        for row in rows:
            work = args.run / set_name / row["id"]
            run_rust(args.runner, "prepare", row["path"], work)
            reference = reference_for(args.runner, row, work)
            image = read_gray(row["path"] / "image.pgm")
            with torch.inference_mode():
                boundaries, count = roi_boundaries(sam, SamAutomaticMaskGenerator, image, ds_roi(row))
            result = nn_score(context, row, work, "matsam", 0.5, boundaries, reference)
            if set_name == "public":
                result["group"] = row["split"]
                panels = [("Input", None), ("Reference (draft)", read_gray(work / "truth" / "final.pgm") != 0),
                          ("MatSAM", read_gray(work / "matsam" / "final.pgm") != 0)]
                labeled_overlay(work / "comparison.png", image, panels)
            results["matsam"].append(result)
            print(f"{set_name} {row['id']}: {count} masks, final F1 {result['metrics'].get('final_f1')}", flush=True)
        (args.run / set_name).mkdir(exist_ok=True)
        write_report(args.run / set_name, results, {
            "source": set_name, "model": "MatSAM zero-shot, SAM ViT-H",
            "gpu": torch.cuda.get_device_name(0), "settings": "notebooks/matsam_example.ipynb defaults",
        })


if __name__ == "__main__":
    main()
