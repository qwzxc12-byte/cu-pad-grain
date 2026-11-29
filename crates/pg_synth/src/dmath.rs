//! 결과가 PC마다 달라지지 않는 초등 함수(sin, cos, ln, exp).
//!
//! 표준 라이브러리의 `f64::sin`·`ln`·`exp`는 운영체제의 수학 라이브러리를 부르는데,
//! 그 구현은 CPU 기능(FMA 등)에 따라 마지막 자리가 달라질 수 있다. 합성 이미지는
//! "같은 설정이면 바이트까지 같은 결과"가 약속이므로, 여기서는 IEEE 754가 결과를
//! 정확히 정해 둔 연산(더하기·빼기·곱하기·나누기·제곱근)만으로 계산한다.
//! 정확도는 약 1e-15(상대 오차)이며, 마지막 자리까지 올림이 정확한 구현은 아니다.

/// 원주율.
pub(crate) const PI: f64 = std::f64::consts::PI;

/// ln 2의 위쪽 비트(아래 21비트가 0이라 정수 k와의 곱이 정확하다).
const LN2_HI: f64 = f64::from_bits(0x3fe6_2e42_fee0_0000);
/// ln 2에서 `LN2_HI`를 뺀 나머지.
const LN2_LO: f64 = f64::from_bits(0x3dea_39ef_3579_3c76);
/// pi/2의 위쪽 33비트.
const PIO2_HI: f64 = f64::from_bits(0x3ff9_21fb_5440_0000);
/// pi/2에서 `PIO2_HI`를 뺀 나머지.
const PIO2_LO: f64 = f64::from_bits(0x3dd0_b461_1a62_6331);

/// 도를 라디안으로 바꾼다.
#[inline]
pub(crate) fn deg_to_rad(deg: f64) -> f64 {
    deg * (PI / 180.0)
}

/// `(sin x, cos x)`. `x`는 라디안이고 `|x|`가 1e6보다 작을 때 쓴다(그보다 크면 정확도가 떨어진다).
/// 유한하지 않은 입력에는 `(NaN, NaN)`을 돌려준다.
pub(crate) fn sin_cos(x: f64) -> (f64, f64) {
    if !x.is_finite() {
        return (f64::NAN, f64::NAN);
    }
    // x = k * (pi/2) + r, |r| <= pi/4
    let k = (x * (2.0 / PI)).round();
    let r = (x - k * PIO2_HI) - k * PIO2_LO;
    let r2 = r * r;
    // sin r = r * (1 - r^2/(2*3) * (1 - r^2/(4*5) * (...)))
    let mut p = 1.0;
    let mut n = 19.0;
    while n >= 3.0 {
        p = 1.0 - p * r2 / (n * (n - 1.0));
        n -= 2.0;
    }
    let sin_r = r * p;
    // cos r = 1 - r^2/(1*2) * (1 - r^2/(3*4) * (...))
    let mut c = 1.0;
    let mut n = 20.0;
    while n >= 2.0 {
        c = 1.0 - c * r2 / (n * (n - 1.0));
        n -= 2.0;
    }
    let cos_r = c;
    // k를 4로 나눈 나머지로 사분면을 정한다.
    match (k as i64).rem_euclid(4) {
        0 => (sin_r, cos_r),
        1 => (cos_r, -sin_r),
        2 => (-sin_r, -cos_r),
        _ => (-cos_r, sin_r),
    }
}

/// 자연로그. `x`가 0 이하이거나 유한하지 않으면 `NaN`.
pub(crate) fn ln(x: f64) -> f64 {
    if x.is_nan() || x <= 0.0 || x.is_infinite() {
        return f64::NAN;
    }
    let mut x = x;
    let mut e: i64 = 0;
    if x < f64::MIN_POSITIVE {
        // 비정규 수는 2^54를 곱해 정규 수로 만든다.
        x *= 18_014_398_509_481_984.0;
        e -= 54;
    }
    let bits = x.to_bits();
    e += ((bits >> 52) & 0x7ff) as i64 - 1023;
    // 가수부만 남겨 [1, 2) 범위의 수로 만든다.
    let mut m = f64::from_bits((bits & 0x000f_ffff_ffff_ffff) | 0x3ff0_0000_0000_0000);
    if m > std::f64::consts::SQRT_2 {
        m *= 0.5;
        e += 1;
    }
    // ln m = 2 * atanh(z), z = (m - 1) / (m + 1), |z| <= 0.1716
    let z = (m - 1.0) / (m + 1.0);
    let z2 = z * z;
    let mut s = 1.0 / 23.0;
    let mut k = 21.0;
    while k >= 1.0 {
        s = s * z2 + 1.0 / k;
        k -= 2.0;
    }
    let ef = e as f64;
    (2.0 * z * s + ef * LN2_LO) + ef * LN2_HI
}

/// 지수 함수. 709보다 크면 무한대, -700보다 작으면 0을 돌려준다. `NaN`은 `NaN`.
pub(crate) fn exp(x: f64) -> f64 {
    if x.is_nan() {
        return f64::NAN;
    }
    if x > 709.0 {
        return f64::INFINITY;
    }
    if x < -700.0 {
        return 0.0;
    }
    let k = (x / std::f64::consts::LN_2).round();
    let r = (x - k * LN2_HI) - k * LN2_LO;
    // e^r, |r| <= 0.347: 테일러 급수 14차까지.
    let mut s = 1.0;
    let mut n = 14.0;
    while n >= 1.0 {
        s = 1.0 + s * r / n;
        n -= 1.0;
    }
    // 2^k를 비트로 만든다. k는 -1010 ~ 1023 범위라 지수 칸에 그대로 들어간다.
    let ki = k as i64;
    let scale = f64::from_bits(((ki + 1023) as u64) << 52);
    s * scale
}

#[cfg(test)]
mod tests {
    use super::*;

    fn close(a: f64, b: f64, tol: f64) -> bool {
        (a - b).abs() <= tol * (1.0 + b.abs())
    }

    #[test]
    fn sin_cos_matches_std() {
        let mut x = -7.0;
        while x <= 7.0 {
            let (s, c) = sin_cos(x);
            assert!(close(s, x.sin(), 1e-14), "sin({x}) = {s}");
            assert!(close(c, x.cos(), 1e-14), "cos({x}) = {c}");
            x += 0.013;
        }
        assert_eq!(sin_cos(0.0), (0.0, 1.0));
        assert!(sin_cos(f64::NAN).0.is_nan());
        assert!(sin_cos(f64::INFINITY).1.is_nan());
    }

    #[test]
    fn sin_52_degrees() {
        let (s, _) = sin_cos(deg_to_rad(52.0));
        assert!((s - 0.788_010_753_606_722).abs() < 1e-15);
    }

    #[test]
    fn ln_matches_std() {
        for &x in &[
            1e-300, 1e-20, 1e-5, 0.1, 0.5, 0.999, 1.0, 1.001, 1.5, 2.0, 2.75, 10.0, 12345.678,
            1e20, 1e300,
        ] {
            let v = ln(x);
            assert!(close(v, x.ln(), 1e-14), "ln({x}) = {v}");
        }
        assert_eq!(ln(1.0), 0.0);
        assert!(ln(0.0).is_nan());
        assert!(ln(-1.0).is_nan());
        assert!(ln(f64::NAN).is_nan());
        // 비정규 수
        let tiny = 1e-310;
        assert!(close(ln(tiny), tiny.ln(), 1e-13));
    }

    #[test]
    fn exp_matches_std() {
        let mut x = -40.0;
        while x <= 40.0 {
            let v = exp(x);
            assert!((v - x.exp()).abs() <= 1e-14 * x.exp(), "exp({x}) = {v}");
            x += 0.37;
        }
        assert_eq!(exp(0.0), 1.0);
        assert_eq!(exp(-1000.0), 0.0);
        assert!(exp(1000.0).is_infinite());
        assert!(exp(f64::NAN).is_nan());
    }
}
