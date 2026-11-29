#!/usr/bin/env python3
# -*- coding: utf-8 -*-
"""pg_img(기하·영상 연산·형식 변환) 검증용 기준 자료를 만든다. 개발용 도구이며 실행 파일에는 들어가지 않는다.

사용법:
    python tools/gen_img_fixtures.py

결과는 crates/pg_img/tests/fixtures/ 아래에 생긴다. Rust 테스트(crates/pg_img/tests/*.rs)가 읽어 자기 결과와 견준다.

    polygon_raster.txt   무작위 다각형과 "화소 중심이 안인가" 마스크
                         기준: skimage.draw.polygon2mask (단순 다각형은 shapely.contains_xy와도 맞는지 확인)
    polygon_split.txt    다각형을 선 하나로 가른 조각들의 넓이
                         기준: shapely(반평면과의 교집합)
    polygon_split_online.txt  같은 것을, 꼭짓점이나 변이 선 위에 정확히 놓인 경우만 모은 것
                         기준: shapely(반평면과의 교집합, 한 점으로만 이어진 조각은 따로 센다)
    polygon_simple.txt   작은 정수 격자의 무작위 다각형이 단순한지, 넓이의 2배
                         기준: shapely LinearRing.is_simple, 정수 신발끈 공식
    segments.txt         작은 정수 격자의 무작위 선분 쌍이 만나는 모양과 자리
                         기준: shapely LineString.intersection
    mask_morph.txt       무작위 마스크의 정사각형 침식(밖 0 / 밖 1)과 팽창
                         기준: scipy.ndimage.binary_erosion / binary_dilation
    mask_outline.txt     무작위 마스크의 가장 큰 덩어리(4방향)와 그 구멍을 메운 것
                         기준: scipy.ndimage.label / binary_fill_holes
    stats8.txt           8비트 영상의 마스크 안 히스토그램·평균·표준편차·백분위
                         기준: numpy (bincount, mean, std, percentile)
    convert16.txt        16비트 영상의 백분위 창과 8비트 변환 결과
                         기준: numpy.percentile 과, 같은 반올림 규칙을 numpy로 따로 적은 변환
    line_fit.txt         잡음 섞인 점들의 최소제곱 직선
                         기준: numpy.polyfit

난수는 numpy의 RandomState(고정 시드)만 쓰고 현재 시각을 쓰지 않으므로 다시 돌리면 같은 파일이 나온다.
shapely는 이 PC에 깔려 있는 것을 쓴다(없으면 안내를 내고 멈춘다).

파일 형식(모두 UTF-8 글자, 줄 단위):
    '#'로 시작하는 줄은 설명이다.
    실수는 정확한 값을 보존하려고 IEEE-754 배정밀도 비트를 16진수 16자리로 적는다(예: 1.5 = 3ff8000000000000).
    마스크는 한 행을 '0'/'1' 글자로 적는다.
"""

from __future__ import annotations

import math
import struct
import sys
from pathlib import Path

import numpy as np
from scipy import ndimage
from skimage.draw import polygon2mask

try:
    import shapely
    from shapely.geometry import LinearRing, LineString, Polygon
except ImportError:  # pragma: no cover
    sys.exit("shapely가 필요합니다(기준 계산용). 이 PC의 python에 shapely가 깔려 있는지 확인해 주세요.")

ROOT = Path(__file__).resolve().parent.parent
OUT_DIR = ROOT / "crates" / "pg_img" / "tests" / "fixtures"
MAX_TOTAL_BYTES = 3 * 1024 * 1024


# --------------------------------------------------------------------------
# 적는 도우미
# --------------------------------------------------------------------------


def fbits(x: float) -> str:
    """배정밀도 실수의 비트를 16진수 16자리로."""
    return struct.pack(">d", float(x)).hex()


def mask_rows(m: np.ndarray) -> list[str]:
    return ["".join("1" if v else "0" for v in row) for row in np.asarray(m).astype(bool)]


class Out:
    """줄을 모았다가 한 번에 적는다(줄 끝은 항상 LF)."""

    def __init__(self, name: str, header: str):
        self.name = name
        self.lines: list[str] = ["# " + line for line in header.strip().splitlines()]

    def add(self, *lines: str) -> None:
        self.lines.extend(lines)

    def write(self) -> int:
        OUT_DIR.mkdir(parents=True, exist_ok=True)
        data = ("\n".join(self.lines) + "\n").encode("utf-8")
        (OUT_DIR / self.name).write_bytes(data)
        return len(data)


# --------------------------------------------------------------------------
# 다각형 만들기
# --------------------------------------------------------------------------


def star_polygon(rs, cx, cy, n, r_lo, r_hi) -> np.ndarray:
    """중심에서 본 각도가 늘어나는 순서로 꼭짓점을 놓은 다각형(자기 교차 없음). 반환: (n, 2) = (x, y)."""
    ang = (np.arange(n) + rs.uniform(0.05, 0.85, n)) * (2.0 * math.pi / n) + rs.uniform(0, 2 * math.pi)
    rad = rs.uniform(r_lo, r_hi, n)
    return np.column_stack([cx + rad * np.cos(ang), cy + rad * np.sin(ang)])


def comb_polygon(rs, x0, y0, teeth, tooth_w, gap_w, bar_h, tooth_h) -> np.ndarray:
    """위쪽 막대에서 아래로 이빨이 내려온 빗 모양(오목). 꼭짓점마다 조금씩 흔들어 일반 위치로 만든다."""
    pts = [(x0, y0)]
    total_w = teeth * tooth_w + (teeth - 1) * gap_w
    pts.append((x0 + total_w, y0))
    x = x0 + total_w
    for t in range(teeth):
        length = tooth_h * rs.uniform(0.6, 1.4)
        pts.append((x, y0 + bar_h + length))
        pts.append((x - tooth_w, y0 + bar_h + length))
        x -= tooth_w
        if t + 1 < teeth:
            pts.append((x, y0 + bar_h))
            pts.append((x - gap_w, y0 + bar_h))
            x -= gap_w
    arr = np.array(pts, dtype=np.float64)
    arr += rs.uniform(-0.2, 0.2, arr.shape)
    return arr


def min_center_edge_distance(poly: np.ndarray, w: int, h: int) -> float:
    """모든 화소 중심에서 다각형 변까지의 가장 짧은 거리."""
    ys, xs = np.mgrid[0:h, 0:w]
    px = xs.ravel() + 0.5
    py = ys.ravel() + 0.5
    best = np.full(px.shape, np.inf)
    n = len(poly)
    for i in range(n):
        ax, ay = poly[i]
        bx, by = poly[(i + 1) % n]
        dx, dy = bx - ax, by - ay
        len2 = dx * dx + dy * dy
        if len2 == 0.0:
            d = np.hypot(px - ax, py - ay)
        else:
            t = np.clip(((px - ax) * dx + (py - ay) * dy) / len2, 0.0, 1.0)
            d = np.hypot(px - (ax + t * dx), py - (ay + t * dy))
        best = np.minimum(best, d)
    return float(best.min())


def center_mask_skimage(poly: np.ndarray, w: int, h: int) -> np.ndarray:
    """화소 (x, y)의 중심 (x+0.5, y+0.5)이 다각형 안이면 True. skimage는 화소 번호 자체를 점으로 보므로 0.5를 뺀다."""
    rc = np.column_stack([poly[:, 1] - 0.5, poly[:, 0] - 0.5])
    return polygon2mask((h, w), rc)


def center_mask_shapely(poly: np.ndarray, w: int, h: int) -> np.ndarray:
    ys, xs = np.mgrid[0:h, 0:w]
    return shapely.contains_xy(Polygon(poly), xs.ravel() + 0.5, ys.ravel() + 0.5).reshape(h, w)


# --------------------------------------------------------------------------
# 1. 다각형 칠하기
# --------------------------------------------------------------------------


def gen_polygon_raster() -> Out:
    out = Out(
        "polygon_raster.txt",
        """
pg_img::geom::Polygon::rasterize 기준 자료. tools/gen_img_fixtures.py가 만든다.
기준: skimage.draw.polygon2mask(꼭짓점에서 0.5를 빼 화소 중심 판정으로 맞춤). kind=simple은 shapely.contains_xy와도 같음을 확인했다.
모든 화소 중심이 변에서 1e-6 넘게 떨어진 다각형만 담았다(경계 위 규칙과 무관한 비교).
형식: case <이름> <kind> <w> <h> <n> / n줄 "x비트 y비트" / h줄 마스크
""",
    )
    rs = np.random.RandomState(20261127)
    specs = []
    # (이름, 폭, 높이, 꼭짓점 수, 중심 x 범위, 중심 y 범위, 반지름 범위, 종류)
    for k in range(10):
        specs.append((f"star{k}", 64, 48, 3 + 3 * k, (20, 44), (16, 32), (4, 22), "simple"))
    for k in range(6):
        specs.append((f"clip{k}", 48, 40, 5 + 4 * k, (-10, 58), (-8, 48), (10, 45), "simple"))
    for k in range(4):
        specs.append((f"spiky{k}", 56, 56, 16 + 8 * k, (24, 32), (24, 32), (0.5, 27), "simple"))
    for k in range(3):
        specs.append((f"tiny{k}", 16, 12, 4 + k, (4, 12), (3, 9), (0.3, 3.0), "simple"))
    for k in range(5):
        specs.append((f"tangle{k}", 40, 40, 5 + 2 * k, None, None, None, "evenodd"))
    for name, w, h, n, cxr, cyr, rr, kind in specs:
        for _attempt in range(200):
            if kind == "simple":
                poly = star_polygon(rs, rs.uniform(*cxr), rs.uniform(*cyr), n, rr[0], rr[1])
                if rs.randint(0, 2) == 1:
                    poly = poly[::-1].copy()
            else:
                # 꼭짓점을 아무렇게나 뿌려 자기 교차가 있는 다각형(even-odd 규칙 시험)
                poly = np.column_stack([rs.uniform(-4, w + 4, n), rs.uniform(-4, h + 4, n)])
            if min_center_edge_distance(poly, w, h) > 1e-6:
                break
        else:  # pragma: no cover
            raise RuntimeError(f"{name}: 일반 위치의 다각형을 만들지 못했습니다")
        ref = center_mask_skimage(poly, w, h)
        if kind == "simple":
            ring = LinearRing(poly)
            assert ring.is_simple, name
            other = center_mask_shapely(poly, w, h)
            assert np.array_equal(ref, other), f"{name}: skimage와 shapely의 결과가 다릅니다"
        out.add(f"case {name} {kind} {w} {h} {n}")
        out.add(*[f"{fbits(x)} {fbits(y)}" for x, y in poly])
        out.add(*mask_rows(ref))
    return out


# --------------------------------------------------------------------------
# 2. 선으로 가르기
# --------------------------------------------------------------------------


def split_reference(poly: np.ndarray, y0: float, slope: float):
    """shapely로 선 위쪽·아래쪽 조각의 넓이 목록(큰 것부터)을 구한다."""
    shp = Polygon(poly)
    assert shp.is_valid
    minx, miny, maxx, maxy = shp.bounds
    pad = 10.0 + (maxx - minx) + (maxy - miny)
    xl, xr = minx - pad, maxx + pad
    yl, yr = y0 + slope * xl, y0 + slope * xr
    top = min(miny, yl, yr) - pad
    bottom = max(maxy, yl, yr) + pad
    above = Polygon([(xl, yl), (xr, yr), (xr, top), (xl, top)])
    below = Polygon([(xl, yl), (xr, yr), (xr, bottom), (xl, bottom)])

    def areas(region):
        g = shp.intersection(region)
        parts = list(g.geoms) if hasattr(g, "geoms") else [g]
        vals = [p.area for p in parts if p.geom_type == "Polygon" and p.area > 1e-9]
        return sorted(vals, reverse=True)

    return areas(above), areas(below)


def gen_polygon_split() -> Out:
    out = Out(
        "polygon_split.txt",
        """
pg_img::geom::Polygon::split_by_line 기준 자료. tools/gen_img_fixtures.py가 만든다.
기준: shapely로 다각형과 반평면(선 위쪽 / 아래쪽)의 교집합을 구해 조각 넓이를 큰 것부터 적었다.
모든 꼭짓점이 선에서 세로로 1e-3 넘게 떨어진 경우만 담았다(선 위의 꼭짓점 규칙과 무관한 비교).
형식: case <이름> <n> <y0비트> <slope비트> / n줄 "x비트 y비트" / above <k> / k줄 넓이비트 / below <m> / m줄 넓이비트
""",
    )
    rs = np.random.RandomState(777001)
    shapes = []
    for k in range(14):
        shapes.append((f"star{k}", star_polygon(rs, rs.uniform(20, 40), rs.uniform(20, 40), 5 + 2 * k, 3, 20)))
    for k in range(6):
        shapes.append((f"spiky{k}", star_polygon(rs, 30, 30, 12 + 6 * k, 1.0, 28)))
    for k in range(8):
        teeth = 2 + k % 4
        shapes.append((f"comb{k}", comb_polygon(rs, 5, 5, teeth, 6.0, 4.0, 5.0, 14.0)))
    for name, poly in shapes:
        if rs.randint(0, 2) == 1:
            poly = poly[::-1].copy()
        assert LinearRing(poly).is_simple, name
        cy = 0.5 * (poly[:, 1].min() + poly[:, 1].max())
        span = poly[:, 1].max() - poly[:, 1].min()
        cx = 0.5 * (poly[:, 0].min() + poly[:, 0].max())
        for j in range(3):
            for _attempt in range(200):
                slope = rs.uniform(-0.4, 0.4) if j < 2 else 0.0
                yc = cy + rs.uniform(-0.45, 0.45) * span
                y0 = yc - slope * cx
                if np.min(np.abs(poly[:, 1] - (y0 + slope * poly[:, 0]))) > 1e-3:
                    break
            else:  # pragma: no cover
                raise RuntimeError(f"{name}: 일반 위치의 선을 만들지 못했습니다")
            above, below = split_reference(poly, y0, slope)
            out.add(f"case {name}_{j} {len(poly)} {fbits(y0)} {fbits(slope)}")
            out.add(*[f"{fbits(x)} {fbits(y)}" for x, y in poly])
            out.add(f"above {len(above)}", *[fbits(a) for a in above])
            out.add(f"below {len(below)}", *[fbits(a) for a in below])
    return out


def polygon_parts(g) -> list:
    """교집합 결과에서 넓이가 있는 다각형 조각만 꺼낸다(모음 안의 모음도 푼다)."""
    if g.is_empty:
        return []
    if g.geom_type == "Polygon":
        return [g] if g.area > 1e-9 else []
    if hasattr(g, "geoms"):
        parts = []
        for part in g.geoms:
            parts.extend(polygon_parts(part))
        return parts
    return []


def split_reference_touching(poly: np.ndarray, y0: float, slope: float):
    """split_reference와 같되, 선에 닿기만 하는 곳에서 한 점으로만 이어진 조각을 따로 센다."""
    shp = Polygon(poly)
    assert shp.is_valid
    minx, miny, maxx, maxy = shp.bounds
    pad = 10.0 + (maxx - minx) + (maxy - miny)
    xl, xr = minx - pad, maxx + pad
    yl, yr = y0 + slope * xl, y0 + slope * xr
    top = min(miny, yl, yr) - pad
    bottom = max(maxy, yl, yr) + pad
    above = Polygon([(xl, yl), (xr, yr), (xr, top), (xl, top)])
    below = Polygon([(xl, yl), (xr, yr), (xr, bottom), (xl, bottom)])

    def areas(region):
        parts = polygon_parts(shp.intersection(region))
        for part in parts:
            assert part.is_valid and len(part.interiors) == 0
        return sorted((part.area for part in parts), reverse=True)

    up, down = areas(above), areas(below)
    assert abs(sum(up) + sum(down) - shp.area) < 1e-9
    return up, down


def gen_polygon_split_online() -> Out:
    out = Out(
        "polygon_split_online.txt",
        """
pg_img::geom::Polygon::split_by_line 기준 자료(꼭짓점이나 변이 선 위에 정확히 놓인 경우). tools/gen_img_fixtures.py가 만든다.
기준: shapely로 다각형과 반평면(선 위쪽 / 아래쪽)의 교집합을 구해 조각 넓이를 큰 것부터 적었다.
      한 점이나 선 위의 변으로만 이어진 조각은 따로 센다. 넓이가 없는 조각은 세지 않는다.
모든 경우에 꼭짓점이 하나 이상 선 위에 정확히 놓인다(작은 정수 격자의 다각형, 격자점을 지나는 선).
형식: polygon_split.txt와 같다. case <이름> <n> <y0비트> <slope비트> / n줄 "x비트 y비트" / above <k> / k줄 넓이비트 / below <m> / m줄 넓이비트
""",
    )
    rs = np.random.RandomState(515151)
    slopes = [0.0, 1.0, -1.0, 0.5, -0.5, 2.0, -2.0, 0.25]

    def on_line_count(poly, y0, slope) -> int:
        # Rust의 LineY::offset과 같은 식: p.y - (y0 + slope * p.x)
        return int(sum(1 for x, y in poly if y - (y0 + slope * x) == 0.0))

    cases = []  # (이름, 다각형, y0, slope)

    # 손으로 만든 모양: 선에 닿는 방식이 서로 다른 것들.
    hand = [
        ("pinch_below", [(0, 0), (8, 0), (8, 6), (4, 4), (0, 6)], [(4, 0), (0, 0), (6, 0), (0, 1), (4, 0.5), (8, -1)]),
        ("pinch_above", [(0, 0), (4, 2), (8, 0), (8, 6), (0, 6)], [(2, 0), (0, 0), (6, 0), (6, -1), (0, 0.5), (-2, 1)]),
        ("legs_down", [(0, 0), (10, 0), (10, 7), (7, 7), (7, 4), (3, 4), (3, 7), (0, 7)], [(4, 0), (7, 0), (0, 0), (0, 1), (7, -1), (4, 0.5)]),
        ("legs_up", [(0, 0), (3, 0), (3, 3), (7, 3), (7, 0), (10, 0), (10, 7), (0, 7)], [(3, 0), (0, 0), (7, 0), (0, 1), (3, -1), (-4, 1)]),
        (
            "comb3",
            [(0, 0), (10, 0), (10, 6), (8, 6), (8, 2), (6, 2), (6, 6), (4, 6), (4, 2), (2, 2), (2, 6), (0, 6)],
            [(2, 0), (6, 0), (0, 0), (0, 1), (10, -1), (6, -0.5), (2, 0.5), (-2, 1)],
        ),
        ("stairs", [(0, 0), (2, 0), (2, 2), (4, 2), (4, 4), (6, 4), (6, 6), (0, 6)], [(2, 0), (4, 0), (0, 1), (-2, 1), (6, -1), (4, -1), (0, 0.5)]),
        (
            "zigzag",
            [(0, 0), (12, 0), (12, 5), (10, 3), (8, 5), (6, 3), (4, 5), (2, 3), (0, 5)],
            [(3, 0), (5, 0), (0, 0), (-7, 1), (15, -1), (3, 0.25), (5, -0.25), (0, 0.5)],
        ),
        ("diamond", [(4, 0), (8, 4), (4, 8), (0, 4)], [(4, 0), (0, 0), (8, 0), (4, 1), (-4, 1), (12, -1), (4, -1), (2, 0.5)]),
        (
            "cross",
            [(3, 0), (6, 0), (6, 3), (9, 3), (9, 6), (6, 6), (6, 9), (3, 9), (3, 6), (0, 6), (0, 3), (3, 3)],
            [(3, 0), (6, 0), (0, 1), (9, -1), (3, 1), (-3, 1), (6, -1), (12, -1), (0, 0), (9, 0)],
        ),
    ]
    for name, pts, lines in hand:
        poly = np.array(pts, dtype=np.float64)
        for k, (y0, slope) in enumerate(lines):
            cases.append((f"{name}_{k}", poly if k % 2 == 0 else poly[::-1].copy(), float(y0), float(slope)))

    # 작은 정수 격자의 무작위 단순 다각형과, 그 꼭짓점을 지나는 선.
    seen = set()
    made = 0
    while made < 70:
        n = int(rs.randint(4, 11))
        pts = [(int(rs.randint(0, 9)), int(rs.randint(0, 9))) for _ in range(n)]
        if len(set(pts)) < n or tuple(pts) in seen:
            continue
        if not LinearRing(pts).is_simple or Polygon(pts).area < 0.5:
            continue
        seen.add(tuple(pts))
        poly = np.array(pts, dtype=np.float64)
        used = set()
        for _ in range(4):
            slope = slopes[int(rs.randint(0, len(slopes)))]
            vx, vy = pts[int(rs.randint(0, n))]
            y0 = vy - slope * vx
            if (y0, slope) in used:
                continue
            used.add((y0, slope))
            cases.append((f"grid{made}_{len(used) - 1}", poly, float(y0), float(slope)))
        made += 1

    stats = {"cases": 0, "multi": 0, "edge_on_line": 0}
    for name, poly, y0, slope in cases:
        assert LinearRing(poly).is_simple, name
        if on_line_count(poly, y0, slope) == 0:
            continue
        above, below = split_reference_touching(poly, y0, slope)
        n = len(poly)
        offs = [y - (y0 + slope * x) for x, y in poly]
        stats["cases"] += 1
        stats["multi"] += int(len(above) + len(below) > 2)
        stats["edge_on_line"] += int(any(offs[i] == 0.0 and offs[(i + 1) % n] == 0.0 for i in range(n)))
        out.add(f"case {name} {n} {fbits(y0)} {fbits(slope)}")
        out.add(*[f"{fbits(x)} {fbits(y)}" for x, y in poly])
        out.add(f"above {len(above)}", *[fbits(a) for a in above])
        out.add(f"below {len(below)}", *[fbits(a) for a in below])
    out.add(f"# 경우 {stats['cases']}개, 조각이 셋 이상인 경우 {stats['multi']}개, 변이 선 위에 놓인 경우 {stats['edge_on_line']}개")
    return out


# --------------------------------------------------------------------------
# 3. 단순 다각형 판정
# --------------------------------------------------------------------------


def gen_polygon_simple() -> Out:
    out = Out(
        "polygon_simple.txt",
        """
pg_img::geom::Polygon::is_simple / signed_area 기준 자료. tools/gen_img_fixtures.py가 만든다.
기준: shapely LinearRing.is_simple, 넓이는 정수 신발끈 공식(2배 값, 화면에서 시계 방향이 양수).
작은 정수 격자(0..6)에 꼭짓점을 뿌려 닿기·겹치기 같은 특수한 경우가 자주 나오게 했다.
연달아 같은 점이 있는 다각형은 뺐다(pg_img는 길이 0인 변을 단순하지 않다고 본다).
형식: 한 줄에 "ring <단순 0/1> <넓이의 2배> <n> x0 y0 x1 y1 ..."
""",
    )
    rs = np.random.RandomState(4242)
    counts = {0: 0, 1: 0}
    seen = set()
    while counts[0] < 260 or counts[1] < 260:
        n = int(rs.randint(3, 9))
        pts = [(int(rs.randint(0, 7)), int(rs.randint(0, 7))) for _ in range(n)]
        if any(pts[i] == pts[(i + 1) % n] for i in range(n)):
            continue
        key = tuple(pts)
        if key in seen:
            continue
        simple = 1 if LinearRing(pts).is_simple else 0
        if counts[simple] >= 260:
            continue
        seen.add(key)
        counts[simple] += 1
        twice = sum(pts[i][0] * pts[(i + 1) % n][1] - pts[(i + 1) % n][0] * pts[i][1] for i in range(n))
        if simple:
            assert abs(abs(twice) / 2.0 - Polygon(pts).area) < 1e-9
            assert (twice > 0) == LinearRing(pts).is_ccw
        flat = " ".join(f"{x} {y}" for x, y in pts)
        out.add(f"ring {simple} {twice} {n} {flat}")
    return out


# --------------------------------------------------------------------------
# 4. 선분 교차
# --------------------------------------------------------------------------


def gen_segments() -> Out:
    out = Out(
        "segments.txt",
        """
pg_img::geom::Segment::intersect 기준 자료. tools/gen_img_fixtures.py가 만든다.
기준: shapely LineString.intersection. 작은 정수 격자(0..5)의 선분이라 닿기·겹치기가 자주 나온다.
형식: 한 줄에 "seg ax ay bx by cx cy dx dy <종류> ..." 종류는 none / point <x비트> <y비트> / overlap <x비트> <y비트> <x비트> <y비트>
""",
    )
    rs = np.random.RandomState(99)
    counts = {"none": 0, "point": 0, "overlap": 0}
    limit = {"none": 150, "point": 250, "overlap": 100}
    seen = set()
    while any(counts[k] < limit[k] for k in counts):
        a = (int(rs.randint(0, 6)), int(rs.randint(0, 6)))
        b = (int(rs.randint(0, 6)), int(rs.randint(0, 6)))
        c = (int(rs.randint(0, 6)), int(rs.randint(0, 6)))
        d = (int(rs.randint(0, 6)), int(rs.randint(0, 6)))
        if a == b or c == d or (a, b, c, d) in seen:
            continue
        g = LineString([a, b]).intersection(LineString([c, d]))
        if g.is_empty:
            kind, tail = "none", ""
        elif g.geom_type == "Point":
            kind, tail = "point", f" {fbits(g.x)} {fbits(g.y)}"
        elif g.geom_type == "LineString":
            (x0, y0), (x1, y1) = list(g.coords)
            kind, tail = "overlap", f" {fbits(x0)} {fbits(y0)} {fbits(x1)} {fbits(y1)}"
        else:  # pragma: no cover
            raise RuntimeError(g.geom_type)
        if counts[kind] >= limit[kind]:
            continue
        seen.add((a, b, c, d))
        counts[kind] += 1
        out.add(f"seg {a[0]} {a[1]} {b[0]} {b[1]} {c[0]} {c[1]} {d[0]} {d[1]} {kind}{tail}")
    return out


# --------------------------------------------------------------------------
# 5. 마스크 침식·팽창
# --------------------------------------------------------------------------


def blob_mask(rs, w, h, sigma, level) -> np.ndarray:
    """흐린 잡음을 문턱값으로 자른 덩어리 모양 마스크."""
    noise = rs.normal(0.0, 1.0, (h, w))
    smooth = ndimage.gaussian_filter(noise, sigma, mode="nearest")
    return smooth > np.quantile(smooth, level)


def gen_mask_morph() -> Out:
    out = Out(
        "mask_morph.txt",
        """
pg_img::ops::mask_erode / mask_dilate 기준 자료. tools/gen_img_fixtures.py가 만든다.
기준: scipy.ndimage.binary_erosion(structure=ones((2r+1,2r+1)), border_value=0 또는 1), binary_dilation(border_value=0).
형식: case <이름> <w> <h> <반지름 수> / h줄 입력 마스크 / 반지름마다: "r <반지름>" / h줄 erode0 / h줄 erode1 / h줄 dilate
""",
    )
    rs = np.random.RandomState(31337)
    cases = [
        ("one", (rs.uniform(size=(1, 1)) < 2.0)),
        ("row", rs.uniform(size=(1, 23)) < 0.8),
        ("col", rs.uniform(size=(19, 1)) < 0.8),
        ("small", rs.uniform(size=(5, 5)) < 0.9),
        ("dense", rs.uniform(size=(21, 33)) < 0.97),
        ("sparse", rs.uniform(size=(21, 33)) < 0.04),
        ("half", rs.uniform(size=(30, 30)) < 0.5),
        ("blob_a", blob_mask(rs, 64, 48, 4.0, 0.45)),
        ("blob_b", blob_mask(rs, 64, 48, 7.0, 0.6)),
        ("full", np.ones((12, 17), dtype=bool)),
        ("empty", np.zeros((9, 14), dtype=bool)),
    ]
    radii = [0, 1, 2, 3, 5, 9]
    for name, m in cases:
        m = np.asarray(m, dtype=bool)
        h, w = m.shape
        out.add(f"case {name} {w} {h} {len(radii)}", *mask_rows(m))
        for r in radii:
            st = np.ones((2 * r + 1, 2 * r + 1), dtype=bool)
            e0 = ndimage.binary_erosion(m, structure=st, border_value=0)
            e1 = ndimage.binary_erosion(m, structure=st, border_value=1)
            di = ndimage.binary_dilation(m, structure=st, border_value=0)
            out.add(f"r {r}", *mask_rows(e0), *mask_rows(e1), *mask_rows(di))
    return out


# --------------------------------------------------------------------------
# 6. 가장 큰 덩어리와 외곽선
# --------------------------------------------------------------------------


def largest_component_reference(m: np.ndarray):
    """4방향 연결에서 가장 큰 덩어리(같으면 행 우선 순서로 첫 화소가 먼저 나오는 것)와 그 구멍을 메운 것."""
    lab, n = ndimage.label(m)  # 기본 구조 = 4방향
    if n == 0:
        return None, None
    sizes = np.bincount(lab.ravel())[1:]
    best_size = sizes.max()
    candidates = [i + 1 for i in range(n) if sizes[i] == best_size]
    first_pixel = {c: int(np.argmax(lab.ravel() == c)) for c in candidates}
    best = min(candidates, key=lambda c: first_pixel[c])
    comp = lab == best
    # 배경은 8방향으로 이어진다고 본다(덩어리가 4방향이므로). 밖과 이어지지 않은 배경만 구멍이다.
    filled = ndimage.binary_fill_holes(comp, structure=np.ones((3, 3), dtype=bool))
    return comp, filled


def gen_mask_outline() -> Out:
    out = Out(
        "mask_outline.txt",
        """
pg_img::ops::largest_component / trace_outline 기준 자료. tools/gen_img_fixtures.py가 만든다.
기준: scipy.ndimage.label(4방향)로 가장 큰 덩어리를 고르고(같으면 첫 화소가 먼저 나오는 것),
      binary_fill_holes(structure=ones((3,3)))로 구멍을 메웠다. 외곽선을 칠한 결과가 메운 마스크와 같아야 한다.
형식: case <이름> <w> <h> <덩어리 있음 0/1> / h줄 입력 / (있으면) h줄 가장 큰 덩어리 / h줄 구멍 메운 것
""",
    )
    rs = np.random.RandomState(8086)
    cases = []
    for k in range(6):
        cases.append((f"blob{k}", blob_mask(rs, 64, 48, 2.0 + k, 0.35 + 0.08 * k)))
    for k in range(6):
        # 잡음 마스크: 대각으로만 닿는 화소와 작은 구멍이 많다.
        cases.append((f"noise{k}", rs.uniform(size=(24 + 4 * k, 31 + 3 * k)) < 0.45 + 0.07 * k))
    cases.append(("ring", np.pad(np.pad(np.zeros((6, 9), bool), 3, constant_values=True), 2)))
    cases.append(("empty", np.zeros((7, 5), bool)))
    cases.append(("full", np.ones((7, 5), bool)))
    checker = (np.indices((9, 11)).sum(axis=0) % 2) == 0
    cases.append(("checker", checker))
    for name, m in cases:
        m = np.asarray(m, dtype=bool)
        h, w = m.shape
        comp, filled = largest_component_reference(m)
        out.add(f"case {name} {w} {h} {0 if comp is None else 1}", *mask_rows(m))
        if comp is not None:
            out.add(*mask_rows(comp), *mask_rows(filled))
    return out


# --------------------------------------------------------------------------
# 7. 8비트 통계
# --------------------------------------------------------------------------

PCTS = [0.0, 0.1, 1.0, 2.5, 25.0, 33.3, 50.0, 75.0, 97.5, 99.0, 99.9, 100.0]


def gen_stats8() -> Out:
    out = Out(
        "stats8.txt",
        """
pg_img::ops::histogram / stats / percentile 기준 자료. tools/gen_img_fixtures.py가 만든다.
기준: numpy bincount, mean, std(모집단), percentile(기본 방식 linear).
형식: case <이름> <w> <h> <마스크 있음 0/1> / h줄 화소(16진수 2자리씩) / (있으면) h줄 마스크
      count <화소 수> / mean <비트> / std <비트> / min <값> / max <값>
      hist <0이 아닌 칸 수> 다음 줄들 "<값> <개수>" / pct <개수> 다음 줄들 "<p비트> <값비트>"
""",
    )
    rs = np.random.RandomState(1234)
    cases = [
        ("uniform", rs.randint(0, 256, (20, 31)).astype(np.uint8), None),
        ("narrow", np.clip(np.rint(rs.normal(120, 6, (33, 17))), 0, 255).astype(np.uint8), None),
        ("masked", rs.randint(0, 256, (24, 24)).astype(np.uint8), rs.uniform(size=(24, 24)) < 0.3),
        ("blobmask", np.clip(np.rint(rs.normal(90, 40, (48, 64))), 0, 255).astype(np.uint8), blob_mask(rs, 64, 48, 5.0, 0.5)),
        ("two_values", (rs.uniform(size=(9, 9)) < 0.2).astype(np.uint8) * 200 + 10, None),
        ("single_pixel_mask", rs.randint(0, 256, (5, 7)).astype(np.uint8), np.eye(5, 7, k=3, dtype=bool) & (np.arange(5)[:, None] == 2)),
        ("constant", np.full((6, 4), 77, np.uint8), None),
    ]
    for name, img, mask in cases:
        h, w = img.shape
        vals = img[mask] if mask is not None else img.ravel()
        assert vals.size > 0
        out.add(f"case {name} {w} {h} {0 if mask is None else 1}")
        out.add(*["".join(f"{v:02x}" for v in row) for row in img])
        if mask is not None:
            out.add(*mask_rows(mask))
        hist = np.bincount(vals, minlength=256)
        out.add(f"count {vals.size}", f"mean {fbits(vals.mean())}", f"std {fbits(vals.std())}")
        out.add(f"min {int(vals.min())}", f"max {int(vals.max())}")
        nz = [(v, int(c)) for v, c in enumerate(hist) if c]
        out.add(f"hist {len(nz)}", *[f"{v} {c}" for v, c in nz])
        out.add(f"pct {len(PCTS)}", *[f"{fbits(p)} {fbits(np.percentile(vals, p))}" for p in PCTS])
    return out


# --------------------------------------------------------------------------
# 8. 16비트 → 8비트
# --------------------------------------------------------------------------


def window_to_u8(img: np.ndarray, lo: float, hi: float) -> np.ndarray:
    """pg_img::convert::window_value와 같은 규칙을 numpy로 적은 것.

    lo 이하는 0, hi 이상은 255, 사이는 (v - lo) * 255 / (hi - lo)를 가장 가까운 정수로(절반은 올림).
    창의 폭이 없으면 lo 이하는 0, 초과는 255.
    """
    x = img.astype(np.float64)
    if not hi > lo:
        return np.where(x > lo, 255, 0).astype(np.uint8)
    t = (x - lo) * 255.0 / (hi - lo)
    base = np.floor(t)
    q = base + ((t - base) >= 0.5)
    q = np.where(x <= lo, 0.0, np.where(x >= hi, 255.0, q))
    return np.clip(q, 0, 255).astype(np.uint8)


def gen_convert16() -> Out:
    out = Out(
        "convert16.txt",
        """
pg_img::convert::gray16_to_gray8 / ops::percentile16 기준 자료. tools/gen_img_fixtures.py가 만든다.
기준: 창은 numpy.percentile(기본 방식 linear), 변환은 같은 반올림 규칙을 numpy로 따로 적은 것(window_to_u8).
형식: case <이름> <w> <h> <마스크 있음 0/1> <아래 백분위 비트> <위 백분위 비트>
      h줄 화소(16진수 4자리씩) / (있으면) h줄 마스크 / window <lo비트> <hi비트> / h줄 8비트 결과(16진수 2자리씩)
      pct <개수> 다음 줄들 "<p비트> <값비트>" (마스크 안 화소의 백분위)
""",
    )
    rs = np.random.RandomState(16161)
    h, w = 40, 56
    fib = np.clip(np.rint(rs.normal(21000, 1700, (h, w))), 0, 65535).astype(np.uint16)
    fib[rs.uniform(size=(h, w)) < 0.004] = 65535
    fib[rs.uniform(size=(h, w)) < 0.004] = 0
    grain = np.clip(np.rint(rs.normal(0, 1, (h, w)) * 300 + np.repeat(rs.randint(3000, 60000, (h // 8, w // 8)), 8, 0).repeat(8, 1)), 0, 65535).astype(np.uint16)
    bar_mask = np.ones((h, w), dtype=bool)
    bar_mask[-8:, :] = False  # 아래 8행(데이터 바)을 창 계산에서 뺀다
    with_bar = fib.copy()
    with_bar[-8:, :] = np.where(rs.uniform(size=(8, w)) < 0.3, 65535, 0)
    cases = [
        ("uniform", rs.randint(0, 65536, (h, w)).astype(np.uint16), None, 0.1, 99.9),
        ("fib", fib, None, 0.1, 99.9),
        ("fib_1_99", fib, None, 1.0, 99.0),
        ("fib_full", fib, None, 0.0, 100.0),
        ("grain", grain, None, 0.5, 99.5),
        ("twelve_bit", rs.randint(0, 4096, (h, w)).astype(np.uint16), None, 5.0, 95.0),
        ("databar_masked", with_bar, bar_mask, 0.1, 99.9),
        ("databar_unmasked", with_bar, None, 0.1, 99.9),
        ("random_mask", rs.randint(0, 65536, (24, 24)).astype(np.uint16), rs.uniform(size=(24, 24)) < 0.25, 2.0, 98.0),
        ("constant", np.full((6, 9), 31337, np.uint16), None, 0.1, 99.9),
        ("two_values", np.where(rs.uniform(size=(12, 12)) < 0.5, 100, 60000).astype(np.uint16), None, 10.0, 90.0),
        ("one_pixel", np.array([[4242]], dtype=np.uint16), None, 0.1, 99.9),
        ("two_pixels", np.array([[10, 50000]], dtype=np.uint16), None, 25.0, 75.0),
    ]
    for name, img, mask, lo_p, hi_p in cases:
        ih, iw = img.shape
        vals = img[mask] if mask is not None else img.ravel()
        lo = float(np.percentile(vals, lo_p))
        hi = float(np.percentile(vals, hi_p))
        out8 = window_to_u8(img, lo, hi)
        out.add(f"case {name} {iw} {ih} {0 if mask is None else 1} {fbits(lo_p)} {fbits(hi_p)}")
        out.add(*["".join(f"{v:04x}" for v in row) for row in img])
        if mask is not None:
            out.add(*mask_rows(mask))
        out.add(f"window {fbits(lo)} {fbits(hi)}")
        out.add(*["".join(f"{v:02x}" for v in row) for row in out8])
        out.add(f"pct {len(PCTS)}", *[f"{fbits(p)} {fbits(np.percentile(vals, p))}" for p in PCTS])
    return out


# --------------------------------------------------------------------------
# 9. 최소제곱 직선
# --------------------------------------------------------------------------


def gen_line_fit() -> Out:
    out = Out(
        "line_fit.txt",
        """
pg_img::geom::fit_line 기준 자료. tools/gen_img_fixtures.py가 만든다.
기준: numpy.polyfit(1차). axis=yx면 y = a + b*x, axis=xy면 x = a + b*y로 맞춘 값이다.
형식: case <이름> <axis> <n> <절편비트> <기울기비트> <잔차 RMS 비트> <잔차 최대 절댓값 비트> / n줄 "x비트 y비트"
""",
    )
    rs = np.random.RandomState(5150)
    specs = [
        ("flat", "yx", 40, 12.5, 0.013, 0.4, 3000.0),
        ("bond_line", "yx", 400, 1024.3, -0.0041, 0.6, 3072.0),
        ("steep", "yx", 25, -3.0, 2.5, 1.5, 50.0),
        ("few", "yx", 3, 7.0, 0.5, 0.2, 10.0),
        ("far_from_origin", "yx", 60, 2.0e6, 0.25, 0.3, 1.0e6),
        ("wall_left", "xy", 300, 512.25, 0.021, 0.5, 2048.0),
        ("wall_right", "xy", 300, 2560.75, -0.034, 0.5, 2048.0),
    ]
    for name, axis, n, a, b, noise, span in specs:
        t = np.sort(rs.uniform(0.0, span, n))
        if name == "far_from_origin":
            t = t + 5.0e6
        v = a + b * t + rs.normal(0.0, noise, n)
        slope, intercept = np.polyfit(t, v, 1)
        res = v - (intercept + slope * t)
        rms = float(np.sqrt(np.mean(res * res)))
        mx = float(np.max(np.abs(res)))
        out.add(f"case {name} {axis} {n} {fbits(intercept)} {fbits(slope)} {fbits(rms)} {fbits(mx)}")
        if axis == "yx":
            out.add(*[f"{fbits(x)} {fbits(y)}" for x, y in zip(t, v)])
        else:
            out.add(*[f"{fbits(x)} {fbits(y)}" for x, y in zip(v, t)])
    return out


# --------------------------------------------------------------------------


def main() -> None:
    total = 0
    for gen in (
        gen_polygon_raster,
        gen_polygon_split,
        gen_polygon_split_online,
        gen_polygon_simple,
        gen_segments,
        gen_mask_morph,
        gen_mask_outline,
        gen_stats8,
        gen_convert16,
        gen_line_fit,
    ):
        out = gen()
        size = out.write()
        total += size
        print(f"{out.name:22s} {size:9d} 바이트")
    print(f"{'합계':22s} {total:9d} 바이트")
    if total > MAX_TOTAL_BYTES:
        sys.exit(f"기준 자료가 {MAX_TOTAL_BYTES} 바이트를 넘습니다. 시험 수를 줄여 주세요.")


if __name__ == "__main__":
    main()
