//! 감마·베타 계열 특수 함수: ln Γ, ln B, 정규화 불완전 베타 함수 I_x(a, b).
//!
//! # 계산 방법
//! - **ln Γ(x)**: `x >= 10`이면 Stirling 급수(10항), 작은 `x`는 점화식 `Γ(x+1) = xΓ(x)`로 밀어 올린다.
//! - **ln B(a, b)**: 큰 인수에서 ln Γ끼리 빼면 자릿수를 잃으므로, Stirling 식을 미리 정리해
//!   큰 항이 서로 지워진 꼴로 계산한다.
//! - **I_x(a, b)**: DiDonato·Morris(1992, ACM TOMS 18권 "Algorithm 708")가 쓴 연분수 전개(BFRAC)를
//!   수정 Lentz 방법으로 더한다. 앞에 곱하는 `x^a y^b / B(a, b)`는 `a`, `b`가 모두 크면 같은 논문의
//!   BRCOMP 식(Stirling 보정)으로 계산한다. 식은 논문을 따랐고 코드는 새로 썼다.
//!
//! 불완전 베타 함수는 안에서 `x`와 `y = 1 - x`를 **둘 다** 받는다. t 분포처럼 `x`가 1에 아주
//! 가까운 경우 `1 - x`를 다시 계산하면 자릿수를 잃기 때문이다.
//!
//! # 정확도 (tools/gen_stats_reference.py의 고정밀 기준과 비교)
//! - ln Γ, ln B: 절대 오차 약 6e-15 이하(값이 1보다 크면 상대 오차 기준).
//! - I_x(a, b): 직접 계산하는 쪽(평균 `a/(a+b)`에서 먼 쪽 꼬리)의 상대 오차 약 1e-13 이하.
//!   값이 아주 작으면 `exp(ln …)` 꼴 계산 탓에 상대 오차가 `|ln I| × 1.1e-16`쯤으로 늘어난다.
//!   반대쪽은 1에서 빼서 얻으므로 절대 오차가 직접 계산한 쪽의 절대 오차와 같다(약 1e-14 이하).
//!   `a`나 `b`가 1보다 훨씬 작아 분포가 한쪽으로 몰린 경우에는 작은 쪽 값이 "1에서 뺀 값"이 될 수
//!   있고, 그때 작은 쪽의 상대 오차는 `1e-16 / 값`쯤이다(값이 1e-4이면 1e-12).
//! - `a + b`가 크고 `x`가 평균 근처이면 결과가 `x`의 마지막 자리에도 민감하다(문제 자체의 성질).
//!   `a = b = 1e5`에서 약 5e-14다.

use crate::error::StatsError;

/// ln √(2π).
const LN_SQRT_2PI: f64 = 0.918_938_533_204_672_8;
/// 1 / √(2π).
pub(crate) const INV_SQRT_2PI: f64 = 0.398_942_280_401_432_7;

/// Stirling 급수를 바로 쓰는 가장 작은 인수.
const STIRLING_MIN: f64 = 10.0;

/// Stirling 급수의 계수 `B_2k / (2k(2k-1))`, k = 1..10.
const STIRLING_COEF: [f64; 10] = [
    1.0 / 12.0,
    -1.0 / 360.0,
    1.0 / 1260.0,
    -1.0 / 1680.0,
    1.0 / 1188.0,
    -691.0 / 360_360.0,
    1.0 / 156.0,
    -3617.0 / 122_400.0,
    43_867.0 / 244_188.0,
    -174_611.0 / 125_400.0,
];

/// 연분수 반복 횟수 상한. `a`, `b`가 1e10 안팎이고 `x`가 평균 근처일 때 1만 번 남짓 돈다.
const CF_MAX_ITER: usize = 1_000_000;
/// 연분수의 마지막 곱이 1과 이만큼 안에 들면 수렴으로 본다.
const CF_EPS_STRICT: f64 = 1.2e-16;
/// 반올림 잡음 수준. 이 안에서 4번 연달아 머물면 수렴으로 본다.
const CF_EPS_NOISE: f64 = 9.0e-16;
/// Lentz 방법에서 0으로 나누지 않게 넣는 아주 작은 값.
const CF_TINY: f64 = 1e-300;

/// `ln Γ(z) - [(z - 1/2) ln z - z + ln √(2π)]` (z >= 10). 잘라낸 나머지는 1e-18보다 작다.
fn stirling_corr(z: f64) -> f64 {
    let w = 1.0 / (z * z);
    let mut s = 0.0;
    for &c in STIRLING_COEF.iter().rev() {
        s = s * w + c;
    }
    s / z
}

/// ln Γ(z). `z`는 0보다 큰 유한한 값이어야 한다(검사하지 않는 내부용).
pub(crate) fn ln_gamma_pos(z: f64) -> f64 {
    let mut z = z;
    let mut prod = 1.0_f64;
    let mut shifted = false;
    while z < STIRLING_MIN {
        prod *= z;
        z += 1.0;
        shifted = true;
    }
    let r = (z - 0.5) * z.ln() - z + LN_SQRT_2PI + stirling_corr(z);
    if shifted { r - prod.ln() } else { r }
}

/// ln B(a, b) = ln Γ(a) + ln Γ(b) - ln Γ(a+b). `a`, `b`는 0보다 큰 유한한 값(검사하지 않는 내부용).
pub(crate) fn ln_beta_pos(a: f64, b: f64) -> f64 {
    let (a, b) = if a > b { (b, a) } else { (a, b) };
    if a >= STIRLING_MIN {
        // 둘 다 크다: ln B = -½ ln b + ln√(2π) + 보정 + (a-½) ln(a/(a+b)) - b ln(1 + a/b)
        let h = a / b;
        let c = h / (1.0 + h);
        let u = -(a - 0.5) * c.ln();
        let v = b * h.ln_1p();
        return (-0.5 * b.ln() + LN_SQRT_2PI + bcorr(a, b)) - u - v;
    }
    if b >= STIRLING_MIN {
        // 한쪽만 크다: ln Γ(a) + [ln Γ(b) - ln Γ(a+b)]
        let w = stirling_corr(b) - stirling_corr(a + b);
        let u = (b + (a - 0.5)) * (a / b).ln_1p();
        let v = a * (b.ln() - 1.0);
        return ln_gamma_pos(a) + ((w - u) - v);
    }
    ln_gamma_pos(a) + ln_gamma_pos(b) - ln_gamma_pos(a + b)
}

/// Stirling 보정의 조합 `δ(a) + δ(b) - δ(a+b)` (a, b >= 10).
fn bcorr(a: f64, b: f64) -> f64 {
    stirling_corr(a) + stirling_corr(b) - stirling_corr(a + b)
}

/// `e - ln(1 + e)`. `e`가 0에 가까워도 자릿수를 잃지 않는다(e > -1).
fn rlog1(e: f64) -> f64 {
    if !(-0.6..=0.6).contains(&e) {
        return e - e.ln_1p();
    }
    // ln(1+e) = 2(r + r³/3 + r⁵/5 + …), r = e/(e+2) 이므로
    // e - ln(1+e) = r·(e - 2r²·Σ r^(2k)/(2k+3)).
    let r = e / (e + 2.0);
    let r2 = r * r;
    let mut sum = 0.0;
    let mut term = 1.0;
    for k in 0..64 {
        let add = term / (2 * k + 3) as f64;
        sum += add;
        if add <= 1e-17 * sum {
            break;
        }
        term *= r2;
    }
    r * (e - 2.0 * r2 * sum)
}

/// `x^a y^b / B(a, b)` (y = 1 - x). `x`, `y`는 0과 1 사이, `a`, `b`는 양수.
fn power_terms(a: f64, b: f64, x: f64, y: f64) -> f64 {
    if x <= 0.0 || y <= 0.0 {
        return 0.0;
    }
    if a.min(b) >= STIRLING_MIN {
        // 둘 다 크다: √(ab/(2π(a+b))) · exp(-(a·φ(-λ/a) + b·φ(λ/b))) · exp(-보정), φ(u) = u - ln(1+u)
        let (x0, y0, lambda) = if a > b {
            let h = b / a;
            (1.0 / (1.0 + h), h / (1.0 + h), (a + b) * y - b)
        } else {
            let h = a / b;
            (h / (1.0 + h), 1.0 / (1.0 + h), a - (a + b) * x)
        };
        let e = -lambda / a;
        let u = if e.abs() <= 0.6 {
            rlog1(e)
        } else {
            e - (x / x0).ln()
        };
        let e = lambda / b;
        let v = if e.abs() <= 0.6 {
            rlog1(e)
        } else {
            e - (y / y0).ln()
        };
        return INV_SQRT_2PI * (b * x0).sqrt() * (-(a * u + b * v)).exp() * (-bcorr(a, b)).exp();
    }
    // 1에 가까운 쪽의 로그는 반대쪽 값으로 계산해야 정확하다.
    let ln_x = if x <= 0.5 { x.ln() } else { (-y).ln_1p() };
    let ln_y = if y <= 0.5 { y.ln() } else { (-x).ln_1p() };
    (a * ln_x + b * ln_y - ln_beta_pos(a, b)).exp()
}

/// DiDonato·Morris 연분수의 값 `F`. `I_x(a, b) = [x^a y^b / B(a, b)] / F`.
/// `lambda = a·y - b·x >= 0`(x가 평균 a/(a+b)보다 작거나 같음)일 때 쓴다.
fn beta_cf(a: f64, b: f64, x: f64, y: f64, lambda: f64) -> Result<f64, StatsError> {
    let no_conv = StatsError::NoConvergence {
        what: "불완전 베타 함수의 연분수",
    };
    let y_plus_1 = 1.0 + y;
    let x2 = x * x;
    let mut f = a * (lambda + 1.0) / (a + 1.0);
    if f == 0.0 {
        f = CF_TINY;
    }
    let mut c = f;
    let mut d = 0.0_f64;
    let mut m = 1.0_f64;
    let mut near = 0_u32;
    for _ in 0..CF_MAX_ITER {
        let s = a + 2.0 * m - 1.0;
        // 큰 a에서 넘치지 않게 비율끼리 먼저 곱한다.
        let alpha = ((a + m - 1.0) / s) * ((a + b + m - 1.0) / s) * m * (b - m) * x2;
        let beta = m + m * (b - m) * x / s + (a + m) * (lambda + 1.0 + m * y_plus_1) / (s + 2.0);
        d = beta + alpha * d;
        if d == 0.0 {
            d = CF_TINY;
        }
        c = beta + alpha / c;
        if c == 0.0 {
            c = CF_TINY;
        }
        d = 1.0 / d;
        let delta = c * d;
        f *= delta;
        if !f.is_finite() {
            return Err(no_conv);
        }
        let gap = (delta - 1.0).abs();
        if gap <= CF_EPS_STRICT {
            return Ok(f);
        }
        if gap <= CF_EPS_NOISE {
            near += 1;
            if near >= 4 {
                return Ok(f);
            }
        } else {
            near = 0;
        }
        m += 1.0;
    }
    Err(no_conv)
}

/// `(I_x(a, b), 1 - I_x(a, b))`. `y`는 `1 - x`를 따로 정확히 계산한 값이다.
///
/// 평균 `a/(a+b)`보다 왼쪽이면 `I_x`를, 오른쪽이면 `1 - I_x`를 연분수로 직접 계산하고 나머지는
/// 1에서 뺀다. `a`, `b`는 0보다 큰 유한한 값, `x`, `y`는 0과 1 사이여야 한다(검사하지 않는 내부용).
pub(crate) fn inc_beta_pair(a: f64, b: f64, x: f64, y: f64) -> Result<(f64, f64), StatsError> {
    if x <= 0.0 {
        return Ok((0.0, 1.0));
    }
    if y <= 0.0 {
        return Ok((1.0, 0.0));
    }
    let lambda = a * y - b * x;
    if lambda >= 0.0 {
        let p = (power_terms(a, b, x, y) / beta_cf(a, b, x, y, lambda)?).clamp(0.0, 1.0);
        Ok((p, 1.0 - p))
    } else {
        let q = (power_terms(b, a, y, x) / beta_cf(b, a, y, x, -lambda)?).clamp(0.0, 1.0);
        Ok((1.0 - q, q))
    }
}

/// 양수이고 유한한지 검사한다.
fn check_positive(name: &'static str, value: f64) -> Result<(), StatsError> {
    if value > 0.0 && value.is_finite() {
        Ok(())
    } else {
        Err(StatsError::InvalidParam {
            name,
            value,
            expected: "0보다 큰 유한한 수여야 합니다.",
        })
    }
}

/// `x`가 0과 1 사이(양 끝 포함)인지 검사한다.
fn check_unit(value: f64) -> Result<(), StatsError> {
    if (0.0..=1.0).contains(&value) {
        Ok(())
    } else {
        Err(StatsError::InvalidParam {
            name: "x",
            value,
            expected: "0 이상 1 이하여야 합니다.",
        })
    }
}

/// 감마 함수의 자연로그 ln Γ(x).
///
/// - 받는 값: `x > 0`인 유한한 수.
/// - 돌려주는 값: ln Γ(x). 절대 오차 약 4e-15 이하(값이 크면 상대 오차 2e-16 수준).
/// - 오류: `x`가 0 이하이거나 유한하지 않으면 `InvalidParam`, 결과가 f64를 넘으면 `Overflow`.
pub fn ln_gamma(x: f64) -> Result<f64, StatsError> {
    check_positive("x", x)?;
    let r = ln_gamma_pos(x);
    if r.is_finite() {
        Ok(r)
    } else {
        Err(StatsError::Overflow { what: "ln Γ" })
    }
}

/// 베타 함수의 자연로그 ln B(a, b).
///
/// - 받는 값: `a > 0`, `b > 0`인 유한한 수.
/// - 돌려주는 값: ln B(a, b). 인수가 커도(예: a = 0.5, b = 5e5) 자릿수를 잃지 않는다.
/// - 오류: 인수가 0 이하이거나 유한하지 않으면 `InvalidParam`, 결과가 f64를 넘으면 `Overflow`.
pub fn ln_beta(a: f64, b: f64) -> Result<f64, StatsError> {
    check_positive("a", a)?;
    check_positive("b", b)?;
    let r = ln_beta_pos(a, b);
    if r.is_finite() {
        Ok(r)
    } else {
        Err(StatsError::Overflow { what: "ln B" })
    }
}

/// 정규화 불완전 베타 함수 I_x(a, b) = B(x; a, b) / B(a, b).
///
/// - 받는 값: `a > 0`, `b > 0`인 유한한 수와 `0 <= x <= 1`.
/// - 돌려주는 값: 0과 1 사이의 값. 모수 (a, b)인 베타 분포의 누적분포 P(X <= x)와 같다.
/// - 오류: 인수가 범위를 벗어나면 `InvalidParam`, 연분수가 수렴하지 않으면 `NoConvergence`
///   (`a`, `b`가 1e12보다 훨씬 크고 `x`가 평균 근처일 때만 생긴다).
///
/// 값이 1에 가까워 `1 - I_x`가 필요하면 [`inc_beta_upper`]를 쓴다(자릿수를 잃지 않는다).
pub fn inc_beta(a: f64, b: f64, x: f64) -> Result<f64, StatsError> {
    check_positive("a", a)?;
    check_positive("b", b)?;
    check_unit(x)?;
    Ok(inc_beta_pair(a, b, x, 1.0 - x)?.0)
}

/// 정규화 불완전 베타 함수의 나머지 `1 - I_x(a, b)`.
///
/// - 받는 값, 오류: [`inc_beta`]와 같다.
/// - 돌려주는 값: 0과 1 사이의 값. 베타 분포의 위쪽 꼬리 P(X > x)와 같고, 아주 작은 값도
///   상대 오차를 유지한다.
pub fn inc_beta_upper(a: f64, b: f64, x: f64) -> Result<f64, StatsError> {
    check_positive("a", a)?;
    check_positive("b", b)?;
    check_unit(x)?;
    Ok(inc_beta_pair(a, b, x, 1.0 - x)?.1)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn close(got: f64, want: f64, tol: f64) -> bool {
        (got - want).abs() <= tol * want.abs().max(1.0)
    }

    #[test]
    fn ln_gamma_known_values() {
        // Γ(1) = Γ(2) = 1, Γ(5) = 24, Γ(1/2) = √π, Γ(11) = 10!
        assert!(ln_gamma(1.0).unwrap().abs() < 5e-15);
        assert!(ln_gamma(2.0).unwrap().abs() < 5e-15);
        assert!(close(ln_gamma(5.0).unwrap(), 24.0_f64.ln(), 5e-15));
        assert!(close(
            ln_gamma(0.5).unwrap(),
            0.5 * std::f64::consts::PI.ln(),
            5e-15
        ));
        assert!(close(ln_gamma(11.0).unwrap(), 3_628_800.0_f64.ln(), 5e-16));
        // 점화식: ln Γ(x+1) = ln Γ(x) + ln x
        for &x in &[1e-8, 0.3, 2.7, 9.99, 10.0, 57.5, 1e4, 1e9] {
            let lhs = ln_gamma(x + 1.0).unwrap();
            let rhs = ln_gamma(x).unwrap() + x.ln();
            assert!(close(lhs, rhs, 8e-15), "x={x}: {lhs} vs {rhs}");
        }
    }

    #[test]
    fn ln_gamma_rejects_bad_input() {
        for bad in [0.0, -1.0, f64::NAN, f64::INFINITY, f64::NEG_INFINITY] {
            assert!(
                matches!(ln_gamma(bad), Err(StatsError::InvalidParam { .. })),
                "x={bad}"
            );
        }
        assert!(matches!(ln_gamma(1e306), Err(StatsError::Overflow { .. })));
    }

    #[test]
    fn ln_beta_closed_forms() {
        // B(1, b) = 1/b, B(2, b) = 1/(b(b+1)), B(1/2, 1/2) = π
        for &b in &[0.3, 1.0, 7.5, 12.0, 1e3, 1e5, 5e5, 1e9] {
            assert!(close(ln_beta(1.0, b).unwrap(), -b.ln(), 1.5e-14), "b={b}");
            assert!(close(ln_beta(b, 1.0).unwrap(), -b.ln(), 1.5e-14), "b={b}");
            let want = -(b.ln() + (b + 1.0).ln());
            assert!(close(ln_beta(2.0, b).unwrap(), want, 1.5e-14), "b={b}");
        }
        assert!(close(
            ln_beta(0.5, 0.5).unwrap(),
            std::f64::consts::PI.ln(),
            1.5e-14
        ));
        // 큰 인수: B(a, a+1) = B(a, a)/2
        for &a in &[15.0, 400.0, 1e6] {
            let lhs = ln_beta(a, a + 1.0).unwrap();
            let rhs = ln_beta(a, a).unwrap() - 2.0_f64.ln();
            assert!(close(lhs, rhs, 4e-15), "a={a}");
        }
    }

    #[test]
    fn ln_beta_rejects_bad_input() {
        assert!(ln_beta(0.0, 1.0).is_err());
        assert!(ln_beta(1.0, -2.0).is_err());
        assert!(ln_beta(f64::NAN, 1.0).is_err());
        assert!(ln_beta(1.0, f64::INFINITY).is_err());
    }

    #[test]
    fn rlog1_matches_direct_formula() {
        for &e in &[-0.6, -0.3, -1e-3, 0.0, 1e-9, 1e-3, 0.01, 0.25, 0.6] {
            let got = rlog1(e);
            // 아주 작은 e에서는 급수 e²/2 - e³/3 + e⁴/4 …(잘라낸 나머지 2e⁵/7 이하),
            // 그보다 크면 직접 식(자릿수를 조금 잃으므로 허용 오차를 넓힌다).
            let (want, tol) = if e.abs() <= 2e-3 {
                (
                    e * e * (0.5 - e * (1.0 / 3.0 - e * (0.25 - e * (0.2 - e / 6.0)))),
                    4e-15,
                )
            } else {
                (e - e.ln_1p(), 1e-13)
            };
            assert!(
                (got - want).abs() <= tol * want.abs(),
                "e={e}: {got} vs {want}"
            );
        }
        assert!(close(rlog1(3.0), 3.0 - 4.0_f64.ln(), 1e-15));
        assert!(close(rlog1(-0.9), -0.9 - 0.1_f64.ln(), 1e-15));
    }

    #[test]
    fn inc_beta_closed_forms() {
        for &x in &[0.0, 1e-9, 0.01, 0.2, 0.5, 0.77, 0.999, 1.0] {
            // I_x(1, 1) = x, I_x(a, 1) = x^a, I_x(1, b) = 1 - (1-x)^b
            assert!(close(inc_beta(1.0, 1.0, x).unwrap(), x, 4e-15), "x={x}");
            assert!(
                close(inc_beta(3.0, 1.0, x).unwrap(), x * x * x, 4e-15),
                "x={x}"
            );
            let want = 1.0 - (1.0 - x).powi(4);
            assert!(close(inc_beta(1.0, 4.0, x).unwrap(), want, 4e-15), "x={x}");
            // I_x(1/2, 1/2) = (2/π) asin(√x)
            let want = 2.0 / std::f64::consts::PI * x.sqrt().asin();
            assert!(close(inc_beta(0.5, 0.5, x).unwrap(), want, 6e-15), "x={x}");
        }
        // I_x(2, 3) = 6x² - 8x³ + 3x⁴
        let x = 0.3_f64;
        let want = 6.0 * x.powi(2) - 8.0 * x.powi(3) + 3.0 * x.powi(4);
        assert!(close(inc_beta(2.0, 3.0, x).unwrap(), want, 4e-15));
    }

    #[test]
    fn inc_beta_symmetry_and_complement() {
        for &(a, b, x) in &[
            (0.5, 0.5, 0.3),
            (2.5, 7.0, 0.2),
            (30.0, 40.0, 0.4),
            (500.0, 0.5, 0.99),
            (1e4, 2e4, 0.33),
            (0.2, 12.0, 0.01),
        ] {
            let p = inc_beta(a, b, x).unwrap();
            let q = inc_beta_upper(a, b, x).unwrap();
            assert!((p + q - 1.0).abs() <= 4e-16, "a={a} b={b} x={x}");
            // I_x(a, b) = 1 - I_{1-x}(b, a)
            let mirrored = inc_beta_upper(b, a, 1.0 - x).unwrap();
            assert!(
                close(p, mirrored, 1e-13),
                "a={a} b={b} x={x}: {p} vs {mirrored}"
            );
            assert!((0.0..=1.0).contains(&p));
        }
    }

    #[test]
    fn inc_beta_small_tail_keeps_relative_accuracy() {
        // I_x(a, 1) = x^a 가 아주 작아도 정확하다.
        let p = inc_beta(40.0, 1.0, 1e-5).unwrap();
        assert!(close(p / 1e-200, 1.0, 1e-13), "p={p}");
        // 위쪽 꼬리: 1 - I_x(1, b) = (1-x)^b
        let q = inc_beta_upper(1.0, 300.0, 0.9).unwrap();
        assert!(close(q / 1e-300, 1.0, 1e-13), "q={q}");
    }

    #[test]
    fn inc_beta_is_monotone_in_x() {
        let mut prev = 0.0;
        for i in 0..=200 {
            let x = i as f64 / 200.0;
            let p = inc_beta(2.3, 4.1, x).unwrap();
            assert!(p >= prev, "x={x}");
            prev = p;
        }
        assert_eq!(inc_beta(2.3, 4.1, 0.0).unwrap(), 0.0);
        assert_eq!(inc_beta(2.3, 4.1, 1.0).unwrap(), 1.0);
        assert_eq!(inc_beta_upper(2.3, 4.1, 0.0).unwrap(), 1.0);
        assert_eq!(inc_beta_upper(2.3, 4.1, 1.0).unwrap(), 0.0);
    }

    #[test]
    fn inc_beta_rejects_bad_input() {
        for (a, b, x) in [
            (0.0, 1.0, 0.5),
            (1.0, 0.0, 0.5),
            (-1.0, 1.0, 0.5),
            (1.0, f64::NAN, 0.5),
            (f64::INFINITY, 1.0, 0.5),
            (1.0, 1.0, -0.1),
            (1.0, 1.0, 1.1),
            (1.0, 1.0, f64::NAN),
        ] {
            assert!(
                matches!(inc_beta(a, b, x), Err(StatsError::InvalidParam { .. })),
                "{a} {b} {x}"
            );
            assert!(
                matches!(
                    inc_beta_upper(a, b, x),
                    Err(StatsError::InvalidParam { .. })
                ),
                "{a} {b} {x}"
            );
        }
    }

    #[test]
    fn inc_beta_large_parameters_converge() {
        // a = b이면 x = 1/2에서 정확히 1/2.
        for &a in &[1e2, 1e4, 1e6, 1e8] {
            let p = inc_beta(a, a, 0.5).unwrap();
            assert!((p - 0.5).abs() < 1e-13, "a={a} p={p}");
        }
    }
}
