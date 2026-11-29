"""pg_compare 기준값 만들기.

작은 시험 자료(조건 3개, 부위 3종, 기준 조건이 일부 묶음에 없음, 1장짜리 조건, 제외 이미지, 미산출 값)를
정해 두고, scipy로 조건 평균의 95% t 신뢰구간, 기준 대비 Welch 신뢰구간, die 단위 잭나이프(BIF·GPD)와
그 차이, 수동 비교 판정을 계산해 Rust 시험 자료로 쓴다.

    python tools/gen_compare_reference.py

출력: crates/pg_compare/tests/fixtures/reference_values.rs (손으로 고치지 않는다)
"""

from __future__ import annotations

import math
from pathlib import Path

import numpy as np
from scipy import stats

ROOT = Path(__file__).resolve().parents[1]
OUT = ROOT / "crates" / "pg_compare" / "tests" / "fixtures" / "reference_values.rs"

CONF = 0.95

# ---------------------------------------------------------------------------
# 시험 자료
# ---------------------------------------------------------------------------
# (id, 조건, CASE, 부위, 합친, 가로, 세로, ECD, grain 수, 절편 수, 픽셀, 제외 사유, pad 수정, 접합선 수동)
DIES = []


def die(i, c, case, pos, comb, h, v, ecd, g, ic, px=5.0, excl=None, pad=False, line=False):
    DIES.append((i, c, case, pos, comb, h, v, ecd, g, ic, px, excl, pad, line))


# CASE 1 단독 pad: A 5장(a03는 픽셀 5.6), B 6장(b06은 합친 값 미산출), C 2장(c01 제외 -> 1장짜리 조건)
for i, (comb, h, v, ecd, g, ic, px, pad) in enumerate(
    [
        (412.3, 405.0, 419.6, 520.1, 41, 210.5, 5.0, False),
        (398.1, 390.2, 406.0, 505.3, 45, 220.0, 5.0, True),
        (455.9, 441.7, 470.1, 580.2, 36, 190.5, 5.6, False),
        (430.0, 425.5, 434.5, 549.9, 39, 201.0, 5.0, False),
        (401.3, 398.0, 404.6, 510.0, 44, 215.5, 5.0, False),
    ],
    start=1,
):
    die(f"a{i:02d}", "A", 1, "single", comb, h, v, ecd, g, ic, px, None, pad)
for i, (comb, h, v, ecd, g, ic, px) in enumerate(
    [
        (470.2, 460.0, 480.4, 600.5, 30, 180.0, 5.0),
        (455.8, 450.1, 461.5, 590.2, 33, 185.5, 5.0),
        (490.1, 480.3, 499.9, 630.8, 28, 170.0, 5.0),
        (462.7, 455.0, 470.4, 598.0, 31, 182.0, 5.1),
        (480.5, 470.9, 490.1, 615.4, 29, 176.5, 5.0),
        (None, 466.0, None, 605.0, 32, 90.0, 5.0),
    ],
    start=1,
):
    die(f"b{i:02d}", "B", 1, "single", comb, h, v, ecd, g, ic, px)
die("c01", "C", 1, "single", 300.0, 290.0, 310.0, 400.0, 50, 230.0, 5.0, "초점 불량")
die("c02", "C", 1, "single", 520.4, 510.0, 530.8, 650.0, 25, 160.0, 5.0)

# CASE 1 위·아래 pad: B 5장, C 5장(cp05 제외). 전체 기준 A가 없다.
UP_B = [350.2, 362.5, 341.8, 355.0, 348.9]
UP_C = [300.0, 420.0, 520.0, 380.0, 610.0]
LO_B = [380.1, 395.4, 372.2, 388.8, 401.0]
LO_C = [385.0, 392.5, 379.9, 399.1, 500.0]
for k in range(5):
    i = k + 1
    line_b = i == 2
    for pos, vals in (("upper", UP_B), ("lower", LO_B)):
        x = vals[k]
        die(f"bp{i:02d}", "B", 1, pos, x, x - 6.0, x + 6.0, x * 1.3, 20 + k, 150.0 + k, 5.0, None, False, line_b)
    excl = "pad 인식 실패" if i == 5 else None
    for pos, vals in (("upper", UP_C), ("lower", LO_C)):
        x = vals[k]
        die(f"cp{i:02d}", "C", 1, pos, x, x - 4.0, x + 4.0, x * 1.25, 18 + k, 140.0 + k, 5.0, excl)

# CASE 2 단독 pad: A 3장, B 1장(1장짜리 조건). 다른 CASE가 섞였다는 경고가 나와야 한다.
for i, x in enumerate([380.5, 392.0, 371.2], start=1):
    die(f"a2_{i:02d}", "A", 2, "single", x, x - 3.0, x + 3.0, x * 1.2, 40, 200.0, 4.0)
die("b2_01", "B", 2, "single", 420.0, 415.0, 425.0, 504.0, 35, 190.0, 4.0)

# 접합 쌍(CASE 1): (id, 조건, 다리, 겹침, 깊이 합, 걸친 수, 위 ECD 합, 위 수, 아래 ECD 합, 아래 수, 접합선, 제외)
PAIRS = [
    ("bp01", "B", 820.0, 2400.0, 310.0, 4, 5200.0, 21, 4900.0, 19, "auto", None),
    ("bp02", "B", 950.5, 2380.5, 150.0, 2, 6100.0, 24, 5800.0, 22, "manual", None),
    ("bp03", "B", 700.2, 2410.0, 420.0, 5, 4700.0, 18, 5100.0, 20, "confirmed", None),
    ("bp04", "B", 880.0, 2395.0, 280.0, 3, 5500.0, 22, 5300.0, 21, "auto", None),
    ("bp05", "B", 910.3, 2402.5, 365.0, 4, 5050.0, 20, 5600.0, 23, "auto", None),
    ("cp01", "C", 300.0, 2390.0, 120.0, 2, 4500.0, 19, 4300.0, 18, "auto", None),
    ("cp02", "C", 420.5, 2405.0, 200.0, 3, 4800.0, 20, 4600.0, 19, "auto", None),
    ("cp03", "C", 0.0, 2398.0, 0.0, 0, 4400.0, 18, 4550.0, 20, "auto", None),
    ("cp04", "C", 380.0, 2410.0, 90.0, 1, 4700.0, 21, 4650.0, 19, "confirmed", None),
    ("cp05", "C", 999.0, 2400.0, 500.0, 6, 4000.0, 15, 4100.0, 16, "manual", "pad 인식 실패"),
]

# 수동 비교: (id, 자동, 수동, 교차점)
MANUAL_A = [
    ("m_a1", 512.0, 470.0, 80),
    ("m_a2", 498.5, 455.0, 75),
    ("m_a3", 530.2, 489.0, 49),
    ("m_a4", 505.0, 466.0, 90),
    ("m_a5", 520.8, 478.0, 66),
]
MANUAL_B = [
    ("m_b1", 402.0, 380.0, 120),
    ("m_b2", 395.5, 372.0, 110),
    ("m_b3", 410.0, 386.0, 105),
    ("m_b4", 399.0, 377.0, 50),
    ("m_b5", 405.5, 384.0, 98),
]

# 비교 설정(시험과 같아야 한다).
REFERENCE = "A"
GROUP_REF = {(1, "upper"): "B", (1, "lower"): "B"}
BOND_REF = {1: "B"}

# ---------------------------------------------------------------------------
# 계산
# ---------------------------------------------------------------------------
OUTV: list[tuple[str, float]] = []


def put(key: str, value: float) -> None:
    if value is None or not math.isfinite(value):
        raise ValueError(key)
    OUTV.append((key, float(value)))


def mean_ci(x):
    x = np.asarray(x, dtype=float)
    n = len(x)
    m = float(np.mean(x))
    if n < 2:
        return n, m, None
    sd = float(np.std(x, ddof=1))
    se = sd / math.sqrt(n)
    t = float(stats.t.ppf(0.5 + CONF / 2, n - 1))
    hw = t * se
    return n, m, (sd, m - hw, m + hw, hw, hw / abs(m))


def welch(ref, cond):
    ref = np.asarray(ref, float)
    cond = np.asarray(cond, float)
    d = float(np.mean(cond) - np.mean(ref))
    rel = d / float(np.mean(ref))
    if len(ref) < 2 or len(cond) < 2:
        return d, rel, None
    v1 = float(np.var(ref, ddof=1)) / len(ref)
    v2 = float(np.var(cond, ddof=1)) / len(cond)
    se = math.sqrt(v1 + v2)
    df = (v1 + v2) ** 2 / (v1 * v1 / (len(ref) - 1) + v2 * v2 / (len(cond) - 1))
    t = float(stats.t.ppf(0.5 + CONF / 2, df))
    return d, rel, (d - t * se, d + t * se, t * se)


def metric_values(rows, metric):
    out = []
    for r in rows:
        comb, h, v, ecd = r[4], r[5], r[6], r[7]
        if metric == "combined":
            x = comb
        elif metric == "horizontal":
            x = h
        elif metric == "vertical":
            x = v
        elif metric == "ecd":
            x = ecd
        elif metric == "aspect":
            x = v / h if (v is not None and h is not None) else None
        else:
            raise KeyError(metric)
        if x is not None:
            out.append(x)
    return out


METRICS = ["combined", "horizontal", "vertical", "ecd", "aspect"]
groups: dict[tuple[int, str], dict[str, list]] = {}
for r in DIES:
    groups.setdefault((r[2], r[3]), {}).setdefault(r[1], []).append(r)

for (case, pos), conds in sorted(groups.items()):
    for cname, rows in conds.items():
        inc = [r for r in rows if r[11] is None]
        for metric in METRICS:
            vals = metric_values(inc, metric)
            base = f"case{case}/{pos}/{cname}/{metric}"
            n, m, ci = mean_ci(vals)
            put(base + "/n", n)
            put(base + "/mean", m)
            if ci is not None:
                sd, lo, hi, hw, rp = ci
                put(base + "/sd", sd)
                put(base + "/lower", lo)
                put(base + "/upper", hi)
                put(base + "/half_width", hw)
                put(base + "/rel_precision", rp)
        put(f"case{case}/{pos}/{cname}/grain_count", sum(r[8] for r in inc))
        put(f"case{case}/{pos}/{cname}/intercept_count", sum(r[9] for r in inc))
    ref = GROUP_REF.get((case, pos))
    if ref is None or ref not in conds:
        ref = REFERENCE if REFERENCE in conds else None
    if ref is None or len(conds) < 2:
        continue
    ref_inc = [r for r in conds[ref] if r[11] is None]
    for cname, rows in conds.items():
        if cname == ref:
            continue
        inc = [r for r in rows if r[11] is None]
        for metric in ["combined", "horizontal", "vertical", "ecd"]:
            d, rel, ci = welch(metric_values(ref_inc, metric), metric_values(inc, metric))
            base = f"diff/case{case}/{pos}/{cname}/{metric}"
            put(base + "/diff", d)
            put(base + "/rel_change", rel)
            if ci is not None:
                put(base + "/lower", ci[0])
                put(base + "/upper", ci[1])
                put(base + "/half_width", ci[2])


def jackknife(units, f):
    n = len(units)
    est = f(units)
    if est is None or n < 3:
        return est, None
    loo = []
    for i in range(n):
        v = f(units[:i] + units[i + 1 :])
        if v is None:
            return est, None
        loo.append(v)
    loo = np.asarray(loo)
    se = math.sqrt((n - 1) / n * float(np.sum((loo - loo.mean()) ** 2)))
    t = float(stats.t.ppf(0.5 + CONF / 2, n - 1))
    return est, (se, n - 1, est - t * se, est + t * se)


def bif_f(units):
    num = sum(u[0] for u in units)
    den = sum(u[1] for u in units)
    return num / den if den > 0 else None


def gpd_f(units):
    s = [sum(u[k] for u in units) for k in range(6)]
    if s[1] <= 0:
        return None
    depth = s[0] / s[1]
    cands = []
    if s[3] > 0:
        cands.append(s[2] / s[3])
    if s[5] > 0:
        cands.append(s[4] / s[5])
    if not cands:
        return None
    dmax = max(cands)
    return depth / dmax if dmax > 0 else None


def clip(lo, hi, a, b):
    return min(max(lo, a), b), min(max(hi, a), b)


bond: dict[str, dict] = {}
for cname in ["B", "C"]:
    inc = [p for p in PAIRS if p[1] == cname and p[11] is None]
    bif_units = [(p[2], p[3]) for p in inc if not (p[2] == 0 and p[3] == 0)]
    gpd_units = [(p[4], p[5], p[6], p[7], p[8], p[9]) for p in inc]
    b_est, b_ci = jackknife(bif_units, bif_f)
    g_est, g_ci = jackknife(gpd_units, gpd_f)
    bond[cname] = {"bif": (b_est, b_ci), "gpd": (g_est, g_ci)}
    base = f"bond/case1/{cname}"
    put(base + "/bif/estimate", b_est)
    put(base + "/bif/n", len(bif_units))
    if b_ci:
        lo, hi = clip(b_ci[2], b_ci[3], 0.0, 1.0)
        put(base + "/bif/se", b_ci[0])
        put(base + "/bif/lower", lo)
        put(base + "/bif/upper", hi)
    put(base + "/gpd/estimate", g_est)
    put(base + "/gpd/n", len(gpd_units))
    if g_ci:
        lo, hi = clip(g_ci[2], g_ci[3], 0.0, math.inf)
        put(base + "/gpd/se", g_ci[0])
        put(base + "/gpd/lower", lo)
        put(base + "/gpd/upper", hi)
    put(base + "/straddle_grain_count", sum(p[5] for p in inc))
    put(base + "/n_dies_straddling", sum(1 for p in inc if p[5] > 0))


def jack_diff(r, c, bounds):
    (re, rci), (ce, cci) = r, c
    d = ce - re
    if rci is None or cci is None:
        return d, None
    se1, df1 = rci[0], rci[1]
    se2, df2 = cci[0], cci[1]
    se = math.sqrt(se1**2 + se2**2)
    df = (se1**2 + se2**2) ** 2 / (se1**4 / df1 + se2**4 / df2)
    t = float(stats.t.ppf(0.5 + CONF / 2, df))
    lo, hi = d - t * se, d + t * se
    if bounds:
        lo, hi = clip(lo, hi, bounds[0], bounds[1])
    return d, (lo, hi, t * se)


for metric, bounds in (("bif", (-1.0, 1.0)), ("gpd", None)):
    d, ci = jack_diff(bond["B"][metric], bond["C"][metric], bounds)
    base = f"bonddiff/case1/C/{metric}"
    put(base + "/diff", d)
    if ci:
        put(base + "/lower", ci[0])
        put(base + "/upper", ci[1])
        put(base + "/half_width", ci[2])

# 수동 비교
ra = np.array([a / m for _, a, m, _ in MANUAL_A])
rb = np.array([a / m for _, a, m, _ in MANUAL_B])
for name, r in (("a", ra), ("b", rb)):
    put(f"manual/{name}/mean_ratio", float(r.mean()))
    put(f"manual/{name}/sd", float(r.std(ddof=1)))
    put(f"manual/{name}/cv", float(r.std(ddof=1) / r.mean()))
va, vb = ra.var(ddof=1) / len(ra), rb.var(ddof=1) / len(rb)
se = math.sqrt(va + vb)
df = (va + vb) ** 2 / (va * va / (len(ra) - 1) + vb * vb / (len(rb) - 1))
t90 = float(stats.t.ppf(0.95, df))
dr = float(ra.mean() - rb.mean())
put("manual/ratio_diff", dr)
put("manual/ratio_lower", dr - t90 * se)
put("manual/ratio_upper", dr + t90 * se)
put("manual/common_bias", 0.5 * float(ra.mean() + rb.mean()) - 1.0)
put("manual/pass", 1.0 if (dr - t90 * se >= -0.10 and dr + t90 * se <= 0.10) else 0.0)
for kind, idx in (("manual", 2), ("auto", 1)):
    a = [row[idx] for row in MANUAL_A]
    b = [row[idx] for row in MANUAL_B]
    d, rel, ci = welch(b, a)
    put(f"manual/{kind}_diff", d)
    put(f"manual/{kind}_lower", ci[0])
    put(f"manual/{kind}_upper", ci[1])

# ---------------------------------------------------------------------------
# Rust 출력
# ---------------------------------------------------------------------------


def rf(x: float) -> str:
    s = repr(float(x))
    if "e" not in s and "." not in s and "inf" not in s:
        s += ".0"
    return s


def ropt(x) -> str:
    return "None" if x is None else f"Some({rf(x)})"


def rstr(x) -> str:
    return '"' + x.replace("\\", "\\\\").replace('"', '\\"') + '"'


def rostr(x) -> str:
    return "None" if x is None else f"Some({rstr(x)})"


lines = [
    "// tools/gen_compare_reference.py가 만든 파일이다. 손으로 고치지 않는다.",
    "// 시험 자료와 scipy로 계산한 기준값.",
    "",
    "pub struct DieRow {",
    "    pub id: &'static str,",
    "    pub cond: &'static str,",
    "    pub case: u8,",
    "    pub pos: &'static str,",
    "    pub comb: Option<f64>,",
    "    pub h: Option<f64>,",
    "    pub v: Option<f64>,",
    "    pub ecd: Option<f64>,",
    "    pub grains: u64,",
    "    pub icount: f64,",
    "    pub px: f64,",
    "    pub excl: Option<&'static str>,",
    "    pub pad_edited: bool,",
    "    pub line_manual: bool,",
    "}",
    "",
    "pub struct PairRow {",
    "    pub id: &'static str,",
    "    pub cond: &'static str,",
    "    pub bridge: f64,",
    "    pub overlap: f64,",
    "    pub depth_sum: f64,",
    "    pub depth_n: u64,",
    "    pub up_sum: f64,",
    "    pub up_n: u64,",
    "    pub lo_sum: f64,",
    "    pub lo_n: u64,",
    "    pub line: &'static str,",
    "    pub excl: Option<&'static str>,",
    "}",
    "",
    "pub const DIES: &[DieRow] = &[",
]
for r in DIES:
    i, c, case, pos, comb, h, v, ecd, g, ic, px, excl, pad, line = r
    lines.append(
        f"    DieRow {{ id: {rstr(i)}, cond: {rstr(c)}, case: {case}, pos: {rstr(pos)}, "
        f"comb: {ropt(comb)}, h: {ropt(h)}, v: {ropt(v)}, ecd: {ropt(ecd)}, grains: {g}, "
        f"icount: {rf(ic)}, px: {rf(px)}, excl: {rostr(excl)}, pad_edited: {str(pad).lower()}, "
        f"line_manual: {str(line).lower()} }},"
    )
lines.append("];")
lines.append("")
lines.append("pub const PAIRS: &[PairRow] = &[")
for p in PAIRS:
    i, c, br, ov, ds, dn, us, un, ls, ln, line, excl = p
    lines.append(
        f"    PairRow {{ id: {rstr(i)}, cond: {rstr(c)}, bridge: {rf(br)}, overlap: {rf(ov)}, "
        f"depth_sum: {rf(ds)}, depth_n: {dn}, up_sum: {rf(us)}, up_n: {un}, lo_sum: {rf(ls)}, "
        f"lo_n: {ln}, line: {rstr(line)}, excl: {rostr(excl)} }},"
    )
lines.append("];")
lines.append("")
for name, rows in (("MANUAL_A", MANUAL_A), ("MANUAL_B", MANUAL_B)):
    lines.append(f"pub const {name}: &[(&str, f64, f64, u64)] = &[")
    for i, a, m, k in rows:
        lines.append(f"    ({rstr(i)}, {rf(a)}, {rf(m)}, {k}),")
    lines.append("];")
    lines.append("")
lines.append("pub const EXPECTED: &[(&str, f64)] = &[")
for k, v in OUTV:
    lines.append(f"    ({rstr(k)}, {rf(v)}),")
lines.append("];")
OUT.parent.mkdir(parents=True, exist_ok=True)
OUT.write_text("\n".join(lines) + "\n", encoding="utf-8", newline="\n")
print(f"{OUT}: 기준값 {len(OUTV)}개")
