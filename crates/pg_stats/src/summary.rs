//! 분포 요약: 백분위, 중앙값, 평균, 표준편차.
//!
//! # 백분위 규칙
//! 선형 보간을 쓴다(Hyndman·Fan 7형, numpy.percentile의 기본 `method="linear"`와 같다).
//! 크기순으로 정렬한 값 `x[0..n]`에서 `p` 백분위(0~100)는
//! `h = (n - 1) · p / 100`, `i = ⌊h⌋`, `g = h - i`일 때 `x[i] + g · (x[i+1] - x[i])`다.
//! `g >= 0.5`이면 같은 값을 `x[i+1] - (x[i+1] - x[i]) · (1 - g)`로 계산한다(numpy와 같은 꼴).
//! 값이 1개면 모든 백분위가 그 값이고, 중앙값은 50 백분위다.

use crate::accum::{check_finite, max_abs, scale_exp, scaled_moments, sorted_copy, unscale};
use crate::error::StatsError;

/// 크기순으로 정렬해 둔 표본. 백분위를 여러 번 구할 때 정렬을 한 번만 하려고 쓴다.
#[derive(Debug, Clone, PartialEq)]
pub struct SortedSample {
    values: Vec<f64>,
}

impl SortedSample {
    /// 값을 복사해 크기순으로 정렬한다.
    ///
    /// - 받는 값: 유한한 값의 목록(비어 있어도 된다).
    /// - 오류: NaN·무한대가 있으면 `NonFinite`.
    pub fn new(values: &[f64]) -> Result<Self, StatsError> {
        check_finite(values, "values")?;
        Ok(SortedSample {
            values: sorted_copy(values),
        })
    }

    /// 값의 수.
    pub fn len(&self) -> usize {
        self.values.len()
    }

    /// 값이 하나도 없는지.
    pub fn is_empty(&self) -> bool {
        self.values.is_empty()
    }

    /// 크기순으로 정렬된 값.
    pub fn as_slice(&self) -> &[f64] {
        &self.values
    }

    /// 가장 작은 값. 비어 있으면 `None`.
    pub fn min(&self) -> Option<f64> {
        self.values.first().copied()
    }

    /// 가장 큰 값. 비어 있으면 `None`.
    pub fn max(&self) -> Option<f64> {
        self.values.last().copied()
    }

    /// `p` 백분위(선형 보간, 모듈 설명의 규칙).
    ///
    /// - 받는 값: `0 <= p <= 100`.
    /// - 돌려주는 값: 백분위 값. 표본이 비어 있으면 `None`.
    /// - 오류: `p`가 범위 밖이거나 NaN이면 `InvalidParam`.
    pub fn percentile(&self, p: f64) -> Result<Option<f64>, StatsError> {
        if !(0.0..=100.0).contains(&p) {
            return Err(StatsError::InvalidParam {
                name: "p",
                value: p,
                expected: "백분위는 0 이상 100 이하여야 합니다.",
            });
        }
        Ok(self.percentile_unchecked(p))
    }

    /// 중앙값(50 백분위). 비어 있으면 `None`.
    pub fn median(&self) -> Option<f64> {
        self.percentile_unchecked(50.0)
    }

    /// `0 <= p <= 100`이 보장된 백분위.
    pub(crate) fn percentile_unchecked(&self, p: f64) -> Option<f64> {
        let n = self.values.len();
        let last = n.checked_sub(1)?;
        let h = last as f64 * (p / 100.0);
        let floor = h.floor();
        let i = (floor as usize).min(last);
        let a = *self.values.get(i)?;
        let Some(&b) = self.values.get(i + 1) else {
            return Some(a);
        };
        Some(lerp(a, b, h - floor))
    }
}

/// `a`와 `b` 사이를 `t`(0~1)만큼 선형 보간한다.
fn lerp(a: f64, b: f64, t: f64) -> f64 {
    let d = b - a;
    if !d.is_finite() {
        // 두 값의 차가 f64를 넘는 경우(예: -1e308과 1e308).
        return a * (1.0 - t) + b * t;
    }
    if t >= 0.5 {
        b - d * (1.0 - t)
    } else {
        a + d * t
    }
}

/// `p` 백분위(선형 보간, 모듈 설명의 규칙).
///
/// - 받는 값: 유한한 값의 목록과 `0 <= p <= 100`.
/// - 돌려주는 값: 백분위 값. 값이 없으면 `None`.
/// - 오류: 값에 NaN·무한대가 있으면 `NonFinite`, `p`가 범위 밖이면 `InvalidParam`.
///
/// 같은 값들로 백분위를 여러 번 구하려면 [`SortedSample`]을 한 번 만들어 쓴다.
pub fn percentile(values: &[f64], p: f64) -> Result<Option<f64>, StatsError> {
    SortedSample::new(values)?.percentile(p)
}

/// 중앙값(50 백분위).
///
/// - 받는 값: 유한한 값의 목록.
/// - 돌려주는 값: 중앙값. 값이 짝수 개면 가운데 두 값의 중간이다. 값이 없으면 `None`.
/// - 오류: 값에 NaN·무한대가 있으면 `NonFinite`.
pub fn median(values: &[f64]) -> Result<Option<f64>, StatsError> {
    Ok(SortedSample::new(values)?.median())
}

/// 분포 요약.
#[derive(Debug, Clone, PartialEq)]
pub struct Summary {
    /// 값의 수.
    pub n: usize,
    /// 평균. 값이 없으면 `None`.
    pub mean: Option<f64>,
    /// 표본 표준편차(분모 n-1). 값이 2개 미만이면 `None`.
    pub sd: Option<f64>,
    /// 최솟값.
    pub min: Option<f64>,
    /// 10 백분위.
    pub p10: Option<f64>,
    /// 25 백분위(1사분위).
    pub q1: Option<f64>,
    /// 중앙값(50 백분위).
    pub median: Option<f64>,
    /// 75 백분위(3사분위).
    pub q3: Option<f64>,
    /// 90 백분위.
    pub p90: Option<f64>,
    /// 최댓값.
    pub max: Option<f64>,
}

/// 분포 요약: 값의 수, 평균, 표준편차, 최솟값·10·25·50·75·90 백분위·최댓값.
///
/// - 받는 값: 유한한 값의 목록(예: grain별 ECD).
/// - 돌려주는 값: [`Summary`]. 값이 없으면 `n = 0`이고 나머지는 `None`, 값이 1개면 표준편차만 `None`이다.
/// - 오류: 값에 NaN·무한대가 있으면 `NonFinite`, 표준편차가 f64를 넘으면 `Overflow`.
///
/// 값의 순서를 바꿔도 결과는 비트까지 같다.
pub fn summarize(values: &[f64]) -> Result<Summary, StatsError> {
    let sample = SortedSample::new(values)?;
    let n = sample.len();
    let k = scale_exp(max_abs(values));
    let (mean, sd) = match scaled_moments(values, k) {
        Some((m, ss)) => {
            let sd = if n >= 2 {
                Some(unscale((ss / (n as f64 - 1.0)).sqrt(), k, "표준편차")?)
            } else {
                None
            };
            (Some(unscale(m, k, "평균")?), sd)
        }
        None => (None, None),
    };
    Ok(Summary {
        n,
        mean,
        sd,
        min: sample.min(),
        p10: sample.percentile_unchecked(10.0),
        q1: sample.percentile_unchecked(25.0),
        median: sample.median(),
        q3: sample.percentile_unchecked(75.0),
        p90: sample.percentile_unchecked(90.0),
        max: sample.max(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn percentile_linear_rule() {
        // 1, 2, 3, 4: h = 3p/100
        let v = [3.0, 1.0, 4.0, 2.0];
        assert_eq!(percentile(&v, 0.0).unwrap(), Some(1.0));
        assert_eq!(percentile(&v, 100.0).unwrap(), Some(4.0));
        assert_eq!(percentile(&v, 50.0).unwrap(), Some(2.5));
        assert_eq!(percentile(&v, 25.0).unwrap(), Some(1.75));
        assert_eq!(percentile(&v, 75.0).unwrap(), Some(3.25));
        // 10 백분위: h = 0.3 → 1 + 0.3 = 1.3
        assert!((percentile(&v, 10.0).unwrap().unwrap() - 1.3).abs() < 1e-15);
        // 홀수 개: 가운데 값
        assert_eq!(median(&[5.0, 1.0, 9.0]).unwrap(), Some(5.0));
        assert_eq!(median(&[5.0, 1.0, 9.0, 7.0]).unwrap(), Some(6.0));
    }

    #[test]
    fn percentile_edge_cases() {
        assert_eq!(percentile(&[], 50.0).unwrap(), None);
        assert_eq!(median(&[]).unwrap(), None);
        for p in [0.0, 12.5, 50.0, 99.9, 100.0] {
            assert_eq!(percentile(&[42.0], p).unwrap(), Some(42.0));
            assert_eq!(percentile(&[7.5; 9], p).unwrap(), Some(7.5));
        }
        for bad in [-0.1, 100.1, f64::NAN, f64::INFINITY] {
            assert!(
                matches!(
                    percentile(&[1.0, 2.0], bad),
                    Err(StatsError::InvalidParam { .. })
                ),
                "p={bad}"
            );
        }
        assert_eq!(
            percentile(&[1.0, f64::NAN], 50.0),
            Err(StatsError::NonFinite {
                what: "values",
                index: 1
            })
        );
        assert!(median(&[f64::INFINITY]).is_err());
    }

    #[test]
    fn percentile_is_monotone_and_bounded() {
        let v = [
            12.5, 3.25, 88.0, 41.5, 7.75, 64.0, 19.0, 55.5, 30.25, 2.0, 97.5,
        ];
        let s = SortedSample::new(&v).unwrap();
        let mut prev = f64::NEG_INFINITY;
        for i in 0..=1000 {
            let q = s.percentile(i as f64 / 10.0).unwrap().unwrap();
            assert!(
                q >= prev && (2.0..=97.5).contains(&q),
                "p={}",
                i as f64 / 10.0
            );
            prev = q;
        }
        assert_eq!(s.len(), 11);
        assert!(!s.is_empty());
        assert_eq!((s.min(), s.max()), (Some(2.0), Some(97.5)));
        assert_eq!(s.as_slice()[0], 2.0);
    }

    #[test]
    fn percentile_extreme_values_do_not_overflow() {
        let v = [-1.5e308, 1.5e308];
        assert_eq!(median(&v).unwrap(), Some(0.0));
        let q1 = percentile(&v, 25.0).unwrap().unwrap();
        assert!((q1 / -0.75e308 - 1.0).abs() < 1e-15, "q1={q1}");
        let tiny = [1e-320, 3e-320];
        let m = median(&tiny).unwrap().unwrap();
        assert!((1e-320..=3e-320).contains(&m), "m={m:e}");
    }

    #[test]
    fn summary_hand_computed() {
        let s = summarize(&[2.0, 4.0, 4.0, 4.0, 5.0, 5.0, 7.0, 9.0]).unwrap();
        assert_eq!(s.n, 8);
        assert_eq!(s.mean, Some(5.0));
        assert!((s.sd.unwrap() - (32.0_f64 / 7.0).sqrt()).abs() < 1e-15);
        assert_eq!((s.min, s.max), (Some(2.0), Some(9.0)));
        assert_eq!(s.median, Some(4.5));
        assert_eq!(s.q1, Some(4.0));
        assert_eq!(s.q3, Some(5.5));
        // h = 0.7 → 2 + 0.7·2 = 3.4, h = 6.3 → 7 + 0.3·2 = 7.6
        assert!((s.p10.unwrap() - 3.4).abs() < 1e-15);
        assert!((s.p90.unwrap() - 7.6).abs() < 1e-15);
    }

    #[test]
    fn summary_small_and_bad_input() {
        let empty = summarize(&[]).unwrap();
        assert_eq!(
            (empty.n, empty.mean, empty.sd, empty.median, empty.min),
            (0, None, None, None, None)
        );
        let one = summarize(&[3.5]).unwrap();
        assert_eq!(
            (one.n, one.mean, one.sd, one.median, one.p10, one.max),
            (1, Some(3.5), None, Some(3.5), Some(3.5), Some(3.5))
        );
        let same = summarize(&[2.25; 4]).unwrap();
        assert_eq!(
            (same.mean, same.sd, same.q1, same.q3),
            (Some(2.25), Some(0.0), Some(2.25), Some(2.25))
        );
        assert!(summarize(&[1.0, f64::NAN]).is_err());
        let a = summarize(&[9.5, 1.25, 4.0, 7.75, 3.5]).unwrap();
        let b = summarize(&[3.5, 7.75, 9.5, 4.0, 1.25]).unwrap();
        assert_eq!(a, b);
    }
}
