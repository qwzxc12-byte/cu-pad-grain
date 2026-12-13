"""Diagnostic for adjacent grains and the boundaries which separate them.

Works directly on full-size integer maps. Never changes model selection or the reviewed mask.
Each distinct pair is counted once per field irrespective of the length of its common interface.
"""
from collections import Counter

import numpy as np


def contact_table(truth, pred, valid, weak):
    """Return unordered contact pairs. Endpoints outside the scoring mask cannot support a contact."""
    if (valid.ndim != 2 or len({a.shape for a in (truth, pred, valid, weak)}) != 1
            or valid.dtype != bool or weak.dtype != bool
            or any(a.dtype.kind not in "iu" for a in (truth, pred))):
        raise ValueError("정답·예측 번호와 유효·약경계 마스크의 형식을 확인하세요.")
    if not valid.any() or (truth[valid] <= 0).any() or (pred[valid] < 0).any():
        raise ValueError("검수한 화소에 양의 결정립 번호가 필요합니다. 예측 누락은 0으로 표시하세요.")

    # A strict majority is unique. A 50/50 split cannot establish a dominant predicted region.
    ids, compact, area = np.unique(truth[valid], return_inverse=True, return_counts=True)
    predictions, indexes = np.unique(pred[valid], return_inverse=True)
    index, counts = np.unique(compact.astype(np.int64)*len(predictions)+indexes, return_counts=True)
    regions, labels = np.divmod(index, len(predictions))
    ok = (2*counts > area[regions]) & (predictions[labels] != 0)
    dominant = np.zeros(len(ids), dtype=predictions.dtype)
    dominant[regions[ok]] = predictions[labels[ok]]
    grid = np.full(truth.shape, -1, np.int64)
    grid[valid] = compact
    contacts, flags = [], []
    for first, second in ((np.s_[:, :-1], np.s_[:, 1:]), (np.s_[:-1, :], np.s_[1:, :])):
        selected = valid[first] & valid[second] & (truth[first] != truth[second])
        i, j = grid[first][selected], grid[second][selected]
        key = np.minimum(i, j)*len(ids)+np.maximum(i, j)
        contacts.append(key)
        # Use the same top / left pixel convention as the reference boundary raster.
        flags.append(weak[first][selected])
    pairs, indices, lengths = np.unique(np.concatenate(contacts), return_inverse=True, return_counts=True)
    marked = np.bincount(indices[np.concatenate(flags)], minlength=len(pairs))
    a, b = np.divmod(pairs, len(ids))
    output = []
    for x, y, length, weight in zip(a, b, lengths, marked, strict=True):
        left, right = int(dominant[x]), int(dominant[y])
        state = ("unresolved" if not left or not right else
                 "collapsed" if left == right else "separate")
        output.append(dict(a=int(ids[x]), b=int(ids[y]), first=left, second=right,
                           min_area=int(min(area[x], area[y])), sides=int(length), weak_sides=int(weight),
                           state=state))
    return output


GROUPS = ("all", "weak", "other_long", "short", "tiny_neighbor")
STATES = ("separate", "collapsed", "unresolved")


def summarize_contacts(rows):
    """Weak subset requires >=4 shared sides and at least half tagged weak."""
    counters = {group: Counter() for group in GROUPS}
    for row in rows:
        counters["all"][row["state"]] += 1
        kind = ("short" if row["sides"] < 4 else
                "weak" if 2*row["weak_sides"] >= row["sides"] else "other_long")
        counters[kind][row["state"]] += 1
        if row["min_area"] <= 3:
            counters["tiny_neighbor"][row["state"]] += 1
    return {key: dict(n=sum(t.values()), **{name: t[name] for name in STATES})
            for key, t in counters.items()}
