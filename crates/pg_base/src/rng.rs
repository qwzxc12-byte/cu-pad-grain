//! 결정적 난수: SplitMix64와 Xoshiro256**.
//!
//! 시험과 합성 이미지에 쓴다. 같은 시드면 플랫폼, 컴파일러 버전, 스레드 수에 상관없이 같은 수열이
//! 나온다. 정규분포([`Xoshiro256StarStar::normal`])도 마찬가지다. 표준 라이브러리의 `ln`과 `cos`는
//! 플랫폼에 따라 마지막 자리가 달라질 수 있어서 쓰지 않고, 사칙연산과 제곱근(IEEE 754가 결과를
//! 한 가지로 정해 둔 연산)만으로 계산한다.
//!
//! 두 알고리즘은 Sebastiano Vigna가 공개한 기준 구현(`splitmix64.c`, `xoshiro256starstar.c`,
//! 퍼블릭 도메인)과 같은 값을 낸다.
//!
//! **암호용이 아니다.** 세션 토큰처럼 남이 맞히면 안 되는 값에는 쓰지 않는다.
//!
//! ```
//! use pg_base::rng::Xoshiro256StarStar;
//!
//! let mut rng = Xoshiro256StarStar::new(2026);
//! let noise = rng.normal();            // 평균 0, 표준편차 1
//! let column = rng.range_u32(0, 1024); // 0 이상 1024 미만
//! let mut order = [0, 1, 2, 3];
//! rng.shuffle(&mut order);
//! assert!(noise.is_finite() && column < 1024);
//!
//! // 같은 시드면 같은 수열
//! assert_eq!(Xoshiro256StarStar::new(7).next_u64(), Xoshiro256StarStar::new(7).next_u64());
//! ```

use std::f64::consts::{LN_2, SQRT_2, TAU};

/// 2^-53. 53비트 정수에 곱하면 [0, 1)의 `f64`가 된다.
const F64_UNIT: f64 = 1.0 / 9_007_199_254_740_992.0;

/// SplitMix64. 시드 하나를 여러 개의 고른 64비트 값으로 펼칠 때 쓴다.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SplitMix64 {
    state: u64,
}

impl SplitMix64 {
    /// 시드로 시작한다. 어떤 값이든 된다(0 포함).
    pub fn new(seed: u64) -> Self {
        SplitMix64 { state: seed }
    }

    /// 다음 64비트 값.
    pub fn next_u64(&mut self) -> u64 {
        self.state = self.state.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.state;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }
}

/// Xoshiro256**. 이 프로젝트의 기본 난수 발생기다.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Xoshiro256StarStar {
    s: [u64; 4],
}

/// 기본 난수 발생기의 짧은 이름.
pub type Rng = Xoshiro256StarStar;

impl Xoshiro256StarStar {
    /// `u64` 시드 하나로 시작한다. 시드를 [`SplitMix64`]로 펼쳐 내부 상태 네 개를 채운다
    /// (기준 구현이 권하는 방법). 어떤 시드든 된다(0 포함).
    pub fn new(seed: u64) -> Self {
        let mut mixer = SplitMix64::new(seed);
        let s = [
            mixer.next_u64(),
            mixer.next_u64(),
            mixer.next_u64(),
            mixer.next_u64(),
        ];
        Xoshiro256StarStar { s }
    }

    /// 내부 상태를 직접 준다([`Xoshiro256StarStar::state`]로 꺼낸 값을 되살릴 때 쓴다).
    ///
    /// 상태가 모두 0이면 0만 나오는 발생기가 되므로, 그때는 `new(0)`과 같은 상태로 바꾼다.
    pub fn from_state(state: [u64; 4]) -> Self {
        if state == [0; 4] {
            return Xoshiro256StarStar::new(0);
        }
        Xoshiro256StarStar { s: state }
    }

    /// 지금의 내부 상태. [`Xoshiro256StarStar::from_state`]에 주면 여기서부터 이어 간다.
    pub fn state(&self) -> [u64; 4] {
        self.s
    }

    /// 다음 64비트 값.
    pub fn next_u64(&mut self) -> u64 {
        let result = self.s[1].wrapping_mul(5).rotate_left(7).wrapping_mul(9);
        let t = self.s[1] << 17;
        self.s[2] ^= self.s[0];
        self.s[3] ^= self.s[1];
        self.s[1] ^= self.s[2];
        self.s[0] ^= self.s[3];
        self.s[2] ^= t;
        self.s[3] = self.s[3].rotate_left(45);
        result
    }

    /// 다음 32비트 값([`Xoshiro256StarStar::next_u64`]의 위쪽 32비트). 난수 하나를 쓴다.
    pub fn next_u32(&mut self) -> u32 {
        (self.next_u64() >> 32) as u32
    }

    /// 0 이상 1 미만의 고른 실수. 난수 하나의 위쪽 53비트를 쓴다(2^-53의 배수만 나온다).
    pub fn next_f64(&mut self) -> f64 {
        (self.next_u64() >> 11) as f64 * F64_UNIT
    }

    /// `lo` 이상 `hi` 미만의 고른 정수. 치우침이 없다(Lemire의 곱셈 방법, 버리고 다시 뽑기).
    ///
    /// 범위가 비었으면(`hi <= lo`) 난수를 쓰지 않고 `lo`를 돌려준다. 그 밖에는 난수를 하나 이상
    /// 쓴다(버리는 일이 드물게 있어 쓰는 개수는 일정하지 않다).
    pub fn range_u32(&mut self, lo: u32, hi: u32) -> u32 {
        if hi <= lo {
            return lo;
        }
        let span = hi - lo;
        // 2^32을 span으로 나눈 나머지. 곱의 아래 32비트가 이보다 작으면 치우치므로 버린다.
        let threshold = span.wrapping_neg() % span;
        loop {
            let product = u64::from(self.next_u32()) * u64::from(span);
            if (product as u32) >= threshold {
                // 위 32비트는 span보다 작으므로 넘치지 않는다.
                return lo + (product >> 32) as u32;
            }
        }
    }

    /// `lo` 이상 `hi` 미만의 고른 정수(64비트). 규칙은 [`Xoshiro256StarStar::range_u32`]와 같다.
    pub fn range_u64(&mut self, lo: u64, hi: u64) -> u64 {
        if hi <= lo {
            return lo;
        }
        let span = hi - lo;
        let threshold = span.wrapping_neg() % span;
        loop {
            let product = u128::from(self.next_u64()) * u128::from(span);
            if (product as u64) >= threshold {
                return lo + (product >> 64) as u64;
            }
        }
    }

    /// 평균 0, 표준편차 1인 정규분포 값(Box-Muller).
    ///
    /// 부를 때마다 난수를 정확히 두 개 쓴다(남는 값을 저장해 두지 않는다). 결과의 절댓값은
    /// 8.6을 넘지 않는다. 플랫폼이 달라도 비트 단위로 같은 값이 나온다.
    ///
    /// 로그와 코사인을 사칙연산으로 직접 계산하므로 [`Xoshiro256StarStar::next_f64`]보다 수십 배
    /// 느리다(개발 PC에서 초당 약 2천만 번). `cargo run --release -p pg_base --example speed`로
    /// 다시 잴 수 있다.
    pub fn normal(&mut self) -> f64 {
        let u1 = 1.0 - self.next_f64(); // (0, 1]: 로그에 0이 들어가지 않는다
        let u2 = self.next_f64(); // [0, 1)
        (-2.0 * det_ln(u1)).sqrt() * det_cos_turns(u2)
    }

    /// 조각의 순서를 고르게 섞는다(Fisher-Yates). 길이가 n이면 난수를 n-1개 이상 쓴다.
    pub fn shuffle<T>(&mut self, items: &mut [T]) {
        // 뒤에서부터, i번째를 0..=i 가운데 하나와 바꾼다.
        for i in (1..items.len()).rev() {
            let j = self.range_u64(0, i as u64 + 1) as usize;
            items.swap(i, j);
        }
    }
}

// ---------------------------------------------------------------------------
// 플랫폼과 무관한 로그와 코사인
// ---------------------------------------------------------------------------

/// atanh 급수의 계수 1/(2k+1).
const LN_SERIES: [f64; 12] = [
    1.0,
    1.0 / 3.0,
    1.0 / 5.0,
    1.0 / 7.0,
    1.0 / 9.0,
    1.0 / 11.0,
    1.0 / 13.0,
    1.0 / 15.0,
    1.0 / 17.0,
    1.0 / 19.0,
    1.0 / 21.0,
    1.0 / 23.0,
];

/// sin 급수의 계수 (-1)^k / (2k+1)!.
const SIN_SERIES: [f64; 9] = [
    1.0,
    -1.0 / 6.0,
    1.0 / 120.0,
    -1.0 / 5040.0,
    1.0 / 362_880.0,
    -1.0 / 39_916_800.0,
    1.0 / 6_227_020_800.0,
    -1.0 / 1_307_674_368_000.0,
    1.0 / 355_687_428_096_000.0,
];

/// cos 급수의 계수 (-1)^k / (2k)!.
const COS_SERIES: [f64; 10] = [
    1.0,
    -1.0 / 2.0,
    1.0 / 24.0,
    -1.0 / 720.0,
    1.0 / 40_320.0,
    -1.0 / 3_628_800.0,
    1.0 / 479_001_600.0,
    -1.0 / 87_178_291_200.0,
    1.0 / 20_922_789_888_000.0,
    -1.0 / 6_402_373_705_728_000.0,
];

/// 계수가 낮은 차수부터 놓인 다항식을 Horner 방법으로 계산한다.
fn horner(coefficients: &[f64], x: f64) -> f64 {
    let mut acc = 0.0;
    for &c in coefficients.iter().rev() {
        acc = acc * x + c;
    }
    acc
}

/// 자연로그. 양의 정규 `f64`(여기서는 2^-53 이상 1 이하)에 쓴다.
///
/// x = m·2^e (√½ < m ≤ √2)로 나누고 ln m = 2·atanh((m-1)/(m+1))을 급수로 계산한다.
/// 연산 순서가 고정된 사칙연산뿐이라 어디서나 같은 비트가 나온다. 오차는 몇 ulp 이내다.
fn det_ln(x: f64) -> f64 {
    let bits = x.to_bits();
    let mut exponent = ((bits >> 52) & 0x7FF) as i32 - 1023;
    // 지수를 0으로 바꿔 [1, 2)의 가수만 남긴다.
    let mut m = f64::from_bits((bits & 0x000F_FFFF_FFFF_FFFF) | 0x3FF0_0000_0000_0000);
    if m > SQRT_2 {
        m *= 0.5;
        exponent += 1;
    }
    let s = (m - 1.0) / (m + 1.0);
    2.0 * s * horner(&LN_SERIES, s * s) + f64::from(exponent) * LN_2
}

/// cos(2π·t). t는 0 이상 1 미만의 "바퀴 수"다.
///
/// 한 바퀴를 여덟 조각으로 나눠 각도를 0~π/4로 줄인 뒤 sin·cos 급수로 계산한다. 조각을 고르는
/// 뺄셈은 모두 오차 없이 계산되고, 나머지도 순서가 고정된 사칙연산이라 어디서나 같은 비트가 나온다.
fn det_cos_turns(t: f64) -> f64 {
    let octant = (t * 8.0) as u32;
    // (줄인 바퀴 수, sin을 쓸지, 부호를 뒤집을지)
    let (reduced, use_sin, negate) = match octant {
        0 => (t, false, false),
        1 => (0.25 - t, true, false),
        2 => (t - 0.25, true, true),
        3 => (0.5 - t, false, true),
        4 => (t - 0.5, false, true),
        5 => (0.75 - t, true, true),
        6 => (t - 0.75, true, false),
        _ => (1.0 - t, false, false),
    };
    let x = reduced * TAU;
    let z = x * x;
    let value = if use_sin {
        x * horner(&SIN_SERIES, z)
    } else {
        horner(&COS_SERIES, z)
    };
    if negate { -value } else { value }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn det_ln_matches_std_within_a_few_ulp() {
        let mut worst = 0.0_f64;
        let mut check = |x: f64| {
            let exact = x.ln();
            let got = det_ln(x);
            let tolerance = 4e-15 * exact.abs();
            assert!(
                (got - exact).abs() <= tolerance,
                "ln({x:e}): {got:e} != {exact:e}"
            );
            if exact != 0.0 {
                worst = worst.max(((got - exact) / exact).abs());
            }
        };
        for k in 1..=4000 {
            check(f64::from(k) / 4000.0);
        }
        for e in 0..=53 {
            check(2f64.powi(-e));
            check(1.5 * 2f64.powi(-e - 1));
            check(SQRT_2 * 2f64.powi(-e - 1));
        }
        check(1.0 - F64_UNIT);
        check(F64_UNIT);
        let mut rng = Xoshiro256StarStar::new(1);
        for _ in 0..20_000 {
            check(1.0 - rng.next_f64());
        }
        assert!(worst < 1e-15, "가장 큰 상대 오차 {worst:e}");
        assert_eq!(det_ln(1.0), 0.0);
        assert!(det_ln(1.0 - F64_UNIT) < 0.0);
    }

    #[test]
    fn det_cos_turns_matches_std() {
        let check = |t: f64| {
            let exact = (TAU * t).cos();
            let got = det_cos_turns(t);
            assert!(
                (got - exact).abs() <= 2e-15,
                "cos(2π·{t}): {got:e} != {exact:e}"
            );
            assert!((-1.0..=1.0).contains(&got));
        };
        for k in 0..8000 {
            check(f64::from(k) / 8000.0);
        }
        let mut rng = Xoshiro256StarStar::new(2);
        for _ in 0..20_000 {
            check(rng.next_f64());
        }
        check(1.0 - F64_UNIT);
        // 딱 떨어지는 각도
        assert_eq!(det_cos_turns(0.0), 1.0);
        assert_eq!(det_cos_turns(0.25), 0.0);
        assert_eq!(det_cos_turns(0.5), -1.0);
        assert_eq!(det_cos_turns(0.75), 0.0);
        let diagonal = std::f64::consts::FRAC_1_SQRT_2;
        for (t, sign) in [(0.125, 1.0), (0.375, -1.0), (0.625, -1.0), (0.875, 1.0)] {
            assert!((det_cos_turns(t) - sign * diagonal).abs() <= 4.5e-16, "{t}");
        }
    }

    #[test]
    fn next_f64_stays_in_the_unit_interval() {
        let mut rng = Xoshiro256StarStar::new(3);
        let mut sum = 0.0;
        let n = 200_000;
        for _ in 0..n {
            let x = rng.next_f64();
            assert!((0.0..1.0).contains(&x));
            // 2^-53의 배수만 나온다.
            assert_eq!((x / F64_UNIT).fract(), 0.0);
            sum += x;
        }
        let mean = sum / f64::from(n);
        assert!((mean - 0.5).abs() < 0.003, "{mean}");
    }

    #[test]
    fn range_u32_is_within_bounds_and_even() {
        let mut rng = Xoshiro256StarStar::new(4);
        let mut counts = [0u32; 6];
        for _ in 0..60_000 {
            let v = rng.range_u32(10, 16);
            assert!((10..16).contains(&v));
            counts[(v - 10) as usize] += 1;
        }
        for (i, &c) in counts.iter().enumerate() {
            assert!((9_500..10_500).contains(&c), "칸 {i}: {c}");
        }
        for _ in 0..1000 {
            assert_eq!(rng.range_u32(7, 8), 7);
            assert!(rng.range_u32(0, u32::MAX) < u32::MAX);
            assert!(rng.range_u32(u32::MAX - 3, u32::MAX) >= u32::MAX - 3);
            // 버리는 일이 잦은 큰 범위(2^32의 약 70%)
            assert!(rng.range_u32(0, 3_000_000_000) < 3_000_000_000);
        }
    }

    #[test]
    fn empty_ranges_return_lo_without_using_randomness() {
        let mut rng = Xoshiro256StarStar::new(5);
        let before = rng.state();
        assert_eq!(rng.range_u32(9, 9), 9);
        assert_eq!(rng.range_u32(9, 3), 9);
        assert_eq!(rng.range_u32(0, 0), 0);
        assert_eq!(rng.range_u64(u64::MAX, 0), u64::MAX);
        assert_eq!(rng.range_u64(4, 4), 4);
        assert_eq!(rng.state(), before);
    }

    #[test]
    fn range_u64_is_within_bounds() {
        let mut rng = Xoshiro256StarStar::new(6);
        let big = 3 << 62; // 버리는 일이 잦은 범위
        for _ in 0..2000 {
            assert!(rng.range_u64(0, big) < big);
            assert_eq!(rng.range_u64(41, 42), 41);
            let v = rng.range_u64(1 << 40, (1 << 40) + 5);
            assert!((1 << 40..(1 << 40) + 5).contains(&v));
            assert!(rng.range_u64(0, u64::MAX) < u64::MAX);
        }
        let mut counts = [0u32; 3];
        for _ in 0..30_000 {
            counts[rng.range_u64(0, 3) as usize] += 1;
        }
        for &c in &counts {
            assert!((9_600..10_400).contains(&c), "{counts:?}");
        }
    }

    #[test]
    fn normal_has_zero_mean_and_unit_variance() {
        let mut rng = Xoshiro256StarStar::new(7);
        let n = 400_000;
        let (mut sum, mut sum_sq, mut sum_cube) = (0.0, 0.0, 0.0);
        let (mut within_1, mut within_2) = (0u32, 0u32);
        for _ in 0..n {
            let z = rng.normal();
            assert!(z.is_finite() && z.abs() < 8.6, "{z}");
            sum += z;
            sum_sq += z * z;
            sum_cube += z * z * z;
            within_1 += u32::from(z.abs() < 1.0);
            within_2 += u32::from(z.abs() < 2.0);
        }
        let count = f64::from(n);
        let mean = sum / count;
        let variance = sum_sq / count - mean * mean;
        let skew = sum_cube / count;
        assert!(mean.abs() < 0.008, "평균 {mean}");
        assert!((variance - 1.0).abs() < 0.012, "분산 {variance}");
        assert!(skew.abs() < 0.03, "비대칭 {skew}");
        // 1σ, 2σ 안에 드는 비율: 68.27%, 95.45%
        assert!((f64::from(within_1) / count - 0.6827).abs() < 0.004);
        assert!((f64::from(within_2) / count - 0.9545).abs() < 0.002);
    }

    #[test]
    fn normal_uses_exactly_two_values_per_call() {
        let mut a = Xoshiro256StarStar::new(8);
        let mut b = a.clone();
        for _ in 0..100 {
            a.normal();
            b.next_u64();
            b.next_u64();
            assert_eq!(a, b);
        }
    }

    #[test]
    fn shuffle_keeps_every_item_and_is_repeatable() {
        let original: Vec<u32> = (0..500).collect();
        let mut first = original.clone();
        Xoshiro256StarStar::new(9).shuffle(&mut first);
        assert_ne!(first, original);
        let mut sorted = first.clone();
        sorted.sort_unstable();
        assert_eq!(sorted, original);

        let mut second = original.clone();
        Xoshiro256StarStar::new(9).shuffle(&mut second);
        assert_eq!(first, second);
        let mut other = original.clone();
        Xoshiro256StarStar::new(10).shuffle(&mut other);
        assert_ne!(first, other);

        // 빈 조각과 한 개짜리는 난수를 쓰지 않는다.
        let mut rng = Xoshiro256StarStar::new(11);
        let before = rng.state();
        rng.shuffle::<u8>(&mut []);
        rng.shuffle(&mut ["하나"]);
        assert_eq!(rng.state(), before);
    }

    #[test]
    fn shuffle_puts_every_item_in_every_place_evenly() {
        // 4개를 섞으면 24가지 순서가 고르게 나와야 한다.
        let mut rng = Xoshiro256StarStar::new(12);
        let mut counts = std::collections::BTreeMap::new();
        for _ in 0..48_000 {
            let mut items = [0u8, 1, 2, 3];
            rng.shuffle(&mut items);
            *counts.entry(items).or_insert(0u32) += 1;
        }
        assert_eq!(counts.len(), 24);
        for (order, &c) in &counts {
            assert!((1_800..2_200).contains(&c), "{order:?}: {c}");
        }
    }

    #[test]
    fn state_can_be_saved_and_restored() {
        let mut rng = Xoshiro256StarStar::new(13);
        rng.next_u64();
        let mut resumed = Xoshiro256StarStar::from_state(rng.state());
        for _ in 0..10 {
            assert_eq!(rng.next_u64(), resumed.next_u64());
        }
        // 모두 0인 상태는 쓸 수 없으므로 new(0)으로 바뀐다.
        let mut zero = Xoshiro256StarStar::from_state([0; 4]);
        assert_eq!(zero, Xoshiro256StarStar::new(0));
        assert_ne!(zero.next_u64(), 0);
        let mut alias: Rng = Rng::new(13);
        assert_eq!(
            alias.next_u32(),
            (Xoshiro256StarStar::new(13).next_u64() >> 32) as u32
        );
    }

    #[test]
    fn different_seeds_give_different_streams() {
        let mut seen = std::collections::BTreeSet::new();
        for seed in 0..1000 {
            assert!(seen.insert(Xoshiro256StarStar::new(seed).next_u64()));
            assert!(seen.insert(SplitMix64::new(seed).next_u64()));
        }
    }
}
