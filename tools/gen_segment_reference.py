#!/usr/bin/env python3
"""pg_segment 시험용 기준 자료를 만든다.

기준 구현(scipy.ndimage, scikit-image, OpenCV)의 결과를 작은 PGM 파일로 적어
`crates/pg_segment/tests/fixtures/`에 둔다. Rust 시험(`tests/reference.rs`)이 이 파일을 읽어 견준다.

  python tools/gen_segment_reference.py

- 난수는 `numpy.random.RandomState`(고정 시드)만 쓰므로 다시 돌려도 같은 파일이 나온다.
- 파일 형식은 PGM(P5)이다. 값이 255를 넘는 배열은 16비트(큰 끝 순서)로 적는다.
- 실행 파일에는 들어가지 않는 개발용 도구다.

만드는 자료:
  edt_N_*       scipy.ndimage.distance_transform_edt 로 구한 제곱 거리(영상 밖을 0으로 볼 때/안 볼 때)
  cc_N_*        scipy.ndimage.label 의 4연결·8연결 번호 지도
  morph_N_*     cv2.dilate / cv2.erode (정사각형 구조 요소, 기본 테두리 처리)
  ws_N_*        skimage.segmentation.watershed(-높이, 씨앗, mask, watershed_line=False)
                (ws_4 는 같은 높이가 아주 많은 작은 지도 224개를 한 장에 모은 것)
  hmax_N_*      형태학적 재구성으로 구한 "깊이가 h 이상인 봉우리"(skimage reconstruction + local_maxima)
  scene_N_*     합성 영상에 cv2.fastNlMeansDenoising 과 cv2.Canny 를 돌린 결과(참 번호 지도, 밝기, 경계)
"""

import os
import sys

import cv2
import numpy as np
from scipy import ndimage
from skimage.morphology import local_maxima, reconstruction
from skimage.segmentation import watershed

OUT_DIR = os.path.join(
    os.path.dirname(os.path.abspath(__file__)), "..", "crates", "pg_segment", "tests", "fixtures"
)


def write_pgm(name, arr):
    """2차원 정수 배열을 PGM(P5)으로 적는다. 255를 넘으면 16비트."""
    arr = np.asarray(arr)
    assert arr.ndim == 2 and arr.min() >= 0, name
    h, w = arr.shape
    maxval = int(arr.max())
    path = os.path.join(OUT_DIR, name + ".pgm")
    with open(path, "wb") as f:
        if maxval <= 255:
            f.write(b"P5\n%d %d\n255\n" % (w, h))
            f.write(arr.astype(np.uint8).tobytes())
        else:
            assert maxval <= 65535, (name, maxval)
            f.write(b"P5\n%d %d\n65535\n" % (w, h))
            f.write(arr.astype(">u2").tobytes())
    return os.path.getsize(path)


def blobs(rng, w, h, n, rmin, rmax):
    """원 여러 개를 겹쳐 그린 마스크(1 = 원 안)."""
    yy, xx = np.mgrid[0:h, 0:w]
    m = np.zeros((h, w), np.uint8)
    for _ in range(n):
        cx, cy = rng.randint(0, w), rng.randint(0, h)
        r = rng.randint(rmin, rmax + 1)
        m[(xx - cx) ** 2 + (yy - cy) ** 2 <= r * r] = 1
    return m


def gen_edt(rng):
    masks = [
        (rng.rand(47, 61) > 0.03).astype(np.uint8),  # 0 화소가 드문드문 흩어진 마스크
        blobs(rng, 80, 33, 9, 4, 11),  # 덩어리 몇 개
        (rng.rand(40, 40) > 0.6).astype(np.uint8),  # 0 화소가 많은 마스크
        np.pad(np.ones((30, 50), np.uint8), ((0, 0), (0, 1))),  # 오른쪽 한 줄만 0
    ]
    sizes = 0
    for i, m in enumerate(masks, 1):
        assert (m == 0).any()
        d_in = ndimage.distance_transform_edt(m)
        sq_in = np.rint(d_in * d_in).astype(np.int64)
        # 영상 밖을 0으로 볼 때: 둘레에 0을 한 겹 덧대고 구한 뒤 잘라 낸다.
        padded = np.pad(m, 1)
        d_out = ndimage.distance_transform_edt(padded)[1:-1, 1:-1]
        sq_out = np.rint(d_out * d_out).astype(np.int64)
        sizes += write_pgm("edt_%d_mask" % i, m)
        sizes += write_pgm("edt_%d_sq_inside" % i, sq_in)
        sizes += write_pgm("edt_%d_sq_outside" % i, sq_out)
    return sizes


def gen_components(rng):
    masks = [
        (rng.rand(41, 57) > 0.45).astype(np.uint8),
        blobs(rng, 70, 50, 14, 2, 7),
        (rng.rand(25, 90) > 0.7).astype(np.uint8),
    ]
    sizes = 0
    for i, m in enumerate(masks, 1):
        four, n4 = ndimage.label(m, structure=ndimage.generate_binary_structure(2, 1))
        eight, n8 = ndimage.label(m, structure=np.ones((3, 3), np.uint8))
        # scipy 의 번호가 "래스터 순으로 처음 만나는 순서"인지 확인해 둔다(Rust 쪽 약속과 같아야 한다).
        for lab, n in ((four, n4), (eight, n8)):
            firsts = [np.flatnonzero(lab.ravel() == k)[0] for k in range(1, n + 1)]
            assert firsts == sorted(firsts)
        sizes += write_pgm("cc_%d_mask" % i, m)
        sizes += write_pgm("cc_%d_four" % i, four)
        sizes += write_pgm("cc_%d_eight" % i, eight)
    return sizes


def gen_morph(rng):
    masks = [(rng.rand(37, 53) > 0.9).astype(np.uint8), blobs(rng, 64, 40, 7, 3, 9)]
    sizes = 0
    for i, m in enumerate(masks, 1):
        sizes += write_pgm("morph_%d_mask" % i, m)
        for r in (1, 2, 3):
            k = np.ones((2 * r + 1, 2 * r + 1), np.uint8)
            sizes += write_pgm("morph_%d_dilate_r%d" % (i, r), cv2.dilate(m, k))
            sizes += write_pgm("morph_%d_erode_r%d" % (i, r), cv2.erode(m, k))
    return sizes


def unique_height_markers(rng, height, mask, count):
    """높이가 서로 다른 화소에만 씨앗을 놓는다(같은 높이의 씨앗끼리는 기준 구현의 꺼내는 순서가 정해져 있지 않다)."""
    h, w = height.shape
    markers = np.zeros((h, w), np.int32)
    used = set()
    label = 0
    tries = 0
    while label < count and tries < 10000:
        tries += 1
        y, x = rng.randint(0, h), rng.randint(0, w)
        v = float(height[y, x])
        if mask[y, x] == 0 or markers[y, x] != 0 or v in used:
            continue
        used.add(v)
        label += 1
        markers[y, x] = label
    return markers


def gen_watershed(rng):
    sizes = 0
    cases = []
    # 1) 값의 가짓수가 적어 같은 높이가 아주 많은 지도.
    h1 = rng.randint(0, 9, size=(44, 60)).astype(np.int32)
    m1 = (rng.rand(44, 60) > 0.12).astype(np.uint8)
    cases.append((h1, m1, 9))
    # 2) 값이 거의 겹치지 않는 지도.
    h2 = rng.randint(0, 60000, size=(38, 52)).astype(np.int32)
    m2 = np.ones((38, 52), np.uint8)
    cases.append((h2, m2, 14))
    # 3) 덩어리 마스크의 제곱 거리(거리 변환과 같은 순서를 주는 정수 높이).
    m3 = blobs(rng, 72, 54, 12, 5, 12)
    d3 = ndimage.distance_transform_edt(np.pad(m3, 1))[1:-1, 1:-1]
    h3 = np.rint(d3 * d3).astype(np.int32)
    cases.append((h3, m3, 16))
    for i, (height, mask, count) in enumerate(cases, 1):
        markers = unique_height_markers(rng, height, mask, count)
        sizes += write_pgm("ws_%d_height" % i, height)
        sizes += write_pgm("ws_%d_mask" % i, mask)
        sizes += write_pgm("ws_%d_markers" % i, markers)
        for conn, name in ((1, "four"), (2, "eight")):
            out = watershed(
                -height.astype(np.float64),
                markers,
                connectivity=conn,
                mask=mask.astype(bool),
                watershed_line=False,
            )
            sizes += write_pgm("ws_%d_%s" % (i, name), out)
    return sizes


def gen_watershed_tiles(rng):
    """같은 높이가 아주 많은 작은 지도 224개를 한 장에 모은 것(ws_4).

    조각 사이에는 마스크가 0인 줄이 한 줄씩 있어 물이 건너가지 못하므로 조각마다 따로 푼 것과 같다.
    씨앗의 높이는 조각 안에서만 서로 다르게 한다(다른 조각의 씨앗과는 서로 영향을 주지 않는다).
    """
    rows, cols, th, tw = 14, 16, 9, 11
    h, w = rows * (th + 1), cols * (tw + 1)
    height = np.zeros((h, w), np.int32)
    mask = np.zeros((h, w), np.uint8)
    markers = np.zeros((h, w), np.int32)
    label = 0
    for r in range(rows):
        for c in range(cols):
            y0, x0 = r * (th + 1), c * (tw + 1)
            levels = rng.randint(2, 9)  # 높이의 가짓수 2~8
            t_height = rng.randint(0, levels, size=(th, tw)).astype(np.int32)
            t_mask = (rng.rand(th, tw) > 0.15).astype(np.uint8)
            t_markers = unique_height_markers(rng, t_height, t_mask, rng.randint(1, 5))
            t_markers[t_markers > 0] += label
            label = max(label, int(t_markers.max()))
            height[y0 : y0 + th, x0 : x0 + tw] = t_height
            mask[y0 : y0 + th, x0 : x0 + tw] = t_mask
            markers[y0 : y0 + th, x0 : x0 + tw] = t_markers
    sizes = write_pgm("ws_4_height", height)
    sizes += write_pgm("ws_4_mask", mask)
    sizes += write_pgm("ws_4_markers", markers)
    for conn, name in ((1, "four"), (2, "eight")):
        out = watershed(
            -height.astype(np.float64),
            markers,
            connectivity=conn,
            mask=mask.astype(bool),
            watershed_line=False,
        )
        # 한 장으로 푼 답이 조각마다 따로 푼 답과 같은지 확인해 둔다(조각끼리 영향을 주지 않는다는 가정의 검사).
        for r in range(rows):
            for c in range(cols):
                sl = (slice(r * (th + 1), r * (th + 1) + th), slice(c * (tw + 1), c * (tw + 1) + tw))
                alone = watershed(
                    -height[sl].astype(np.float64),
                    markers[sl],
                    connectivity=conn,
                    mask=mask[sl].astype(bool),
                    watershed_line=False,
                )
                assert (alone == out[sl]).all(), (r, c, name)
        sizes += write_pgm("ws_4_%s" % name, out)
    return sizes


def gen_hmax(rng):
    """깊이(dynamics)가 h 이상인 봉우리 = R(f - (h - 1))의 지역 최댓값(정수 영상일 때)."""
    sizes = 0
    imgs = [
        rng.randint(0, 21, size=(30, 40)).astype(np.int32),
        # 부드러운 지도: 잡음을 흐리게 한 뒤 정수로 줄인다(평평한 봉우리와 같은 높이 봉우리가 많이 생긴다).
        np.rint(cv2.GaussianBlur(rng.rand(48, 64).astype(np.float32), (0, 0), 3.0) * 400).astype(np.int32),
    ]
    imgs[1] -= imgs[1].min()
    for i, img in enumerate(imgs, 1):
        sizes += write_pgm("hmax_%d_height" % i, img)
        for conn, name, fp in (
            (1, "four", ndimage.generate_binary_structure(2, 1)),
            (2, "eight", np.ones((3, 3), bool)),
        ):
            for h in (1, 2, 3, 5):
                assert h <= img.max() - img.min()
                rec = reconstruction(img - (h - 1), img, method="dilation", footprint=fp)
                emax = local_maxima(rec, footprint=fp).astype(np.uint8)
                sizes += write_pgm("hmax_%d_%s_h%d" % (i, name, h), emax)
    return sizes


def voronoi_labels(rng, w, h, min_dist, tries):
    sites = []
    for _ in range(tries):
        p = (rng.rand() * w, rng.rand() * h)
        if all((p[0] - s[0]) ** 2 + (p[1] - s[1]) ** 2 >= min_dist**2 for s in sites):
            sites.append(p)
    yy, xx = np.mgrid[0:h, 0:w]
    px, py = xx + 0.5, yy + 0.5
    best = np.full((h, w), np.inf)
    lab = np.zeros((h, w), np.int32)
    for i, s in enumerate(sites, 1):
        d = (px - s[0]) ** 2 + (py - s[1]) ** 2
        closer = d < best
        best[closer] = d[closer]
        lab[closer] = i
    return lab


def relabel_raster(lab):
    flat = lab.ravel()
    _, first = np.unique(flat, return_index=True)
    order = flat[np.sort(first)]
    mapping = np.zeros(int(flat.max()) + 1, np.int32)
    mapping[order] = np.arange(1, len(order) + 1)
    return mapping[flat].reshape(lab.shape)


def split_disconnected(lab):
    """번호 하나가 서로 떨어진 덩어리 여럿이면 덩어리마다 다른 번호를 준다(8연결로 이어진 것은 한 덩어리).

    쌍정 띠가 조각 하나를 가로지르면 띠의 양쪽은 밝기가 같아도 서로 닿지 않는 두 조각이다.
    """
    out = np.zeros_like(lab)
    nxt = 0
    for k in range(1, int(lab.max()) + 1):
        comp, n = ndimage.label(lab == k, structure=np.ones((3, 3), np.uint8))
        for c in range(1, n + 1):
            nxt += 1
            out[comp == c] = nxt
    return relabel_raster(out)


def shade_cells(rng, lab, min_step):
    """조각마다 밝기를 주되, 맞닿은 조각끼리는 min_step DN 이상 다르게 한다."""
    n = int(lab.max())
    neighbors = [set() for _ in range(n + 1)]
    for a, b in ((lab[:, :-1], lab[:, 1:]), (lab[:-1, :], lab[1:, :])):
        diff = a != b
        for p, q in zip(a[diff], b[diff]):
            neighbors[p].add(int(q))
            neighbors[q].add(int(p))
    values = np.zeros(n + 1, np.int32)
    cands = np.arange(30, 231)
    for k in range(1, n + 1):
        taken = [int(values[q]) for q in sorted(neighbors[k]) if values[q] != 0]
        if taken:
            gap = np.min(np.abs(cands[:, None] - np.array(taken)[None, :]), axis=1)
        else:
            gap = np.full(len(cands), 255)
        ok = cands[gap >= min_step]
        # 조건을 만족하는 값이 있으면 그 가운데 무작위로, 없으면 이웃과 가장 많이 다른 값을 고른다.
        values[k] = ok[rng.randint(0, len(ok))] if len(ok) else cands[int(np.argmax(gap))]
    worst = min(
        abs(int(values[k]) - int(values[q])) for k in range(1, n + 1) for q in neighbors[k]
    )
    assert worst >= 20, worst
    return values


def gen_scenes(rng):
    """합성 영상 -> (흐림, 잡음) -> non-local means -> Canny. 실제 흐름에서 이 crate가 받는 입력과 같은 꼴이다."""
    sizes = 0
    w, h = 256, 192
    # (잡음 표준편차 DN, NLM 세기 h, Canny 문턱 둘, 쌍정 띠를 넣을지)
    cases = [(0.0, 0, 20, 50, False), (4.0, 8, 20, 50, False), (8.0, 14, 24, 60, True)]
    for i, (noise, nlm_h, lo, hi, band) in enumerate(cases, 1):
        lab = voronoi_labels(rng, w, h, 30.0, 3000)
        if band:
            # 가운데쯤의 조각 하나를 가로지르는 폭 6 화소 띠(기울기 1/4)를 새 조각으로 넣는다.
            yy, xx = np.mgrid[0:h, 0:w]
            target = lab[h // 2, w // 2]
            top = 92 + (xx - w // 2) // 4
            inside = (lab == target) & (yy >= top) & (yy < top + 6)
            lab[inside] = lab.max() + 1
        lab = relabel_raster(lab)
        values = shade_cells(rng, lab, 30)
        img = values[lab].astype(np.float32)
        img = cv2.GaussianBlur(img, (0, 0), 1.0)
        if noise > 0:
            img = img + rng.normal(0.0, noise, size=img.shape).astype(np.float32)
        img8 = np.clip(np.rint(img), 0, 255).astype(np.uint8)
        if nlm_h > 0:
            img8 = cv2.fastNlMeansDenoising(img8, None, h=float(nlm_h), templateWindowSize=7, searchWindowSize=21)
        edges = cv2.Canny(img8, lo, hi, apertureSize=3, L2gradient=True)
        # 참 번호 지도에서는 띠가 가른 두 쪽을 다른 조각으로 센다(밝기는 위에서 이미 같은 값으로 칠했다).
        truth = split_disconnected(lab)
        assert int(truth.max()) == int(lab.max()) + (1 if band else 0), (i, int(truth.max()), int(lab.max()))
        if not band:
            assert (truth == lab).all(), i
        lab = truth
        sizes += write_pgm("scene_%d_truth" % i, lab)
        sizes += write_pgm("scene_%d_intensity" % i, img8)
        sizes += write_pgm("scene_%d_edges" % i, (edges > 0).astype(np.uint8))
    return sizes


def main():
    os.makedirs(OUT_DIR, exist_ok=True)
    total = 0
    for seed, gen in (
        (1001, gen_edt),
        (1002, gen_components),
        (1003, gen_morph),
        (1004, gen_watershed),
        (1005, gen_hmax),
        (1006, gen_scenes),
        (1007, gen_watershed_tiles),
    ):
        total += gen(np.random.RandomState(seed))
    print("기준 자료를 %s 에 적었습니다. 모두 %d 바이트." % (os.path.normpath(OUT_DIR), total))
    if total > 3 * 1024 * 1024:
        print("경고: 3MB를 넘었습니다.", file=sys.stderr)
        sys.exit(1)


if __name__ == "__main__":
    main()
