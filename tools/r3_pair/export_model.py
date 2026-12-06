"""Write pair-lr-ds-fold0.json from the Phase 6 fold-0 pair model. Development only; the analyzer never runs it.

Run with the round 3 environment of the FIB-SEM workspace (sklearn 1.8, torch), for example
  & '<FIB-SEM>/target/grain-nn-venv/Scripts/python.exe' -B -P -X utf8 tools/r3_pair/export_model.py --source-root '<FIB-SEM>'
The script reads the Phase 6 plan, lock and decision, checks the SHA-256 of the pickle, the DS checkpoint and the
pair sources against the lock, unpickles the trusted local model.pkl, writes its fitted numbers as plain JSON with
their provenance, and checks that r3_pair.model.predict() reproduces sklearn's probabilities bit for bit.
"""
import argparse
import hashlib
import json
import pickle
import platform
import sys
from pathlib import Path

import numpy as np
import sklearn
import torch

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
from r3_pair.graph import FEATURES  # noqa: E402
from r3_pair.model import MODEL_PATH, SCHEMA, content_digest, load_model, logit, predict  # noqa: E402

LOCK = "시연 결과/label384/lock.json"
PLAN = "시연 결과/label384/plans/phase6.json"
DECISION = "시연 결과/label384/runs/decisions/phase6.json"
PAIR_SOURCES = ("pairfield.py", "pairgraph.py", "pairmodel.py")
CHECK_BATCHES = (1, 2, 3, 4, 5, 7, 8, 16, 17, 64, 1000, 4096)


def sha256(path):
    return hashlib.sha256(Path(path).read_bytes()).hexdigest()


def read_json(path):
    return json.loads(Path(path).read_text(encoding="utf-8"))


def phase6_sources(root):
    """Paths and records of the Phase 6 candidate, every file checked against lock.json."""
    lock = read_json(root / LOCK)
    if lock["plan_sha256"] != sha256(root / PLAN):
        raise ValueError("lock.json was written for a different plans/phase6.json")
    plan = read_json(root / PLAN)
    (method,) = [m for m in plan["spec"]["configuration"]["methods"] if m["setting"] == "pair"]
    if method["architecture"] != "ds" or len(method["pair_artifacts"]) != 1:
        raise ValueError("Expected one DS pair method with one pair artifact")
    pickle_path = method["pair_artifacts"][0].format(fold=0)
    checkpoint_path = method["checkpoint"].format(fold=0)
    for relative in (pickle_path, checkpoint_path):
        if sha256(root / relative) != lock["files"][relative]:
            raise ValueError(f"{relative} differs from lock.json")
    pair_dir = Path(method["adapter"]).parent.as_posix()
    sources = {}
    for name in PAIR_SOURCES + ("adapter.py",):
        relative = f"{pair_dir}/{name}"
        sources[name] = sha256(root / relative)
        if sources[name] != lock["scripts_sha256"][relative]:
            raise ValueError(f"{relative} differs from lock.json")
    return lock, plan, method, pickle_path, checkpoint_path, sources


def sklearn_parts(model, sources):
    """Scaler, classifier and calibrator of a logistic round3 pair model trained with the locked sources."""
    if model.get("schema") != "round3-pair-model/v1" or model.get("kind") != "logistic":
        raise ValueError("Expected a logistic round3-pair-model/v1 model")
    if model["features"] != list(FEATURES) or model["oversegmentation"].get("method") != "watershed":
        raise ValueError("Feature list or over-segmentation differs from r3_pair")
    if any(model["sources_sha256"][name] != sources[name] for name in PAIR_SOURCES):
        raise ValueError("The model was trained with pair sources other than the locked ones")
    names = [name for name, _ in model["base"].steps]
    if names != ["standardscaler", "logisticregression"]:
        raise ValueError(f"Unexpected pipeline steps {names}")
    scaler, classifier = (step for _, step in model["base"].steps)
    calibrator = model["calibrator"]
    if not (scaler.with_mean and scaler.with_std) or scaler.mean_.shape != (len(FEATURES),):
        raise ValueError("Unexpected scaler")
    for name, fitted, width in (("classifier", classifier, len(FEATURES)), ("calibrator", calibrator, 1)):
        if list(fitted.classes_) != [0, 1] or fitted.coef_.shape != (1, width) or fitted.intercept_.shape != (1,):
            raise ValueError(f"Unexpected binary {name}")
    return scaler, classifier, calibrator


def check_predictions(model, scaler, path):
    """The JSON model must give sklearn's probabilities exactly, for several batch sizes."""
    loaded = load_model(path)
    rng = np.random.default_rng(20261206)
    for rows in CHECK_BATCHES:
        X = scaler.mean_ + scaler.scale_ * rng.standard_normal((rows, len(FEATURES))) * 3.0
        raw = model["base"].predict_proba(X)[:, 1]
        calibrated = model["calibrator"].predict_proba(logit(raw))[:, 1]
        mine_calibrated, mine_raw = predict(loaded, X)
        if not (np.array_equal(raw, mine_raw) and np.array_equal(calibrated, mine_calibrated)):
            raise ValueError(f"JSON predictions differ from sklearn for a batch of {rows} rows")
    return len(CHECK_BATCHES)


def main():
    p = argparse.ArgumentParser()
    p.add_argument("--source-root", type=Path, required=True, help="FIB-SEM channelling Contrast workspace")
    p.add_argument("--out", type=Path, default=MODEL_PATH)
    a = p.parse_args()
    root = a.source_root.resolve()
    lock, plan, method, pickle_path, checkpoint_path, sources = phase6_sources(root)
    # Trusted local artifact of the Phase 6 lock, unpickled here only.
    with (root / pickle_path).open("rb") as stream:
        model = pickle.load(stream)
    scaler, classifier, calibrator = sklearn_parts(model, sources)
    state = torch.load(root / checkpoint_path, weights_only=True, map_location="cpu", mmap=True)
    cnn = {key: state[key] for key in ("format", "arch", "architecture", "input")}
    if cnn != dict(format="grain-r3-384-cnn/v1", arch="ds", architecture="GrainBoundaryDS", input="runner-contrast"):
        raise ValueError(f"Unexpected Phase 6 checkpoint metadata {cnn}")
    cnn["phase6_checkpoint_sha256"] = lock["files"][checkpoint_path]
    decision = read_json(root / DECISION)
    spec = model["oversegmentation"]
    document = {
        "schema": SCHEMA,
        "description": "R3 Phase 6 candidate: DS U-Net fold 0 + region-pair merge (lr-ds-base-s1 fold 0), "
                       "watershed over-segmentation of the DS probability map, merge while p >= pair_threshold",
        "features": list(FEATURES),
        "oversegmentation": {"method": "watershed", "h": float(spec["h"]), "sigma": float(spec["sigma"])},
        "pair_threshold": float(method["pair_threshold"]),
        "scaler": {"mean": scaler.mean_.tolist(), "scale": scaler.scale_.tolist()},
        "classifier": {"coef": classifier.coef_[0].tolist(), "intercept": float(classifier.intercept_[0])},
        "calibrator": {"coef": float(calibrator.coef_[0, 0]), "intercept": float(calibrator.intercept_[0])},
        "cnn": cnn,
        "provenance": {
            "workspace": "FIB-SEM channelling Contrast",
            "pair_model": {"path": pickle_path, "sha256": lock["files"][pickle_path]},
            "cnn_checkpoint": {"path": checkpoint_path, "sha256": lock["files"][checkpoint_path],
                               "fold": state.get("fold"), "seed": state.get("seed"), "epoch": state.get("epoch"),
                               "config_sha256": state.get("config_sha256")},
            "lock": {"path": LOCK, "sha256": sha256(root / LOCK), "plan_sha256": lock["plan_sha256"]},
            "plan": {"path": PLAN, "method": method["name"], "plan_digest": plan["plan_digest"]},
            "decision": {"path": DECISION, "sha256": sha256(root / DECISION), "result": decision["decision"]},
            "pair_sources_sha256": sources,
            "training": {"kind": model["kind"], "rounds": model["rounds"], "guide_stop": model["guide_stop"],
                         "papers": model["training"]["papers"], "field_count": len(model["training"]["fields"]),
                         "history": model["history"], "h_rule": model["h_choice"]["rule"],
                         "versions": model["versions"]},
            "exported_with": {"python": platform.python_version(), "numpy": np.__version__,
                              "sklearn": sklearn.__version__},
        },
    }
    del state
    document["content_sha256"] = content_digest(document)
    a.out.write_text(json.dumps(document, indent=1, ensure_ascii=False, allow_nan=False) + "\n", encoding="utf-8")
    batches = check_predictions(model, scaler, a.out)
    print(f"{a.out}: written; sklearn and JSON probabilities identical on {batches} batches")


if __name__ == "__main__":
    main()
