#!/usr/bin/env python3
# -*- coding: utf-8 -*-
"""pg_enc(deflate·PNG·JPEG·ZIP 인코더)의 결과를 다른 구현으로 확인한다. 개발용 도구이며 실행 파일에는 들어가지 않는다.

사용법(프로젝트 폴더에서):
    python tools/check_enc.py                  모든 확인을 돌린다(1분 안팎)
    python tools/check_enc.py --quick          큰 자료를 줄여 빨리 돌린다
    python tools/check_enc.py --write-fixtures crates/pg_enc/tests/fixtures/jpeg/ 의 기준 파일을 다시 만든다
    python tools/check_enc.py --tool <경로>     이미 빌드한 enc_tool을 쓴다(없으면 cargo로 빌드한다)

하는 일
    인코더는 crates/pg_enc/examples/enc_tool.rs(개발용 실행 파일)를 통해 부른다.
    - deflate·zlib: 파이썬 zlib으로 풀어 원문과 견주고, zlib 수준 1·6·9와 크기를 견준다.
    - PNG: Pillow와 OpenCV로 열어 화소·팔레트·투명도가 같은지 본다.
    - JPEG: Pillow로 열어 원본과의 PSNR과 크기를 같은 품질의 Pillow 인코딩과 견준다.
    - ZIP: zipfile로 검사(testzip)하고 내용을 견준다. 최소 xlsx를 만들어 openpyxl로 읽는다.
    - 기준 파일: tests/fixtures/jpeg/ 의 JPEG가 지금 인코더의 결과와 같은지, Pillow가 올바로 읽는지 본다.

필요한 모듈: numpy, Pillow, OpenCV(cv2), openpyxl. 난수는 모두 고정 시드다.
빌드 폴더는 환경 변수 CARGO_TARGET_DIR을 따른다(없으면 cargo 기본값인 target).
"""

import argparse
import io
import os
import struct
import subprocess
import sys
import tempfile
import time
import zipfile
import zlib
from pathlib import Path

import numpy as np
from PIL import Image

ROOT = Path(__file__).resolve().parent.parent
FIXTURE_DIR = ROOT / "crates" / "pg_enc" / "tests" / "fixtures" / "jpeg"
SEED = 20261127

LEVELS = ("store", "fast", "default", "best")
FILTERS = ("none", "sub", "up", "average", "paeth", "adaptive")

# 기준 파일로 둘 작은 JPEG들: (이름, 가로, 세로)
GRAY_FIXTURES = [("gray_1x1", 1, 1), ("gray_7x9", 7, 9), ("gray_8x8", 8, 8), ("gray_17x33", 17, 33), ("gray_64x48", 64, 48)]
RGB_FIXTURES = [("rgb_1x1", 1, 1), ("rgb_7x9", 7, 9), ("rgb_16x16", 16, 16), ("rgb_17x33", 17, 33), ("rgb_40x24", 40, 24)]
GRAY_QUALITIES = (30, 75, 90, 100)
RGB_QUALITIES = (75, 90)
SAMPLINGS = ("444", "420")


class Checker:
    """확인 결과를 모아 두었다가 끝에 요약한다."""

    def __init__(self):
        self.passed = 0
        self.failed = []
        self.notes = []

    def check(self, ok: bool, what: str):
        if ok:
            self.passed += 1
        else:
            self.failed.append(what)
            print(f"  [실패] {what}")

    def note(self, text: str):
        self.notes.append(text)
        print(f"  {text}")


class Tool:
    def __init__(self, exe: Path, work: Path):
        self.exe = exe
        self.work = work
        self.counter = 0

    def run(self, *args, expect_failure=False) -> str:
        r = subprocess.run([str(self.exe), *map(str, args)], capture_output=True)
        out = r.stdout.decode("utf-8", "replace")
        err = r.stderr.decode("utf-8", "replace")
        if expect_failure:
            if r.returncode == 0:
                raise RuntimeError(f"실패해야 하는 명령이 성공했습니다: {args}")
            return err
        if r.returncode != 0:
            raise RuntimeError(f"enc_tool 실패: {args}\n{err}")
        return out

    def temp(self, suffix: str) -> Path:
        self.counter += 1
        return self.work / f"t{self.counter:05d}{suffix}"

    def put(self, data: bytes, suffix=".bin") -> Path:
        p = self.temp(suffix)
        p.write_bytes(data)
        return p

    def encode(self, command: str, *args, data: bytes, suffix=".out") -> bytes:
        """`data`를 임시 파일로 써서 넘기고 결과 파일을 읽어 온다. args 안의 IN·OUT 자리에 경로가 들어간다."""
        src = self.put(data)
        dst = self.temp(suffix)
        filled = [src if a == "IN" else dst if a == "OUT" else a for a in args]
        self.run(command, *filled)
        return dst.read_bytes()

    def synth(self, kind: str, a: int, b: int, seed: int = SEED) -> bytes:
        dst = self.temp(".raw")
        self.run("synth", kind, a, b, seed, dst)
        return dst.read_bytes()

    def time_zlib(self, level: str, data: bytes, runs: int):
        src = self.put(data)
        ms, size = self.run("time", level, src, runs).split()
        return float(ms), int(size)


def find_tool(args) -> Path:
    if args.tool:
        return Path(args.tool).resolve()
    print("enc_tool을 빌드합니다(cargo build --release -p pg_enc --example enc_tool)...")
    subprocess.run(["cargo", "build", "--release", "-p", "pg_enc", "--example", "enc_tool"], cwd=ROOT, check=True)
    target = Path(os.environ.get("CARGO_TARGET_DIR", "target"))
    if not target.is_absolute():
        target = ROOT / target
    for name in ("enc_tool.exe", "enc_tool"):
        exe = target / "release" / "examples" / name
        if exe.exists():
            return exe
    raise FileNotFoundError(f"빌드한 enc_tool을 찾지 못했습니다: {target}")


def psnr(a: np.ndarray, b: np.ndarray) -> float:
    mse = float(np.mean((a.astype(np.float64) - b.astype(np.float64)) ** 2))
    return float("inf") if mse == 0 else 10 * np.log10(255.0 * 255.0 / mse)


def png_chunks(data: bytes):
    assert data[:8] == b"\x89PNG\r\n\x1a\n"
    at, out = 8, []
    while at < len(data):
        n, kind = struct.unpack(">I4s", data[at : at + 8])
        body = data[at + 8 : at + 8 + n]
        (crc,) = struct.unpack(">I", data[at + 8 + n : at + 12 + n])
        assert crc == zlib.crc32(kind + body), "PNG 청크 CRC"
        out.append((kind.decode("ascii"), body))
        at += 12 + n
    return out


def jpeg_segments(data: bytes):
    """(표시 코드, 내용) 목록과 스캔 자료를 돌려준다."""
    assert data[:2] == b"\xff\xd8"
    at, segs = 2, []
    while True:
        assert data[at] == 0xFF, f"{at}번째 바이트에 표시가 없다"
        marker = data[at + 1]
        (n,) = struct.unpack(">H", data[at + 2 : at + 4])
        segs.append((marker, data[at + 4 : at + 2 + n]))
        at += 2 + n
        if marker == 0xDA:
            break
    assert data[-2:] == b"\xff\xd9"
    return segs, data[at:-2]


def jpeg_tables(data: bytes):
    """파일에 든 양자화 표(DQT)와 Huffman 표(DHT)를 하나씩 떼어 정렬해 돌려준다. 한 구획에 여러 표가 있어도 된다."""
    tables = []
    for marker, body in jpeg_segments(data)[0]:
        if marker == 0xDB:
            # 8비트 정밀도의 표는 번호 1바이트 + 값 64바이트다.
            tables += [body[i : i + 65] for i in range(0, len(body), 65)]
        elif marker == 0xC4:
            rest = body
            while rest:
                n = 17 + sum(rest[1:17])
                tables.append(rest[:n])
                rest = rest[n:]
    return sorted(tables)


# --------------------------------------------------------------------------
# deflate / zlib
# --------------------------------------------------------------------------


def check_deflate(c: Checker, tool: Tool, quick: bool):
    print("\n== deflate·zlib ==")
    rng = np.random.default_rng(SEED)
    photo_w, photo_h = (1536, 1024) if quick else (3072, 2048)
    photo = tool.synth("photo", photo_w, photo_h)
    stored_png = tool.encode("png", "gray8", photo_w, photo_h, "IN", "OUT", "store", "adaptive", data=photo, suffix=".png")
    filtered = zlib.decompress(b"".join(body for kind, body in png_chunks(stored_png) if kind == "IDAT"))
    big = 1_500_000 if quick else 6_000_000
    sources = sorted((ROOT / "crates").rglob("*.rs")) + sorted((ROOT / "docs").glob("*.md"))
    source_text = b"".join(p.read_bytes() for p in sources)

    # (이름, 자료, 글·XML류인지)
    datasets = [
        ("빈 입력", b"", False),
        ("1바이트", b"a", False),
        ("난수 65534", rng.integers(0, 256, 65534, dtype=np.uint8).tobytes(), False),
        ("난수 65535", rng.integers(0, 256, 65535, dtype=np.uint8).tobytes(), False),
        ("난수 65536", rng.integers(0, 256, 65536, dtype=np.uint8).tobytes(), False),
        ("값 4종 난수 65535", rng.integers(0, 4, 65535, dtype=np.uint8).tobytes(), False),
        ("값 4종 난수 65537", rng.integers(0, 4, 65537, dtype=np.uint8).tobytes(), False),
        ("난수 1MiB", rng.integers(0, 256, 1 << 20, dtype=np.uint8).tobytes(), False),
        ("같은 바이트 4MiB", b"\x00" * (4 << 20), False),
        (f"보고서 글 {big}", tool.synth("text", big, 0, 7), True),
        (f"시트 XML {big}", tool.synth("xml", big, 0, 7), True),
        ("보고서 글 30KB", tool.synth("text", 30_000, 0, 8), True),
        ("시트 XML 30KB", tool.synth("xml", 30_000, 0, 8), True),
        (f"프로젝트 소스·문서 {len(source_text)}", source_text, True),
        (f"사진 원본 {photo_w}x{photo_h}", photo, False),
        ("사진의 PNG 필터 출력", filtered, False),
    ]
    print(f"  {'자료':28} {'원문':>9} | {'store':>9} {'fast':>9} {'default':>9} {'best':>9} | {'zlib1':>9} {'zlib6':>9} {'zlib9':>9} | default/zlib6")
    for name, data, texty in datasets:
        sizes = {}
        for level in LEVELS:
            z = tool.encode("zlib", level, "IN", "OUT", data=data)
            raw = tool.encode("deflate", level, "IN", "OUT", data=data)
            try:
                ok = zlib.decompress(z) == data and zlib.decompress(raw, wbits=-15) == data and z[2:-4] == raw
            except zlib.error as exc:
                ok = False
                print(f"  zlib 오류: {exc}")
            c.check(ok, f"{name} {level}: zlib으로 풀어 원문과 같아야 한다")
            sizes[level] = len(z)
        ref = {lv: len(zlib.compress(data, lv)) for lv in (1, 6, 9)}
        ratio = sizes["default"] / ref[6] if ref[6] else 1.0
        print(
            f"  {name:28} {len(data):9d} | {sizes['store']:9d} {sizes['fast']:9d} {sizes['default']:9d} {sizes['best']:9d} | "
            f"{ref[1]:9d} {ref[6]:9d} {ref[9]:9d} | {ratio * 100:6.1f}%"
        )
        if texty:
            c.check(ratio <= 1.10, f"{name}: Default가 zlib 수준 6의 110% 이내여야 한다({ratio * 100:.1f}%)")
            c.check(sizes["best"] <= sizes["default"] * 1.01, f"{name}: Best가 Default보다 커서는 안 된다")
        if name.startswith("난수") and len(data) >= 1 << 20:
            for level in LEVELS:
                over = (sizes[level] - len(data)) / len(data)
                c.check(over <= 0.001, f"{name} {level}: 늘어남이 0.1% 안쪽이어야 한다({over * 100:.3f}%)")
        if name.startswith("같은 바이트"):
            c.check(sizes["default"] < len(data) // 500, f"{name}: 아주 작아져야 한다({sizes['default']})")

    # 속도: 6MB 필터 출력을 Fast로 0.4초 안에.
    runs = 3 if quick else 7
    for level in ("fast", "default"):
        ms, size = tool.time_zlib(level, filtered, runs)
        t0 = time.perf_counter()
        ref = zlib.compress(filtered, 1 if level == "fast" else 6)
        ref_ms = (time.perf_counter() - t0) * 1000
        c.note(
            f"속도: 필터 출력 {len(filtered)}바이트를 {level}로 {ms:.1f} ms({runs}번 중 최고), {size}바이트 "
            f"(파이썬 zlib 수준 {1 if level == 'fast' else 6}: {ref_ms:.1f} ms, {len(ref)}바이트)"
        )
        if level == "fast" and not quick:
            c.check(ms <= 400.0, f"필터 출력 6MB를 Fast로 0.4초 안에 압축해야 한다({ms:.1f} ms)")
    text = tool.synth("text", big, 0, 7)
    for level in ("fast", "default", "best"):
        ms, size = tool.time_zlib(level, text, runs)
        c.note(f"속도: 보고서 글 {len(text)}바이트를 {level}로 {ms:.1f} ms, {size}바이트")


# --------------------------------------------------------------------------
# PNG
# --------------------------------------------------------------------------


def check_png(c: Checker, tool: Tool, quick: bool):
    import cv2

    print("\n== PNG ==")
    rng = np.random.default_rng(SEED + 1)
    sizes = [(1, 1), (1, 7), (7, 1), (5, 3), (16, 16), (33, 17), (100, 75)]
    kinds = [("gray8", 1, "L"), ("ga8", 2, "LA"), ("rgb8", 3, "RGB"), ("rgba8", 4, "RGBA")]
    count = 0
    for kind, channels, mode in kinds:
        for w, h in sizes:
            yy, xx = np.mgrid[0:h, 0:w]
            base = (40 + 3 * xx + 5 * yy)[..., None] + np.arange(channels)[None, None, :] * 17
            pixels = ((base + rng.integers(0, 6, (h, w, channels))) % 256).astype(np.uint8)
            data = pixels.tobytes()
            for filt in FILTERS:
                for level in ("fast", "default") if filt != "adaptive" else LEVELS:
                    png = tool.encode("png", kind, w, h, "IN", "OUT", level, filt, data=data, suffix=".png")
                    im = Image.open(io.BytesIO(png))
                    im.load()
                    ok = im.mode == mode and im.size == (w, h) and im.tobytes() == data
                    c.check(ok, f"PNG {kind} {w}x{h} {filt} {level}: Pillow가 같은 화소로 읽어야 한다")
                    names = [k for k, _ in png_chunks(png)]
                    c.check(set(names) <= {"IHDR", "IDAT", "IEND"}, f"PNG {kind}: 부가 청크가 없어야 한다({names})")
                    count += 1
            # OpenCV(libpng)로도 한 번 확인한다.
            png = tool.encode("png", kind, w, h, "IN", "OUT", "default", "adaptive", data=data, suffix=".png")
            arr = cv2.imdecode(np.frombuffer(png, np.uint8), cv2.IMREAD_UNCHANGED)
            want = pixels[..., 0] if channels == 1 else pixels
            if arr is not None and arr.ndim == 3:
                if channels == 2 and arr.shape[2] == 4:
                    # OpenCV는 회색+투명도를 BGRA로 펼쳐 준다: B=G=R=회색이어야 한다.
                    same_gray = np.array_equal(arr[..., 0], arr[..., 1]) and np.array_equal(arr[..., 0], arr[..., 2])
                    arr = np.stack([arr[..., 0], arr[..., 3]], axis=2) if same_gray else None
                elif channels == 3:
                    arr = arr[..., ::-1]
                elif channels == 4:
                    arr = arr[..., [2, 1, 0, 3]]
            c.check(arr is not None and np.array_equal(arr, want), f"PNG {kind} {w}x{h}: OpenCV가 같은 화소로 읽어야 한다")

    # 16비트 회색
    for w, h in sizes:
        samples = rng.integers(0, 65536, (h, w), dtype=np.uint16)
        samples.flat[0] = 0
        samples.flat[-1] = 65535
        data = samples.astype("<u2").tobytes()
        for filt in FILTERS:
            png = tool.encode("png", "gray16", w, h, "IN", "OUT", "default", filt, data=data, suffix=".png")
            im = Image.open(io.BytesIO(png))
            im.load()
            got = np.array(im).astype(np.uint16)
            c.check(im.mode.startswith("I") and np.array_equal(got, samples), f"PNG gray16 {w}x{h} {filt}: Pillow가 같은 값으로 읽어야 한다({im.mode})")
            count += 1
        arr = cv2.imdecode(np.frombuffer(png, np.uint8), cv2.IMREAD_UNCHANGED)
        c.check(arr is not None and arr.dtype == np.uint16 and np.array_equal(arr, samples), f"PNG gray16 {w}x{h}: OpenCV가 같은 값으로 읽어야 한다")

    # 색인: 색 수에 따른 비트 깊이, 팔레트, 투명도
    for colors, depth in [(1, 1), (2, 1), (3, 2), (4, 2), (5, 4), (16, 4), (17, 8), (256, 8)]:
        palette = rng.integers(0, 256, (colors, 3), dtype=np.uint8)
        alpha = rng.integers(0, 256, colors, dtype=np.uint8)
        alpha[colors // 2 :] = 255
        for w, h in [(1, 1), (7, 3), (9, 5), (33, 17), (100, 75)]:
            indices = rng.integers(0, colors, (h, w), dtype=np.uint8)
            for with_alpha in (False, True):
                pal_path = tool.put(palette.tobytes())
                alpha_path = tool.put(alpha.tobytes()) if with_alpha else "-"
                png = tool.encode("png-indexed", w, h, "IN", pal_path, alpha_path, "OUT", "default", data=indices.tobytes(), suffix=".png")
                chunks = png_chunks(png)
                ihdr = dict(chunks)["IHDR"]
                c.check(ihdr[8] == depth and ihdr[9] == 3, f"PNG 색인 {colors}색: 비트 깊이 {depth}여야 한다(실제 {ihdr[8]})")
                im = Image.open(io.BytesIO(png))
                im.load()
                want_rgba = np.concatenate([palette[indices], (alpha if with_alpha else np.full(colors, 255, np.uint8))[indices][..., None]], axis=2)
                got_rgba = np.array(im.convert("RGBA"))
                c.check(im.mode == "P" and np.array_equal(got_rgba, want_rgba), f"PNG 색인 {colors}색 {w}x{h} 투명도={with_alpha}: Pillow가 같은 색으로 읽어야 한다")
                names = [k for k, _ in chunks]
                c.check(set(names) <= {"IHDR", "PLTE", "tRNS", "IDAT", "IEND"}, f"PNG 색인: 부가 청크가 없어야 한다({names})")
                count += 1
    c.note(f"작은 PNG {count}개를 Pillow로 확인했다")

    # 큰 영상: 사진류와 경계 마스크
    w, h = (1536, 1024) if quick else (3072, 2048)
    photo = tool.synth("photo", w, h)
    ref = Image.frombytes("L", (w, h), photo)
    for level in ("fast", "default"):
        png = tool.encode("png", "gray8", w, h, "IN", "OUT", level, "adaptive", data=photo, suffix=".png")
        im = Image.open(io.BytesIO(png))
        c.check(im.tobytes() == photo, f"PNG 사진류 {w}x{h} {level}: Pillow가 같은 화소로 읽어야 한다")
        c.note(f"사진류 {w}x{h} 회색 PNG({level}, adaptive): {len(png)}바이트")
    for label, kwargs in (("기본", {}), ("optimize", {"optimize": True})):
        buf = io.BytesIO()
        ref.save(buf, "PNG", **kwargs)
        c.note(f"  (Pillow {label}: {buf.tell()}바이트)")

    palette = np.array([[0, 0, 0], [230, 40, 30]], np.uint8)
    for kind, label in (("mask", "grain 약 96화소"), ("mask-sparse", "grain 약 256화소")):
        mask = tool.synth(kind, w, h)
        marr = np.frombuffer(mask, np.uint8).reshape(h, w)
        boundary = int(marr.sum())
        sizes_by_level = {}
        for level in ("fast", "default", "best"):
            png = tool.encode("png-indexed", w, h, "IN", tool.put(palette.tobytes()), tool.put(b"\x00"), "OUT", level, data=mask, suffix=".png")
            im = Image.open(io.BytesIO(png))
            ok = im.mode == "P" and np.array_equal(np.array(im), marr) and dict(png_chunks(png))["IHDR"][8] == 1
            c.check(ok, f"PNG 경계 마스크({label}) {level}: 1비트 색인으로 같은 화소여야 한다")
            rgba = np.array(im.convert("RGBA"))
            c.check(bool((rgba[..., 3] == marr * 255).all()), f"PNG 경계 마스크({label}) {level}: 바탕은 투명, 경계는 불투명이어야 한다")
            sizes_by_level[level] = len(png)
        buf = io.BytesIO()
        Image.frombytes("L", (w, h), (marr * 255).tobytes()).convert("1").save(buf, "PNG", optimize=True)
        # 같은 행 자료(행마다 필터 바이트 0 + 1비트로 묶은 화소)를 zlib으로 압축한 크기. PNG 포장은 100바이트쯤 더 든다.
        rows = np.concatenate([np.zeros((h, 1), np.uint8), np.packbits(marr, axis=1)], axis=1).tobytes()
        z6, z9 = len(zlib.compress(rows, 6)), len(zlib.compress(rows, 9))
        c.note(
            f"경계 마스크 {w}x{h}({label}, 경계 화소 {boundary}개) 1비트 색인 PNG: "
            f"fast {sizes_by_level['fast']}, default {sizes_by_level['default']}, best {sizes_by_level['best']}바이트 "
            f"(같은 행 자료의 zlib 수준 6: {z6}, 수준 9: {z9}, Pillow 1비트 optimize: {buf.tell()}바이트)"
        )
        c.check(sizes_by_level["default"] <= w * h * 3 // 100, f"경계 마스크({label}): 8비트 원본의 3% 이하여야 한다")
        c.check(sizes_by_level["default"] <= z6 * 1.10 + 200, f"경계 마스크({label}): Default가 zlib 수준 6의 110% 이내여야 한다")
        c.check(sizes_by_level["best"] <= z9 * 1.10 + 200, f"경계 마스크({label}): Best가 zlib 수준 9의 110% 이내여야 한다")
        c.check(sizes_by_level["best"] <= buf.tell() * 1.10, f"경계 마스크({label}): Best가 Pillow 1비트 optimize의 110% 이내여야 한다")


# --------------------------------------------------------------------------
# JPEG
# --------------------------------------------------------------------------


def pillow_jpeg(pixels: np.ndarray, quality: int, sampling=None) -> bytes:
    buf = io.BytesIO()
    h, w = pixels.shape[:2]
    if pixels.ndim == 2:
        Image.frombytes("L", (w, h), pixels.tobytes()).save(buf, "JPEG", quality=quality)
    else:
        Image.frombytes("RGB", (w, h), pixels.tobytes()).save(buf, "JPEG", quality=quality, subsampling={"444": 0, "420": 2}[sampling])
    return buf.getvalue()


def compare_jpeg(c: Checker, name: str, mine: bytes, pixels: np.ndarray, quality: int, sampling=None):
    """내 JPEG를 Pillow로 풀어 같은 품질의 Pillow 인코딩과 PSNR·크기를 견준다. (PSNR, Pillow PSNR, 바이트 동일 여부)"""
    import cv2

    theirs = pillow_jpeg(pixels, quality, sampling)
    try:
        im = Image.open(io.BytesIO(mine))
        im.load()
    except Exception as exc:  # noqa: BLE001 - 어떤 오류든 실패로 적는다
        c.check(False, f"JPEG {name}: Pillow가 열지 못했다({exc})")
        return None
    want_mode = "L" if pixels.ndim == 2 else "RGB"
    c.check(im.mode == want_mode and im.size == (pixels.shape[1], pixels.shape[0]), f"JPEG {name}: 크기와 색 구성({im.mode} {im.size})")
    got = np.array(im)
    ref = np.array(Image.open(io.BytesIO(theirs)))
    p_mine, p_theirs = psnr(got, pixels), psnr(ref, pixels)
    if np.isinf(p_mine) or np.isinf(p_theirs):
        # 한쪽이 원본과 완전히 같으면(무한대) 차이를 잴 수 없다. 내 것이 Pillow보다 나쁘지만 않으면 된다.
        close = bool(p_mine >= p_theirs)
    else:
        close = abs(p_mine - p_theirs) <= 0.5
    c.check(close, f"JPEG {name}: PSNR이 Pillow와 0.5dB 안쪽이어야 한다(내 것 {p_mine:.2f}, Pillow {p_theirs:.2f})")
    c.check(len(mine) <= len(theirs) * 1.30, f"JPEG {name}: 크기가 Pillow의 130% 이내여야 한다({len(mine)} / {len(theirs)})")
    # 표가 표준 그대로인지: Pillow(libjpeg)의 DQT·DHT와 같아야 한다.
    c.check(jpeg_tables(mine) == jpeg_tables(theirs), f"JPEG {name}: 양자화 표와 Huffman 표가 Pillow(libjpeg)와 같아야 한다")
    # OpenCV로도 열린다.
    arr = cv2.imdecode(np.frombuffer(mine, np.uint8), cv2.IMREAD_UNCHANGED)
    c.check(arr is not None and arr.shape[:2] == pixels.shape[:2], f"JPEG {name}: OpenCV가 열어야 한다")
    return p_mine, p_theirs, mine == theirs, len(mine), len(theirs)


def check_jpeg(c: Checker, tool: Tool, quick: bool):
    print("\n== JPEG ==")
    big_w, big_h = 1024, 768
    photo = np.frombuffer(tool.synth("photo", big_w, big_h), np.uint8).reshape(big_h, big_w)
    overlay = np.frombuffer(tool.synth("overlay", big_w, big_h), np.uint8).reshape(big_h, big_w, 3)
    yy, xx = np.mgrid[0:big_h, 0:big_w]
    colorful = np.stack([(xx * 255 // big_w), (yy * 255 // big_h), ((xx + yy) * 255 // (big_w + big_h))], axis=2).astype(np.uint8)
    colorful = np.clip(colorful.astype(np.int16) + np.random.default_rng(SEED + 2).integers(-6, 7, colorful.shape), 0, 255).astype(np.uint8)

    # 8·16의 배수가 아닌 크기(가장자리 복제와 MCU 채움이 쓰이는 크기)를 여럿 넣는다.
    sizes = [(1, 1), (7, 9), (8, 8), (17, 33), (101, 75), (250, 131), (big_w, big_h)]
    identical = total = 0
    print(f"  {'회색':16} {'품질':>4} {'내 크기':>9} {'Pillow':>9} {'내 PSNR':>8} {'Pillow':>8} 같은 바이트")
    for w, h in sizes:
        pixels = np.ascontiguousarray(photo[:h, :w])
        for q in (30, 75, 90, 100):
            mine = tool.encode("jpeg-gray", w, h, "IN", q, "OUT", data=pixels.tobytes(), suffix=".jpg")
            r = compare_jpeg(c, f"회색 {w}x{h} q{q}", mine, pixels, q)
            if r:
                total += 1
                identical += r[2]
                print(f"  {f'{w}x{h}':16} {q:4d} {r[3]:9d} {r[4]:9d} {r[0]:8.2f} {r[1]:8.2f} {'예' if r[2] else '아니오'}")
    c.note(f"회색 JPEG {total}개 가운데 {identical}개가 Pillow(libjpeg-turbo) 출력과 바이트까지 같다")

    identical = total = 0
    print(f"  {'RGB':16} {'품질':>4} {'내 크기':>9} {'Pillow':>9} {'내 PSNR':>8} {'Pillow':>8} 같은 바이트")
    for label, source in (("겹침 그림", overlay), ("색 기울기", colorful)):
        for w, h in [(1, 1), (7, 9), (8, 8), (16, 16), (17, 33), (33, 17), (101, 75), (250, 131), (1023, 767), (big_w, big_h)]:
            pixels = np.ascontiguousarray(source[:h, :w])
            for q in (30, 75, 90, 100):
                for sampling in SAMPLINGS:
                    mine = tool.encode("jpeg-rgb", w, h, "IN", q, sampling, "OUT", data=pixels.tobytes(), suffix=".jpg")
                    r = compare_jpeg(c, f"RGB {label} {w}x{h} q{q} {sampling}", mine, pixels, q, sampling)
                    if r:
                        total += 1
                        identical += r[2]
                        if (w, h) == (big_w, big_h):
                            print(f"  {f'{label} {sampling}':16} {q:4d} {r[3]:9d} {r[4]:9d} {r[0]:8.2f} {r[1]:8.2f} {'예' if r[2] else '아니오'}")
    c.note(f"RGB JPEG {total}개 가운데 {identical}개가 Pillow(libjpeg-turbo) 출력과 바이트까지 같다")

    if not quick:
        w, h = 3072, 2048
        big = np.frombuffer(tool.synth("photo", w, h), np.uint8).reshape(h, w)
        for q in (75, 90):
            mine = tool.encode("jpeg-gray", w, h, "IN", q, "OUT", data=big.tobytes(), suffix=".jpg")
            r = compare_jpeg(c, f"회색 {w}x{h} q{q}", mine, big, q)
            if r:
                c.note(f"사진류 {w}x{h} 회색 JPEG 품질 {q}: {r[3]}바이트, PSNR {r[0]:.2f} dB (Pillow {r[4]}바이트, {r[1]:.2f} dB, 같은 바이트: {'예' if r[2] else '아니오'})")

    # 범위를 벗어난 인자는 오류로 끝난다.
    src = tool.put(b"\x00")
    for bad in (0, 101):
        err = tool.run("jpeg-gray", 1, 1, src, bad, tool.temp(".jpg"), expect_failure=True)
        c.check("품질" in err, f"JPEG 품질 {bad}: 한국어 오류가 나와야 한다({err.strip()})")


# --------------------------------------------------------------------------
# ZIP
# --------------------------------------------------------------------------

XLSX_PARTS = [
    (
        "[Content_Types].xml",
        '<?xml version="1.0" encoding="UTF-8" standalone="yes"?>\n'
        '<Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types">'
        '<Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/>'
        '<Default Extension="xml" ContentType="application/xml"/>'
        '<Override PartName="/xl/workbook.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.sheet.main+xml"/>'
        '<Override PartName="/xl/worksheets/sheet1.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.worksheet+xml"/>'
        "</Types>",
    ),
    (
        "_rels/.rels",
        '<?xml version="1.0" encoding="UTF-8" standalone="yes"?>\n'
        '<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">'
        '<Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument" Target="xl/workbook.xml"/>'
        "</Relationships>",
    ),
    (
        "xl/workbook.xml",
        '<?xml version="1.0" encoding="UTF-8" standalone="yes"?>\n'
        '<workbook xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main" '
        'xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships">'
        '<sheets><sheet name="조건 요약" sheetId="1" r:id="rId1"/></sheets></workbook>',
    ),
    (
        "xl/_rels/workbook.xml.rels",
        '<?xml version="1.0" encoding="UTF-8" standalone="yes"?>\n'
        '<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">'
        '<Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/worksheet" Target="worksheets/sheet1.xml"/>'
        "</Relationships>",
    ),
    (
        "xl/worksheets/sheet1.xml",
        '<?xml version="1.0" encoding="UTF-8" standalone="yes"?>\n'
        '<worksheet xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main"><sheetData>'
        '<row r="1"><c r="A1" t="inlineStr"><is><t>조건</t></is></c><c r="B1" t="inlineStr"><is><t>평균 절편 길이 (nm)</t></is></c><c r="C1" t="inlineStr"><is><t>grain 수</t></is></c></row>'
        '<row r="2"><c r="A2" t="inlineStr"><is><t>기준</t></is></c><c r="B2"><v>123.456</v></c><c r="C2"><v>87</v></c></row>'
        '<row r="3"><c r="A3" t="inlineStr"><is><t>조건 A</t></is></c><c r="B3"><v>98.7</v></c><c r="C3"><v>112</v></c></row>'
        "</sheetData></worksheet>",
    ),
]


def make_zip(tool: Tool, entries) -> bytes:
    """entries: (방식, 이름, 내용) 목록."""
    lines = []
    for method, name, data in entries:
        lines.append(f"{method}\t{name}\t{tool.put(data)}")
    listing = tool.put(("\n".join(lines) + "\n").encode("utf-8") if lines else b"", ".txt")
    out = tool.temp(".zip")
    tool.run("zip", listing, out)
    return out.read_bytes()


def check_zip(c: Checker, tool: Tool, quick: bool):
    import openpyxl

    print("\n== ZIP ==")
    rng = np.random.default_rng(SEED + 3)
    text = tool.synth("text", 200_000, 0, 9)
    entries = [
        ("deflate", "[Content_Types].xml", XLSX_PARTS[0][1].encode("utf-8")),
        ("stored", "그대로/한글 이름.txt", "가나다라마바사\n".encode("utf-8") * 50),
        ("deflate", "압축/보고서 글.txt", text),
        ("deflate", "압축/난수.bin", rng.integers(0, 256, 70_000, dtype=np.uint8).tobytes()),
        ("deflate", "빈 파일", b""),
        ("stored", "빈 파일 2", b""),
        ("stored", "폴더/", b""),
        ("deflate", "a/b/c/d/깊은 경로.xml", tool.synth("xml", 50_000, 0, 9)),
        ("stored", "with space & symbols (1).bin", bytes(range(256)) * 4),
    ]
    data = make_zip(tool, entries)
    with zipfile.ZipFile(io.BytesIO(data)) as zf:
        c.check(zf.testzip() is None, "ZIP: testzip에 문제가 없어야 한다")
        infos = zf.infolist()
        c.check([i.filename for i in infos] == [e[1] for e in entries], "ZIP: 이름과 순서가 넣은 그대로여야 한다")
        c.check(infos[0].header_offset == 0, "ZIP: 첫 항목이 파일 맨 앞에 있어야 한다")
        for info, (method, name, body) in zip(infos, entries):
            c.check(zf.read(info) == body, f"ZIP {name}: 내용이 같아야 한다")
            c.check(info.date_time == (1980, 1, 1, 0, 0, 0), f"ZIP {name}: 시각이 1980-01-01 00:00:00이어야 한다({info.date_time})")
            c.check(info.flag_bits == 0x800, f"ZIP {name}: 비트 표시는 UTF-8(0x800)뿐이어야 한다({info.flag_bits:#x})")
            c.check(info.CRC == zlib.crc32(body) and info.file_size == len(body), f"ZIP {name}: CRC-32와 크기")
            c.check(info.extra == b"" and info.comment == b"", f"ZIP {name}: 추가 필드와 주석이 없어야 한다")
            if method == "stored":
                c.check(info.compress_type == zipfile.ZIP_STORED, f"ZIP {name}: Stored여야 한다")
            else:
                # 줄지 않는 내용은 Stored로 담는다.
                shrinks = len(zlib.compress(body, 6)) - 6 < len(body)
                want = zipfile.ZIP_DEFLATED if shrinks else zipfile.ZIP_STORED
                c.check(info.compress_type == want, f"ZIP {name}: 방식({info.compress_type})")
        c.check(zf.comment == b"", "ZIP: 주석이 없어야 한다")
    c.note(f"항목 {len(entries)}개짜리 ZIP {len(data)}바이트를 zipfile로 확인했다")
    c.check(make_zip(tool, entries) == data, "ZIP: 같은 내용이면 같은 바이트여야 한다")

    with zipfile.ZipFile(io.BytesIO(make_zip(tool, []))) as zf:
        c.check(zf.namelist() == [] and zf.testzip() is None, "ZIP: 빈 ZIP도 열려야 한다")

    # 잘못된 이름은 오류.
    body = tool.put(b"x")
    for bad in ("a\\b.txt", "/abs.txt"):
        listing = tool.put(f"stored\t{bad}\t{body}\n".encode("utf-8"), ".txt")
        err = tool.run("zip", listing, tool.temp(".zip"), expect_failure=True)
        c.check("오류" in err, f"ZIP 이름 {bad!r}: 오류가 나와야 한다")
    listing = tool.put(f"stored\tdup.txt\t{body}\nstored\tdup.txt\t{body}\n".encode("utf-8"), ".txt")
    err = tool.run("zip", listing, tool.temp(".zip"), expect_failure=True)
    c.check("같은 이름" in err, f"ZIP 중복 이름: 오류가 나와야 한다({err.strip()})")

    # 항목 수 한도: 65535개까지 되고 65536개는 오류.
    out = tool.temp(".zip")
    tool.run("zip-many", 65535, out)
    with zipfile.ZipFile(out) as zf:
        names = zf.namelist()
        c.check(len(names) == 65535 and len(set(names)) == 65535, f"ZIP: 65535개 항목이 모두 읽혀야 한다({len(names)})")
        ok = True
        for i in (0, 1, 2, 999, 1000, 32767, 65533, 65534):
            ok &= zf.read(names[i]) == f"항목 {i}의 내용\n".encode("utf-8")
        c.check(ok, "ZIP: 65535개짜리의 내용 표본이 같아야 한다")
        if not quick:
            c.check(zf.testzip() is None, "ZIP: 65535개짜리 testzip에 문제가 없어야 한다")
    err = tool.run("zip-many", 65536, tool.temp(".zip"), expect_failure=True)
    c.check("65535" in err and "ZIP64" in err, f"ZIP: 65536개는 오류여야 한다({err.strip()})")

    # 최소 xlsx: 첫 항목이 [Content_Types].xml이고 openpyxl이 값을 읽는다.
    xlsx = make_zip(tool, [("deflate", name, body.encode("utf-8")) for name, body in XLSX_PARTS])
    with zipfile.ZipFile(io.BytesIO(xlsx)) as zf:
        c.check(zf.namelist()[0] == "[Content_Types].xml" and zf.testzip() is None, "xlsx: 첫 항목이 [Content_Types].xml이어야 한다")
    wb = openpyxl.load_workbook(io.BytesIO(xlsx))
    ws = wb["조건 요약"]
    got = [[cell.value for cell in row] for row in ws.iter_rows()]
    want = [["조건", "평균 절편 길이 (nm)", "grain 수"], ["기준", 123.456, 87], ["조건 A", 98.7, 112]]
    c.check(got == want, f"xlsx: openpyxl이 읽은 값이 같아야 한다({got})")
    c.note(f"최소 xlsx {len(xlsx)}바이트를 openpyxl {openpyxl.__version__}로 읽었다")
    return xlsx


# --------------------------------------------------------------------------
# 기준 파일
# --------------------------------------------------------------------------


def fixture_inputs():
    """기준 파일의 원본 화소. 이름마다 고정 시드로 만든다."""
    out = {}
    for name, w, h in GRAY_FIXTURES:
        g = np.random.default_rng([SEED, zlib.crc32(name.encode())])
        yy, xx = np.mgrid[0:h, 0:w]
        img = 110 + 60 * np.sin(xx / 5.0) + 40 * np.cos(yy / 7.0) + g.integers(-12, 13, (h, w))
        if w >= 8 and h >= 8:
            img[h // 3 : h // 2, w // 4 : w // 2] = 235
            img[0, 0], img[-1, -1] = 0, 255
        out[name] = np.clip(img, 0, 255).astype(np.uint8)
    for name, w, h in RGB_FIXTURES:
        g = np.random.default_rng([SEED, zlib.crc32(name.encode())])
        yy, xx = np.mgrid[0:h, 0:w]
        img = np.stack([90 + 9 * xx, 60 + 7 * yy, 200 - 4 * (xx + yy)], axis=2) + g.integers(-10, 11, (h, w, 3))
        if w >= 8 and h >= 8:
            img[h // 2, :, :] = (230, 40, 30)
            img[:, w // 3, :] = (20, 220, 60)
        out[name] = np.clip(img, 0, 255).astype(np.uint8)
    return out


def fixture_plan():
    """(원본 이름, 가로, 세로, 품질, 표본 방식 또는 None, JPEG 파일 이름)"""
    plan = []
    for name, w, h in GRAY_FIXTURES:
        for q in GRAY_QUALITIES:
            plan.append((name, w, h, q, None, f"{name}_q{q}.jpg"))
    for name, w, h in RGB_FIXTURES:
        for q in RGB_QUALITIES:
            for s in SAMPLINGS:
                plan.append((name, w, h, q, s, f"{name}_q{q}_{s}.jpg"))
    return plan


def encode_fixture(tool: Tool, pixels: np.ndarray, w, h, q, sampling) -> bytes:
    if sampling is None:
        return tool.encode("jpeg-gray", w, h, "IN", q, "OUT", data=pixels.tobytes(), suffix=".jpg")
    return tool.encode("jpeg-rgb", w, h, "IN", q, sampling, "OUT", data=pixels.tobytes(), suffix=".jpg")


def stored_fixture_inputs(c: Checker):
    """기준 폴더에 저장된 원본 화소를 읽는다. 없거나 길이가 다르면 실패로 적고 None을 돌려준다."""
    out = {}
    for group, channels in ((GRAY_FIXTURES, 1), (RGB_FIXTURES, 3)):
        for name, w, h in group:
            path = FIXTURE_DIR / f"{name}.raw"
            data = path.read_bytes() if path.exists() else b""
            if len(data) != w * h * channels:
                c.check(False, f"기준 원본 {name}.raw가 없거나 길이가 다르다({len(data)}바이트). --write-fixtures로 다시 만든다")
                return None
            shape = (h, w) if channels == 1 else (h, w, 3)
            out[name] = np.frombuffer(data, np.uint8).reshape(shape)
    return out


def check_fixtures(c: Checker, tool: Tool, write: bool):
    print("\n== 기준 파일(tests/fixtures/jpeg) ==")
    if write:
        inputs = fixture_inputs()
        FIXTURE_DIR.mkdir(parents=True, exist_ok=True)
        for old in FIXTURE_DIR.iterdir():
            if old.suffix in (".raw", ".jpg") or old.name == "MANIFEST.txt":
                old.unlink()
        for name, pixels in inputs.items():
            (FIXTURE_DIR / f"{name}.raw").write_bytes(pixels.tobytes())
    else:
        # 확인할 때는 저장된 원본을 쓴다(numpy 판이 달라 합성 결과가 바뀌어도 기준 파일의 뜻은 그대로다).
        inputs = stored_fixture_inputs(c)
        if inputs is None:
            return
    total = 0
    lines = [
        "# pg_enc JPEG 기준 파일 목록. tools/check_enc.py --write-fixtures 가 만든다(손으로 고치지 않는다).",
        "# 열: JPEG파일 원본파일 가로 세로 품질 표본방식(회색은 -) 바이트수 CRC32(16진)",
        "# 원본파일은 회색이면 화소당 1바이트, RGB면 화소당 3바이트의 행 우선 화소다.",
    ]
    for name, w, h, q, sampling, jpg_name in fixture_plan():
        pixels = inputs[name]
        mine = encode_fixture(tool, pixels, w, h, q, sampling)
        r = compare_jpeg(c, f"기준 {jpg_name}", mine, pixels, q, sampling)
        path = FIXTURE_DIR / jpg_name
        if write:
            if r is not None:
                path.write_bytes(mine)
        else:
            c.check(path.exists() and path.read_bytes() == mine, f"기준 {jpg_name}: 지금 인코더의 결과와 바이트까지 같아야 한다")
        total += len(mine)
        lines.append(f"{jpg_name} {name}.raw {w} {h} {q} {sampling or '-'} {len(mine)} {zlib.crc32(mine):08x}")
    if write:
        (FIXTURE_DIR / "MANIFEST.txt").write_text("\n".join(lines) + "\n", encoding="utf-8", newline="\n")
        size = sum(p.stat().st_size for p in FIXTURE_DIR.iterdir())
        c.note(f"기준 파일을 다시 썼다: {FIXTURE_DIR} (모두 {size}바이트)")
    else:
        manifest = FIXTURE_DIR / "MANIFEST.txt"
        c.check(manifest.exists() and manifest.read_text(encoding="utf-8") == "\n".join(lines) + "\n", "기준 파일 목록(MANIFEST.txt)이 지금 결과와 같아야 한다")
        c.note(f"기준 JPEG {len(fixture_plan())}개(모두 {total}바이트)를 확인했다")


def main() -> int:
    parser = argparse.ArgumentParser(description="pg_enc 인코더의 결과를 zlib·Pillow·OpenCV·zipfile·openpyxl로 확인한다.")
    parser.add_argument("--tool", help="이미 빌드한 enc_tool 실행 파일 경로")
    parser.add_argument("--quick", action="store_true", help="큰 자료를 줄여 빨리 돌린다")
    parser.add_argument("--write-fixtures", action="store_true", help="tests/fixtures/jpeg 의 기준 파일을 다시 만든다")
    parser.add_argument("--save-xlsx", help="확인에 쓴 최소 xlsx를 이 경로에 남긴다(Excel로 직접 열어 볼 때)")
    args = parser.parse_args()
    if hasattr(sys.stdout, "reconfigure"):
        sys.stdout.reconfigure(encoding="utf-8")

    exe = find_tool(args)
    import cv2
    import openpyxl
    import PIL

    print(f"도구: {exe}")
    print(f"환경: Python {sys.version.split()[0]}, zlib {zlib.ZLIB_RUNTIME_VERSION}, numpy {np.__version__}, Pillow {PIL.__version__}, OpenCV {cv2.__version__}, openpyxl {openpyxl.__version__}")
    c = Checker()
    started = time.perf_counter()
    with tempfile.TemporaryDirectory(prefix="pg_enc_check_") as tmp:
        tool = Tool(exe, Path(tmp))
        if args.write_fixtures:
            check_fixtures(c, tool, write=True)
        else:
            check_deflate(c, tool, args.quick)
            check_png(c, tool, args.quick)
            check_jpeg(c, tool, args.quick)
            xlsx = check_zip(c, tool, args.quick)
            if args.save_xlsx:
                Path(args.save_xlsx).write_bytes(xlsx)
                c.note(f"최소 xlsx를 남겼다: {args.save_xlsx}")
            check_fixtures(c, tool, write=False)

    print(f"\n== 요약 ({time.perf_counter() - started:.0f}초) ==")
    for note in c.notes:
        print(f"  {note}")
    print(f"통과 {c.passed}건, 실패 {len(c.failed)}건")
    for what in c.failed:
        print(f"  [실패] {what}")
    return 1 if c.failed else 0


if __name__ == "__main__":
    sys.exit(main())
