//! 씨앗과 좌표만으로 정해지는 격자 잡음(그리기·grain 경계 휘기에 함께 쓴다).

use crate::rng::mix64;

/// 정수 격자점의 난수(-1 이상 1 미만). 씨앗과 좌표만으로 정해진다.
#[inline]
pub(crate) fn lattice(seed: u64, ix: i64, iy: i64) -> f64 {
    let h = mix64(
        seed ^ (ix as u64).wrapping_mul(0x9E37_79B9_7F4A_7C15)
            ^ (iy as u64).wrapping_mul(0xC2B2_AE3D_27D4_EB4F),
    );
    (h >> 11) as f64 * (2.0 / 9_007_199_254_740_992.0) - 1.0
}

/// 매끄러운 격자 잡음(값은 -1~1). 격자 간격은 1이다.
/// 기울기의 크기는 어디서나 3 이하다(격자 간격 1 기준).
#[inline]
pub(crate) fn value_noise(seed: u64, x: f64, y: f64) -> f64 {
    let fx = x.floor();
    let fy = y.floor();
    let tx = x - fx;
    let ty = y - fy;
    let sx = tx * tx * (3.0 - 2.0 * tx);
    let sy = ty * ty * (3.0 - 2.0 * ty);
    let ix = fx as i64;
    let iy = fy as i64;
    let a = lattice(seed, ix, iy);
    let b = lattice(seed, ix + 1, iy);
    let c = lattice(seed, ix, iy + 1);
    let d = lattice(seed, ix + 1, iy + 1);
    let top = a + (b - a) * sx;
    let bottom = c + (d - c) * sx;
    top + (bottom - top) * sy
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn value_noise_is_smooth_and_bounded() {
        let mut prev = value_noise(7, 0.0, 0.3);
        let mut x = 0.0;
        let (mut lo, mut hi) = (f64::INFINITY, f64::NEG_INFINITY);
        while x < 50.0 {
            x += 0.01;
            let v = value_noise(7, x, 0.3);
            assert!((-1.0..=1.0).contains(&v));
            assert!((v - prev).abs() < 0.05, "x={x}: {prev} -> {v}");
            prev = v;
            lo = lo.min(v);
            hi = hi.max(v);
        }
        assert!(lo < -0.5 && hi > 0.5);
        assert_eq!(value_noise(7, 3.25, -1.5), value_noise(7, 3.25, -1.5));
        assert_ne!(value_noise(7, 3.25, -1.5), value_noise(8, 3.25, -1.5));
    }
}
