#!/usr/bin/env python3
# -*- coding: utf-8 -*-
"""pg_codec의 PNG·JPEG 디코더 검증용 고정 파일을 만든다. 개발용 도구이며 실행 파일에는 들어가지 않는다.

사용법:
    python tools/gen_image_fixtures.py

결과는 crates/pg_codec/tests/fixtures/img/ 아래에 생긴다.
    <이름>.png / <이름>.jpg   입력(모두 이 스크립트가 만든 합성 그림. 공개 그림·회사 그림은 쓰지 않는다)
    <이름>.gray               기대 회색 값(u16 little-endian, 행 우선, 폭×높이개)
    cases.txt                 목록: 이름 폭 높이 비트(8|16) 기준(source|pillow)

기대 값
- PNG: 이 스크립트가 만든 원래 배열을 Rust 디코더와 같은 규칙으로 회색으로 바꾼 값(기준 source).
  회색 1·2·4비트는 ×255/×85/×17, RGB·팔레트는 정수 BT.601 (299R+587G+114B+500)//1000, 알파는 버림.
  Pillow가 읽을 수 있는 형식이면 Pillow 디코드 결과가 원래 배열과 같은지도 확인한다.
- JPEG: Pillow(libjpeg-turbo)로 디코드한 값(기준 pillow). 컬러는 Pillow의 RGB에 같은 정수 BT.601 식을 적용.

PNG는 인터레이스·저비트·16비트 컬러를 모두 만들기 위해 zlib(표준)으로 직접 쓴다. Pillow로 저장한 PNG도 몇 개 넣는다.
필요한 모듈: zlib(표준), numpy, Pillow. 난수는 고정 시드다.
"""

import io
import struct
import sys
import zlib
from pathlib import Path

import numpy as np
import PIL
from PIL import Image, features

SEED = 20261128
ROOT = Path(__file__).resolve().parent.parent
OUT_DIR = ROOT / "crates" / "pg_codec" / "tests" / "fixtures" / "img"
MAX_TOTAL_BYTES = 512 * 1024


def rng_for(tag: str) -> np.random.Generator:
    return np.random.default_rng([SEED, zlib.crc32(tag.encode("utf-8"))])


def luma(r, g, b):
    r = r.astype(np.int64)
    g = g.astype(np.int64)
    b = b.astype(np.int64)
    return ((299 * r + 587 * g + 114 * b + 500) // 1000).astype(np.int64)


def scene(tag: str, w: int, h: int, maxv: int, channels: int) -> np.ndarray:
    """매끈한 기울기 + 잡음 + 날카로운 모서리(사각형·원)가 섞인 합성 그림. 반환: (h, w, channels) int64."""
    rng = rng_for(tag)
    yy, xx = np.mgrid[0:h, 0:w].astype(np.float64)
    out = np.zeros((h, w, channels), dtype=np.float64)
    for c in range(channels):
        base = 0.15 + 0.7 * (xx / max(w - 1, 1)) * (0.6 + 0.4 * c / max(channels, 1))
        base += 0.2 * np.sin(yy / (3.0 + c) + c)
        base += rng.normal(0.0, 0.06, size=(h, w))
        # 사각형과 원(모서리)
        x0, y0 = rng.integers(0, max(w // 2, 1)), rng.integers(0, max(h // 2, 1))
        base[y0:y0 + h // 3 + 1, x0:x0 + w // 3 + 1] += 0.35 * (1 if c % 2 == 0 else -1)
        cx, cy, rr = w * 0.7, h * 0.6, max(min(w, h) * 0.2, 1.5)
        base[(xx - cx) ** 2 + (yy - cy) ** 2 < rr * rr] -= 0.3
        out[:, :, c] = base
    out = np.clip(out, 0.0, 1.0)
    return np.rint(out * maxv).astype(np.int64)


# --------------------------------------------------------------------------
# PNG 쓰기(직접)
# --------------------------------------------------------------------------

ADAM7 = [(0, 0, 8, 8), (4, 0, 8, 8), (0, 4, 4, 8), (2, 0, 4, 4), (0, 2, 2, 4), (1, 0, 2, 2), (0, 1, 1, 2)]


def chunk(kind: bytes, data: bytes) -> bytes:
    return struct.pack(">I", len(data)) + kind + data + struct.pack(">I", zlib.crc32(kind + data) & 0xFFFFFFFF)


def pack_row(samples: np.ndarray, depth: int) -> bytes:
    """한 행의 표본(1차원)을 비트 깊이에 맞춰 바이트로."""
    if depth == 16:
        return samples.astype(">u2").tobytes()
    if depth == 8:
        return samples.astype(np.uint8).tobytes()
    per = 8 // depth
    n = len(samples)
    out = bytearray((n * depth + 7) // 8)
    for i, v in enumerate(samples.tolist()):
        out[i // per] |= (int(v) & ((1 << depth) - 1)) << (8 - depth * (i % per + 1))
    return bytes(out)


def paeth(a, b, c):
    p = a + b - c
    pa, pb, pc = abs(p - a), abs(p - b), abs(p - c)
    if pa <= pb and pa <= pc:
        return a
    if pb <= pc:
        return b
    return c


def filter_rows(rows, bpp: int, filters) -> bytes:
    out = bytearray()
    prev = bytes(len(rows[0])) if rows else b""
    for y, row in enumerate(rows):
        f = filters[y % len(filters)]
        line = bytearray(len(row))
        for i in range(len(row)):
            a = row[i - bpp] if i >= bpp else 0
            b = prev[i]
            c = prev[i - bpp] if i >= bpp else 0
            pred = [0, a, b, (a + b) // 2, paeth(a, b, c)][f]
            line[i] = (row[i] - pred) & 0xFF
        out.append(f)
        out += line
        prev = row
    return bytes(out)


def write_png(arr: np.ndarray, depth: int, color_type: int, interlace: bool, filters, palette=None,
              trns: bytes | None = None, split_idat: int = 0) -> bytes:
    """arr: (h, w, channels) 표본 값. 팔레트면 번호."""
    h, w, ch = arr.shape
    bpp = max(1, ch * depth // 8)
    passes = ADAM7 if interlace else [(0, 0, 1, 1)]
    raw = bytearray()
    for (x0, y0, dx, dy) in passes:
        sub = arr[y0::dy, x0::dx, :]
        if sub.shape[0] == 0 or sub.shape[1] == 0:
            continue
        rows = [pack_row(sub[y].reshape(-1), depth) for y in range(sub.shape[0])]
        raw += filter_rows(rows, bpp, filters)
    ihdr = struct.pack(">IIBBBBB", w, h, depth, color_type, 0, 0, 1 if interlace else 0)
    out = b"\x89PNG\r\n\x1a\n" + chunk(b"IHDR", ihdr)
    out += chunk(b"tEXt", b"Software\x00pg synthetic fixture")
    if palette is not None:
        out += chunk(b"PLTE", bytes(np.asarray(palette, dtype=np.uint8).reshape(-1)))
    if trns is not None:
        out += chunk(b"tRNS", trns)
    z = zlib.compress(bytes(raw), 9)
    if split_idat:
        for i in range(0, len(z), split_idat):
            out += chunk(b"IDAT", z[i:i + split_idat])
    else:
        out += chunk(b"IDAT", z)
    out += chunk(b"IEND", b"")
    return out


def expected_png(arr: np.ndarray, depth: int, color_type: int, palette=None) -> tuple[np.ndarray, int]:
    if color_type in (0, 4):
        g = arr[:, :, 0]
        if depth < 8:
            g = g * {1: 255, 2: 85, 4: 17}[depth]
        return g, (16 if depth == 16 else 8)
    if color_type in (2, 6):
        return luma(arr[:, :, 0], arr[:, :, 1], arr[:, :, 2]), (16 if depth == 16 else 8)
    pal = np.asarray(palette, dtype=np.int64)
    lut = luma(pal[:, 0], pal[:, 1], pal[:, 2])
    return lut[arr[:, :, 0]], 8


def pillow_matches_source(png: bytes, arr: np.ndarray, depth: int, color_type: int, palette) -> bool | None:
    """Pillow 디코드 결과가 원래 배열과 같은지. Pillow가 원래 값을 그대로 주지 않는 형식이면 None."""
    im = Image.open(io.BytesIO(png))
    im.load()
    if color_type == 0 and depth == 16:
        got = np.asarray(im, dtype=np.int64)
        return bool(np.array_equal(got, arr[:, :, 0]))
    if color_type == 0 and depth <= 8:
        got = np.asarray(im.convert("L"), dtype=np.int64)
        return bool(np.array_equal(got, expected_png(arr, depth, 0)[0]))
    if color_type == 2 and depth == 8:
        got = np.asarray(im.convert("RGB"), dtype=np.int64)
        return bool(np.array_equal(got, arr))
    if color_type == 6 and depth == 8:
        got = np.asarray(im.convert("RGBA"), dtype=np.int64)
        return bool(np.array_equal(got, arr))
    if color_type == 3:
        got = np.asarray(im.convert("RGB"), dtype=np.int64)
        pal = np.asarray(palette, dtype=np.int64)
        return bool(np.array_equal(got, pal[arr[:, :, 0]]))
    return None


# --------------------------------------------------------------------------
# 만들기
# --------------------------------------------------------------------------

def main() -> int:
    OUT_DIR.mkdir(parents=True, exist_ok=True)
    for old in OUT_DIR.iterdir():
        if old.suffix in (".png", ".jpg", ".gray") or old.name == "cases.txt":
            old.unlink()
    cases: list[str] = []
    total = 0

    def save(name: str, data: bytes, expected: np.ndarray, bits: int, basis: str):
        nonlocal total
        (OUT_DIR / name).write_bytes(data)
        stem = name.rsplit(".", 1)[0]
        exp = np.ascontiguousarray(expected.astype("<u2"))
        (OUT_DIR / f"{stem}.gray").write_bytes(exp.tobytes())
        h, w = expected.shape
        cases.append(f"{name} {w} {h} {bits} {basis}")
        total += len(data) + exp.nbytes

    # ── PNG(직접 쓰기) ──
    png_specs = [
        # 이름, 폭, 높이, 깊이, 색 형식, 인터레이스, 필터들
        ("g1_a7", 37, 23, 1, 0, True, [0]),
        ("g2", 37, 23, 2, 0, False, [1, 2]),
        ("g4_a7", 37, 23, 4, 0, True, [4]),
        ("g8_filters", 37, 23, 8, 0, False, [0, 1, 2, 3, 4]),
        ("g8_a7", 37, 23, 8, 0, True, [3, 4]),
        ("g16", 37, 23, 16, 0, False, [4, 1]),
        ("g16_a7", 37, 23, 16, 0, True, [2, 3]),
        ("ga8", 31, 19, 8, 4, False, [1, 4]),
        ("ga16_a7", 31, 19, 16, 4, True, [4]),
        ("rgb8", 33, 21, 8, 2, False, [0, 1, 2, 3, 4]),
        ("rgb8_a7", 33, 21, 8, 2, True, [4]),
        ("rgb16", 33, 21, 16, 2, False, [3, 4]),
        ("rgba8", 29, 17, 8, 6, False, [4]),
        ("rgba16_a7", 29, 17, 16, 6, True, [1, 4]),
        ("pal1", 35, 9, 1, 3, False, [0]),
        ("pal2_a7", 35, 9, 2, 3, True, [2]),
        ("pal4", 35, 9, 4, 3, False, [1]),
        ("pal8", 35, 9, 8, 3, False, [4]),
        ("tiny_a7", 3, 2, 8, 2, True, [4]),
        ("one_px", 1, 1, 16, 0, False, [0]),
    ]
    for name, w, h, depth, ct, il, filters in png_specs:
        ch = {0: 1, 2: 3, 3: 1, 4: 2, 6: 4}[ct]
        palette = None
        trns = None
        if ct == 3:
            n = 1 << depth
            rng = rng_for(name + "/pal")
            palette = rng.integers(0, 256, size=(n, 3))
            if name == "pal8":
                g = rng.integers(0, 256, size=n)
                palette = np.stack([g, g, g], axis=1)  # 회색 팔레트
            idx = scene(name, w, h, n - 1, 1)
            arr = idx
            trns = bytes([0, 128])
        else:
            arr = scene(name, w, h, (1 << depth) - 1, ch)
            if ct == 2 and name == "rgb8":
                trns = struct.pack(">HHH", 0, 0, 0)
        png = write_png(arr, depth, ct, il, filters, palette, trns, split_idat=97 if name == "rgb8" else 0)
        exp, bits = expected_png(arr, depth, ct, palette)
        ok = pillow_matches_source(png, arr, depth, ct, palette)
        if ok is False:
            print(f"Pillow 결과가 원래 배열과 다릅니다: {name}", file=sys.stderr)
            return 1
        save(f"{name}.png", png, exp, bits, "source")

    # ── PNG(Pillow로 저장) ──
    for name, mode, w, h in [("pil_l", "L", 41, 27), ("pil_rgb", "RGB", 41, 27), ("pil_i16", "I;16", 41, 27)]:
        if mode == "I;16":
            arr = scene(name, w, h, 65535, 1)[:, :, 0]
            im = Image.fromarray(arr.astype(np.uint16))
            exp, bits = arr, 16
        elif mode == "L":
            arr = scene(name, w, h, 255, 1)[:, :, 0]
            im = Image.fromarray(arr.astype(np.uint8), "L")
            exp, bits = arr, 8
        else:
            arr = scene(name, w, h, 255, 3)
            im = Image.fromarray(arr.astype(np.uint8), "RGB")
            exp, bits = luma(arr[:, :, 0], arr[:, :, 1], arr[:, :, 2]), 8
        buf = io.BytesIO()
        im.save(buf, format="PNG", optimize=True)
        save(f"{name}.png", buf.getvalue(), exp, bits, "source")

    # ── JPEG(Pillow로 저장, Pillow로 디코드한 값이 기준) ──
    jpeg_specs = [
        # 이름, 모드, 폭, 높이, 저장 선택지
        ("jg_base", "L", 45, 29, dict(quality=90)),
        ("jg_prog", "L", 45, 29, dict(quality=75, progressive=True)),
        ("jg_q100", "L", 45, 29, dict(quality=100)),
        ("j444", "RGB", 45, 29, dict(quality=85, subsampling=0)),
        ("j422", "RGB", 45, 29, dict(quality=85, subsampling=1)),
        ("j420", "RGB", 45, 29, dict(quality=85, subsampling=2)),
        ("j420_opt", "RGB", 45, 29, dict(quality=60, subsampling=2, optimize=True)),
        ("j420_prog", "RGB", 61, 37, dict(quality=80, subsampling=2, progressive=True)),
        ("j444_prog", "RGB", 61, 37, dict(quality=92, subsampling=0, progressive=True)),
        ("j422_prog_q30", "RGB", 61, 37, dict(quality=30, subsampling=1, progressive=True)),
        ("j420_big", "RGB", 161, 117, dict(quality=88, subsampling=2)),
        ("j420_tiny", "RGB", 3, 5, dict(quality=90, subsampling=2)),
        ("j422_narrow", "RGB", 4, 9, dict(quality=90, subsampling=1)),
        ("j420_rst", "RGB", 61, 37, dict(quality=85, subsampling=2, restart_marker_blocks=3)),
        ("jg_rst_rows", "L", 61, 37, dict(quality=85, restart_marker_rows=1)),
        ("j420_prog_rst", "RGB", 61, 37, dict(quality=80, subsampling=2, progressive=True, restart_marker_blocks=5)),
    ]
    for name, mode, w, h, opts in jpeg_specs:
        if mode == "L":
            arr = scene(name, w, h, 255, 1)[:, :, 0]
            im = Image.fromarray(arr.astype(np.uint8), "L")
        else:
            arr = scene(name, w, h, 255, 3)
            im = Image.fromarray(arr.astype(np.uint8), "RGB")
        buf = io.BytesIO()
        try:
            im.save(buf, format="JPEG", **opts)
        except (TypeError, ValueError, OSError) as e:
            print(f"Pillow가 {name} 선택지를 받지 않습니다: {e}", file=sys.stderr)
            return 1
        data = buf.getvalue()
        if "restart_marker_blocks" in opts or "restart_marker_rows" in opts:
            if b"\xff\xdd" not in data:
                print(f"{name}: restart 간격 조각(DRI)이 없습니다.", file=sys.stderr)
                return 1
        save_jpeg(save, name, data)

    # SOF1(extended 허프만, 8비트): baseline 파일의 SOF0 표시만 바꾼다(디코드 결과는 같다).
    arr = scene("j420_sof1", 45, 29, 255, 3)
    buf = io.BytesIO()
    Image.fromarray(arr.astype(np.uint8), "RGB").save(buf, format="JPEG", quality=85, subsampling=2)
    data = bytearray(buf.getvalue())
    at = data.find(b"\xff\xc0")
    data[at + 1] = 0xC1
    save_jpeg(save, "j420_sof1", bytes(data), decode_from=buf.getvalue())

    header = [
        "# gen_image_fixtures.py가 만든 PNG·JPEG 디코더 시험 목록",
        f"# Pillow {PIL.__version__}, libjpeg-turbo {features.version('libjpeg_turbo')}, numpy {np.__version__}",
        "# 이름 폭 높이 비트 기준",
    ]
    (OUT_DIR / "cases.txt").write_text("\n".join(header + cases) + "\n", encoding="utf-8")
    print(f"{len(cases)}개, {total}바이트 -> {OUT_DIR}")
    if total > MAX_TOTAL_BYTES:
        print(f"고정 파일이 너무 큽니다({total}바이트).", file=sys.stderr)
        return 1
    return 0


def save_jpeg(save, name: str, data: bytes, decode_from: bytes | None = None):
    im = Image.open(io.BytesIO(decode_from if decode_from is not None else data))
    im.load()
    if im.mode == "L":
        exp = np.asarray(im, dtype=np.int64)
    else:
        rgb = np.asarray(im.convert("RGB"), dtype=np.int64)
        exp = luma(rgb[:, :, 0], rgb[:, :, 1], rgb[:, :, 2])
    save(f"{name}.jpg", data, exp, 8, "pillow")


if __name__ == "__main__":
    sys.exit(main())
