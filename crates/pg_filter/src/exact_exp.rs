//! 플랫폼과 무관하게 같은 값을 내는 `exp`.
//!
//! 표준 라이브러리의 `f64::exp`는 운영체제의 수학 라이브러리를 부르기 때문에 CPU(FMA 지원 여부)나
//! 라이브러리 판에 따라 마지막 비트가 달라질 수 있다. 가중치 표가 그 한 비트에 흔들리지 않도록,
//! 여기서는 f64 두 개의 합(double-double)으로 약 30자리 정밀도까지 계산한 뒤 가장 가까운 f64로 줄인다.
//! 쓰는 연산은 IEEE 754 덧셈·곱셈·나눗셈뿐이라 어느 PC에서나 비트까지 같은 값이 나온다.

/// 두 f64의 합 `hi + lo`로 나타낸 수. `|lo|`는 `hi`의 마지막 자리 절반 이하다.
#[derive(Clone, Copy)]
struct Dd {
    hi: f64,
    lo: f64,
}

/// `a + b`를 오차 없이 `hi + lo`로 나눈다.
#[inline]
fn two_sum(a: f64, b: f64) -> Dd {
    let s = a + b;
    let bb = s - a;
    Dd {
        hi: s,
        lo: (a - (s - bb)) + (b - bb),
    }
}

/// `|a| >= |b|`일 때 `a + b`를 오차 없이 `hi + lo`로 나눈다.
#[inline]
fn quick_two_sum(a: f64, b: f64) -> Dd {
    let s = a + b;
    Dd {
        hi: s,
        lo: b - (s - a),
    }
}

/// f64를 위 26비트와 아래 27비트로 나눈다(Veltkamp).
#[inline]
fn split(a: f64) -> (f64, f64) {
    const SPLITTER: f64 = 134_217_729.0; // 2^27 + 1
    let t = SPLITTER * a;
    let hi = t - (t - a);
    (hi, a - hi)
}

/// `a * b`를 오차 없이 `hi + lo`로 나눈다(Dekker). FMA 명령에 기대지 않는다.
#[inline]
fn two_prod(a: f64, b: f64) -> Dd {
    let p = a * b;
    let (ah, al) = split(a);
    let (bh, bl) = split(b);
    Dd {
        hi: p,
        lo: ((ah * bh - p) + ah * bl + al * bh) + al * bl,
    }
}

#[inline]
fn dd_add(a: Dd, b: Dd) -> Dd {
    let s = two_sum(a.hi, b.hi);
    let t = two_sum(a.lo, b.lo);
    let c = quick_two_sum(s.hi, s.lo + t.hi);
    quick_two_sum(c.hi, c.lo + t.lo)
}

#[inline]
fn dd_mul(a: Dd, b: Dd) -> Dd {
    let p = two_prod(a.hi, b.hi);
    quick_two_sum(p.hi, p.lo + (a.hi * b.lo + a.lo * b.hi))
}

#[inline]
fn dd_mul_f64(a: Dd, b: f64) -> Dd {
    let p = two_prod(a.hi, b);
    quick_two_sum(p.hi, p.lo + a.lo * b)
}

#[inline]
fn dd_div_f64(a: Dd, b: f64) -> Dd {
    let q1 = a.hi / b;
    let p = two_prod(q1, b);
    let r = dd_add(
        a,
        Dd {
            hi: -p.hi,
            lo: -p.lo,
        },
    );
    quick_two_sum(q1, (r.hi + r.lo) / b)
}

/// ln 2의 위쪽 53비트와 그 나머지.
const LN2: Dd = Dd {
    hi: std::f64::consts::LN_2,
    lo: 2.319_046_813_846_299_6e-17,
};

/// `exp_neg`가 정확한 값을 내는 가장 작은 입력. 이보다 작으면 0을 돌려준다.
pub(crate) const EXP_NEG_MIN: f64 = -700.0;

/// `x <= 0`인 유한한 `x`의 `exp(x)`를 가장 가까운 f64로 돌려준다.
///
/// `x`가 `EXP_NEG_MIN`보다 작으면 0.0을, `x`가 양수이거나 NaN이면 1.0을 돌려준다(이 crate에서는 그런 입력을 주지 않는다).
/// 참값이 두 f64의 한가운데에 극히 가까운 드문 경우(약 10^-13 비율)에는 마지막 비트가 올바른 반올림과 다를 수 있지만,
/// 그때에도 결과는 어느 PC에서나 같다.
pub(crate) fn exp_neg(x: f64) -> f64 {
    if x.is_nan() || x >= 0.0 {
        return 1.0;
    }
    if x < EXP_NEG_MIN {
        return 0.0;
    }
    // x = k ln2 + r, |r| <= ln2/2 (k는 -1010 이상이라 2^k가 정규 수다)
    let k = (x * std::f64::consts::LOG2_E).round();
    let kl = dd_mul_f64(LN2, k);
    let r = dd_add(
        Dd { hi: x, lo: 0.0 },
        Dd {
            hi: -kl.hi,
            lo: -kl.lo,
        },
    );
    // r을 2^8로 나눠 급수를 짧게 하고, 뒤에서 8번 제곱해 되돌린다.
    const SCALE_BITS: u32 = 8;
    let scale = 1.0 / f64::from(1u32 << SCALE_BITS);
    let rs = Dd {
        hi: r.hi * scale,
        lo: r.lo * scale,
    };
    // exp(rs) = 1 + rs(1 + rs/2(1 + rs/3( ... (1 + rs/9))))  — |rs| < 0.0014라 9차로 10^-35까지 맞는다.
    let one = Dd { hi: 1.0, lo: 0.0 };
    let mut p = one;
    for n in (1..=9u32).rev() {
        p = dd_add(one, dd_div_f64(dd_mul(rs, p), f64::from(n)));
    }
    for _ in 0..SCALE_BITS {
        p = dd_mul(p, p);
    }
    // 2^k를 곱한다. k는 [-1010, 0]이라 지수 비트를 바로 만들 수 있고 곱은 정확하다.
    let exp_bits = (1023.0 + k) as u64;
    let two_k = f64::from_bits(exp_bits << 52);
    (p.hi + p.lo) * two_k
}

#[cfg(test)]
mod tests {
    use super::*;

    /// (입력, 올바르게 반올림한 exp의 비트). Python `decimal`(60자리)로 구한 값이다.
    const REFERENCE: &[(f64, u64)] = &[
        (-0.0, 0x3ff0000000000000),
        (-1.0, 0x3fd78b56362cef38),
        (-0.5, 0x3fe368b2fc6f960a),
        (-1e-09, 0x3fefffffff768fa1),
        (-10.25, 0x3f02899a7a835446),
        (-37.3, 0x3c923865b7f2b6fe),
        (-63.99, 0x3a29ab36ed5899cc),
        (-std::f64::consts::LN_2, 0x3fe0000000000000),
        (-3.0000000000000004, 0x3fa97db0ccceb0ac),
        (-20.0, 0x3e21b48655f37267),
        (-0.1, 0x3fecf46d99d52b3a),
        (-5.5, 0x3f70bd4a5aca7728),
    ];

    #[test]
    fn matches_correctly_rounded_reference() {
        for &(x, bits) in REFERENCE {
            assert_eq!(exp_neg(x).to_bits(), bits, "x = {x}");
        }
    }

    #[test]
    fn special_inputs() {
        assert_eq!(exp_neg(0.0), 1.0);
        assert_eq!(exp_neg(-0.0), 1.0);
        assert_eq!(exp_neg(f64::NAN), 1.0);
        assert_eq!(exp_neg(f64::NEG_INFINITY), 0.0);
        assert_eq!(exp_neg(-1.0e300), 0.0);
        assert_eq!(exp_neg(-701.0), 0.0);
        assert!(exp_neg(-700.0) > 0.0);
    }

    #[test]
    fn stays_within_one_ulp_of_std_exp() {
        // 표준 라이브러리 exp는 올바른 반올림에서 1 ulp까지 벗어날 수 있다. 그 범위 안에서 같아야 한다.
        let mut state = 0x1234_5678_9abc_def0u64;
        let mut worst = 0u64;
        for _ in 0..20_000 {
            state = state
                .wrapping_mul(6364136223846793005)
                .wrapping_add(1442695040888963407);
            let u = (state >> 11) as f64 / (1u64 << 53) as f64;
            let x = -u * 690.0;
            let a = exp_neg(x).to_bits();
            let b = x.exp().to_bits();
            worst = worst.max(a.abs_diff(b));
        }
        assert!(worst <= 1, "표준 exp와 {worst} ulp 차이");
    }

    #[test]
    fn monotone_on_a_fine_grid() {
        let mut prev = exp_neg(0.0);
        for i in 1..=64_000 {
            let v = exp_neg(-(i as f64) * 0.001);
            assert!(v <= prev, "i = {i}");
            prev = v;
        }
    }
}
