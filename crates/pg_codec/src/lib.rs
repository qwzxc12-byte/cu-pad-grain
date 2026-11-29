//! 압축 해제와 체크섬, PNG·JPEG 영상 디코드. 외부 crate 없이 표준 라이브러리만 쓴다.
//!
//! 영상 디코더([`png`], [`jpeg`])는 회색 한 채널([`decoded::GrayImage`])을 돌려주며, 실패하면
//! [`decoded::ImageError`](한국어 문장)를 돌려준다. 크기 한도와 회색 바꾸기 규칙은 [`decoded`]에 적었다.
//!
//! 모든 해제 함수는 같은 약속을 따른다.
//! - 잘못된 입력으로 panic하지 않고 [`CodecError`]를 돌려준다.
//! - 출력이 `max_output` 바이트에 이르면 거기서 멈추고 `Ok`를 돌려준다(남은 입력은 무시).
//!   호출자는 돌려받은 길이가 기대한 길이와 같은지 스스로 확인한다.
//!   `max_output`보다 큰 메모리는 할당하지 않는다.
//!
//! 쓰는 쪽을 위한 풀이
//! - `max_output`에는 풀려 나와야 할 크기(스트립·타일의 화소 바이트 수)를 그대로 준다. 그러면 스트림 끝에
//!   붙은 군더더기(채움 바이트, 끝 표시의 사소한 어긋남)는 "남은 입력"이라 보지 않는다.
//! - 돌려받은 길이가 `max_output`보다 짧으면 스트림이 먼저 끝난 것이다.
//! - [`inflate::zlib_decompress`]는 풀린 양이 `max_output`과 꼭 같고 스트림도 그 자리에서 깨끗이 끝났으면
//!   "끝까지 푼" 것으로 보고 Adler-32를 확인한다. 불일치는 `Corrupt`다(zlib·libtiff와 같은 동작).
//!   `max_output`이 실제 내용보다 작아 중간에서 멈춘 경우에는 확인하지 않는다.
//! - [`lzw::decode_tiff_lzw`]는 끝 표시(EOI) 없이 입력이 끝나도 그때까지 푼 것을 `Ok`로 돌려준다.
//!   [`packbits::decode_packbits`]는 런 도중에 입력이 끝나면 [`CodecError::Truncated`]다.
//!
//! 메모리
//! - 출력 버퍼는 처음에 `min(max_output, 입력 길이 × 4 + 4096)`바이트만 잡고, 실제로 풀린 양이 그보다 많을 때만
//!   두 배씩(`max_output`까지) 늘린다. 그래서 `max_output`을 아주 크게 주어도 쓰는 메모리는 실제 출력 크기에
//!   비례한다(돌려주는 `Vec`의 용량도 `max_output` 이하다). 출력 버퍼 말고는 수십 KB의 고정된 작업 공간만 쓴다.
//! - 버퍼를 확보하지 못하면(메모리 부족) 프로그램을 멈추지 않고 [`CodecError::Corrupt`]에 그 사정을 적어 알린다.

pub mod checksum;
pub mod decoded;
pub mod inflate;
pub mod jpeg;
pub mod lzw;
pub mod packbits;
pub mod png;

use std::fmt;

/// 압축 해제 실패 사유.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CodecError {
    /// 스트림이 끝나기 전에 입력이 끝났다.
    Truncated,
    /// 형식에 맞지 않는 입력. 사람이 읽을 설명을 담는다.
    Corrupt(String),
}

impl fmt::Display for CodecError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            CodecError::Truncated => write!(f, "압축된 데이터가 중간에 끝났습니다."),
            CodecError::Corrupt(why) => write!(f, "압축된 데이터가 손상되었습니다: {why}"),
        }
    }
}

impl std::error::Error for CodecError {}

/// 형식 오류를 만든다.
pub(crate) fn corrupt(why: &str) -> CodecError {
    CodecError::Corrupt(why.to_string())
}

/// 처음 잡는 출력 버퍼 크기. `max_output`을 넘지 않고, 입력 길이의 4배 + 4096바이트도 넘지 않는다.
pub(crate) fn initial_capacity(input_len: usize, max_output: usize) -> usize {
    input_len
        .saturating_mul(4)
        .saturating_add(4096)
        .min(max_output)
}

fn alloc_failed(bytes: usize) -> CodecError {
    CodecError::Corrupt(format!(
        "출력 버퍼 {bytes}바이트를 확보하지 못했습니다(메모리 부족)"
    ))
}

/// 0으로 채워 둔 작업 버퍼 `buf`를 길이 `want_len` 이상으로 늘린다.
/// 자주 늘리지 않도록 적어도 두 배로 늘리되 `max_output`은 넘기지 않는다.
/// 이미 `max_output`에 닿아 있으면 아무 일도 하지 않는다(호출자가 길이를 다시 확인한다).
pub(crate) fn grow_zeroed(
    buf: &mut Vec<u8>,
    want_len: usize,
    max_output: usize,
) -> Result<(), CodecError> {
    let cur = buf.len();
    let target = want_len.max(cur.saturating_mul(2)).min(max_output);
    if target > cur {
        buf.try_reserve_exact(target - cur)
            .map_err(|_| alloc_failed(target))?;
        buf.resize(target, 0);
    }
    Ok(())
}

/// `push`로 채우는 버퍼 `buf`에 `additional`바이트를 더 넣을 자리를 마련한다.
/// 호출자는 `buf.len() + additional <= max_output`을 지킨다. 용량은 `max_output`을 넘기지 않는다.
pub(crate) fn reserve_room(
    buf: &mut Vec<u8>,
    additional: usize,
    max_output: usize,
) -> Result<(), CodecError> {
    let len = buf.len();
    if buf.capacity() - len >= additional {
        return Ok(());
    }
    let need = len.saturating_add(additional);
    let target = need
        .max(buf.capacity().saturating_mul(2))
        .min(max_output)
        .max(need);
    buf.try_reserve_exact(target - len)
        .map_err(|_| alloc_failed(target))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn initial_capacity_is_bounded_by_both() {
        assert_eq!(initial_capacity(0, usize::MAX), 4096);
        assert_eq!(initial_capacity(1000, usize::MAX), 8096);
        assert_eq!(initial_capacity(1000, 10), 10);
        assert_eq!(initial_capacity(usize::MAX, usize::MAX), usize::MAX);
        assert_eq!(initial_capacity(usize::MAX, 77), 77);
    }

    #[test]
    fn grow_zeroed_doubles_but_respects_max() {
        let mut buf = Vec::new();
        grow_zeroed(&mut buf, 100, 1000).unwrap();
        assert_eq!(buf.len(), 100);
        grow_zeroed(&mut buf, 101, 1000).unwrap();
        assert_eq!(buf.len(), 200);
        grow_zeroed(&mut buf, 900, 1000).unwrap();
        assert_eq!(buf.len(), 900);
        grow_zeroed(&mut buf, 5000, 1000).unwrap();
        assert_eq!(buf.len(), 1000);
        grow_zeroed(&mut buf, 5000, 1000).unwrap();
        assert_eq!(buf.len(), 1000);
        assert!(buf.capacity() <= 1000);
        assert!(buf.iter().all(|&b| b == 0));
    }

    #[test]
    fn reserve_room_never_exceeds_max() {
        let mut buf: Vec<u8> = Vec::new();
        reserve_room(&mut buf, 10, 25).unwrap();
        buf.extend_from_slice(&[1; 10]);
        reserve_room(&mut buf, 5, 25).unwrap();
        buf.extend_from_slice(&[2; 5]);
        reserve_room(&mut buf, 10, 25).unwrap();
        buf.extend_from_slice(&[3; 10]);
        assert_eq!(buf.len(), 25);
        assert!(buf.capacity() <= 25);
    }

    #[test]
    fn impossible_allocation_is_reported_not_aborted() {
        let mut buf = Vec::new();
        let err = grow_zeroed(&mut buf, usize::MAX, usize::MAX).unwrap_err();
        assert!(matches!(err, CodecError::Corrupt(_)));
        let err = reserve_room(&mut buf, usize::MAX / 2 + 1, usize::MAX).unwrap_err();
        assert!(matches!(err, CodecError::Corrupt(_)));
    }

    #[test]
    fn error_messages_are_korean() {
        assert_eq!(
            CodecError::Truncated.to_string(),
            "압축된 데이터가 중간에 끝났습니다."
        );
        assert_eq!(
            corrupt("이유").to_string(),
            "압축된 데이터가 손상되었습니다: 이유"
        );
    }
}
