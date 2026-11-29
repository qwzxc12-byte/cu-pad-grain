//! 단위 시험용 도구(시험 빌드에만 들어간다): 고정 시드 난수와 작은 지도 만들기.

use pg_img::{Image, Labels, Mask};

/// 고정 시드 난수(splitmix64). 같은 시드면 어디서나 같은 수열이 나온다.
pub(crate) struct Rng(u64);

impl Rng {
    pub(crate) fn new(seed: u64) -> Self {
        Rng(seed)
    }

    pub(crate) fn next_u64(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }

    /// `0..n` 범위의 수(`n`은 1 이상).
    pub(crate) fn below(&mut self, n: u32) -> u32 {
        (((self.next_u64() >> 32) * n as u64) >> 32) as u32
    }
}

/// 글자 그림으로 마스크를 만든다. `#`은 1, 그 밖의 글자는 0이다. 줄 길이는 모두 같아야 한다.
pub(crate) fn mask_from(rows: &[&str]) -> Mask {
    let h = rows.len();
    let w = rows[0].chars().count();
    let mut data = Vec::with_capacity(w * h);
    for r in rows {
        assert_eq!(r.chars().count(), w, "줄 길이가 다릅니다");
        data.extend(r.chars().map(|c| u8::from(c == '#')));
    }
    Image { w, h, data }
}

/// 글자 그림으로 번호 지도를 만든다. `.`은 0, 숫자 `1`~`9`는 그 번호, `a`~`z`는 10~35다.
pub(crate) fn labels_from(rows: &[&str]) -> Labels {
    let h = rows.len();
    let w = rows[0].chars().count();
    let mut data = Vec::with_capacity(w * h);
    for r in rows {
        assert_eq!(r.chars().count(), w, "줄 길이가 다릅니다");
        data.extend(r.chars().map(|c| match c {
            '.' => 0,
            '0'..='9' => c as u32 - '0' as u32,
            'a'..='z' => c as u32 - 'a' as u32 + 10,
            _ => panic!("번호 지도에 쓸 수 없는 글자: {c}"),
        }));
    }
    Image { w, h, data }
}
