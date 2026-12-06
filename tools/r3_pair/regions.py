"""Field inputs of the region-pair merge: watershed over-segmentation and per-field image context.

A field enters as the raw 8-bit input image (the runner's input/image.pgm, the image eval/evaluate.py handed to the
pair adapter in Phase 6), the analysis ROI and the CNN boundary probability map of the whole field.

The over-segmentation is a marker watershed on the CNN probability map after a fixed light Gaussian, with markers
from its h-minima inside the ROI and every ROI pixel in a region (regions meet along 4-neighbour label changes). h
and sigma come with the model.

Inference copy of target/grain-r3-384/pair/pairfield.py (sha256 8493a09f..., the version bound by the Phase 6 lock
and recorded in the fold-0 model) plus boundary_mask() from target/grain-r3-384/common/grainjob.py. The h choice,
reviewed pixels and the S4-basins over-segmentation are training or comparison code and are left out.
"""
from dataclasses import dataclass

import numpy as np
from scipy import ndimage
from skimage.morphology import h_minima
from skimage.segmentation import watershed

# Straight-run features of watershed regions follow region boundaries with at least this CNN score.
RUN_LINE_SCORE = 0.35
# Stripe direction: gradient orientations of pixels with a low CNN score, away from the ROI edge.
STRIPE_MAX_SCORE = 0.2
STRIPE_SMOOTH_DEG = 7


@dataclass
class FieldContext:
    """Per-field arrays (flattened) and constants used by the pair features."""
    shape: tuple
    gray: np.ndarray
    tex: np.ndarray
    prob: np.ndarray
    lines: np.ndarray
    spread: float
    noise: float
    prob_p95: float
    stripe_angle: float
    stripe_strength: float


def watershed_regions(prob, roi, h, sigma):
    """Marker watershed of the smoothed probability map: field region numbers, 0 outside the ROI."""
    smooth = ndimage.gaussian_filter(np.asarray(prob, np.float64), sigma)
    # Outside the ROI the surface lies above every ROI value, so minima and flooding depend on ROI pixels only.
    surface = np.where(roi, smooth, smooth.max() + 1.0)
    markers, count = ndimage.label(h_minima(surface, h).astype(bool) & roi)
    regions = watershed(surface, markers, mask=roi)
    # An ROI component without a marker becomes a region of its own.
    orphans, _ = ndimage.label(roi & (regions == 0))
    regions[orphans > 0] = orphans[orphans > 0] + count
    return regions


def boundary_mask(labels):
    """Grain pixels whose right or lower neighbour is a different non-zero grain (GrainEdits boundary())."""
    right = np.zeros(labels.shape, bool)
    right[:, :-1] = (labels[:, 1:] != 0) & (labels[:, 1:] != labels[:, :-1])
    down = np.zeros(labels.shape, bool)
    down[:-1, :] = (labels[1:, :] != 0) & (labels[1:, :] != labels[:-1, :])
    return (labels != 0) & (right | down)


def run_lines(prob, regions):
    """Lines followed by the straight-run features: watershed region boundaries where the CNN score is at least
    RUN_LINE_SCORE."""
    return boundary_mask(regions) & (prob >= RUN_LINE_SCORE)


def stripe_direction(gray, roi, prob):
    """Dominant stripe direction (radians from the x axis, y pointing down) and its strength (peak / median of the
    orientation histogram). Stripes run across the strongest gradient orientation of low-score pixels."""
    smooth = ndimage.gaussian_filter(gray, 1.0)
    gy, gx = ndimage.sobel(smooth, 0), ndimage.sobel(smooth, 1)
    use = ndimage.binary_erosion(roi, iterations=3) & (prob < STRIPE_MAX_SCORE)
    if np.count_nonzero(use) < 100:
        return 0.0, 1.0
    orientation = np.degrees(np.arctan2(gy[use], gx[use])) % 180.0
    histogram = np.bincount(orientation.astype(np.int64) % 180, weights=gx[use] ** 2 + gy[use] ** 2, minlength=180)
    window = np.ones(STRIPE_SMOOTH_DEG) / STRIPE_SMOOTH_DEG
    half = STRIPE_SMOOTH_DEG // 2
    smoothed = np.convolve(np.r_[histogram[-half:], histogram, histogram[:half]], window, mode="valid")
    peak = int(np.argmax(smoothed))
    strength = float(smoothed[peak] / max(float(np.median(smoothed)), 1e-9))
    return float(np.radians((peak + 0.5 + 90.0) % 180.0)), strength


def field_context(image, roi, prob, lines):
    gray = image.astype(np.float64)
    mean = ndimage.uniform_filter(gray, 5)
    tex = np.sqrt(np.maximum(ndimage.uniform_filter(gray * gray, 5) - mean * mean, 0.0))
    q25, q75 = np.quantile(gray[roi], [0.25, 0.75])
    pairs = roi[1:, :] & roi[:-1, :]
    step = (gray[1:, :] - gray[:-1, :])[pairs]
    # Vertical differences are insensitive to vertical curtaining (as in the product noise estimate).
    noise = 1.4826 * float(np.median(np.abs(step - np.median(step)))) / np.sqrt(2.0) if step.size else 1.0
    angle, strength = stripe_direction(gray, roi, prob)
    return FieldContext(shape=image.shape, gray=gray.ravel(), tex=tex.ravel(), prob=prob.astype(np.float32).ravel(),
                        lines=ndimage.binary_dilation(lines, np.ones((3, 3), bool)).ravel(),
                        spread=max(float(q75 - q25) / 1.349, 1.0), noise=max(noise, 0.5),
                        prob_p95=float(np.quantile(prob[roi], 0.95)), stripe_angle=angle, stripe_strength=strength)

