//! PackBits(Compression=32773) 해제.
//!
//! 공개 함수 [`decode_packbits`]의 이름과 인자는 다른 crate가 쓰고 있으니 바꾸지 않는다.

use crate::{CodecError, initial_capacity, reserve_room};

/// PackBits 런 길이 부호를 푼다. 입력이 끝나거나 출력이 `max_output`에 이르면 멈추고 `Ok`를 돌려준다.
///
/// 머리 바이트 `n`(부호 있는 8비트)의 뜻:
/// - `0..=127`: 다음 `n + 1`바이트를 그대로 옮긴다.
/// - `-127..=-1`: 다음 1바이트를 `1 - n`번(2~128번) 되풀이한다.
/// - `-128`: 아무 일도 하지 않는다.
///
/// 입력이 런 도중에 끝나면(그대로 옮길 바이트나 되풀이할 바이트가 모자라면) `Truncated`.
/// 다만 출력이 먼저 `max_output`에 이르면 거기서 멈추고 `Ok`다.
pub fn decode_packbits(input: &[u8], max_output: usize) -> Result<Vec<u8>, CodecError> {
    let mut out: Vec<u8> = Vec::new();
    reserve_room(
        &mut out,
        initial_capacity(input.len(), max_output),
        max_output,
    )?;
    let mut pos = 0usize;
    while out.len() < max_output {
        let Some(&head) = input.get(pos) else {
            break;
        };
        pos += 1;
        let room = max_output - out.len();
        if head < 128 {
            let want = usize::from(head) + 1;
            let take = want.min(room);
            let src = input.get(pos..pos + take).ok_or(CodecError::Truncated)?;
            reserve_room(&mut out, take, max_output)?;
            out.extend_from_slice(src);
            pos += want;
        } else if head > 128 {
            let want = 257 - usize::from(head);
            let &byte = input.get(pos).ok_or(CodecError::Truncated)?;
            pos += 1;
            let take = want.min(room);
            reserve_room(&mut out, take, max_output)?;
            out.resize(out.len() + take, byte);
        }
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ok(input: &[u8], max: usize) -> Vec<u8> {
        decode_packbits(input, max).unwrap()
    }

    #[test]
    fn apple_technote_example() {
        // Apple Technical Note TN1023의 예.
        let packed = [
            0xFE, 0xAA, 0x02, 0x80, 0x00, 0x2A, 0xFD, 0xAA, 0x03, 0x80, 0x00, 0x2A, 0x22, 0xF7,
            0xAA,
        ];
        let unpacked = [
            0xAA, 0xAA, 0xAA, 0x80, 0x00, 0x2A, 0xAA, 0xAA, 0xAA, 0xAA, 0x80, 0x00, 0x2A, 0x22,
            0xAA, 0xAA, 0xAA, 0xAA, 0xAA, 0xAA, 0xAA, 0xAA, 0xAA, 0xAA,
        ];
        assert_eq!(ok(&packed, usize::MAX), unpacked);
        assert_eq!(ok(&packed, unpacked.len()), unpacked);
        for limit in 0..unpacked.len() {
            assert_eq!(ok(&packed, limit), &unpacked[..limit], "상한 {limit}");
        }
    }

    #[test]
    fn empty_input_gives_empty_output() {
        assert_eq!(ok(&[], usize::MAX), Vec::<u8>::new());
        assert_eq!(ok(&[], 0), Vec::<u8>::new());
    }

    #[test]
    fn literal_run_lengths() {
        // 머리 바이트 0은 1바이트, 127은 128바이트를 그대로 옮긴다.
        assert_eq!(ok(&[0, 7], usize::MAX), [7]);
        let mut input = vec![127u8];
        let body: Vec<u8> = (0..128u8).collect();
        input.extend_from_slice(&body);
        assert_eq!(ok(&input, usize::MAX), body);
    }

    #[test]
    fn repeat_run_lengths() {
        // -1(0xFF)은 2번, -127(0x81)은 128번 되풀이한다.
        assert_eq!(ok(&[0xFF, 9], usize::MAX), [9, 9]);
        assert_eq!(ok(&[0x81, 3], usize::MAX), vec![3u8; 128]);
    }

    #[test]
    fn minus_128_is_a_no_op() {
        assert_eq!(ok(&[0x80], usize::MAX), Vec::<u8>::new());
        assert_eq!(
            ok(&[0x80, 0x80, 0, 5, 0x80, 0xFF, 6, 0x80], usize::MAX),
            [5, 6, 6]
        );
        // -128 뒤의 바이트는 되풀이할 값이 아니라 다음 머리 바이트다.
        assert_eq!(ok(&[0x80, 0x00, 0x41], usize::MAX), [0x41]);
    }

    #[test]
    fn truncated_literal_run() {
        assert_eq!(
            decode_packbits(&[2, 1, 2], usize::MAX),
            Err(CodecError::Truncated)
        );
        assert_eq!(
            decode_packbits(&[0], usize::MAX),
            Err(CodecError::Truncated)
        );
        assert_eq!(
            decode_packbits(&[0xFF, 1, 127], usize::MAX),
            Err(CodecError::Truncated)
        );
    }

    #[test]
    fn truncated_repeat_run() {
        assert_eq!(
            decode_packbits(&[0xFE], usize::MAX),
            Err(CodecError::Truncated)
        );
        assert_eq!(
            decode_packbits(&[0, 1, 0x90], usize::MAX),
            Err(CodecError::Truncated)
        );
    }

    #[test]
    fn limit_wins_over_truncation() {
        // 5바이트를 옮기라고 했지만 3바이트만 있다. 상한이 3 이하이면 상한에서 멈춘 것이므로 Ok.
        let input = [4, 10, 20, 30];
        assert_eq!(ok(&input, 3), [10, 20, 30]);
        assert_eq!(ok(&input, 2), [10, 20]);
        assert_eq!(decode_packbits(&input, 4), Err(CodecError::Truncated));
        // 상한에 이른 뒤의 입력은 보지 않는다(되풀이할 바이트가 없어도 Ok).
        assert_eq!(ok(&[0, 1, 0xFE], 1), [1]);
    }

    #[test]
    fn stops_exactly_at_limit_inside_runs() {
        let input = [0xF9, 0x55, 3, 1, 2, 3, 4];
        let full = [0x55, 0x55, 0x55, 0x55, 0x55, 0x55, 0x55, 0x55, 1, 2, 3, 4];
        for limit in 0..=full.len() + 3 {
            let got = ok(&input, limit);
            let want = &full[..limit.min(full.len())];
            assert_eq!(got, want, "상한 {limit}");
            assert!(
                got.capacity() <= limit,
                "상한 {limit}: 용량 {}",
                got.capacity()
            );
        }
    }

    #[test]
    fn huge_limit_does_not_allocate_much() {
        // 상한을 아주 크게 줘도 미리 잡는 메모리는 입력 길이에 비례한다.
        let out = ok(&[0xFF, 1], usize::MAX);
        assert_eq!(out, [1, 1]);
        assert!(out.capacity() <= 8192, "용량 {}", out.capacity());
    }

    #[test]
    fn maximum_expansion_grows_as_needed() {
        // 2바이트가 128바이트로 불어나는 입력을 많이 이어 붙인다(처음 잡은 크기보다 훨씬 커진다).
        let mut input = Vec::new();
        for i in 0..2000u32 {
            input.extend_from_slice(&[0x81, (i % 251) as u8]);
        }
        let out = ok(&input, usize::MAX);
        assert_eq!(out.len(), 2000 * 128);
        for (i, chunk) in out.chunks(128).enumerate() {
            assert!(chunk.iter().all(|&b| b == (i % 251) as u8));
        }
        let limited = ok(&input, 100_000);
        assert_eq!(limited, &out[..100_000]);
        assert!(limited.capacity() <= 100_000);
    }
}
