"""Compare two local checkpoints on independently labeled, held-out Cu images."""

import argparse
import csv
import hashlib
import pickle
import sys
import zipfile
import json
import os
from pathlib import Path
from tempfile import TemporaryDirectory

sys.path.insert(0, str(Path(__file__).resolve().parent))

import numpy as np
from PIL import Image, ImageDraw
import torch
from grain_splits import SampleRegistry, check_held_out, normalize, tokens
from grain_assessment_report import write_html
from grain_assessment import GRAIN_FIELDS, METHODS, field_details, finalize, per_die_rows, write_csv

from grain_links import POLICY as LINK_POLICY
import grain_cu
from grain_annotation import boundary_mask, boundary_scores, trained_model
from grain_nn import (region_metrics as metrics, pixel_area_nm2, json_read, label_boundaries,
                      labeled_region, optional_mask, read_gray, read_labels, run_rust,
                      unpack_reviewed_zip, validate_manifest)


VERSION = "0.4.33"


def reviewed_dataset(path, scratch, *, sample_set=False):
    if sample_set or path.suffix.lower() == ".zip":
        archives = sorted(path.glob("input-*.zip")) if sample_set else [path]
        registry = SampleRegistry()
        members = []
        for number, archive in enumerate(archives):
            members.extend(unpack_reviewed_zip(archive, scratch / f"sample-{number}",
                                                include_development=False, registry=registry))
        if not 1 <= len(members) <= 500:
            raise ValueError("평가할 샘플 수와 데이터셋 목록을 확인하세요.")
        sources = {source for source, _ in members}
        if len(sources) != 1:
            raise ValueError("자료 출처가 서로 다릅니다.")
        path = scratch / "manifest.json"
        data = {"source": sources.pop(), "samples": [row for _, row in members]}
    else:
        data = json_read(path)
    if {r.get("split") for r in data["samples"]} != {"train", "tune", "test"}:
        raise ValueError("훈련·검증·최종 평가가 모두 들어 있는 데이터셋을 선택하세요.")
    source, rows = validate_manifest(path, data)
    for row in rows:
        meta = json_read(row["path"] / "sample.json")
        synthetic_truth = source == "synthetic" and meta.get("label_origin") == "synthetic_truth"
        if (not row.get("original") or row["original"] != meta.get("original_sha256")
                or (meta.get("reviewed") is not True and not synthetic_truth) or meta.get("source") != source):
            raise ValueError(f"{row['id']}: 검수·원본 식별 기록을 확인하세요.")
        if row["split"] == "test" and (not (meta.get("label_origin") == "human_manual" or synthetic_truth)
                                       or meta.get("agent_assisted") or meta.get("cnn_preview_seen") or meta.get("cnn_applied")):
            raise ValueError(f"{row['id']}: 최종 평가는 모델 초안 없이 원본에서 직접 그린 라벨이 필요합니다.")
    return source, rows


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


def error_panel(gray, positions):
    """Centres are expressed in the original crop. Preserve the aspect ratio in the preview."""
    image = Image.fromarray(gray).convert("RGB")
    image.thumbnail((800, 800), Image.Resampling.BILINEAR)
    if max(image.size) < 420:
        scale = 420 / max(image.size)
        image = image.resize(tuple(max(1, int(n*scale)) for n in image.size), Image.Resampling.NEAREST)
    w, h = image.size
    sx, sy = w / gray.shape[1], h / gray.shape[0]
    draw = ImageDraw.Draw(image)
    # Concentric sizes distinguish several error types at the same position.
    for key in ("unmatched_reviewed", "unmatched_predicted", "over_split", "merged", "uncovered_reviewed"):
        for u, v in positions[key]:
            x, y = round((u+.5)*sx-.5), round((v+.5)*sy-.5)
            if key == "unmatched_reviewed":
                for radius, color in ((10, "black"), (9, "#ff6256")):
                    draw.ellipse((x-radius, y-radius, x+radius, y+radius), outline=color, width=2)
            elif key == "uncovered_reviewed":
                for width, color in ((5, "black"), (3, "white")):
                    draw.line((x-5, y, x+5, y), fill=color, width=width)
                    draw.line((x, y-5, x, y+5), fill=color, width=width)
            elif key == "unmatched_predicted":
                for dx in (-7, 7):
                    line = (x-dx, y-7, x+dx, y+7)
                    draw.line(line, "#250035", width=4)
                    draw.line(line, "#f4a1ff", width=2)
            elif key == "over_split":
                draw.polygon([(x, y-6), (x-6, y+4), (x+6, y+4)], fill="#39e5ff", outline="black")
            else:
                draw.rectangle((x-3, y-3, x+3, y+3), fill="#ffdc46", outline="black")
    return image


def weak_panel(raw, truth, pred, valid, weak):
    """Mark only reviewed weak pixels. Hit tests use the native image before any preview resizing."""
    from scipy import ndimage
    from grain_nn import distances, TOLERANCE
    marked = weak & valid & label_boundaries(truth)
    if not marked.any():
        return None
    hit = marked & (distances(valid & label_boundaries(pred)) <= TOLERANCE)
    miss = marked & ~hit
    height, width = raw.shape
    zoom = min(4., min(1080, max(540, width, height))/max(width, height))
    size = (max(1, round(width*zoom)), max(1, round(height*zoom)))
    gray = Image.fromarray((raw.astype(np.float32)*.65).astype(np.uint8))
    preview = np.asarray(gray.resize(size, Image.Resampling.BILINEAR).convert("RGB")).copy()

    def display(mask):
        # Area resampling retains one-pixel references in a reduced preview.
        return np.asarray(Image.fromarray(mask.astype(np.uint8)*255).resize(size, Image.Resampling.BOX)) > 0

    hits, missed = display(hit), display(miss)
    # Keep misses visible on dense images. Only the display mark is widened.
    preview[hits] = (52, 222, 252)
    preview[ndimage.binary_dilation(missed) & ~hits] = (255, 149, 52)
    preview[missed] = (255, 220, 108)
    return Image.fromarray(preview)


def save_panels(work, folder, index, name, raw, truth, pred, valid, positions, weak=None):
    filename = f"field-{index:04d}.png"
    panels = [("overlays", contour_panel(raw, truth, pred, valid)), ("errors", error_panel(raw, positions))]
    if weak is not None and weak.any():
        marked = weak_panel(raw, truth, pred, valid, weak)
        if marked is not None:
            panels.append(("weak", marked))
    for kind, panel in panels:
        preview = work / f"{kind}-before.png"
        if name == "before":
            panel.save(preview)
            continue
        width, height = panel.size
        contour = kind == "overlays"
        titles = ("Raw", "Before + reviewed", "After + reviewed") if contour else ("Before", "After")
        sheet = Image.new("RGB", (len(titles)*width, height+20), "white")
        if contour:
            sheet.paste(Image.fromarray(raw).resize(panel.size, Image.Resampling.BILINEAR), (0, 20))
        with Image.open(preview) as before:
            sheet.paste(before, (width if contour else 0, 20))
        sheet.paste(panel, ((len(titles)-1)*width, 20))
        draw = ImageDraw.Draw(sheet)
        for i, title in enumerate(titles):
            draw.text((i*width+2, 2), title, fill="black")
        sheet.save(folder / kind / filename)
    return filename


def digest_file(path):
    with path.open("rb") as stream:
        return hashlib.file_digest(stream, "sha256").hexdigest()


def test_fingerprints(test):
    keys, records = set(), []
    for row in test:
        keys.update(k for k in tokens(row) if k.startswith(("original:", "image:", "field:")))
        folder = row["path"]
        hashes = {name: digest_file(folder/name) for name in
                  ("image.pgm", "roi.pgm", "uncertain.pgm", "weak.pgm", "voids.pgm", "labels.u32", "sample.json") if (folder/name).is_file()}
        keys.add("pgm:"+hashes["image.pgm"])
        records.append([normalize(row["die"]), row["id"], hashes])
    data = json.dumps(sorted(records), ensure_ascii=True, sort_keys=True, separators=(",", ":"))
    return sorted(keys), hashlib.sha256(data.encode("ascii")).hexdigest()


def previous_overlap(history, keys):
    if not history:
        return False
    for path in history.glob("*/report/test-keys.json"):
        try:
            if path.stat().st_size > 2_000_000:
                continue
            previous = json_read(path)
            if isinstance(previous, list) and not set(keys).isdisjoint(previous):
                return True
        except (OSError, ValueError, TypeError):
            continue
    return False


def load_checked_models(args, test, report):
    """Verify both lineages and freeze both CPU snapshots before scoring the first image."""
    models = {}
    for name, path in (("before", args.before), ("after", args.after)):
        label = "기준" if name == "before" else "후보"
        try:
            model, cutoff = trained_model(path, "cpu", fingerprint=True)
            verified = check_held_out(model, test)
        except (ValueError, OSError, RuntimeError, EOFError, pickle.UnpicklingError) as exc:
            detail = str(exc) if isinstance(exc, ValueError) else "지원되는 전체 .pt 가중치를 확인하세요."
            raise ValueError(f"{label} 모델 · {detail}") from exc
        if args.mode == "pair" and not model.pair_compatible:
            raise ValueError(f"{label} 모델 · R3 DS 또는 이어 학습한 호환 DS가 필요합니다. 다른 구조는 S5를 선택하세요.")
        links = getattr(model, "grain_links", None) if args.mode == "pair" else None
        policy = grain_cu.POLICY if grain_cu.is_cu(links) else LINK_POLICY if links is not None else "none"
        report["checkpoints"][name] = {
            "file": getattr(args, name+"_name", None) or path.name,
            "sha256": model.starting_checkpoint_sha256, "pair_compatible": model.pair_compatible,
            "pair_refinement": policy,
            "texture_limits": links.reference.profile if policy == LINK_POLICY else None,
            "checkpoint_development_ids_checked": verified, "s5_threshold": cutoff if args.mode == "s5" else None}
        models[name] = model, cutoff
    return models


def predict(args, row, name, model, cutoff, raw, roi, *, trace=None):
    work = row["work"]
    contrast = read_gray(work / "contrast.pgm")
    if args.mode == "pair":
        from r3_pair import segment
        return segment(boundary_scores(model, contrast), raw, roi, links=getattr(model, "grain_links", None),
                       contrast=contrast, trace=trace)
    mask = boundary_mask(model, contrast, roi, cutoff)
    edge_path = work / (name+"-edge.pgm")
    Image.fromarray(mask.astype(np.uint8)*255).save(edge_path)
    run_rust(args.runner, "score", row["path"], work / name, "mask", edge_path)
    return read_labels(work / name / "labels.u32", roi.shape)


def evaluation_device(requested):
    # 이전 명령의 auto는 그대로 받아들이되 CUDA가 없을 때 계산을 시작하지 않는다.
    if requested not in ("cuda", "auto") or not torch.cuda.is_available():
        raise ValueError("최종 평가에는 CUDA GPU가 필요합니다. AI 환경 진단을 확인하세요.")
    return "cuda"


def evaluate(args, scratch):
    print("자료 분할과 검수 이력을 확인하고 있습니다.", flush=True)
    dataset = args.dataset.resolve(strict=True)
    sample_set = dataset.is_dir() and getattr(args, "watch_parent", False) and dataset == Path.cwd().resolve()
    if dataset.is_dir() and not sample_set:
        raise ValueError("데이터셋 ZIP 또는 manifest.json 파일을 선택하세요.")
    source, rows = reviewed_dataset(dataset, scratch, sample_set=sample_set)
    test = [row for row in rows if row["split"] == "test"]
    if not test:
        raise ValueError("최종 평가용(test) 영상이 없습니다.")
    device = evaluation_device(args.device)
    keys, fingerprint = test_fingerprints(test)
    report = {
        "format": "cu-grain-comparison/v2", "version": VERSION, "source": source, "test_sha256": fingerprint,
        "split_counts": {k: sum(row["split"] == k for row in rows) for k in ("train","tune","test")},
        "device": device, "mode": args.mode, "pair_threshold": None, "checkpoints": {},
        "runner_sha256": digest_file(args.runner), "torch_version": str(torch.__version__),
        "previous_test_overlap": previous_overlap(getattr(args, "history", None), keys)}
    if args.mode == "pair":
        from r3_pair import default_model
        report["pair_threshold"] = default_model()["pair_threshold"]
    models = load_checked_models(args, test, report)
    print("두 가중치와 최종 평가 자료를 대조했습니다.", flush=True)
    for i, row in enumerate(test):
        row["work"] = scratch / f"test-{i}"
        run_rust(args.runner, "prepare", row["path"], row["work"])
    for folder in ("overlays", "errors", "weak"):
        (scratch / folder).mkdir()
    (scratch / "test-keys.json").write_text(json.dumps(keys), encoding="utf8")
    results, batches = [], {m: [] for m in METHODS}
    coverage = {m: [] for m in METHODS}
    with (scratch / "per-grain.csv").open("w", newline="", encoding="utf-8-sig") as handle:
        writer = csv.writer(handle)
        writer.writerow(GRAIN_FIELDS)
        for name in METHODS:
            model, cutoff = models.pop(name)
            model.to(device)
            for index, row in enumerate(test, 1):
                label = "기준" if name == "before" else "후보"
                print(f"{label} 모델 채점 {index}/{len(test)}", flush=True)
                roi, valid, truth = labeled_region(row)
                if truth is None or not valid.any():
                    raise ValueError(f"{row['id']} · 검수 라벨과 유효 영역을 확인하세요.")
                raw = read_gray(row["path"] / "image.pgm")
                trace = {"route": "s5"}
                pred = predict(args, row, name, model, cutoff, raw, roi, trace=trace)
                weak = optional_mask(row["path"]/"weak.pgm", roi.shape)
                value, positions, batch = field_details(pred, truth, valid, pixel_area_nm2(row), weak=weak,
                    grain_writer=writer, identity=(name, row["die"], row["id"]), coverage=coverage[name])
                batches[name].append(batch)
                file = save_panels(row["work"], scratch, index, name, raw, truth, pred, valid, positions, weak)
                results.append({"method": name, "die": row["die"], "sample": row["id"], "index": index,
                                "inference_route": trace["route"], "texture": trace.get("texture"),
                                "affinity_score": trace.get("affinity_score"),
                                "weak_map": "weak/"+file if value["final_weak_pixels"] else None,
                                "overlay": "overlays/"+file, "error_map": "errors/"+file,
                                "ecd_status": "measured" if value["size_error"] is not None else "no_detection", **value})
                del pred, raw, truth, valid, roi
            del model
    # A CLI manifest can point at mutable sample directories outside this process.
    if not sample_set and dataset.suffix.lower() != ".zip" and test_fingerprints(test)[1] != fingerprint:
        raise ValueError("비교 중 원본, 검수 라벨 또는 화소 크기가 변경되었습니다. 같은 자료로 다시 평가하세요.")
    return finalize(report, results, batches, coverage), results


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    for key in ("dataset", "before", "after", "output"):
        parser.add_argument("--"+key, type=Path, required=True)
    root = Path(__file__).resolve().parents[1]
    runner = f"cu-grain-preprocess-{VERSION}.exe"
    parser.add_argument("--runner", type=Path, default=(root / runner if (root / runner).is_file() else root / "dist" / runner))
    parser.add_argument("--mode", choices=("pair", "s5"), default="pair")
    parser.add_argument("--device", choices=("cuda", "auto"), default="cuda")
    parser.add_argument("--before-name", help=argparse.SUPPRESS)
    parser.add_argument("--after-name", help=argparse.SUPPRESS)
    parser.add_argument("--history", type=Path, help=argparse.SUPPRESS)
    parser.add_argument("--report-zip", action="store_true")
    parser.add_argument("--watch-parent", action="store_true", help=argparse.SUPPRESS)
    args = parser.parse_args()
    if args.watch_parent:
        import threading
        def watch():
            try:
                while os.read(0, 1):
                    pass
            except OSError:
                pass
            os._exit(1)
        threading.Thread(target=watch, daemon=True).start()
    args.runner = args.runner.resolve(strict=True)
    if args.output.exists():
        parser.error("--output에는 새 결과 폴더를 지정하세요.")
    args.output.parent.mkdir(parents=True, exist_ok=True)
    os.environ.setdefault("CUBLAS_WORKSPACE_CONFIG", ":4096:8")
    torch.use_deterministic_algorithms(True)
    torch.backends.cudnn.benchmark = False
    # UI work stays under the lifetime of its parent-owned private scratch directory.
    workspace = Path.cwd() if args.watch_parent else args.output.parent
    with TemporaryDirectory(prefix="cu-eval-", dir=workspace) as directory:
        scratch = Path(directory)
        report, rows = evaluate(args, scratch)
        result = scratch / "results"
        result.mkdir()
        for name in ("overlays", "errors", "weak", "per-grain.csv", "test-keys.json"):
            (scratch / name).rename(result / name)
        (result / "comparison.json").write_text(json.dumps(report, ensure_ascii=False, indent=2, allow_nan=False), encoding="utf-8")
        write_csv(result / "per-sample.csv", rows)
        write_csv(result / "per-die.csv", per_die_rows(report))
        write_csv(result / "ecd-distribution.csv", [dict(method=k, **v) for k, v in report["distribution"].items()])
        write_csv(result / "ecd-bands.csv",
                  [dict(band=k, reviewed=v["reviewed"], method=m, **v[m]) for k,v in report["size_bands"].items() for m in METHODS])
        write_html(result / "report.html", report)
        if args.report_zip:
            with zipfile.ZipFile(scratch / "report.zip", "x", zipfile.ZIP_DEFLATED, compresslevel=2) as archive:
                for file in sorted(result.rglob("*")):
                    if file.is_file() and file.name != "test-keys.json":
                        archive.write(file, file.relative_to(result))
            (scratch / "report.zip").rename(result / "report.zip")
        result.rename(args.output)
    for name, scores in report["die_macro"].items():
        print(name, {k: scores[k] for k in ("count_error", "size_error", "ecd_measured", "ecd_missing",
                                           "no_detection", "ecd_coverage", "instance_f1_50", "boundary_f1_2px")})
    print("공통 영상 ECD", report["paired_ecd"])
    for warning in report["warnings"]:
        print(warning)
    print("채택 검토 가능" if report["decision"]["status"] == "review" else "채택 판단 보류")
    print(args.output / "report.html")
    print(args.output / "comparison.json")


if __name__ == "__main__":
    main()
