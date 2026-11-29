# -*- coding: utf-8 -*-
"""pg_edge 기준 자료 생성기.

이 PC의 OpenCV(cv2)로 CLAHE, Canny, 3x3 Sobel의 기준 출력을 만들어
crates/pg_edge/tests/fixtures/ 에 적는다. Rust 테스트(crates/pg_edge/tests/reference.rs)가 읽는다.

만드는 파일
    manifest.txt     한 줄에 한 경우. 입력 영상 만드는 법, 매개변수, 입력과 기대 출력의 SHA-256, 요약값.
    canny_full.bin   Canny 기대 출력(0/1 마스크)을 비트로 묶어 이어 붙인 것. manifest의 blob=시작:길이.
    clahe_full.bin   CLAHE 기대 출력(8비트)을 이어 붙인 것. manifest의 blob=시작:길이.

입력 영상은 파일로 두지 않는다. 정수 연산만 쓰는 생성기를 이 파일과
crates/pg_edge/tests/common/mod.rs 에 똑같이 두고, manifest의 입력 SHA-256으로 두 쪽이 같은지 확인한다.
생성기를 고치면 두 곳을 함께 고쳐야 한다.

난수는 고정 시드만 쓰고 시각·경로를 적지 않으므로, 같은 cv2로 다시 돌리면 같은 파일이 나온다.
기준 출력을 내기 전에 IPP 끔, 스레드 1개, SIMD 최적화 끔에서도 cv2 결과가 같은지 확인하고,
다르면 파일을 쓰지 않고 멈춘다.

사용법
    python tools/gen_edge_reference.py            기준 자료를 (다시) 만든다
    python tools/gen_edge_reference.py --check    파일을 쓰지 않고, 이미 있는 파일과 같은지만 본다
    python tools/gen_edge_reference.py --model    소스 설명대로 짠 numpy 모형이 cv2와 같은지도 본다(느림)
"""
import argparse
import hashlib
import os
import sys

import cv2
import numpy as np

# ---------------------------------------------------------------------------
# 난수: SplitMix64를 위치별로 바로 계산한다(crates/pg_edge/tests/common/mod.rs와 같아야 한다).
# ---------------------------------------------------------------------------

MASK64 = (1 << 64) - 1
GOLDEN = 0x9E3779B97F4A7C15
STREAM_MUL = 0xD6E8FEB86659FD93
MIX1 = 0xBF58476D1CE4E5B9
MIX2 = 0x94D049BB133111EB

# 용도별 난수 줄기 번호.
STREAM_NOISE = 1
STREAM_GRAIN_X = 11
STREAM_GRAIN_Y = 12
STREAM_GRAIN_GRAY = 13
STREAM_GRAIN_TWIN = 14
STREAM_GRAIN_NOISE = 15


def mix64(z):
    """SplitMix64의 마무리 섞기(파이썬 정수, 64비트로 자른다)."""
    z &= MASK64
    z = ((z ^ (z >> 30)) * MIX1) & MASK64
    z = ((z ^ (z >> 27)) * MIX2) & MASK64
    return z ^ (z >> 31)


def stream_key(seed, stream):
    """시드와 용도 번호로 난수 줄기의 열쇠를 만든다."""
    return mix64(seed * GOLDEN + stream * STREAM_MUL + 1)


def rnd_array(key, count):
    """k = 0..count-1 번째 난수(uint64 배열). rnd(key, k) = mix64(key + (k + 1) * GOLDEN)."""
    k = np.arange(1, count + 1, dtype=np.uint64)
    z = np.uint64(key) + k * np.uint64(GOLDEN)
    z = (z ^ (z >> np.uint64(30))) * np.uint64(MIX1)
    z = (z ^ (z >> np.uint64(27))) * np.uint64(MIX2)
    return z ^ (z >> np.uint64(31))


# ---------------------------------------------------------------------------
# 합성 영상(정수 연산만 쓴다. 음수를 나누지 않는다)
# ---------------------------------------------------------------------------


def gen_noise(w, h, seed):
    """화소마다 독립인 고른 잡음."""
    r = rnd_array(stream_key(seed, STREAM_NOISE), w * h)
    return (r >> np.uint64(56)).astype(np.uint8).reshape(h, w)


def gen_gradient(w, h, direction):
    """밝기 기울기. direction 0: 가로, 1: 세로, 2: 대각."""
    yy, xx = np.mgrid[0:h, 0:w]
    zero = np.zeros((h, w), np.int64)
    if direction == 0:
        v = (xx * 255) // (w - 1) if w > 1 else zero
    elif direction == 1:
        v = (yy * 255) // (h - 1) if h > 1 else zero
    else:
        v = ((xx + yy) * 255) // (w + h - 2) if w + h > 2 else zero
    return v.astype(np.uint8)


def gen_constant(w, h, value):
    """모든 화소가 같은 값."""
    return np.full((h, w), value, np.uint8)


def gen_checker(w, h, cell):
    """한 칸이 cell 화소인 체스판(0과 255)."""
    yy, xx = np.mgrid[0:h, 0:w]
    return ((((xx // cell) + (yy // cell)) % 2) * 255).astype(np.uint8)


def gen_lines(w, h):
    """1화소 굵기의 세로·가로·대각선. 겹치는 곳은 앞에 적은 조건이 이긴다."""
    yy, xx = np.mgrid[0:h, 0:w]
    v = np.full((h, w), 20, np.int64)
    v = np.where((xx + 3 * yy) % 41 == 0, 120, v)
    v = np.where((xx + yy) % 29 == 0, 255, v)
    v = np.where(yy % 12 == 7, 180, v)
    v = np.where(xx % 16 == 5, 230, v)
    return v.astype(np.uint8)


def gen_grain(w, h, seed, cell, amp):
    """합성 grain 무늬.

    cell 화소 격자의 칸마다 씨앗 점을 하나 놓고, 화소마다 둘레 5x5 칸의 씨앗 가운데 가장 가까운 것의
    밝기를 받는다(보로노이 무늬). 씨앗 셋 중 하나꼴로 쌍정 띠(밝기 반전 줄무늬)를 넣고,
    3x3 상자 흐림으로 경계를 조금 무디게 한 뒤, amp > 0이면 종 모양에 가까운 잡음(범위 ±2*amp)을 더한다.
    """
    c = int(cell)
    nx = (w + c - 1) // c
    ny = (h + c - 1) // c
    gw = nx + 4
    gh = ny + 4
    n_cells = gw * gh
    k = np.arange(n_cells, dtype=np.int64)
    ci = (k % gw) - 2
    cj = (k // gw) - 2
    px = (ci * c + (rnd_array(stream_key(seed, STREAM_GRAIN_X), n_cells) % np.uint64(c)).astype(np.int64)).astype(np.int32)
    py = (cj * c + (rnd_array(stream_key(seed, STREAM_GRAIN_Y), n_cells) % np.uint64(c)).astype(np.int64)).astype(np.int32)
    gray = (40 + (rnd_array(stream_key(seed, STREAM_GRAIN_GRAY), n_cells) % np.uint64(176)).astype(np.int64)).astype(np.int32)
    tw = rnd_array(stream_key(seed, STREAM_GRAIN_TWIN), n_cells)
    twin_on = (tw % np.uint64(3)) == 0
    twin_dir = ((tw >> np.uint64(8)) % np.uint64(4)).astype(np.int64)

    xx = np.arange(w, dtype=np.int32)[None, :]
    yy = np.arange(h, dtype=np.int32)[:, None]
    pci = xx // c
    pcj = yy // c
    best_d = np.full((h, w), 1 << 30, np.int32)
    best = np.zeros((h, w), np.int32)
    # 둘레 5x5 칸을 위에서 아래로, 왼쪽에서 오른쪽으로 본다. 거리가 같으면 먼저 본 씨앗이 이긴다.
    for dj in range(5):
        for di in range(5):
            cid = (pcj + dj) * gw + (pci + di)
            ddx = xx - px[cid]
            ddy = yy - py[cid]
            d = ddx * ddx + ddy * ddy
            better = d < best_d
            best_d = np.where(better, d, best_d)
            best = np.where(better, cid, best)

    base = gray[best]
    dir_x = np.array([1, 0, 1, 2], np.int32)
    dir_y = np.array([0, 1, 1, 1], np.int32)
    t = twin_dir[best]
    band = ((xx * dir_x[t] + yy * dir_y[t]) // 6) % 3 == 0
    base = np.where(twin_on[best] & band, 255 - base, base).astype(np.int32)

    # 3x3 상자 흐림(테두리 복제), 반올림 나눗셈.
    p = np.pad(base, 1, mode="edge")
    s = np.zeros((h, w), np.int32)
    for j in range(3):
        for i in range(3):
            s += p[j:j + h, i:i + w]
    img = ((s + 4) // 9).astype(np.int64)

    if amp > 0:
        r = rnd_array(stream_key(seed, STREAM_GRAIN_NOISE), w * h).reshape(h, w)
        m = np.uint64(0xFF)
        n = (r & m) + ((r >> np.uint64(8)) & m) + ((r >> np.uint64(16)) & m) + ((r >> np.uint64(24)) & m)
        delta = (n.astype(np.int64) * amp) // 255 - 2 * amp
        img = np.clip(img + delta, 0, 255)
    return img.astype(np.uint8)


def make_image(spec):
    """(kind, w, h, seed, a, b)로 영상을 만든다."""
    kind, w, h, seed, a, b = spec
    if kind == "noise":
        return gen_noise(w, h, seed)
    if kind == "gradient":
        return gen_gradient(w, h, a)
    if kind == "constant":
        return gen_constant(w, h, a)
    if kind == "checker":
        return gen_checker(w, h, a)
    if kind == "lines":
        return gen_lines(w, h)
    if kind == "grain":
        return gen_grain(w, h, seed, a, b)
    raise ValueError(f"모르는 영상 종류: {kind}")


# ---------------------------------------------------------------------------
# 경우 목록
# ---------------------------------------------------------------------------

# (low, high). (30, 10)은 뒤바뀐 입력, (12.7, 40.2)와 (11.99, 15.99)는 소수 문턱, (900, 1000)은 큰 문턱.
# 3x3 Sobel의 dx와 dy는 홀짝이 늘 같아서 기울기 크기(L1, L2 제곱 모두)는 짝수만 나온다. 그래서 (12.7, 40.2)는
# 소수점 아래를 버리든 반올림하든 결과가 같다. (11.99, 15.99)는 버리면 (11, 15) / 제곱해서 (143, 255),
# 반올림하면 (12, 16) / (144, 256)이 되어 크기가 12·16(L1), 144·256(L2)인 화소에서 결과가 갈린다.
# (900, 1000)은 L2에서 제곱한 문턱이 81만, 100만이 되는 경우다(0과 255가 맞닿은 계단의 크기는 1020).
CANNY_THRESHOLDS = [
    (10, 30), (20, 60), (50, 150), (100, 200), (30, 10), (0, 0), (255, 255), (12.7, 40.2), (11.99, 15.99),
    (900, 1000),
]

# 기대 출력을 통째로(비트로 묶어) 두는 영상.
CANNY_FULL_IMAGES = [
    ("grain", 320, 240, 101, 24, 0),      # 잡음 없는 grain 무늬
    ("grain", 321, 241, 102, 24, 14),     # 잡음 있는 grain 무늬, 홀수 크기
    ("noise", 161, 121, 103, 0, 0),       # 순수 잡음, 홀수 크기
    ("gradient", 160, 120, 0, 0, 0),      # 가로 기울기
    ("gradient", 97, 61, 0, 2, 0),        # 대각 기울기, 홀수 크기
    ("constant", 64, 48, 0, 128, 0),      # 상수
    ("checker", 65, 33, 0, 1, 0),         # 1화소 체스판
    ("checker", 96, 64, 0, 8, 0),         # 8화소 체스판
    ("lines", 127, 93, 0, 0, 0),          # 1화소 선
    ("noise", 1, 1, 111, 0, 0),
    ("noise", 2, 2, 112, 0, 0),
    ("noise", 3, 1, 113, 0, 0),
    ("noise", 1, 3, 114, 0, 0),
    ("noise", 5, 5, 115, 0, 0),
    ("noise", 4, 4, 116, 0, 0),
    ("noise", 2, 9, 117, 0, 0),
    ("noise", 9, 2, 118, 0, 0),
]

# 큰 영상: 기대 출력은 SHA-256과 경계 화소 수만 둔다.
BIG_IMAGE = ("grain", 2048, 1536, 201, 64, 14)
# 큰 순수 잡음: 기울기 (dx, dy)가 온갖 값을 고루 지나가므로, 방향을 가르는 경계(tan 22.5°, tan 67.5°)에
# 바짝 붙은 화소가 수십 개 들어 있다. 방향 판정 상수가 1만 달라져도(13573 -> 13572, 13574) 결과가 바뀐다.
BIG_NOISE = ("noise", 1024, 768, 202, 0, 0)
CANNY_DIGEST_IMAGES = [BIG_IMAGE, BIG_NOISE]

CLAHE_TILES = [(8, 8), (4, 4), (16, 8), (1, 1)]
CLAHE_CLIPS = [1.0, 2.0, 4.0, 40.0, 0.0]


def clahe_main_images(w, h, cell):
    """한 크기에 대한 네 가지 영상(grain 무늬, 잡음, 기울기, 상수)."""
    return [
        ("grain", w, h, 300 + (w % 97), cell, 12),
        ("noise", w, h, 400 + (w % 97), 0, 0),
        ("gradient", w, h, 0, 0, 0),
        ("constant", w, h, 0, 77, 0),
    ]


CLAHE_MAIN_SIZES = [(640, 480, 40), (67, 43, 12), (1000, 333, 40)]

# 기대 출력을 통째로 두는 큰 경우(나머지 큰 경우는 SHA-256만 둔다). 67x43은 모두 통째로 둔다.
CLAHE_FULL_BIG = {
    (("grain", 640, 480), 2.0, (8, 8)),
    (("grain", 1000, 333), 2.0, (8, 8)),
}

# 작은 영상: 타일이 영상보다 많은 경우를 포함한다. 모두 통째로 둔다.
CLAHE_SMALL_SIZES = [(5, 5), (1, 1), (17, 1), (1, 17), (3, 2), (16, 16)]
CLAHE_SMALL_TILES = [(8, 8), (4, 4), (16, 8), (1, 1), (3, 5)]
CLAHE_SMALL_CLIPS = [2.0, 0.0, 40.0, 0.5]

# 한쪽만 타일로 나누어떨어지지 않는 크기와 소수 clip. SHA-256만 둔다.
CLAHE_ODD_SIZES = [(640, 481), (641, 480)]
CLAHE_ODD_TILES = [(8, 8), (16, 8)]
CLAHE_ODD_CLIPS = [2.0, 3.3]

SOBEL_IMAGES = [
    ("grain", 321, 241, 102, 24, 14),
    ("noise", 161, 121, 103, 0, 0),
    ("checker", 65, 33, 0, 1, 0),
    ("lines", 127, 93, 0, 0, 0),
    ("noise", 1, 1, 111, 0, 0),
    ("noise", 2, 2, 112, 0, 0),
    ("noise", 3, 1, 113, 0, 0),
    ("noise", 1, 3, 114, 0, 0),
    ("noise", 5, 5, 115, 0, 0),
]


def canny_cases():
    """(spec, low, high, l2, 통째로 둘지) 목록."""
    out = []
    for spec in CANNY_FULL_IMAGES:
        for lo, hi in CANNY_THRESHOLDS:
            for l2 in (False, True):
                out.append((spec, float(lo), float(hi), l2, True))
    for spec in CANNY_DIGEST_IMAGES:
        for lo, hi in CANNY_THRESHOLDS:
            for l2 in (False, True):
                out.append((spec, float(lo), float(hi), l2, False))
    return out


def clahe_cases():
    """(spec, clip, (tx, ty), 통째로 둘지) 목록."""
    out = []
    for w, h, cell in CLAHE_MAIN_SIZES:
        for spec in clahe_main_images(w, h, cell):
            for tiles in CLAHE_TILES:
                for clip in CLAHE_CLIPS:
                    full = (w, h) == (67, 43) or ((spec[0], w, h), clip, tiles) in CLAHE_FULL_BIG
                    out.append((spec, clip, tiles, full))
    for i, (w, h) in enumerate(CLAHE_SMALL_SIZES):
        spec = ("noise", w, h, 500 + i, 0, 0)
        for tiles in CLAHE_SMALL_TILES:
            for clip in CLAHE_SMALL_CLIPS:
                out.append((spec, clip, tiles, True))
    for i, (w, h) in enumerate(CLAHE_ODD_SIZES):
        for spec in (("grain", w, h, 600 + i, 40, 12), ("noise", w, h, 610 + i, 0, 0)):
            for tiles in CLAHE_ODD_TILES:
                for clip in CLAHE_ODD_CLIPS:
                    out.append((spec, clip, tiles, False))
    for clip in (2.0, 4.0):
        out.append((BIG_IMAGE, clip, (8, 8), False))
    return out


# ---------------------------------------------------------------------------
# cv2 기준 출력
# ---------------------------------------------------------------------------


def run_stable(fn, what):
    """fn()을 기본 설정으로 돌리고, IPP 끔 / 스레드 1개 / SIMD 최적화 끔에서도 같은지 확인한다."""
    ref = fn()
    threads = cv2.getNumThreads()
    variants = []
    cv2.ipp.setUseIPP(False)
    try:
        variants.append(("IPP 끔", fn()))
    finally:
        cv2.ipp.setUseIPP(True)
    cv2.setNumThreads(1)
    try:
        variants.append(("스레드 1개", fn()))
    finally:
        cv2.setNumThreads(threads)
    cv2.setUseOptimized(False)
    try:
        variants.append(("최적화 끔", fn()))
    finally:
        cv2.setUseOptimized(True)
    for name, alt in variants:
        same = all(np.array_equal(a, b) for a, b in zip(ref, alt)) if isinstance(ref, tuple) else np.array_equal(ref, alt)
        if not same:
            raise SystemExit(f"cv2 결과가 설정에 따라 달라진다({name}): {what}. 기준 자료를 만들지 않았다.")
    return ref


def cv_canny(img, low, high, l2):
    """cv2.Canny(apertureSize=3)의 결과를 0/1 마스크로."""
    out = cv2.Canny(img, low, high, apertureSize=3, L2gradient=l2)
    return (out > 0).astype(np.uint8)


def cv_clahe(img, clip, tiles):
    return cv2.createCLAHE(clipLimit=clip, tileGridSize=tiles).apply(img)


def cv_sobel(img):
    dx = cv2.Sobel(img, cv2.CV_16S, 1, 0, ksize=3, borderType=cv2.BORDER_REPLICATE)
    dy = cv2.Sobel(img, cv2.CV_16S, 0, 1, ksize=3, borderType=cv2.BORDER_REPLICATE)
    return dx, dy


# ---------------------------------------------------------------------------
# 소스 설명대로 짠 numpy 모형(--model). Rust 구현이 따르는 계산과 같다.
# ---------------------------------------------------------------------------


def model_sobel(img):
    """3x3 Sobel, 테두리 복제."""
    p = np.pad(img.astype(np.int32), 1, mode="edge")
    h, w = img.shape
    dx = np.zeros((h, w), np.int32)
    dy = np.zeros((h, w), np.int32)
    for j, k in enumerate((1, 2, 1)):
        dx += k * (p[j:j + h, 2:2 + w] - p[j:j + h, 0:w])
        dy += k * (p[2:2 + h, j:j + w] - p[0:h, j:j + w])
    return dx, dy


def model_canny(img, low, high, l2):
    """cv::Canny(aperture 3)의 계산을 그대로 옮긴 모형. 0/1 마스크를 돌려준다."""
    h, w = img.shape
    if low > high:
        low, high = high, low
    if l2:
        low = min(32767.0, low)
        high = min(32767.0, high)
        if low > 0:
            low *= low
        if high > 0:
            high *= high
    lo = int(np.floor(low))
    hi = int(np.floor(high))
    dx, dy = model_sobel(img)
    mag = dx * dx + dy * dy if l2 else np.abs(dx) + np.abs(dy)
    mp = np.pad(mag, 1, mode="constant").astype(np.int64)  # 영상 밖의 크기는 0
    m = mp[1:-1, 1:-1]
    x = np.abs(dx).astype(np.int64)
    y = np.abs(dy).astype(np.int64) << 15
    tg22x = x * 13573
    tg67x = tg22x + (x << 16)
    horiz = y < tg22x
    vert = (~horiz) & (y > tg67x)
    diag = (~horiz) & (~vert)
    keep_h = horiz & (m > mp[1:-1, 0:-2]) & (m >= mp[1:-1, 2:])
    keep_v = vert & (m > mp[0:-2, 1:-1]) & (m >= mp[2:, 1:-1])
    differ = (dx ^ dy) < 0  # 부호가 다르면 s = -1: 위 행의 j+1, 아래 행의 j-1과 비교
    keep_d = diag & np.where(
        differ,
        (m > mp[0:-2, 2:]) & (m > mp[2:, 0:-2]),
        (m > mp[0:-2, 0:-2]) & (m > mp[2:, 2:]),
    )
    cand = (m > lo) & (keep_h | keep_v | keep_d)
    strong = cand & (m > hi)
    n, lab = cv2.connectedComponents(cand.astype(np.uint8), connectivity=8, ltype=cv2.CV_32S)
    has = np.zeros(n, bool)
    has[np.unique(lab[strong])] = True
    has[0] = False
    return has[lab].astype(np.uint8)


def reflect101(p, n):
    """cv::borderInterpolate(p, n, BORDER_REFLECT_101)."""
    if n == 1:
        return 0
    while p < 0 or p >= n:
        p = -p if p < 0 else 2 * n - 2 - p
    return p


def model_clahe(img, clip_limit, tiles):
    """CLAHE_Impl::apply(8비트)의 계산을 그대로 옮긴 모형(32비트 실수 연산 순서까지)."""
    tx, ty = tiles
    h, w = img.shape
    if w % tx == 0 and h % ty == 0:
        ext = img
    else:
        xi = np.array([reflect101(x, w) for x in range(w + (tx - w % tx))])
        yi = np.array([reflect101(y, h) for y in range(h + (ty - h % ty))])
        ext = img[np.ix_(yi, xi)]
    tw = ext.shape[1] // tx
    th = ext.shape[0] // ty
    area = tw * th
    lut_scale = np.float32(255.0) / np.float32(area)
    clip = max(int(clip_limit * area / 256), 1) if clip_limit > 0.0 else 0
    luts = np.zeros((ty, tx, 256), np.uint8)
    for j in range(ty):
        for i in range(tx):
            tile = ext[j * th:(j + 1) * th, i * tw:(i + 1) * tw]
            hist = np.bincount(tile.ravel(), minlength=256).astype(np.int64)
            if clip > 0:
                excess = int(np.maximum(hist - clip, 0).sum())
                hist = np.minimum(hist, clip)
                batch = excess // 256
                residual = excess - batch * 256
                hist += batch
                if residual != 0:
                    step = max(256 // residual, 1)
                    k = 0
                    while k < 256 and residual > 0:
                        hist[k] += 1
                        k += step
                        residual -= 1
            v = np.cumsum(hist).astype(np.float32) * lut_scale
            luts[j, i] = np.clip(np.rint(v), 0, 255).astype(np.uint8)

    def axis(n, tsize, count):
        inv = np.float32(1.0) / np.float32(tsize)
        f = np.arange(n, dtype=np.float32) * inv - np.float32(0.5)
        t1 = np.floor(f).astype(np.int32)
        a = f - t1.astype(np.float32)
        a1 = np.float32(1.0) - a
        return np.maximum(t1, 0), np.minimum(t1 + 1, count - 1), a, a1

    tx1, tx2, xa, xa1 = axis(w, tw, tx)
    ty1, ty2, ya, ya1 = axis(h, th, ty)
    out = np.zeros((h, w), np.uint8)
    for yrow in range(h):
        v = img[yrow].astype(np.intp)
        l11 = luts[ty1[yrow], tx1, v].astype(np.float32)
        l12 = luts[ty1[yrow], tx2, v].astype(np.float32)
        l21 = luts[ty2[yrow], tx1, v].astype(np.float32)
        l22 = luts[ty2[yrow], tx2, v].astype(np.float32)
        res = (l11 * xa1 + l12 * xa) * ya1[yrow] + (l21 * xa1 + l22 * xa) * ya[yrow]
        out[yrow] = np.clip(np.rint(res), 0, 255).astype(np.uint8)
    return out


# ---------------------------------------------------------------------------
# 파일 만들기
# ---------------------------------------------------------------------------


def sha(data):
    return hashlib.sha256(data).hexdigest()


def spec_text(spec):
    kind, w, h, seed, a, b = spec
    return f"kind={kind} w={w} h={h} seed={seed} a={a} b={b}"


class ImageCache:
    """같은 영상을 한 번만 만든다."""

    def __init__(self):
        self.images = {}
        self.digests = {}

    def get(self, spec):
        if spec not in self.images:
            img = make_image(spec)
            assert img.dtype == np.uint8 and img.shape == (spec[2], spec[1])
            self.images[spec] = img
            self.digests[spec] = sha(img.tobytes())
        return self.images[spec], self.digests[spec]


def build(check_model):
    """manifest 글과 두 blob을 만들어 돌려준다."""
    cache = ImageCache()
    lines = [
        "# pg_edge 기준 자료. tools/gen_edge_reference.py가 만든다. 손으로 고치지 않는다.",
        f"# 기준 구현: OpenCV {cv2.__version__} (cv2.Canny, cv2.createCLAHE, cv2.Sobel)",
        "# 영상: kind, w, h, seed, a, b 로 crates/pg_edge/tests/common/mod.rs 의 생성기가 다시 만든다. in = 입력의 SHA-256.",
        "# canny: out = 0/1 마스크의 SHA-256, edges = 경계 화소 수, blob = canny_full.bin 안의 시작:길이(비트 묶음, 높은 비트 먼저) 또는 none.",
        "# clahe: out = 출력의 SHA-256, sum = 출력 화소 값의 합, blob = clahe_full.bin 안의 시작:길이 또는 none.",
        "# sobel: dx, dy = 16비트 부호 있는 정수(리틀 엔디언)로 늘어놓은 것의 SHA-256.",
    ]
    canny_blob = bytearray()
    clahe_blob = bytearray()
    model_bad = []
    counts = {"canny": 0, "clahe": 0, "sobel": 0}

    for spec in SOBEL_IMAGES:
        img, digest = cache.get(spec)
        dx, dy = run_stable(lambda: cv_sobel(img), f"Sobel {spec}")
        assert dx.dtype == np.int16 and dy.dtype == np.int16
        if check_model:
            mdx, mdy = model_sobel(img)
            if not (np.array_equal(mdx, dx) and np.array_equal(mdy, dy)):
                model_bad.append(f"sobel {spec}")
        lines.append(f"sobel {spec_text(spec)} in={digest} dx={sha(dx.astype('<i2').tobytes())} dy={sha(dy.astype('<i2').tobytes())}")
        counts["sobel"] += 1

    for spec, low, high, l2, full in canny_cases():
        img, digest = cache.get(spec)
        mask = run_stable(lambda: cv_canny(img, low, high, l2), f"Canny {spec} {low} {high} {l2}")
        if check_model:
            if not np.array_equal(model_canny(img, low, high, l2), mask):
                model_bad.append(f"canny {spec} low={low} high={high} l2={l2}")
        if full:
            packed = np.packbits(mask.ravel()).tobytes()
            blob = f"{len(canny_blob)}:{len(packed)}"
            canny_blob += packed
        else:
            blob = "none"
        lines.append(
            f"canny {spec_text(spec)} low={low!r} high={high!r} l2={int(l2)} in={digest} "
            f"out={sha(mask.tobytes())} edges={int(mask.sum())} blob={blob}"
        )
        counts["canny"] += 1

    for spec, clip, tiles, full in clahe_cases():
        img, digest = cache.get(spec)
        out = run_stable(lambda: cv_clahe(img, clip, tiles), f"CLAHE {spec} {clip} {tiles}")
        assert out.dtype == np.uint8 and out.shape == img.shape
        if check_model:
            if not np.array_equal(model_clahe(img, clip, tiles), out):
                model_bad.append(f"clahe {spec} clip={clip} tiles={tiles}")
        if full:
            raw = out.tobytes()
            blob = f"{len(clahe_blob)}:{len(raw)}"
            clahe_blob += raw
        else:
            blob = "none"
        lines.append(
            f"clahe {spec_text(spec)} clip={clip!r} tx={tiles[0]} ty={tiles[1]} in={digest} "
            f"out={sha(out.tobytes())} sum={int(out.astype(np.uint64).sum())} blob={blob}"
        )
        counts["clahe"] += 1

    manifest = ("\n".join(lines) + "\n").encode("utf-8")
    return manifest, bytes(canny_blob), bytes(clahe_blob), counts, model_bad


def main():
    parser = argparse.ArgumentParser(description="pg_edge 기준 자료(cv2 CLAHE, Canny, Sobel)를 만든다.")
    parser.add_argument("--check", action="store_true", help="파일을 쓰지 않고 이미 있는 파일과 같은지만 본다")
    parser.add_argument("--model", action="store_true", help="소스 설명대로 짠 numpy 모형이 cv2와 같은지도 본다(느림)")
    args = parser.parse_args()

    root = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
    out_dir = os.path.join(root, "crates", "pg_edge", "tests", "fixtures")

    print(f"OpenCV {cv2.__version__}, numpy {np.__version__}, IPP 사용: {cv2.ipp.useIPP()}, 스레드 {cv2.getNumThreads()}")
    manifest, canny_blob, clahe_blob, counts, model_bad = build(args.model)
    files = [("manifest.txt", manifest), ("canny_full.bin", canny_blob), ("clahe_full.bin", clahe_blob)]
    total = sum(len(data) for _, data in files)
    print(f"경우 수: sobel {counts['sobel']}, canny {counts['canny']}, clahe {counts['clahe']}")
    for name, data in files:
        print(f"  {name}: {len(data)} 바이트, SHA-256 {sha(data)}")
    print(f"  합계 {total} 바이트")
    if total > 3 * 1024 * 1024:
        raise SystemExit("기준 자료가 3MB를 넘는다. 경우를 줄여야 한다.")

    if args.model:
        if model_bad:
            print(f"numpy 모형이 cv2와 다른 경우 {len(model_bad)}개:")
            for item in model_bad[:20]:
                print("  ", item)
            return 1
        print("numpy 모형이 모든 경우에서 cv2와 같다.")

    if args.check:
        different = []
        for name, data in files:
            path = os.path.join(out_dir, name)
            if not os.path.exists(path):
                different.append(f"{name}(없음)")
                continue
            with open(path, "rb") as f:
                if f.read() != data:
                    different.append(name)
        if different:
            print("이미 있는 파일과 다르다:", ", ".join(different))
            return 1
        print("이미 있는 파일과 모두 같다.")
        return 0

    os.makedirs(out_dir, exist_ok=True)
    for name, data in files:
        with open(os.path.join(out_dir, name), "wb") as f:
            f.write(data)
    print(f"적은 곳: {out_dir}")
    return 0


if __name__ == "__main__":
    sys.exit(main())
