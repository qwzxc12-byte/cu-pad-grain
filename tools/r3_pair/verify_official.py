"""Compare r3_pair with the official Phase 6 pair pipeline on small disposable fields. Development only.

Run with the round 3 environment of the FIB-SEM workspace, for example
  & '<FIB-SEM>/target/grain-nn-venv/Scripts/python.exe' -B -P -X utf8 tools/r3_pair/verify_official.py
      --source-root '<FIB-SEM>' --out '<new temporary folder>'
(-P keeps the r3_pair folder itself off sys.path, so its modules load only as the r3_pair package.)
Each case crops a development field (never a test paper), sets an ROI and goes through the official path: runner
prepare (eval/inference.prepare_field), DS probabilities as eval/inference.probability_map computes them (without its
cache and GPU lock file), and pair/adapter.py with the locked model.pkl. The official grain maps are saved as
reference files; r3_pair.segment() on the same probability map and detect.py on the same inputs (run like the
analyzer, with the bundled modules copied into its work folder) must reproduce them exactly. The script also
compares pair features, classifier probabilities and merge sequences, and grain_annotation's probabilities with the
official ones. summary.json in --out records every result.
"""
import argparse
import hashlib
import importlib.util
import json
import shutil
import subprocess
import sys
from pathlib import Path

import numpy as np
import scipy
import skimage
from PIL import Image
from scipy import ndimage

TOOLS = Path(__file__).resolve().parents[1]
BUNDLED = ("grain_annotation.py", "grain_nn.py", "grain_zpr19.py", "grain_finetune_s4.py", "grain_s4_candidates.py",
           "label192/arch192.py")
PACKAGE = ("__init__.py", "detect.py", "model.py", "graph.py", "regions.py", "pair-lr-ds-fold0.json")
# Development fields of two papers and crop sizes (the second is the 384 x 216 tile size).
FIELDS = (("add-A-lee24-3b", 256, 192), ("new-ma13051211-f2a", 384, 216))
REFUSAL_CHECKPOINTS = ("시연 결과/label192/runs/cnn183-syn2196-e30/convnext/best.pt",
                       "target/grain-r3-384/cnn/runs/ds-base/fold1-seed1/model.pt")
PYTHON_FLAGS = ("-E", "-P", "-X", "utf8", "-u")


def sha256(path):
    return hashlib.sha256(Path(path).read_bytes()).hexdigest()


def official_modules(root):
    """pair/adapter.py loaded the way eval/evaluate.py loads it, and the eval modules it put on sys.path."""
    spec = importlib.util.spec_from_file_location("round3_pair_adapter", root / "target/grain-r3-384/pair/adapter.py")
    adapter = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(adapter)
    import inference
    import pairmodel
    import readers
    import shared
    return adapter, inference, pairmodel, readers, shared


def domains_roi(h, w):
    """Disconnected ROI domains: a block with a hole, a 1 px high strip, a block touching the right edge, and
    islands of one and two pixels."""
    roi = np.zeros((h, w), bool)
    roi[8:h // 2 - 4, 8:w // 2 - 4] = True
    roi[20:30, 20:30] = False
    roi[h // 2, 8:w // 2 - 4] = True
    roi[h // 2 + 4:h - 1, w // 2 + 4:w] = True
    roi[h - 6, 6] = roi[h - 6, 10] = roi[4, w - 6] = True
    roi[h - 10, 20:22] = True
    return roi


def isolated_roi(h, w):
    """Isolated single pixels: every region is alone, so there is no pair to merge."""
    roi = np.zeros((h, w), bool)
    roi[6::12, 6::12] = True
    return roi


def official_scores(inference, torch, checkpoint, contrast, device):
    """eval/inference.probability_map without its cache and GPU lock file."""
    with torch.inference_mode():
        torch.backends.cudnn.benchmark = False
        torch.backends.cudnn.deterministic = True
        network = inference.load_checkpoint(checkpoint, "ds", device)
        scores = inference.averaged_scores(network, contrast)
    inference.validate_scores(scores, contrast.shape)
    return scores


def bundle(folder):
    """The analyzer's module layout: bundled tools at the top, r3_pair/ beside them."""
    for name in BUNDLED:
        (folder / name).parent.mkdir(parents=True, exist_ok=True)
        shutil.copyfile(TOOLS / name, folder / name)
    (folder / "r3_pair").mkdir(parents=True, exist_ok=True)
    for name in PACKAGE:
        shutil.copyfile(TOOLS / "r3_pair" / name, folder / "r3_pair" / name)


def write_inputs(folder, image_pgm, contrast, roi):
    shutil.copyfile(image_pgm, folder / "image.pgm")
    h, w = contrast.shape
    (folder / "contrast.pgm").write_bytes(f"P5\n{w} {h}\n255\n".encode("ascii") + contrast.tobytes())
    (roi.astype(np.uint8) * 255).tofile(folder / "roi.raw")


def run_detect(folder, checkpoint, *extra):
    done = subprocess.run([sys.executable, *PYTHON_FLAGS, str(folder / "r3_pair/detect.py"), "--work", str(folder),
                           "--checkpoint", str(checkpoint), *extra], cwd=folder, capture_output=True, text=True,
                          encoding="utf-8", errors="replace")
    lines = (done.stderr or done.stdout).strip().splitlines()
    return done.returncode, done.stdout.strip(), lines[-1] if lines else ""


def bundled_scores(folder, checkpoint, device, out):
    """grain_annotation probabilities computed in a separate process from the bundled modules."""
    code = ("import sys; sys.path.insert(0, sys.argv[1]); import numpy as np; from PIL import Image; "
            "from grain_annotation import boundary_scores, trained_model; "
            "model, _ = trained_model(sys.argv[2], sys.argv[3], fingerprint=True); "
            "np.save(sys.argv[5], boundary_scores(model, np.array(Image.open(sys.argv[4])))); "
            "print(getattr(model, 'pair_compatible', None))")
    done = subprocess.run([sys.executable, *PYTHON_FLAGS, "-c", code, str(folder), str(checkpoint), device,
                           str(folder / "contrast.pgm"), str(out)], capture_output=True, text=True,
                          encoding="utf-8", errors="replace", check=True)
    return np.load(out), done.stdout.strip()


def graph_checks(pairmodel, model_pkl, prob, image, roi):
    """Official and r3_pair region graphs: edges, features, probabilities and merge sequences."""
    from r3_pair.graph import RegionGraph
    from r3_pair.model import default_model, merge_sequence, predict
    from r3_pair.regions import field_context, run_lines, watershed_regions
    model = default_model()

    def mine():
        regions = watershed_regions(prob, roi, model["h"], model["sigma"])
        return RegionGraph(regions, field_context(image, roi, prob, run_lines(prob, regions)))

    def official():
        return pairmodel.build_graph(prob, image, roi, model_pkl["oversegmentation"])

    first, second = official(), mine()
    keys = list(first.edges)
    result = dict(regions=int(first.labels0.max()), edges=len(keys), edge_keys_equal=keys == list(second.edges))
    if keys:
        X_official = np.stack([first.features(k) for k in keys])
        X_mine = np.stack([second.features(k) for k in keys])
        p_official, raw_official = pairmodel.predict(model_pkl, X_official)
        p_mine, raw_mine = predict(model, X_mine)
        result.update(features_equal=bool(np.array_equal(X_official, X_mine)),
                      probabilities_equal=bool(np.array_equal(p_official, p_mine)
                                               and np.array_equal(raw_official, raw_mine)),
                      tied_initial_probabilities=int(p_mine.size - np.unique(p_mine).size))
    merges_official = pairmodel.merge_sequence(official(), model_pkl, stop=model["pair_threshold"])
    merges_mine = merge_sequence(mine(), model, stop=model["pair_threshold"])
    result.update(merges=len(merges_official), merge_sequence_equal=merges_official == merges_mine)
    return result


def main():
    p = argparse.ArgumentParser()
    p.add_argument("--source-root", type=Path, required=True, help="FIB-SEM channelling Contrast workspace")
    p.add_argument("--out", type=Path, required=True, help="new folder for the disposable fields and results")
    a = p.parse_args()
    root = a.source_root.resolve()
    out = a.out.resolve()
    out.mkdir(parents=True)
    adapter, inference, pairmodel, readers, shared = official_modules(root)
    import torch
    sys.path.append(str(TOOLS))
    from r3_pair import segment
    from r3_pair.model import MODEL_PATH
    provenance = json.loads(MODEL_PATH.read_text(encoding="utf-8"))["provenance"]
    pickle_path = provenance["pair_model"]["path"]
    checkpoint = root / provenance["cnn_checkpoint"]["path"]
    if (sha256(root / pickle_path) != provenance["pair_model"]["sha256"]
            or sha256(checkpoint) != provenance["cnn_checkpoint"]["sha256"]):
        raise ValueError("Pair model or DS checkpoint differs from the exported provenance")
    model_pkl = pairmodel.load_model(root / pickle_path)
    config = {"pair_artifacts": [pickle_path], "pair_threshold": 0.4, "cutoff": 0.5}
    splits = json.loads((shared.DATA / "splits-phase6.json").read_text(encoding="utf-8"))["splits"]
    development = {r["field_id"]: r["doi"] for r in splits["dev"]}
    tests = {r["doi"] for k in ("test-new", "test-old") for r in splits[k]} | set(shared.OLD_TEST)
    devices = ["cpu"] + (["cuda"] if torch.cuda.is_available() else [])
    primary = devices[-1]  # detect.py uses CUDA when it is available
    summary = dict(devices=devices, detect_device=primary, versions=dict(
        python=sys.version.split()[0], numpy=np.__version__, torch=torch.__version__,
        scipy=scipy.__version__, skimage=skimage.__version__), cases={})
    failures = []
    for field_id, width, height in FIELDS:
        doi = development[field_id]
        if doi in tests:
            raise ValueError(f"{field_id} belongs to a test paper")
        source = shared.DATA / "fields" / field_id
        image_full, roi_full = readers.gray(source / "image.png"), readers.mask(source / "roi.png")
        ys, xs = np.nonzero(roi_full)
        y0 = int(np.clip(int(ys.mean()) - height // 2, 0, roi_full.shape[0] - height))
        x0 = int(np.clip(int(xs.mean()) - width // 2, 0, roi_full.shape[1] - width))
        crop = (slice(y0, y0 + height), slice(x0, x0 + width))
        variants = {"field": roi_full[crop], "domains": domains_roi(height, width),
                    "isolated": isolated_roi(height, width)}
        for variant, roi_crop in variants.items():
            case = f"{field_id}-{variant}"
            folder = out / "root/fields" / case
            folder.mkdir(parents=True)
            Image.fromarray(image_full[crop]).save(folder / "image.png")
            Image.fromarray(roi_crop.astype(np.uint8) * 255).save(folder / "roi.png")
            (folder / "field.json").write_text(json.dumps(dict(field_id=case, doi=doi, nm_per_px=None)),
                                               encoding="utf-8")
            contrast, roi, inputs = inference.prepare_field(out / "root", case, shared.doi(doi), out / "cache")
            image = readers.gray(inputs / "image.pgm")
            result = dict(field=field_id, doi=doi, crop_xywh=[x0, y0, width, height], roi_pixels=int(roi.sum()),
                          roi_components=int(ndimage.label(roi)[1]))
            work = out / "work" / case
            bundle(work)
            write_inputs(work, inputs / "image.pgm", contrast, roi)
            for device in devices:
                prob = official_scores(inference, torch, checkpoint, contrast, device)
                reference = adapter.predict(scores=prob, image=image, roi=roi, basins=None, field_id=case, fold=0,
                                            config=config)
                reference.astype("<u4").tofile(out / f"reference-{case}-{device}.u32le")
                labels = segment(prob, image, roi)
                released, compatible = bundled_scores(work, checkpoint, device, out / f"scores-{case}-{device}.npy")
                result[device] = dict(
                    grains=int(np.unique(reference[reference > 0]).size),
                    segment_equal=bool(labels.dtype == reference.dtype and np.array_equal(labels, reference)),
                    segment_uint8_roi_equal=bool(np.array_equal(segment(prob, image, roi.astype(np.uint8) * 255),
                                                                reference)),
                    bundled_scores_equal=bool(np.array_equal(released, prob)),
                    bundled_scores_max_abs_diff=float(np.abs(released.astype(np.float64) - prob).max()),
                    pair_compatible=compatible)
                if device == primary:
                    result[device].update(graph_checks(pairmodel, model_pkl, prob, image, roi))
            code, stdout, last = run_detect(work, checkpoint, "--pair-threshold", "0.4")
            detected = (np.fromfile(work / "regions.u32le", "<u4").reshape(roi.shape)
                        if code == 0 else None)
            reference = np.fromfile(out / f"reference-{case}-{primary}.u32le", "<u4").reshape(roi.shape)
            result["detect"] = dict(exit=code, message=stdout or last,
                                    equal=bool(detected is not None and np.array_equal(detected, reference)))
            if variant == "field":
                prob = np.load(out / f"scores-{case}-{primary}.npy")
                empty = segment(prob, image, np.zeros_like(roi))
                result["empty_roi_all_zero"] = bool(empty.dtype == np.uint32 and not empty.any())
                try:
                    adapter.predict(scores=prob, image=image, roi=np.zeros_like(roi), basins=None, field_id=case,
                                    fold=0, config=config)
                    result["empty_roi_official"] = "returned"
                except Exception as error:  # the official pipeline has no empty-ROI path
                    result["empty_roi_official"] = f"{type(error).__name__}: {error}"
                refusals = {"--pair-threshold 0.5": run_detect(work, checkpoint, "--pair-threshold", "0.5")}
                for other in REFUSAL_CHECKPOINTS:
                    refusals[other] = run_detect(work, root / other)
                result["refusals"] = {k: dict(exit=v[0], message=v[2]) for k, v in refusals.items()}
            summary["cases"][case] = result
            checks = [result[d][k] for d in devices for k in ("segment_equal", "segment_uint8_roi_equal")]
            checks += [result[primary].get(k, True) for k in ("edge_keys_equal", "features_equal",
                                                              "probabilities_equal", "merge_sequence_equal")]
            checks += [result["detect"]["equal"], result.get("empty_roi_all_zero", True)]
            if not all(checks):
                failures.append(case)
            print(case, json.dumps(result, ensure_ascii=False), flush=True)
    summary["failures"] = failures
    (out / "summary.json").write_text(json.dumps(summary, ensure_ascii=False, indent=1), encoding="utf-8")
    print(out / "summary.json", "failures:", failures or "none")
    sys.exit(1 if failures else 0)


if __name__ == "__main__":
    main()
