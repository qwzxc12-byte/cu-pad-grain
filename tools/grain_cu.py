"""Cu grain 0.4.33. Choose a trained segmentation head from measured spatial texture.

The default for small, unknown and out-of-domain inputs is the microscope-trained
decoder. An input cannot select the old R3 decoder. Labels and filenames are not inputs.
"""
import numpy as np

POLICY = "cu-microscopy-2026/v1"


def spatial_profile(raw, roi):
    """Distribution of native and smoothed differences, excluding the ROI boundary."""
    from scipy import ndimage

    mask = ndimage.binary_erosion(roi != 0, iterations=5)
    if np.count_nonzero(mask) < 256:
        return None
    stride = max(1, int(np.sqrt(mask.sum()/100000)))
    y, x = np.nonzero(mask[::stride, ::stride])
    if len(y) < 256:
        return None
    y, x = y*stride, x*stride
    gray = raw.astype(np.float32)
    center = gray[y, x]
    spread = float(center.std(dtype=np.float64))
    if spread < 1.:
        return None
    vec = [np.log(spread)]

    def describe(arr):
        values = np.abs(arr).astype(np.float64)
        rms = np.sqrt(np.square(values).mean()) + .1
        vec.append(np.log(rms))
        vec.extend((np.percentile(values, [25, 50, 90, 99.5])/rms).tolist())

    for distance in (1, 2, 4):
        u = gray[y, x+distance]-center
        v = gray[y+distance, x]-center
        describe(np.concatenate((u, v)))
        ax, ay = np.mean(u*u, dtype=np.float64), np.mean(v*v, dtype=np.float64)
        vec.append(abs(np.log((ax+1)/(ay+1))))
    for sigma in (1., 2.):
        smooth = ndimage.gaussian_filter(gray, sigma)
        describe(center - smooth[y, x])
        dx = smooth[y, x+1] - smooth[y, x-1]
        dy = smooth[y+1, x] - smooth[y-1, x]
        describe(np.hypot(dx, dy))
    return np.asarray(vec, dtype=np.float64)


# 39 scalar measurements. The logistic score is a decision statistic, not an
# accuracy estimate. Prefer the real microscope branch on ambiguous inputs.
DIM = 39
MICRO = "cu_microscope"
DETAIL = "cu_affinities"
FORMAT = "grain-r3-384-cnn/v3"


def validate_profile(profile):
    expected = {"mean", "scale", "weights", "intercept", "cutoff", "max_norm"}
    if not isinstance(profile, dict) or set(profile) != expected:
        raise ValueError("0.4.33 영상 특성 설정을 확인하세요.")
    vectors = {}
    for k in ("mean", "scale", "weights"):
        a = np.asarray(profile[k], dtype=np.float64)
        if a.shape != (DIM,) or not np.isfinite(a).all() or (np.abs(a) > 1000).any():
            raise ValueError(f"Invalid Cu profile {k}")
        vectors[k] = a
    if np.any(vectors["scale"] < .01):
        raise ValueError("Invalid Cu profile normalization")
    if (any(type(profile[k]) not in (int, float) for k in ("intercept", "cutoff", "max_norm"))
            or not -1000 <= profile["intercept"] <= 1000 or not .5 <= profile["cutoff"] < 1
            or not 0 < profile["max_norm"] <= 100):
        raise ValueError("Invalid Cu profile decision limits")
    return dict(profile)


def detail_supported(profile, inputs):
    from scipy.special import expit

    if inputs is None:
        return False, None
    z = (inputs - np.asarray(profile["mean"]))/profile["scale"]
    score = float(expit(np.clip(z, -5, 5) @ profile["weights"] + profile["intercept"]))
    supported = score >= profile["cutoff"] and np.linalg.norm(z) <= profile["max_norm"]
    return bool(supported), score


def is_cu(model):
    return getattr(model, "cu_profile", None) is not None


def native_regions(links, raw, roi, trace):
    """Return a direct affinity map, or ask the caller for the trained microscope map."""
    active, score = detail_supported(links.cu_profile, spatial_profile(raw, roi))
    if trace is not None:
        trace.update(route=DETAIL if active else MICRO, affinity_score=score)
    if not active:
        return None
    from grain_links import link_scores, _cores, _contacts
    from cu_affinity import group_regions, complete
    # No inherited regions or starting decoder. Encode the support as one ROI
    # and let the learned 1/3/6/12-pixel pair evidence make every cut.
    base = roi.astype(np.uint32)
    scores = link_scores(links, raw)
    cores = _cores(base, scores, core=.05, singleton=.36)
    regions = group_regions(cores, _contacts(cores, base, scores), links.cu_cost,
                            cutoff=.4, balance=.4, prior=.5)
    return complete(regions, roi != 0)



def interface_evidence(spec):
    """Validate the optional fitted correction to the 36 standard region-pair features."""
    if spec is None:
        return None
    if not isinstance(spec, dict) or set(spec) != {"weights", "intercept", "strength"}:
        raise ValueError("잘못된 Cu 경계 보정 형식입니다.")
    w = np.asarray(spec["weights"], np.float64)
    if (w.shape != (36,) or not np.isfinite(w).all() or np.abs(w).max() > 20
            or type(spec["intercept"]) not in (int, float) or not -20 <= spec["intercept"] <= 20
            or type(spec["strength"]) not in (int, float) or not 0 < spec["strength"] <= 2):
        raise ValueError("잘못된 Cu 경계 보정 계수입니다.")
    return w, float(spec["intercept"]), float(spec["strength"])

