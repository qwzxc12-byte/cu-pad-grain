"""pg_stats 기준값 만들기.

scipy·numpy와 고정밀(decimal 80자리, 분수) 계산으로 기준값을 만들어
crates/pg_stats/tests/fixtures/reference_values.rs 에 Rust 상수로 적는다.
Rust 테스트(crates/pg_stats/tests/reference.rs)가 이 파일을 include! 해서 자기 결과와 견준다.

다시 돌리면 같은 파일이 나온다(고정 시드, 현재 시각을 쓰지 않는다).

    python tools/gen_stats_reference.py

쓰는 것: numpy, scipy(이 PC의 python 3.12에 있는 판)와 표준 라이브러리 decimal·fractions.
만든 파일은 0.3MB쯤이고 한 번 도는 데 몇 초 걸린다.

기준을 어디서 얻는가
- t 분위수(T_PPF, T_CRIT): scipy.stats.t.ppf / isf. p가 0.5에서 떨어진 값만 쓴다.
  p가 0.5에 아주 가까우면 scipy 값이 부정확해서(자유도 4, p = 0.5000001에서 상대 오차 4e-4)
  그 구간은 고정밀 기준(T_ISF_HP)으로 확인한다. 자유도가 1보다 작은 경우(T_ISF_SMALL_DF_HP)도
  고정밀 기준이다(scipy는 자유도가 작고 답이 1e152를 넘으면 틀린 값을 낸다).
- t 분포의 꼬리 확률, 불완전 베타, ln Γ, ln B, 정규분포: decimal 80자리 계산(_HP가 붙은 표).
  Rust와 다른 식을 쓴다: 불완전 베타는 Numerical Recipes 6.4절의 고전 연분수(Rust는 DiDonato·Morris의
  연분수), 정규분포는 급수 하나(Rust는 급수 + Laplace 연분수, 분위수는 AS 241 유리 근사).
  scipy.special.betainc·betaln은 인수가 크면 1e-10 수준으로 틀려서 기준으로 쓰지 않고 차이만 출력한다.
- 평균의 신뢰구간, Welch 구간, 잭나이프, 수동 비교: 입력 float를 분수(Fraction)로 바꿔 평균·분산을
  반올림 없이 계산하고, t 임계값만 scipy.stats.t.isf에서 가져온다. 같은 구간을 scipy.stats.ttest_ind
  (Welch)와 numpy 직접 계산으로도 구해 함께 적는다(scipy / numpy 칸).
- 백분위: numpy.percentile(선형 보간). 히스토그램 세기: numpy.histogram. Freedman-Diaconis 구간 수:
  numpy.histogram_bin_edges(x, "fd").
- 히스토그램 자동 경계, 유효 숫자 반올림: numpy에 같은 기능이 없어서 pg_stats 문서에 적힌 규칙을
  분수·Decimal로 따로 구현했다(Rust는 f64 계산 + 보정).
"""

from __future__ import annotations

import math
import sys
import warnings
from decimal import ROUND_HALF_UP, Decimal as D, getcontext, localcontext
from fractions import Fraction
from pathlib import Path

import numpy as np
import scipy
from scipy import special, stats

ROOT = Path(__file__).resolve().parent.parent
OUT_PATH = ROOT / "crates" / "pg_stats" / "tests" / "fixtures" / "reference_values.rs"

SEED = 20261127
PREC = 80  # 고정밀 계산의 기본 자릿수
getcontext().prec = PREC
# 10^(-백만) 같은 아주 작은 중간값도 0으로 꺼지지 않게 지수 범위를 넓힌다.
getcontext().Emax = 10**15
getcontext().Emin = -(10**15)

HALF = D("0.5")


# ================================================================ 고정밀 계산


_PI_CACHE: dict[int, D] = {}


def pi_hp() -> D:
    """현재 자릿수의 π (decimal 모듈 문서의 급수)."""
    prec = getcontext().prec
    if prec not in _PI_CACHE:
        with localcontext() as ctx:
            ctx.prec = prec + 5
            lasts, t, s, n, na, d, da = D(0), D(3), D(3), 1, 0, 0, 24
            while s != lasts:
                lasts = s
                n, na = n + na, na + 8
                d, da = d + da, da + 32
                t = (t * n) / d
                s += t
        _PI_CACHE[prec] = +s
    return _PI_CACHE[prec]


def bernoulli(nmax: int) -> list[Fraction]:
    """베르누이 수 B_0..B_nmax."""
    out = [Fraction(0)] * (nmax + 1)
    out[0] = Fraction(1)
    for m in range(1, nmax + 1):
        s = Fraction(0)
        for k in range(m):
            s += Fraction(math.comb(m + 1, k)) * out[k]
        out[m] = -s / (m + 1)
    return out


_BERN = bernoulli(72)
_STIRLING_SHIFT = 60
_STIRLING_TERMS = 35


def lgamma_hp(z: D) -> D:
    """ln Γ(z), z > 0. 인수를 60 위로 밀어 올린 뒤 Stirling 급수 35항(잘라낸 나머지 < 1e-83)."""
    z = D(z)
    prod = D(1)
    while z < _STIRLING_SHIFT:
        prod *= z
        z += 1
    s = (z - HALF) * z.ln() - z + (2 * pi_hp()).ln() / 2
    zi = 1 / z
    z2 = zi * zi
    term = zi
    for k in range(1, _STIRLING_TERMS + 1):
        c = _BERN[2 * k] / (2 * k * (2 * k - 1))
        s += D(c.numerator) / D(c.denominator) * term
        term *= z2
    return s - prod.ln()


_LBETA_CACHE: dict[tuple[str, str], D] = {}


def lbeta_hp(a: D, b: D) -> D:
    """ln B(a, b)."""
    key = (str(a), str(b))
    if key not in _LBETA_CACHE:
        _LBETA_CACHE[key] = lgamma_hp(a) + lgamma_hp(b) - lgamma_hp(a + b)
    return _LBETA_CACHE[key]


def ibeta_cf_hp(a: D, b: D, x: D, y: D) -> D:
    """I_x(a, b)를 고전 연분수(Numerical Recipes 6.4절)로 계산한다. y = 1 - x를 따로 받는다.

    x < (a + 1) / (a + b + 2)에서 빨리 수렴한다.
    """
    eps = D(10) ** (-(getcontext().prec - 12))
    tiny = D(10) ** (-10 * getcontext().prec)
    qab, qap, qam = a + b, a + 1, a - 1
    c = D(1)
    d = 1 - qab * x / qap
    if d == 0:
        d = tiny
    d = 1 / d
    h = d
    m = 0
    while True:
        m += 1
        m2 = 2 * m
        aa = m * (b - m) * x / ((qam + m2) * (a + m2))
        d = 1 + aa * d
        if d == 0:
            d = tiny
        c = 1 + aa / c
        if c == 0:
            c = tiny
        d = 1 / d
        h *= d * c
        aa = -(a + m) * (qab + m) * x / ((a + m2) * (qap + m2))
        d = 1 + aa * d
        if d == 0:
            d = tiny
        c = 1 + aa / c
        if c == 0:
            c = tiny
        d = 1 / d
        delta = d * c
        h *= delta
        if abs(delta - 1) < eps:
            break
        if m > 2_000_000:
            raise RuntimeError(f"연분수가 수렴하지 않음: a={a} b={b} x={x}")
    ln_pref = a * x.ln() + b * y.ln() - lbeta_hp(a, b)
    return ln_pref.exp() * h / a


def ibeta_series_hp(a: D, b: D, x: D, y: D) -> D:
    """I_x(a, b) = x^a y^b / (a B(a, b)) · Σ Π (a+b+k)/(a+1+k) x^k. 연분수와 맞춰 보는 용도."""
    pref = (a * x.ln() + b * y.ln() - lbeta_hp(a, b)).exp() / a
    eps = D(10) ** (-(getcontext().prec - 8))
    s = D(1)
    term = D(1)
    n = 0
    while True:
        term *= (a + b + n) / (a + 1 + n) * x
        s += term
        n += 1
        if term < eps * s:
            break
        if n > 3_000_000:
            raise RuntimeError("급수가 수렴하지 않음")
    return pref * s


def ibeta_hp(a: D, b: D, x: D, y: D) -> tuple[D, D]:
    """(I_x(a, b), 1 - I_x(a, b)). 연분수가 빨리 수렴하는 쪽을 직접 계산하고 다른 쪽은 1에서 뺀다."""
    if x <= 0:
        return D(0), D(1)
    if y <= 0:
        return D(1), D(0)
    if x <= (a + 1) / (a + b + 2):
        p = ibeta_cf_hp(a, b, x, y)
        return p, 1 - p
    q = ibeta_cf_hp(b, a, y, x)
    return 1 - q, q


def t_pair_hp(t: D, nu: D) -> tuple[D, D]:
    """(P(T > t), P(0 < T < t)), t >= 0. x = ν/(ν+t²)와 y = t²/(ν+t²)를 따로 계산한다."""
    t = D(t)
    nu = D(nu)
    t2 = t * t
    x = nu / (nu + t2)
    y = t2 / (nu + t2)
    p, q = ibeta_hp(nu / 2, HALF, x, y)
    return p / 2, q / 2


def t_pdf_hp(t: D, nu: D) -> D:
    """t 분포의 밀도."""
    lnc = -(nu.ln() / 2) - lbeta_hp(nu / 2, HALF)
    return (lnc - (nu + 1) / 2 * (1 + t * t / nu).ln()).exp()


def t_isf_hp(q: float, nu: float, start: float) -> D:
    """P(T > t) = q인 t를 고정밀 뉴턴 방법으로 구한다. q는 float의 정확한 이진값으로 본다."""
    qd = D(q)
    nud = D(nu)
    target_central = HALF - qd
    t = D(start)
    for _ in range(200):
        tail, central = t_pair_hp(t, nud)
        pdf = t_pdf_hp(t, nud)
        # 작은 쪽을 맞추면 자릿수를 잃지 않는다.
        step = (target_central - central) / pdf if qd > D("0.25") else (tail - qd) / pdf
        t += step
        if t <= 0:
            t = (t - step) / 2
            continue
        if abs(step) <= abs(t) * D(10) ** -45:
            return t
    raise RuntimeError(f"고정밀 뉴턴이 수렴하지 않음: q={q} nu={nu}")


def norm_sf_hp(z: D) -> D:
    """P(Z > z), z >= 0. 급수 Φ(z) - ½ = φ(z)(z + z³/3 + z⁵/15 + …)를 넉넉한 자릿수로 더한다."""
    z = D(z)
    with localcontext() as ctx:
        # ½에서 빼면서 잃는 자릿수(약 z²/4.6)만큼 더 잡는다.
        ctx.prec = PREC + 40 + int(float(z) ** 2 / 4.6)
        pdf = (-(z * z) / 2).exp() / (2 * pi_hp()).sqrt()
        eps = D(10) ** (-(ctx.prec - 5))
        term = z
        s = z
        k = 0
        while True:
            k += 1
            term = term * z * z / (2 * k + 1)
            s += term
            if term < eps * s:
                break
        r = HALF - pdf * s
    return +r


def norm_pdf_hp(z: D) -> D:
    return (-(z * z) / 2).exp() / (2 * pi_hp()).sqrt()


def norm_isf_hp(q: float, start: float) -> D:
    """P(Z > z) = q인 z (0 < q < 0.5). 고정밀 뉴턴."""
    qd = D(q)
    z = D(start)
    for _ in range(100):
        step = (norm_sf_hp(z) - qd) / norm_pdf_hp(z)
        z += step
        if abs(step) <= abs(z) * D(10) ** -45:
            return z
    raise RuntimeError(f"정규 분위수 뉴턴이 수렴하지 않음: q={q}")


def dsqrt(fr: Fraction) -> D:
    """분수의 제곱근(80자리)."""
    return (D(fr.numerator) / D(fr.denominator)).sqrt()


def dfrac(fr: Fraction) -> D:
    return D(fr.numerator) / D(fr.denominator)


def rel_dev(got: float, want) -> float:
    """상대 차이(기준이 0이면 절대 차이)."""
    want_d = D(want) if not isinstance(want, D) else want
    if want_d == 0:
        return abs(got)
    return float(abs(D(got) - want_d) / abs(want_d))


# ================================================================ Rust 상수 적기


def lit(x) -> str:
    """f64 리터럴. 다시 읽으면 같은 값이 되는 가장 짧은 표기다."""
    v = float(x)
    if not math.isfinite(v):
        raise ValueError(f"유한하지 않은 값: {x!r}")
    return repr(v)


def opt(x) -> str:
    return "None" if x is None else f"Some({lit(x)})"


def wrap(items: list[str], indent: int) -> str:
    """&[…] 를 110자 안팎에서 줄을 바꿔 적는다."""
    if not items:
        return "&[]"
    one = "&[" + ", ".join(items) + "]"
    if len(one) + indent <= 110:
        return one
    pad = " " * (indent + 4)
    lines: list[str] = []
    cur = ""
    for it in items:
        piece = it + ","
        if cur and len(pad) + len(cur) + 1 + len(piece) > 112:
            lines.append(pad + cur)
            cur = piece
        else:
            cur = piece if not cur else cur + " " + piece
    if cur:
        lines.append(pad + cur)
    return "&[\n" + "\n".join(lines) + "\n" + " " * indent + "]"


def fslice(values, indent: int = 8) -> str:
    return wrap([lit(v) for v in values], indent)


class Out:
    """출력 파일의 줄을 모은다."""

    def __init__(self) -> None:
        self.lines: list[str] = []

    def add(self, text: str = "") -> None:
        self.lines.extend(text.split("\n"))

    def table(self, name: str, ty: str, doc: str, rows: list[str]) -> None:
        for line in doc.split("\n"):
            self.add(f"/// {line}")
        self.add(f"pub const {name}: &[{ty}] = &[")
        for row in rows:
            self.add(f"    {row},")
        self.add("];")
        self.add()

    def struct_rows(self, name: str, ty: str, doc: str, rows: list[list[tuple[str, str]]]) -> None:
        for line in doc.split("\n"):
            self.add(f"/// {line}")
        self.add(f"pub const {name}: &[{ty}] = &[")
        for fields in rows:
            self.add(f"    {ty} {{")
            for key, value in fields:
                self.add(f"        {key}: {value},")
            self.add("    },")
        self.add("];")
        self.add()


STRUCTS = """\
/// 평균의 신뢰구간 기준(분수로 계산한 평균·분산 + scipy.stats.t.isf).
pub struct MeanCiCase {
    pub name: &'static str,
    pub values: &'static [f64],
    pub conf: f64,
    pub mean: f64,
    pub sd: f64,
    pub se: f64,
    pub df: f64,
    pub t: f64,
    pub half_width: f64,
    pub lower: f64,
    pub upper: f64,
    pub rel_precision: Option<f64>,
}

/// Welch 차이 구간 기준. `scipy`는 scipy.stats.ttest_ind(equal_var=False)가 준 (자유도, 하한, 상한)이고
/// 값이 너무 크거나 작아 scipy가 계산하지 못하면 `None`이다.
pub struct WelchCase {
    pub name: &'static str,
    pub reference: &'static [f64],
    pub condition: &'static [f64],
    pub conf: f64,
    pub mean_ref: f64,
    pub mean_cond: f64,
    pub diff: f64,
    pub rel_change: Option<f64>,
    pub se: f64,
    pub df: Option<f64>,
    pub t: Option<f64>,
    pub half_width: f64,
    pub lower: f64,
    pub upper: f64,
    pub scipy: Option<(f64, f64, f64)>,
}

/// 비율 잭나이프 기준(분수 계산). `numpy`는 numpy로 직접 계산한 (조건값, 표준오차)이고
/// float 계산이 넘치거나 0으로 꺼지는 경우는 `None`이다. 하한·상한은 범위로 자르기 전 값이다.
pub struct RatioCase {
    pub name: &'static str,
    pub pairs: &'static [(f64, f64)],
    pub conf: f64,
    pub n: usize,
    pub n_skipped: usize,
    pub estimate: f64,
    pub se: f64,
    pub df: f64,
    pub t: f64,
    pub half_width: f64,
    pub lower: f64,
    pub upper: f64,
    pub numpy: Option<(f64, f64)>,
}

/// 일반형 잭나이프(GPD) 기준. die마다 [깊이 합, 걸친 grain 수, 위 ECD 합, 위 grain 수, 아래 ECD 합,
/// 아래 grain 수]이고 GPD = (깊이 합/걸친 수) / max(위 ECD 합/위 수, 아래 ECD 합/아래 수)다.
/// `ci`는 (표준오차, t, 반폭, 하한, 상한)이고 die 하나를 뺀 값을 정의할 수 없으면 `None`이다.
pub struct GpdCase {
    pub name: &'static str,
    pub units: &'static [[f64; 6]],
    pub conf: f64,
    pub estimate: f64,
    pub loo_undefined: usize,
    pub ci: Option<(f64, f64, f64, f64, f64)>,
    pub numpy: Option<(f64, f64)>,
}

/// 두 조건의 잭나이프 차이 기준. `reference`, `condition`은 RATIO_CASES의 번호다.
pub struct JackDiffCase {
    pub name: &'static str,
    pub reference: usize,
    pub condition: usize,
    pub conf: f64,
    pub diff: f64,
    pub se: f64,
    pub df: Option<f64>,
    pub t: Option<f64>,
    pub half_width: f64,
    pub lower: f64,
    pub upper: f64,
}

/// 수동 비교 합격 판정 기준. `scipy`는 scipy.stats.ttest_ind(a, b, equal_var=False)의 90% 구간이다.
pub struct ManualCase {
    pub name: &'static str,
    pub ratios_a: &'static [f64],
    pub ratios_b: &'static [f64],
    pub mean_a: f64,
    pub mean_b: f64,
    pub sd_a: f64,
    pub sd_b: f64,
    pub cv_a: f64,
    pub cv_b: f64,
    pub scattered_a: bool,
    pub scattered_b: bool,
    pub diff: f64,
    pub se: f64,
    pub df: f64,
    pub t: f64,
    pub lower: f64,
    pub upper: f64,
    pub pass: bool,
    pub common_bias: f64,
    pub scipy: (f64, f64),
}

/// 분포 요약 기준. `percentiles`는 PERCENTILE_PS 순서의 numpy.percentile 값, 평균·표준편차는 분수 계산.
pub struct SummaryCase {
    pub name: &'static str,
    pub values: &'static [f64],
    pub mean: f64,
    pub sd: Option<f64>,
    pub percentiles: &'static [f64],
}

/// 주어진 경계로 세기 기준(numpy.histogram).
pub struct CountCase {
    pub name: &'static str,
    pub values: &'static [f64],
    pub edges: &'static [f64],
    pub counts: &'static [u64],
    pub below: u64,
    pub above: u64,
}

/// 자동 경계 기준. `fd_bins`는 numpy.histogram_bin_edges(x, "fd")의 구간 수(IQR이 0이면 `None`),
/// `edges`는 문서의 규칙을 분수로 따로 구현해 얻은 경계, `counts`는 그 경계로 numpy.histogram이 센 값.
pub struct AutoHistCase {
    pub name: &'static str,
    pub values: &'static [f64],
    pub fd_bins: Option<usize>,
    pub edges: &'static [f64],
    pub counts: &'static [u64],
}
"""


# ================================================================ t 분포·정규분포·특수 함수 표


T_DFS = (
    [float(v) for v in range(1, 31)]
    + [35.0, 40.0, 45.0, 50.0, 60.0, 70.0, 80.0, 90.0, 100.0, 120.0, 150.0, 200.0, 300.0, 500.0]
    + [1e3, 2e3, 5e3, 1e4, 2e4, 5e4, 1e5, 2e5, 5e5, 1e6]
    # 정수가 아닌 자유도(Welch-Satterthwaite)
    + [1.5, 2.25, 3.7, 4.321, 5.5, 7.77, 9.999, 12.34, 18.6, 26.05, 33.3, 47.9, 99.5, 256.4, 1234.5, 54321.9]
    + [999999.5]
)
T_PS = [0.9, 0.95, 0.975, 0.99, 0.995, 0.999, 0.9995, 0.9999, 1 - 1e-6, 1 - 1e-9]
T_PS += [0.6, 0.75, 0.8, 0.1, 0.05, 0.025, 0.005, 0.001]
T_CONFS = [0.8, 0.9, 0.95, 0.98, 0.99, 0.999]

HP_DFS = [0.5, 1.0, 1.5, 2.0, 3.0, 4.0, 5.0, 7.3, 10.0, 30.0, 100.0, 1000.5, 1e4, 1e6]
HP_QS = [0.4999999, 0.499, 0.45, 0.4, 0.3, 0.2500001, 0.25, 0.2, 0.1, 0.05, 0.025, 0.005, 1e-3, 1e-6, 1e-10]
HP_QS += [1e-20, 1e-50]
HP_TS = [1e-10, 1e-3, 0.1, 0.5, 1.0, 2.0, 3.5, 6.0, 12.0, 50.0, 1e3, 1e6]


def build_t_tables(out: Out, report: list[str]) -> None:
    rows = []
    for df in T_DFS:
        for p in T_PS:
            rows.append(f"({lit(p)}, {lit(df)}, {lit(stats.t.ppf(p, df))})")
    out.table("T_PPF", "(f64, f64, f64)", "(p, 자유도, scipy.stats.t.ppf(p, 자유도))", rows)

    rows = []
    for df in T_DFS:
        for conf in T_CONFS:
            q = 0.5 * (1.0 - conf)  # pg_stats::t_critical과 같은 float 계산
            rows.append(f"({lit(conf)}, {lit(df)}, {lit(stats.t.isf(q, df))})")
    out.table(
        "T_CRIT",
        "(f64, f64, f64)",
        "(신뢰수준, 자유도, scipy.stats.t.isf(0.5 * (1 - 신뢰수준), 자유도))",
        rows,
    )

    # 고정밀 분위수. scipy 값은 시작값으로만 쓰고 차이를 잰다.
    rows = []
    worst_far = (0.0, None)
    worst_near = (0.0, None)
    for df in HP_DFS:
        for q in HP_QS:
            start = float(stats.t.isf(q, df))
            t = t_isf_hp(q, df, start)
            rows.append(f"({lit(q)}, {lit(df)}, {lit(t)})")
            dev = rel_dev(start, t)
            if q <= 0.45:
                if dev > worst_far[0]:
                    worst_far = (dev, (q, df))
            elif dev > worst_near[0]:
                worst_near = (dev, (q, df))
    out.table(
        "T_ISF_HP",
        "(f64, f64, f64)",
        "(꼬리 확률 q, 자유도, P(T > t) = q인 t). 고정밀 계산.",
        rows,
    )
    report.append(f"scipy.stats.t.isf vs 고정밀: q <= 0.45에서 최대 상대 차이 {worst_far[0]:.2e} {worst_far[1]}")
    report.append(f"scipy.stats.t.isf vs 고정밀: q > 0.45에서 최대 상대 차이 {worst_near[0]:.2e} {worst_near[1]}")

    # 고정밀 꼬리 확률.
    rows = []
    worst = (0.0, None)
    for df in HP_DFS:
        for t in HP_TS:
            tail, central = t_pair_hp(D(t), D(df))
            rows.append(f"({lit(t)}, {lit(df)}, {lit(tail)}, {lit(central)})")
            if float(tail) > 1e-300:
                dev = rel_dev(float(stats.t.sf(t, df)), tail)
                if dev > worst[0]:
                    worst = (dev, (t, df))
    out.table(
        "T_SF_HP",
        "(f64, f64, f64, f64)",
        "(t, 자유도, P(T > t), P(0 < T < t)). 고정밀 계산.",
        rows,
    )
    report.append(f"scipy.stats.t.sf vs 고정밀: 최대 상대 차이 {worst[0]:.2e} {worst[1]}")

    # 1보다 작은 자유도. 답이 f64 범위 안(1e300 미만)인 경우와 확실히 넘는(1e310 초과) 경우를 나눠 적는다.
    rows = []
    overflow_rows = []
    worst = (0.0, None)
    scipy_wrong = []
    for df in SMALL_DFS:
        for q in SMALL_QS:
            nud = D(df)
            qd = D(q)
            if t_pair_hp(D("1e310"), nud)[0] > qd:
                overflow_rows.append(f"({lit(q)}, {lit(df)})")
                continue
            if t_pair_hp(D("1e300"), nud)[0] >= qd:
                continue  # 1e300과 1e310 사이: 어느 쪽 표에도 넣지 않는다.
            t = t_isf_hp(q, df, t_isf_start_hp(qd, nud))
            rows.append(f"({lit(q)}, {lit(df)}, {lit(t)})")
            dev = rel_dev(float(stats.t.isf(q, df)), t)
            if dev > 1e-6:
                scipy_wrong.append((q, df))
            elif dev > worst[0]:
                worst = (dev, (q, df))
    out.table(
        "T_ISF_SMALL_DF_HP",
        "(f64, f64, f64)",
        "(꼬리 확률 q, 1보다 작은 자유도, P(T > t) = q인 t). 고정밀 계산. 답이 1e300보다 작은 경우만.",
        rows,
    )
    out.table(
        "T_ISF_SMALL_DF_OVERFLOW",
        "(f64, f64)",
        "(꼬리 확률 q, 1보다 작은 자유도): P(T > t) = q인 t가 1e310보다 커서 f64에 담을 수 없는 경우.",
        overflow_rows,
    )
    report.append(
        f"scipy.stats.t.isf vs 고정밀 (자유도 < 1, 답 < 1e300, {len(rows)}개): scipy가 쓸 만한 곳의 최대 상대 차이 "
        f"{worst[0]:.2e} {worst[1]}, scipy가 틀린 값(상대 차이 1e-6 초과)을 내는 곳 {len(scipy_wrong)}개 {scipy_wrong}"
    )


def t_isf_start_hp(qd: D, nud: D) -> float:
    """P(T > t) = q인 t의 시작값: log10(t)를 -330과 300 사이에서 이분법으로 좁힌다(상대 오차 1e-13쯤).

    scipy.stats.t.isf는 자유도가 작고 답이 1e152를 넘으면 틀린 값을 내서 시작값으로 쓰지 못한다.
    """
    lo, hi = -330.0, 300.0
    with localcontext() as ctx:
        ctx.prec = 40
        for _ in range(52):
            mid = 0.5 * (lo + hi)
            if t_pair_hp(D(10) ** D(mid), nud)[0] > qd:
                lo = mid
            else:
                hi = mid
    return 10.0 ** (0.5 * (lo + hi))


SMALL_DFS = [0.001, 0.002, 0.005, 0.01, 0.03, 0.1, 0.3, 0.75]
SMALL_QS = [0.4999999, 0.49, 0.45, 0.4, 0.35, 0.3, 0.26, 0.2500001, 0.25, 0.2, 0.1, 0.05, 0.025, 0.005, 1e-3, 1e-6]


NORM_QS =[0.4999999, 0.49, 0.45, 0.4, 0.3, 0.2, 0.1, 0.0751, 0.075, 0.0749, 0.05, 0.025, 0.01, 0.005, 1e-3]
NORM_QS += [1e-5, 1e-8, 1e-10, 1.5e-11, 1.3e-11, 1e-12, 1e-20, 1e-50, 1e-100, 1e-200, 1e-300]
NORM_PS = [0.5, 0.51, 0.6, 0.75, 0.9, 0.925, 0.95, 0.975, 0.99, 0.995, 0.999, 1 - 1e-6, 1 - 1e-9, 1 - 1e-12]
NORM_ZS = [1e-8, 0.1, 0.5, 1.0, 1.4999, 1.5, 1.5001, 2.0, 3.0, 5.0, 8.0, 12.0, 20.0, 30.0, 37.0]


def build_norm_tables(out: Out, report: list[str]) -> None:
    rows = []
    worst = (0.0, None)
    for q in NORM_QS:
        start = -float(special.ndtri(q))
        z = norm_isf_hp(q, start if start > 0 else 1e-7)
        rows.append(f"({lit(q)}, {lit(z)})")
        dev = rel_dev(start, z)
        if dev > worst[0]:
            worst = (dev, q)
    out.table("NORM_ISF_HP", "(f64, f64)", "(꼬리 확률 q, P(Z > z) = q인 z). 고정밀 계산.", rows)
    report.append(f"scipy.special.ndtri vs 고정밀: 최대 상대 차이 {worst[0]:.2e} (q={worst[1]})")

    rows = [f"({lit(p)}, {lit(special.ndtri(p))})" for p in NORM_PS]
    out.table("NORM_PPF", "(f64, f64)", "(p, scipy.special.ndtri(p))", rows)

    rows = []
    worst = (0.0, None)
    for z in NORM_ZS:
        sf = norm_sf_hp(D(z))
        rows.append(f"({lit(z)}, {lit(sf)})")
        dev = rel_dev(float(special.ndtr(-z)), sf)
        if dev > worst[0]:
            worst = (dev, z)
    out.table("NORM_SF_HP", "(f64, f64)", "(z, P(Z > z)). 고정밀 계산.", rows)
    report.append(f"scipy.special.ndtr vs 고정밀: 최대 상대 차이 {worst[0]:.2e} (z={worst[1]})")


BETA_ABS = [
    (0.5, 0.5),
    (1.0, 1.0),
    (2.0, 3.0),
    (5.0, 2.0),
    (0.3, 7.0),
    (7.0, 0.3),
    (10.0, 10.0),
    (30.0, 45.0),
    (100.0, 3.0),
    (2.5, 0.5),
    (50.0, 0.5),
    (500.0, 0.5),
    (0.5, 500.0),
    (1000.0, 2000.0),
    (12345.5, 0.5),
    (1e5, 1e5),
]
BETA_XS = [1e-10, 1e-3, 0.01, 0.1, 0.25, 0.5, 0.75, 0.9, 0.99, 0.999]


def build_special_tables(out: Out, report: list[str]) -> None:
    # 불완전 베타.
    rows = []
    worst = (0.0, None)
    checked = 0
    for a, b in BETA_ABS:
        mean = a / (a + b)
        sd = math.sqrt(a * b / ((a + b) ** 2 * (a + b + 1)))
        xs = list(BETA_XS)
        for k in (-3.0, -1.0, 0.0, 1.0, 3.0):
            x = mean + k * sd
            if 0.0 < x < 1.0:
                xs.append(x)
        for x in xs:
            ad, bd, xd = D(a), D(b), D(x)
            yd = 1 - xd
            p, q = ibeta_hp(ad, bd, xd, yd)
            rows.append(f"({lit(a)}, {lit(b)}, {lit(x)}, {lit(p)}, {lit(q)})")
            # 급수와 맞춰 본다(급수가 빨리 끝나는 곳만).
            if x <= 0.6 and (a + b) * x < 2000:
                s = ibeta_series_hp(ad, bd, xd, yd)
                if p != 0 and abs(s - p) > abs(p) * D(10) ** -40:
                    raise RuntimeError(f"연분수와 급수가 다름: a={a} b={b} x={x}")
                checked += 1
            small = min(p, q)
            if float(small) > 1e-290:
                got = float(special.betainc(a, b, x)) if p <= q else float(special.betaincc(a, b, x))
                dev = rel_dev(got, small)
                if dev > worst[0]:
                    worst = (dev, (a, b, x))
    out.table(
        "INC_BETA_HP",
        "(f64, f64, f64, f64, f64)",
        "(a, b, x, I_x(a, b), 1 - I_x(a, b)). 고정밀 계산.",
        rows,
    )
    report.append(f"불완전 베타: 고전 연분수와 급수를 {checked}개 점에서 맞춰 봄(40자리 일치)")
    report.append(f"scipy.special.betainc/betaincc vs 고정밀(작은 쪽): 최대 상대 차이 {worst[0]:.2e} {worst[1]}")

    # ln Γ.
    xs = [1e-300, 1e-10, 1e-3, 0.1, 0.5, 0.9, 1.0, 1.1, 1.5, 2.0, 2.5, 3.0, 4.5, 7.0, 9.99, 10.0, 10.01, 12.5]
    xs += [25.0, 100.0, 1e3, 12345.678, 1e6, 1e10, 1e15, 1e100, 1e300]
    rows = []
    worst = (0.0, None)
    for x in xs:
        v = lgamma_hp(D(x))
        if x in (1.0, 2.0):
            v = D(0)  # 정확히 0이다(고정밀 계산은 1e-80 수준의 꼬리를 남긴다).
        rows.append(f"({lit(x)}, {lit(v)})")
        dev = abs(float(special.gammaln(x)) - float(v)) / max(1.0, abs(float(v)))
        if dev > worst[0]:
            worst = (dev, x)
    out.table("LN_GAMMA_HP", "(f64, f64)", "(x, ln Γ(x)). 고정밀 계산.", rows)
    report.append(f"scipy.special.gammaln vs 고정밀: 최대 차이(값이 1보다 크면 상대) {worst[0]:.2e} (x={worst[1]})")

    # ln B.
    pairs = [(0.5, 0.5), (1.0, 1.0), (2.5, 0.5), (0.5, 5e5), (5e5, 0.5), (10.0, 10.0), (9.5, 10.5)]
    pairs += [(100.0, 200.0), (1e6, 1e6), (3.0, 1e10), (1e-5, 1e-5), (0.01, 50.0), (1e8, 2e-3), (123.456, 0.5)]
    pairs += [(15.0, 0.5), (1e15, 1e15), (0.5, 5e24), (4.0, 12.0), (0.25, 9.75), (37.5, 0.5)]
    rows = []
    worst = (0.0, None)
    for a, b in pairs:
        v = lbeta_hp(D(a), D(b))
        if (a, b) == (1.0, 1.0):
            v = D(0)
        rows.append(f"({lit(a)}, {lit(b)}, {lit(v)})")
        dev = abs(float(special.betaln(a, b)) - float(v)) / max(1.0, abs(float(v)))
        if dev > worst[0]:
            worst = (dev, (a, b))
    out.table("LN_BETA_HP", "(f64, f64, f64)", "(a, b, ln B(a, b)). 고정밀 계산.", rows)
    report.append(f"scipy.special.betaln vs 고정밀: 최대 차이(값이 1보다 크면 상대) {worst[0]:.2e} {worst[1]}")


# ================================================================ 평균·Welch·잭나이프·수동 비교


def t_crit(conf: float, df: float) -> float:
    """양쪽 신뢰구간의 t 임계값(scipy)."""
    return float(stats.t.isf(0.5 * (1.0 - conf), df))


def exact_moments(values: list[float]) -> tuple[Fraction, Fraction]:
    """(평균, 편차 제곱합)을 분수로 반올림 없이 계산한다."""
    xs = [Fraction(v) for v in values]
    mean = sum(xs, Fraction(0)) / len(xs)
    ss = sum(((x - mean) ** 2 for x in xs), Fraction(0))
    return mean, ss


def build_mean_ci(out: Out, rng: np.random.Generator) -> None:
    cases: list[tuple[str, list[float], float]] = []

    def add(name: str, values, conf: float) -> None:
        cases.append((name, [float(v) for v in values], conf))

    add("die5_typical", np.round(rng.normal(1.05, 0.06, 5), 6), 0.95)
    add("die2", np.round(rng.normal(0.8, 0.05, 2), 6), 0.95)
    add("die3_conf90", np.round(rng.normal(2.4, 0.3, 3), 6), 0.90)
    add("die8_conf99", np.round(rng.normal(1.3, 0.1, 8), 6), 0.99)
    add("die30_conf80", np.round(rng.normal(0.62, 0.04, 30), 6), 0.80)
    add("n1000", np.round(rng.lognormal(0.0, 0.5, 1000), 6), 0.95)
    add("all_equal", [0.1] * 7, 0.95)
    add("huge_1e300", rng.normal(1.0, 0.05, 6) * 1e300, 0.95)
    add("tiny_1e-300", rng.normal(1.0, 0.05, 6) * 1e-300, 0.95)
    add("offset_1e9", 1e9 + rng.normal(0.0, 1e-3, 10), 0.95)
    add("negative_mean", np.round(rng.normal(-3.2, 0.4, 7), 6), 0.95)
    add("near_zero_mean", np.round(rng.normal(0.001, 1.0, 9), 6), 0.95)

    rows = []
    for name, values, conf in cases:
        n = len(values)
        mean, ss = exact_moments(values)
        var = ss / (n - 1)
        sd = dsqrt(var)
        se = dsqrt(var / n)
        t = t_crit(conf, n - 1)
        hw = D(t) * se
        mean_d = dfrac(mean)
        rows.append(
            [
                ("name", f'"{name}"'),
                ("values", fslice(values)),
                ("conf", lit(conf)),
                ("mean", lit(mean_d)),
                ("sd", lit(sd)),
                ("se", lit(se)),
                ("df", lit(n - 1)),
                ("t", lit(t)),
                ("half_width", lit(hw)),
                ("lower", lit(mean_d - hw)),
                ("upper", lit(mean_d + hw)),
                ("rel_precision", opt(None if mean == 0 else hw / abs(mean_d))),
            ]
        )
    out.struct_rows("MEAN_CI_CASES", "MeanCiCase", "평균의 신뢰구간 기준.", rows)


def welch_exact(reference: list[float], condition: list[float], conf: float) -> dict:
    """Welch 구간을 분수로 계산한다(t 임계값만 scipy)."""
    na, nb = len(reference), len(condition)
    ma, ssa = exact_moments(reference)
    mb, ssb = exact_moments(condition)
    va = ssa / (na - 1) / na
    vb = ssb / (nb - 1) / nb
    diff = mb - ma
    se2 = va + vb
    res = {
        "mean_ref": dfrac(ma),
        "mean_cond": dfrac(mb),
        "diff": dfrac(diff),
        "rel_change": None if ma == 0 else dfrac(diff / ma),
        "se": dsqrt(se2),
    }
    if se2 == 0:
        res.update(df=None, t=None, hw=D(0))
    else:
        df = se2**2 / (va**2 / (na - 1) + vb**2 / (nb - 1))
        df_f = df.numerator / df.denominator
        t = t_crit(conf, df_f)
        res.update(df=df_f, t=t, hw=D(t) * res["se"])
    res["lower"] = res["diff"] - res["hw"]
    res["upper"] = res["diff"] + res["hw"]
    return res


def scipy_welch(reference: list[float], condition: list[float], conf: float):
    """scipy.stats.ttest_ind(Welch)의 (자유도, 하한, 상한). 계산이 안 되면 None."""
    with np.errstate(all="ignore"), warnings.catch_warnings():
        warnings.simplefilter("ignore")  # 값이 모두 같은 조건에서 scipy가 내는 자릿수 손실 경고
        try:
            res = stats.ttest_ind(condition, reference, equal_var=False)
            ci = res.confidence_interval(confidence_level=conf)
            vals = (float(res.df), float(ci.low), float(ci.high))
        except Exception:  # noqa: BLE001 - 기준을 못 만든 경우로만 다룬다
            return None
    return vals if all(math.isfinite(v) for v in vals) else None


def build_welch(out: Out, rng: np.random.Generator, report: list[str]) -> None:
    cases: list[tuple[str, list[float], list[float], float]] = []

    def add(name: str, reference, condition, conf: float) -> None:
        cases.append((name, [float(v) for v in reference], [float(v) for v in condition], conf))

    def r(mean: float, sd: float, n: int):
        return np.round(rng.normal(mean, sd, n), 6)

    add("typical_5_5", r(1.05, 0.05, 5), r(1.21, 0.08, 5), 0.95)
    add("n2_n2", r(0.9, 0.05, 2), r(1.0, 0.07, 2), 0.95)
    add("n2_n30", r(2.0, 0.3, 2), r(2.2, 0.1, 30), 0.95)
    add("n8_n12_conf90", r(0.75, 0.04, 8), r(0.71, 0.09, 12), 0.90)
    add("n20_n25_conf99", r(1.5, 0.2, 20), r(1.62, 0.15, 25), 0.99)
    add("ref_zero_variance", [1.25] * 4, r(1.4, 0.1, 6), 0.95)
    add("both_zero_variance", [1.0] * 3, [1.25] * 4, 0.95)
    add("huge_1e300", rng.normal(1.0, 0.05, 5) * 1e300, rng.normal(1.1, 0.05, 6) * 1e300, 0.95)
    add("tiny_1e-300", rng.normal(1.0, 0.05, 5) * 1e-300, rng.normal(1.1, 0.05, 6) * 1e-300, 0.95)
    add("equal_means", r(3.0, 0.02, 7), r(3.0, 0.5, 7), 0.95)
    add("negative_reference", r(-2.0, 0.2, 6), r(-1.5, 0.3, 5), 0.95)

    rows = []
    worst = 0.0
    unusable = []
    for name, reference, condition, conf in cases:
        e = welch_exact(reference, condition, conf)
        sp = scipy_welch(reference, condition, conf)
        if sp is not None and e["df"] is not None:
            scale = float(abs(e["diff"]) + e["hw"])
            dev = max(
                abs(sp[0] - e["df"]) / e["df"],
                abs(sp[1] - float(e["lower"])) / scale,
                abs(sp[2] - float(e["upper"])) / scale,
            )
            if dev > 1e-6:
                sp = None  # 제곱이 넘치거나 0으로 꺼져 scipy 값이 틀린 경우
            else:
                worst = max(worst, dev)
        else:
            sp = None
        if sp is None:
            unusable.append(name)
        rows.append(
            [
                ("name", f'"{name}"'),
                ("reference", fslice(reference)),
                ("condition", fslice(condition)),
                ("conf", lit(conf)),
                ("mean_ref", lit(e["mean_ref"])),
                ("mean_cond", lit(e["mean_cond"])),
                ("diff", lit(e["diff"])),
                ("rel_change", opt(e["rel_change"])),
                ("se", lit(e["se"])),
                ("df", opt(e["df"])),
                ("t", opt(e["t"])),
                ("half_width", lit(e["hw"])),
                ("lower", lit(e["lower"])),
                ("upper", lit(e["upper"])),
                ("scipy", "None" if sp is None else f"Some(({lit(sp[0])}, {lit(sp[1])}, {lit(sp[2])}))"),
            ]
        )
    out.struct_rows("WELCH_CASES", "WelchCase", "Welch 차이 구간 기준.", rows)
    report.append(f"Welch: 분수 계산과 scipy.stats.ttest_ind의 최대 차이(구간 크기 대비) {worst:.2e}")
    report.append("Welch: scipy 값을 기준으로 쓰지 못한 경우(분산 0 또는 넘침·밑넘침): " + ", ".join(unusable))


def jackknife_exact(full: Fraction, loo: list[Fraction], conf: float) -> dict:
    """전체 값과 하나씩 뺀 값에서 잭나이프 표준오차와 구간을 낸다."""
    n = len(loo)
    lbar = sum(loo, Fraction(0)) / n
    ss = sum(((v - lbar) ** 2 for v in loo), Fraction(0))
    se = dsqrt(ss * (n - 1) / n)
    t = t_crit(conf, n - 1)
    hw = D(t) * se
    est = dfrac(full)
    return {"estimate": est, "se": se, "df": n - 1, "t": t, "hw": hw, "lower": est - hw, "upper": est + hw}


def ratio_exact(pairs: list[tuple[float, float]], conf: float) -> dict:
    valid = [(Fraction(a), Fraction(b)) for a, b in pairs if not (a == 0.0 and b == 0.0)]
    n = len(valid)
    num = sum((a for a, _ in valid), Fraction(0))
    den = sum((b for _, b in valid), Fraction(0))
    loo = [(num - a) / (den - b) for a, b in valid]
    res = jackknife_exact(num / den, loo, conf)
    res["n"] = n
    res["n_skipped"] = len(pairs) - n
    return res


def ratio_numpy(pairs: list[tuple[float, float]]):
    """numpy로 직접 계산한 (조건값, 잭나이프 표준오차)."""
    arr = np.array([p for p in pairs if not (p[0] == 0.0 and p[1] == 0.0)], dtype=np.float64)
    num, den = arr[:, 0], arr[:, 1]
    n = len(num)
    with np.errstate(all="ignore"):
        est = num.sum() / den.sum()
        loo = (num.sum() - num) / (den.sum() - den)
        se = np.sqrt((n - 1) / n * np.sum((loo - loo.mean()) ** 2))
    return float(est), float(se)


def gpd_value(sums: list[Fraction]):
    if sums[1] == 0 or sums[3] == 0 or sums[5] == 0:
        return None
    return (sums[0] / sums[1]) / max(sums[2] / sums[3], sums[4] / sums[5])


def gpd_numpy(units: list[list[float]]):
    arr = np.array(units, dtype=np.float64)
    n = len(arr)

    def value(rows):
        s = rows.sum(axis=0)
        return (s[0] / s[1]) / max(s[2] / s[3], s[4] / s[5])

    with np.errstate(all="ignore"):
        est = value(arr)
        loo = np.array([value(np.delete(arr, i, axis=0)) for i in range(n)])
        se = np.sqrt((n - 1) / n * np.sum((loo - loo.mean()) ** 2))
    return float(est), float(se)


def close_enough(a: float, b: float, tol: float) -> bool:
    return math.isfinite(a) and math.isfinite(b) and abs(a - b) <= tol * max(abs(a), abs(b), 1e-300)


def build_jackknife(out: Out, rng: np.random.Generator, report: list[str]) -> None:
    def bif(n: int, mean_ratio: float, spread: float) -> list[tuple[float, float]]:
        den = np.round(rng.uniform(8.0, 12.0, n), 4)
        ratio = np.clip(rng.normal(mean_ratio, spread, n), 0.0, 1.0)
        num = np.round(den * ratio, 4)
        return [(float(a), float(b)) for a, b in zip(num, den)]

    base = bif(6, 0.4, 0.1)
    ratio_cases: list[tuple[str, list[tuple[float, float]], float]] = [
        ("bif_typical_6", bif(6, 0.42, 0.08), 0.95),
        ("bif_3_units", bif(3, 0.55, 0.1), 0.95),
        ("bif_12_conf90", bif(12, 0.3, 0.1), 0.90),
        # 구간이 0~1을 벗어나 잘리는 경우(값을 직접 적어 난수와 상관없이 늘 잘리게 한다).
        ("bif_near_one", [(10.0, 10.0), (9.5, 9.5), (9.6, 11.2), (10.4, 10.4), (9.9, 9.9)], 0.95),
        ("bif_near_zero", [(0.0, 10.0), (0.9, 9.5), (0.0, 11.2), (0.1, 10.4), (1.4, 9.9)], 0.95),
        ("bif_with_empty_units", [(0.0, 0.0)] + bif(4, 0.5, 0.1) + [(0.0, 0.0)] + bif(2, 0.5, 0.1), 0.95),
        ("equal_ratios", [(2.0, 8.0), (3.0, 12.0), (2.5, 10.0), (4.0, 16.0)], 0.95),
        ("zero_numerators", [(0.0, 9.5), (0.0, 10.25), (0.0, 11.0)], 0.95),
        ("huge_1e300", [(a * 1e300, b * 1e300) for a, b in base], 0.95),
        ("tiny_1e-300", [(a * 1e-300, b * 1e-300) for a, b in base], 0.95),
        ("mixed_scales", [(a * 1e-200, b * 1e100) for a, b in base], 0.95),
        ("n100", bif(100, 0.35, 0.15), 0.95),
    ]
    exact_by_name = {}
    rows = []
    worst = 0.0
    for name, pairs, conf in ratio_cases:
        e = ratio_exact(pairs, conf)
        exact_by_name[name] = e
        if name == "bif_near_one" and not e["upper"] > 1:
            raise RuntimeError("bif_near_one의 상한이 1을 넘지 않는다")
        if name == "bif_near_zero" and not e["lower"] < 0:
            raise RuntimeError("bif_near_zero의 하한이 0보다 작지 않다")
        est_np, se_np = ratio_numpy(pairs)
        ok = close_enough(est_np, float(e["estimate"]), 1e-9) and (
            close_enough(se_np, float(e["se"]), 1e-6) or (se_np == 0.0 and e["se"] == 0)
        )
        if ok and e["se"] != 0:
            worst = max(worst, rel_dev(est_np, e["estimate"]), rel_dev(se_np, e["se"]))
        rows.append(
            [
                ("name", f'"{name}"'),
                ("pairs", wrap([f"({lit(a)}, {lit(b)})" for a, b in pairs], 8)),
                ("conf", lit(conf)),
                ("n", str(e["n"])),
                ("n_skipped", str(e["n_skipped"])),
                ("estimate", lit(e["estimate"])),
                ("se", lit(e["se"])),
                ("df", lit(e["df"])),
                ("t", lit(e["t"])),
                ("half_width", lit(e["hw"])),
                ("lower", lit(e["lower"])),
                ("upper", lit(e["upper"])),
                ("numpy", f"Some(({lit(est_np)}, {lit(se_np)}))" if ok else "None"),
            ]
        )
    out.struct_rows("RATIO_CASES", "RatioCase", "비율 잭나이프 기준.", rows)
    report.append(f"비율 잭나이프: 분수 계산과 numpy 직접 계산의 최대 상대 차이 {worst:.2e}")

    # 일반형(GPD).
    def gpd_units(n: int, span_counts: list[int] | None = None) -> list[list[float]]:
        units = []
        for i in range(n):
            n_span = int(rng.integers(1, 7)) if span_counts is None else span_counts[i]
            depth = round(float(rng.gamma(4.0, 20.0, n_span).sum()), 3) if n_span else 0.0
            n_top = int(rng.integers(15, 30))
            n_bot = int(rng.integers(15, 30))
            top = round(float(rng.lognormal(5.5, 0.4, n_top).sum()), 3)
            bot = round(float(rng.lognormal(5.5, 0.4, n_bot).sum()), 3)
            units.append([depth, float(n_span), top, float(n_top), bot, float(n_bot)])
        return units

    gpd_cases = [
        ("gpd_5_dies", gpd_units(5), 0.95),
        ("gpd_3_dies", gpd_units(3), 0.95),
        ("gpd_10_dies_conf90", gpd_units(10), 0.90),
        ("gpd_one_die_without_spanning_grains", gpd_units(5, [3, 0, 2, 4, 1]), 0.95),
        ("gpd_undefined_when_one_die_is_left_out", gpd_units(4, [5, 0, 0, 0]), 0.95),
    ]
    rows = []
    worst = 0.0
    for name, units, conf in gpd_cases:
        fr = [[Fraction(v) for v in u] for u in units]
        n = len(fr)

        def sums(skip):
            return [sum((u[c] for i, u in enumerate(fr) if i != skip), Fraction(0)) for c in range(6)]

        full = gpd_value(sums(None))
        loo = [gpd_value(sums(i)) for i in range(n)]
        undefined = sum(1 for v in loo if v is None)
        if undefined:
            ci = "None"
            numpy_part = "None"
        else:
            e = jackknife_exact(full, loo, conf)
            ci = f"Some(({lit(e['se'])}, {lit(e['t'])}, {lit(e['hw'])}, {lit(e['lower'])}, {lit(e['upper'])}))"
            est_np, se_np = gpd_numpy(units)
            worst = max(worst, rel_dev(est_np, e["estimate"]), rel_dev(se_np, e["se"]))
            numpy_part = f"Some(({lit(est_np)}, {lit(se_np)}))"
        rows.append(
            [
                ("name", f'"{name}"'),
                ("units", wrap(["[" + ", ".join(lit(v) for v in u) + "]" for u in units], 8)),
                ("conf", lit(conf)),
                ("estimate", lit(dfrac(full))),
                ("loo_undefined", str(undefined)),
                ("ci", ci),
                ("numpy", numpy_part),
            ]
        )
    out.struct_rows("GPD_CASES", "GpdCase", "일반형 잭나이프(GPD) 기준.", rows)
    report.append(f"GPD 잭나이프: 분수 계산과 numpy 직접 계산의 최대 상대 차이 {worst:.2e}")

    # 두 조건의 차이: 두 잭나이프 표준오차를 Welch 방식으로 합친다.
    names = [c[0] for c in ratio_cases]
    diff_cases = [
        ("typical_vs_12", "bif_typical_6", "bif_12_conf90", 0.95),
        ("three_units_vs_near_one", "bif_3_units", "bif_near_one", 0.95),
        ("near_zero_vs_n100_conf90", "bif_near_zero", "n100", 0.90),
        ("zero_se_vs_typical", "equal_ratios", "bif_typical_6", 0.95),
        ("both_zero_se", "equal_ratios", "zero_numerators", 0.95),
    ]
    rows = []
    for name, ref_name, cond_name, conf in diff_cases:
        a, b = exact_by_name[ref_name], exact_by_name[cond_name]
        diff = b["estimate"] - a["estimate"]
        va, vb = a["se"] ** 2, b["se"] ** 2
        se = (va + vb).sqrt()
        if va + vb == 0:
            df = t = None
            hw = D(0)
        else:
            df = float((va + vb) ** 2 / (va**2 / a["df"] + vb**2 / b["df"]))
            t = t_crit(conf, df)
            hw = D(t) * se
        rows.append(
            [
                ("name", f'"{name}"'),
                ("reference", str(names.index(ref_name))),
                ("condition", str(names.index(cond_name))),
                ("conf", lit(conf)),
                ("diff", lit(diff)),
                ("se", lit(se)),
                ("df", opt(df)),
                ("t", opt(t)),
                ("half_width", lit(hw)),
                ("lower", lit(diff - hw)),
                ("upper", lit(diff + hw)),
            ]
        )
    out.struct_rows("JACK_DIFF_CASES", "JackDiffCase", "두 조건의 잭나이프 차이 기준.", rows)


MANUAL_DIFF_LIMIT = D("0.1")
MANUAL_CV_LIMIT = D("0.04")
MANUAL_CONF = 0.90


def build_manual(out: Out, rng: np.random.Generator, report: list[str]) -> None:
    def r(mean: float, sd: float, n: int) -> list[float]:
        return [float(v) for v in np.round(rng.normal(mean, sd, n), 4)]

    # (이름, A의 비, B의 비, 기대하는 합격 여부, 기대하는 "크게 흩어짐"). None이면 정해 두지 않는다.
    cases = [
        ("pass_common_bias", r(1.08, 0.015, 5), r(1.07, 0.015, 5), True, False),
        # 계획서의 예: 평균 비 1.12와 1.04의 차이는 8%p.
        ("pass_spec_example_8pp", r(1.12, 0.005, 5), r(1.04, 0.005, 5), True, False),
        # 같은 8%p라도 이미지 사이 흩어짐이 크면 구간의 위쪽 끝이 0.10을 넘는다.
        (
            "fail_8pp_with_wider_scatter",
            [1.10, 1.14, 1.12, 1.09, 1.15],
            [1.02, 1.06, 1.04, 1.01, 1.07],
            False,
            False,
        ),
        ("fail_large_diff", r(1.20, 0.02, 5), r(1.02, 0.02, 5), False, None),
        ("fail_wide_interval_scattered", r(1.05, 0.15, 5), r(1.03, 0.15, 5), False, True),
        ("ten_images_scattered", r(1.08, 0.08, 10), r(1.07, 0.08, 10), None, True),
        ("two_images_each", r(1.00, 0.01, 2), r(1.01, 0.01, 2), None, None),
        ("unequal_counts", r(0.95, 0.02, 5), r(0.99, 0.03, 9), None, None),
        ("fail_negative_diff", r(0.90, 0.02, 6), r(1.08, 0.03, 6), False, None),
    ]
    rows = []
    worst = 0.0
    verdicts = []
    for name, a, b, expect_pass, expect_scattered in cases:
        # 차이는 A - B: welch_exact는 (비교 - 기준)을 주므로 B를 기준으로 둔다.
        e = welch_exact(b, a, MANUAL_CONF)
        ma, ssa = exact_moments(a)
        mb, ssb = exact_moments(b)
        sd_a = dsqrt(ssa / (len(a) - 1))
        sd_b = dsqrt(ssb / (len(b) - 1))
        cv_a = sd_a / dfrac(ma)
        cv_b = sd_b / dfrac(mb)
        passed = e["lower"] >= -MANUAL_DIFF_LIMIT and e["upper"] <= MANUAL_DIFF_LIMIT
        # 문턱에 너무 가까운 자료는 기준으로 쓰지 않는다.
        for bound in (e["lower"], e["upper"]):
            if abs(abs(bound) - MANUAL_DIFF_LIMIT) < D("1e-4"):
                raise RuntimeError(f"{name}: 구간 끝이 합격 문턱에 너무 가깝다({bound})")
        for cv in (cv_a, cv_b):
            if abs(cv - MANUAL_CV_LIMIT) < D("1e-4"):
                raise RuntimeError(f"{name}: 변동계수가 문턱에 너무 가깝다({cv})")
            if expect_scattered is not None and (cv > MANUAL_CV_LIMIT) != expect_scattered:
                raise RuntimeError(f"{name}: 흩어짐 표시가 기대와 다르다(변동계수 {cv})")
        if expect_pass is not None and passed != expect_pass:
            raise RuntimeError(f"{name}: 판정이 기대와 다르다({e['lower']} ~ {e['upper']})")
        with np.errstate(all="ignore"), warnings.catch_warnings():
            warnings.simplefilter("ignore")
            ci = stats.ttest_ind(a, b, equal_var=False).confidence_interval(confidence_level=MANUAL_CONF)
        scale = float(abs(e["diff"]) + e["hw"])
        worst = max(worst, abs(ci.low - float(e["lower"])) / scale, abs(ci.high - float(e["upper"])) / scale)
        verdicts.append(f"{name}={'합격' if passed else '불합격'}")
        rows.append(
            [
                ("name", f'"{name}"'),
                ("ratios_a", fslice(a)),
                ("ratios_b", fslice(b)),
                ("mean_a", lit(dfrac(ma))),
                ("mean_b", lit(dfrac(mb))),
                ("sd_a", lit(sd_a)),
                ("sd_b", lit(sd_b)),
                ("cv_a", lit(cv_a)),
                ("cv_b", lit(cv_b)),
                ("scattered_a", "true" if cv_a > MANUAL_CV_LIMIT else "false"),
                ("scattered_b", "true" if cv_b > MANUAL_CV_LIMIT else "false"),
                ("diff", lit(e["diff"])),
                ("se", lit(e["se"])),
                ("df", lit(e["df"])),
                ("t", lit(e["t"])),
                ("lower", lit(e["lower"])),
                ("upper", lit(e["upper"])),
                ("pass", "true" if passed else "false"),
                ("common_bias", lit((dfrac(ma) + dfrac(mb)) / 2 - 1)),
                ("scipy", f"({lit(ci.low)}, {lit(ci.high)})"),
            ]
        )
    out.struct_rows("MANUAL_CASES", "ManualCase", "수동 비교 합격 판정 기준.", rows)
    report.append(f"수동 비교: 분수 계산과 scipy.stats.ttest_ind의 최대 차이(구간 크기 대비) {worst:.2e}")
    report.append("수동 비교 판정: " + ", ".join(verdicts))


# ================================================================ 분포 요약·히스토그램·반올림


PERCENTILE_PS = [0.0, 1.0, 2.5, 10.0, 25.0, 33.3, 50.0, 66.6, 75.0, 90.0, 97.5, 99.0, 100.0]


def build_summary(out: Out, rng: np.random.Generator) -> None:
    cases: list[tuple[str, list[float]]] = [
        ("n1", [3.25]),
        ("n2", [1.5, -0.25]),
        ("n3", [float(v) for v in np.round(rng.normal(10.0, 3.0, 3), 4)]),
        ("n10_normal", [float(v) for v in np.round(rng.normal(5.0, 2.0, 10), 5)]),
        ("n11_normal", [float(v) for v in np.round(rng.normal(-1.0, 4.0, 11), 5)]),
        ("n100_lognormal", [float(v) for v in np.round(rng.lognormal(6.4, 0.45, 100), 2)]),
        ("n1000_lognormal", [float(v) for v in np.round(rng.lognormal(6.4, 0.45, 1000), 2)]),
        ("ties", [1.0, 2.0, 2.0, 3.0, 3.0, 3.0, 4.0, 4.0, 4.0, 4.0, 5.0, 5.0, 5.0, 5.0, 5.0]),
        ("mixed_sign", [float(v) for v in np.round(rng.normal(0.0, 100.0, 37), 3)]),
        ("huge_1e300", [float(v) for v in rng.lognormal(0.0, 0.4, 20) * 1e300]),
        ("tiny_1e-300", [float(v) for v in rng.lognormal(0.0, 0.4, 20) * 1e-300]),
    ]
    out.add("/// 백분위 기준에 쓴 p 값(0~100).")
    out.add(f"pub const PERCENTILE_PS: &[f64] = {fslice(PERCENTILE_PS, 0)};")
    out.add()
    rows = []
    for name, values in cases:
        mean, ss = exact_moments(values)
        sd = None if len(values) < 2 else dsqrt(ss / (len(values) - 1))
        pct = np.percentile(np.array(values, dtype=np.float64), PERCENTILE_PS, method="linear")
        rows.append(
            [
                ("name", f'"{name}"'),
                ("values", fslice(values)),
                ("mean", lit(dfrac(mean))),
                ("sd", opt(sd)),
                ("percentiles", fslice(pct)),
            ]
        )
    out.struct_rows("SUMMARY_CASES", "SummaryCase", "분포 요약 기준.", rows)


def float_edge(i: int, digit: int, exp: int) -> float:
    """십진수 i × digit × 10^exp 에 가장 가까운 float."""
    fr = Fraction(i * digit) * Fraction(10) ** exp
    return fr.numerator / fr.denominator


def cell_range(lo: float, hi: float, digit: int, exp: int) -> tuple[int, int]:
    """폭 digit × 10^exp 격자에서 [lo, hi]를 덮는 칸: float 경계 기준으로 i0·폭 <= lo, hi <= i1·폭."""
    w = Fraction(digit) * Fraction(10) ** exp
    i0 = math.floor(Fraction(lo) / w)
    while float_edge(i0 + 1, digit, exp) <= lo:
        i0 += 1
    while float_edge(i0, digit, exp) > lo:
        i0 -= 1
    i1 = math.ceil(Fraction(hi) / w)
    while float_edge(i1, digit, exp) < hi:
        i1 += 1
    while i1 - 1 > i0 and float_edge(i1 - 1, digit, exp) >= hi:
        i1 -= 1
    if i1 <= i0:
        i1 = i0 + 1
    return i0, i1


def floor_log10(x: float) -> int:
    """10^e <= x 인 가장 큰 정수 e (분수로 정확히)."""
    fr = Fraction(x)
    e = math.floor(math.log10(x))
    while Fraction(10) ** e > fr:
        e -= 1
    while Fraction(10) ** (e + 1) <= fr:
        e += 1
    return e


def fd_target(values: list[float]):
    """Freedman-Diaconis 구간 수 ⌈범위 / (2·IQR·n^(-1/3))⌉. 세제곱근은 정수 비교로 정확히 다룬다."""
    arr = np.array(values, dtype=np.float64)
    q75, q25 = np.percentile(arr, [75.0, 25.0])
    iqr = float(q75) - float(q25)
    if not iqr > 0.0:
        return None
    rng_f = float(arr.max()) - float(arr.min())
    r = Fraction(rng_f) / (2 * Fraction(iqr))  # 구간 수 = ⌈r · n^(1/3)⌉
    cube = r**3 * len(values)
    k = max(1, round(float(r) * len(values) ** (1.0 / 3.0)))
    while Fraction(k) ** 3 < cube:
        k += 1
    while k > 1 and Fraction(k - 1) ** 3 >= cube:
        k -= 1
    # 정수 경계에 너무 가까우면 float 계산의 반올림에 따라 답이 갈리므로 기준으로 쓰지 않는다.
    exact = float(r) * len(values) ** (1.0 / 3.0)
    if abs(exact - round(exact)) < 1e-9:
        raise RuntimeError(f"FD 구간 수가 정수 경계에 걸린다: {exact}")
    return k


def auto_edges_ref(values: list[float]) -> list[float]:
    """pg_stats::auto_bin_edges의 규칙을 분수로 따로 구현한 것."""
    lo, hi = min(values), max(values)
    if lo == hi:
        digit, exp = (1, 0) if lo == 0.0 else (1, floor_log10(abs(lo)) - 1)
        i0, _ = cell_range(lo, lo, digit, exp)
        return [float_edge(i, digit, exp) for i in range(i0 - 2, i0 + 4)]
    n = len(values)
    target = fd_target(values)
    if target is None:
        target = math.ceil(math.log2(n)) + 1  # Sturges
    target = min(max(target, 5), 40)
    digit, exp = 1, floor_log10(hi - lo) + 1
    best = None
    best_gap = None
    for _ in range(24):
        i0, i1 = cell_range(lo, hi, digit, exp)
        bins = i1 - i0
        if bins > 40:
            break
        if bins >= 5:
            gap = abs(bins - target)
            if best_gap is None or gap < best_gap:  # 같은 거리면 먼저 본(폭이 큰) 쪽
                best_gap = gap
                best = (digit, exp, i0, i1)
        digit, exp = {5: (2, exp), 2: (1, exp), 1: (5, exp - 1)}[digit]
    digit, exp, i0, i1 = best
    return [float_edge(i, digit, exp) for i in range(i0, i1 + 1)]


def build_histogram(out: Out, rng: np.random.Generator) -> None:
    def fl(arr) -> list[float]:
        return [float(v) for v in arr]

    grid = fl(np.round(rng.uniform(-1.0, 11.0, 200), 1))
    count_cases = [
        ("grid_edges", grid, [float(i) for i in range(11)]),
        ("irregular_edges", fl(np.round(rng.lognormal(0.0, 0.8, 150), 3)), [0.0, 0.5, 0.75, 1.0, 1.6, 2.5, 4.0, 10.0]),
        ("single_bin", fl(np.round(rng.normal(0.5, 0.4, 60), 3)), [0.0, 1.0]),
        (
            "values_on_edges",
            [0.0, -0.0, 0.5, 0.5, 1.0, 1.0, 1.0000000000000002, 0.9999999999999999, 0.49999999999999994, -5e-324],
            [0.0, 0.5, 1.0],
        ),
        ("decimal_edges", fl(np.round(rng.uniform(0.0, 1.0, 300), 2)), [float_edge(i, 1, -1) for i in range(11)]),
    ]
    rows = []
    for name, values, edges in count_cases:
        arr = np.array(values, dtype=np.float64)
        counts, _ = np.histogram(arr, bins=np.array(edges, dtype=np.float64))
        rows.append(
            [
                ("name", f'"{name}"'),
                ("values", fslice(values)),
                ("edges", fslice(edges)),
                ("counts", wrap([str(int(c)) for c in counts], 8)),
                ("below", str(int((arr < edges[0]).sum()))),
                ("above", str(int((arr > edges[-1]).sum()))),
            ]
        )
    out.struct_rows("COUNT_CASES", "CountCase", "주어진 경계로 세기 기준.", rows)

    auto_cases = [
        ("ecd_lognormal_500", fl(np.round(rng.lognormal(6.4, 0.45, 500), 1))),
        ("uniform_integers_300", fl(rng.integers(0, 100, 300))),
        ("decimals_0_to_1", fl(np.round(rng.uniform(0.0, 1.0, 120), 3))),
        ("mixed_sign_normal_200", fl(np.round(rng.normal(0.0, 3.0, 200), 2))),
        ("tiny_scale", fl(rng.lognormal(0.0, 0.5, 150) * 1e-9)),
        ("offset_1e6", fl(np.round(1e6 + rng.normal(0.0, 30.0, 400), 1))),
        ("heavy_ties_sturges", [2.0] * 40 + [1.0] * 5 + [3.0] * 5),
        ("two_values", [1.0, 2.0]),
        ("single_value_repeated", [7.3] * 4),
        ("single_zero", [0.0]),
        ("single_negative", [-450.0, -450.0]),
        ("single_small", [0.00123]),
        ("wide_lognormal_2000", fl(np.round(rng.lognormal(0.0, 1.5, 2000), 4))),
        ("thirty_values", fl(np.round(rng.normal(250.0, 40.0, 30), 1))),
    ]
    rows = []
    for name, values in auto_cases:
        arr = np.array(values, dtype=np.float64)
        fd = None
        if arr.min() != arr.max() and fd_target(values) is not None:
            fd = len(np.histogram_bin_edges(arr, bins="fd")) - 1
            if fd != fd_target(values):
                raise RuntimeError(f"{name}: numpy FD {fd} != 분수 계산 {fd_target(values)}")
        edges = auto_edges_ref(values)
        counts, _ = np.histogram(arr, bins=np.array(edges, dtype=np.float64))
        if int(counts.sum()) != len(values):
            raise RuntimeError(f"{name}: 경계가 모든 값을 덮지 못한다")
        rows.append(
            [
                ("name", f'"{name}"'),
                ("values", fslice(values)),
                ("fd_bins", "None" if fd is None else f"Some({fd})"),
                ("edges", fslice(edges)),
                ("counts", wrap([str(int(c)) for c in counts], 8)),
            ]
        )
    out.struct_rows("AUTO_HIST_CASES", "AutoHistCase", "자동 경계 기준.", rows)


PLAIN_MAX_EXP = 20
PLAIN_MIN_EXP = -7


def round_sig_ref(x: float, digits: int):
    """(반올림한 값, 표시 문자열). 가장 짧은 십진 표기에서 사사오입한다(Decimal)."""
    if x == 0.0:
        return 0.0, "0"
    d = D(repr(x)).normalize()
    adj = d.adjusted()
    r = d.quantize(D(1).scaleb(adj - digits + 1), rounding=ROUND_HALF_UP)
    if r.adjusted() > adj:  # 9.99… → 10.0…: 자릿수를 유지한다
        r = r.quantize(D(1).scaleb(r.adjusted() - digits + 1), rounding=ROUND_HALF_UP)
    rounded = x if len(d.as_tuple().digits) <= digits else float(r)
    sign, digs, _ = r.as_tuple()
    text = "".join(str(v) for v in digs)
    assert len(text) == digits, (x, digits, r)
    exp10 = r.adjusted()
    if exp10 > PLAIN_MAX_EXP or exp10 < PLAIN_MIN_EXP:
        body = f"{text[0]}e{exp10}" if digits == 1 else f"{text[0]}.{text[1:]}e{exp10}"
    elif exp10 >= 0:
        int_len = exp10 + 1
        body = text + "0" * (int_len - digits) if int_len >= digits else f"{text[:int_len]}.{text[int_len:]}"
    else:
        body = "0." + "0" * (-exp10 - 1) + text
    return rounded, ("-" if sign else "") + body


def build_rounding(out: Out, rng: np.random.Generator) -> None:
    xs = [2.675, 2.665, 1.005, 0.125, 2.5, 3.5, 1.45, 8.345, 9.996, 0.9995, 99.95, 999.9, 0.1 + 0.2, 1.0 - 0.9]
    xs += [100 * 1.1, 123456.0, 0.0012345, -87.654, 5e-324, 1.234e-310, 1.234e300, 1.2e308, 4.0, 12.0, 1.5, -0.05]
    xs += [6.02214076e23, 1.602176634e-19, 299792458.0, 0.3, 1 / 3, 2 / 3, 1e21, 1e-7, 9.99e20, 1.234e-8, 1e22]
    xs += [123456789012345678.0, 0.000001234, 0.5, 0.05, 0.95, 0.995, 5.0, 15.0, 25.0, -35.0, 4.35, 0.285, 1e23]
    xs += [9.5, 0.95e-7, 9.5e20, 9.95e20, 0.99999999, 412.37, 2.2250738585072014e-308]
    # 십진 자릿수가 적은 임의의 값과 17자리 임의의 값
    for _ in range(60):
        mant = int(rng.integers(1, 10 ** int(rng.integers(1, 10))))
        xs.append(float(f"{mant}e{int(rng.integers(-30, 31))}"))
    for _ in range(60):
        xs.append(float(rng.uniform(1.0, 10.0) * 10.0 ** int(rng.integers(-12, 13)) * (-1.0) ** int(rng.integers(0, 2))))
    rows = []
    for x in xs:
        for digits in sorted({1, 2, 3, 5, 9, 16, 17} | {int(rng.integers(1, 18))}):
            rounded, text = round_sig_ref(x, digits)
            if not math.isfinite(rounded):
                continue  # f64를 넘는 올림은 Rust 단위 테스트에서 오류로 확인한다
            rows.append(f'({lit(x)}, {digits}, {lit(rounded)}, "{text}")')
    out.table(
        "ROUND_CASES",
        "(f64, u32, f64, &str)",
        "(값, 유효 숫자 자릿수, 반올림한 값, 표시 문자열). Decimal의 ROUND_HALF_UP으로 계산.",
        rows,
    )


# ================================================================ 실행


def sub_rng(table: int) -> np.random.Generator:
    """표 번호마다 고정된 난수열."""
    return np.random.default_rng([SEED, table])


def main() -> None:
    report: list[str] = []
    out = Out()
    out.add("// tools/gen_stats_reference.py가 만든 파일이다. 손으로 고치지 않는다.")
    out.add("// 다시 만들기: python tools/gen_stats_reference.py")
    out.add(
        f"// 만든 환경: python {sys.version_info.major}.{sys.version_info.minor}, numpy {np.__version__}, "
        f"scipy {scipy.__version__}, 시드 {SEED}"
    )
    out.add()
    out.add(STRUCTS)

    # 표마다 난수열을 따로 쓴다(한 표의 자료를 고쳐도 다른 표의 자료가 바뀌지 않는다).
    build_mean_ci(out, sub_rng(1))
    build_welch(out, sub_rng(2), report)
    build_jackknife(out, sub_rng(3), report)
    build_manual(out, sub_rng(4), report)
    build_summary(out, sub_rng(5))
    build_histogram(out, sub_rng(6))
    build_rounding(out, sub_rng(7))
    build_t_tables(out, report)
    build_norm_tables(out, report)
    build_special_tables(out, report)

    text = "\n".join(out.lines).rstrip("\n") + "\n"
    OUT_PATH.parent.mkdir(parents=True, exist_ok=True)
    with open(OUT_PATH, "w", encoding="utf-8", newline="\n") as f:
        f.write(text)
    print(f"{OUT_PATH.relative_to(ROOT).as_posix()}: {len(text.encode('utf-8'))} bytes")
    for line in report:
        print(line)


if __name__ == "__main__":
    main()
