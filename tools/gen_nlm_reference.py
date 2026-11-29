#!/usr/bin/env python3
# -*- coding: utf-8 -*-
"""pg_filter의 non-local means 검증용 기준 출력을 만든다. 개발용 도구이며 실행 파일에는 들어가지 않는다.

사용법:
    python tools/gen_nlm_reference.py            기준 자료를 만든다
    python tools/gen_nlm_reference.py --bench    3072x2048 영상에서 cv2 속도만 잰다(파일은 만들지 않는다)

결과는 crates/pg_filter/tests/fixtures/ 아래에 생긴다.
    nlm_small.bin     작은·중간 영상의 입력과 cv2 기대 출력(화소 전부)
    nlm_large.bin     1024x768 영상의 입력, 기본 매개변수 기대 출력(화소 전부), 나머지 조합은 CRC-32만
    nlm_cases.txt     사람이 읽는 목록(영상, 매개변수, 기대 출력 CRC-32)

기준은 이 PC의 OpenCV(cv2.fastNlMeansDenoising, 8비트 한 채널)이다. 판이 4.13이 아니면 경고한다.
난수는 numpy의 RandomState(고정 시드)만 쓰므로 다시 돌리면 같은 파일이 나온다.

묶음 파일 형식(모두 little-endian):
    8바이트  b"PGNLM1\\0\\0"
    u32      영상 수
    영상마다  u16 이름 길이, 이름(UTF-8), u32 폭, u32 높이, 폭*높이 바이트(행 우선)
    u32      시험 수
    시험마다  u32 영상 번호, u32 h(f32 비트), u32 templateWindowSize, u32 searchWindowSize,
              u32 기대 출력 CRC-32, u8 화소 포함 여부(1이면 뒤에 폭*높이 바이트)
"""

import struct
import sys
import time
import zlib
from pathlib import Path

import cv2
import numpy as np

ROOT = Path(__file__).resolve().parent.parent
OUT_DIR = ROOT / "crates" / "pg_filter" / "tests" / "fixtures"
MAX_TOTAL_BYTES = 3 * 1024 * 1024
MAGIC = b"PGNLM1\0\0"


# --------------------------------------------------------------------------
# 합성 영상
# --------------------------------------------------------------------------


def grain_image(w: int, h: int, n_seeds: int, sigma: float, seed: int) -> np.ndarray:
    """밝기가 다른 다각형 조각(Voronoi) + 정규 잡음."""
    rs = np.random.RandomState(seed)
    sx = rs.randint(0, w, size=n_seeds).astype(np.int64)
    sy = rs.randint(0, h, size=n_seeds).astype(np.int64)
    level = rs.randint(40, 221, size=n_seeds).astype(np.float64)
    xx = np.arange(w, dtype=np.int64)[None, :, None]
    out = np.empty((h, w), dtype=np.float64)
    step = 64
    for y0 in range(0, h, step):
        yy = np.arange(y0, min(h, y0 + step), dtype=np.int64)[:, None, None]
        d = (xx - sx[None, None, :]) ** 2 + (yy - sy[None, None, :]) ** 2
        out[y0 : y0 + step] = level[np.argmin(d, axis=2)]
    out += rs.normal(0.0, sigma, size=(h, w))
    return np.clip(np.rint(out), 0, 255).astype(np.uint8)


def noise_image(w: int, h: int, seed: int, lo: int = 0, hi: int = 256) -> np.ndarray:
    """순수 잡음([lo, hi) 고른 분포). 범위를 좁히면 약한 세기에서도 화소가 실제로 바뀐다."""
    return np.random.RandomState(seed).randint(lo, hi, size=(h, w)).astype(np.uint8)


def gradient_image(w: int, h: int) -> np.ndarray:
    """가로·세로 기울기."""
    yy, xx = np.mgrid[0:h, 0:w]
    return ((xx * 3 + yy * 2) % 256).astype(np.uint8)


def build_images():
    """(이름, 영상) 목록. 순서가 곧 영상 번호다."""
    small = [
        ("tiny_5x5", noise_image(5, 5, 101, 100, 141)),
        ("tiny_1x1", np.array([[200]], dtype=np.uint8)),
        ("tiny_20x3", noise_image(20, 3, 102, 100, 141)),
        ("tiny_3x20", noise_image(3, 20, 103, 100, 141)),
        ("tiny_2x2", noise_image(2, 2, 104, 100, 121)),
        ("tiny_1x7", noise_image(1, 7, 105, 100, 121)),
        ("tiny_7x1", noise_image(7, 1, 106, 100, 121)),
        ("odd_31x17", grain_image(31, 17, 5, 10.0, 107)),
        ("even_32x18", grain_image(32, 18, 5, 10.0, 108)),
        ("grain_160x120", grain_image(160, 120, 24, 12.0, 109)),
        ("grain_97x61", grain_image(97, 61, 12, 6.0, 110)),
        ("noise_96x64", noise_image(96, 64, 111)),
        ("noise_lo_96x64", noise_image(96, 64, 114, 110, 151)),
        ("gradient_96x64", gradient_image(96, 64)),
        ("const_48x32", np.full((32, 48), 77, dtype=np.uint8)),
    ]
    large = [("grain_1024x768", grain_image(1024, 768, 160, 12.0, 112))]
    return small, large


# (h, templateWindowSize, searchWindowSize)
H_LIST = [(3.0, 7, 21), (5.0, 7, 21), (10.0, 7, 21), (15.0, 7, 21), (0.5, 7, 21), (30.0, 7, 21)]
WINDOW_LIST = [(10.0, t, s) for t in (7, 5, 3) for s in (21, 15, 9) if (t, s) != (7, 21)]
EVEN_LIST = [(10.0, 6, 20)]
EXTRA_LIST = [(0.0, 7, 21), (100.0, 7, 21), (7.3, 9, 11), (10.0, 1, 1), (10.0, 3, 5)]
FULL_LIST = H_LIST + WINDOW_LIST + EVEN_LIST + EXTRA_LIST
SHORT_LIST = [(3.0, 7, 21), (10.0, 7, 21), (30.0, 7, 21), (10.0, 5, 15), (10.0, 3, 9), (10.0, 6, 20)]
LARGE_FULL = [(10.0, 7, 21)]
LARGE_CRC_ONLY = [(3.0, 7, 21), (15.0, 5, 15), (30.0, 7, 21), (5.0, 3, 9)]


def params_for(name: str):
    if name.startswith(("noise_", "gradient_", "const_", "grain_97")):
        return SHORT_LIST
    return FULL_LIST


# --------------------------------------------------------------------------
# 기준 출력과 묶음 파일
# --------------------------------------------------------------------------


def f32_bits(h: float) -> int:
    return int(np.array([h], dtype=np.float32).view(np.uint32)[0])


def denoise(img: np.ndarray, h: float, template: int, search: int) -> np.ndarray:
    # cv2에는 f32로 줄인 값을 넘겨 Rust 쪽 f32와 같은 값이 되게 한다.
    h32 = float(np.float32(h))
    out = cv2.fastNlMeansDenoising(img, None, h32, template, search)
    assert out.shape == img.shape and out.dtype == np.uint8
    return out


def pack(images, cases) -> bytes:
    """images: [(이름, 영상)], cases: [(영상 번호, h, template, search, 기대 출력, 화소 포함 여부)]"""
    out = bytearray(MAGIC)
    out += struct.pack("<I", len(images))
    for name, img in images:
        nb = name.encode("utf-8")
        h, w = img.shape
        out += struct.pack("<H", len(nb)) + nb + struct.pack("<II", w, h) + img.tobytes()
    out += struct.pack("<I", len(cases))
    for idx, h, t, s, expected, with_data in cases:
        raw = expected.tobytes()
        out += struct.pack("<IIIIIB", idx, f32_bits(h), t, s, zlib.crc32(raw) & 0xFFFFFFFF, 1 if with_data else 0)
        if with_data:
            out += raw
    return bytes(out)


def make_cases(images, plan, lines):
    cases = []
    for idx, (name, img) in enumerate(images):
        for (h, t, s), with_data in plan(name):
            expected = denoise(img, h, t, s)
            cases.append((idx, h, t, s, expected, with_data))
            crc = zlib.crc32(expected.tobytes()) & 0xFFFFFFFF
            changed = int(np.count_nonzero(expected != img))
            lines.append(
                f"{name}\th={h:g}\ttemplate={t}\tsearch={s}\tcrc32={crc:08x}\t"
                f"{'화소 포함' if with_data else 'CRC만'}\t입력과 다른 화소={changed}"
            )
    return cases


def generate():
    small, large = build_images()
    lines = [
        f"# OpenCV {cv2.__version__} cv2.fastNlMeansDenoising 기준 출력 목록 (tools/gen_nlm_reference.py가 만든다)",
        "# 영상\t세기 h\ttemplateWindowSize\tsearchWindowSize\t기대 출력 CRC-32\t묶음에 든 내용\t참고",
    ]
    small_cases = make_cases(small, lambda name: [(p, True) for p in params_for(name)], lines)
    large_cases = make_cases(
        large, lambda name: [(p, True) for p in LARGE_FULL] + [(p, False) for p in LARGE_CRC_ONLY], lines
    )
    blobs = {
        "nlm_small.bin": pack(small, small_cases),
        "nlm_large.bin": pack(large, large_cases),
        "nlm_cases.txt": ("\n".join(lines) + "\n").encode("utf-8"),
    }
    total = sum(len(b) for b in blobs.values())
    if total > MAX_TOTAL_BYTES:
        print(f"기준 자료가 너무 큽니다: {total} 바이트 (상한 {MAX_TOTAL_BYTES})", file=sys.stderr)
        return 1
    OUT_DIR.mkdir(parents=True, exist_ok=True)
    for name, blob in blobs.items():
        (OUT_DIR / name).write_bytes(blob)
        print(f"{name}: {len(blob)} 바이트")
    print(f"영상 {len(small) + len(large)}장, 시험 {len(small_cases) + len(large_cases)}건, 합계 {total} 바이트")
    return 0


def bench():
    img = grain_image(3072, 2048, 600, 12.0, 113)
    for threads in (1, 8, 16):
        cv2.setNumThreads(threads)
        best = None
        for _ in range(3):
            t0 = time.perf_counter()
            cv2.fastNlMeansDenoising(img, None, 10.0, 7, 21)
            dt = time.perf_counter() - t0
            best = dt if best is None else min(best, dt)
        print(f"cv2.fastNlMeansDenoising 3072x2048 h=10 7/21, 스레드 {threads}: 가장 좋은 값 {best:.3f}초 (3번)")
    return 0


def main(argv):
    if not cv2.__version__.startswith("4.13"):
        print(f"경고: OpenCV 판이 4.13이 아닙니다({cv2.__version__}). 기준 출력이 달라질 수 있습니다.", file=sys.stderr)
    if "--bench" in argv:
        return bench()
    return generate()


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
