//! 내보내기용 인코더: deflate/zlib 압축, PNG 쓰기, 기본(baseline) JPEG 쓰기, ZIP 쓰기.
//!
//! 화면에 보낼 이미지와 HTML·Excel 보고서를 만들 때 쓴다.
//! 외부 crate 없이 표준 라이브러리와 `pg_codec`(체크섬)만 쓴다.
//!
//! 모든 인코더는 같은 약속을 따른다.
//! - **결정적이다.** 같은 입력과 같은 선택 사항이면 언제 어디서 돌려도 바이트까지 같은 결과가 나온다.
//!   현재 시각, 난수, `HashMap` 순회 순서, 부동소수 연산을 쓰지 않는다(JPEG의 DCT도 정수로 계산한다).
//! - **잘못된 입력으로 panic하지 않는다.** 크기 0, 맞지 않는 자료 길이, 범위를 벗어난 매개변수,
//!   형식의 한도를 넘는 크기는 [`EncError`]로 돌려준다.
//! - 파일 이름, 만든 시각, 만든 프로그램 같은 부가 정보를 결과에 넣지 않는다
//!   (PNG에 `tEXt`·`pHYs`를 쓰지 않고, ZIP 항목의 시각은 고정값이다).
//!
//! | 모듈 | 하는 일 |
//! |---|---|
//! | [`deflate`] | DEFLATE(RFC 1951) 압축과 zlib(RFC 1950) 포장 |
//! | [`png`] | PNG 쓰기: 8비트 회색·회색+알파·RGB·RGBA·색인(1/2/4/8비트), 16비트 회색 |
//! | [`jpeg`] | 기본(baseline) JPEG 쓰기: 8비트 회색, RGB(YCbCr 4:4:4·4:2:0) |
//! | [`zip`] | ZIP 쓰기(Stored·Deflate). Excel xlsx 꾸러미를 만들 때 쓴다 |

pub mod deflate;
pub mod jpeg;
pub mod png;
pub mod zip;

use std::fmt;

/// 인코딩 실패 사유.
///
/// 담긴 문장은 한국어이며 그대로 화면에 보여 줘도 된다.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum EncError {
    /// 영상의 가로나 세로가 0이거나, 형식이 허용하는 크기를 넘는다.
    BadSize(String),
    /// 자료 길이가 가로×세로×채널 수와 맞지 않는다.
    BadLength {
        /// 가로×세로×채널 수로 계산한, 있어야 할 요소 수.
        expected: u64,
        /// 실제로 받은 요소 수.
        actual: u64,
    },
    /// 매개변수가 범위를 벗어났다(JPEG 품질, 팔레트 크기, 색인 값, ZIP 항목 시각 등).
    BadParam(String),
    /// ZIP 항목 이름이 규칙에 어긋난다(빈 이름, 역슬래시, 중복 등).
    BadName(String),
    /// 형식의 한도를 넘는다(ZIP의 4GiB·65535개 등).
    TooLarge(String),
}

impl fmt::Display for EncError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            EncError::BadSize(m)
            | EncError::BadParam(m)
            | EncError::BadName(m)
            | EncError::TooLarge(m) => f.write_str(m),
            EncError::BadLength { expected, actual } => write!(
                f,
                "자료 길이가 영상 크기와 맞지 않습니다: {expected}개가 있어야 하는데 {actual}개를 받았습니다."
            ),
        }
    }
}

impl std::error::Error for EncError {}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn error_messages_are_korean_and_specific() {
        let e = EncError::BadLength {
            expected: 12,
            actual: 10,
        };
        assert_eq!(
            e.to_string(),
            "자료 길이가 영상 크기와 맞지 않습니다: 12개가 있어야 하는데 10개를 받았습니다."
        );
        let e = EncError::BadSize("가로가 0입니다.".to_string());
        assert_eq!(e.to_string(), "가로가 0입니다.");
    }
}
