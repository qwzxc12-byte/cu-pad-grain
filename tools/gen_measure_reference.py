"""pg_measure 기준 자료 만들기.

고정 시드로 합성 번호 지도(Voronoi 조각)를 만들고, numpy·scipy·scikit-image로
pg_measure(Rust)와 다른 방법으로 측정값을 계산해 crates/pg_measure/tests/fixtures/ 에 적는다.
Rust 테스트(crates/pg_measure/tests/reference.rs)가 이 파일을 읽어 자기 결과와 견준다.

다시 돌리면 같은 파일이 나온다(고정 시드, 현재 시각을 쓰지 않는다).

    python tools/gen_measure_reference.py

쓰는 것: numpy, scipy, scikit-image(이 PC의 python 3.12에 있는 판). 만든 파일은 합쳐서 0.5MB쯤이다.

Rust 쪽과 일부러 다르게 한 계산
- 시험선 위치: 분수(Fraction)로 van der Corput 값을 만든다(Rust는 비트 뒤집기).
- 절편: np.diff로 구간의 시작·끝을 찾는다(Rust는 화소를 하나씩 훑는다). 평균은 분수로 계산한다.
- ECD·넓이·무게중심: skimage.measure.regionprops.
- 잘린 grain: scipy.ndimage.binary_dilation(4이웃)으로 cut 마스크를 한 칸 불려 겹치는 번호를 찾는다.
- 접합선의 위·아래: 화소 중심이 선보다 위인지 화소마다 직접 견준다(Rust는 열마다 ceil).
- 깊이: 화소의 네 모서리 모두에서 점과 직선 사이의 거리(외적)를 물리 좌표로 구해 최댓값을 잡는다.
"""

from __future__ import annotations

import math
from fractions import Fraction
from itertools import groupby
from pathlib import Path

import numpy as np
from scipy import ndimage
from scipy.spatial import cKDTree
from skimage.measure import regionprops

ROOT = Path(__file__).resolve().parent.parent
OUT_DIR = ROOT / "crates" / "pg_measure" / "tests" / "fixtures"

LINE_MARGIN = 2  # 시험선을 놓지 않는 bbox 양 끝의 화소 수


# ---------------------------------------------------------------- 합성 지도


def voronoi(w: int, h: int, seeds: int, rng: np.random.Generator, box) -> np.ndarray:
    """box = (x0, y0, x1, y1) 안에 씨앗을 뿌리고, 화소 중심에서 가장 가까운 씨앗의 번호(1부터)를 준다."""
    x0, y0, x1, y1 = box
    pts = np.column_stack([rng.uniform(x0, x1, seeds), rng.uniform(y0, y1, seeds)])
    yy, xx = np.mgrid[0:h, 0:w]
    centres = np.column_stack([xx.ravel() + 0.5, yy.ravel() + 0.5])
    _, idx = cKDTree(pts).query(centres)
    return (idx.reshape(h, w) + 1).astype(np.int64)


def upper_side(w: int, h: int, y0: float, slope: float) -> np.ndarray:
    """화소 중심이 접합선 y = y0 + slope * x 보다 위에 있는 화소."""
    yy, xx = np.mgrid[0:h, 0:w]
    return (yy + 0.5) < (y0 + slope * (xx + 0.5))


# ---------------------------------------------------------------- 시험선


def van_der_corput(j: int) -> Fraction:
    """2진 van der Corput 수열의 j번째 값(1/2, 1/4, 3/4, 1/8, ...)."""
    value, weight = Fraction(0), Fraction(1, 2)
    while j:
        if j & 1:
            value += weight
        weight /= 2
        j >>= 1
    return value


def line_positions(mask: np.ndarray, horizontal: bool, count: int) -> list[int]:
    """영역 bbox에서 양 끝 2화소씩을 뺀 범위 안의 시험선 위치를 고정된 순서로 돌려준다."""
    present = np.flatnonzero(mask.any(axis=1 if horizontal else 0))
    if present.size == 0:
        return []
    lo, hi = int(present[0]), int(present[-1])
    length = (hi - lo + 1) - 2 * LINE_MARGIN
    if length <= 0:
        return []
    start = lo + LINE_MARGIN
    out: list[int] = []
    j = 1
    while len(out) < min(count, length):
        pos = start + math.floor(van_der_corput(j) * length)
        if pos not in out:
            out.append(pos)
        j += 1
    return out


# ---------------------------------------------------------------- 절편


def scan_line(reg: np.ndarray, lab: np.ndarray, cut: np.ndarray, min_run: int):
    """시험선 하나의 Cu 구간: (시작, 끝, 경계 위치들, 시작이 잘린 끝인지, 끝이 잘린 끝인지)."""
    n = reg.size
    step = np.diff(np.concatenate([[0], reg.astype(np.int8), [0]]))
    starts = np.flatnonzero(step == 1)
    ends = np.flatnonzero(step == -1)
    runs = []
    for s, e in zip(starts.tolist(), ends.tolist()):
        if e - s < min_run:
            continue
        seg = lab[s:e]
        bounds = (np.flatnonzero(seg[1:] != seg[:-1]) + s + 1).tolist()
        start_cut = s == 0 or bool(cut[s - 1])
        end_cut = e == n or bool(cut[e])
        runs.append((s, e, bounds, start_cut, end_cut))
    return runs


def intercept_stats(lab, region, cut, positions, horizontal, min_run, px_nm):
    total_len = k_sum = cut_sum = n_runs = valid = 0
    complete: list[float] = []
    run_rows = []
    for pos in positions:
        if horizontal:
            runs = scan_line(region[pos, :], lab[pos, :], cut[pos, :], min_run)
        else:
            runs = scan_line(region[:, pos], lab[:, pos], cut[:, pos], min_run)
        if runs:
            valid += 1
        for s, e, bounds, start_cut, end_cut in runs:
            n_runs += 1
            total_len += e - s
            k_sum += len(bounds)
            cut_sum += int(start_cut) + int(end_cut)
            edges = [s, *bounds, e]
            last = len(edges) - 2
            for i in range(len(edges) - 1):
                if (i == 0 and start_cut) or (i == last and end_cut):
                    continue
                complete.append((edges[i + 1] - edges[i]) * px_nm)
            run_rows.append((pos, s, e, len(bounds), int(start_cut), int(end_cut)))
    weighted = Fraction(k_sum + n_runs) - Fraction(cut_sum, 2)
    mean = float(Fraction(total_len) / weighted) * px_nm if weighted > 0 else None
    return {
        "length_px": total_len,
        "boundaries": k_sum,
        "cut_ends": cut_sum,
        "runs": n_runs,
        "valid_lines": valid,
        "weighted": float(weighted),
        "mean_nm": mean,
        "complete": complete,
        "run_rows": run_rows,
    }


# ---------------------------------------------------------------- ECD


def ecd_stats(lab, region, cut, px_w, px_h):
    """grain별 (번호, 넓이, 잘림, ECD nm, 무게중심 x, y)와 잘리지 않은 grain의 평균 ECD."""
    inside = np.where(region, lab, 0)
    border = np.zeros_like(region)
    border[0, :] = border[-1, :] = True
    border[:, 0] = border[:, -1] = True
    cut_labels = set(np.unique(inside[border & region]).tolist())
    cross = ndimage.generate_binary_structure(2, 1)
    near_cut = ndimage.binary_dilation(cut & ~region, structure=cross)
    cut_labels |= set(np.unique(inside[near_cut & region]).tolist())
    grains = []
    for rp in regionprops(inside):
        cy, cx = rp.centroid
        ecd_nm = rp.equivalent_diameter_area * math.sqrt(px_w * px_h)
        grains.append((rp.label, int(rp.area), int(rp.label in cut_labels), ecd_nm, cx + 0.5, cy + 0.5))
    uncut = [g[3] for g in grains if not g[2]]
    mean = float(np.mean(uncut)) if uncut else None
    return grains, len(uncut), mean


# ---------------------------------------------------------------- 접합면 지표


def bond_stats(lab, upper, lower, cut, y0, slope, px_w, px_h, min_bridge_nm):
    h, w = lab.shape
    # 열마다 접합선 위쪽 화소 수: 화소 중심이 선보다 위인 화소를 직접 센다.
    split = upper_side(w, h, y0, slope).sum(axis=0)
    col_len = math.hypot(px_w, slope * px_h)

    overlap = 0
    crossing = []
    for x in range(w):
        s = int(split[x])
        label = 0
        if 1 <= s < h and upper[s - 1, x] and lower[s, x]:
            overlap += 1
            if lab[s - 1, x] == lab[s, x]:
                label = int(lab[s, x])
        crossing.append(label)

    bridges, narrow = [], []
    for label, group in groupby(enumerate(crossing), key=lambda t: t[1]):
        cols = [x for x, _ in group]
        if label == 0:
            continue
        width = len(cols) * col_len
        (bridges if width >= min_bridge_nm else narrow).append((label, cols[0], cols[-1] + 1, width))

    # 깊이: 물리 좌표에서 점과 직선 사이의 거리. 화소의 네 모서리를 모두 본다.
    p0 = (0.0, y0 * px_h)
    p1 = (w * px_w, (y0 + slope * w) * px_h)
    dx, dy = p1[0] - p0[0], p1[1] - p0[1]
    norm = math.hypot(dx, dy)
    straddlers = []
    for label in sorted({b[0] for b in bridges}):
        up_area = int(np.count_nonzero(upper & (lab == label)))
        lo_area = int(np.count_nonzero(lower & (lab == label)))
        opposite_lower = lo_area <= up_area
        ys, xs = np.nonzero((lower if opposite_lower else upper) & (lab == label))
        depth = 0.0
        for cx in (0, 1):
            for cy in (0, 1):
                px = (xs + cx) * px_w
                py = (ys + cy) * px_h
                dist = np.abs(dx * (py - p0[1]) - dy * (px - p0[0])) / norm
                depth = max(depth, float(dist.max()))
        straddlers.append((label, int(opposite_lower), depth, up_area, lo_area))

    _, up_count, up_mean = ecd_stats(lab, upper, cut, px_w, px_h)
    _, lo_count, lo_mean = ecd_stats(lab, lower, cut, px_w, px_h)
    means = [m for m in (up_mean, lo_mean) if m is not None]
    d_max = max(means) if means else None
    depth_sum = float(sum(s[2] for s in straddlers))
    gpd = (depth_sum / len(straddlers)) / d_max if straddlers and d_max else None
    bridge_cols = sum(b[2] - b[1] for b in bridges)
    return {
        "col_len": col_len,
        "overlap_cols": overlap,
        "overlap_nm": overlap * col_len,
        "bridge_cols": bridge_cols,
        "bridge_nm": bridge_cols * col_len,
        "bif": bridge_cols / overlap if overlap else None,
        "bridges": bridges,
        "narrow": narrow,
        "straddlers": straddlers,
        "depth_sum": depth_sum,
        "upper_mean": up_mean,
        "lower_mean": lo_mean,
        "upper_count": up_count,
        "lower_count": lo_count,
        "d_max": d_max,
        "gpd": gpd,
    }


def cut_labels(lab, y0, slope):
    """접합선에서 자른 번호: (원래 번호 오름차순, 위 먼저)로 1부터 다시 매긴다."""
    h, w = lab.shape
    lower_part = ~upper_side(w, h, y0, slope)
    key = lab * 2 + lower_part
    nonzero = lab != 0
    uniq, inverse = np.unique(key[nonzero], return_inverse=True)
    out = np.zeros_like(lab)
    out[nonzero] = inverse + 1
    pieces = [(int(k // 2), int(k % 2)) for k in uniq]
    return out, pieces


# ---------------------------------------------------------------- 파일 쓰기


def num(value) -> str:
    """실수는 다시 읽으면 같은 값이 되는 가장 짧은 표기로, 없는 값은 none으로 적는다."""
    if value is None:
        return "none"
    if isinstance(value, (bool, np.bool_)):
        return str(int(value))
    if isinstance(value, (int, np.integer)):
        return str(int(value))
    return repr(float(value))


class Writer:
    def __init__(self) -> None:
        self.lines: list[str] = []

    def row(self, *tokens) -> None:
        self.lines.append(" ".join(t if isinstance(t, str) else num(t) for t in tokens))

    def grid(self, name: str, array: np.ndarray) -> None:
        self.lines.append(f"grid {name}")
        for r in array:
            self.lines.append(" ".join(str(int(v)) for v in r))

    def save(self, path: Path) -> None:
        path.parent.mkdir(parents=True, exist_ok=True)
        path.write_text("\n".join(self.lines) + "\n", encoding="utf-8", newline="\n")
        print(f"{path.relative_to(ROOT)}: {path.stat().st_size} bytes")


def write_region(out: Writer, name, lab, region, cut, scale, min_run, lines_per_dir):
    """영역 하나의 시험선·절편·ECD 기준값을 적는다."""
    px_w, px_h = scale
    means = {}
    for tag, horizontal, px in (("h", True, px_w), ("v", False, px_h)):
        positions = line_positions(region, horizontal, lines_per_dir)
        st = intercept_stats(lab, region, cut, positions, horizontal, min_run, px)
        means[tag] = st["mean_nm"]
        out.row("lines", name, tag, len(positions), *positions)
        out.row(
            "dir", name, tag, st["length_px"], st["boundaries"], st["cut_ends"], st["runs"],
            st["valid_lines"], st["weighted"], st["mean_nm"],
        )
        out.row("complete", name, tag, len(st["complete"]), *st["complete"])
        for r in st["run_rows"]:
            out.row("run", name, tag, *r)
    if means["h"] is not None and means["v"] is not None:
        out.row("mean", name, (means["h"] + means["v"]) / 2.0, means["v"] / means["h"])
    else:
        out.row("mean", name, None, None)
    grains, uncut, mean = ecd_stats(lab, region, cut, px_w, px_h)
    for g in grains:
        out.row("grain", name, *g)
    out.row("ecd", name, uncut, mean)


def header(out: Writer, kind, w, h, scale, min_run, lines_per_dir) -> None:
    out.lines.append("# pg_measure 기준 자료. tools/gen_measure_reference.py가 만든다. 손으로 고치지 않는다.")
    out.lines.append("# zone: 0 = 영역 밖, 1 = 위 pad(단독 pad면 pad), 2 = 아래 pad, 3 = cut 마스크")
    out.row("kind", kind)
    out.row("size", w, h)
    out.row("scale", float(scale[0]), float(scale[1]))
    out.row("min_run_px", min_run)
    out.row("lines_per_dir", lines_per_dir)


def make_single() -> None:
    """단독 pad: 옆벽이 기운 사다리꼴, 오른쪽은 영상 테두리에 닿고, 윗변 일부는 분석 영역 선이 잘랐다."""
    w, h = 160, 120
    rng = np.random.default_rng(20261127)
    lab = voronoi(w, h, 210, rng, (28, 13, 162, 102))
    yy, xx = np.mgrid[0:h, 0:w]
    # 왼쪽 옆벽은 아래로 갈수록 안쪽으로 든다. 오른쪽은 영상 끝(x = 160)까지 간다.
    region = (yy >= 15) & (yy < 100) & (xx + 0.5 >= 30 + 0.08 * (yy - 15))
    lab = np.where(region, lab, 0)
    # cut 마스크: 윗변 바로 위(y = 14)의 x = 60..110. 그 아래 Cu는 분석 영역 선에 잘린 것으로 본다.
    cut = np.zeros_like(region)
    cut[14, 60:110] = True
    # CASE 2처럼 세로 화소 크기에 1/sin 52°를 곱해 둔다.
    scale = (3.7, 3.7 / math.sin(math.radians(52.0)))
    min_run, lines_per_dir = 4, 64

    out = Writer()
    header(out, "single", w, h, scale, min_run, lines_per_dir)
    zone = np.where(region, 1, 0) + np.where(cut, 3, 0)
    out.grid("labels", lab)
    out.grid("zone", zone)
    write_region(out, "pad", lab, region, cut, scale, min_run, lines_per_dir)
    out.save(OUT_DIR / "ref_single.txt")


def make_pair() -> None:
    """접합 쌍: 폭과 위치가 다른 두 pad, 기울어진 접합선, 아래 pad 오른쪽은 분석 영역 선이 잘랐다."""
    w, h = 220, 150
    y0, slope = 71.3, 0.021
    rng = np.random.default_rng(52_2026)
    lab = voronoi(w, h, 330, rng, (22, 10, 202, 140))
    yy, xx = np.mgrid[0:h, 0:w]
    above = upper_side(w, h, y0, slope)
    # 위 pad: 아래로 갈수록 조금 좁아지는 사다리꼴. 아래 pad: 오른쪽으로 밀린 직사각형.
    taper = 0.05 * (yy - 12)
    upper = above & (yy >= 12) & (xx + 0.5 >= 24 + taper) & (xx + 0.5 <= 176 - taper)
    lower = ~above & (yy < 138) & (xx >= 40) & (xx < 200)
    pair = upper | lower
    # 접합선에 걸친 조각의 절반쯤은 접합선에서 끊는다(아래 조각에 새 번호). 나머지는 걸친 채로 둔다.
    next_label = int(lab.max()) + 1
    for label in np.unique(lab[pair]).tolist():
        in_up = upper & (lab == label)
        in_lo = lower & (lab == label)
        if in_up.any() and in_lo.any() and label % 2 == 0:
            lab[in_lo] = next_label
            next_label += 1
    lab = np.where(pair, lab, 0)
    # cut 마스크: 아래 pad 오른쪽 바로 바깥 열(x = 200).
    cut = np.zeros_like(pair)
    cut[:, 200] = lower[:, 199]
    scale = (13.5, 13.5)
    min_run, lines_per_dir, min_bridge = 4, 64, 40.0

    out = Writer()
    header(out, "pair", w, h, scale, min_run, lines_per_dir)
    out.row("line", y0, slope)
    out.row("min_bridge_nm", min_bridge)
    zone = np.where(upper, 1, 0) + np.where(lower, 2, 0) + np.where(cut, 3, 0)
    out.grid("labels", lab)
    out.grid("zone", zone)
    cut_map, pieces = cut_labels(lab, y0, slope)
    out.grid("cut_labels", cut_map)
    out.row("cut_pieces", len(pieces), *[v for p in pieces for v in p])
    write_region(out, "upper", lab, upper, cut, scale, min_run, lines_per_dir)
    write_region(out, "lower", lab, lower, cut, scale, min_run, lines_per_dir)

    b = bond_stats(lab, upper, lower, cut, y0, slope, scale[0], scale[1], min_bridge)
    out.row("bond", b["overlap_cols"], b["overlap_nm"], b["bridge_cols"], b["bridge_nm"], b["bif"], b["col_len"])
    for label, x0, x1, width in b["bridges"]:
        out.row("bridge", label, x0, x1, width)
    for label, x0, x1, width in b["narrow"]:
        out.row("narrow", label, x0, x1, width)
    for s in b["straddlers"]:
        out.row("straddler", *s)
    out.row(
        "gpd", b["depth_sum"], len(b["straddlers"]), b["upper_mean"], b["lower_mean"],
        b["upper_count"], b["lower_count"], b["d_max"], b["gpd"],
    )
    out.save(OUT_DIR / "ref_pair.txt")
    print(
        f"  pair: 겹침 {b['overlap_cols']}열, 다리 {len(b['bridges'])}개, 좁은 후보 {len(b['narrow'])}개, "
        f"BIF {b['bif']:.4f}, GPD {b['gpd']:.4f}, 걸친 grain {len(b['straddlers'])}개"
    )


if __name__ == "__main__":
    make_single()
    make_pair()
