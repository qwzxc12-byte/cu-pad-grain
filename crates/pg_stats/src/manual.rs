//! 수동 비교 합격 판정.
//!
//! docs/SPEC.md "결정"의 '정확도 합격은 조건 사이의 차이를 제대로 보여 주는지로 판단한다'를 계산한다.
//! grain size 차이가 클 것으로 예상되는 두 조건에서, 이미지마다 같은 시험선에서 잰
//! `자동 평균 절편 길이 / 수동 평균 절편 길이`를 구한다. 두 조건의 평균 비 차이에 대한 90% Welch
//! 신뢰구간 전체가 ±0.10 안에 들면 합격이다. 두 조건에 똑같이 나타나는 치우침(예: 두 조건 모두 1.08)은
//! 허용하고 그 크기만 적는다.

use crate::accum::check_finite;
use crate::error::StatsError;
use crate::interval::{DiffInterval, mean_ci, welch_diff};

/// 합격 범위: 평균 비 차이의 신뢰구간 전체가 ±이 값 안에 들어야 한다(0.10 = 10%p).
pub const MANUAL_DIFF_LIMIT: f64 = 0.10;
/// 평균 비 차이에 쓰는 신뢰수준(90%).
pub const MANUAL_CONF: f64 = 0.90;
/// 조건 안에서 비의 변동계수가 이 값보다 크면 "크게 흩어짐"으로 표시한다(0.04 = 4%).
pub const MANUAL_CV_LIMIT: f64 = 0.04;
/// 판정에 필요한 조건당 가장 적은 이미지 수.
pub const MANUAL_MIN_IMAGES: usize = 2;
/// 조건마다 처음 세는 이미지 수.
pub const MANUAL_START_IMAGES: usize = 5;
/// 비가 크게 흩어질 때 늘려야 하는 이미지 수의 아래쪽(8~10장의 8).
pub const MANUAL_MORE_IMAGES_MIN: usize = 8;
/// 비가 크게 흩어질 때 늘려야 하는 이미지 수의 위쪽(8~10장의 10).
pub const MANUAL_MORE_IMAGES_MAX: usize = 10;

/// 합격 판정에 쓰는 문턱값. 기본값은 위 상수다.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ManualCriteria {
    /// 합격 범위(±). 기본 [`MANUAL_DIFF_LIMIT`].
    pub diff_limit: f64,
    /// 신뢰수준. 기본 [`MANUAL_CONF`].
    pub conf: f64,
    /// "크게 흩어짐"으로 보는 변동계수. 기본 [`MANUAL_CV_LIMIT`].
    pub cv_limit: f64,
}

impl Default for ManualCriteria {
    fn default() -> Self {
        ManualCriteria {
            diff_limit: MANUAL_DIFF_LIMIT,
            conf: MANUAL_CONF,
            cv_limit: MANUAL_CV_LIMIT,
        }
    }
}

/// 합격 판정 결과.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ManualVerdict {
    /// 합격: 평균 비 차이의 신뢰구간 전체가 합격 범위 안이다.
    Pass,
    /// 불합격: 신뢰구간의 한쪽 끝이라도 합격 범위 밖이다.
    Fail,
    /// 판정 불가: 어느 한 조건의 이미지가 2장 미만이다.
    Undetermined,
}

/// 한 조건의 자동/수동 비 요약.
#[derive(Debug, Clone, PartialEq)]
pub struct ManualGroup {
    /// 이미지 수.
    pub n: usize,
    /// 평균 비. 이미지가 없으면 `None`.
    pub mean_ratio: Option<f64>,
    /// 비의 표본 표준편차(분모 n-1). 이미지가 2장 미만이면 `None`.
    pub sd: Option<f64>,
    /// 비의 변동계수 `sd / 평균`(0.04 = 4%). 이미지가 2장 미만이면 `None`.
    pub cv: Option<f64>,
    /// 변동계수가 문턱(4%)보다 큰지. 이미지가 2장 미만이면 `None`.
    pub scattered: Option<bool>,
}

impl ManualGroup {
    /// 이미지를 8~10장으로 늘리라고 안내할지: 비가 크게 흩어졌고 이미지가 아직 8장보다 적을 때 `true`.
    pub fn needs_more_images(&self) -> bool {
        self.scattered == Some(true) && self.n < MANUAL_MORE_IMAGES_MIN
    }
}

/// 수동 비교 합격 판정 전체 결과.
#[derive(Debug, Clone, PartialEq)]
pub struct ManualCompare {
    /// 판정에 쓴 문턱값.
    pub criteria: ManualCriteria,
    /// 조건 A의 비 요약.
    pub a: ManualGroup,
    /// 조건 B의 비 요약.
    pub b: ManualGroup,
    /// 평균 비의 차 `A 평균 - B 평균`(0.08 = 8%p). 어느 한쪽에 이미지가 없으면 `None`.
    pub diff: Option<f64>,
    /// 그 차의 Welch 신뢰구간(기본 90%). 어느 한쪽의 이미지가 2장 미만이면 `None`.
    pub ci: Option<DiffInterval>,
    /// 합격 여부.
    pub verdict: ManualVerdict,
    /// 두 조건에 공통인 치우침의 크기 `(A 평균 + B 평균)/2 - 1`. 어느 한쪽에 이미지가 없으면 `None`.
    pub common_bias: Option<f64>,
}

fn check_ratios(ratios: &[f64], name: &'static str) -> Result<(), StatsError> {
    check_finite(ratios, name)?;
    match ratios.iter().find(|&&r| r <= 0.0) {
        Some(&value) => Err(StatsError::InvalidParam {
            name,
            value,
            expected: "자동/수동 비는 0보다 커야 합니다.",
        }),
        None => Ok(()),
    }
}

fn check_criteria(c: &ManualCriteria) -> Result<(), StatsError> {
    if !(c.diff_limit > 0.0 && c.diff_limit.is_finite()) {
        return Err(StatsError::InvalidParam {
            name: "diff_limit",
            value: c.diff_limit,
            expected: "합격 범위는 0보다 큰 유한한 수여야 합니다.",
        });
    }
    if !(c.cv_limit >= 0.0 && c.cv_limit.is_finite()) {
        return Err(StatsError::InvalidParam {
            name: "cv_limit",
            value: c.cv_limit,
            expected: "변동계수 문턱은 0 이상인 유한한 수여야 합니다.",
        });
    }
    Ok(())
}

fn summarize_group(ratios: &[f64], criteria: &ManualCriteria) -> Result<ManualGroup, StatsError> {
    let m = mean_ci(ratios, criteria.conf)?;
    let sd = m.ci.as_ref().map(|ci| ci.sd);
    // 비는 모두 양수이므로 평균도 양수다.
    let cv = match (sd, m.mean) {
        (Some(sd), Some(mean)) if mean > 0.0 => Some(sd / mean),
        _ => None,
    };
    Ok(ManualGroup {
        n: m.n,
        mean_ratio: m.mean,
        sd,
        cv,
        scattered: cv.map(|v| v > criteria.cv_limit),
    })
}

/// 수동 비교 합격 판정(기본 문턱값: ±0.10, 90%, 4%).
///
/// - 받는 값: 조건 A와 조건 B의 이미지별 비(자동 평균 절편 길이 / 수동 평균 절편 길이) 목록.
/// - 돌려주는 값: 조건별 평균 비·표준편차·변동계수·"4%보다 크게 흩어짐" 표시, 평균 비의 차(A - B),
///   그 차의 90% Welch 신뢰구간, 합격 여부, 두 조건에 공통인 치우침의 크기.
///   이미지가 조건당 2장 미만이면 `verdict`는 [`ManualVerdict::Undetermined`]다.
/// - 오류: 비에 NaN·무한대가 있으면 `NonFinite`, 0 이하인 비가 있으면 `InvalidParam`.
///
/// 합격은 `-0.10 <= 하한`이고 `상한 <= +0.10`일 때다(경계 포함).
pub fn manual_compare(ratios_a: &[f64], ratios_b: &[f64]) -> Result<ManualCompare, StatsError> {
    manual_compare_with(ratios_a, ratios_b, ManualCriteria::default())
}

/// 문턱값을 직접 주는 수동 비교 합격 판정. 나머지는 [`manual_compare`]와 같다.
///
/// - 오류: 문턱값이 범위를 벗어나면(`diff_limit <= 0`, `conf`가 0~1 밖, `cv_limit < 0`) `InvalidParam`.
pub fn manual_compare_with(
    ratios_a: &[f64],
    ratios_b: &[f64],
    criteria: ManualCriteria,
) -> Result<ManualCompare, StatsError> {
    check_criteria(&criteria)?;
    check_ratios(ratios_a, "ratios_a")?;
    check_ratios(ratios_b, "ratios_b")?;
    let a = summarize_group(ratios_a, &criteria)?;
    let b = summarize_group(ratios_b, &criteria)?;
    // welch_diff는 (비교 - 기준)을 내므로 B를 기준으로 두면 A - B가 된다.
    let w = welch_diff(ratios_b, ratios_a, criteria.conf)?;
    let common_bias = match (a.mean_ratio, b.mean_ratio) {
        (Some(ma), Some(mb)) => Some(0.5 * (ma + mb) - 1.0),
        _ => None,
    };
    let verdict = match &w.ci {
        Some(ci) if a.n >= MANUAL_MIN_IMAGES && b.n >= MANUAL_MIN_IMAGES => {
            if ci.lower >= -criteria.diff_limit && ci.upper <= criteria.diff_limit {
                ManualVerdict::Pass
            } else {
                ManualVerdict::Fail
            }
        }
        _ => ManualVerdict::Undetermined,
    };
    Ok(ManualCompare {
        criteria,
        a,
        b,
        diff: w.diff,
        ci: w.ci,
        verdict,
        common_bias,
    })
}

/// 이미지별 자동/수동 비를 만든다.
///
/// - 받는 값: 같은 이미지 순서로 나열한 자동 평균 절편 길이 `auto`와 수동 평균 절편 길이 `manual`.
/// - 돌려주는 값: 이미지별 `auto / manual`.
/// - 오류: 두 목록의 길이가 다르면 `LengthMismatch`, 값에 NaN·무한대가 있으면 `NonFinite`,
///   0 이하인 길이가 있으면 `InvalidPair`, 비가 f64를 넘으면 `Overflow`.
pub fn intercept_ratios(auto: &[f64], manual: &[f64]) -> Result<Vec<f64>, StatsError> {
    if auto.len() != manual.len() {
        return Err(StatsError::LengthMismatch {
            left: auto.len(),
            right: manual.len(),
        });
    }
    check_finite(auto, "auto")?;
    check_finite(manual, "manual")?;
    let mut out = Vec::with_capacity(auto.len());
    for (index, (&a, &m)) in auto.iter().zip(manual).enumerate() {
        if a <= 0.0 || m <= 0.0 {
            return Err(StatsError::InvalidPair {
                index,
                reason: "평균 절편 길이는 0보다 커야 합니다.",
            });
        }
        let r = a / m;
        if !r.is_finite() || r <= 0.0 {
            return Err(StatsError::Overflow {
                what: "자동/수동 비",
            });
        }
        out.push(r);
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::student::t_critical;

    fn rel(got: f64, want: f64) -> f64 {
        if got == want {
            0.0
        } else {
            ((got - want) / want).abs()
        }
    }

    #[test]
    fn default_criteria_use_named_constants() {
        let c = ManualCriteria::default();
        assert_eq!((c.diff_limit, c.conf, c.cv_limit), (0.10, 0.90, 0.04));
        assert_eq!(
            (
                MANUAL_MIN_IMAGES,
                MANUAL_START_IMAGES,
                MANUAL_MORE_IMAGES_MIN,
                MANUAL_MORE_IMAGES_MAX
            ),
            (2, 5, 8, 10)
        );
    }

    #[test]
    fn spec_example_passes_with_common_bias() {
        // 계획서의 예: 평균 비 1.12와 1.04, 차이 8%p. 흩어짐이 작으면 구간 전체가 ±0.10 안이다.
        let a = [1.12, 1.125, 1.115, 1.12, 1.12];
        let b = [1.04, 1.045, 1.035, 1.04, 1.04];
        let r = manual_compare(&a, &b).unwrap();
        assert!(rel(r.a.mean_ratio.unwrap(), 1.12) < 1e-15);
        assert!(rel(r.b.mean_ratio.unwrap(), 1.04) < 1e-15);
        assert!((r.diff.unwrap() - 0.08).abs() < 1e-15);
        assert!((r.common_bias.unwrap() - 0.08).abs() < 1e-15);
        let ci = r.ci.clone().unwrap();
        assert!(ci.lower > 0.07 && ci.upper < 0.09);
        assert_eq!(r.verdict, ManualVerdict::Pass);
        assert_eq!((r.a.scattered, r.b.scattered), (Some(false), Some(false)));
        assert!(!r.a.needs_more_images() && !r.b.needs_more_images());
        // 신뢰구간은 90% Welch 구간이다.
        let t = t_critical(0.90, ci.df.unwrap()).unwrap();
        assert!(rel(ci.half_width, t * ci.se) < 1e-14);
    }

    #[test]
    fn fails_when_interval_leaves_the_band() {
        // 차이는 0.08이지만 흩어짐이 커서 상한이 0.10을 넘는다.
        let a = [1.12, 1.20, 1.04, 1.16, 1.08];
        let b = [1.04, 1.10, 0.98, 1.07, 1.01];
        let r = manual_compare(&a, &b).unwrap();
        assert!((r.diff.unwrap() - 0.08).abs() < 1e-14);
        assert!(r.ci.as_ref().unwrap().upper > 0.10);
        assert_eq!(r.verdict, ManualVerdict::Fail);
        // 차이 자체가 범위 밖이면 흩어짐이 없어도 불합격.
        let r = manual_compare(&[1.2, 1.2, 1.2], &[1.0, 1.0, 1.0]).unwrap();
        assert_eq!(r.verdict, ManualVerdict::Fail);
        // 부호가 반대여도 같다.
        let r = manual_compare(&[1.0, 1.0, 1.0], &[1.2, 1.2, 1.2]).unwrap();
        assert!((r.diff.unwrap() + 0.2).abs() < 1e-15);
        assert_eq!(r.verdict, ManualVerdict::Fail);
    }

    #[test]
    fn zero_variance_uses_the_point_difference() {
        let r = manual_compare(&[1.05, 1.05], &[1.0, 1.0, 1.0]).unwrap();
        let ci = r.ci.clone().unwrap();
        assert_eq!((ci.half_width, ci.df), (0.0, None));
        assert_eq!(r.verdict, ManualVerdict::Pass);
        assert_eq!((r.a.cv, r.a.scattered), (Some(0.0), Some(false)));
        // 경계 포함: 차이가 정확히 합격 범위와 같으면 합격이다.
        let c = ManualCriteria {
            diff_limit: 0.25,
            ..ManualCriteria::default()
        };
        let r = manual_compare_with(&[1.25, 1.25], &[1.0, 1.0], c).unwrap();
        assert_eq!(r.diff, Some(0.25));
        assert_eq!(r.verdict, ManualVerdict::Pass);
        let c = ManualCriteria {
            diff_limit: 0.2499,
            ..ManualCriteria::default()
        };
        assert_eq!(
            manual_compare_with(&[1.25, 1.25], &[1.0, 1.0], c)
                .unwrap()
                .verdict,
            ManualVerdict::Fail
        );
    }

    #[test]
    fn undetermined_with_fewer_than_two_images() {
        let r = manual_compare(&[1.02], &[1.0, 1.01, 0.99]).unwrap();
        assert_eq!(r.verdict, ManualVerdict::Undetermined);
        assert!(r.ci.is_none());
        assert!((r.diff.unwrap() - 0.02).abs() < 1e-15);
        assert_eq!(
            (r.a.n, r.a.sd, r.a.cv, r.a.scattered),
            (1, None, None, None)
        );
        assert!(r.common_bias.is_some());
        let r = manual_compare(&[], &[1.0, 1.01]).unwrap();
        assert_eq!(r.verdict, ManualVerdict::Undetermined);
        assert_eq!((r.diff, r.common_bias, r.a.mean_ratio), (None, None, None));
        let r = manual_compare(&[], &[]).unwrap();
        assert_eq!(r.verdict, ManualVerdict::Undetermined);
    }

    #[test]
    fn scatter_flag_and_more_images_hint() {
        // 평균 1.0, sd = 0.05 → 변동계수 5% > 4%
        let scattered = [0.95, 1.05, 0.95, 1.05, 1.0];
        let tight = [1.0, 1.01, 0.99, 1.0, 1.0];
        let r = manual_compare(&scattered, &tight).unwrap();
        assert!(r.a.cv.unwrap() > 0.04 && r.a.cv.unwrap() < 0.06);
        assert_eq!(r.a.scattered, Some(true));
        assert!(r.a.needs_more_images());
        assert_eq!(r.b.scattered, Some(false));
        assert!(!r.b.needs_more_images());
        // 이미 8장 이상이면 더 늘리라고 하지 않는다.
        let many = [0.95, 1.05, 0.95, 1.05, 0.95, 1.05, 0.95, 1.05];
        let r = manual_compare(&many, &tight).unwrap();
        assert_eq!(r.a.scattered, Some(true));
        assert!(!r.a.needs_more_images());
    }

    #[test]
    fn swapping_conditions_flips_the_difference_only() {
        let a = [1.10, 1.07, 1.13, 1.09, 1.11];
        let b = [1.03, 1.06, 1.01, 1.05, 1.02, 1.04];
        let ab = manual_compare(&a, &b).unwrap();
        let ba = manual_compare(&b, &a).unwrap();
        assert_eq!(ab.diff.unwrap(), -ba.diff.unwrap());
        assert_eq!(ab.verdict, ba.verdict);
        assert_eq!(ab.common_bias, ba.common_bias);
        assert_eq!(ab.a, ba.b);
        let (x, y) = (ab.ci.unwrap(), ba.ci.unwrap());
        assert_eq!((x.lower, x.upper), (-y.upper, -y.lower));
    }

    #[test]
    fn rejects_bad_input() {
        assert_eq!(
            manual_compare(&[1.0, f64::NAN], &[1.0, 1.0]),
            Err(StatsError::NonFinite {
                what: "ratios_a",
                index: 1
            })
        );
        assert!(matches!(
            manual_compare(&[1.0, 1.0], &[1.0, 0.0]),
            Err(StatsError::InvalidParam {
                name: "ratios_b",
                ..
            })
        ));
        assert!(matches!(
            manual_compare(&[-1.0, 1.0], &[1.0, 1.0]),
            Err(StatsError::InvalidParam {
                name: "ratios_a",
                ..
            })
        ));
        for bad in [
            ManualCriteria {
                diff_limit: 0.0,
                ..ManualCriteria::default()
            },
            ManualCriteria {
                diff_limit: f64::NAN,
                ..ManualCriteria::default()
            },
            ManualCriteria {
                conf: 1.0,
                ..ManualCriteria::default()
            },
            ManualCriteria {
                cv_limit: -0.01,
                ..ManualCriteria::default()
            },
        ] {
            assert!(
                manual_compare_with(&[1.0, 1.0], &[1.0, 1.0], bad).is_err(),
                "{bad:?}"
            );
        }
    }

    #[test]
    fn ratios_from_lengths() {
        let r = intercept_ratios(&[110.0, 96.0, 204.0], &[100.0, 100.0, 200.0]).unwrap();
        assert_eq!(r, vec![1.1, 0.96, 1.02]);
        assert_eq!(
            intercept_ratios(&[1.0, 2.0], &[1.0]),
            Err(StatsError::LengthMismatch { left: 2, right: 1 })
        );
        assert!(matches!(
            intercept_ratios(&[1.0, 2.0], &[1.0, 0.0]),
            Err(StatsError::InvalidPair { index: 1, .. })
        ));
        assert!(matches!(
            intercept_ratios(&[0.0], &[1.0]),
            Err(StatsError::InvalidPair { index: 0, .. })
        ));
        assert!(matches!(
            intercept_ratios(&[f64::NAN], &[1.0]),
            Err(StatsError::NonFinite { what: "auto", .. })
        ));
        assert!(matches!(
            intercept_ratios(&[1.0], &[f64::INFINITY]),
            Err(StatsError::NonFinite { what: "manual", .. })
        ));
        assert!(matches!(
            intercept_ratios(&[1e300], &[1e-300]),
            Err(StatsError::Overflow { .. })
        ));
        assert!(intercept_ratios(&[], &[]).unwrap().is_empty());
    }
}
