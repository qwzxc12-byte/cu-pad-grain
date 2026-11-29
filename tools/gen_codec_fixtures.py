#!/usr/bin/env python3
# -*- coding: utf-8 -*-
"""pg_codec 검증용 기준 자료를 만든다. 개발용 도구이며 실행 파일에는 들어가지 않는다.

사용법:
    python tools/gen_codec_fixtures.py

결과는 crates/pg_codec/tests/fixtures/ 아래에 생긴다.
    <이름>.bin            압축된 입력
    <원문>.raw            기대 출력(여러 입력이 같은 기대 출력을 함께 쓴다)
    MANIFEST.txt          목록: 이름, 종류, 입력 길이, 출력 길이, 출력 CRC-32, 기대 출력 파일
    zlib_mutations.txt    zlib·deflate 입력을 조금 망가뜨렸을 때 zlib이 내린 판정(통과/손상/잘림)

필요한 모듈: zlib(표준), numpy, Pillow(libtiff 포함), tifffile.
난수는 모두 고정 시드라서 같은 환경에서 다시 돌리면 같은 파일이 나온다.
"""

import random
import sys
import tempfile
import zlib
from pathlib import Path

import numpy as np
import PIL
import tifffile
from PIL import Image, features

SEED = 20261127
ROOT = Path(__file__).resolve().parent.parent
OUT_DIR = ROOT / "crates" / "pg_codec" / "tests" / "fixtures"
MAX_TOTAL_BYTES = 2 * 1024 * 1024


def rng_for(tag: str) -> np.random.Generator:
    """이름표마다 따로 노는 고정 시드 난수."""
    return np.random.default_rng([SEED, zlib.crc32(tag.encode("utf-8"))])


# --------------------------------------------------------------------------
# 원문 자료
# --------------------------------------------------------------------------

KOREAN_SENTENCES = [
    "FIB 이온 채널링 콘트라스트로 찍은 Cu pad 단면에서 grain 경계를 찾는다.",
    "평균 절편 길이는 ASTM E112와 E1382의 절편법으로 구한다.",
    "CASE 1은 스테이지 기울기 52°에서 정면으로 본 이미지이고 가로와 세로 길이를 그대로 쓴다.",
    "CASE 2는 스테이지 기울기 0°에서 비스듬히 본 이미지라서 세로만 1/sin 52°만큼 늘린다.",
    "장비 정보가 빠진 TIFF는 픽셀 크기를 nm/px로 직접 입력받는다.",
    "접합된 pad 한 쌍은 양옆 절연막의 접합선으로 위 pad와 아래 pad를 나눈다.",
    "같은 입력과 설정이면 올리는 순서를 바꿔도 결과가 같아야 한다.",
    "회사 이미지는 PC 밖으로 나가지 않고 서버는 127.0.0.1에만 묶인다.",
    "보고서는 HTML 한 파일과 Excel 시트로 나오며 두 곳의 수치가 같다.",
    "16비트 TIFF는 백분위 창으로 한 번 8비트로 바꾼 뒤에 분석한다.",
    "쌍정 경계를 grain 경계로 셀지는 설정에서 고를 수 있다.",
    "pad 폭이 CD와 많이 다르면 분석 영역을 눈으로 확인하라고 알린다.",
    "압축된 스트립은 LZW, PackBits, Deflate 가운데 하나로 풀린다.",
    "잘못된 입력을 만나도 프로그램이 멈추지 않고 무엇이 잘못됐는지 알려 준다.",
    "가나다라마바사 아자차카타파하, 그리고 0123456789.",
]


def make_korean() -> bytes:
    r = random.Random(SEED + 1)
    parts = []
    for i in range(330):
        s = r.choice(KOREAN_SENTENCES)
        if r.random() < 0.35:
            s += f" (시료 {r.randrange(1, 40)}번, die {r.randrange(1, 9)}, {r.randrange(50, 999)} nm)"
        parts.append(s)
        parts.append("\n" if i % 4 == 3 else " ")
    return "".join(parts).encode("utf-8")


def make_repeat() -> bytes:
    """반복이 많은 자료: 거리 1·2·3·4의 겹치는 복사, 최대 길이 258 복사, 긴 주기 반복."""
    g = rng_for("repeat")
    pattern300 = g.integers(0, 256, 300, dtype=np.uint8).tobytes()
    parts = [
        b"A" * 9000,
        b"ab" * 4000,
        b"abc" * 3000,
        b"wxyz" * 1500,
        bytes(range(256)) * 20,
        b"\x00" * 7000,
        pattern300 * 30,
        b"\xff" * 259,
        b"Q",
        b"\xff" * 258,
        b"0123456789" * 700,
        b"\x01\x02" * 129 + b"\x03",
    ]
    return b"".join(parts)


def make_random(n: int = 20000) -> bytes:
    return rng_for("random").integers(0, 256, n, dtype=np.uint8).tobytes()


def make_cross64k() -> bytes:
    """64KB 경계를 넘는 자료. 먼 거리(약 32500) 복사와 여러 블록이 나오게 만든다."""
    g = rng_for("cross64k")
    unique = g.integers(0, 256, 3000, dtype=np.uint8).tobytes()
    # 글자 16종이 치우친 비율로 나오는 자료(Huffman 위주로 압축된다).
    alphabet = np.frombuffer(b"etaoinshrdlu \n.,", dtype=np.uint8)
    weights = np.array([12, 9, 8, 8, 7, 7, 6, 6, 6, 4, 4, 3, 14, 2, 2, 2], dtype=np.float64)
    weights /= weights.sum()
    filler = alphabet[g.choice(16, size=29500, p=weights)].tobytes()
    # 부드러운 경사 + 약한 잡음(영상 줄과 비슷한 자료).
    x = np.arange(20000)
    ramp = (120 + 60 * np.sin(x / 97.0) + g.integers(-2, 3, 20000)).astype(np.uint8).tobytes()
    parts = [unique, filler, unique, ramp, unique, b"\x00" * 3000, make_korean()[:6000]]
    data = b"".join(parts)
    data += bytes((i * 7 + 3) & 0xFF for i in range(70000 - len(data)))
    assert len(data) == 70000
    return data


def make_big() -> bytes:
    """원문이 1MB를 넘는 큰 자료: grain처럼 조각난 8비트 합성 영상(1200x1000)."""
    g = rng_for("big")
    width, height, grains = 1200, 1000, 260
    sx = g.uniform(0, width, grains)
    sy = g.uniform(0, height, grains)
    level = g.integers(40, 216, grains)
    img = np.empty((height, width), dtype=np.uint8)
    xs = np.arange(width, dtype=np.float64)
    for y0 in range(0, height, 50):
        ys = np.arange(y0, min(y0 + 50, height), dtype=np.float64)
        d2 = (xs[None, :, None] - sx[None, None, :]) ** 2 + (ys[:, None, None] - sy[None, None, :]) ** 2
        img[y0 : y0 + len(ys)] = level[np.argmin(d2, axis=2)]
    # 위쪽 250줄은 잡음이 많고(글자 위주로 압축된다), 나머지는 잡음이 드물다(복사 위주로 압축된다).
    steps = np.array([-2, -1, 0, 1, 2])
    noise = g.choice(steps, size=img.shape, p=[0.004, 0.026, 0.94, 0.026, 0.004])
    noise[:250] = g.choice(steps, size=(250, width), p=[0.04, 0.16, 0.6, 0.16, 0.04])
    img = np.clip(img.astype(np.int16) + noise, 0, 255).astype(np.uint8)
    return img.tobytes()


# --------------------------------------------------------------------------
# zlib / raw deflate
# --------------------------------------------------------------------------


def deflate(data: bytes, level: int, wbits: int, strategy: int = zlib.Z_DEFAULT_STRATEGY) -> bytes:
    c = zlib.compressobj(level, zlib.DEFLATED, wbits, 8, strategy)
    return c.compress(data) + c.flush()


def deflate_with_flushes(data: bytes, level: int, wbits: int, piece: int) -> bytes:
    """중간중간 Z_SYNC_FLUSH·Z_FULL_FLUSH를 넣어 빈 stored 블록이 끼어들게 한다."""
    c = zlib.compressobj(level, zlib.DEFLATED, wbits)
    out = []
    for n, start in enumerate(range(0, len(data), piece)):
        out.append(c.compress(data[start : start + piece]))
        out.append(c.flush(zlib.Z_SYNC_FLUSH if n % 2 == 0 else zlib.Z_FULL_FLUSH))
    out.append(c.flush())
    return b"".join(out)


def zlib_verdict(data: bytes, wbits: int):
    """zlib이 이 입력을 어떻게 판정하는지: (판정, 출력 길이, 출력 CRC-32)."""
    try:
        out = zlib.decompress(data, wbits=wbits)
    except zlib.error as exc:
        if str(exc).startswith("Error -5"):
            return "trunc", 0, 0
        return "corrupt", 0, 0
    return "ok", len(out), zlib.crc32(out)


def mutation_positions(r: random.Random, n: int, count: int):
    """변형할 바이트 위치. 머리말 근처와 끝 근처를 더 자주 고른다."""
    picks = []
    for _ in range(count):
        roll = r.random()
        if roll < 0.35:
            picks.append(r.randrange(0, min(n, 64)))
        elif roll < 0.5:
            picks.append(r.randrange(max(0, n - 8), n))
        else:
            picks.append(r.randrange(0, n))
    return picks


def make_mutations(name: str, data: bytes):
    """(변형, 인자1, 인자2) 목록. 아주 짧은 입력은 모든 비트·모든 길이를 다 해 본다."""
    r = random.Random(f"{SEED}:{name}")
    n = len(data)
    ops = []
    if n == 0:
        return ops
    if n <= 16:
        ops += [("flip", bit, 0) for bit in range(n * 8)]
        ops += [("trunc", cut, 0) for cut in range(n)]
    else:
        heavy = n > 200000
        flips, cuts, sets = (10, 6, 6) if heavy else (45, 22, 30)
        ops += [("flip", p * 8 + r.randrange(8), 0) for p in mutation_positions(r, n, flips)]
        ops += [("trunc", p, 0) for p in mutation_positions(r, n, cuts)]
        for p in mutation_positions(r, n, sets):
            v = r.randrange(256)
            if v == data[p]:
                v ^= 0x80
            ops.append(("set", p, v))
    # 같은 변형이 두 번 나오지 않게 한다(순서는 유지).
    seen = set()
    unique = []
    for op in ops:
        if op not in seen:
            seen.add(op)
            unique.append(op)
    return unique


def apply_mutation(data: bytes, op: str, a: int, b: int) -> bytes:
    if op == "flip":
        buf = bytearray(data)
        buf[a // 8] ^= 1 << (a % 8)
        return bytes(buf)
    if op == "trunc":
        return data[:a]
    if op == "set":
        buf = bytearray(data)
        buf[a] = b
        return bytes(buf)
    raise ValueError(op)


# --------------------------------------------------------------------------
# TIFF 스트립(LZW, PackBits)
# --------------------------------------------------------------------------


def ref_lzw_decode(data: bytes):
    """TIFF 6.0 LZW를 정의 그대로 푸는 느린 기준 구현. (출력, Clear 횟수)를 돌려준다."""
    out = bytearray()
    table = [bytes([i]) for i in range(256)] + [b"", b""]
    nbits, bitbuf, bitcnt, pos = 9, 0, 0, 0
    old = None
    clears = 0
    while True:
        while bitcnt < nbits and pos < len(data):
            bitbuf = (bitbuf << 8) | data[pos]
            pos += 1
            bitcnt += 8
        if bitcnt < nbits:
            break
        code = (bitbuf >> (bitcnt - nbits)) & ((1 << nbits) - 1)
        bitcnt -= nbits
        bitbuf &= (1 << bitcnt) - 1
        if code == 256:
            del table[258:]
            nbits, old = 9, None
            clears += 1
            continue
        if code == 257:
            break
        if old is None:
            if code > 255:
                raise ValueError("Clear 뒤 첫 코드가 글자가 아니다")
            entry = table[code]
        else:
            if code < len(table):
                entry = table[code]
            elif code == len(table):
                entry = old + old[:1]
            else:
                raise ValueError("사전에 없는 코드")
            if len(table) < 4096:
                table.append(old + entry[:1])
                if len(table) + 1 == (1 << nbits) and nbits < 12:
                    nbits += 1
        out += entry
        old = entry
    return bytes(out), clears


def ref_packbits_decode(data: bytes) -> bytes:
    """PackBits를 정의 그대로 푸는 기준 구현."""
    out = bytearray()
    i = 0
    while i < len(data):
        n = data[i]
        i += 1
        if n < 128:
            if i + n + 1 > len(data):
                raise ValueError("그대로 복사할 바이트가 모자란다")
            out += data[i : i + n + 1]
            i += n + 1
        elif n > 128:
            out += bytes([data[i]]) * (257 - n)
            i += 1
    return bytes(out)


def pair_unique_bytes(n: int, tag: str) -> bytes:
    """이웃한 두 바이트의 짝이 한 번도 되풀이되지 않는 바이트열.

    LZW로 누르면 사전에 맞는 문자열이 하나도 없어서 바이트 하나가 코드 하나가 된다. 그래서 길이 n으로
    "코드 폭이 바뀌는 자리"와 스트립의 끝(EOI)을 정확히 맞출 수 있다.
    """
    r = random.Random(f"{SEED}:{tag}")
    out = [r.randrange(256)]
    used = set()
    while len(out) < n:
        b = r.randrange(256)
        if (out[-1], b) in used:
            continue
        used.add((out[-1], b))
        out.append(b)
    return bytes(out)


# 한 줄짜리 스트립의 길이. 코드 n개를 쓴 뒤 사전의 다음 번호는 258 + n이 된다.
#   253 | 254: EOI가 9비트 | 10비트,  765 | 766: 10비트 | 11비트,  1789 | 1790: 11비트 | 12비트,
#   3836: 사전이 가득 차 ClearCode가 나오는 자리.
LZW_EDGE_LENGTHS = [252, 253, 254, 255, 764, 765, 766, 767, 1788, 1789, 1790, 1791, 3835, 3836, 3837, 3838]


def make_images():
    """(이름, 배열, 스트립당 줄 수) 목록. 8비트·16비트, 여러 스트립, 큰 스트립, 잡음, 긴 런, 코드 폭 경계."""
    images = []
    for n in LZW_EDGE_LENGTHS:
        row = np.frombuffer(pair_unique_bytes(n, f"edge{n}"), dtype=np.uint8).reshape(1, n)
        images.append((f"edge{n}", row.copy(), 1))

    g = rng_for("g8")
    yy, xx = np.mgrid[0:90, 0:120]
    g8 = (96 + 50 * np.sin(xx / 13.0) + 40 * np.cos(yy / 9.0) + g.integers(-3, 4, (90, 120))).astype(np.uint8)
    g8[20:40, 30:80] = 200
    images.append(("g8", g8, 16))

    g = rng_for("g16")
    yy, xx = np.mgrid[0:64, 0:100]
    g16 = (20000 + 150 * xx + 90 * yy + g.integers(-40, 41, (64, 100))).astype(np.uint16)
    images.append(("g16", g16, 32))

    # 사전이 여러 번 가득 차도록 적당히 복잡한 큰 스트립 하나(256x256 = 65536바이트).
    g = rng_for("bigstrip")
    yy, xx = np.mgrid[0:256, 0:256]
    tex = 128 + 70 * np.sin(xx / 7.0 + yy / 31.0) + 30 * np.sin(yy / 5.0)
    tex = np.floor(tex / 6.0) * 6.0
    speckle = g.choice(np.array([-1, 0, 1]), size=(256, 256), p=[0.06, 0.88, 0.06])
    bigstrip = (tex + speckle).clip(0, 255).astype(np.uint8)
    images.append(("bigstrip", bigstrip, 256))

    g = rng_for("noise8")
    images.append(("noise8", g.integers(0, 256, (100, 128), dtype=np.uint8), 100))

    g = rng_for("noise16")
    images.append(("noise16", g.integers(0, 65536, (50, 64), dtype=np.uint16), 25))

    # 넓은 평탄 영역과 줄무늬: 긴 런, LZW의 긴 문자열과 "방금 만든 코드" 경우가 많이 나온다.
    runs = np.zeros((120, 200), dtype=np.uint8)
    runs[:, 60:140] = 255
    runs[40:80, :] = 17
    runs[100:, ::2] = 90
    runs[110:, 150:] = np.arange(50, dtype=np.uint8)[None, :]
    images.append(("runs", runs, 60))
    return images


def tiff_strips(arr: np.ndarray, rows_per_strip: int, compression: str, tmp: Path):
    """Pillow로 압축 TIFF를 쓰고 tifffile로 스트립의 압축 바이트를 꺼낸다."""
    path = tmp / f"{compression}_{arr.dtype}_{arr.shape[0]}x{arr.shape[1]}_{rows_per_strip}.tif"
    Image.fromarray(arr).save(path, compression=compression, tiffinfo={278: rows_per_strip})
    # Pillow(libtiff)가 다시 읽은 화소가 원본과 같은지 먼저 확인한다.
    with Image.open(path) as back:
        if not np.array_equal(np.array(back), arr):
            raise RuntimeError(f"{path.name}: 다시 읽은 화소가 원본과 다르다")
    raw = path.read_bytes()
    with tifffile.TiffFile(path) as tif:
        page = tif.pages[0]
        expected_code = {"tiff_lzw": 5, "packbits": 32773}[compression]
        if int(page.compression) != expected_code or int(page.predictor) != 1:
            raise RuntimeError(f"{path.name}: 압축 방식 또는 predictor가 예상과 다르다")
        if page.rowsperstrip != rows_per_strip or page.is_tiled:
            raise RuntimeError(f"{path.name}: 스트립 배치가 예상과 다르다")
        byteorder = tif.byteorder
        strips = [raw[o : o + n] for o, n in zip(page.dataoffsets, page.databytecounts)]
    file_dtype = arr.dtype.newbyteorder(byteorder)
    expected = []
    for k in range(len(strips)):
        rows = arr[k * rows_per_strip : (k + 1) * rows_per_strip]
        expected.append(rows.astype(file_dtype).tobytes())
    return strips, expected


# --------------------------------------------------------------------------
# 쓰기
# --------------------------------------------------------------------------


def main() -> int:
    if not features.check("libtiff"):
        print("Pillow에 libtiff가 없어 LZW·PackBits TIFF를 만들 수 없습니다.", file=sys.stderr)
        return 1

    OUT_DIR.mkdir(parents=True, exist_ok=True)
    for old in OUT_DIR.iterdir():
        if old.suffix in (".bin", ".raw") or old.name in ("MANIFEST.txt", "zlib_mutations.txt"):
            old.unlink()

    entries = []  # (이름, 종류, 입력 길이, 출력 길이, 출력 CRC-32, 기대 출력 파일)
    raw_written = {}

    def add(name: str, kind: str, compressed: bytes, original: bytes, raw_name):
        (OUT_DIR / f"{name}.bin").write_bytes(compressed)
        if raw_name is not None:
            if raw_name in raw_written:
                if raw_written[raw_name] != original:
                    raise RuntimeError(f"{raw_name}: 같은 이름에 다른 내용")
            else:
                (OUT_DIR / raw_name).write_bytes(original)
                raw_written[raw_name] = original
        entries.append((name, kind, len(compressed), len(original), zlib.crc32(original), raw_name or "-"))

    # ---- zlib / raw deflate ----
    datasets = {
        "empty": b"",
        "one": b"\x5a",
        "repeat": make_repeat(),
        "random": make_random(),
        "korean": make_korean(),
        "cross64k": make_cross64k(),
    }
    fixed = zlib.Z_FIXED
    plan = [
        # (원문, 접미사, 종류, 수준, 전략)
        ("empty", "z6", "zlib", 6, None),
        ("empty", "z0", "zlib", 0, None),
        ("empty", "zfixed", "zlib", 6, fixed),
        ("empty", "r6", "deflate", 6, None),
        ("one", "z6", "zlib", 6, None),
        ("one", "z0", "zlib", 0, None),
        ("one", "r6", "deflate", 6, None),
        ("repeat", "z1", "zlib", 1, None),
        ("repeat", "z6", "zlib", 6, None),
        ("repeat", "z9", "zlib", 9, None),
        ("repeat", "zfixed", "zlib", 6, fixed),
        ("repeat", "zrle", "zlib", 6, zlib.Z_RLE),
        ("repeat", "r6", "deflate", 6, None),
        ("random", "z6", "zlib", 6, None),
        ("random", "r6", "deflate", 6, None),
        ("korean", "z0", "zlib", 0, None),
        ("korean", "z1", "zlib", 1, None),
        ("korean", "z6", "zlib", 6, None),
        ("korean", "z9", "zlib", 9, None),
        ("korean", "zfixed", "zlib", 6, fixed),
        ("korean", "zhuff", "zlib", 6, zlib.Z_HUFFMAN_ONLY),
        ("korean", "r6", "deflate", 6, None),
        ("korean", "rfixed", "deflate", 9, fixed),
        ("cross64k", "z0", "zlib", 0, None),
        ("cross64k", "z1", "zlib", 1, None),
        ("cross64k", "z6", "zlib", 6, None),
        ("cross64k", "zfixed", "zlib", 6, fixed),
        ("cross64k", "r9", "deflate", 9, None),
    ]
    deflate_inputs = []  # (이름, 종류, 압축 바이트)
    for data_name, suffix, kind, level, strategy in plan:
        original = datasets[data_name]
        wbits = 15 if kind == "zlib" else -15
        compressed = deflate(original, level, wbits, zlib.Z_DEFAULT_STRATEGY if strategy is None else strategy)
        name = f"{data_name}_{suffix}"
        add(name, kind, compressed, original, f"{data_name}.raw")
        deflate_inputs.append((name, kind, compressed))

    # 중간에 flush가 낀 스트림(빈 stored 블록), 작은 창(머리말의 창 크기 512바이트).
    extra = [
        ("korean_zflush", "zlib", deflate_with_flushes(datasets["korean"], 6, 15, 3000), "korean"),
        ("korean_rflush", "deflate", deflate_with_flushes(datasets["korean"], 6, -15, 5000), "korean"),
        ("repeat_zw9", "zlib", deflate(datasets["repeat"], 6, 9), "repeat"),
    ]
    for name, kind, compressed, data_name in extra:
        add(name, kind, compressed, datasets[data_name], f"{data_name}.raw")
        deflate_inputs.append((name, kind, compressed))

    # 원문이 1MB 이상인 큰 것: 기대 출력은 두지 않고 길이와 CRC-32만 적는다.
    big = make_big()
    assert len(big) >= 1024 * 1024
    big_z = deflate(big, 6, 15)
    add("big_z6", "zlib", big_z, big, None)
    deflate_inputs.append(("big_z6", "zlib", big_z))

    # 만든 입력을 zlib으로 다시 풀어 원문과 같은지 확인한다.
    originals = dict(datasets, big=big)
    for name, kind, compressed in deflate_inputs:
        wbits = 15 if kind == "zlib" else -15
        if zlib.decompress(compressed, wbits=wbits) != originals[name.rsplit("_", 1)[0]]:
            raise RuntimeError(f"{name}: zlib으로 다시 푼 결과가 원문과 다르다")

    # ---- LZW / PackBits ----
    strip_notes = []
    with tempfile.TemporaryDirectory(prefix="pg_codec_fixtures_") as tmp_name:
        tmp = Path(tmp_name)
        for img_name, arr, rows_per_strip in make_images():
            for compression, kind in (("tiff_lzw", "lzw"), ("packbits", "packbits")):
                strips, expected = tiff_strips(arr, rows_per_strip, compression, tmp)
                for k, (strip, want) in enumerate(zip(strips, expected)):
                    if kind == "lzw":
                        got, clears = ref_lzw_decode(strip)
                        if not img_name.startswith("edge"):
                            strip_notes.append((f"lzw_{img_name}_s{k}", clears))
                    else:
                        got = ref_packbits_decode(strip)
                    # libtiff는 마지막 스트립도 원본 줄 수만큼만 담는다. 기준 구현으로 한 번 더 확인한다.
                    if got != want:
                        raise RuntimeError(f"{kind}_{img_name}_s{k}: 기준 구현으로 푼 결과가 화소와 다르다")
                    add(f"{kind}_{img_name}_s{k}", kind, strip, want, f"{img_name}_s{k}.raw")
    if max(c for _, c in strip_notes) < 3:
        raise RuntimeError("Clear가 여러 번 나오는 LZW 스트립이 없다")

    # ---- 목록 ----
    versions = (
        f"zlib {zlib.ZLIB_RUNTIME_VERSION}, numpy {np.__version__}, Pillow {PIL.__version__} "
        f"(libtiff {features.version('libtiff')}), tifffile {tifffile.__version__}"
    )
    lines = [
        "# pg_codec 기준 자료 목록. tools/gen_codec_fixtures.py가 만든다(손으로 고치지 않는다).",
        f"# 만든 환경: {versions}",
        "# 열: 이름 종류 입력길이 출력길이 출력CRC32(16진) 기대출력파일",
        "#   입력 파일은 <이름>.bin 이다. 기대출력파일이 '-'이면 길이와 CRC-32만 확인한다.",
        "#   종류: zlib(RFC 1950), deflate(포장 없는 RFC 1951), lzw(TIFF 6.0 LZW 스트립), packbits(PackBits 스트립)",
        "# LZW 스트립별 Clear 코드 횟수: " + ", ".join(f"{n}={c}" for n, c in strip_notes),
    ]
    for name, kind, in_len, out_len, crc, raw_name in entries:
        lines.append(f"{name} {kind} {in_len} {out_len} {crc:08x} {raw_name}")
    (OUT_DIR / "MANIFEST.txt").write_text("\n".join(lines) + "\n", encoding="utf-8", newline="\n")

    # ---- zlib 변형 판정 ----
    mut_lines = [
        "# zlib·deflate 기준 자료의 입력을 조금 망가뜨렸을 때 zlib(파이썬 zlib.decompress)이 내린 판정.",
        "# tools/gen_codec_fixtures.py가 만든다(손으로 고치지 않는다).",
        "# 열: 기준이름 변형 인자1 인자2 판정 출력길이 출력CRC32(16진)",
        "#   변형: flip = 인자1번째 비트 뒤집기(바이트 = 인자1 // 8, 비트 = 인자1 % 8)",
        "#         trunc = 앞에서 인자1바이트만 남기기",
        "#         set = 인자1번째 바이트를 인자2로 바꾸기",
        "#   판정: ok = 끝까지 풀림, corrupt = 형식 오류, trunc = 입력이 모자람",
    ]
    counts = {"ok": 0, "corrupt": 0, "trunc": 0}
    for name, kind, compressed in deflate_inputs:
        wbits = 15 if kind == "zlib" else -15
        for op, a, b in make_mutations(name, compressed):
            verdict, out_len, crc = zlib_verdict(apply_mutation(compressed, op, a, b), wbits)
            counts[verdict] += 1
            mut_lines.append(f"{name} {op} {a} {b} {verdict} {out_len} {crc:08x}")
    (OUT_DIR / "zlib_mutations.txt").write_text("\n".join(mut_lines) + "\n", encoding="utf-8", newline="\n")

    # git에 넣을 때 줄 끝이 바뀌면(예: 한국어 텍스트 원문) 기대 출력이 달라지므로 막아 둔다.
    (OUT_DIR / ".gitattributes").write_text(
        "# 기준 자료는 한 바이트도 바뀌면 안 된다(줄 끝 변환 금지). tools/gen_codec_fixtures.py가 만든다.\n"
        "*.bin binary\n"
        "*.raw binary\n"
        "*.txt text eol=lf\n",
        encoding="utf-8",
        newline="\n",
    )

    total = sum(p.stat().st_size for p in OUT_DIR.iterdir() if p.is_file())
    files = sum(1 for p in OUT_DIR.iterdir() if p.is_file())
    print(f"기준 자료 {len(entries)}건, 파일 {files}개, 모두 {total}바이트 -> {OUT_DIR}")
    print(f"zlib 변형 판정 {sum(counts.values())}건: {counts}")
    print("LZW Clear 횟수:", ", ".join(f"{n}={c}" for n, c in strip_notes))
    if total > MAX_TOTAL_BYTES:
        print(f"기준 자료가 {MAX_TOTAL_BYTES}바이트를 넘었습니다.", file=sys.stderr)
        return 1
    return 0


if __name__ == "__main__":
    sys.exit(main())
