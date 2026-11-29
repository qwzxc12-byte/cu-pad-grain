//! 조건 평균의 t 신뢰구간과 두 조건의 차이에 대한 Welch 신뢰구간.
//!
//! 관측 단위는 die다. 이미지 한 장의 값(예: 평균 절편 길이)을 독립된 die 하나의 값으로 보고,
//! die마다 같은 무게를 주어 조건 평균을 낸다(docs/SPEC.md "결정": 조건 사이의 차이는 신뢰구간으로
//! 보여 준다 / 한 조건의 이미지는 die마다 한 장씩 찍는다).

use crate::accum::{check_conf, check_finite, max_abs, scale_exp, scaled_moments, unscale};
use crate::error::StatsError;
use crate::student::t_critical;

/// 조건 평균과 기준 대비 차이에 쓰는 기본 신뢰수준(95%).
pub const DEFAULT_CONF: f64 = 0.95;

/// 조건 평균의 상대 정확도(신뢰구간 반폭 / 평균)가 이 값을 넘으면 die를 더 넣으라고 알린다(10%).
pub const REL_PRECISION_LIMIT: f64 = 0.10;

/// 평균의 신뢰구간을 내는 데 필요한 가장 적은 값의 수.
pub const MEAN_CI_MIN_N: usize = 2;

/// 조건 평균과 그 신뢰구간.
#[derive(Debug, Clone, PartialEq)]
pub struct MeanCi {
    /// 값의 수(die 수).
    pub n: usize,
    /// 신뢰수준(0.95 = 95%).
    pub conf: f64,
    /// 평균. 값이 없으면(`n == 0`) `None`.
    pub mean: Option<f64>,
    /// 표준편차와 신뢰구간. 값이 2개 미만이면 `None`.
    pub ci: Option<MeanInterval>,
}

/// 평균의 t 신뢰구간(값이 2개 이상일 때).
#[derive(Debug, Clone, PartialEq)]
pub struct MeanInterval {
    /// 표본 표준편차(분모 n-1).
    pub sd: f64,
    /// 평균의 표준오차 `sd / √n`.
    pub se: f64,
    /// 자유도 `n - 1`.
    pub df: f64,
    /// 양쪽 신뢰구간의 t 임계값(자유도 `n - 1`).
    pub t: f64,
    /// 신뢰구간 반폭 `t · se`.
    pub half_width: f64,
    /// 신뢰구간 하한 `평균 - 반폭`.
    pub lower: f64,
    /// 신뢰구간 상한 `평균 + 반폭`.
    pub upper: f64,
    /// 상대 정확도 `반폭 / |평균|`(0.10 = 10%). 평균이 0이면 `None`.
    pub rel_precision: Option<f64>,
}

impl MeanInterval {
    /// 상대 정확도가 `limit`(보통 [`REL_PRECISION_LIMIT`])을 넘는지. 평균이 0이라 상대 정확도가
    /// 없으면 `None`.
    pub fn exceeds_rel_precision(&self, limit: f64) -> Option<bool> {
        self.rel_precision.map(|r| r > limit)
    }
}

/// 두 추정값의 차이에 대한 신뢰구간. 평균 차이(Welch)와 잭나이프 추정값의 차이에 함께 쓴다.
#[derive(Debug, Clone, PartialEq)]
pub struct DiffInterval {
    /// 차이의 표준오차 `√(se₁² + se₂²)`.
    pub se: f64,
    /// Welch-Satterthwaite 자유도. 두 표준오차가 모두 0이면 정할 수 없어서 `None`.
    pub df: Option<f64>,
    /// 양쪽 신뢰구간의 t 임계값. 두 표준오차가 모두 0이면 `None`.
    pub t: Option<f64>,
    /// 신뢰구간 반폭 `t · se`(범위로 자르기 전 값). 두 표준오차가 모두 0이면 0.
    pub half_width: f64,
    /// 신뢰구간 하한.
    pub lower: f64,
    /// 신뢰구간 상한.
    pub upper: f64,
    /// 하한이나 상한을 주어진 범위로 잘랐으면 `true`.
    pub clipped: bool,
}

impl DiffInterval {
    /// 신뢰구간이 0을 포함하는지(하한 <= 0 <= 상한).
    pub fn contains_zero(&self) -> bool {
        self.lower <= 0.0 && self.upper >= 0.0
    }
}

/// 기준 조건 대비 차이와 그 Welch 신뢰구간.
#[derive(Debug, Clone, PartialEq)]
pub struct WelchDiff {
    /// 신뢰수준(0.95 = 95%).
    pub conf: f64,
    /// 기준 조건의 값의 수.
    pub n_ref: usize,
    /// 비교 조건의 값의 수.
    pub n_cond: usize,
    /// 기준 조건의 평균. 값이 없으면 `None`.
    pub mean_ref: Option<f64>,
    /// 비교 조건의 평균. 값이 없으면 `None`.
    pub mean_cond: Option<f64>,
    /// 차이 `비교 조건 평균 - 기준 평균`. 어느 한쪽에 값이 없으면 `None`.
    pub diff: Option<f64>,
    /// 기준 대비 변화율 `차이 / 기준 평균`(0.12 = +12%, 참고용). 기준 평균이 0이면 `None`.
    pub rel_change: Option<f64>,
    /// 차이의 신뢰구간. 어느 한쪽의 값이 2개 미만이면 `None`.
    pub ci: Option<DiffInterval>,
}

/// Welch 방식으로 합친 표준오차와 임계값.
pub(crate) struct WelchParts {
    pub(crate) se: f64,
    pub(crate) df: Option<f64>,
    pub(crate) t: Option<f64>,
    pub(crate) half_width: f64,
}

/// 두 표준오차(`se1`, `se2`)와 각각의 자유도로 차이의 표준오차·Welch-Satterthwaite 자유도·임계값·반폭을
/// 낸다. 두 표준오차가 모두 0이면 자유도와 임계값은 없고 반폭은 0이다.
///
/// 자유도는 `(se₁² + se₂²)² / (se₁⁴/df₁ + se₂⁴/df₂)`이고, 큰 쪽 표준오차로 나눈 비로 계산해
/// 넘침·밑넘침이 없다.
pub(crate) fn combine_welch(
    se1: f64,
    df1: f64,
    se2: f64,
    df2: f64,
    conf: f64,
) -> Result<WelchParts, StatsError> {
    let m = se1.max(se2);
    if m == 0.0 {
        return Ok(WelchParts {
            se: 0.0,
            df: None,
            t: None,
            half_width: 0.0,
        });
    }
    let r1 = se1 / m;
    let r2 = se2 / m;
    let q1 = r1 * r1;
    let q2 = r2 * r2;
    let s = q1 + q2;
    let se = m * s.sqrt();
    let df = s * s / (q1 * q1 / df1 + q2 * q2 / df2);
    let t = t_critical(conf, df)?;
    Ok(WelchParts {
        se,
        df: Some(df),
        t: Some(t),
        half_width: t * se,
    })
}

/// 조건 평균과 t 신뢰구간.
///
/// - 받는 값: die별 값 `values`(이미지 한 장의 평균 절편 길이처럼 die마다 하나), 신뢰수준
///   `conf`(0과 1 사이, 95%는 0.95).
/// - 돌려주는 값: 값의 수, 평균, 표준편차(분모 n-1), 표준오차, t 임계값(자유도 n-1), 반폭, 하한,
///   상한, 상대 정확도(반폭/|평균|). 값이 없으면 평균도 `None`, 값이 1개면 평균만 있고
///   신뢰구간은 `None`이다.
/// - 오류: 값에 NaN·무한대가 있으면 `NonFinite`, `conf`가 범위 밖이면 `InvalidParam`,
///   결과(예: 상한)가 f64 범위를 넘으면 `Overflow`.
///
/// 값의 순서를 바꿔도 결과는 비트까지 같다. 값이 모두 같으면 표준편차와 반폭은 정확히 0이다.
pub fn mean_ci(values: &[f64], conf: f64) -> Result<MeanCi, StatsError> {
    check_conf(conf)?;
    check_finite(values, "values")?;
    let n = values.len();
    let k = scale_exp(max_abs(values));
    let Some((m, ss)) = scaled_moments(values, k) else {
        return Ok(MeanCi {
            n,
            conf,
            mean: None,
            ci: None,
        });
    };
    let mean = unscale(m, k, "평균")?;
    if n < MEAN_CI_MIN_N {
        return Ok(MeanCi {
            n,
            conf,
            mean: Some(mean),
            ci: None,
        });
    }
    let nf = n as f64;
    let df = nf - 1.0;
    let sd = (ss / df).sqrt();
    let se = sd / nf.sqrt();
    let t = t_critical(conf, df)?;
    let hw = t * se;
    let rel_precision = if m != 0.0 {
        Some(hw / m.abs()).filter(|r| r.is_finite())
    } else {
        None
    };
    let ci = MeanInterval {
        sd: unscale(sd, k, "표준편차")?,
        se: unscale(se, k, "표준오차")?,
        df,
        t,
        half_width: unscale(hw, k, "신뢰구간 반폭")?,
        lower: unscale(m - hw, k, "신뢰구간 하한")?,
        upper: unscale(m + hw, k, "신뢰구간 상한")?,
        rel_precision,
    };
    Ok(MeanCi {
        n,
        conf,
        mean: Some(mean),
        ci: Some(ci),
    })
}

/// 기준 조건 대비 평균 차이와 Welch 신뢰구간.
///
/// - 받는 값: 기준 조건의 die별 값 `reference`, 비교 조건의 die별 값 `condition`, 신뢰수준 `conf`.
/// - 돌려주는 값: 차이(`condition` 평균 - `reference` 평균), 차이의 표준오차, Welch-Satterthwaite
///   자유도, 하한, 상한, 기준 대비 변화율(참고용). 어느 한쪽의 값이 2개 미만이면 신뢰구간은 `None`,
///   값이 없는 쪽이 있으면 차이도 `None`이다. 두 쪽의 분산이 모두 0이면 반폭은 0이고 자유도와
///   임계값은 `None`이다.
/// - 오류: 값에 NaN·무한대가 있으면 `NonFinite`, `conf`가 범위 밖이면 `InvalidParam`,
///   결과가 f64 범위를 넘으면 `Overflow`.
///
/// 두 조건의 분산이 같다고 가정하지 않는다. 각 조건 안에서 값의 순서를 바꿔도 결과는 같다.
pub fn welch_diff(
    reference: &[f64],
    condition: &[f64],
    conf: f64,
) -> Result<WelchDiff, StatsError> {
    check_conf(conf)?;
    check_finite(reference, "reference")?;
    check_finite(condition, "condition")?;
    let n_ref = reference.len();
    let n_cond = condition.len();
    // 두 조건에 같은 배율을 써야 차이를 그대로 뺄 수 있다.
    let k = scale_exp(max_abs(reference).max(max_abs(condition)));
    let m_ref = scaled_moments(reference, k);
    let m_cond = scaled_moments(condition, k);
    let mean_ref = m_ref.map(|(m, _)| unscale(m, k, "기준 평균")).transpose()?;
    let mean_cond = m_cond
        .map(|(m, _)| unscale(m, k, "조건 평균"))
        .transpose()?;
    let mut out = WelchDiff {
        conf,
        n_ref,
        n_cond,
        mean_ref,
        mean_cond,
        diff: None,
        rel_change: None,
        ci: None,
    };
    let (Some((a_mean, a_ss)), Some((b_mean, b_ss))) = (m_ref, m_cond) else {
        return Ok(out);
    };
    let d = b_mean - a_mean;
    out.diff = Some(unscale(d, k, "평균 차이")?);
    out.rel_change = if a_mean != 0.0 {
        Some(d / a_mean).filter(|r| r.is_finite())
    } else {
        None
    };
    if n_ref < MEAN_CI_MIN_N || n_cond < MEAN_CI_MIN_N {
        return Ok(out);
    }
    let (na, nb) = (n_ref as f64, n_cond as f64);
    let se_a = (a_ss / (na - 1.0) / na).sqrt();
    let se_b = (b_ss / (nb - 1.0) / nb).sqrt();
    let parts = combine_welch(se_a, na - 1.0, se_b, nb - 1.0, conf)?;
    out.ci = Some(DiffInterval {
        se: unscale(parts.se, k, "차이의 표준오차")?,
        df: parts.df,
        t: parts.t,
        half_width: unscale(parts.half_width, k, "신뢰구간 반폭")?,
        lower: unscale(d - parts.half_width, k, "신뢰구간 하한")?,
        upper: unscale(d + parts.half_width, k, "신뢰구간 상한")?,
        clipped: false,
    });
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rel(got: f64, want: f64) -> f64 {
        if got == want {
            0.0
        } else {
            ((got - want) / want).abs()
        }
    }

    #[test]
    fn mean_ci_hand_computed() {
        // 2, 4, 4, 4, 5, 5, 7, 9: 평균 5, 편차 제곱합 32, sd = √(32/7)
        let r = mean_ci(&[2.0, 4.0, 4.0, 4.0, 5.0, 5.0, 7.0, 9.0], 0.95).unwrap();
        assert_eq!(r.n, 8);
        assert_eq!(r.mean, Some(5.0));
        let ci = r.ci.unwrap();
        let sd = (32.0_f64 / 7.0).sqrt();
        assert!(rel(ci.sd, sd) < 1e-15);
        assert!(rel(ci.se, sd / 8.0_f64.sqrt()) < 1e-15);
        assert_eq!(ci.df, 7.0);
        // t(0.975, 7) = 2.364624251592785
        assert!(rel(ci.t, 2.364_624_251_592_785) < 1e-13);
        assert!(rel(ci.half_width, ci.t * ci.se) < 1e-15);
        assert!(rel(ci.lower, 5.0 - ci.half_width) < 1e-15);
        assert!(rel(ci.upper, 5.0 + ci.half_width) < 1e-15);
        assert!(rel(ci.rel_precision.unwrap(), ci.half_width / 5.0) < 1e-15);
        assert_eq!(ci.exceeds_rel_precision(REL_PRECISION_LIMIT), Some(true));
    }

    #[test]
    fn mean_ci_small_n() {
        let empty = mean_ci(&[], 0.95).unwrap();
        assert_eq!((empty.n, empty.mean, empty.ci.is_none()), (0, None, true));
        let one = mean_ci(&[123.5], 0.95).unwrap();
        assert_eq!((one.n, one.mean, one.ci.is_none()), (1, Some(123.5), true));
        // n = 2: 자유도 1, t = 12.706…, 평균 15, sd = √50
        let two = mean_ci(&[10.0, 20.0], 0.95).unwrap();
        let ci = two.ci.unwrap();
        assert_eq!(two.mean, Some(15.0));
        assert!(rel(ci.sd, 50.0_f64.sqrt()) < 1e-15);
        assert!(rel(ci.se, 5.0) < 1e-15);
        assert!(rel(ci.t, 12.706_204_736_174_698) < 1e-13);
        assert!(rel(ci.half_width, 5.0 * 12.706_204_736_174_698) < 1e-13);
    }

    #[test]
    fn mean_ci_equal_values_have_zero_width() {
        for &v in &[0.1, -7.25, 1e-300, 3e300, 0.0] {
            let r = mean_ci(&[v; 6], 0.95).unwrap();
            assert_eq!(r.mean, Some(v));
            let ci = r.ci.unwrap();
            assert_eq!((ci.sd, ci.se, ci.half_width), (0.0, 0.0, 0.0));
            assert_eq!((ci.lower, ci.upper), (v, v));
            assert_eq!(ci.rel_precision, if v == 0.0 { None } else { Some(0.0) });
        }
    }

    #[test]
    fn mean_ci_scales_exactly_by_powers_of_two() {
        let base = [101.5, 98.25, 110.0, 95.75, 104.5];
        let a = mean_ci(&base, 0.95).unwrap();
        // 결과가 모두 정규 수 범위에 남는 배율만 쓴다(비정규 수가 되면 가수를 잃는다).
        for &shift in &[-1000_i32, -900, -3, 40, 990] {
            let scaled: Vec<f64> = base
                .iter()
                .map(|&v| crate::accum::scalbn(v, shift))
                .collect();
            let b = mean_ci(&scaled, 0.95).unwrap();
            let (ca, cb) = (a.ci.clone().unwrap(), b.ci.unwrap());
            let s = |v: f64| crate::accum::scalbn(v, shift);
            assert_eq!(b.mean, Some(s(a.mean.unwrap())), "shift={shift}");
            assert_eq!(cb.sd, s(ca.sd), "shift={shift}");
            assert_eq!(cb.half_width, s(ca.half_width), "shift={shift}");
            assert_eq!(cb.lower, s(ca.lower), "shift={shift}");
            assert_eq!(cb.upper, s(ca.upper), "shift={shift}");
            assert_eq!(cb.rel_precision, ca.rel_precision, "shift={shift}");
        }
    }

    #[test]
    fn mean_ci_is_order_independent() {
        let a = [412.5, 398.1, 455.9, 430.0, 401.3, 388.8, 441.2];
        let mut b = a;
        b.reverse();
        let c = [430.0, 388.8, 412.5, 441.2, 398.1, 455.9, 401.3];
        let ra = mean_ci(&a, 0.95).unwrap();
        assert_eq!(ra, mean_ci(&b, 0.95).unwrap());
        assert_eq!(ra, mean_ci(&c, 0.95).unwrap());
    }

    #[test]
    fn mean_ci_rejects_bad_input() {
        assert_eq!(
            mean_ci(&[1.0, f64::INFINITY], 0.95),
            Err(StatsError::NonFinite {
                what: "values",
                index: 1
            })
        );
        assert!(matches!(
            mean_ci(&[f64::NAN], 0.95),
            Err(StatsError::NonFinite { index: 0, .. })
        ));
        for bad in [0.0, 1.0, -1.0, 95.0, f64::NAN] {
            assert!(
                matches!(
                    mean_ci(&[1.0, 2.0], bad),
                    Err(StatsError::InvalidParam { .. })
                ),
                "conf={bad}"
            );
        }
        // 상한이 f64 범위를 넘으면 넘침 오류.
        assert!(matches!(
            mean_ci(&[f64::MAX, -f64::MAX], 0.95),
            Err(StatsError::Overflow { .. })
        ));
    }

    #[test]
    fn mean_ci_wider_confidence_is_wider() {
        let v = [5.1, 4.9, 5.6, 5.0, 4.7];
        let w90 = mean_ci(&v, 0.90).unwrap().ci.unwrap().half_width;
        let w95 = mean_ci(&v, 0.95).unwrap().ci.unwrap().half_width;
        let w99 = mean_ci(&v, 0.99).unwrap().ci.unwrap().half_width;
        assert!(w90 < w95 && w95 < w99);
    }

    #[test]
    fn welch_hand_computed() {
        // 기준: 1, 2, 3 (평균 2, 분산 1) / 조건: 4, 6, 8, 10 (평균 7, 분산 20/3)
        let r = welch_diff(&[1.0, 2.0, 3.0], &[4.0, 6.0, 8.0, 10.0], 0.95).unwrap();
        assert_eq!((r.n_ref, r.n_cond), (3, 4));
        assert_eq!(
            (r.mean_ref, r.mean_cond, r.diff),
            (Some(2.0), Some(7.0), Some(5.0))
        );
        assert_eq!(r.rel_change, Some(2.5));
        let ci = r.ci.unwrap();
        let v1: f64 = 1.0 / 3.0;
        let v2: f64 = (20.0 / 3.0) / 4.0;
        let se = (v1 + v2).sqrt();
        let df = (v1 + v2) * (v1 + v2) / (v1 * v1 / 2.0 + v2 * v2 / 3.0);
        assert!(rel(ci.se, se) < 1e-15);
        assert!(rel(ci.df.unwrap(), df) < 1e-14);
        let t = t_critical(0.95, df).unwrap();
        assert!(rel(ci.t.unwrap(), t) < 1e-13);
        assert!(rel(ci.half_width, t * se) < 1e-13);
        assert!(rel(ci.lower, 5.0 - t * se) < 1e-13);
        assert!(rel(ci.upper, 5.0 + t * se) < 1e-13);
        assert!(!ci.clipped);
        assert!(!ci.contains_zero());
    }

    #[test]
    fn welch_missing_data_and_small_n() {
        let none = welch_diff(&[], &[1.0, 2.0], 0.95).unwrap();
        assert_eq!(
            (none.mean_ref, none.mean_cond, none.diff),
            (None, Some(1.5), None)
        );
        assert!(none.ci.is_none() && none.rel_change.is_none());
        // 한쪽이 1개: 차이는 있지만 신뢰구간은 없다.
        let one = welch_diff(&[10.0], &[12.0, 13.0, 14.0], 0.95).unwrap();
        assert_eq!(one.diff, Some(3.0));
        assert_eq!(one.rel_change, Some(0.3));
        assert!(one.ci.is_none());
        let other = welch_diff(&[12.0, 13.0, 14.0], &[10.0], 0.95).unwrap();
        assert_eq!(other.diff, Some(-3.0));
        assert!(other.ci.is_none());
        let both_empty = welch_diff(&[], &[], 0.95).unwrap();
        assert_eq!(
            (both_empty.n_ref, both_empty.n_cond, both_empty.diff),
            (0, 0, None)
        );
    }

    #[test]
    fn welch_zero_variance() {
        // 두 쪽 분산이 모두 0: 반폭 0, 자유도·임계값 없음.
        let r = welch_diff(&[5.0, 5.0, 5.0], &[7.0, 7.0], 0.95).unwrap();
        let ci = r.ci.unwrap();
        assert_eq!(r.diff, Some(2.0));
        assert_eq!(
            (ci.se, ci.half_width, ci.lower, ci.upper),
            (0.0, 0.0, 2.0, 2.0)
        );
        assert_eq!((ci.df, ci.t), (None, None));
        // 한쪽만 0: 자유도는 분산이 있는 쪽의 n - 1.
        let r = welch_diff(&[5.0, 5.0, 5.0], &[6.0, 7.0, 8.0, 9.0], 0.95).unwrap();
        let ci = r.ci.unwrap();
        assert!(rel(ci.df.unwrap(), 3.0) < 1e-15);
        // 차이가 0이면 구간이 0을 포함한다.
        let same = welch_diff(&[1.0, 2.0, 3.0], &[3.0, 1.0, 2.0], 0.95).unwrap();
        assert_eq!(same.diff, Some(0.0));
        assert!(same.ci.unwrap().contains_zero());
    }

    #[test]
    fn welch_swapping_groups_flips_sign() {
        let a = [101.0, 96.5, 110.25, 99.0, 104.0];
        let b = [120.5, 131.0, 118.0, 125.75];
        let ab = welch_diff(&a, &b, 0.95).unwrap();
        let ba = welch_diff(&b, &a, 0.95).unwrap();
        assert_eq!(ab.diff.unwrap(), -ba.diff.unwrap());
        let (x, y) = (ab.ci.unwrap(), ba.ci.unwrap());
        assert_eq!(x.se, y.se);
        assert_eq!(x.df, y.df);
        assert_eq!(x.lower, -y.upper);
        assert_eq!(x.upper, -y.lower);
    }

    #[test]
    fn welch_extreme_magnitudes() {
        let a = [1e300, 2e300, 3e300];
        let b = [2e300, 4e300, 6e300];
        let big = welch_diff(&a, &b, 0.95).unwrap();
        let small = welch_diff(&[1e-300, 2e-300, 3e-300], &[2e-300, 4e-300, 6e-300], 0.95).unwrap();
        let unit = welch_diff(&[1.0, 2.0, 3.0], &[2.0, 4.0, 6.0], 0.95).unwrap();
        let (cb, cs, cu) = (big.ci.unwrap(), small.ci.unwrap(), unit.ci.unwrap());
        assert!(rel(big.diff.unwrap(), 2e300) < 1e-15);
        assert!(rel(small.diff.unwrap(), 2e-300) < 1e-15);
        assert!(rel(cb.se / 1e300, cu.se) < 1e-14);
        assert!(rel(cs.se / 1e-300, cu.se) < 1e-14);
        assert!(rel(cb.df.unwrap(), cu.df.unwrap()) < 1e-14);
        assert!(rel(cs.df.unwrap(), cu.df.unwrap()) < 1e-14);
        assert!(rel(cs.lower / 1e-300, cu.lower) < 1e-13);
        assert!(rel(cb.upper / 1e300, cu.upper) < 1e-13);
    }

    #[test]
    fn welch_rejects_bad_input() {
        assert_eq!(
            welch_diff(&[1.0, f64::NAN], &[1.0], 0.95),
            Err(StatsError::NonFinite {
                what: "reference",
                index: 1
            })
        );
        assert_eq!(
            welch_diff(&[1.0], &[f64::NEG_INFINITY], 0.95),
            Err(StatsError::NonFinite {
                what: "condition",
                index: 0
            })
        );
        assert!(welch_diff(&[1.0, 2.0], &[1.0, 3.0], 1.0).is_err());
    }
}
