//! 이 crate의 오류 형식.

use std::fmt;

/// TIFF를 읽거나 쓸 때의 실패 사유.
///
/// 담긴 문장은 한국어이며 그대로 화면에 보여 줘도 된다. 사용자가 회사 PC에서 이 문장을
/// 손으로 옮겨 적어 올 수 있으므로, 무엇이 문제인지와 관련 태그 값을 문장 안에 넣는다.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TiffError {
    /// TIFF가 아니거나 머리말(첫 8~16바이트)이 잘못됐다.
    NotTiff(String),
    /// 구조(IFD, 태그)를 읽을 수 없다. 첫 IFD를 읽지 못한 경우가 여기에 든다.
    Structure(String),
    /// 읽을 수는 있으나 이 프로그램이 지원하지 않는 구성이다(압축, 비트 수, 색 구성 등).
    Unsupported(String),
    /// 화소 데이터가 손상됐거나 파일 범위를 벗어난다.
    Corrupt(String),
    /// 한도(화소 수, 메모리)를 넘는다.
    TooLarge(String),
    /// 쓰기 요청의 인자가 잘못됐다.
    InvalidInput(String),
}

impl TiffError {
    /// 오류 문장만 돌려준다.
    pub fn message(&self) -> &str {
        match self {
            TiffError::NotTiff(m)
            | TiffError::Structure(m)
            | TiffError::Unsupported(m)
            | TiffError::Corrupt(m)
            | TiffError::TooLarge(m)
            | TiffError::InvalidInput(m) => m,
        }
    }

    /// 오류 종류의 짧은 한국어 이름.
    pub fn kind_label(&self) -> &'static str {
        match self {
            TiffError::NotTiff(_) => "TIFF 아님",
            TiffError::Structure(_) => "구조 읽기 실패",
            TiffError::Unsupported(_) => "지원하지 않는 구성",
            TiffError::Corrupt(_) => "화소 데이터 문제",
            TiffError::TooLarge(_) => "크기 한도 초과",
            TiffError::InvalidInput(_) => "잘못된 요청",
        }
    }
}

impl fmt::Display for TiffError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.message())
    }
}

impl std::error::Error for TiffError {}
