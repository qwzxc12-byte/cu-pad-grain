//! 마스크 안의 히스토그램, 평균·표준편차, 백분위.

use super::{OpError, check, check_pair};
use crate::{Gray8, Gray16, GrayF32, Mask};

/// 화소 값의 요약.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Stats {
    /// 센 화소 수.
    pub count: u64,
    /// 평균.
    pub mean: f64,
    /// 표준편차. **모집단 표준편차**(제곱 편차의 합을 `count`로 나눈 값의 제곱근)다.
    pub std: f64,
    /// 가장 작은 값.
    pub min: f64,
    /// 가장 큰 값.
    pub max: f64,
}

/// 마스크가 있으면 영상과 크기가 같은지까지, 없으면 영상만 확인한다.
fn check_with_mask<T>(img: &crate::Image<T>, mask: Option<&Mask>) -> Result<(), OpError> {
    match mask {
        Some(m) => check_pair(img, m),
        None => check(img),
    }
}

/// 8비트 영상의 히스토그램(값 0~255마다 화소 수).
///
/// `mask`가 있으면 마스크가 0이 아닌 화소만 세고, `None`이면 모든 화소를 센다.
/// 오류: 영상과 마스크의 크기가 다르면 [`OpError::SizeMismatch`].
pub fn histogram(img: &Gray8, mask: Option<&Mask>) -> Result<[u64; 256], OpError> {
    check_with_mask(img, mask)?;
    let mut hist = [0u64; 256];
    match mask {
        Some(m) => {
            for (&v, &on) in img.data.iter().zip(&m.data) {
                if on != 0 {
                    hist[usize::from(v)] += 1;
                }
            }
        }
        None => {
            for &v in &img.data {
                hist[usize::from(v)] += 1;
            }
        }
    }
    Ok(hist)
}

/// 16비트 영상의 히스토그램(값 0~65535마다 화소 수, 길이 65536). 마스크 규칙은 [`histogram`]과 같다.
pub fn histogram16(img: &Gray16, mask: Option<&Mask>) -> Result<Vec<u64>, OpError> {
    check_with_mask(img, mask)?;
    let mut hist = vec![0u64; 65536];
    match mask {
        Some(m) => {
            for (&v, &on) in img.data.iter().zip(&m.data) {
                if on != 0 {
                    hist[usize::from(v)] += 1;
                }
            }
        }
        None => {
            for &v in &img.data {
                hist[usize::from(v)] += 1;
            }
        }
    }
    Ok(hist)
}

/// 히스토그램(`hist[v]` = 값 `v`인 화소 수)에서 평균·표준편차·최소·최대를 구한다. 화소가 없으면 `None`.
///
/// 합과 제곱합을 정수로 구한 뒤 마지막에만 실수로 바꾸므로, 화소를 세는 순서와 무관하게 같은 값이 나온다.
pub fn stats_from_histogram(hist: &[u64]) -> Option<Stats> {
    let mut count: u128 = 0;
    let mut sum: u128 = 0;
    let mut sum_sq: u128 = 0;
    let mut min: Option<usize> = None;
    let mut max = 0usize;
    for (v, &c) in hist.iter().enumerate() {
        if c == 0 {
            continue;
        }
        if min.is_none() {
            min = Some(v);
        }
        max = v;
        let (v, c) = (v as u128, u128::from(c));
        count += c;
        sum = sum.saturating_add(v.saturating_mul(c));
        sum_sq = sum_sq.saturating_add(v.saturating_mul(v).saturating_mul(c));
    }
    let min = min?;
    let n = count as f64;
    let mean = sum as f64 / n;
    // 분산 = (N * 제곱합 - 합^2) / N^2. 분자를 정수로 계산해 큰 수끼리 빼는 오차를 없앤다.
    let variance = match (count.checked_mul(sum_sq), sum.checked_mul(sum)) {
        (Some(a), Some(b)) => a.saturating_sub(b) as f64 / (n * n),
        _ => (sum_sq as f64 / n - mean * mean).max(0.0),
    };
    Some(Stats {
        count: u64::try_from(count).unwrap_or(u64::MAX),
        mean,
        std: variance.sqrt(),
        min: min as f64,
        max: max as f64,
    })
}

/// 히스토그램에서 백분위 `p`(0~100)의 값을 구한다.
///
/// 정의는 numpy의 `percentile`(기본 방식 `linear`)과 같다. 화소 `N`개를 작은 값부터 줄 세웠을 때의
/// 자리 `(N - 1) * (p / 100)`을 구해, 그 자리가 정수가 아니면 앞뒤 두 값을 직선으로 잇는다.
/// 그래서 `p = 0`은 최솟값, `p = 100`은 최댓값, `p = 50`은 중앙값이다.
/// 두 값 `a <= b`를 잇는 비율 `g`의 계산도 numpy와 같은 식을 쓴다(`g < 0.5`면 `a + (b-a)*g`,
/// 아니면 `b - (b-a)*(1-g)`).
///
/// 오류: `p`가 0~100 밖이거나 NaN이면 [`OpError::BadParam`], 화소가 없으면 [`OpError::NoPixels`].
pub fn percentile_from_histogram(hist: &[u64], p: f64) -> Result<f64, OpError> {
    if p.is_nan() || !(0.0..=100.0).contains(&p) {
        return Err(OpError::BadParam("백분위는 0 이상 100 이하여야 합니다"));
    }
    let mut total: u64 = 0;
    for &c in hist {
        total = total.checked_add(c).ok_or(OpError::TooLarge)?;
    }
    if total == 0 {
        return Err(OpError::NoPixels);
    }
    let last = total - 1;
    let virtual_index = last as f64 * (p / 100.0);
    let below = virtual_index.floor();
    let (index, gamma) = if virtual_index >= last as f64 {
        (last, 0.0)
    } else {
        (below as u64, virtual_index - below)
    };
    // 줄 세운 자리 index와 index + 1의 값을 누적 개수로 찾는다.
    let mut cum: u64 = 0;
    let mut a: Option<usize> = None;
    let mut b: Option<usize> = None;
    for (v, &c) in hist.iter().enumerate() {
        if c == 0 {
            continue;
        }
        cum += c;
        if a.is_none() && cum > index {
            a = Some(v);
        }
        if a.is_some() && (cum > index + 1 || index == last) {
            b = Some(v);
            break;
        }
    }
    let a = a.ok_or(OpError::NoPixels)? as f64;
    let b = b.map_or(a, |v| v as f64);
    let diff = b - a;
    Ok(if gamma >= 0.5 {
        b - diff * (1.0 - gamma)
    } else {
        a + diff * gamma
    })
}

/// 8비트 영상에서 마스크 안 화소의 평균·표준편차·최소·최대.
///
/// `mask`가 `None`이면 영상 전체. 오류: 크기가 다르면 [`OpError::SizeMismatch`], 마스크 안에 화소가
/// 하나도 없으면 [`OpError::NoPixels`].
pub fn stats(img: &Gray8, mask: Option<&Mask>) -> Result<Stats, OpError> {
    let hist = histogram(img, mask)?;
    stats_from_histogram(&hist).ok_or(OpError::NoPixels)
}

/// 16비트 영상에서 마스크 안 화소의 평균·표준편차·최소·최대. 규칙은 [`stats`]와 같다.
pub fn stats16(img: &Gray16, mask: Option<&Mask>) -> Result<Stats, OpError> {
    let hist = histogram16(img, mask)?;
    stats_from_histogram(&hist).ok_or(OpError::NoPixels)
}

/// 8비트 영상에서 마스크 안 화소의 백분위 `p`(0~100). 정의는 [`percentile_from_histogram`]과 같다.
pub fn percentile(img: &Gray8, mask: Option<&Mask>, p: f64) -> Result<f64, OpError> {
    let hist = histogram(img, mask)?;
    percentile_from_histogram(&hist, p)
}

/// 16비트 영상에서 마스크 안 화소의 백분위 `p`(0~100). 정의는 [`percentile_from_histogram`]과 같다.
pub fn percentile16(img: &Gray16, mask: Option<&Mask>, p: f64) -> Result<f64, OpError> {
    let hist = histogram16(img, mask)?;
    percentile_from_histogram(&hist, p)
}

/// 실수 영상에서 마스크 안 화소의 평균·표준편차·최소·최대.
///
/// 합은 `f64`로 행 우선 순서대로 더한다(평균을 먼저 구하고, 평균과의 차이를 제곱해 다시 더한다).
/// 오류: 크기가 다르면 [`OpError::SizeMismatch`], 마스크 안에 화소가 없으면 [`OpError::NoPixels`],
/// 마스크 안에 NaN이나 무한대가 있으면 [`OpError::NonFinite`].
pub fn stats_f32(img: &GrayF32, mask: Option<&Mask>) -> Result<Stats, OpError> {
    check_with_mask(img, mask)?;
    let picked = |i: usize| mask.is_none_or(|m| m.data[i] != 0);
    let mut count = 0u64;
    let mut sum = 0.0f64;
    let (mut min, mut max) = (f64::INFINITY, f64::NEG_INFINITY);
    for (i, &v) in img.data.iter().enumerate() {
        if !picked(i) {
            continue;
        }
        if !v.is_finite() {
            return Err(OpError::NonFinite);
        }
        let v = f64::from(v);
        count += 1;
        sum += v;
        min = min.min(v);
        max = max.max(v);
    }
    if count == 0 {
        return Err(OpError::NoPixels);
    }
    let mean = sum / count as f64;
    let mut sum_sq = 0.0f64;
    for (i, &v) in img.data.iter().enumerate() {
        if picked(i) {
            let d = f64::from(v) - mean;
            sum_sq += d * d;
        }
    }
    Ok(Stats {
        count,
        mean,
        std: (sum_sq / count as f64).sqrt(),
        min,
        max,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Image;

    #[test]
    fn histogram_with_and_without_mask() {
        let img = Gray8::from_vec(3, 2, vec![5, 5, 9, 0, 255, 9]).unwrap();
        let h = histogram(&img, None).unwrap();
        assert_eq!((h[0], h[5], h[9], h[255]), (1, 2, 2, 1));
        assert_eq!(h.iter().sum::<u64>(), 6);
        // 마스크는 0이 아닌 값을 모두 "켜짐"으로 읽는다.
        let m = Mask::from_vec(3, 2, vec![1, 0, 7, 0, 1, 0]).unwrap();
        let h = histogram(&img, Some(&m)).unwrap();
        assert_eq!((h[0], h[5], h[9], h[255]), (0, 1, 1, 1));
        let small: Mask = Image::new(2, 2);
        assert_eq!(
            histogram(&img, Some(&small)),
            Err(OpError::SizeMismatch {
                a: (3, 2),
                b: (2, 2)
            })
        );
        let empty: Gray8 = Image::new(0, 2);
        assert_eq!(histogram(&empty, None), Err(OpError::Empty));

        let img16 = Gray16::from_vec(2, 2, vec![0, 65535, 300, 300]).unwrap();
        let h = histogram16(&img16, None).unwrap();
        assert_eq!(h.len(), 65536);
        assert_eq!((h[0], h[300], h[65535]), (1, 2, 1));
    }

    #[test]
    fn stats_hand_computed() {
        // 값 2, 4, 4, 4, 5, 5, 7, 9: 평균 5, 모집단 표준편차 2 (교과서 예제)
        let img = Gray8::from_vec(4, 2, vec![2, 4, 4, 4, 5, 5, 7, 9]).unwrap();
        let s = stats(&img, None).unwrap();
        assert_eq!(
            s,
            Stats {
                count: 8,
                mean: 5.0,
                std: 2.0,
                min: 2.0,
                max: 9.0
            }
        );
        // 마스크로 2와 9만 고르면 평균 5.5, 표준편차 3.5
        let m = Mask::from_vec(4, 2, vec![1, 0, 0, 0, 0, 0, 0, 1]).unwrap();
        let s = stats(&img, Some(&m)).unwrap();
        assert_eq!(
            s,
            Stats {
                count: 2,
                mean: 5.5,
                std: 3.5,
                min: 2.0,
                max: 9.0
            }
        );
        let none: Mask = Image::new(4, 2);
        assert_eq!(stats(&img, Some(&none)), Err(OpError::NoPixels));
        assert_eq!(percentile(&img, Some(&none), 50.0), Err(OpError::NoPixels));

        let img16 = Gray16::from_vec(2, 2, vec![1000, 3000, 1000, 3000]).unwrap();
        let s = stats16(&img16, None).unwrap();
        assert_eq!(
            s,
            Stats {
                count: 4,
                mean: 2000.0,
                std: 1000.0,
                min: 1000.0,
                max: 3000.0
            }
        );
        assert_eq!(stats_from_histogram(&[0, 0, 0]), None);
        assert_eq!(stats_from_histogram(&[]), None);
    }

    #[test]
    fn percentile_linear_interpolation() {
        // 줄 세운 값 10, 20, 30, 40 (N = 4): 자리 = 3 * p/100
        let img = Gray8::from_vec(2, 2, vec![30, 10, 40, 20]).unwrap();
        let pct = |p: f64| percentile(&img, None, p).unwrap();
        assert_eq!(pct(0.0), 10.0);
        assert_eq!(pct(100.0), 40.0);
        assert_eq!(pct(50.0), 25.0); // 자리 1.5 → 20과 30의 가운데
        assert_eq!(pct(25.0), 17.5); // 자리 0.75 → 10 + 10*0.75
        assert_eq!(pct(75.0), 32.5); // 자리 2.25
        assert!((pct(10.0) - 13.0).abs() < 1e-12); // 자리 0.3
        // 값 하나
        let one = Gray8::from_vec(1, 1, vec![77]).unwrap();
        for p in [0.0, 12.5, 50.0, 100.0] {
            assert_eq!(percentile(&one, None, p), Ok(77.0));
        }
        // 같은 값이 여럿
        let flat = Gray8::from_vec(3, 1, vec![9, 9, 200]).unwrap();
        assert_eq!(percentile(&flat, None, 50.0), Ok(9.0));
        assert_eq!(percentile(&flat, None, 75.0), Ok(104.5)); // 자리 1.5 → 9와 200의 가운데
        // 범위를 벗어난 p
        for p in [-0.1, 100.1, f64::NAN, f64::INFINITY] {
            assert!(
                matches!(percentile(&img, None, p), Err(OpError::BadParam(_))),
                "{p}"
            );
        }
        // 16비트
        let img16 = Gray16::from_vec(2, 1, vec![100, 60000]).unwrap();
        assert_eq!(percentile16(&img16, None, 50.0), Ok(30050.0));
        assert_eq!(percentile16(&img16, None, 0.0), Ok(100.0));
        assert_eq!(percentile16(&img16, None, 100.0), Ok(60000.0));
    }

    #[test]
    fn stats_of_float_image() {
        let img = GrayF32::from_vec(4, 2, vec![2.0, 4.0, 4.0, 4.0, 5.0, 5.0, 7.0, 9.0]).unwrap();
        let s = stats_f32(&img, None).unwrap();
        assert_eq!(
            s,
            Stats {
                count: 8,
                mean: 5.0,
                std: 2.0,
                min: 2.0,
                max: 9.0
            }
        );
        let m = Mask::from_vec(4, 2, vec![0, 1, 1, 1, 0, 0, 0, 0]).unwrap();
        let s = stats_f32(&img, Some(&m)).unwrap();
        assert_eq!(
            s,
            Stats {
                count: 3,
                mean: 4.0,
                std: 0.0,
                min: 4.0,
                max: 4.0
            }
        );
        // 마스크 밖의 NaN은 괜찮고, 안의 NaN은 오류.
        let mut bad = img.clone();
        bad.data[0] = f32::NAN;
        assert_eq!(stats_f32(&bad, Some(&m)).map(|s| s.count), Ok(3));
        assert_eq!(stats_f32(&bad, None), Err(OpError::NonFinite));
        let none: Mask = Image::new(4, 2);
        assert_eq!(stats_f32(&img, Some(&none)), Err(OpError::NoPixels));
        let small: Mask = Image::new(1, 2);
        assert_eq!(
            stats_f32(&img, Some(&small)),
            Err(OpError::SizeMismatch {
                a: (4, 2),
                b: (1, 2)
            })
        );
    }
}
