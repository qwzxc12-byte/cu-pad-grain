//! 표준 정규분포: 누적분포, 위쪽 꼬리 확률, 분위수.
//!
//! # 계산 방법
//! - 누적분포·꼬리: `|z| < 1.5`에서는 급수 `Φ(z) - 1/2 = φ(z)(z + z³/3 + z⁵/(3·5) + …)`,
//!   그보다 크면 Laplace 연분수 `Q(z) = φ(z) / (z + 1/(z + 2/(z + 3/(z + …))))`.
//!   꼬리 확률을 직접 계산하므로 1e-300 같은 작은 값도 상대 오차를 유지한다.
//! - 분위수: Wichura(1988), "Algorithm AS 241: The Percentage Points of the Normal Distribution",
//!   Applied Statistics 37(3), 477-484의 PPND16 유리 근사. 계수는 논문에 실린 값 그대로다.
//!
//! # 정확도 (tools/gen_stats_reference.py가 만든 고정밀 기준과 비교, tests/reference.rs)
//! - 누적분포·꼬리: 상대 오차 약 1e-14 이하(|z| <= 37).
//! - 분위수: 상대 오차 약 1e-15 이하(꼬리 확률 1e-300 이상).

use crate::error::StatsError;
use crate::special::INV_SQRT_2PI;

/// 급수와 연분수를 나누는 경계.
const SERIES_MAX_Z: f64 = 1.5;
/// 이보다 크면 위쪽 꼬리 확률이 f64로 0이다.
const SF_ZERO_Z: f64 = 38.6;
/// Laplace 연분수 반복 상한(z = 1.5에서 190번쯤 돈다).
const LAPLACE_MAX_ITER: usize = 2000;

/// 표준 정규 밀도 φ(z). `z²`의 반올림 오차를 fma로 되살려 먼 꼬리에서도 상대 오차를 유지한다.
fn norm_pdf(z: f64) -> f64 {
    let e = z * z;
    if e > 1500.0 {
        return 0.0;
    }
    let lo = z.mul_add(z, -e);
    INV_SQRT_2PI * (-0.5 * e).exp() * (1.0 - 0.5 * lo)
}

/// P(0 < Z < z), `0 <= z < 1.5`.
fn norm_central_series(z: f64) -> f64 {
    let z2 = z * z;
    let mut term = z;
    let mut sum = z;
    for k in 1..200 {
        term *= z2 / (2 * k + 1) as f64;
        sum += term;
        if term <= 1e-17 * sum {
            break;
        }
    }
    norm_pdf(z) * sum
}

/// Laplace 연분수 `z + 1/(z + 2/(z + 3/(z + …)))`의 값(z >= 1.5). 수정 Lentz 방법.
fn laplace_cf(z: f64) -> f64 {
    let mut f = z;
    let mut c = z;
    let mut d = 0.0_f64;
    let mut k = 1.0_f64;
    let mut near = 0_u32;
    for _ in 0..LAPLACE_MAX_ITER {
        // z > 0, k > 0이므로 분모는 늘 양수다.
        d = 1.0 / (z + k * d);
        c = z + k / c;
        let delta = c * d;
        f *= delta;
        let gap = (delta - 1.0).abs();
        if gap <= 1.2e-16 {
            break;
        }
        if gap <= 9.0e-16 {
            near += 1;
            if near >= 4 {
                break;
            }
        } else {
            near = 0;
        }
        k += 1.0;
    }
    f
}

/// P(Z > z), `z >= 0`.
fn norm_sf_nonneg(z: f64) -> f64 {
    if z < SERIES_MAX_Z {
        0.5 - norm_central_series(z)
    } else if z >= SF_ZERO_Z {
        0.0
    } else {
        norm_pdf(z) / laplace_cf(z)
    }
}

/// P(Z > z). NaN이 아닌 값이어야 한다(검사하지 않는 내부용).
pub(crate) fn norm_sf_raw(z: f64) -> f64 {
    if z >= 0.0 {
        norm_sf_nonneg(z)
    } else {
        1.0 - norm_sf_nonneg(-z)
    }
}

// AS 241 (PPND16)의 계수. 논문에 실린 20자리 값을 그대로 적었다.
#[allow(clippy::excessive_precision)]
mod as241 {
    pub(super) const A: [f64; 8] = [
        3.387_132_872_796_366_608_0E0,
        1.331_416_678_917_843_774_5E+2,
        1.971_590_950_306_551_442_7E+3,
        1.373_169_376_550_946_112_5E+4,
        4.592_195_393_154_987_145_7E+4,
        6.726_577_092_700_870_085_3E+4,
        3.343_057_558_358_812_810_5E+4,
        2.509_080_928_730_122_672_7E+3,
    ];
    pub(super) const B: [f64; 8] = [
        1.0,
        4.231_333_070_160_091_125_2E+1,
        6.871_870_074_920_579_083_0E+2,
        5.394_196_021_424_751_107_7E+3,
        2.121_379_430_158_659_586_7E+4,
        3.930_789_580_009_271_061_0E+4,
        2.872_908_573_572_194_267_4E+4,
        5.226_495_278_852_854_561_0E+3,
    ];
    pub(super) const C: [f64; 8] = [
        1.423_437_110_749_683_577_34E0,
        4.630_337_846_156_545_295_90E0,
        5.769_497_221_460_691_405_50E0,
        3.647_848_324_763_204_605_04E0,
        1.270_458_252_452_368_382_58E0,
        2.417_807_251_774_506_117_70E-1,
        2.272_384_498_926_918_458_33E-2,
        7.745_450_142_783_414_076_40E-4,
    ];
    pub(super) const D: [f64; 8] = [
        1.0,
        2.053_191_626_637_758_821_87E0,
        1.676_384_830_183_803_849_40E0,
        6.897_673_349_851_000_045_50E-1,
        1.481_039_764_274_800_745_90E-1,
        1.519_866_656_361_645_719_66E-2,
        5.475_938_084_995_344_946_00E-4,
        1.050_750_071_644_416_843_24E-9,
    ];
    pub(super) const E: [f64; 8] = [
        6.657_904_643_501_103_777_20E0,
        5.463_784_911_164_114_369_90E0,
        1.784_826_539_917_291_335_80E0,
        2.965_605_718_285_048_912_30E-1,
        2.653_218_952_657_612_309_30E-2,
        1.242_660_947_388_078_438_60E-3,
        2.711_555_568_743_487_578_15E-5,
        2.010_334_399_292_288_132_65E-7,
    ];
    pub(super) const F: [f64; 8] = [
        1.0,
        5.998_322_065_558_879_376_90E-1,
        1.369_298_809_227_358_053_10E-1,
        1.487_536_129_085_061_485_25E-2,
        7.868_691_311_456_132_591_00E-4,
        1.846_318_317_510_054_681_80E-5,
        1.421_511_758_316_445_888_70E-7,
        2.044_263_103_389_939_785_64E-15,
    ];
}

/// 다항식 `c[0] + c[1] r + c[2] r² + …`(Horner).
fn poly(coef: &[f64], r: f64) -> f64 {
    coef.iter().rev().fold(0.0, |s, &c| s * r + c)
}

/// 가운데 확률 `P(0 < Z < z) = d`인 점(`z >= 0`). `0 <= d <= 0.425`여야 한다(검사하지 않는 내부용).
pub(crate) fn norm_central_quantile(d: f64) -> f64 {
    let r = 0.180_625 - d * d;
    d * poly(&as241::A, r) / poly(&as241::B, r)
}

/// 위쪽 꼬리 확률이 `q`인 점(`z >= 0`). `0 < q <= 0.5`여야 한다(검사하지 않는 내부용).
pub(crate) fn norm_upper_quantile(q: f64) -> f64 {
    let d = 0.5 - q;
    if d <= 0.425 {
        return norm_central_quantile(d);
    }
    let r = (-q.ln()).sqrt();
    if r <= 5.0 {
        let r = r - 1.6;
        poly(&as241::C, r) / poly(&as241::D, r)
    } else {
        let r = r - 5.0;
        poly(&as241::E, r) / poly(&as241::F, r)
    }
}

/// NaN이면 오류를 만든다.
fn check_not_nan(name: &'static str, value: f64) -> Result<(), StatsError> {
    if value.is_nan() {
        Err(StatsError::InvalidParam {
            name,
            value,
            expected: "숫자여야 합니다(NaN은 안 됩니다).",
        })
    } else {
        Ok(())
    }
}

/// 표준 정규분포의 누적분포 Φ(z) = P(Z <= z).
///
/// - 받는 값: NaN이 아닌 `z`(±무한대는 받는다).
/// - 돌려주는 값: 0과 1 사이의 확률. 왼쪽 꼬리의 아주 작은 값도 상대 오차를 유지한다.
/// - 오류: `z`가 NaN이면 `InvalidParam`.
pub fn norm_cdf(z: f64) -> Result<f64, StatsError> {
    check_not_nan("z", z)?;
    Ok(norm_sf_raw(-z))
}

/// 표준 정규분포의 위쪽 꼬리 확률 P(Z > z) = 1 - Φ(z).
///
/// - 받는 값: NaN이 아닌 `z`(±무한대는 받는다).
/// - 돌려주는 값: 0과 1 사이의 확률. `1 - norm_cdf(z)`와 달리 작은 값에서 자릿수를 잃지 않는다.
/// - 오류: `z`가 NaN이면 `InvalidParam`.
pub fn norm_sf(z: f64) -> Result<f64, StatsError> {
    check_not_nan("z", z)?;
    Ok(norm_sf_raw(z))
}

/// 표준 정규분포의 분위수: Φ(z) = p인 `z`.
///
/// - 받는 값: `0 < p < 1`.
/// - 돌려주는 값: 분위수 `z`(예: p = 0.975이면 1.959963984540054).
/// - 오류: `p`가 0 이하, 1 이상이거나 NaN이면 `InvalidParam`.
pub fn norm_quantile(p: f64) -> Result<f64, StatsError> {
    if !(p > 0.0 && p < 1.0) {
        return Err(StatsError::InvalidParam {
            name: "p",
            value: p,
            expected: "확률은 0보다 크고 1보다 작아야 합니다.",
        });
    }
    Ok(if p < 0.5 {
        -norm_upper_quantile(p)
    } else {
        norm_upper_quantile(1.0 - p)
    })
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
    fn cdf_known_values() {
        assert_eq!(norm_cdf(0.0).unwrap(), 0.5);
        assert!(rel(norm_cdf(1.0).unwrap(), 0.841_344_746_068_542_9) < 4e-16);
        assert!(rel(norm_cdf(-3.0).unwrap(), 0.001_349_898_031_630_094_6) < 4e-15);
        assert!(rel(norm_sf(10.0).unwrap(), 7.619_853_024_160_527e-24) < 1e-14);
        assert!(rel(norm_cdf(1.959_963_984_540_054).unwrap(), 0.975) < 4e-16);
        assert_eq!(norm_cdf(f64::INFINITY).unwrap(), 1.0);
        assert_eq!(norm_cdf(f64::NEG_INFINITY).unwrap(), 0.0);
        assert_eq!(norm_sf(f64::INFINITY).unwrap(), 0.0);
        assert_eq!(norm_sf(40.0).unwrap(), 0.0);
        assert!(norm_cdf(f64::NAN).is_err());
        assert!(norm_sf(f64::NAN).is_err());
    }

    #[test]
    fn cdf_is_monotone_and_symmetric() {
        let mut prev = 0.0;
        for i in -800..=800 {
            let z = i as f64 / 100.0;
            let p = norm_cdf(z).unwrap();
            assert!(p >= prev, "z={z}");
            prev = p;
            // Φ(z) + Φ(-z) = 1, Q(z) = Φ(-z)
            assert!((p + norm_cdf(-z).unwrap() - 1.0).abs() <= 2.3e-16, "z={z}");
            assert_eq!(norm_sf(z).unwrap(), norm_cdf(-z).unwrap());
        }
    }

    #[test]
    fn cdf_is_continuous_across_method_boundary() {
        // 급수와 연분수가 바뀌는 z = 1.5 양쪽 값이 이어진다.
        let below = norm_sf(1.5 - 1e-12).unwrap();
        let at = norm_sf(1.5).unwrap();
        let above = norm_sf(1.5 + 1e-12).unwrap();
        assert!(below > at && at > above);
        assert!(rel(below, at) < 1e-11 && rel(above, at) < 1e-11);
        assert!(rel(at, 0.066_807_201_268_858_06) < 2e-15);
    }

    #[test]
    fn quantile_known_values() {
        assert_eq!(norm_quantile(0.5).unwrap(), 0.0);
        assert!(rel(norm_quantile(0.975).unwrap(), 1.959_963_984_540_054) < 1e-15);
        assert!(rel(norm_quantile(0.9).unwrap(), 1.281_551_565_544_600_4) < 1e-15);
        assert!(rel(norm_quantile(0.995).unwrap(), 2.575_829_303_548_900_4) < 1e-15);
        assert!(rel(norm_quantile(1e-10).unwrap(), -6.361_340_902_404_056) < 1e-15);
        assert_eq!(norm_quantile(0.3).unwrap(), -norm_quantile(0.7).unwrap());
        for bad in [0.0, 1.0, -0.5, 1.5, f64::NAN] {
            assert!(norm_quantile(bad).is_err(), "p={bad}");
        }
    }

    #[test]
    fn quantile_inverts_cdf() {
        // 세 구간(가운데, 꼬리, 먼 꼬리)을 모두 지난다.
        for &q in &[
            0.5, 0.49, 0.3, 0.08, 0.07, 0.01, 1e-5, 1e-10, 1e-11, 1e-12, 1e-50, 1e-200, 1e-300,
        ] {
            let z = norm_upper_quantile(q);
            assert!(rel(norm_sf_raw(z), q) < 5e-13, "q={q} z={z}");
        }
    }
}
