//! 내부용 도구: 입력 검사, 2의 거듭제곱 배율, 입력 순서와 무관한 합·평균·편차 제곱합.
//!
//! 이 crate의 평균·표준편차는 모두 아래 순서로 계산한다.
//! 1. 값을 2의 거듭제곱으로 나눠 가장 큰 절댓값이 [0.5, 1)에 오게 한다. 2의 거듭제곱 곱셈은
//!    반올림이 없으므로 결과의 유효 숫자는 그대로이고, 1e300이나 1e-300 같은 값에서도 제곱이
//!    넘치거나 0으로 꺼지지 않는다.
//! 2. 값을 크기순(전순서)으로 정렬한 뒤 Neumaier 보정 합으로 더한다. 그래서 같은 값들이면
//!    들어온 순서가 달라도 결과가 비트까지 같다.

use crate::error::StatsError;

/// 값이 모두 유한한지 확인한다. NaN이나 무한대가 있으면 그 위치를 담은 오류를 돌려준다.
pub(crate) fn check_finite(values: &[f64], what: &'static str) -> Result<(), StatsError> {
    match values.iter().position(|v| !v.is_finite()) {
        Some(index) => Err(StatsError::NonFinite { what, index }),
        None => Ok(()),
    }
}

/// 신뢰수준이 0과 1 사이(양 끝 제외)인지 확인한다.
pub(crate) fn check_conf(conf: f64) -> Result<(), StatsError> {
    if conf > 0.0 && conf < 1.0 {
        Ok(())
    } else {
        Err(StatsError::InvalidParam {
            name: "conf",
            value: conf,
            expected: "신뢰수준은 0보다 크고 1보다 작은 비율이어야 합니다(예: 95%는 0.95).",
        })
    }
}

/// `2^n` (`-1022 <= n <= 1023`).
fn pow2(n: i32) -> f64 {
    f64::from_bits(((1023 + n.clamp(-1022, 1023)) as u64) << 52)
}

/// `x * 2^n`. 결과가 정규 수 범위 안이면 반올림 없이 정확하다.
pub(crate) fn scalbn(x: f64, n: i32) -> f64 {
    let mut y = x;
    let mut n = n;
    if n > 1023 {
        y *= pow2(1023);
        n -= 1023;
        if n > 1023 {
            y *= pow2(1023);
            n -= 1023;
            if n > 1023 {
                n = 1023;
            }
        }
    } else if n < -1022 {
        // 비정규 수 구간에서 두 번 반올림하지 않도록 2^-969씩 나눠 곱한다.
        y *= pow2(-969);
        n += 969;
        if n < -1022 {
            y *= pow2(-969);
            n += 969;
            if n < -1022 {
                n = -1022;
            }
        }
    }
    y * pow2(n)
}

/// `2^e <= |x| < 2^(e+1)`인 `e`. `x`는 0이 아닌 유한한 값이어야 한다(0이면 -1075를 돌려준다).
pub(crate) fn exponent(x: f64) -> i32 {
    let bits = x.to_bits();
    let raw = ((bits >> 52) & 0x7ff) as i32;
    if raw != 0 {
        return raw - 1023;
    }
    // 비정규 수: 가수에서 가장 높은 1의 자리로 구한다.
    let mantissa = bits & 0x000f_ffff_ffff_ffff;
    if mantissa == 0 {
        return -1075;
    }
    (63 - mantissa.leading_zeros() as i32) - 1074
}

/// 절댓값이 가장 큰 값의 절댓값. 비어 있으면 0.
pub(crate) fn max_abs(values: &[f64]) -> f64 {
    values.iter().fold(0.0_f64, |m, v| m.max(v.abs()))
}

/// 가장 큰 절댓값 `max_abs`를 [0.5, 1)로 옮기는 배율 지수 `k`(값에 `2^-k`를 곱한다). 0이면 0.
pub(crate) fn scale_exp(max_abs: f64) -> i32 {
    if max_abs > 0.0 && max_abs.is_finite() {
        exponent(max_abs) + 1
    } else {
        0
    }
}

/// 배율을 되돌린다(`v * 2^k`). 결과가 유한하지 않으면 넘침 오류.
pub(crate) fn unscale(v: f64, k: i32, what: &'static str) -> Result<f64, StatsError> {
    let r = scalbn(v, k);
    if r.is_finite() {
        Ok(r)
    } else {
        Err(StatsError::Overflow { what })
    }
}

/// Neumaier 보정 합. 더하는 순서는 주어진 순서 그대로다.
pub(crate) fn neumaier_sum<I: IntoIterator<Item = f64>>(values: I) -> f64 {
    let mut sum = 0.0_f64;
    let mut comp = 0.0_f64;
    for x in values {
        let t = sum + x;
        if sum.abs() >= x.abs() {
            comp += (sum - t) + x;
        } else {
            comp += (x - t) + sum;
        }
        sum = t;
    }
    sum + comp
}

/// 크기순(전순서)으로 정렬한 사본.
pub(crate) fn sorted_copy(values: &[f64]) -> Vec<f64> {
    let mut v = values.to_vec();
    v.sort_unstable_by(f64::total_cmp);
    v
}

/// 배율을 적용한 평균과 편차 제곱합 `(mean, ss)`. 둘 다 `2^-k`, `2^-2k` 배율이 걸린 값이다.
///
/// `values`는 유한한 값이어야 하고, 비어 있으면 `None`이다. 평균은 최솟값과 최댓값 사이로
/// 맞추므로 값이 모두 같으면 평균은 그 값과 정확히 같고 편차 제곱합은 정확히 0이다.
pub(crate) fn scaled_moments(values: &[f64], k: i32) -> Option<(f64, f64)> {
    let mut s: Vec<f64> = values.iter().map(|&v| scalbn(v, -k)).collect();
    s.sort_unstable_by(f64::total_cmp);
    let lo = *s.first()?;
    let hi = *s.last()?;
    let n = s.len() as f64;
    let mean = (neumaier_sum(s.iter().copied()) / n).max(lo).min(hi);
    let dev_sum = neumaier_sum(s.iter().map(|&x| x - mean));
    let sq_sum = neumaier_sum(s.iter().map(|&x| {
        let d = x - mean;
        d * d
    }));
    // 평균의 반올림 오차를 보정한다: Σ(x-m)² - (Σ(x-m))²/n.
    let ss = (sq_sum - dev_sum * dev_sum / n).max(0.0);
    Some((mean, ss))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scalbn_matches_powers_of_two() {
        assert_eq!(scalbn(1.0, 10), 1024.0);
        assert_eq!(scalbn(3.0, -2), 0.75);
        assert_eq!(scalbn(1.0, 1023), f64::MAX / (2.0 - f64::EPSILON));
        assert_eq!(scalbn(1.0, -1074), f64::from_bits(1));
        assert_eq!(scalbn(f64::from_bits(1), 1074), 1.0);
        assert_eq!(scalbn(1.0, 2000), f64::INFINITY);
        assert_eq!(scalbn(1.0, -2000), 0.0);
        assert_eq!(scalbn(0.0, 500), 0.0);
        // 큰 지수 차이도 한 번에 옮긴다.
        assert_eq!(scalbn(scalbn(1.5, -1070), 2090), scalbn(1.5, 1020));
    }

    #[test]
    fn exponent_of_normal_and_subnormal() {
        assert_eq!(exponent(1.0), 0);
        assert_eq!(exponent(1.999), 0);
        assert_eq!(exponent(2.0), 1);
        assert_eq!(exponent(0.75), -1);
        assert_eq!(exponent(-1e300), 996);
        assert_eq!(exponent(f64::MIN_POSITIVE), -1022);
        assert_eq!(exponent(f64::from_bits(1)), -1074);
        assert_eq!(exponent(f64::from_bits(3)), -1073);
        assert_eq!(exponent(f64::MAX), 1023);
    }

    #[test]
    fn scale_exp_moves_max_into_unit_interval() {
        for &v in &[1e-320, 3e-300, 0.4, 0.5, 1.0, 123.4, 9.9e307, f64::MAX] {
            let k = scale_exp(v);
            let s = scalbn(v, -k);
            assert!((0.5..1.0).contains(&s), "v={v} k={k} s={s}");
        }
        assert_eq!(scale_exp(0.0), 0);
    }

    #[test]
    fn neumaier_recovers_cancelled_terms() {
        // 단순 합이면 1.0이 사라진다.
        assert_eq!(neumaier_sum([1e100, 1.0, -1e100]), 1.0);
        assert_eq!(neumaier_sum(std::iter::empty()), 0.0);
        let tenth = neumaier_sum(std::iter::repeat_n(0.1, 10));
        assert_eq!(tenth, 1.0);
    }

    #[test]
    fn moments_equal_values_are_exact() {
        let (mean, ss) = scaled_moments(&[0.1; 7], 0).unwrap();
        assert_eq!(mean, 0.1);
        assert_eq!(ss, 0.0);
        assert!(scaled_moments(&[], 0).is_none());
    }

    #[test]
    fn moments_do_not_depend_on_order() {
        let a = [3.25, -1.5, 8.0, 0.125, 2.75, 1e-3, 7.5];
        let mut b = a;
        b.reverse();
        let c = [0.125, 7.5, 3.25, 1e-3, 8.0, -1.5, 2.75];
        let k = scale_exp(max_abs(&a));
        let ma = scaled_moments(&a, k).unwrap();
        assert_eq!(ma, scaled_moments(&b, k).unwrap());
        assert_eq!(ma, scaled_moments(&c, k).unwrap());
    }

    #[test]
    fn checks_report_position() {
        assert_eq!(
            check_finite(&[1.0, f64::NAN, 2.0], "values"),
            Err(StatsError::NonFinite {
                what: "values",
                index: 1
            })
        );
        assert!(check_finite(&[], "values").is_ok());
        assert!(check_conf(0.95).is_ok());
        for bad in [0.0, 1.0, -0.1, 1.5, f64::NAN, f64::INFINITY] {
            assert!(check_conf(bad).is_err(), "conf={bad}");
        }
    }
}
