//! Student t 분포: 누적분포, 위쪽 꼬리 확률, 분위수, 양쪽 신뢰구간의 임계값.
//!
//! 자유도는 정수가 아니어도 된다(Welch-Satterthwaite 자유도).
//!
//! # 계산 방법
//! - 꼬리 확률: `P(T > t) = ½ I_x(ν/2, ½)`, `x = ν/(ν + t²)`. `x`와 `1 - x = t²/(ν + t²)`를
//!   따로 계산해 불완전 베타 함수에 넘기므로 자유도가 1e6이어도 자릿수를 잃지 않는다.
//! - 분위수: 꼬리 확률이 0.25 이하이면 `ln P(T > t) = ln q`를, 그보다 가운데면
//!   `ln P(0 < T < t) = ln(½ - q)`를 `ln t`에 대한 뉴턴 방법으로 푼다. 두 식 모두 `ln t`에 대해
//!   오목해서 뉴턴 반복이 한쪽에서 단조롭게 다가간다. 시작값은 정규 분위수의 Cornish-Fisher
//!   전개이고, 정규 분위수(아래 한계)와 꼬리 근사(위 한계) 사이로 가둔다.
//! - 자유도가 1e25를 넘으면(무한대 포함) 표준 정규분포로 계산한다. 그때 두 분포의 차이는
//!   1e-19보다 작다.
//!
//! # 정확도 (tools/gen_stats_reference.py가 만든 기준과 비교, tests/reference.rs)
//! - 분위수: scipy.stats.t.ppf와 상대 오차 1e-14 이하(자유도 1~1e6, p = 0.6~1-1e-9와 그 대칭),
//!   고정밀(decimal 80자리) 기준과도 1e-14 이하. p가 0.5에 아주 가까운 구간에서는 scipy 값이
//!   부정확해서(자유도 4, p = 0.5000001에서 상대 오차 4e-4) 고정밀 기준으로 확인했다.
//! - 꼬리 확률: 고정밀 기준과 상대 오차 약 2e-14 이하. 확률 `p`가 아주 작으면 `exp(ln p)` 꼴로
//!   계산하는 탓에 상대 오차가 `|ln p| × 1.1e-16` 정도로 늘어난다(p = 1e-50에서 약 1.3e-14,
//!   p = 1e-300에서 약 8e-14). 신뢰구간에 쓰는 범위(p >= 1e-6)와는 상관없다.
//! - 자유도가 1보다 작을 때의 분위수(자유도 0.001~0.75): 고정밀 기준과 "상대 오차 × 자유도"가
//!   1e-14 이하. 평균의 신뢰구간과 Welch 구간에서는 자유도가 늘 1 이상이라 쓰이지 않는 범위다.

use crate::accum::check_conf;
use crate::error::StatsError;
use crate::normal::{norm_central_quantile, norm_sf_raw, norm_upper_quantile};
use crate::special::{inc_beta_pair, ln_beta_pos};

/// 자유도가 이보다 크면 표준 정규분포로 계산한다.
const DF_AS_NORMAL: f64 = 1e25;

/// 분위수([`t_quantile`], [`t_critical`])를 내는 가장 작은 자유도.
///
/// 자유도가 이보다 작으면 분위수는 거의 늘 f64 범위를 넘고(꼬리 확률이 0.25 이하이면 자유도
/// 0.00097 아래에서 항상 넘는다), 넘지 않는 경우에도 상대 오차가 `1e-14 / df`로 커져서 오류로
/// 돌려준다. 평균의 신뢰구간과 Welch 구간에서 자유도는 늘 1 이상이다.
pub const T_QUANTILE_MIN_DF: f64 = 1e-3;
/// `x = ν/(ν + t²)`가 이보다 작으면 꼬리의 첫 항 `x^a / (a B)`만으로 정확하다.
const TAIL_X_TINY: f64 = 1e-17;
/// `ln(TAIL_X_TINY)`보다 조금 작은 값.
const LN_TAIL_X_TINY: f64 = -39.2;
/// 분위수 뉴턴 반복 상한(보통 1~4번에 끝난다).
const QUANTILE_MAX_ITER: usize = 200;
/// `ln t`의 뉴턴 걸음이 이보다 작으면 한 번 더 고친 뒤 멈춘다(2차 수렴이라 남는 오차는 1e-18 수준).
const QUANTILE_STEP_TOL: f64 = 1e-9;

/// 자유도가 0보다 큰지(무한대 허용) 검사한다.
fn check_df(df: f64) -> Result<(), StatsError> {
    if df > 0.0 {
        Ok(())
    } else {
        Err(StatsError::InvalidParam {
            name: "df",
            value: df,
            expected: "자유도는 0보다 커야 합니다.",
        })
    }
}

/// 분위수를 낼 수 있는 자유도인지 검사한다.
fn check_df_for_quantile(df: f64) -> Result<(), StatsError> {
    check_df(df)?;
    if df < T_QUANTILE_MIN_DF {
        return Err(StatsError::InvalidParam {
            name: "df",
            value: df,
            expected: "분위수를 내려면 자유도가 0.001 이상이어야 합니다.",
        });
    }
    Ok(())
}

/// `ln(1 + t²/ν)`. `t²`가 넘치는 큰 `t`에서도 유한하다.
fn ln_one_plus_t2_over_df(t: f64, df: f64) -> f64 {
    let r = t * t / df;
    if r.is_finite() && r < 1e30 {
        r.ln_1p()
    } else {
        2.0 * t.abs().ln() - df.ln()
    }
}

/// `t >= 0`에서 `(P(T > t), P(0 < T < t))`. `ln_pdf0`는 `ln f(0) = -½ ln ν - ln B(ν/2, ½)`.
///
/// 두 값 가운데 작은 쪽을 직접 계산하므로 둘 다 상대 오차를 유지한다. 자유도는 `0 < ν <= 1e25`.
fn tail_and_central(t: f64, df: f64, ln_pdf0: f64) -> Result<(f64, f64), StatsError> {
    if t == 0.0 {
        return Ok((0.5, 0.0));
    }
    if t.is_infinite() {
        return Ok((0.0, 0.5));
    }
    let a = 0.5 * df;
    if a == 0.0 {
        // 자유도가 비정규 수라 ν/2가 0으로 꺼졌다. ν → 0의 극한에서는 유한한 t의 가운데 확률이 0이다.
        return Ok((0.5, 0.0));
    }
    let t2 = t * t;
    // 아주 작은 t: P(0 < T < t) = t·f(0)·(1 - (ν+1)t²/(6ν) + …)에서 첫 항만으로 정확하다.
    if t2 * (df + 1.0) < 1e-17 * df {
        let central = t * ln_pdf0.exp();
        return Ok((0.5 - central, central));
    }
    let den = df + t2;
    let x = df / den;
    if !t2.is_finite() || x < TAIL_X_TINY {
        // 먼 꼬리: I_x(a, ½) = x^a / (a B(a, ½)) · (1 + O(x)),
        // ln 꼬리 = a ln x - ln a - ln B - ln 2 이고 ln B = -½ ln ν - ln f(0).
        let ln_x = df.ln() - 2.0 * t.ln();
        // 자유도가 아주 작으면 지수가 0에 가까워 반올림으로 0.5를 살짝 넘을 수 있어 0.5로 막는다.
        let tail = (0.5 * (a * ln_x - a.ln() + 0.5 * df.ln() + ln_pdf0).exp()).min(0.5);
        return Ok((tail, 0.5 - tail));
    }
    let y = t2 / den;
    let (p, q) = inc_beta_pair(a, 0.5, x, y)?;
    Ok((0.5 * p, 0.5 * q))
}

/// `ln f(0)`: t 분포 밀도의 꼭짓점 높이의 로그.
fn ln_pdf_at_zero(df: f64) -> f64 {
    -0.5 * df.ln() - ln_beta_pos(0.5 * df, 0.5)
}

/// Cornish-Fisher 전개(Abramowitz·Stegun 26.7.5): 정규 분위수 `z`에서 t 분위수의 근삿값.
/// 뉴턴 반복의 시작값으로만 쓴다. 자유도가 작으면 값이 크게 벗어나거나 유한하지 않을 수 있다.
fn cornish_fisher(z: f64, df: f64) -> f64 {
    let z2 = z * z;
    let g1 = z * (z2 + 1.0) / 4.0;
    let g2 = z * ((5.0 * z2 + 16.0) * z2 + 3.0) / 96.0;
    let g3 = z * (((3.0 * z2 + 19.0) * z2 + 17.0) * z2 - 15.0) / 384.0;
    let g4 = z * ((((79.0 * z2 + 776.0) * z2 + 1482.0) * z2 - 1920.0) * z2 - 945.0) / 92160.0;
    let r = 1.0 / df;
    z + r * (g1 + r * (g2 + r * (g3 + r * g4)))
}

/// 가운데 가지: `P(0 < T < t) = c`인 `t`(0 <= c <= 0.25).
fn central_branch(c: f64, df: f64, ln_pdf0: f64) -> Result<f64, StatsError> {
    let overflow = StatsError::Overflow {
        what: "t 분위수"
    };
    let no_conv = StatsError::NoConvergence {
        what: "t 분위수"
    };
    // f(t) <= f(0)이므로 c / f(0)은 답보다 크지 않다. 왼쪽에서 시작하면 뉴턴 반복이 단조 증가한다.
    let mut t = c / ln_pdf0.exp();
    if !t.is_finite() {
        return Err(overflow);
    }
    for _ in 0..QUANTILE_MAX_ITER {
        let (_, central) = tail_and_central(t, df, ln_pdf0)?;
        if central == c {
            return Ok(t);
        }
        if central.is_nan() || central <= 0.0 {
            // 가운데 확률을 계산할 수 없으면 덜 고쳐진 값을 돌려주지 않고 오류로 알린다.
            return Err(no_conv);
        }
        let ln_pdf = ln_pdf0 - 0.5 * (df + 1.0) * ln_one_plus_t2_over_df(t, df);
        // d ln P(0<T<t) / d ln t
        let slope = t * ln_pdf.exp() / central;
        let du = (c / central).ln() / slope;
        if du.is_nan() {
            return Err(no_conv);
        }
        t *= du.exp();
        if !t.is_finite() {
            return Err(overflow);
        }
        if du.abs() <= QUANTILE_STEP_TOL {
            return Ok(t);
        }
    }
    Err(no_conv)
}

/// 꼬리 가지: `P(T > t) = q`인 `t`(0 < q <= 0.25).
fn tail_branch(q: f64, df: f64, ln_pdf0: f64) -> Result<f64, StatsError> {
    let finite = |t: f64| {
        if t.is_finite() {
            Ok(t)
        } else {
            Err(StatsError::Overflow {
                what: "t 분위수"
            })
        }
    };
    let a = 0.5 * df;
    // P(T > t) < K t^(-ν)에서 얻는 위쪽 한계. x0 = (2 q a B(a, ½))^(1/a), t = √(ν / x0).
    let ln_b = -0.5 * df.ln() - ln_pdf0;
    let ln_x0 = ((2.0 * q * a).ln() + ln_b) / a;
    let upper = (0.5 * (df.ln() - ln_x0)).exp();
    if ln_x0 < LN_TAIL_X_TINY {
        // 먼 꼬리에서는 위쪽 한계가 곧 답이다(상대 차이 1e-17 이하).
        return finite(upper);
    }
    // t 분포는 정규분포보다 꼬리가 두꺼우므로 정규 분위수는 아래쪽 한계다.
    let z = norm_upper_quantile(q);
    let mut lo = z;
    let mut hi = upper;
    let mut hi_evaluated = false;
    let mut t = cornish_fisher(z, df);
    if t.is_nan() || t <= lo {
        t = lo;
    }
    if t >= hi {
        t = hi;
        hi_evaluated = true;
    }
    for _ in 0..QUANTILE_MAX_ITER {
        let (tail, _) = tail_and_central(t, df, ln_pdf0)?;
        if tail == q {
            return finite(t);
        }
        if tail > q {
            lo = lo.max(t);
        } else {
            hi = hi.min(t);
            hi_evaluated = true;
        }
        if tail > 0.0 {
            let ln_pdf = ln_pdf0 - 0.5 * (df + 1.0) * ln_one_plus_t2_over_df(t, df);
            // -d ln P(T>t) / d ln t
            let slope = t * ln_pdf.exp() / tail;
            let du = (tail / q).ln() / slope;
            let t_new = t * du.exp();
            if du.abs() <= QUANTILE_STEP_TOL {
                return finite(t_new.max(lo).min(hi));
            }
            if t_new > lo && t_new < hi {
                t = t_new;
                continue;
            }
            if t_new >= hi && !hi_evaluated {
                // 뉴턴 걸음이 위쪽 한계를 넘었다: 한계 자체에서 다시 시작한다(오른쪽에서는 단조 수렴).
                t = hi;
                hi_evaluated = true;
                continue;
            }
        }
        // 뉴턴 걸음을 쓸 수 없으면 구간의 기하 평균으로 좁힌다.
        let mid = lo.sqrt() * hi.sqrt();
        if !(mid > lo && mid < hi) {
            // 구간이 이웃한 두 수까지 좁혀졌다.
            return finite(t);
        }
        t = mid;
    }
    Err(StatsError::NoConvergence {
        what: "t 분위수"
    })
}

/// 위쪽 꼬리 확률이 `q`인 점(`t >= 0`). `0 < q <= 0.5`, `df > 0`이어야 한다(검사하지 않는 내부용).
fn t_upper_quantile(q: f64, df: f64) -> Result<f64, StatsError> {
    if q >= 0.5 {
        return Ok(0.0);
    }
    if df > DF_AS_NORMAL {
        return Ok(norm_upper_quantile(q));
    }
    let ln_pdf0 = ln_pdf_at_zero(df);
    if q > 0.25 {
        // 0.25 < q < 0.5에서 0.5 - q는 반올림 없이 정확하다.
        central_branch(0.5 - q, df, ln_pdf0)
    } else {
        tail_branch(q, df, ln_pdf0)
    }
}

/// 가운데 확률 `P(0 < T < t) = c`인 점(`t >= 0`). `0 <= c <= 0.25`, `df > 0`이어야 한다(내부용).
fn t_central_quantile(c: f64, df: f64) -> Result<f64, StatsError> {
    if df > DF_AS_NORMAL {
        return Ok(norm_central_quantile(c));
    }
    central_branch(c, df, ln_pdf_at_zero(df))
}

/// P(T > t). `t`는 NaN이 아니고 `df > 0`이어야 한다(검사하지 않는 내부용).
fn t_sf_raw(t: f64, df: f64) -> Result<f64, StatsError> {
    if df > DF_AS_NORMAL {
        return Ok(norm_sf_raw(t));
    }
    let ln_pdf0 = ln_pdf_at_zero(df);
    let (tail, central) = tail_and_central(t.abs(), df, ln_pdf0)?;
    Ok(if t >= 0.0 { tail } else { 0.5 + central })
}

/// `t`가 NaN이면 오류를 만든다.
fn check_t(t: f64) -> Result<(), StatsError> {
    if t.is_nan() {
        Err(StatsError::InvalidParam {
            name: "t",
            value: t,
            expected: "숫자여야 합니다(NaN은 안 됩니다).",
        })
    } else {
        Ok(())
    }
}

/// Student t 분포의 누적분포 P(T <= t).
///
/// - 받는 값: NaN이 아닌 `t`(±무한대는 받는다)와 자유도 `df > 0`(정수가 아니어도 되고 무한대면 정규분포).
/// - 돌려주는 값: 0과 1 사이의 확률. 왼쪽 꼬리의 아주 작은 값도 상대 오차를 유지한다.
/// - 오류: `t`가 NaN이거나 `df`가 0 이하·NaN이면 `InvalidParam`.
pub fn t_cdf(t: f64, df: f64) -> Result<f64, StatsError> {
    check_t(t)?;
    check_df(df)?;
    t_sf_raw(-t, df)
}

/// Student t 분포의 위쪽 꼬리 확률 P(T > t) = 1 - P(T <= t).
///
/// - 받는 값, 오류: [`t_cdf`]와 같다.
/// - 돌려주는 값: 0과 1 사이의 확률. `1 - t_cdf(t, df)`와 달리 작은 값에서 자릿수를 잃지 않는다.
pub fn t_sf(t: f64, df: f64) -> Result<f64, StatsError> {
    check_t(t)?;
    check_df(df)?;
    t_sf_raw(t, df)
}

/// Student t 분포의 분위수: P(T <= t) = p인 `t`.
///
/// - 받는 값: `0 < p < 1`, 자유도 `df >= 0.001`([`T_QUANTILE_MIN_DF`]. 정수가 아니어도 되고
///   무한대면 정규분포).
/// - 돌려주는 값: 분위수 `t`(예: p = 0.975, df = 4이면 2.776445105197793).
/// - 오류: `p`나 `df`가 범위를 벗어나면 `InvalidParam`. 자유도가 1보다 훨씬 작고 `p`가 0이나 1에
///   가까워 답이 f64 범위를 넘으면 `Overflow`.
///
/// 자유도가 1보다 작으면 분위수가 확률에 아주 민감해서(`t ∝ q^(-1/df)`) 상대 오차가 약
/// `1e-14 / df`까지 는다(고정밀 기준과 잰 값: 자유도 0.001에서 최대 6.5e-12).
///
/// `p`가 1에 가까우면 `p` 자체가 꼬리 확률 `1 - p`의 자릿수를 잃는다. 양쪽 신뢰구간에 쓸
/// 임계값은 꼬리 확률을 직접 만드는 [`t_critical`]을 쓴다.
pub fn t_quantile(p: f64, df: f64) -> Result<f64, StatsError> {
    if !(p > 0.0 && p < 1.0) {
        return Err(StatsError::InvalidParam {
            name: "p",
            value: p,
            expected: "확률은 0보다 크고 1보다 작아야 합니다.",
        });
    }
    check_df_for_quantile(df)?;
    if p < 0.5 {
        Ok(-t_upper_quantile(p, df)?)
    } else {
        t_upper_quantile(1.0 - p, df)
    }
}

/// 양쪽 신뢰구간의 t 임계값: P(|T| <= t) = conf인 `t`.
///
/// - 받는 값: 신뢰수준 `0 < conf < 1`(95%는 0.95), 자유도 `df >= 0.001`([`T_QUANTILE_MIN_DF`]).
/// - 돌려주는 값: `t_quantile(1 - (1 - conf)/2, df)`와 같은 값. 꼬리 확률 `(1 - conf)/2`에서
///   바로 계산한다(예: conf = 0.95, df = 4이면 2.776445105197793). 신뢰수준이 0.5 이하이면
///   가운데 확률 `conf/2`에서 계산해 아주 작은 신뢰수준에서도 자릿수를 잃지 않는다.
/// - 오류: `conf`나 `df`가 범위를 벗어나면 `InvalidParam`, 답이 f64 범위를 넘으면 `Overflow`.
pub fn t_critical(conf: f64, df: f64) -> Result<f64, StatsError> {
    check_conf(conf)?;
    check_df_for_quantile(df)?;
    if conf <= 0.5 {
        t_central_quantile(0.5 * conf, df)
    } else {
        t_upper_quantile(0.5 * (1.0 - conf), df)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::f64::consts::PI;

    fn rel(got: f64, want: f64) -> f64 {
        if got == want {
            0.0
        } else {
            ((got - want) / want).abs()
        }
    }

    #[test]
    fn cauchy_closed_forms() {
        // 자유도 1: P(T <= t) = ½ + atan(t)/π, 분위수 = tan(π(p - ½))
        for &t in &[
            -50.0_f64, -3.0, -1.0, -0.2, 0.0, 1e-9, 0.5, 1.0, 2.0, 10.0, 1e6,
        ] {
            // 음수 쪽은 ½ - atan(|t|)/π가 자릿수를 잃으므로 같은 값인 atan(1/|t|)/π로 견준다.
            let want = if t < 0.0 {
                (-1.0 / t).atan() / PI
            } else {
                0.5 + t.atan() / PI
            };
            assert!(rel(t_cdf(t, 1.0).unwrap(), want) < 2e-14, "t={t}");
        }
        for &p in &[0.6_f64, 0.75, 0.9, 0.975, 0.999, 0.999_999] {
            // π/2 가까이의 tan은 인수의 반올림을 크게 키우므로 꼬리 쪽은 1/tan(π(1 - p))로 견준다.
            let want = if p > 0.75 {
                1.0 / (PI * (1.0 - p)).tan()
            } else {
                (PI * (p - 0.5)).tan()
            };
            assert!(rel(t_quantile(p, 1.0).unwrap(), want) < 2e-14, "p={p}");
        }
        // 먼 꼬리: P(T > t) = atan(1/t)/π
        assert!(rel(t_sf(1e12, 1.0).unwrap(), (1e-12_f64).atan() / PI) < 2e-14);
        // 확률이 아주 작으면 상대 오차가 |ln p| × 1.1e-16 정도로 늘어난다(여기서는 약 5e-14).
        assert!(rel(t_sf(1e200, 1.0).unwrap(), 1e-200 / PI) < 2e-13);
    }

    #[test]
    fn two_degrees_of_freedom_closed_forms() {
        // 자유도 2: P(T <= t) = ½ + t / (2√(2 + t²)), 분위수 = (2p - 1) / √(2p(1 - p))
        for &t in &[-7.0_f64, -1.0, 0.3, 1.0, 4.0, 100.0] {
            // 음수 쪽은 자릿수를 잃지 않는 꼴 1 / (s(s + |t|)), s = √(2 + t²)로 견준다.
            let s = (2.0 + t * t).sqrt();
            let want = if t < 0.0 {
                1.0 / (s * (s - t))
            } else {
                0.5 + t / (2.0 * s)
            };
            assert!(rel(t_cdf(t, 2.0).unwrap(), want) < 2e-14, "t={t}");
        }
        for &p in &[0.55_f64, 0.75, 0.9, 0.975, 0.995, 0.9999] {
            let want = (2.0 * p - 1.0) / (2.0 * p * (1.0 - p)).sqrt();
            assert!(rel(t_quantile(p, 2.0).unwrap(), want) < 2e-14, "p={p}");
        }
    }

    #[test]
    fn textbook_critical_values() {
        // 통계표에 실린 값(소수 셋째 자리까지).
        let table = [
            (0.95, 1.0, 12.706),
            (0.95, 2.0, 4.303),
            (0.95, 4.0, 2.776),
            (0.95, 9.0, 2.262),
            (0.95, 30.0, 2.042),
            (0.90, 4.0, 2.132),
            (0.90, 8.0, 1.860),
            (0.99, 4.0, 4.604),
            (0.99, 20.0, 2.845),
        ];
        for &(conf, df, want) in &table {
            let got = t_critical(conf, df).unwrap();
            assert!((got - want).abs() < 5e-4, "conf={conf} df={df}: {got}");
        }
        // 문서에 적은 예시 값(고정밀 계산으로 확인: 꼬리 확률 0.025000000000000022, 자유도 4).
        let want = 2.776_445_105_197_793_4;
        assert!(rel(t_critical(0.95, 4.0).unwrap(), want) < 1e-14);
        assert!(rel(t_quantile(0.975, 4.0).unwrap(), want) < 1e-14);
    }

    #[test]
    fn critical_matches_quantile() {
        for &df in &[1.0, 2.5, 4.0, 17.3, 1e3, 1e6] {
            for &conf in &[0.5, 0.8, 0.9, 0.95, 0.99] {
                let a = t_critical(conf, df).unwrap();
                let b = t_quantile(0.5 + 0.5 * conf, df).unwrap();
                assert!(rel(a, b) < 1e-13, "df={df} conf={conf}: {a} vs {b}");
            }
        }
    }

    #[test]
    fn quantile_is_antisymmetric_and_zero_at_half() {
        for &df in &[0.7, 1.0, 3.3, 12.0, 250.0, 1e7, 1e30, f64::INFINITY] {
            assert_eq!(t_quantile(0.5, df).unwrap(), 0.0);
            // 0.25와 0.125는 1 - (1 - p)가 p와 정확히 같아서 값도 비트까지 같다.
            for &p in &[0.125, 0.25] {
                assert_eq!(
                    t_quantile(p, df).unwrap(),
                    -t_quantile(1.0 - p, df).unwrap(),
                    "df={df} p={p}"
                );
            }
            // 그 밖의 p는 1 - p의 반올림만큼만 다르다.
            for &p in &[0.01, 0.2, 0.3, 0.45] {
                let lower = t_quantile(p, df).unwrap();
                let upper = t_quantile(1.0 - p, df).unwrap();
                assert!(lower < 0.0 && rel(-lower, upper) < 1e-13, "df={df} p={p}");
            }
        }
    }

    #[test]
    fn quantile_round_trips_through_sf() {
        for &df in &[0.3, 1.0, 2.5, 7.0, 30.0, 1e3, 1e6, 3e7, 1e12, 1e20] {
            for &q in &[
                0.49999, 0.4, 0.26, 0.25, 0.24, 0.1, 0.01, 1e-5, 1e-12, 1e-40, 1e-200,
            ] {
                let t = match t_upper_quantile(q, df) {
                    Ok(t) => t,
                    // 자유도 0.3의 아주 먼 꼬리만 f64 범위를 넘는다.
                    Err(StatsError::Overflow { .. }) if df < 1.0 && q < 1e-100 => continue,
                    Err(e) => panic!("df={df} q={q}: {e}"),
                };
                let back = t_sf(t, df).unwrap();
                assert!(rel(back, q) < 2e-12, "df={df} q={q} t={t} back={back}");
            }
        }
    }

    #[test]
    fn quantile_near_the_centre_keeps_relative_accuracy() {
        // p가 0.5에 아주 가까우면 t ≈ (p - ½) / f(0). 자유도 4: f(0) = 3/8.
        let p = 0.500_000_1_f64;
        let c = p - 0.5;
        let t = t_quantile(p, 4.0).unwrap();
        assert!(rel(t, c / 0.375) < 1e-12, "t={t}");
        // 자유도 1: tan(πc)
        assert!(rel(t_quantile(p, 1.0).unwrap(), (PI * c).tan()) < 1e-13);
        // 가장 작은 걸음
        let p = 0.5 + f64::EPSILON;
        assert!(rel(t_quantile(p, 1.0).unwrap(), PI * f64::EPSILON) < 1e-13);
    }

    #[test]
    fn large_df_approaches_normal() {
        for &p in &[0.6, 0.9, 0.975, 0.9999] {
            let z = crate::normal::norm_quantile(p).unwrap();
            // 1차 보정: t ≈ z + z(z² + 1)/(4ν)
            for &df in &[1e8, 1e12, 1e20] {
                let want = z + z * (z * z + 1.0) / (4.0 * df);
                assert!(
                    rel(t_quantile(p, df).unwrap(), want) < 1e-13,
                    "p={p} df={df}"
                );
            }
            assert_eq!(t_quantile(p, f64::INFINITY).unwrap(), z);
            assert_eq!(t_quantile(p, 1e26).unwrap(), z);
        }
        assert!(
            rel(
                t_cdf(-2.0, 1e12).unwrap(),
                crate::normal::norm_cdf(-2.0).unwrap()
            ) < 1e-11
        );
        assert_eq!(
            t_cdf(1.0, f64::INFINITY).unwrap(),
            crate::normal::norm_cdf(1.0).unwrap()
        );
    }

    #[test]
    fn cdf_limits_and_symmetry() {
        for &df in &[0.5, 1.0, 5.5, 100.0, 1e9] {
            assert_eq!(t_cdf(0.0, df).unwrap(), 0.5);
            assert_eq!(t_cdf(f64::INFINITY, df).unwrap(), 1.0);
            assert_eq!(t_cdf(f64::NEG_INFINITY, df).unwrap(), 0.0);
            assert_eq!(t_sf(f64::INFINITY, df).unwrap(), 0.0);
            let mut prev = 0.0;
            for i in -60..=60 {
                let t = i as f64 / 4.0;
                let p = t_cdf(t, df).unwrap();
                assert!(p >= prev, "df={df} t={t}");
                prev = p;
                assert!((p + t_cdf(-t, df).unwrap() - 1.0).abs() <= 4.5e-16);
                assert_eq!(t_sf(t, df).unwrap(), t_cdf(-t, df).unwrap());
            }
        }
    }

    #[test]
    fn tiny_and_huge_arguments() {
        // 아주 작은 t: P(0 < T < t) = t·f(0)
        let central = t_cdf(1e-200, 3.0).unwrap() - 0.5;
        assert_eq!(central, 0.0); // 0.5에 더하면 사라지는 크기
        let (tail, cen) = tail_and_central(1e-200, 3.0, ln_pdf_at_zero(3.0)).unwrap();
        assert_eq!(tail, 0.5);
        assert!(rel(cen, 1e-200 * 0.367_552_596_947_861_4) < 1e-14);
        // 아주 큰 t에서도 꼬리가 0으로 꺼지지 않는다(자유도 0.5: 꼬리 ∝ t^(-1/2)).
        let a = t_sf(1e150, 0.5).unwrap();
        let b = t_sf(1e170, 0.5).unwrap();
        assert!(rel(a / b, 1e10) < 1e-12, "a={a} b={b}");
    }

    #[test]
    fn rejects_bad_input() {
        for bad_df in [0.0, -1.0, f64::NAN, f64::NEG_INFINITY] {
            assert!(t_cdf(1.0, bad_df).is_err());
            assert!(t_sf(1.0, bad_df).is_err());
            assert!(t_quantile(0.9, bad_df).is_err());
            assert!(t_critical(0.95, bad_df).is_err());
        }
        for bad_p in [0.0, 1.0, -0.1, 1.1, f64::NAN] {
            assert!(t_quantile(bad_p, 5.0).is_err());
            assert!(t_critical(bad_p, 5.0).is_err());
        }
        assert!(t_cdf(f64::NAN, 5.0).is_err());
        assert!(t_sf(f64::NAN, 5.0).is_err());
    }

    #[test]
    fn critical_for_low_confidence_uses_the_central_mass() {
        // 자유도 1: P(|T| <= t) = conf이면 t = tan(π·conf/2). 아주 작은 신뢰수준도 자릿수를 지킨다.
        for &conf in &[1e-300_f64, 1e-20, 1e-9, 0.01, 0.3, 0.5] {
            let want = (PI * conf / 2.0).tan();
            assert!(
                rel(t_critical(conf, 1.0).unwrap(), want) < 2e-14,
                "conf={conf:e}"
            );
        }
        // 정규분포(자유도 무한대)도 같은 길로 간다: 작은 신뢰수준에서 z ≈ conf·√(π/2).
        let z = t_critical(1e-20, f64::INFINITY).unwrap();
        assert!(rel(z, 1e-20 * (PI / 2.0).sqrt()) < 1e-14, "z={z:e}");
        // 0.5 바로 아래와 위는 계산 길이 다르지만 값이 이어진다.
        let below = t_critical(0.5, 7.0).unwrap();
        let above = t_critical(0.500_000_000_000_000_1, 7.0).unwrap();
        assert!(rel(below, above) < 1e-13, "{below} {above}");
        // 신뢰수준이 비정규 수여도 값이 나온다.
        assert!(t_critical(5e-324, 3.0).unwrap() >= 0.0);
    }

    #[test]
    fn extreme_degrees_of_freedom_are_safe() {
        // 자유도가 아주 작거나 비정규 수여도 확률은 NaN이 아니다(ν → 0의 극한: 유한한 t에서 0.5).
        for &df in &[5e-324, 1e-320, 1e-310, 1e-300, 1e-100, 1e-20] {
            for &t in &[-1e300, -1.0, -1e-300, 0.0, 1e-300, 1.0, 1e300] {
                let p = t_cdf(t, df).unwrap();
                let q = t_sf(t, df).unwrap();
                assert!((p - 0.5).abs() < 1e-12, "df={df:e} t={t:e}: {p}");
                assert!((q - 0.5).abs() < 1e-12, "df={df:e} t={t:e}: {q}");
            }
            assert_eq!(t_cdf(f64::INFINITY, df).unwrap(), 1.0);
            assert_eq!(t_cdf(f64::NEG_INFINITY, df).unwrap(), 0.0);
            // 분위수는 자유도 0.001 미만에서 내지 않는다.
            assert!(matches!(
                t_quantile(0.9, df),
                Err(StatsError::InvalidParam { name: "df", .. })
            ));
            assert!(matches!(
                t_critical(0.95, df),
                Err(StatsError::InvalidParam { name: "df", .. })
            ));
        }
        // 가장 작은 자유도에서는 답이 f64 안이면 값을, 넘으면 넘침 오류를 낸다.
        assert!(t_quantile(0.6, T_QUANTILE_MIN_DF).unwrap().is_finite());
        assert!(matches!(
            t_quantile(0.9, T_QUANTILE_MIN_DF),
            Err(StatsError::Overflow { .. })
        ));
        // 자유도가 아주 커도(정규분포로 넘어가기 직전과 직후) 값이 이어진다.
        let a = t_critical(0.95, 9.9e24).unwrap();
        let b = t_critical(0.95, 1.1e25).unwrap();
        assert!(rel(a, b) < 1e-14, "{a} {b}");
        assert!(rel(t_sf(2.0, 9.9e24).unwrap(), t_sf(2.0, 1.1e25).unwrap()) < 1e-13);
    }

    #[test]
    fn overflow_is_reported_not_panicked() {
        // 자유도 0.01의 먼 꼬리 분위수는 f64 범위를 넘는다.
        assert!(matches!(
            t_quantile(1e-10, 0.01),
            Err(StatsError::Overflow { .. })
        ));
        assert!(matches!(
            t_quantile(1.0 - 1e-10, 0.01),
            Err(StatsError::Overflow { .. })
        ));
        // 넘지 않는 경우는 값을 낸다.
        assert!(t_quantile(0.6, 0.05).unwrap().is_finite());
    }
}
