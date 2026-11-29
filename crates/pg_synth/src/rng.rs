//! 작은 결정적 난수 생성기: SplitMix64로 씨앗을 편 xoshiro256**.
//!
//! 같은 씨앗이면 어느 PC에서나 같은 수열이 나온다. 정규 난수도 운영체제의 수학
//! 라이브러리를 쓰지 않고 [`crate::dmath`]의 로그로 계산한다.

use crate::dmath;

/// SplitMix64 한 걸음. 상태를 바꾸고 출력 하나를 돌려준다.
#[inline]
fn splitmix64(state: &mut u64) -> u64 {
    *state = state.wrapping_add(0x9E37_79B9_7F4A_7C15);
    let mut z = *state;
    z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    z ^ (z >> 31)
}

/// 64비트 값 하나를 고르게 섞는다(격자 잡음의 해시로도 쓴다).
#[inline]
pub(crate) fn mix64(v: u64) -> u64 {
    let mut s = v;
    splitmix64(&mut s)
}

/// xoshiro256** 난수 생성기.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Rng {
    s: [u64; 4],
}

impl Rng {
    /// 씨앗 하나로 생성기를 만든다. 씨앗은 SplitMix64로 네 워드로 편다.
    pub fn new(seed: u64) -> Self {
        let mut st = seed;
        let s = [
            splitmix64(&mut st),
            splitmix64(&mut st),
            splitmix64(&mut st),
            splitmix64(&mut st),
        ];
        Rng { s }
    }

    /// 같은 씨앗에서 흐름 번호(`stream`)별로 서로 독립인 생성기를 만든다.
    /// 단계마다 다른 흐름을 쓰면 한 단계의 설정을 바꿔도 다른 단계의 난수가 바뀌지 않는다.
    pub fn fork(seed: u64, stream: u64) -> Self {
        let a = mix64(seed);
        let b = mix64(stream ^ 0xA076_1D64_78BD_642F);
        Rng::new(a ^ b.rotate_left(29) ^ stream.wrapping_mul(0xD6E8_FEB8_6659_FD93))
    }

    /// 다음 64비트 난수.
    #[inline]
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

    /// `[0, 1)`에서 고른 실수(53비트).
    #[inline]
    pub fn f64(&mut self) -> f64 {
        (self.next_u64() >> 11) as f64 * (1.0 / 9_007_199_254_740_992.0)
    }

    /// `[lo, hi)`에서 고른 실수. `hi <= lo`이면 `lo`를 돌려준다.
    #[inline]
    pub fn range(&mut self, lo: f64, hi: f64) -> f64 {
        let u = self.f64();
        if hi > lo { lo + (hi - lo) * u } else { lo }
    }

    /// `0..n`에서 고른 정수(치우침 없음). `n`이 0이면 0을 돌려준다.
    pub fn below(&mut self, n: u64) -> u64 {
        if n == 0 {
            return 0;
        }
        let mut m = (self.next_u64() as u128) * (n as u128);
        let mut low = m as u64;
        if low < n {
            let threshold = n.wrapping_neg() % n;
            while low < threshold {
                m = (self.next_u64() as u128) * (n as u128);
                low = m as u64;
            }
        }
        (m >> 64) as u64
    }

    /// 확률 `p`로 `true`. `p`가 0 이하이면 항상 `false`, 1 이상이면 항상 `true`.
    #[inline]
    pub fn chance(&mut self, p: f64) -> bool {
        self.f64() < p
    }

    /// 표준 정규 난수(평균 0, 표준편차 1). Leva의 비율 방법을 쓴다.
    pub fn normal(&mut self) -> f64 {
        loop {
            let u = 1.0 - self.f64(); // (0, 1]
            let v = 1.7156 * (self.f64() - 0.5);
            let x = u - 0.449_871;
            let y = v.abs() + 0.386_595;
            let q = x * x + y * (0.196_00 * y - 0.254_72 * x);
            if q < 0.275_97 {
                return v / u;
            }
            if q > 0.278_46 {
                continue;
            }
            if v * v <= -4.0 * u * u * dmath::ln(u) {
                return v / u;
            }
        }
    }

    /// 방향이 고른 단위 벡터. 삼각 함수 없이 원 안의 점을 골라 길이로 나눈다.
    pub fn unit_vector(&mut self) -> (f64, f64) {
        loop {
            let a = 2.0 * self.f64() - 1.0;
            let b = 2.0 * self.f64() - 1.0;
            let n2 = a * a + b * b;
            if n2 > 1e-4 && n2 <= 1.0 {
                let n = n2.sqrt();
                return (a / n, b / n);
            }
        }
    }

    /// 조각을 고르게 섞는다(Fisher-Yates).
    pub fn shuffle<T>(&mut self, items: &mut [T]) {
        let n = items.len();
        for i in (1..n).rev() {
            let j = self.below(i as u64 + 1) as usize;
            items.swap(i, j);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn splitmix_reference() {
        // tools/synth_rng_reference.py로 만든 기준값.
        let mut st = 0u64;
        let got: Vec<u64> = (0..4).map(|_| splitmix64(&mut st)).collect();
        assert_eq!(
            got,
            vec![
                0xE220_A839_7B1D_CDAF,
                0x6E78_9E6A_A1B9_65F4,
                0x06C4_5D18_8009_454F,
                0xF88B_B8A8_724C_81EC
            ]
        );
    }

    #[test]
    fn xoshiro_reference() {
        // tools/synth_rng_reference.py로 만든 기준값.
        let mut g = Rng::new(0);
        let got: Vec<u64> = (0..5).map(|_| g.next_u64()).collect();
        assert_eq!(
            got,
            vec![
                0x99EC_5F36_CB75_F2B4,
                0xBF6E_1F78_4956_452A,
                0x1A5F_849D_4933_E6E0,
                0x6AA5_94F1_262D_2D2C,
                0xBBA5_AD4A_1F84_2E59
            ]
        );
        let mut g = Rng::new(0xDEAD_BEEF);
        assert_eq!(g.next_u64(), 0xC555_5444_A74D_7E83);
        assert_eq!(g.next_u64(), 0x65C3_0D37_B4B1_6E38);
    }

    #[test]
    fn uniform_and_below_stay_in_range() {
        let mut g = Rng::new(7);
        let mut sum = 0.0;
        for _ in 0..20_000 {
            let u = g.f64();
            assert!((0.0..1.0).contains(&u));
            sum += u;
        }
        assert!((sum / 20_000.0 - 0.5).abs() < 0.01);
        let mut counts = [0u32; 7];
        for _ in 0..70_000 {
            counts[g.below(7) as usize] += 1;
        }
        for c in counts {
            assert!((9_500..10_500).contains(&c), "{counts:?}");
        }
        assert_eq!(g.below(0), 0);
        assert_eq!(g.below(1), 0);
        assert_eq!(g.range(3.0, 3.0), 3.0);
        assert_eq!(g.range(3.0, 1.0), 3.0);
    }

    #[test]
    fn normal_has_unit_variance() {
        let mut g = Rng::new(42);
        let n = 200_000;
        let (mut s1, mut s2, mut s4) = (0.0, 0.0, 0.0);
        for _ in 0..n {
            let z = g.normal();
            s1 += z;
            s2 += z * z;
            s4 += z * z * z * z;
        }
        let mean = s1 / n as f64;
        let var = s2 / n as f64 - mean * mean;
        let kurt = s4 / n as f64 / (var * var);
        assert!(mean.abs() < 0.01, "mean {mean}");
        assert!((var - 1.0).abs() < 0.02, "var {var}");
        assert!((kurt - 3.0).abs() < 0.1, "kurtosis {kurt}");
    }

    #[test]
    fn forks_are_independent_and_repeatable() {
        let mut a = Rng::fork(5, 1);
        let mut b = Rng::fork(5, 2);
        let mut a2 = Rng::fork(5, 1);
        let va: Vec<u64> = (0..4).map(|_| a.next_u64()).collect();
        let vb: Vec<u64> = (0..4).map(|_| b.next_u64()).collect();
        let va2: Vec<u64> = (0..4).map(|_| a2.next_u64()).collect();
        assert_eq!(va, va2);
        assert_ne!(va, vb);
        assert_ne!(Rng::fork(6, 1).next_u64(), va[0]);
    }

    #[test]
    fn shuffle_keeps_items_and_unit_vector_is_unit() {
        let mut g = Rng::new(3);
        let mut v: Vec<u32> = (0..50).collect();
        g.shuffle(&mut v);
        let mut sorted = v.clone();
        sorted.sort_unstable();
        assert_eq!(sorted, (0..50).collect::<Vec<u32>>());
        assert_ne!(v, sorted);
        for _ in 0..100 {
            let (x, y) = g.unit_vector();
            assert!((x * x + y * y - 1.0).abs() < 1e-12);
        }
    }
}
