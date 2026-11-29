//! 입력 단계의 오류.

use std::fmt;

use pg_codec::decoded::ImageError;
use pg_tiff::TiffError;

/// 올린 파일(TIFF·PNG·JPEG)을 분석용 영상으로 읽지 못한 이유. 담긴 문장은 한국어이며 그대로 화면에 보여 줘도 된다.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum InputError {
    /// 빈 파일.
    Empty,
    /// 파일이 [`crate::LoadOptions::max_file_bytes`]보다 크다.
    FileTooLarge {
        /// 파일 크기(바이트).
        size: u64,
        /// 한도(바이트).
        limit: u64,
    },
    /// 주 영상의 화소 수가 [`crate::LoadOptions::max_pixels`]보다 많다.
    TooManyPixels {
        /// 폭.
        width: u64,
        /// 높이.
        height: u64,
        /// 한도(화소 수).
        limit: u64,
    },
    /// TIFF 구조·화소를 읽지 못했다(`pg_tiff`의 사유를 그대로 담는다).
    Tiff(TiffError),
    /// PNG·JPEG를 읽지 못했다(`pg_codec`의 사유를 그대로 담는다).
    Image {
        /// 형식 이름("PNG" 또는 "JPEG").
        format: &'static str,
        /// 디코더가 낸 사유.
        error: ImageError,
    },
    /// 받지 않는 형식(WebP·GIF). 무엇으로 바꿔 올리면 되는지 담는다.
    Unsupported(String),
    /// 분석할 영상 쪽이 없거나 크기가 맞지 않는다.
    NoImage(String),
    /// 읽기 설정이나 사용자가 넣은 값이 잘못됐다.
    InvalidOptions(String),
}

impl InputError {
    /// 화면에 보일 한국어 문장.
    pub fn message(&self) -> String {
        match self {
            InputError::Empty => {
                "파일이 비어 있습니다(0바이트). 올바른 TIFF·PNG·JPEG 파일인지 확인해 주세요."
                    .to_string()
            }
            InputError::FileTooLarge { size, limit } => format!(
                "파일이 너무 큽니다({size}바이트, 한도 {limit}바이트). 장비에서 저장한 원본 TIFF인지 확인해 주세요."
            ),
            InputError::TooManyPixels {
                width,
                height,
                limit,
            } => format!(
                "영상이 너무 큽니다({width}x{height}, 한도 {limit}화소). 더 작은 영상을 올려 주세요."
            ),
            InputError::Tiff(e) => format!(
                "TIFF를 읽지 못했습니다({}): {}",
                e.kind_label(),
                e.message()
            ),
            InputError::Image { format, error } => format!(
                "{format} 파일을 읽지 못했습니다({}): {}",
                error.kind_label(),
                error.message()
            ),
            InputError::NoImage(m) | InputError::InvalidOptions(m) | InputError::Unsupported(m) => {
                m.clone()
            }
        }
    }

    /// 크기 한도에 걸렸는지(파일 크기·화소 수·PNG/JPEG 디코더의 크기 한도).
    pub fn is_too_large(&self) -> bool {
        matches!(
            self,
            InputError::FileTooLarge { .. }
                | InputError::TooManyPixels { .. }
                | InputError::Image {
                    error: ImageError::TooLarge(_),
                    ..
                }
        )
    }

    /// 오류 종류의 짧은 한국어 이름.
    pub fn kind_label(&self) -> &'static str {
        match self {
            InputError::Empty => "빈 파일",
            InputError::FileTooLarge { .. } => "파일 크기 한도 초과",
            InputError::TooManyPixels { .. } => "화소 수 한도 초과",
            InputError::Tiff(e) => e.kind_label(),
            InputError::Image { error, .. } => error.kind_label(),
            InputError::Unsupported(_) => "지원하지 않는 형식",
            InputError::NoImage(_) => "영상 없음",
            InputError::InvalidOptions(_) => "잘못된 설정",
        }
    }
}

impl fmt::Display for InputError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.message())
    }
}

impl std::error::Error for InputError {}

impl From<TiffError> for InputError {
    fn from(e: TiffError) -> Self {
        InputError::Tiff(e)
    }
}
