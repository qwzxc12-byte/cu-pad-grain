//! die 단위 잭나이프: 비율 추정(BIF), 일반형(GPD처럼 분자·분모가 모두 die에 따라 변하는 값),
//! 두 조건의 차이.
//!
//! 접합면 지표의 신뢰구간은 die를 관측 단위로 둔다(docs/SPEC.md "접합면 지표"). 조건값 θ̂는 그 조건의
//! 모든 die로 한 번에 계산하고(예: BIF = 다리 길이의 합 / 겹침 길이의 합), 불확실성은 die를 하나씩 뺀
//! 값 θ₍ᵢ₎의 흩어짐으로 잰다.
//!
//! - 표준오차: `se = √((n-1)/n · Σ(θ₍ᵢ₎ - θ̄₍.₎)²)`, θ̄₍.₎는 θ₍ᵢ₎의 평균.
//! - 신뢰구간: `θ̂ ± t(conf, n-1) · se`(구간의 가운데는 전체 die로 낸 조건값, 치우침 보정은 하지 않는다).
//! - 유효 die가 3개 미만이면 신뢰구간을 내지 않는다.
//! - 두 조건의 차이는 두 잭나이프 표준오차를 Welch 방식으로 합친다(자유도는 각 `n - 1`).

use crate::accum::{check_conf, max_abs, neumaier_sum, scalbn, scale_exp, scaled_moments, unscale};
use crate::error::StatsError;
use crate::interval::{DiffInterval, combine_welch};
use crate::student::t_critical;

/// 잭나이프 신뢰구간을 내는 데 필요한 가장 적은 유효 die 수.
pub const JACKKNIFE_MIN_UNITS: usize = 3;

/// 잭나이프가 받는 가장 많은 die 수. die를 하나씩 빼고 다시 더하므로 계산량이 die 수의 제곱에
/// 비례한다(배포 빌드로 1,000개에 약 2 ms, 10,000개에 약 0.2초). 그래서 상한을 둔다.
pub const JACKKNIFE_MAX_UNITS: usize = 10_000;

/// 신뢰구간의 하한·상한을 잘라 넣을 범위.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Bounds {
    /// 가장 작은 값.
    pub lo: f64,
    /// 가장 큰 값.
    pub hi: f64,
}

impl Bounds {
    /// 0~1. BIF처럼 비율인 조건값에 쓴다.
    pub const UNIT: Bounds = Bounds { lo: 0.0, hi: 1.0 };
    /// -1~1. 두 비율의 차이에 쓴다.
    pub const UNIT_DIFF: Bounds = Bounds { lo: -1.0, hi: 1.0 };
    /// 0 이상. GPD처럼 음수가 될 수 없지만 1을 넘을 수 있는 값에 쓴다.
    pub const NON_NEGATIVE: Bounds = Bounds {
        lo: 0.0,
        hi: f64::INFINITY,
    };
}

/// 잭나이프로 낸 조건값과 신뢰구간.
#[derive(Debug, Clone, PartialEq)]
pub struct JackknifeEstimate {
    /// 유효 die 수.
    pub n: usize,
    /// 분자와 분모가 모두 0이라 뺀 die 수([`ratio_jackknife`]에서만 0이 아닐 수 있다).
    pub n_skipped: usize,
    /// 신뢰수준(0.95 = 95%).
    pub conf: f64,
    /// 모든 유효 die로 낸 조건값. die가 없거나 값을 정의할 수 없으면 `None`.
    pub estimate: Option<f64>,
    /// die를 하나 뺐을 때 값을 정의할 수 없었던 횟수. 0이 아니면 신뢰구간을 내지 않는다.
    pub loo_undefined: usize,
    /// 신뢰구간. 유효 die가 3개 미만이거나 `loo_undefined > 0`이면 `None`.
    pub ci: Option<JackknifeInterval>,
}

/// 잭나이프 신뢰구간.
#[derive(Debug, Clone, PartialEq)]
pub struct JackknifeInterval {
    /// 잭나이프 표준오차.
    pub se: f64,
    /// 자유도 `n - 1`.
    pub df: f64,
    /// 양쪽 신뢰구간의 t 임계값.
    pub t: f64,
    /// 신뢰구간 반폭 `t · se`(범위로 자르기 전 값. 보고서에는 추정 정밀도로 적는다).
    pub half_width: f64,
    /// 신뢰구간 하한(범위를 줬으면 자른 값).
    pub lower: f64,
    /// 신뢰구간 상한(범위를 줬으면 자른 값).
    pub upper: f64,
    /// 하한이나 상한을 범위로 잘랐으면 `true`.
    pub clipped: bool,
}

/// 두 조건의 조건값 차이와 신뢰구간.
#[derive(Debug, Clone, PartialEq)]
pub struct EstimateDiff {
    /// 신뢰수준(0.95 = 95%).
    pub conf: f64,
    /// 차이 `비교 조건의 조건값 - 기준 조건의 조건값`. 어느 한쪽에 조건값이 없으면 `None`.
    pub diff: Option<f64>,
    /// 차이의 신뢰구간. 어느 한쪽에 신뢰구간이 없으면 `None`.
    pub ci: Option<DiffInterval>,
}

/// 잭나이프 계산의 중간 결과(배율이 걸려 있을 수 있다).
struct Raw {
    n: usize,
    n_skipped: usize,
    estimate: Option<f64>,
    loo: Vec<f64>,
    undefined: usize,
}

fn check_bounds(bounds: Option<Bounds>) -> Result<(), StatsError> {
    match bounds {
        Some(b) if b.lo.is_nan() || b.hi.is_nan() || b.lo > b.hi => Err(StatsError::InvalidParam {
            name: "bounds",
            value: b.lo,
            expected: "자를 범위는 숫자여야 하고 하한이 상한보다 크면 안 됩니다.",
        }),
        _ => Ok(()),
    }
}

fn check_unit_count(n: usize) -> Result<(), StatsError> {
    if n > JACKKNIFE_MAX_UNITS {
        Err(StatsError::InvalidParam {
            name: "die 수",
            value: n as f64,
            expected: "잭나이프는 die 10,000개까지만 받습니다.",
        })
    } else {
        Ok(())
    }
}

/// 사용자 함수가 돌려준 값이 유한한지 본다.
fn checked(
    value: Option<f64>,
    what: &'static str,
    index: usize,
) -> Result<Option<f64>, StatsError> {
    match value {
        Some(v) if !v.is_finite() => Err(StatsError::NonFinite { what, index }),
        other => Ok(other),
    }
}

/// 하한·상한을 범위 안으로 자른다. 잘랐으면 `true`.
fn clip(lower: &mut f64, upper: &mut f64, bounds: Option<Bounds>) -> bool {
    let Some(b) = bounds else {
        return false;
    };
    let lo = lower.max(b.lo).min(b.hi);
    let hi = upper.max(b.lo).min(b.hi);
    let changed = lo != *lower || hi != *upper;
    *lower = lo;
    *upper = hi;
    changed
}

/// 중간 결과에서 표준오차와 신뢰구간을 만든다. `shift`는 결과에 곱할 2의 지수다(비율 추정의 배율 되돌리기).
fn finish(
    raw: Raw,
    conf: f64,
    shift: i32,
    bounds: Option<Bounds>,
) -> Result<JackknifeEstimate, StatsError> {
    let Raw {
        n,
        n_skipped,
        estimate,
        loo,
        undefined,
    } = raw;
    let mut out = JackknifeEstimate {
        n,
        n_skipped,
        conf,
        estimate: None,
        loo_undefined: undefined,
        ci: None,
    };
    let Some(est) = estimate else {
        return Ok(out);
    };
    out.estimate = Some(unscale(est, shift, "조건값")?);
    if n < JACKKNIFE_MIN_UNITS || undefined > 0 || loo.len() != n {
        return Ok(out);
    }
    let k = scale_exp(max_abs(&loo).max(est.abs()));
    let Some((_, ss)) = scaled_moments(&loo, k) else {
        return Ok(out);
    };
    let nf = n as f64;
    let df = nf - 1.0;
    let se = (ss * df / nf).sqrt();
    let t = t_critical(conf, df)?;
    let hw = t * se;
    let e = scalbn(est, -k);
    let total = k + shift;
    let mut lower = unscale(e - hw, total, "신뢰구간 하한")?;
    let mut upper = unscale(e + hw, total, "신뢰구간 상한")?;
    let clipped = clip(&mut lower, &mut upper, bounds);
    out.ci = Some(JackknifeInterval {
        se: unscale(se, total, "잭나이프 표준오차")?,
        df,
        t,
        half_width: unscale(hw, total, "신뢰구간 반폭")?,
        lower,
        upper,
        clipped,
    });
    Ok(out)
}

/// 일반형 잭나이프: "die 부분집합 -> 값" 함수의 조건값과 신뢰구간.
///
/// - 받는 값: die 수 `n`, 신뢰수준 `conf`, 하한·상한을 자를 범위 `bounds`(자르지 않으면 `None`),
///   그리고 함수 `f`. `f`는 포함할 die 번호(0부터, 오름차순)의 목록을 받아 그 die들만으로 계산한
///   값을 돌려준다. 값을 정의할 수 없으면(예: 걸친 grain이 하나도 없어 GPD를 못 냄) `None`.
/// - 돌려주는 값: 모든 die로 낸 조건값, 잭나이프 표준오차, 자유도 n-1의 t 신뢰구간. `n < 3`이거나
///   die 하나를 뺀 값 가운데 정의할 수 없는 것이 있으면 신뢰구간은 `None`이다.
/// - 오류: `f`가 NaN·무한대를 돌려주면 `NonFinite`, `conf`·`bounds`가 잘못됐거나 `n`이
///   10,000([`JACKKNIFE_MAX_UNITS`])을 넘으면 `InvalidParam`.
///
/// `f`는 `n + 1`번(전체 1번, die 하나씩 뺀 n번) 불린다. `n < 3`이면 전체 1번만 불린다.
/// 결과가 die 순서와 무관하려면 `f` 안의 합도 순서에 무관해야 한다. die별 합으로 표현되는 값이면
/// 그 점을 대신 챙겨 주는 [`jackknife_sums`]를 쓴다.
///
/// ```
/// // GPD = 걸친 grain의 평균 깊이 / max(위 pad 평균 ECD, 아래 pad 평균 ECD)
/// // die마다 (깊이 합, 걸친 grain 수, 위 ECD 합, 위 grain 수, 아래 ECD 합, 아래 grain 수)
/// let dies = [
///     [310.0, 4.0, 5200.0, 21.0, 4900.0, 19.0],
///     [150.0, 2.0, 6100.0, 24.0, 5800.0, 22.0],
///     [420.0, 5.0, 4700.0, 18.0, 5100.0, 20.0],
///     [0.0, 0.0, 5600.0, 23.0, 5300.0, 21.0],
/// ];
/// let gpd = pg_stats::jackknife(dies.len(), 0.95, Some(pg_stats::Bounds::NON_NEGATIVE), |idx| {
///     let sum = |c: usize| idx.iter().map(|&i| dies[i][c]).sum::<f64>();
///     if sum(1) == 0.0 || sum(3) == 0.0 || sum(5) == 0.0 {
///         return None;
///     }
///     Some((sum(0) / sum(1)) / (sum(2) / sum(3)).max(sum(4) / sum(5)))
/// })
/// .unwrap();
/// assert!(gpd.estimate.is_some() && gpd.ci.is_some());
/// ```
pub fn jackknife<F>(
    n: usize,
    conf: f64,
    bounds: Option<Bounds>,
    mut f: F,
) -> Result<JackknifeEstimate, StatsError>
where
    F: FnMut(&[usize]) -> Option<f64>,
{
    check_conf(conf)?;
    check_bounds(bounds)?;
    check_unit_count(n)?;
    let mut raw = Raw {
        n,
        n_skipped: 0,
        estimate: None,
        loo: Vec::new(),
        undefined: 0,
    };
    if n > 0 {
        let all: Vec<usize> = (0..n).collect();
        raw.estimate = checked(f(&all), "잭나이프 전체 값", 0)?;
    }
    if raw.estimate.is_some() && n >= JACKKNIFE_MIN_UNITS {
        let mut subset: Vec<usize> = Vec::with_capacity(n - 1);
        for skip in 0..n {
            subset.clear();
            subset.extend((0..n).filter(|&i| i != skip));
            match checked(f(&subset), "die 하나를 뺀 잭나이프 값", skip)? {
                Some(v) => raw.loo.push(v),
                None => raw.undefined += 1,
            }
        }
    }
    finish(raw, conf, 0, bounds)
}

/// 성분별 합과 die 하나씩 뺀 합으로 조건값들을 만든다(배율·자르기 전).
fn sums_core<const K: usize, F>(units: &[[f64; K]], mut f: F) -> Result<Raw, StatsError>
where
    F: FnMut(&[f64; K]) -> Option<f64>,
{
    let n = units.len();
    // 성분마다 값 크기순으로 die 번호를 정렬해 두고 그 순서로 더한다(입력 순서와 무관한 합).
    let mut orders: Vec<Vec<usize>> = Vec::with_capacity(K);
    for c in 0..K {
        let mut order: Vec<usize> = (0..n).collect();
        order.sort_unstable_by(|&i, &j| units[i][c].total_cmp(&units[j][c]));
        orders.push(order);
    }
    let sums = |skip: Option<usize>| -> Result<[f64; K], StatsError> {
        let mut out = [0.0_f64; K];
        for (c, (slot, order)) in out.iter_mut().zip(&orders).enumerate() {
            let s = neumaier_sum(
                order
                    .iter()
                    .filter(|&&i| Some(i) != skip)
                    .map(|&i| units[i][c]),
            );
            if !s.is_finite() {
                return Err(StatsError::Overflow {
                    what: "die별 값의 합",
                });
            }
            *slot = s;
        }
        Ok(out)
    };
    let mut raw = Raw {
        n,
        n_skipped: 0,
        estimate: None,
        loo: Vec::new(),
        undefined: 0,
    };
    if n > 0 {
        raw.estimate = checked(f(&sums(None)?), "잭나이프 전체 값", 0)?;
    }
    if raw.estimate.is_some() && n >= JACKKNIFE_MIN_UNITS {
        for skip in 0..n {
            match checked(f(&sums(Some(skip))?), "die 하나를 뺀 잭나이프 값", skip)? {
                Some(v) => raw.loo.push(v),
                None => raw.undefined += 1,
            }
        }
    }
    Ok(raw)
}

/// die별 합으로 표현되는 값의 잭나이프.
///
/// - 받는 값: die마다 더할 수 있는 성분 `K`개(`units[die][성분]`), 신뢰수준 `conf`, 자를 범위
///   `bounds`, 그리고 "성분별 합 -> 값" 함수 `f`(값을 정의할 수 없으면 `None`).
/// - 돌려주는 값, 오류: [`jackknife`]와 같다. 성분에 NaN·무한대가 있으면 `NonFinite`(`index`는 die 번호),
///   성분 합이 f64를 넘으면 `Overflow`.
///
/// 성분별 합은 값을 크기순으로 정렬해 보정 합으로 더하므로 die 순서를 바꿔도 결과가 비트까지 같다.
///
/// ```
/// // GPD: die마다 [깊이 합, 걸친 grain 수, 위 ECD 합, 위 grain 수, 아래 ECD 합, 아래 grain 수]
/// let dies = [
///     [310.0, 4.0, 5200.0, 21.0, 4900.0, 19.0],
///     [150.0, 2.0, 6100.0, 24.0, 5800.0, 22.0],
///     [420.0, 5.0, 4700.0, 18.0, 5100.0, 20.0],
/// ];
/// let gpd = pg_stats::jackknife_sums(&dies, 0.95, Some(pg_stats::Bounds::NON_NEGATIVE), |s| {
///     if s[1] == 0.0 || s[3] == 0.0 || s[5] == 0.0 {
///         return None;
///     }
///     Some((s[0] / s[1]) / (s[2] / s[3]).max(s[4] / s[5]))
/// })
/// .unwrap();
/// assert_eq!(gpd.n, 3);
/// assert!(gpd.ci.is_some());
/// ```
pub fn jackknife_sums<const K: usize, F>(
    units: &[[f64; K]],
    conf: f64,
    bounds: Option<Bounds>,
    f: F,
) -> Result<JackknifeEstimate, StatsError>
where
    F: FnMut(&[f64; K]) -> Option<f64>,
{
    check_conf(conf)?;
    check_bounds(bounds)?;
    check_unit_count(units.len())?;
    if let Some(index) = units.iter().position(|u| u.iter().any(|v| !v.is_finite())) {
        return Err(StatsError::NonFinite {
            what: "units",
            index,
        });
    }
    finish(sums_core(units, f)?, conf, 0, bounds)
}

/// 비율 추정의 잭나이프: 조건값 = 분자의 합 / 분모의 합.
///
/// BIF에 쓴다(die별 다리 길이와 겹침 길이). 조건값은 die별 비의 평균이 아니라 합의 비다.
///
/// - 받는 값: die별 `(분자, 분모)` 쌍, 신뢰수준 `conf`, 자를 범위 `bounds`(BIF는
///   `Some(Bounds::UNIT)`).
/// - 돌려주는 값: 조건값, 잭나이프 표준오차, 자유도 n-1의 t 신뢰구간. 분자와 분모가 모두 0인 die는
///   유효 die에서 빼고 `n_skipped`에 센다. 유효 die가 3개 미만이면 신뢰구간은 `None`, 하나도 없으면
///   조건값도 `None`이다.
/// - 오류: 값에 NaN·무한대가 있으면 `NonFinite`, 분모가 음수이거나 분모만 0이면 `InvalidPair`,
///   `conf`·`bounds`가 잘못됐거나 die가 10,000개([`JACKKNIFE_MAX_UNITS`])를 넘으면 `InvalidParam`,
///   결과가 f64를 넘으면 `Overflow`.
///
/// die 순서를 바꿔도 결과는 비트까지 같다. 분자·분모가 아주 크거나 작아도(1e±300) 넘치지 않게
/// 2의 거듭제곱 배율을 걸어 계산한다.
pub fn ratio_jackknife(
    pairs: &[(f64, f64)],
    conf: f64,
    bounds: Option<Bounds>,
) -> Result<JackknifeEstimate, StatsError> {
    check_conf(conf)?;
    check_bounds(bounds)?;
    check_unit_count(pairs.len())?;
    let mut valid: Vec<[f64; 2]> = Vec::with_capacity(pairs.len());
    for (index, &(num, den)) in pairs.iter().enumerate() {
        if !num.is_finite() || !den.is_finite() {
            return Err(StatsError::NonFinite {
                what: "pairs",
                index,
            });
        }
        if den < 0.0 {
            return Err(StatsError::InvalidPair {
                index,
                reason: "분모가 음수입니다.",
            });
        }
        if den == 0.0 {
            if num != 0.0 {
                return Err(StatsError::InvalidPair {
                    index,
                    reason: "분모가 0인데 분자가 0이 아닙니다.",
                });
            }
            continue;
        }
        valid.push([num, den]);
    }
    let n_skipped = pairs.len() - valid.len();
    let k_num = scale_exp(valid.iter().fold(0.0_f64, |m, u| m.max(u[0].abs())));
    let k_den = scale_exp(valid.iter().fold(0.0_f64, |m, u| m.max(u[1])));
    for u in &mut valid {
        u[0] = scalbn(u[0], -k_num);
        u[1] = scalbn(u[1], -k_den);
    }
    let mut raw = sums_core(
        &valid,
        |s| if s[1] > 0.0 { Some(s[0] / s[1]) } else { None },
    )?;
    raw.n_skipped = n_skipped;
    finish(raw, conf, k_num - k_den, bounds)
}

/// 두 조건의 조건값 차이와 신뢰구간(두 잭나이프 표준오차를 Welch 방식으로 합친다).
///
/// - 받는 값: 기준 조건과 비교 조건의 잭나이프 결과, 차이의 신뢰수준 `conf`, 자를 범위 `bounds`
///   (두 BIF의 차이는 `Some(Bounds::UNIT_DIFF)`).
/// - 돌려주는 값: 차이(`condition - reference`), 표준오차 `√(se₁² + se₂²)`, Welch-Satterthwaite
///   자유도(각 조건의 자유도는 유효 die 수 - 1), 하한, 상한. 어느 한쪽에 신뢰구간이 없으면 차이의
///   신뢰구간도 `None`이다. 두 표준오차가 모두 0이면 반폭은 0이고 자유도·임계값은 `None`이다.
/// - 오류: `conf`·`bounds`가 잘못됐으면 `InvalidParam`, 결과가 f64를 넘으면 `Overflow`.
///
/// BIF의 차이는 0.25가 25%p다. 두 입력의 신뢰수준은 쓰지 않는다(표준오차와 자유도만 쓴다).
pub fn jackknife_diff(
    reference: &JackknifeEstimate,
    condition: &JackknifeEstimate,
    conf: f64,
    bounds: Option<Bounds>,
) -> Result<EstimateDiff, StatsError> {
    check_conf(conf)?;
    check_bounds(bounds)?;
    let mut out = EstimateDiff {
        conf,
        diff: None,
        ci: None,
    };
    let (Some(r), Some(c)) = (reference.estimate, condition.estimate) else {
        return Ok(out);
    };
    let d = c - r;
    if !d.is_finite() {
        return Err(StatsError::Overflow {
            what: "조건값의 차이",
        });
    }
    out.diff = Some(d);
    let (Some(ci_r), Some(ci_c)) = (&reference.ci, &condition.ci) else {
        return Ok(out);
    };
    let parts = combine_welch(ci_r.se, ci_r.df, ci_c.se, ci_c.df, conf)?;
    let mut lower = d - parts.half_width;
    let mut upper = d + parts.half_width;
    if !(parts.se.is_finite() && lower.is_finite() && upper.is_finite()) {
        return Err(StatsError::Overflow {
            what: "차이의 신뢰구간",
        });
    }
    let clipped = clip(&mut lower, &mut upper, bounds);
    out.ci = Some(DiffInterval {
        se: parts.se,
        df: parts.df,
        t: parts.t,
        half_width: parts.half_width,
        lower,
        upper,
        clipped,
    });
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::interval::mean_ci;

    fn rel(got: f64, want: f64) -> f64 {
        if got == want {
            0.0
        } else {
            ((got - want) / want).abs()
        }
    }

    #[test]
    fn ratio_with_unit_denominators_equals_mean_ci() {
        // 분모가 모두 1이면 합의 비 = 평균이고, 잭나이프 표준오차 = sd/√n이다.
        let x = [0.31, 0.42, 0.18, 0.55, 0.47, 0.29];
        let pairs: Vec<(f64, f64)> = x.iter().map(|&v| (v, 1.0)).collect();
        let jk = ratio_jackknife(&pairs, 0.95, None).unwrap();
        let m = mean_ci(&x, 0.95).unwrap();
        let (a, b) = (jk.ci.unwrap(), m.ci.unwrap());
        assert_eq!(jk.n, 6);
        assert!(rel(jk.estimate.unwrap(), m.mean.unwrap()) < 1e-15);
        assert!(rel(a.se, b.se) < 1e-13);
        assert_eq!(a.df, 5.0);
        assert_eq!(a.t, b.t);
        assert!(rel(a.lower, b.lower) < 1e-13);
        assert!(rel(a.upper, b.upper) < 1e-13);
        assert!(!a.clipped);
    }

    #[test]
    fn ratio_hand_computed() {
        // (1,2), (2,4), (6,6): 합의 비 9/12 = 0.75
        // 하나씩 뺀 값: 8/10 = 0.8, 7/8 = 0.875, 3/6 = 0.5 → 평균 0.725
        // Σ편차² = 0.005625 + 0.0225 + 0.050625 = 0.07875, se = √(2/3 · 0.07875) = √0.0525
        let jk = ratio_jackknife(&[(1.0, 2.0), (2.0, 4.0), (6.0, 6.0)], 0.95, None).unwrap();
        assert_eq!(jk.estimate, Some(0.75));
        let ci = jk.ci.unwrap();
        assert!(rel(ci.se, 0.0525_f64.sqrt()) < 1e-14);
        assert_eq!(ci.df, 2.0);
        // t(0.975, 2) = 0.95 / √0.04875 = 4.302652729749464
        assert!(rel(ci.t, 4.302_652_729_749_464) < 1e-13);
        assert!(rel(ci.half_width, 4.302_652_729_749_464 * 0.0525_f64.sqrt()) < 1e-13);
        assert!(rel(ci.upper, 0.75 + ci.half_width) < 1e-14);
        assert!((ci.lower - (0.75 - ci.half_width)).abs() < 1e-14);
    }

    #[test]
    fn ratio_clips_to_unit_interval() {
        let pairs = [(1.0, 2.0), (2.0, 4.0), (6.0, 6.0)];
        let open = ratio_jackknife(&pairs, 0.95, None).unwrap().ci.unwrap();
        assert!(open.lower < 0.0 && open.upper > 1.0);
        let jk = ratio_jackknife(&pairs, 0.95, Some(Bounds::UNIT)).unwrap();
        let ci = jk.ci.unwrap();
        assert_eq!((ci.lower, ci.upper), (0.0, 1.0));
        assert!(ci.clipped);
        // 반폭과 표준오차는 자르기 전 값 그대로다.
        assert_eq!(ci.half_width, open.half_width);
        assert_eq!(ci.se, open.se);
        assert_eq!(jk.estimate, Some(0.75));
        // 범위 안에 이미 들어 있으면 표시하지 않는다.
        let wide = ratio_jackknife(
            &pairs,
            0.95,
            Some(Bounds {
                lo: -10.0,
                hi: 10.0,
            }),
        )
        .unwrap()
        .ci
        .unwrap();
        assert!(!wide.clipped);
        assert_eq!((wide.lower, wide.upper), (open.lower, open.upper));
    }

    #[test]
    fn ratio_few_units() {
        let none = ratio_jackknife(&[], 0.95, Some(Bounds::UNIT)).unwrap();
        assert_eq!((none.n, none.estimate, none.ci.is_none()), (0, None, true));
        let one = ratio_jackknife(&[(3.0, 12.0)], 0.95, Some(Bounds::UNIT)).unwrap();
        assert_eq!(
            (one.n, one.estimate, one.ci.is_none()),
            (1, Some(0.25), true)
        );
        let two = ratio_jackknife(&[(3.0, 12.0), (1.0, 4.0)], 0.95, Some(Bounds::UNIT)).unwrap();
        assert_eq!(
            (two.n, two.estimate, two.ci.is_none()),
            (2, Some(0.25), true)
        );
        let three = ratio_jackknife(
            &[(3.0, 12.0), (1.0, 4.0), (5.0, 8.0)],
            0.95,
            Some(Bounds::UNIT),
        )
        .unwrap();
        assert_eq!(three.n, 3);
        assert!(three.ci.is_some());
    }

    #[test]
    fn ratio_skips_empty_units_and_rejects_bad_pairs() {
        // (0, 0)인 die는 유효 die가 아니다: 넣기 전과 결과가 같고 개수만 기록된다.
        let base = [(3.0, 12.0), (1.0, 4.0), (5.0, 8.0), (0.0, 9.0)];
        let with_empty = [
            (3.0, 12.0),
            (0.0, 0.0),
            (1.0, 4.0),
            (5.0, 8.0),
            (0.0, 9.0),
            (0.0, 0.0),
        ];
        let a = ratio_jackknife(&base, 0.95, None).unwrap();
        let b = ratio_jackknife(&with_empty, 0.95, None).unwrap();
        assert_eq!((a.n, a.n_skipped), (4, 0));
        assert_eq!((b.n, b.n_skipped), (4, 2));
        assert_eq!(a.estimate, b.estimate);
        assert_eq!(a.ci, b.ci);
        // 유효 die가 2개로 줄면 신뢰구간이 없다.
        let few = ratio_jackknife(&[(1.0, 2.0), (0.0, 0.0), (1.0, 3.0)], 0.95, None).unwrap();
        assert_eq!((few.n, few.n_skipped, few.ci.is_none()), (2, 1, true));
        assert_eq!(
            ratio_jackknife(&[(1.0, 2.0), (1.0, -2.0)], 0.95, None),
            Err(StatsError::InvalidPair {
                index: 1,
                reason: "분모가 음수입니다."
            })
        );
        assert!(matches!(
            ratio_jackknife(&[(1.0, 0.0)], 0.95, None),
            Err(StatsError::InvalidPair { index: 0, .. })
        ));
        assert_eq!(
            ratio_jackknife(&[(1.0, 2.0), (f64::NAN, 2.0)], 0.95, None),
            Err(StatsError::NonFinite {
                what: "pairs",
                index: 1
            })
        );
        assert!(ratio_jackknife(&[(1.0, 2.0)], 1.5, None).is_err());
        assert!(ratio_jackknife(&[(1.0, 2.0)], 0.95, Some(Bounds { lo: 1.0, hi: 0.0 })).is_err());
        assert!(
            ratio_jackknife(
                &[(1.0, 2.0)],
                0.95,
                Some(Bounds {
                    lo: f64::NAN,
                    hi: 1.0
                })
            )
            .is_err()
        );
    }

    #[test]
    fn ratio_equal_ratios_have_zero_width() {
        let jk = ratio_jackknife(
            &[(1.0, 4.0), (2.0, 8.0), (0.5, 2.0), (4.0, 16.0)],
            0.95,
            Some(Bounds::UNIT),
        )
        .unwrap();
        let ci = jk.ci.unwrap();
        assert_eq!(jk.estimate, Some(0.25));
        assert_eq!(
            (ci.se, ci.half_width, ci.lower, ci.upper),
            (0.0, 0.0, 0.25, 0.25)
        );
        assert!(!ci.clipped);
    }

    #[test]
    fn ratio_is_order_independent() {
        let a = [
            (12.5, 80.0),
            (30.25, 95.5),
            (0.0, 77.0),
            (41.0, 102.25),
            (18.75, 88.0),
            (25.5, 91.5),
        ];
        let mut b = a;
        b.reverse();
        let c = [a[3], a[0], a[5], a[2], a[4], a[1]];
        let ra = ratio_jackknife(&a, 0.95, Some(Bounds::UNIT)).unwrap();
        assert_eq!(ra, ratio_jackknife(&b, 0.95, Some(Bounds::UNIT)).unwrap());
        assert_eq!(ra, ratio_jackknife(&c, 0.95, Some(Bounds::UNIT)).unwrap());
    }

    #[test]
    fn ratio_extreme_magnitudes() {
        let unit = [(12.5, 80.0), (30.25, 95.5), (41.0, 102.25), (18.75, 88.0)];
        let want = ratio_jackknife(&unit, 0.95, None).unwrap();
        let wc = want.ci.clone().unwrap();
        // 분자·분모에 2의 거듭제곱을 곱하면 결과는 그 비만큼만 정확히 달라진다.
        for &(sn, sd) in &[
            (1000_i32, 1000_i32),
            (-1000, -1000),
            (900, -900),
            (-900, 900),
            (0, 1010),
        ] {
            let pairs: Vec<(f64, f64)> = unit
                .iter()
                .map(|&(n, d)| (scalbn(n, sn), scalbn(d, sd)))
                .collect();
            let got = ratio_jackknife(&pairs, 0.95, None);
            if sn - sd > 1000 {
                // 비 자체가 f64 범위를 넘는다.
                assert!(
                    matches!(got, Err(StatsError::Overflow { .. })),
                    "sn={sn} sd={sd}"
                );
                continue;
            }
            let got = got.unwrap();
            let gc = got.ci.unwrap();
            let s = |v: f64| scalbn(v, sn - sd);
            assert_eq!(
                got.estimate.unwrap(),
                s(want.estimate.unwrap()),
                "sn={sn} sd={sd}"
            );
            assert_eq!(gc.se, s(wc.se), "sn={sn} sd={sd}");
            assert_eq!(gc.lower, s(wc.lower), "sn={sn} sd={sd}");
            assert_eq!(gc.upper, s(wc.upper), "sn={sn} sd={sd}");
        }
    }

    #[test]
    fn general_form_matches_mean_ci() {
        let x = [10.5, 12.25, 9.75, 11.0, 13.5];
        let jk = jackknife(x.len(), 0.9, None, |idx| {
            Some(idx.iter().map(|&i| x[i]).sum::<f64>() / idx.len() as f64)
        })
        .unwrap();
        let m = mean_ci(&x, 0.9).unwrap();
        let (a, b) = (jk.ci.unwrap(), m.ci.unwrap());
        assert!(rel(jk.estimate.unwrap(), m.mean.unwrap()) < 1e-15);
        assert!(rel(a.se, b.se) < 1e-13);
        assert!(rel(a.half_width, b.half_width) < 1e-13);
        assert_eq!(a.t, b.t);
    }

    #[test]
    fn general_form_calls_function_n_plus_one_times() {
        let mut calls = Vec::new();
        let jk = jackknife(4, 0.95, None, |idx| {
            calls.push(idx.to_vec());
            Some(idx.len() as f64)
        })
        .unwrap();
        assert_eq!(calls.len(), 5);
        assert_eq!(calls[0], vec![0, 1, 2, 3]);
        assert_eq!(calls[1], vec![1, 2, 3]);
        assert_eq!(calls[2], vec![0, 2, 3]);
        assert_eq!(calls[4], vec![0, 1, 2]);
        // 하나 뺀 값이 모두 3이므로 표준오차 0.
        assert_eq!(jk.estimate, Some(4.0));
        assert_eq!(jk.ci.unwrap().se, 0.0);
        // n < 3이면 전체 값만 구한다.
        let mut count = 0;
        let small = jackknife(2, 0.95, None, |_| {
            count += 1;
            Some(1.0)
        })
        .unwrap();
        assert_eq!(
            (count, small.estimate, small.ci.is_none()),
            (1, Some(1.0), true)
        );
        let mut count = 0;
        let empty = jackknife(0, 0.95, None, |_| {
            count += 1;
            Some(1.0)
        })
        .unwrap();
        assert_eq!((count, empty.n, empty.estimate), (0, 0, None));
    }

    #[test]
    fn undefined_values_suppress_the_interval() {
        // 걸친 grain이 die 0에만 있다: die 0을 빼면 값을 낼 수 없다.
        let depth = [[300.0, 3.0], [0.0, 0.0], [0.0, 0.0], [0.0, 0.0]];
        let jk = jackknife_sums(&depth, 0.95, None, |s| {
            if s[1] > 0.0 { Some(s[0] / s[1]) } else { None }
        })
        .unwrap();
        assert_eq!(jk.estimate, Some(100.0));
        assert_eq!(jk.loo_undefined, 1);
        assert!(jk.ci.is_none());
        // 전체 값부터 정의할 수 없으면 조건값도 없다.
        let none = jackknife_sums(&[[0.0, 0.0]; 5], 0.95, None, |s| {
            if s[1] > 0.0 { Some(s[0] / s[1]) } else { None }
        })
        .unwrap();
        assert_eq!(
            (none.n, none.estimate, none.loo_undefined, none.ci.is_none()),
            (5, None, 0, true)
        );
    }

    #[test]
    fn sums_form_matches_ratio_and_general_form() {
        let dies = [
            [12.5, 80.0],
            [30.25, 95.5],
            [0.0, 77.0],
            [41.0, 102.25],
            [18.75, 88.0],
        ];
        let pairs: Vec<(f64, f64)> = dies.iter().map(|d| (d[0], d[1])).collect();
        let by_ratio = ratio_jackknife(&pairs, 0.95, Some(Bounds::UNIT)).unwrap();
        let by_sums =
            jackknife_sums(&dies, 0.95, Some(Bounds::UNIT), |s| Some(s[0] / s[1])).unwrap();
        let by_general = jackknife(dies.len(), 0.95, Some(Bounds::UNIT), |idx| {
            let num: f64 = idx.iter().map(|&i| dies[i][0]).sum();
            let den: f64 = idx.iter().map(|&i| dies[i][1]).sum();
            Some(num / den)
        })
        .unwrap();
        for other in [&by_sums, &by_general] {
            assert!(rel(other.estimate.unwrap(), by_ratio.estimate.unwrap()) < 1e-15);
            let (a, b) = (other.ci.clone().unwrap(), by_ratio.ci.clone().unwrap());
            assert!(rel(a.se, b.se) < 1e-12);
            assert!(rel(a.lower, b.lower) < 1e-12);
            assert!(rel(a.upper, b.upper) < 1e-12);
        }
    }

    #[test]
    fn sums_form_is_order_independent_and_validates() {
        let a = [
            [310.0, 4.0, 5200.0, 21.0],
            [150.0, 2.0, 6100.0, 24.0],
            [420.0, 5.0, 4700.0, 18.0],
            [95.0, 1.0, 5600.0, 23.0],
        ];
        let b = [a[2], a[0], a[3], a[1]];
        let f = |s: &[f64; 4]| {
            if s[1] > 0.0 {
                Some((s[0] / s[1]) / (s[2] / s[3]))
            } else {
                None
            }
        };
        let ra = jackknife_sums(&a, 0.95, Some(Bounds::NON_NEGATIVE), f).unwrap();
        let rb = jackknife_sums(&b, 0.95, Some(Bounds::NON_NEGATIVE), f).unwrap();
        assert_eq!(ra, rb);
        assert!(ra.ci.is_some());
        let bad = [[1.0, 2.0], [f64::INFINITY, 1.0]];
        assert_eq!(
            jackknife_sums(&bad, 0.95, None, |s| Some(s[0] / s[1])),
            Err(StatsError::NonFinite {
                what: "units",
                index: 1
            })
        );
        // 함수가 유한하지 않은 값을 주면 오류.
        assert!(matches!(
            jackknife_sums(&[[1.0, 0.0]; 3], 0.95, None, |s| Some(s[0] / s[1])),
            Err(StatsError::NonFinite { .. })
        ));
        assert!(matches!(
            jackknife(JACKKNIFE_MAX_UNITS + 1, 0.95, None, |_| Some(0.0)),
            Err(StatsError::InvalidParam { .. })
        ));
    }

    #[test]
    fn diff_combines_standard_errors_like_welch() {
        let reference = ratio_jackknife(
            &[
                (10.0, 100.0),
                (14.0, 110.0),
                (9.0, 95.0),
                (16.0, 105.0),
                (12.0, 98.0),
            ],
            0.95,
            None,
        )
        .unwrap();
        let condition = ratio_jackknife(
            &[(40.0, 100.0), (52.0, 104.0), (35.0, 97.0), (47.0, 108.0)],
            0.95,
            None,
        )
        .unwrap();
        let d = jackknife_diff(&reference, &condition, 0.95, Some(Bounds::UNIT_DIFF)).unwrap();
        let (r, c) = (reference.ci.clone().unwrap(), condition.ci.clone().unwrap());
        let diff = condition.estimate.unwrap() - reference.estimate.unwrap();
        assert_eq!(d.diff, Some(diff));
        let ci = d.ci.unwrap();
        let se = (r.se * r.se + c.se * c.se).sqrt();
        let df = (r.se * r.se + c.se * c.se).powi(2) / (r.se.powi(4) / 4.0 + c.se.powi(4) / 3.0);
        assert!(rel(ci.se, se) < 1e-14);
        assert!(rel(ci.df.unwrap(), df) < 1e-13);
        let t = t_critical(0.95, df).unwrap();
        assert!(rel(ci.half_width, t * se) < 1e-12);
        assert!(rel(ci.lower, diff - t * se) < 1e-12);
        assert!(rel(ci.upper, diff + t * se) < 1e-12);
        assert!(!ci.clipped && !ci.contains_zero());
        // 순서를 바꾸면 부호만 바뀐다.
        let back = jackknife_diff(&condition, &reference, 0.95, Some(Bounds::UNIT_DIFF)).unwrap();
        assert_eq!(back.diff, Some(-diff));
        assert_eq!(back.ci.unwrap().lower, -ci.upper);
    }

    #[test]
    fn diff_without_intervals_and_with_clipping() {
        let few = ratio_jackknife(&[(1.0, 4.0), (2.0, 4.0)], 0.95, None).unwrap();
        let many = ratio_jackknife(
            &[(1.0, 4.0), (2.0, 4.0), (3.0, 4.0), (1.5, 4.0)],
            0.95,
            None,
        )
        .unwrap();
        let empty = ratio_jackknife(&[], 0.95, None).unwrap();
        let d = jackknife_diff(&few, &many, 0.95, None).unwrap();
        assert!(d.diff.is_some() && d.ci.is_none());
        let d = jackknife_diff(&empty, &many, 0.95, None).unwrap();
        assert!(d.diff.is_none() && d.ci.is_none());
        // 넓은 구간은 -1~1로 잘린다(두 조건값이 같아 차이 0, 반폭 약 1.31).
        let wide_a = ratio_jackknife(&[(0.0, 1.0), (1.0, 1.0), (0.0, 1.0)], 0.95, None).unwrap();
        let wide_b = ratio_jackknife(&[(0.0, 1.0), (0.0, 1.0), (1.0, 1.0)], 0.95, None).unwrap();
        let d = jackknife_diff(&wide_a, &wide_b, 0.95, Some(Bounds::UNIT_DIFF)).unwrap();
        let ci = d.ci.unwrap();
        assert_eq!(d.diff, Some(0.0));
        assert_eq!((ci.lower, ci.upper), (-1.0, 1.0));
        assert!(ci.clipped && ci.half_width > 1.0 && ci.contains_zero());
        // 두 표준오차가 모두 0이면 반폭 0.
        let flat_a = ratio_jackknife(&[(1.0, 4.0); 3], 0.95, None).unwrap();
        let flat_b = ratio_jackknife(&[(1.0, 2.0); 4], 0.95, None).unwrap();
        let d = jackknife_diff(&flat_a, &flat_b, 0.95, None).unwrap();
        let ci = d.ci.unwrap();
        assert_eq!(d.diff, Some(0.25));
        assert_eq!(
            (ci.se, ci.half_width, ci.lower, ci.upper, ci.df, ci.t),
            (0.0, 0.0, 0.25, 0.25, None, None)
        );
        assert!(jackknife_diff(&flat_a, &flat_b, 0.0, None).is_err());
    }
}
