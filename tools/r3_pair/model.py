"""Fold-0 pair classifier read from plain JSON, greedy merging and the segment() entry point.

The classifier is the Phase 6 candidate's logistic pair model (target/grain-r3-384/pair/runs/lr-ds-base-s1/fold0):
StandardScaler -> LogisticRegression on the 36 pair features, then a sigmoid calibrator on the logit of that
probability. export_model.py wrote its fitted numbers to pair-lr-ds-fold0.json; predict() repeats sklearn 1.8's
arithmetic in the same order, so no sklearn object or pickle is loaded at run time. merge_sequence() and segment()
follow merge_sequence() and run() of target/grain-r3-384/pair/pairmodel.py (sha256 32fbe0eb...) with the stop
threshold fixed by the model file.
"""
import functools
import hashlib
import heapq
import itertools
import json
from pathlib import Path

import numpy as np
from scipy.special import expit

from .graph import FEATURES, RegionGraph
from .regions import field_context, run_lines, watershed_regions

SCHEMA = "cu-r3-pair-model/v1"
MODEL_PATH = Path(__file__).with_name("pair-lr-ds-fold0.json")
# Probabilities are clipped before the calibrator's logit (pairmodel.logit).
LOGIT_CLIP = 1e-6


def content_digest(document):
    """SHA-256 of the model file's content without its own digest field (canonical JSON)."""
    body = {key: value for key, value in document.items() if key != "content_sha256"}
    text = json.dumps(body, sort_keys=True, separators=(",", ":"), allow_nan=False)
    return hashlib.sha256(text.encode("utf-8")).hexdigest()


def finite_numbers(values, count, name):
    array = np.asarray(values, dtype=np.float64)
    if array.shape != (count,) or not np.isfinite(array).all():
        raise ValueError(f"Pair model {name}: expected {count} finite numbers")
    return array


def load_model(path=MODEL_PATH):
    """Validated classifier arrays, over-segmentation, stop threshold and CNN requirement of a pair model file."""
    document = json.loads(Path(path).read_text(encoding="utf-8"))
    if document.get("schema") != SCHEMA or document.get("content_sha256") != content_digest(document):
        raise ValueError(f"{path}: not an unmodified {SCHEMA} file")
    if document["features"] != list(FEATURES):
        raise ValueError(f"{path}: feature list differs from r3_pair.graph.FEATURES")
    spec = document["oversegmentation"]
    h, sigma, threshold = float(spec["h"]), float(spec["sigma"]), float(document["pair_threshold"])
    if spec["method"] != "watershed" or not (h > 0 and sigma > 0 and 0 < threshold < 1):
        raise ValueError(f"{path}: expected a watershed over-segmentation and a stop threshold in (0, 1)")
    size = len(FEATURES)
    scale = finite_numbers(document["scaler"]["scale"], size, "scaler.scale")
    if (scale <= 0).any():
        raise ValueError(f"{path}: scaler.scale must be positive")
    return dict(
        mean=finite_numbers(document["scaler"]["mean"], size, "scaler.mean"),
        scale=scale,
        coef=finite_numbers(document["classifier"]["coef"], size, "classifier.coef").reshape(1, size),
        intercept=finite_numbers([document["classifier"]["intercept"]], 1, "classifier.intercept"),
        calibrator_coef=finite_numbers([document["calibrator"]["coef"]], 1, "calibrator.coef").reshape(1, 1),
        calibrator_intercept=finite_numbers([document["calibrator"]["intercept"]], 1, "calibrator.intercept"),
        h=h, sigma=sigma, pair_threshold=threshold, cnn=dict(document["cnn"]),
    )


@functools.cache
def default_model():
    """The packaged fold-0 model (pair-lr-ds-fold0.json), read once per process."""
    return load_model(MODEL_PATH)


def logit(p):
    p = np.clip(p, LOGIT_CLIP, 1 - LOGIT_CLIP)
    return np.log(p / (1 - p))[:, None]


def predict(model, X):
    """(calibrated same-grain probability, raw classifier probability) per feature row.

    Same operations as sklearn 1.8 Pipeline(StandardScaler, LogisticRegression).predict_proba followed by the
    calibrator's predict_proba: (X - mean) / scale, X @ coef.T + intercept, scipy expit."""
    scaled = (X - model["mean"]) / model["scale"]
    if not np.isfinite(scaled).all():
        raise ValueError("Pair features must be finite")
    raw = expit((scaled @ model["coef"].T + model["intercept"]).reshape(-1))
    calibrated = expit((logit(raw) @ model["calibrator_coef"].T + model["calibrator_intercept"]).reshape(-1))
    correction = model.get("cu_merge")
    if correction is not None:
        weights, bias, strength = correction
        adjustment = np.clip((np.clip(scaled, -3., 3.) @ weights + bias)*strength, -3., 3.)
        calibrated = expit(logit(calibrated).ravel()+adjustment)
    return calibrated, raw


def merge_sequence(graph, model, stop):
    """Greedy merging on the calibrated same-grain probability. Returns [(kept id, removed id, probability)].

    Merges the most likely pair, recomputes the features of the merged region's pairs and of pairs between its
    neighbours, and stops when the best probability is below stop. Ties go to the higher raw probability, then to
    the pair scored first."""
    stamps, heap = {}, []
    counter = itertools.count()

    def score(keys):
        keys = list(keys)
        if not keys:
            return
        X = np.stack([graph.features(k) for k in keys])
        calibrated, raw = predict(model, X)
        for k, p, r in zip(keys, calibrated, raw):
            stamps[k] = stamp = next(counter)
            heapq.heappush(heap, (-float(p), -float(r), stamp, k))

    merges = []
    score(graph.edges)
    while heap:
        negative, _, stamp, key = heapq.heappop(heap)
        if key not in graph.edges or stamps[key] != stamp:
            continue
        p = -negative
        if p < stop:
            break
        keep, changed = graph.merge(*key)
        merges.append((keep, key[0] + key[1] - keep, p))
        score(changed)
    return merges


def segment(prob, image, roi, *, links=None, contrast=None, trace=None):
    """Grain ids of the R3 Phase 6 candidate for one whole field: uint32, 0 outside the ROI.

    prob: the R3 DS U-Net boundary probability of the whole field (grain_annotation.r3_scores on the S3 contrast),
    values in [0, 1]. image: the original 8-bit input image of the same field (the runner's input/image.pgm).
    roi: analysis ROI, nonzero inside. All three have the same shape and are neither cropped nor masked: the
    Gaussian, texture and stripe filters read pixels outside the ROI near its edge, as in Phase 6. Ids are the
    watershed region numbers that survive merging (not consecutive). An empty ROI gives an all-zero map."""
    model = default_model()
    prob = np.asarray(prob, np.float32)
    image = np.asarray(image)
    roi = np.asarray(roi) != 0
    if prob.ndim != 2 or prob.size == 0 or image.shape != prob.shape or roi.shape != prob.shape:
        raise ValueError("prob, image and roi must be nonempty 2D arrays of one shape")
    if image.dtype != np.uint8:
        raise ValueError("image must be the original 8-bit input image")
    if not np.isfinite(prob).all() or prob.min() < 0 or prob.max() > 1:
        raise ValueError("prob must be a finite probability map in [0, 1]")
    if trace is not None:
        trace["route"] = "standard"
    if not roi.any():
        return np.zeros(prob.shape, np.uint32)
    if getattr(links, "cu_profile", None) is not None:
        from grain_cu import native_regions
        result = native_regions(links, image, roi, trace)
        if result is not None:
            return result
        from grain_contours import contours
        prob = np.clip(.55 * prob + .45 * contours(links.cu_contour, image), 0., 1.)
        # Never modify the cached v1/v2 classifier when adjusting a v3 map.
        model = dict(model, cu_merge=getattr(links, "cu_merge", None))
        links = None
    regions = watershed_regions(prob, roi, model["h"], model["sigma"])
    graph = RegionGraph(regions, field_context(image, roi, prob, run_lines(prob, regions)))
    merge_sequence(graph, model, stop=model["pair_threshold"])
    labels = graph.current_labels()
    if links is not None:
        from grain_links import refine
        return refine(links, labels, image, contrast=contrast, trace=trace)
    return labels
