"""Compare two local checkpoints on independently labeled, held-out Cu images."""

import argparse
import csv
import hashlib
import json
import os
from pathlib import Path
from tempfile import TemporaryDirectory

import numpy as np
from PIL import Image, ImageDraw
import torch

from grain_annotation import boundary_mask, boundary_scores, trained_model
from grain_nn import (boundary_prf, distances, instance_metrics, json_read, label_boundaries,
                      labeled_region, read_gray, read_labels, run_rust, summarize,
                      unpack_reviewed_zip, validate_manifest)


def reviewed_dataset(path, scratch):
    if path.suffix.lower() == ".zip":
        members = unpack_reviewed_zip(path, scratch / "sample")
        sources = {source for source, _ in members}
        if len(sources) != 1:
            raise ValueError("자료 출처가 서로 다릅니다.")
        path = scratch / "manifest.json"
        data = {"source": sources.pop(), "samples": [row for _, row in members]}
    else:
        data = json_read(path)
    source, rows = validate_manifest(path, data)
    for row in rows:
        meta = json_read(row["path"] / "sample.json")
        synthetic_truth = source == "synthetic" and meta.get("label_origin") == "synthetic_truth"
        if (not row.get("original") or row["original"] != meta.get("original_sha256")
                or (meta.get("reviewed") is not True and not synthetic_truth) or meta.get("source") != source):
            raise ValueError(f"{row['id']}: 검수·원본 식별 기록을 확인하세요.")
        if row["split"] == "test" and (not (meta.get("label_origin") == "human_manual" or synthetic_truth)
                                       or meta.get("agent_assisted") or meta.get("cnn_preview_seen")):
            raise ValueError(f"{row['id']}: 최종 평가는 모델 초안 없이 원본에서 직접 그린 라벨이 필요합니다.")
    return source, rows


def check_held_out(model, rows):
    identities = getattr(model, "development_identity_sha256", None)
    if identities is None:
        return False
    for field, key in (("die", "dies"), ("original", "originals")):
        seen = set(identities[key])
        if any(hashlib.sha256(row[field].encode()).hexdigest() in seen for row in rows):
            raise ValueError("최종 평가용 Die 또는 원본을 이 가중치의 훈련·검증에 이미 사용했습니다.")
    return True


def metrics(pred, truth, valid, pixel_area):
    if not np.any(valid & (truth > 0)):
        raise ValueError("불확실 영역과 ROI 가장자리를 제외하면 검수된 결정립이 없습니다.")
    values = instance_metrics(pred, truth, valid)
    truth_edge = label_boundaries(truth) & valid
    pred_edge = label_boundaries(pred) & valid
    _, boundary = boundary_prf(pred_edge, truth_edge, distances(truth_edge))
    values["boundary_f1_2px"] = boundary["f1"]
    for prefix, labels in (("reviewed", truth), ("predicted", pred)):
        _, counts = np.unique(labels[valid & (labels > 0)], return_counts=True)
        values[prefix+"_count"] = len(counts)
        values[prefix+"_median_ecd_nm"] = float(np.median(2*np.sqrt(counts*pixel_area/np.pi))) if len(counts) else None
    return values


def contour_panel(gray, reviewed, predicted, valid):
    base = Image.fromarray(gray).convert("RGB")
    base.thumbnail((640, 640), Image.Resampling.BILINEAR)
    pixels = np.array(base)
    def visible(edge):
        layer = Image.fromarray((edge & valid).astype(np.uint8)*255)
        return np.asarray(layer.resize(base.size, Image.Resampling.BOX)) > 0
    reference = visible(label_boundaries(reviewed))
    detected = visible(label_boundaries(predicted))
    pixels[reference] = (30, 215, 255)
    pixels[detected] = (255, 85, 65)
    pixels[reference & detected] = (255, 225, 65)
    return Image.fromarray(pixels)


def evaluate(args, scratch):
    source, rows = reviewed_dataset(args.dataset.resolve(strict=True), scratch)
    test = [row for row in rows if row["split"] == "test"]
    overlays = scratch / "overlays"
    overlays.mkdir()
    for i, row in enumerate(test):
        row["work"] = scratch / f"test-{i}"
        run_rust(args.runner, "prepare", row["path"], row["work"])
    device = ("cuda" if torch.cuda.is_available() else "cpu") if args.device == "auto" else args.device
    report = {"source": source, "split_counts": {k: sum(row["split"] == k for row in rows) for k in ("train","tune","test")},
              "device": device, "mode": args.mode, "pair_threshold": 0.4 if args.mode == "pair" else None,
              "checkpoints": {}, "die_macro": {}}
    results = []
    for name, checkpoint in (("before", args.before), ("after", args.after)):
        model, cutoff = trained_model(checkpoint, device, fingerprint=True)
        verified = check_held_out(model, test)
        if args.mode == "pair":
            from r3_pair import segment
            if not model.pair_compatible:
                raise ValueError("R3 DS 배포 가중치 또는 이 모델에서 이어 학습한 DS 후보가 필요합니다. 다른 구조는 --mode s5로 평가하세요.")
        report["checkpoints"][name] = {"file": checkpoint.name, "sha256": model.starting_checkpoint_sha256,
                                       "checkpoint_development_ids_checked": verified,
                                       "s5_threshold": cutoff if args.mode == "s5" else None}
        items = []
        for index, row in enumerate(test):
            work = row["work"]
            roi, valid, truth = labeled_region(row)
            contrast = read_gray(work / "contrast.pgm")
            if args.mode == "pair":
                pred = segment(boundary_scores(model, contrast), read_gray(row["path"] / "image.pgm"), roi)
            else:
                mask = boundary_mask(model, contrast, roi, cutoff)
                edge_path = work / (name+"-edge.pgm")
                Image.fromarray(mask.astype(np.uint8)*255).save(edge_path)
                run_rust(args.runner, "score", row["path"], work / name, "mask", edge_path)
                pred = read_labels(work / name / "labels.u32", truth.shape)
            meta = json_read(row["path"] / "sample.json")
            pixel_area = float(meta["px_w_nm"])*float(meta["px_h_nm"])
            if not np.isfinite(pixel_area) or pixel_area <= 0:
                raise ValueError(f"{row['id']}: 가로·세로 화소 크기를 확인하세요.")
            value = metrics(pred, truth, valid, pixel_area)
            raw = read_gray(row["path"] / "image.pgm")
            panel = contour_panel(raw, truth, pred, valid)
            preview = work / "before.png"
            filename = f"field-{index+1:04d}.png"
            if name == "before":
                panel.save(preview)
            else:
                width, height = panel.size
                sheet = Image.new("RGB", (3*width, height+20), "white")
                sheet.paste(Image.fromarray(raw).resize(panel.size, Image.Resampling.BILINEAR), (0,20))
                with Image.open(preview) as before:
                    sheet.paste(before, (width,20))
                sheet.paste(panel, (2*width,20))
                draw = ImageDraw.Draw(sheet)
                for i, title in enumerate(("Raw", "Before + reviewed", "After + reviewed")):
                    draw.text((i*width+2,2), title, fill="black")
                sheet.save(overlays / filename)
            items.append({"die": row["die"], "metrics": value})
            results.append({"method": name, "die": row["die"], "sample": row["id"], "overlay": "overlays/"+filename, **value})
        report["die_macro"][name] = summarize(items)
        del model
    return report, results


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    for key in ("dataset", "before", "after", "output"):
        parser.add_argument("--"+key, type=Path, required=True)
    parser.add_argument("--runner", type=Path, default=Path(__file__).resolve().parents[1] / "cu-grain-preprocess-0.4.27.exe")
    parser.add_argument("--mode", choices=("pair", "s5"), default="pair")
    parser.add_argument("--device", choices=("auto", "cpu", "cuda"), default="auto")
    args = parser.parse_args()
    args.runner = args.runner.resolve(strict=True)
    if args.output.exists():
        parser.error("--output에는 새 결과 폴더를 지정하세요.")
    args.output.parent.mkdir(parents=True, exist_ok=True)
    os.environ.setdefault("CUBLAS_WORKSPACE_CONFIG", ":4096:8")
    torch.use_deterministic_algorithms(True)
    torch.backends.cudnn.benchmark = False
    with TemporaryDirectory(prefix="cu-eval-", dir=args.output.parent) as directory:
        scratch = Path(directory)
        report, rows = evaluate(args, scratch)
        result = scratch / "results"
        result.mkdir()
        (scratch / "overlays").rename(result / "overlays")
        (result / "comparison.json").write_text(json.dumps(report, ensure_ascii=False, indent=2, allow_nan=False), encoding="utf-8")
        with (result / "per-sample.csv").open("w", newline="", encoding="utf-8-sig") as handle:
            writer = csv.DictWriter(handle, fieldnames=list(rows[0]))
            writer.writeheader()
            writer.writerows(rows)
        result.rename(args.output)
    for name, scores in report["die_macro"].items():
        print(name, {k: scores[k] for k in ("count_error", "size_error", "instance_f1_50", "boundary_f1_2px")})
    print(args.output / "comparison.json")


if __name__ == "__main__":
    main()
