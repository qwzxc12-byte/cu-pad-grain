#!/usr/bin/env python3
# -*- coding: utf-8 -*-
"""pg_base 테스트에 넣을 기준값을 계산해 Rust 상수 파일로 쓴다.

개발용 도구다. 실행 파일은 이 스크립트나 Python에 기대지 않는다.

쓰는 법 (작업 폴더 어디서든):
    python crates/pg_base/tools/make_reference.py
    cargo fmt -p pg_base
결과:
    crates/pg_base/tests/reference_data/mod.rs   (tests/reference.rs가 읽는다)

기준값의 출처
- SplitMix64, Xoshiro256**: Sebastiano Vigna가 공개한 기준 구현(splitmix64.c,
  xoshiro256starstar.c, 퍼블릭 도메인)을 아래에 그대로 옮겨 계산한다. 옮긴 코드는 널리 알려진
  값 세 묶음(SplitMix64 시드 0과 1234567, Xoshiro256** 상태 [1, 2, 3, 4])으로 먼저 확인한다.
- next_f64, range_u32, range_u64, normal, shuffle: pg_base::rng 문서에 적힌 알고리즘을
  Python으로 따로 구현해 계산한다. normal의 로그·코사인은 사칙연산과 제곱근만 쓰므로
  IEEE 754 배정밀도를 쓰는 Python에서도 비트 단위로 같은 값이 나와야 한다.
- JSON 숫자 표기: Python repr(다시 읽으면 같은 값이 되는 가장 짧은 표기)의 숫자열에 pg_base의
  규칙을 적용해 글자를 만들고, json.loads로 다시 읽어 원래 값과 비트까지 같은지 확인한다.
- format_sig: Python의 '%.*e'(실제로 담긴 값을 기준으로 짝수 쪽 반올림)로 얻은 숫자열에
  pg_base의 규칙을 적용한다.
- 예쁘게 쓰기와 이스케이프 읽기: Python json.dumps의 출력.
"""

import json
import math
import os
import random
import struct
import sys

MASK64 = (1 << 64) - 1


def f64_bits(x):
    return struct.unpack("<Q", struct.pack("<d", x))[0]


def f64_from_bits(bits):
    return struct.unpack("<d", struct.pack("<Q", bits))[0]


# ---------------------------------------------------------------------------
# 기준 구현 (Vigna의 C 코드를 그대로 옮김)
# ---------------------------------------------------------------------------


class SplitMix64:
    def __init__(self, seed):
        self.x = seed & MASK64

    def next(self):
        self.x = (self.x + 0x9E3779B97F4A7C15) & MASK64
        z = self.x
        z = ((z ^ (z >> 30)) * 0xBF58476D1CE4E5B9) & MASK64
        z = ((z ^ (z >> 27)) * 0x94D049BB133111EB) & MASK64
        return z ^ (z >> 31)


def rotl(x, k):
    return ((x << k) & MASK64) | (x >> (64 - k))


class Xoshiro256StarStar:
    def __init__(self, state):
        self.s = list(state)

    @classmethod
    def seeded(cls, seed):
        mixer = SplitMix64(seed)
        return cls([mixer.next() for _ in range(4)])

    def next(self):
        s = self.s
        result = (rotl((s[1] * 5) & MASK64, 7) * 9) & MASK64
        t = (s[1] << 17) & MASK64
        s[2] ^= s[0]
        s[3] ^= s[1]
        s[1] ^= s[2]
        s[0] ^= s[3]
        s[2] ^= t
        s[3] = rotl(s[3], 45)
        return result

    # --- 아래는 pg_base::rng 문서의 알고리즘 ---

    def next_f64(self):
        return (self.next() >> 11) * (1.0 / 9007199254740992.0)

    def range_u32(self, lo, hi):
        if hi <= lo:
            return lo
        span = hi - lo
        threshold = ((1 << 32) - span) % span
        while True:
            product = (self.next() >> 32) * span
            if (product & 0xFFFFFFFF) >= threshold:
                return lo + (product >> 32)

    def range_u64(self, lo, hi):
        if hi <= lo:
            return lo
        span = hi - lo
        threshold = ((1 << 64) - span) % span
        while True:
            product = self.next() * span
            if (product & MASK64) >= threshold:
                return lo + (product >> 64)

    def normal(self):
        u1 = 1.0 - self.next_f64()
        u2 = self.next_f64()
        return math.sqrt(-2.0 * det_ln(u1)) * det_cos_turns(u2)

    def shuffle(self, items):
        for i in range(len(items) - 1, 0, -1):
            j = self.range_u64(0, i + 1)
            items[i], items[j] = items[j], items[i]


# ---------------------------------------------------------------------------
# 사칙연산만 쓰는 로그와 코사인 (pg_base::rng와 연산 순서까지 같아야 한다)
# ---------------------------------------------------------------------------

LN_2 = float.fromhex("0x1.62e42fefa39efp-1")
SQRT_2 = float.fromhex("0x1.6a09e667f3bcdp+0")
TAU = float.fromhex("0x1.921fb54442d18p+2")
assert LN_2 == math.log(2.0) and SQRT_2 == math.sqrt(2.0) and TAU == 2.0 * math.pi

LN_SERIES = [1.0] + [1.0 / float(n) for n in range(3, 24, 2)]
SIN_SERIES = [
    1.0,
    -1.0 / 6.0,
    1.0 / 120.0,
    -1.0 / 5040.0,
    1.0 / 362880.0,
    -1.0 / 39916800.0,
    1.0 / 6227020800.0,
    -1.0 / 1307674368000.0,
    1.0 / 355687428096000.0,
]
COS_SERIES = [
    1.0,
    -1.0 / 2.0,
    1.0 / 24.0,
    -1.0 / 720.0,
    1.0 / 40320.0,
    -1.0 / 3628800.0,
    1.0 / 479001600.0,
    -1.0 / 87178291200.0,
    1.0 / 20922789888000.0,
    -1.0 / 6402373705728000.0,
]
assert len(LN_SERIES) == 12 and LN_SERIES[-1] == 1.0 / 23.0
assert [round(1.0 / abs(c)) for c in SIN_SERIES] == [math.factorial(2 * k + 1) for k in range(9)]
assert [round(1.0 / abs(c)) for c in COS_SERIES] == [math.factorial(2 * k) for k in range(10)]


def horner(coefficients, x):
    acc = 0.0
    for c in reversed(coefficients):
        acc = acc * x + c
    return acc


def det_ln(x):
    bits = f64_bits(x)
    exponent = ((bits >> 52) & 0x7FF) - 1023
    m = f64_from_bits((bits & 0x000FFFFFFFFFFFFF) | 0x3FF0000000000000)
    if m > SQRT_2:
        m *= 0.5
        exponent += 1
    s = (m - 1.0) / (m + 1.0)
    return 2.0 * s * horner(LN_SERIES, s * s) + float(exponent) * LN_2


def det_cos_turns(t):
    octant = int(t * 8.0)
    if octant == 0:
        reduced, use_sin, negate = t, False, False
    elif octant == 1:
        reduced, use_sin, negate = 0.25 - t, True, False
    elif octant == 2:
        reduced, use_sin, negate = t - 0.25, True, True
    elif octant == 3:
        reduced, use_sin, negate = 0.5 - t, False, True
    elif octant == 4:
        reduced, use_sin, negate = t - 0.5, False, True
    elif octant == 5:
        reduced, use_sin, negate = 0.75 - t, True, True
    elif octant == 6:
        reduced, use_sin, negate = t - 0.75, True, False
    else:
        reduced, use_sin, negate = 1.0 - t, False, False
    x = reduced * TAU
    z = x * x
    value = x * horner(SIN_SERIES, z) if use_sin else horner(COS_SERIES, z)
    return -value if negate else value


# ---------------------------------------------------------------------------
# 숫자 표기 (pg_base 규칙을 Python으로 따로 구현)
# ---------------------------------------------------------------------------


def split_digits(text):
    """'d.ddde±x' 또는 'ddd.ddd' 꼴의 양수 표기에서 (유효 숫자열, 지수 E)를 얻는다.

    값 = d.ddd… × 10^E 이고, 숫자열의 앞뒤 0은 뗀다.
    """
    if "e" in text:
        mantissa, exponent = text.split("e")
        exponent = int(exponent)
    else:
        mantissa, exponent = text, 0
    if "." in mantissa:
        int_part, frac_part = mantissa.split(".")
    else:
        int_part, frac_part = mantissa, ""
    digits = int_part + frac_part
    point = len(int_part) + exponent
    stripped = digits.lstrip("0")
    point -= len(digits) - len(stripped)
    digits = stripped.rstrip("0") or "0"
    return digits, point - 1


def positional(digits, exponent):
    if exponent >= 0:
        int_len = exponent + 1
        if len(digits) <= int_len:
            return digits + "0" * (int_len - len(digits))
        return digits[:int_len] + "." + digits[int_len:]
    return "0." + "0" * (-exponent - 1) + digits


def scientific(digits, exponent):
    mantissa = digits[0] + ("." + digits[1:] if len(digits) > 1 else "")
    return "%se%d" % (mantissa, exponent)


def json_number(x):
    """pg_base::json의 숫자 표기."""
    if math.isnan(x) or math.isinf(x):
        return "null"
    if x == 0.0:
        return "0"
    magnitude = abs(x)
    if magnitude < 2.0**53 and x == math.floor(x):
        return str(int(x))
    sign = "-" if x < 0 else ""
    digits, exponent = split_digits(repr(magnitude))
    if magnitude >= 1e17 or magnitude < 1e-5:
        return sign + scientific(digits, exponent)
    return sign + positional(digits, exponent)


def format_sig(x, digits):
    """pg_base::text::format_sig."""
    if math.isnan(x):
        return "NaN"
    if math.isinf(x):
        return "inf" if x > 0 else "-inf"
    if x == 0.0:
        return "0"
    digits = max(1, min(17, digits))
    sign = "-" if x < 0 else ""
    significant, exponent = split_digits("%.*e" % (digits - 1, abs(x)))
    if exponent < -4 or exponent >= 9:
        return sign + scientific(significant, exponent)
    return sign + positional(significant, exponent)


# ---------------------------------------------------------------------------
# 옮긴 기준 구현이 맞는지 널리 알려진 값으로 확인
# ---------------------------------------------------------------------------


def self_check():
    # SplitMix64, 시드 0: xoshiro 계열을 시드 0으로 초기화할 때 쓰이는 잘 알려진 네 값
    mixer = SplitMix64(0)
    assert [mixer.next() for _ in range(4)] == [
        0xE220A8397B1DCDAF,
        0x6E789E6AA1B965F4,
        0x06C45D188009454F,
        0xF88BB8A8724C81EC,
    ], "SplitMix64(0)"
    # SplitMix64, 시드 1234567 (Rosetta Code "Pseudo-random numbers/Splitmix64"의 예)
    mixer = SplitMix64(1234567)
    assert [mixer.next() for _ in range(5)] == [
        6457827717110365317,
        3203168211198807973,
        9817491932198370423,
        4593380528125082431,
        16408922859458223821,
    ], "SplitMix64(1234567)"
    # Xoshiro256**, 상태 [1, 2, 3, 4] (기준 C 코드로 만든 값으로 여러 구현의 시험에 쓰인다)
    rng = Xoshiro256StarStar([1, 2, 3, 4])
    assert [rng.next() for _ in range(10)] == [
        11520,
        0,
        1509978240,
        1215971899390074240,
        1216172134540287360,
        607988272756665600,
        16172922978634559625,
        8476171486693032832,
        10595114339597558777,
        2904607092377533576,
    ], "Xoshiro256**([1, 2, 3, 4])"

    # 사칙연산 로그·코사인이 수학 라이브러리와 충분히 가까운지
    probe = Xoshiro256StarStar.seeded(99)
    for _ in range(20000):
        u = 1.0 - probe.next_f64()
        exact = math.log(u)
        assert abs(det_ln(u) - exact) <= 4e-15 * abs(exact), u
        t = probe.next_f64()
        assert abs(det_cos_turns(t) - math.cos(TAU * t)) <= 2e-15, t

    # 숫자 표기 규칙의 예 (작업 지시에 적힌 값)
    assert format_sig(0.907571211037, 6) == "0.907571"
    assert format_sig(3.3691e-9, 5) == "3.3691e-9"
    assert format_sig(52.0000001, 6) == "52"
    assert format_sig(1234567.0, 3) == "1230000"
    assert json_number(-0.0) == "0" and json_number(52.0) == "52"
    assert json_number(1e17) == "1e17" and json_number(1e16) == "10000000000000000"
    assert json_number(1e-5) == "0.00001" and json_number(9.999e-6) == "9.999e-6"


# ---------------------------------------------------------------------------
# 표 만들기
# ---------------------------------------------------------------------------


def json_number_cases():
    values = [
        0.0, -0.0, 1.0, -1.0, 52.0, 0.5, -0.5, 0.1, 0.2, 0.1 + 0.2, 0.1 + 0.7, 1.0 / 3.0,
        2.0 / 3.0, 1.0 / 7.0, 1.5, -1.5, 100.0, 4.35, 2.675, 123456.789, 0.907571211037,
        3.3691e-9, 5.2083e-09, 0.000123, 0.00001234, 9.5e-5,
        # 지수 표기의 경계: 1e-5와 1e17
        1e-5, math.nextafter(1e-5, 0.0), math.nextafter(1e-5, 1.0), 9.999e-6, 1e-6, 1.5e-7,
        1e15, 1e16, 1e17, math.nextafter(1e17, 0.0), math.nextafter(1e17, math.inf),
        123456789012345.67, 12345678901234567.0, 99999999999999990.0,
        # 정수 표기의 경계: 2^53
        float(2**53 - 1), float(2**53), float(2**53 + 2), -float(2**53 - 1), -float(2**53),
        float(2**52) + 0.5, 4503599627370495.5, 255.0, 65535.0, 4294967295.0, -2147483648.0,
        float(2**63), float(2**64), -float(2**63),
        # 큰 수와 작은 수
        1e21, 1e22, 1e23, 1e100, 1e300, -1e-300, 1.7976931348623157e308, -1.7976931348623157e308,
        2.2250738585072014e-308, 2.225073858507201e-308, 5e-324, 1e-323, -5e-324,
        1.2345678901234567e29, 6.02214076e23, 1.602176634e-19, 6.62607015e-34,
        # f32에서 넓힌 값
        struct.unpack("<f", struct.pack("<f", 0.1))[0],
        struct.unpack("<f", struct.pack("<f", 16777217.0))[0],
        struct.unpack("<f", struct.pack("<f", 3.4028235e38))[0],
    ]
    picker = random.Random(20261127)
    while len(values) < 160:
        bits = picker.getrandbits(64)
        x = f64_from_bits(bits)
        if math.isfinite(x):
            values.append(x)
    # 사람이 쓸 법한 소수와, 경계 근처의 값
    for _ in range(60):
        scale = 10.0 ** picker.randint(-9, 20)
        values.append(round(picker.uniform(-1.0, 1.0) * scale, picker.randint(0, 12)))
    for _ in range(30):
        values.append(picker.choice([1e-5, 1e17, 2.0**53]) * picker.uniform(0.5, 2.0))

    cases = []
    for x in values:
        text = json_number(x)
        back = float(json.loads(text))
        if x == 0.0:
            assert back == 0.0
        else:
            assert f64_bits(back) == f64_bits(x), (x, text)
        check_json_number_grammar(text)
        cases.append((f64_bits(x), text))
    return cases


def check_json_number_grammar(text):
    import re

    assert re.fullmatch(r"-?(0|[1-9][0-9]*)(\.[0-9]+)?([eE][+-]?[0-9]+)?", text), text


def number_parse_cases():
    """JSON 숫자 글자와 Python float()이 읽은 값의 비트. 범위를 넘으면 무한대의 비트가 된다."""
    texts = [
        "0", "-0", "0.0", "-0.0e-0", "0E0", "0e99999", "1E5", "1e+5", "1e-5", "1.0e0", "1e00005",
        "1e-00005", "1e1", "1E-1", "0.000001e6", "123456789e-9", "0.3", "0.30000000000000004",
        "123456789012345678901234567890", "0.000000000000000000000000000001",
        # f64 범위의 끝
        "1.7976931348623157e308", "1.7976931348623158e308", "1.7976931348623159e308",
        "1e308", "1e309", "-1e309", "1e400", "1e-400", "-1e-400", "123.456e-789",
        # 가장 작은 수의 반올림 경계
        "5e-324", "4.9e-324", "2.4703282292062328e-324", "2.4703282292062327e-324",
        "2.2250738585072011e-308", "2.2250738585072012e-308", "2.2250738585072014e-308",
        # 가운데 값의 반올림(짝수 쪽)
        "9007199254740992", "9007199254740993", "9007199254740995", "-9007199254740993",
        "0.1000000000000000055511151231257827021181583404541015625",
        "1e22", "1e23", "8.41e21", "5.5e-5", "17.0e-1",
        # 아주 긴 표기
        "1" + "0" * 400, "0." + "0" * 400 + "1", "9" * 1000, "1." + "0" * 1000,
        "1" + "0" * 100 + "e-100", "0." + "0" * 100 + "1e101", "1" + "0" * 308,
        "1" + "0" * 309, "0." + "9" * 800, "1e" + "0" * 50 + "7",
    ]
    picker = random.Random(8259)
    while len(texts) < 220:
        int_part = str(picker.randint(0, 10 ** picker.randint(1, 30)))
        text = "-" if picker.random() < 0.3 else ""
        text += int_part
        if picker.random() < 0.6:
            text += "." + "".join(picker.choice("0123456789") for _ in range(picker.randint(1, 30)))
        if picker.random() < 0.6:
            text += picker.choice("eE") + picker.choice(["", "+", "-"]) + str(picker.randint(0, 340))
        texts.append(text)
    cases = []
    for text in texts:
        check_json_number_grammar(text)
        value = float(text)
        loaded = json.loads(text)
        # 정수 꼴은 json.loads가 (크기 제한 없는) int로 읽으므로 실수 꼴만 견준다.
        assert isinstance(loaded, int) or loaded == value, text
        cases.append((text, f64_bits(abs(value)) if math.isinf(value) else f64_bits(value)))
    return cases


def format_sig_cases():
    pairs = [
        (0.907571211037, 6), (3.3691e-9, 5), (52.0000001, 6), (1234567.0, 3),
        (0.0, 3), (-0.0, 3), (1.0, 1), (1.0, 17), (-1.0, 6), (100.0, 1), (100.0, 3),
        (0.0001, 3), (0.000123456, 3), (0.00009999, 4), (0.000099999, 2), (9.9995e-5, 4),
        (999999999.0, 9), (999999999.9, 3), (1e9, 3), (1.5e10, 3), (123456789.0, 3),
        (123456789012.0, 6), (-2.5e-7, 3), (9.9996, 4), (9.9994, 4), (0.99996, 4),
        (-0.012345, 2), (52.0000001, 10), (5.2083e-9, 3), (30000.0, 6), (0.1 + 0.2, 17),
        (0.1 + 0.2, 16), (2.5, 1), (3.5, 1), (0.125, 2), (0.375, 2), (1.5, 1), (0.5, 1),
        (2.5e-5, 1), (6.5e9, 1), (1234.5, 4), (1235.5, 4), (0.15, 1), (0.25, 1), (0.35, 1),
        (1234.5678, 0), (0.1, 40), (5e-324, 3), (5e-324, 17), (1.7976931348623157e308, 4),
        (-1.7976931348623157e308, 17), (2.2250738585072014e-308, 5), (math.pi * 1e8, 12),
        (math.e * 1e-4, 9), (0.907571211037, 1), (0.907571211037, 2), (0.907571211037, 12),
        (0.907571211037, 13), (0.9995, 3), (99.95, 3), (0.00010000001, 3), (99999.5, 5),
        (999999999.5, 9), (8.5e8, 1), (9.5e8, 1), (9.5e-5, 1), (9.4e-5, 1),
        (math.nan, 3), (math.inf, 3), (-math.inf, 3),
    ]
    picker = random.Random(52)
    while len(pairs) < 260:
        kind = picker.randint(0, 2)
        if kind == 0:
            x = f64_from_bits(picker.getrandbits(64))
            if not math.isfinite(x):
                continue
        elif kind == 1:
            x = picker.uniform(-1.0, 1.0) * 10.0 ** picker.randint(-8, 12)
        else:
            # 반올림이 갈리는 값 근처: 자릿수가 딱 떨어지는 소수
            x = round(picker.uniform(0.0, 10.0), picker.randint(0, 6)) * 10.0 ** picker.randint(-6, 10)
        pairs.append((x, picker.randint(1, 17)))
    return [(f64_bits(x), digits, format_sig(x, digits)) for x, digits in pairs]


def rng_tables():
    tables = {}
    seeds = [0, 1, 42, 1234567, 0xDEADBEEFCAFEBABE, MASK64]

    tables["splitmix"] = []
    for seed in seeds:
        mixer = SplitMix64(seed)
        tables["splitmix"].append((seed, [mixer.next() for _ in range(8)]))

    rng = Xoshiro256StarStar([1, 2, 3, 4])
    tables["state_1234"] = [rng.next() for _ in range(10)]

    tables["seeded"] = []
    for seed in seeds:
        rng = Xoshiro256StarStar.seeded(seed)
        initial = list(rng.s)
        tables["seeded"].append((seed, initial, [rng.next() for _ in range(8)]))

    rng = Xoshiro256StarStar.seeded(42)
    for _ in range(100000):
        rng.next()
    tables["after_100000"] = [rng.next() for _ in range(4)]

    tables["next_f64"] = []
    for seed in [0, 42, 2026]:
        rng = Xoshiro256StarStar.seeded(seed)
        tables["next_f64"].append((seed, [f64_bits(rng.next_f64()) for _ in range(8)]))

    tables["range_u32"] = []
    for seed, lo, hi in [
        (7, 0, 10),
        (7, 5, 6),
        (8, 0, 3000000000),
        (9, 10, 0xFFFFFFFF),
        (10, 4000000000, 4294967295),
        (11, 0, 1024),
        (12, 1, 7),
    ]:
        rng = Xoshiro256StarStar.seeded(seed)
        drawn = [rng.range_u32(lo, hi) for _ in range(16)]
        assert all(lo <= v < hi for v in drawn)
        tables["range_u32"].append((seed, lo, hi, drawn, list(rng.s)))

    tables["range_u64"] = []
    for seed, lo, hi in [
        (21, 0, 10),
        (22, 0, 3 << 62),
        (23, 1 << 40, (1 << 40) + 1000),
        (24, 0, MASK64),
        (25, 5, (1 << 63) + 12345),
    ]:
        rng = Xoshiro256StarStar.seeded(seed)
        drawn = [rng.range_u64(lo, hi) for _ in range(8)]
        assert all(lo <= v < hi for v in drawn)
        tables["range_u64"].append((seed, lo, hi, drawn, list(rng.s)))

    tables["normal"] = []
    for seed in [0, 42, 2026, MASK64]:
        rng = Xoshiro256StarStar.seeded(seed)
        tables["normal"].append((seed, [f64_bits(rng.normal()) for _ in range(12)]))

    # 긴 수열의 합(비트까지 같아야 한다)과 통계
    rng = Xoshiro256StarStar.seeded(31)
    total = 0.0
    total_sq = 0.0
    for _ in range(100000):
        z = rng.normal()
        total += z
        total_sq += z * z
    tables["normal_sum"] = (31, 100000, f64_bits(total), f64_bits(total_sq))
    assert abs(total / 100000) < 0.02 and abs(total_sq / 100000 - 1.0) < 0.02

    tables["shuffle"] = []
    for seed, n in [(5, 20), (6, 100), (7, 2), (8, 1), (9, 0)]:
        rng = Xoshiro256StarStar.seeded(seed)
        items = list(range(n))
        rng.shuffle(items)
        assert sorted(items) == list(range(n))
        tables["shuffle"].append((seed, items, list(rng.s)))

    # 여러 함수를 섞어 부른 뒤의 값과 상태: 함수마다 쓰는 난수 개수까지 같아야 맞는다.
    rng = Xoshiro256StarStar.seeded(20261127)
    first = rng.next()
    unit = f64_bits(rng.next_f64())
    small = [rng.range_u32(0, 3000000000) for _ in range(5)]
    gauss = f64_bits(rng.normal())
    deck = list(range(10))
    rng.shuffle(deck)
    wide = [rng.range_u64(0, 3 << 62) for _ in range(3)]
    tables["scenario"] = (20261127, first, unit, small, gauss, deck, wide, list(rng.s))
    return tables


def text_tables():
    sample = {
        "name": "pad",
        "pages": [1, 2, 3],
        "empty_list": [],
        "empty_obj": {},
        "nested": {
            "ok": True,
            "none": None,
            "text": "한글 텍스트",
            "deep": [[], [{}], [[1, -2]]],
        },
        "count": 0,
    }
    pretty = json.dumps(sample, indent=2, ensure_ascii=False)
    compact = json.dumps(sample, separators=(",", ":"), ensure_ascii=False)

    # 이스케이프가 많은 문서: Python이 ASCII로만 쓴 것(모든 비ASCII를 역슬래시-u로, BMP 밖은
    # 서로게이트 쌍으로)과 UTF-8 그대로 쓴 것. 둘을 읽으면 같은 값이 나와야 한다.
    tricky = (
        "한글 "
        + chr(0x1F600)
        + ' " '
        + chr(92)
        + " / "
        + "".join(chr(c) for c in (8, 12, 10, 13, 9, 0, 0x1F, 0x7F))
        + " <tag> & "
        + chr(0x2028)
        + chr(0x2029)
        + chr(0xFEFF)
        + chr(0xFFFF)
        + chr(0x10000)
        + chr(0x10FFFF)
        + chr(0xD7FF)
        + chr(0xE000)
    )
    doc = {"글자": tricky, "목록": [tricky, {tricky: None}], "수": [0, -1, 1.5, 1e-7, 1e21]}
    escaped_ascii = json.dumps(doc, ensure_ascii=True)
    escaped_utf8 = json.dumps(doc, ensure_ascii=False)
    assert all(ord(c) < 0x80 for c in escaped_ascii)
    code_points = [ord(c) for c in tricky]
    return pretty, compact, escaped_ascii, escaped_utf8, code_points


# ---------------------------------------------------------------------------
# Rust 파일로 쓰기
# ---------------------------------------------------------------------------


def hex64(v):
    return "0x%016X" % v


def u64_array(values):
    return "[" + ", ".join(hex64(v) for v in values) + "]"


def int_array(values):
    return "[" + ", ".join(str(v) for v in values) + "]"


def raw_string(text):
    hashes = "#"
    while '"' + hashes in text:
        hashes += "#"
    return "r" + hashes + '"' + text + '"' + hashes


def render():
    self_check()
    rng = rng_tables()
    numbers = json_number_cases()
    sig = format_sig_cases()
    parsed = number_parse_cases()
    pretty, compact, escaped_ascii, escaped_utf8, code_points = text_tables()

    out = []
    w = out.append
    w("//! pg_base 테스트의 기준값.")
    w("//!")
    w("//! `crates/pg_base/tools/make_reference.py`가 만든 파일이다. 손으로 고치지 않는다.")
    w("//! 값의 출처와 만드는 법은 그 스크립트의 머리말에 있다.")
    w("")
    w("/// 시드 하나로 시작한 발생기의 처음 출력.")
    w("pub struct SeededCase {")
    w("    pub seed: u64,")
    w("    /// SplitMix64로 펼친 처음 상태(SplitMix64 표에서는 쓰지 않아 0이다).")
    w("    pub state: [u64; 4],")
    w("    pub outputs: [u64; 8],")
    w("}")
    w("")
    w("/// `range_u32(lo, hi)`를 16번 부른 결과와 그 뒤의 상태.")
    w("pub struct RangeU32Case {")
    w("    pub seed: u64,")
    w("    pub lo: u32,")
    w("    pub hi: u32,")
    w("    pub drawn: [u32; 16],")
    w("    pub state_after: [u64; 4],")
    w("}")
    w("")
    w("/// `range_u64(lo, hi)`를 8번 부른 결과와 그 뒤의 상태.")
    w("pub struct RangeU64Case {")
    w("    pub seed: u64,")
    w("    pub lo: u64,")
    w("    pub hi: u64,")
    w("    pub drawn: [u64; 8],")
    w("    pub state_after: [u64; 4],")
    w("}")
    w("")
    w("/// `0..n`을 섞은 결과와 그 뒤의 상태.")
    w("pub struct ShuffleCase {")
    w("    pub seed: u64,")
    w("    pub shuffled: &'static [u32],")
    w("    pub state_after: [u64; 4],")
    w("}")
    w("")
    w("/// 여러 함수를 섞어 부른 결과. 함수마다 쓰는 난수 개수까지 같아야 맞는다.")
    w("pub struct Scenario {")
    w("    pub seed: u64,")
    w("    /// `next_u64()`")
    w("    pub first: u64,")
    w("    /// `next_f64()`의 비트")
    w("    pub unit_bits: u64,")
    w("    /// `range_u32(0, 3_000_000_000)` 5번")
    w("    pub small: [u32; 5],")
    w("    /// `normal()`의 비트")
    w("    pub gauss_bits: u64,")
    w("    /// `0..10`을 `shuffle`한 결과")
    w("    pub deck: [u32; 10],")
    w("    /// `range_u64(0, 3 << 62)` 3번")
    w("    pub wide: [u64; 3],")
    w("    pub state_after: [u64; 4],")
    w("}")
    w("")
    w("/// SplitMix64의 처음 8개 출력. Vigna의 splitmix64.c와 같은 값.")
    w("pub const SPLITMIX64: &[SeededCase] = &[")
    for seed, values in rng["splitmix"]:
        w("    SeededCase { seed: %s, state: [0; 4], outputs: %s }," % (hex64(seed), u64_array(values)))
    w("];")
    w("")
    w("/// 상태 [1, 2, 3, 4]에서 시작한 xoshiro256**의 처음 10개 출력.")
    w("pub const XOSHIRO_FROM_STATE_1234: [u64; 10] = %s;" % u64_array(rng["state_1234"]))
    w("")
    w("/// 시드를 SplitMix64로 펼쳐 시작한 xoshiro256**의 처음 상태와 처음 8개 출력.")
    w("pub const XOSHIRO_SEEDED: &[SeededCase] = &[")
    for seed, initial, values in rng["seeded"]:
        w("    SeededCase { seed: %s, state: %s, outputs: %s }," % (hex64(seed), u64_array(initial), u64_array(values)))
    w("];")
    w("")
    w("/// 시드 42로 100,000개를 뽑은 다음의 4개.")
    w("pub const XOSHIRO_SEED_42_AFTER_100000: [u64; 4] = %s;" % u64_array(rng["after_100000"]))
    w("")
    w("/// (시드, next_f64 8개의 비트).")
    w("pub const NEXT_F64_BITS: &[(u64, [u64; 8])] = &[")
    for seed, values in rng["next_f64"]:
        w("    (%s, %s)," % (hex64(seed), u64_array(values)))
    w("];")
    w("")
    w("pub const RANGE_U32: &[RangeU32Case] = &[")
    for seed, lo, hi, drawn, state in rng["range_u32"]:
        w("    RangeU32Case { seed: %d, lo: %d, hi: %d, drawn: %s, state_after: %s }," % (seed, lo, hi, int_array(drawn), u64_array(state)))
    w("];")
    w("")
    w("pub const RANGE_U64: &[RangeU64Case] = &[")
    for seed, lo, hi, drawn, state in rng["range_u64"]:
        w("    RangeU64Case { seed: %d, lo: %d, hi: %d, drawn: %s, state_after: %s }," % (seed, lo, hi, int_array(drawn), u64_array(state)))
    w("];")
    w("")
    w("/// (시드, normal() 12개의 비트).")
    w("pub const NORMAL_BITS: &[(u64, [u64; 12])] = &[")
    for seed, values in rng["normal"]:
        w("    (%s, %s)," % (hex64(seed), u64_array(values)))
    w("];")
    w("")
    seed, count, total, total_sq = rng["normal_sum"]
    w("/// (시드, 개수, 차례로 더한 합의 비트, 제곱을 차례로 더한 합의 비트).")
    w("pub const NORMAL_SUM: (u64, u32, u64, u64) = (%d, %d, %s, %s);" % (seed, count, hex64(total), hex64(total_sq)))
    w("")
    w("pub const SHUFFLE: &[ShuffleCase] = &[")
    for seed, items, state in rng["shuffle"]:
        w("    ShuffleCase { seed: %d, shuffled: &%s, state_after: %s }," % (seed, int_array(items), u64_array(state)))
    w("];")
    w("")
    seed, first, unit, small, gauss, deck, wide, state = rng["scenario"]
    w("pub const SCENARIO: Scenario = Scenario {")
    w("    seed: %d," % seed)
    w("    first: %s," % hex64(first))
    w("    unit_bits: %s," % hex64(unit))
    w("    small: %s," % int_array(small))
    w("    gauss_bits: %s," % hex64(gauss))
    w("    deck: %s," % int_array(deck))
    w("    wide: %s," % int_array(wide))
    w("    state_after: %s," % u64_array(state))
    w("};")
    w("")
    w("/// (f64 비트, to_json이 내야 하는 글자). Python json.loads로 다시 읽어 같은 값임을 확인했다.")
    w("pub const JSON_NUMBERS: &[(u64, &str)] = &[")
    for bits, text in numbers:
        w('    (%s, "%s"),' % (hex64(bits), text))
    w("];")
    w("")
    w("/// (JSON 숫자 글자, Python float()이 읽은 값의 비트). 비트가 무한대(0x7FF0000000000000)면")
    w("/// f64 범위를 넘는 수라서 pg_base는 오류를 내야 한다.")
    w("pub const NUMBER_PARSE: &[(&str, u64)] = &[")
    for text, bits in parsed:
        w('    ("%s", %s),' % (text, hex64(bits)))
    w("];")
    w("")
    w("/// (f64 비트, 유효 숫자 자릿수, format_sig가 내야 하는 글자).")
    w("pub const FORMAT_SIG: &[(u64, usize, &str)] = &[")
    for bits, digits, text in sig:
        w('    (%s, %d, "%s"),' % (hex64(bits), digits, text))
    w("];")
    w("")
    w("/// Python `json.dumps(sample, indent=2, ensure_ascii=False)`의 출력.")
    w("pub const PRETTY_SAMPLE: &str = %s;" % raw_string(pretty))
    w("")
    w('/// Python `json.dumps(sample, separators=(",", ":"), ensure_ascii=False)`의 출력.')
    w("pub const COMPACT_SAMPLE: &str = %s;" % raw_string(compact))
    w("")
    w("/// 이스케이프가 많은 문서를 Python이 ASCII만으로 쓴 것(`ensure_ascii=True`).")
    w("pub const ESCAPED_ASCII: &str = %s;" % raw_string(escaped_ascii))
    w("")
    w("/// 같은 문서를 UTF-8 그대로 쓴 것(`ensure_ascii=False`)의 바이트를 16진수로 적었다")
    w("/// (보이지 않는 글자를 소스에 그대로 넣지 않으려는 것이다).")
    w('pub const ESCAPED_UTF8_HEX: &str = "%s";' % escaped_utf8.encode("utf-8").hex())
    w("")
    w("/// 위 문서에 들어 있는 까다로운 문자열의 코드 포인트.")
    w("pub const TRICKY_CODE_POINTS: &[u32] = &%s;" % ("[" + ", ".join("0x%X" % c for c in code_points) + "]"))
    w("")
    return "\n".join(out)


def main():
    here = os.path.dirname(os.path.abspath(__file__))
    target = os.path.join(here, "..", "tests", "reference_data", "mod.rs")
    target = os.path.normpath(target)
    text = render()
    os.makedirs(os.path.dirname(target), exist_ok=True)
    with open(target, "w", encoding="utf-8", newline="\n") as f:
        f.write(text)
    sys.stdout.write("쓴 파일: %s (%d바이트)\n" % (target, len(text.encode("utf-8"))))


if __name__ == "__main__":
    main()
