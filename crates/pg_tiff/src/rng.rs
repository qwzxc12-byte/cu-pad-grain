//! 고정 시드로 쓰는 작은 난수 생성기(SplitMix64).
//!
//! 합성 예시 영상과 시험에서만 쓴다. 같은 시드는 언제나 같은 수열을 낸다(결과가 결정적이어야 하므로
//! 현재 시각이나 운영체제 난수를 쓰지 않는다).

/// SplitMix64 난수 생성기.
#[derive(Debug, Clone)]
pub struct SplitMix64 {
    state: u64,
}

impl SplitMix64 {
    /// 시드로 만든다.
    pub fn new(seed: u64) -> SplitMix64 {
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

    /// 0 이상 `n` 미만의 정수. `n`이 0이면 0.
    pub fn below(&mut self, n: u32) -> u32 {
        (((self.next_u64() >> 32) * u64::from(n)) >> 32) as u32
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn same_seed_gives_same_sequence_and_known_first_values() {
        let mut a = SplitMix64::new(0);
        let mut b = SplitMix64::new(0);
        let first: Vec<u64> = (0..3).map(|_| a.next_u64()).collect();
        // SplitMix64의 공개된 기준값(시드 0).
        assert_eq!(
            first,
            vec![
                0xE220_A839_7B1D_CDAF,
                0x6E78_9E6A_A1B9_65F4,
                0x06C4_5D18_8009_454F
            ]
        );
        assert_eq!((0..3).map(|_| b.next_u64()).collect::<Vec<_>>(), first);
    }

    #[test]
    fn below_stays_in_range() {
        let mut rng = SplitMix64::new(42);
        assert_eq!(rng.below(0), 0);
        assert_eq!(rng.below(1), 0);
        let mut seen = [false; 7];
        for _ in 0..1000 {
            let v = rng.below(7);
            assert!(v < 7);
            seen[v as usize] = true;
        }
        assert!(seen.iter().all(|&s| s));
    }
}
