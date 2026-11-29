//! TIFF LZW(Compression=5) 해제.
//!
//! 공개 함수 [`decode_tiff_lzw`]의 이름과 인자는 다른 crate가 쓰고 있으니 바꾸지 않는다.
//!
//! 구현 요약
//! - 코드는 MSB 우선으로 묶여 있고 폭은 9비트에서 시작해 12비트까지 는다. 다음에 넣을 사전 번호가
//!   511, 1023, 2047이 되는 순간 폭을 하나 늘린다(TIFF의 "early change").
//! - 사전에는 문자열을 따로 담지 않는다. 사전의 새 항목은 언제나 "바로 앞에 푼 문자열 + 지금 푼 문자열의 첫 글자"이고
//!   이 둘은 출력에 나란히 놓여 있으므로, 항목마다 출력에서의 시작 위치와 길이만 적어 두고 풀 때 그 자리를 복사한다.
//! - 사전이 가득 찬(4096개) 뒤에 ClearCode 없이 코드가 계속 오면 사전에 더 넣지 않고 12비트로 계속 푼다.

use crate::{CodecError, corrupt, grow_zeroed, initial_capacity};

const CLEAR_CODE: usize = 256;
const EOI_CODE: usize = 257;
/// 사전에 처음 넣는 번호.
const FIRST_CODE: usize = 258;
/// 사전 크기(12비트 코드).
const TABLE_SIZE: usize = 4096;
const MIN_WIDTH: u32 = 9;
const MAX_WIDTH: u32 = 12;
/// 짧은 문자열을 한 번에 복사하는 뭉텅이 크기. 이만큼은 넘치게 써도 되도록 출력 여유를 확인한다.
const WIDE: usize = 16;

/// TIFF 6.0 방식 LZW(MSB 우선, 9~12비트 가변 코드, ClearCode 256, EOI 257, "early change")를 푼다.
/// EOI를 만나거나 출력이 `max_output`에 이르면 멈추고 `Ok`를 돌려준다.
///
/// - EOI 없이 입력이 끝나면 그때까지 푼 것을 `Ok`로 돌려준다(끝에 남은 코드 한 개 미만의 비트는 버린다).
/// - ClearCode 없이 시작하는 스트림도 받아 준다(처음부터 빈 사전으로 시작한 것으로 본다).
/// - 사전에 없는 코드, ClearCode 바로 뒤에 온 글자가 아닌 코드는 `Corrupt`.
/// - TIFF 5.0 이전의 오래된 방식(LSB 우선)은 지원하지 않는다. 그 전형적인 시작(첫 바이트 0x00, 둘째 바이트의
///   가장 낮은 비트 1)이면 `Corrupt`로 분명히 알린다.
pub fn decode_tiff_lzw(input: &[u8], max_output: usize) -> Result<Vec<u8>, CodecError> {
    if max_output == 0 {
        return Ok(Vec::new());
    }
    if let [0, second, ..] = input
        && second & 1 != 0
    {
        return Err(corrupt(
            "오래된 LZW 방식은 지원하지 않습니다(TIFF 5.0 이전의 LSB 우선 코드로 보입니다)",
        ));
    }

    let mut out = Vec::new();
    grow_zeroed(
        &mut out,
        initial_capacity(input.len(), max_output),
        max_output,
    )?;
    // 사전: 항목마다 (출력에서의 시작 위치 << 16) | 길이. 0..=257번 칸은 쓰지 않는다.
    // 문자열 길이는 사전 항목 수(4096)를 넘지 못하므로 16비트에 들어간다.
    let mut table = [0u64; TABLE_SIZE];
    let mut next_code = FIRST_CODE;
    let mut width = MIN_WIDTH;
    // 바로 앞에 푼 문자열(출력에서의 위치와 길이). ClearCode 직후와 맨 처음에는 없다.
    let mut have_old = false;
    let mut old_pos = 0usize;
    let mut old_len = 0usize;
    // 지금까지 쓴 출력 길이.
    let mut cur = 0usize;
    // 비트 버퍼: 위쪽 `bitcnt`비트가 아직 쓰지 않은 비트다(가장 높은 비트가 다음 비트).
    // 그 아래 비트는 0이거나 입력에서 이어지는 진짜 다음 비트다(다시 채울 때 같은 값이 겹쳐 들어온다).
    let mut bitbuf = 0u64;
    let mut bitcnt = 0u32;
    let mut pos = 0usize;

    loop {
        if bitcnt < width {
            if let Some(chunk) = input.get(pos..).and_then(|rest| rest.first_chunk::<8>()) {
                bitbuf |= u64::from_be_bytes(*chunk) >> bitcnt;
                pos += ((63 - bitcnt) >> 3) as usize;
                bitcnt |= 56;
            } else {
                while bitcnt < 56 {
                    let Some(&byte) = input.get(pos) else {
                        break;
                    };
                    bitbuf |= u64::from(byte) << (56 - bitcnt);
                    pos += 1;
                    bitcnt += 8;
                }
                if bitcnt < width {
                    // EOI 없이 입력이 끝났다. 그때까지 푼 것을 돌려준다.
                    break;
                }
            }
        }
        let code = (bitbuf >> (64 - width)) as usize;
        bitbuf <<= width;
        bitcnt -= width;

        if code < CLEAR_CODE {
            // 글자 하나.
            if cur >= out.len() {
                grow_zeroed(&mut out, cur + 1, max_output)?;
            }
            let Some(slot) = out.get_mut(cur) else {
                return Err(corrupt("출력 버퍼 크기가 맞지 않습니다(내부 오류)"));
            };
            *slot = code as u8;
            if have_old && next_code < TABLE_SIZE {
                table[next_code] = ((old_pos as u64) << 16) | (old_len as u64 + 1);
                next_code += 1;
                if next_code + 1 == (1usize << width) && width < MAX_WIDTH {
                    width += 1;
                }
            }
            have_old = true;
            old_pos = cur;
            old_len = 1;
            cur += 1;
        } else if code > EOI_CODE {
            // 사전의 문자열. `is_new`는 방금 만들어질 번호를 바로 쓰는 경우(앞 문자열 + 그 첫 글자).
            let is_new = code == next_code;
            let (src, len) = if code < next_code {
                let entry = table[code & (TABLE_SIZE - 1)];
                ((entry >> 16) as usize, (entry & 0xFFFF) as usize)
            } else if is_new && have_old {
                (old_pos, old_len + 1)
            } else if have_old {
                return Err(corrupt("사전에 없는 LZW 코드가 나왔습니다"));
            } else {
                return Err(corrupt(
                    "LZW 스트림의 처음이나 ClearCode 바로 뒤에 글자가 아닌 코드가 나왔습니다",
                ));
            };

            if out.len() - cur < len + WIDE {
                grow_zeroed(&mut out, cur.saturating_add(len + WIDE), max_output)?;
            }
            if out.len() - cur >= len + WIDE {
                if is_new {
                    // 원본(앞 문자열)과 쓸 자리가 맞닿아 있다. 앞 문자열을 옮기고 그 첫 글자를 덧붙인다.
                    out.copy_within(src..src + len - 1, cur);
                    out[cur + len - 1] = out[cur];
                } else if len <= WIDE {
                    // 원본은 모두 `cur` 앞에 있다. 16바이트를 통째로 옮기고 넘친 자리는 곧 덮어쓴다.
                    out.copy_within(src..src + WIDE, cur);
                } else {
                    out.copy_within(src..src + len, cur);
                }
            } else {
                // 출력 상한 근처: 넘치지 않게 앞에서부터 한 바이트씩 옮긴다(맞닿은 경우에도 맞다).
                let n = len.min(out.len() - cur);
                let mut i = 0;
                while i < n {
                    out[cur + i] = out[src + i];
                    i += 1;
                }
                if n < len {
                    cur += n;
                    break;
                }
            }

            if next_code < TABLE_SIZE {
                table[next_code] = ((old_pos as u64) << 16) | (old_len as u64 + 1);
                next_code += 1;
                if next_code + 1 == (1usize << width) && width < MAX_WIDTH {
                    width += 1;
                }
            }
            old_pos = cur;
            old_len = len;
            cur += len;
        } else if code == CLEAR_CODE {
            next_code = FIRST_CODE;
            width = MIN_WIDTH;
            have_old = false;
            continue;
        } else {
            // EOI.
            break;
        }

        if cur >= max_output {
            break;
        }
    }

    out.truncate(cur.min(max_output));
    Ok(out)
}

#[cfg(test)]
mod tests {
    //! 기본 동작만 본다. 폭이 바뀌는 자리, 가득 찬 사전, 망가진 입력 등은 `tests/` 아래에서 검증한다.
    use super::*;

    /// 9비트 코드들을 높은 비트부터 묶는다.
    fn pack9(codes: &[u16]) -> Vec<u8> {
        let mut bytes = Vec::new();
        let mut acc = 0u32;
        let mut bits = 0;
        for &code in codes {
            acc = (acc << 9) | u32::from(code);
            bits += 9;
            while bits >= 8 {
                bytes.push((acc >> (bits - 8)) as u8);
                bits -= 8;
            }
        }
        if bits > 0 {
            bytes.push((acc << (8 - bits)) as u8);
        }
        bytes
    }

    #[test]
    fn tiff_specification_example() {
        // TIFF 6.0 명세의 예: 7 7 7 8 8 7 7 6 6 -> 256 7 258 8 8 258 6 6 257.
        let stream = pack9(&[256, 7, 258, 8, 8, 258, 6, 6, 257]);
        let expected = [7u8, 7, 7, 8, 8, 7, 7, 6, 6];
        assert_eq!(decode_tiff_lzw(&stream, usize::MAX).unwrap(), expected);
        for limit in 0..=expected.len() {
            let out = decode_tiff_lzw(&stream, limit).unwrap();
            assert_eq!(out, &expected[..limit]);
            assert!(out.capacity() <= limit);
        }
    }

    #[test]
    fn end_of_input_without_eoi_is_ok() {
        let stream = pack9(&[256, 65, 66, 258]);
        assert_eq!(decode_tiff_lzw(&stream, usize::MAX).unwrap(), b"ABAB");
        assert_eq!(decode_tiff_lzw(&[], usize::MAX).unwrap(), b"");
    }

    #[test]
    fn bad_codes_and_old_style_are_corrupt() {
        let unknown = decode_tiff_lzw(&pack9(&[256, 65, 300, 257]), usize::MAX);
        assert!(matches!(unknown, Err(CodecError::Corrupt(_))));
        let after_clear = decode_tiff_lzw(&pack9(&[256, 258, 257]), usize::MAX);
        assert!(matches!(after_clear, Err(CodecError::Corrupt(_))));
        match decode_tiff_lzw(&[0x00, 0x01, 0x41, 0x04], usize::MAX) {
            Err(CodecError::Corrupt(why)) => {
                assert!(
                    why.starts_with("오래된 LZW 방식은 지원하지 않습니다"),
                    "{why}"
                )
            }
            other => panic!("Corrupt여야 한다: {other:?}"),
        }
    }
}
