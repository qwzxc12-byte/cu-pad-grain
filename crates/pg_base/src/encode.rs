//! 바이트를 글자로 옮기는 인코딩: base64(RFC 4648 표준 알파벳)와 16진수.

use std::fmt;

const BASE64_ALPHABET: &[u8; 64] =
    b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";

/// [`base64_decode`]의 오류.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Base64Error {
    /// 길이가 4의 배수가 아니다. `len`은 입력의 바이트 길이다.
    InvalidLength {
        /// 입력의 바이트 길이.
        len: usize,
    },
    /// base64 알파벳(`A-Z a-z 0-9 + /`)이 아닌 글자가 있다. 공백과 줄 바꿈, `-`, `_`도 여기에 든다.
    InvalidChar {
        /// 문제가 된 글자의 바이트 위치.
        offset: usize,
    },
    /// 채움 글자 `=`가 맨 끝이 아닌 곳에 있거나 세 개 이상이다.
    InvalidPadding {
        /// 문제가 된 `=`의 바이트 위치.
        offset: usize,
    },
    /// 마지막 묶음에서 쓰이지 않는 비트가 0이 아니다(같은 바이트를 가리키는 다른 표기).
    NonCanonical,
}

impl fmt::Display for Base64Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Base64Error::InvalidLength { len } => write!(
                f,
                "base64 길이가 4의 배수가 아닙니다({len}글자). 끝의 채움 글자(=)가 빠졌는지 확인하세요."
            ),
            Base64Error::InvalidChar { offset } => write!(
                f,
                "base64에 쓸 수 없는 글자가 있습니다(바이트 위치 {offset})."
            ),
            Base64Error::InvalidPadding { offset } => write!(
                f,
                "base64 채움 글자(=)의 위치가 잘못되었습니다(바이트 위치 {offset})."
            ),
            Base64Error::NonCanonical => {
                write!(
                    f,
                    "base64의 마지막 글자에 쓰이지 않는 비트가 남아 있습니다."
                )
            }
        }
    }
}

impl std::error::Error for Base64Error {}

/// 바이트를 base64 글자로 바꾼다(표준 알파벳, 끝은 `=`로 채움, 줄 바꿈 없음).
///
/// ```
/// assert_eq!(pg_base::encode::base64_encode(b"Cu pad"), "Q3UgcGFk");
/// assert_eq!(pg_base::encode::base64_encode(b"a"), "YQ==");
/// ```
pub fn base64_encode(data: &[u8]) -> String {
    let mut out = String::with_capacity(data.len().div_ceil(3).saturating_mul(4));
    let (triples, rest) = data.as_chunks::<3>();
    for &[a, b, c] in triples {
        let n = (u32::from(a) << 16) | (u32::from(b) << 8) | u32::from(c);
        push_sextet(&mut out, n >> 18);
        push_sextet(&mut out, n >> 12);
        push_sextet(&mut out, n >> 6);
        push_sextet(&mut out, n);
    }
    match *rest {
        [a] => {
            let n = u32::from(a) << 16;
            push_sextet(&mut out, n >> 18);
            push_sextet(&mut out, n >> 12);
            out.push_str("==");
        }
        [a, b] => {
            let n = (u32::from(a) << 16) | (u32::from(b) << 8);
            push_sextet(&mut out, n >> 18);
            push_sextet(&mut out, n >> 12);
            push_sextet(&mut out, n >> 6);
            out.push('=');
        }
        _ => {}
    }
    out
}

/// `bits`의 아래 6비트에 해당하는 base64 글자를 붙인다.
fn push_sextet(out: &mut String, bits: u32) {
    // 6비트만 남기므로 언제나 표 안이다.
    out.push(char::from(BASE64_ALPHABET[(bits & 0x3F) as usize]));
}

/// base64 글자를 바이트로 되돌린다. [`base64_encode`]가 만드는 꼴만 받는다.
///
/// - 길이는 4의 배수여야 하고, 채움 글자 `=`는 맨 끝에 0~2개만 올 수 있다.
/// - 공백·줄 바꿈과 URL용 알파벳(`-`, `_`)은 받지 않는다.
/// - 마지막 묶음의 남는 비트가 0이 아니면 거부한다. 그래서 풀린 입력을 다시 인코딩하면
///   언제나 원래 글자가 된다.
///
/// ```
/// use pg_base::encode::{base64_decode, base64_encode};
/// assert_eq!(base64_decode("Q3UgcGFk").as_deref(), Ok(b"Cu pad".as_slice()));
/// assert!(base64_decode("Q3UgcGF").is_err());
/// assert_eq!(base64_decode(&base64_encode(&[0, 255, 7])), Ok(vec![0, 255, 7]));
/// ```
pub fn base64_decode(text: &str) -> Result<Vec<u8>, Base64Error> {
    let bytes = text.as_bytes();
    let (groups, rest) = bytes.as_chunks::<4>();
    if !rest.is_empty() {
        // 길이가 4의 배수가 아니다. 잘못된 글자가 더 직접적인 원인이면 그쪽을 알려 준다.
        if let Some(offset) = bytes.iter().position(|&b| b != b'=' && sextet(b).is_none()) {
            return Err(Base64Error::InvalidChar { offset });
        }
        return Err(Base64Error::InvalidLength { len: bytes.len() });
    }
    let group_count = groups.len();
    let mut out = Vec::with_capacity(group_count * 3);
    for (index, group) in groups.iter().enumerate() {
        let base = index * 4;
        // 채움 글자는 마지막 묶음의 끝에만 올 수 있다.
        let padding = if index + 1 == group_count {
            group
                .iter()
                .rev()
                .take(2)
                .take_while(|&&b| b == b'=')
                .count()
        } else {
            0
        };
        let mut n = 0u32;
        for (j, &b) in group.iter().take(4 - padding).enumerate() {
            let Some(value) = sextet(b) else {
                return Err(if b == b'=' {
                    Base64Error::InvalidPadding { offset: base + j }
                } else {
                    Base64Error::InvalidChar { offset: base + j }
                });
            };
            n = (n << 6) | u32::from(value);
        }
        match padding {
            0 => {
                let [_, a, b, c] = n.to_be_bytes();
                out.extend_from_slice(&[a, b, c]);
            }
            1 => {
                // 글자 3개 = 18비트 가운데 16비트만 쓴다.
                if n & 0b11 != 0 {
                    return Err(Base64Error::NonCanonical);
                }
                let [_, _, a, b] = (n >> 2).to_be_bytes();
                out.extend_from_slice(&[a, b]);
            }
            _ => {
                // 글자 2개 = 12비트 가운데 8비트만 쓴다.
                if n & 0b1111 != 0 {
                    return Err(Base64Error::NonCanonical);
                }
                let [_, _, _, a] = (n >> 4).to_be_bytes();
                out.push(a);
            }
        }
    }
    Ok(out)
}

/// base64 글자 하나가 뜻하는 6비트 값.
fn sextet(b: u8) -> Option<u8> {
    match b {
        b'A'..=b'Z' => Some(b - b'A'),
        b'a'..=b'z' => Some(b - b'a' + 26),
        b'0'..=b'9' => Some(b - b'0' + 52),
        b'+' => Some(62),
        b'/' => Some(63),
        _ => None,
    }
}

/// 바이트를 소문자 16진수 글자로 바꾼다(바이트마다 두 글자).
///
/// ```
/// assert_eq!(pg_base::encode::hex_lower(&[0, 0x1f, 0xAB]), "001fab");
/// ```
pub fn hex_lower(data: &[u8]) -> String {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let mut out = String::with_capacity(data.len().saturating_mul(2));
    for &b in data {
        out.push(char::from(HEX[usize::from(b >> 4)]));
        out.push(char::from(HEX[usize::from(b & 0x0F)]));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn base64_rfc4648_test_vectors() {
        // RFC 4648 10절의 시험 벡터
        let vectors: [(&[u8], &str); 7] = [
            (b"", ""),
            (b"f", "Zg=="),
            (b"fo", "Zm8="),
            (b"foo", "Zm9v"),
            (b"foob", "Zm9vYg=="),
            (b"fooba", "Zm9vYmE="),
            (b"foobar", "Zm9vYmFy"),
        ];
        for (plain, encoded) in vectors {
            assert_eq!(base64_encode(plain), encoded);
            assert_eq!(base64_decode(encoded).as_deref(), Ok(plain));
        }
    }

    #[test]
    fn base64_uses_the_whole_standard_alphabet() {
        // 0b111110 = 62('+'), 0b111111 = 63('/')
        assert_eq!(base64_encode(&[0xFB, 0xFF]), "+/8=");
        assert_eq!(base64_encode(&[0xFF, 0xFF, 0xFF]), "////");
        assert_eq!(base64_encode(&[0, 0, 0]), "AAAA");
        let all: Vec<u8> = (0..=255).collect();
        let encoded = base64_encode(&all);
        assert_eq!(encoded.len(), 344);
        assert!(encoded.starts_with("AAECAwQFBgcICQoLDA0OD"), "{encoded}");
        assert!(encoded.ends_with("+fr7/P3+/w=="), "{encoded}");
        assert_eq!(base64_decode(&encoded), Ok(all));
        assert_eq!(
            base64_decode(std::str::from_utf8(BASE64_ALPHABET).unwrap()).map(|v| v.len()),
            Ok(48)
        );
    }

    #[test]
    fn base64_round_trips_every_length() {
        let data: Vec<u8> = (0..1000u32)
            .map(|i| (i.wrapping_mul(2_654_435_761) >> 24) as u8)
            .collect();
        for len in 0..=data.len() {
            let piece = &data[..len];
            let encoded = base64_encode(piece);
            assert_eq!(encoded.len(), len.div_ceil(3) * 4);
            assert_eq!(base64_decode(&encoded).as_deref(), Ok(piece), "길이 {len}");
        }
    }

    #[test]
    fn base64_decode_rejects_malformed_input() {
        use Base64Error::{InvalidChar, InvalidLength, InvalidPadding, NonCanonical};
        assert_eq!(base64_decode("Zg"), Err(InvalidLength { len: 2 }));
        assert_eq!(base64_decode("Zm9vY"), Err(InvalidLength { len: 5 }));
        assert_eq!(base64_decode("="), Err(InvalidLength { len: 1 }));
        assert_eq!(base64_decode("Zg=="), Ok(vec![b'f']));
        assert_eq!(base64_decode("Zm8="), Ok(b"fo".to_vec()));
        // 알파벳 밖의 글자
        assert_eq!(base64_decode("Zm9v\n"), Err(InvalidChar { offset: 4 }));
        assert_eq!(base64_decode("Zm 9v"), Err(InvalidChar { offset: 2 }));
        assert_eq!(base64_decode("Zm9v Zm9v  "), Err(InvalidChar { offset: 4 }));
        assert_eq!(base64_decode("Zm-_"), Err(InvalidChar { offset: 2 }));
        assert_eq!(base64_decode("한글=="), Err(InvalidChar { offset: 0 }));
        assert_eq!(base64_decode("Zm9\0"), Err(InvalidChar { offset: 3 }));
        // 채움 글자의 위치
        assert_eq!(base64_decode("===="), Err(InvalidPadding { offset: 0 }));
        assert_eq!(base64_decode("Z==="), Err(InvalidPadding { offset: 1 }));
        assert_eq!(base64_decode("=m9v"), Err(InvalidPadding { offset: 0 }));
        assert_eq!(base64_decode("Zg=v"), Err(InvalidPadding { offset: 2 }));
        assert_eq!(base64_decode("Zg==Zm9v"), Err(InvalidPadding { offset: 2 }));
        assert_eq!(base64_decode("Zm8=Zm9v"), Err(InvalidPadding { offset: 3 }));
        // 남는 비트가 0이 아닌 표기
        assert_eq!(base64_decode("Zh=="), Err(NonCanonical));
        assert_eq!(base64_decode("Zm9="), Err(NonCanonical));
        assert_eq!(base64_decode("Zm8="), Ok(b"fo".to_vec()));
        for error in [
            InvalidLength { len: 2 },
            InvalidChar { offset: 1 },
            InvalidPadding { offset: 1 },
            NonCanonical,
        ] {
            assert!(error.to_string().contains("base64"));
        }
    }

    #[test]
    fn base64_decode_accepts_only_canonical_text() {
        // 받아들인 글자는 다시 인코딩하면 그대로 나온다.
        let alphabet: Vec<char> = "AQgw+/Zz09=".chars().collect();
        let mut accepted = 0;
        for a in &alphabet {
            for b in &alphabet {
                for c in &alphabet {
                    for d in &alphabet {
                        let text: String = [*a, *b, *c, *d].iter().collect();
                        if let Ok(bytes) = base64_decode(&text) {
                            assert_eq!(base64_encode(&bytes), text);
                            accepted += 1;
                        }
                    }
                }
            }
        }
        assert!(accepted > 1000, "{accepted}");
    }

    #[test]
    fn hex_lower_formats_every_byte() {
        assert_eq!(hex_lower(&[]), "");
        assert_eq!(hex_lower(&[0x00, 0x0F, 0xF0, 0xFF, 0x1a]), "000ff0ff1a");
        let all: Vec<u8> = (0..=255).collect();
        let text = hex_lower(&all);
        assert_eq!(text.len(), 512);
        assert!(text.starts_with("000102030405060708090a0b0c0d0e0f10"));
        assert!(text.ends_with("fdfeff"));
        assert!(
            text.bytes()
                .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
        );
        for (i, pair) in text.as_bytes().chunks(2).enumerate() {
            let pair = std::str::from_utf8(pair).unwrap();
            assert_eq!(u8::from_str_radix(pair, 16), Ok(i as u8));
        }
    }
}
