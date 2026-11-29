//! 지문: 같은 입력이면 언제나 같은 128비트 값(16진수 32글자)을 내는 작은 해시.
//!
//! 단계 캐시의 열쇠와 설정 버전 표시에 쓴다. 암호용이 아니다(일부러 만든 충돌은 막지 못한다).
//! 같은 바이트 열이면 PC·스레드 수·실행 순서와 상관없이 같은 값이 나온다. 값마다 종류 표시와 길이를 함께 넣어
//! `("ab", "c")`와 `("a", "bc")`처럼 이어 붙이면 같아지는 입력도 다른 지문이 된다.

use pg_img::{Gray8, Image, Labels, Mask};

/// 지문을 만드는 누적기.
#[derive(Debug, Clone)]
pub struct Fingerprinter {
    a: u64,
    b: u64,
    words: u64,
}

/// 곱셈 상수(64비트 황금비).
const K1: u64 = 0x9E37_79B9_7F4A_7C15;
/// 곱셈 상수(xxHash의 64비트 소수).
const K2: u64 = 0xC2B2_AE3D_27D4_EB4F;

/// SplitMix64의 마무리 섞기. 비트 하나가 바뀌면 결과의 절반쯤이 바뀐다.
fn mix64(mut z: u64) -> u64 {
    z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    z ^ (z >> 31)
}

impl Default for Fingerprinter {
    fn default() -> Self {
        Self::new()
    }
}

impl Fingerprinter {
    /// 빈 누적기.
    pub fn new() -> Self {
        Fingerprinter {
            a: 0x243F_6A88_85A3_08D3,
            b: 0x1319_8A2E_0370_7344,
            words: 0,
        }
    }

    /// 64비트 낱말 하나를 넣는다.
    #[inline]
    pub fn word(&mut self, w: u64) {
        self.a = (self.a ^ w).wrapping_mul(K1).rotate_left(29);
        self.b = (self.b.wrapping_add(w) ^ self.a)
            .wrapping_mul(K2)
            .rotate_left(31);
        self.words = self.words.wrapping_add(1);
    }

    /// 종류 표시(작은 정수)를 넣는다. 값마다 앞에 넣어 서로 다른 종류가 섞이지 않게 한다.
    fn tag(&mut self, t: u8) {
        self.word(0xA5A5_0000_0000_0000 | u64::from(t));
    }

    /// 부호 없는 정수.
    pub fn u64(&mut self, v: u64) -> &mut Self {
        self.tag(1);
        self.word(v);
        self
    }

    /// 참/거짓.
    pub fn bool(&mut self, v: bool) -> &mut Self {
        self.tag(2);
        self.word(u64::from(v));
        self
    }

    /// 실수. `-0.0`은 `0.0`과 같게, NaN은 모두 같은 값으로 본다. 그 밖에는 비트가 같아야 같다.
    pub fn f64(&mut self, v: f64) -> &mut Self {
        self.tag(3);
        let bits = if v == 0.0 {
            0
        } else if v.is_nan() {
            0x7FF8_0000_0000_0000
        } else {
            v.to_bits()
        };
        self.word(bits);
        self
    }

    /// 32비트 실수(계산에 실제로 쓰는 값이 `f32`일 때). 규칙은 [`Fingerprinter::f64`]와 같다.
    pub fn f32(&mut self, v: f32) -> &mut Self {
        self.tag(4);
        let bits = if v == 0.0 {
            0
        } else if v.is_nan() {
            0x7FC0_0000
        } else {
            u64::from(v.to_bits())
        };
        self.word(bits);
        self
    }

    /// 있을 수도 없을 수도 있는 실수.
    pub fn opt_f64(&mut self, v: Option<f64>) -> &mut Self {
        match v {
            None => {
                self.tag(5);
            }
            Some(x) => {
                self.tag(6);
                self.f64(x);
            }
        }
        self
    }

    /// 글자열(길이와 바이트).
    pub fn str(&mut self, s: &str) -> &mut Self {
        self.bytes_tagged(7, s.as_bytes());
        self
    }

    /// 바이트 열(길이와 내용).
    pub fn bytes(&mut self, data: &[u8]) -> &mut Self {
        self.bytes_tagged(8, data);
        self
    }

    fn bytes_tagged(&mut self, t: u8, data: &[u8]) {
        self.tag(t);
        self.word(data.len() as u64);
        let (chunks, rest) = data.as_chunks::<8>();
        for c in chunks {
            self.word(u64::from_le_bytes(*c));
        }
        if !rest.is_empty() {
            let mut buf = [0u8; 8];
            buf[..rest.len()].copy_from_slice(rest);
            self.word(u64::from_le_bytes(buf));
        }
    }

    /// 다른 지문(16진수 글자)을 넣는다. 앞 단계의 지문을 다음 단계 열쇠에 넣을 때 쓴다.
    pub fn child(&mut self, fp: &str) -> &mut Self {
        self.bytes_tagged(9, fp.as_bytes());
        self
    }

    /// 8비트 영상(크기와 화소).
    pub fn gray8(&mut self, img: &Gray8) -> &mut Self {
        self.tag(10);
        self.word(img.w as u64);
        self.word(img.h as u64);
        self.bytes(&img.data);
        self
    }

    /// 마스크(크기와 "0이 아닌지"). 0이 아닌 값은 모두 1로 보므로 1과 255는 같은 지문이다.
    pub fn mask(&mut self, m: &Mask) -> &mut Self {
        self.tag(11);
        self.word(m.w as u64);
        self.word(m.h as u64);
        self.word(m.data.len() as u64);
        let (chunks, rest) = m.data.as_chunks::<64>();
        for c in chunks {
            let mut bits = 0u64;
            for (i, &v) in c.iter().enumerate() {
                bits |= u64::from(v != 0) << i;
            }
            self.word(bits);
        }
        let mut bits = 0u64;
        for (i, &v) in rest.iter().enumerate() {
            bits |= u64::from(v != 0) << i;
        }
        self.word(bits);
        self
    }

    /// 있을 수도 없을 수도 있는 마스크.
    pub fn opt_mask(&mut self, m: Option<&Mask>) -> &mut Self {
        match m {
            None => {
                self.tag(12);
            }
            Some(m) => {
                self.tag(13);
                self.mask(m);
            }
        }
        self
    }

    /// 번호 지도(크기와 번호).
    pub fn labels(&mut self, l: &Labels) -> &mut Self {
        self.tag(14);
        self.u32_image(l);
        self
    }

    fn u32_image(&mut self, l: &Image<u32>) {
        self.word(l.w as u64);
        self.word(l.h as u64);
        self.word(l.data.len() as u64);
        let (chunks, rest) = l.data.as_chunks::<2>();
        for &[a, b] in chunks {
            self.word(u64::from(a) | (u64::from(b) << 32));
        }
        if let [last] = rest {
            self.word(u64::from(*last));
        }
    }

    /// 지문을 16진수 32글자로 마무리한다.
    pub fn finish(&self) -> String {
        let hi = mix64(self.a ^ self.words.rotate_left(17));
        let lo = mix64(self.b ^ mix64(self.words ^ K2));
        format!("{hi:016x}{lo:016x}")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn same_input_same_output_and_order_matters() {
        let mut a = Fingerprinter::new();
        a.str("ab").str("c");
        let mut b = Fingerprinter::new();
        b.str("a").str("bc");
        assert_ne!(a.finish(), b.finish());
        let mut c = Fingerprinter::new();
        c.str("ab").str("c");
        assert_eq!(a.finish(), c.finish());
        assert_eq!(a.finish().len(), 32);
    }

    #[test]
    fn zero_signs_and_nan_are_normalized() {
        let fp = |v: f64| {
            let mut f = Fingerprinter::new();
            f.f64(v);
            f.finish()
        };
        assert_eq!(fp(0.0), fp(-0.0));
        assert_eq!(fp(f64::NAN), fp(-f64::NAN));
        assert_ne!(fp(1.0), fp(1.0 + f64::EPSILON));
    }

    #[test]
    fn mask_sees_only_nonzero() {
        let a = Mask::from_vec(3, 1, vec![0, 1, 0]).unwrap();
        let b = Mask::from_vec(3, 1, vec![0, 255, 0]).unwrap();
        let c = Mask::from_vec(1, 3, vec![0, 1, 0]).unwrap();
        let fp = |m: &Mask| {
            let mut f = Fingerprinter::new();
            f.mask(m);
            f.finish()
        };
        assert_eq!(fp(&a), fp(&b));
        assert_ne!(fp(&a), fp(&c));
    }

    #[test]
    fn single_pixel_change_changes_image_fingerprint() {
        let mut img = Gray8::new(17, 9);
        let mut f = Fingerprinter::new();
        f.gray8(&img);
        let before = f.finish();
        img.set(16, 8, 1);
        let mut g = Fingerprinter::new();
        g.gray8(&img);
        assert_ne!(before, g.finish());
    }
}
