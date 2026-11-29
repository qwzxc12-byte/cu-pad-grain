//! PNG·JPEG 디코더가 함께 쓰는 자료형: 회색 결과 영상, 원래 색 정보, 크기 한도, 오류.
//!
//! 컬러는 회색 한 채널로 바꾼다. 식은 `pg_tiff`의 RGB TIFF와 같은 정수 BT.601 휘도다:
//! `gray = (299·R + 587·G + 114·B + 500) / 1000` (정수 나눗셈, 곧 가장 가까운 정수로 반올림하되 정확히 .5이면 올림).
//! 8비트 표본이면 결과도 0~255, 16비트 표본이면 결과도 0~65535다. r=g=b인 화소는 값이 그대로다.

use std::fmt;

/// 한 변 길이 기본 한도(화소).
pub const DEFAULT_MAX_SIDE: u32 = 20_000;
/// 화소 수 기본 한도. `pg_tiff::MAX_PIXELS`와 같은 4억이다.
pub const DEFAULT_MAX_PIXELS: u64 = 400_000_000;

/// 디코드할 영상 크기 한도. 머리에 적힌 크기가 넘으면 화소를 읽기 전에 [`ImageError::TooLarge`]다.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ImageLimits {
    /// 가로·세로 각각의 최대 화소 수.
    pub max_side: u32,
    /// 가로 × 세로의 최대 화소 수.
    pub max_pixels: u64,
}

impl Default for ImageLimits {
    fn default() -> Self {
        ImageLimits {
            max_side: DEFAULT_MAX_SIDE,
            max_pixels: DEFAULT_MAX_PIXELS,
        }
    }
}

impl ImageLimits {
    /// 머리에 적힌 크기를 검사한다. `what`은 형식 이름(예: "PNG")이다.
    pub(crate) fn check(&self, width: u32, height: u32, what: &str) -> Result<(), ImageError> {
        if width == 0 || height == 0 {
            return Err(ImageError::Corrupt(format!(
                "{what} 머리에 적힌 크기가 {width}x{height}라 화소가 없습니다."
            )));
        }
        if width > self.max_side || height > self.max_side {
            return Err(ImageError::TooLarge(format!(
                "영상이 너무 큽니다({width}x{height}). 한 변은 {}화소까지 받습니다.",
                self.max_side
            )));
        }
        let pixels = u64::from(width) * u64::from(height);
        if pixels > self.max_pixels {
            return Err(ImageError::TooLarge(format!(
                "영상이 너무 큽니다({width}x{height}, {pixels}화소). {}화소까지 받습니다.",
                self.max_pixels
            )));
        }
        Ok(())
    }
}

/// 파일에 적힌 색 형식.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SourceColor {
    /// 회색 한 채널.
    Gray,
    /// 회색 + 알파(PNG 색 형식 4).
    GrayAlpha,
    /// RGB(PNG 색 형식 2, 또는 Adobe 표시로 RGB라고 적은 JPEG).
    Rgb,
    /// RGB + 알파(PNG 색 형식 6).
    Rgba,
    /// 팔레트(PNG 색 형식 3).
    Palette,
    /// YCbCr(보통의 컬러 JPEG).
    YCbCr,
}

impl SourceColor {
    /// 화면에 보일 이름.
    pub fn label(self) -> &'static str {
        match self {
            SourceColor::Gray => "회색",
            SourceColor::GrayAlpha => "회색+알파",
            SourceColor::Rgb => "RGB",
            SourceColor::Rgba => "RGBA",
            SourceColor::Palette => "팔레트",
            SourceColor::YCbCr => "YCbCr",
        }
    }

    /// 색이 있는 형식인지(회색으로 바꿀 때 휘도 식을 쓰는지).
    pub fn is_color(self) -> bool {
        matches!(
            self,
            SourceColor::Rgb | SourceColor::Rgba | SourceColor::YCbCr
        )
    }

    /// 알파 채널이 있는지.
    pub fn has_alpha(self) -> bool {
        matches!(self, SourceColor::GrayAlpha | SourceColor::Rgba)
    }
}

/// 머리만 읽은 결과(화소는 읽지 않는다).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ImageHeader {
    /// 폭(화소).
    pub width: u32,
    /// 높이(화소).
    pub height: u32,
    /// 색 형식.
    pub color: SourceColor,
    /// 표본당 비트 수(PNG 1·2·4·8·16, JPEG 8).
    pub file_bits: u8,
    /// 구조 한 줄 요약(한국어). 예: "8비트 RGB · 인터레이스 없음".
    pub detail: String,
}

/// 디코드하며 알게 된 원래 색 정보.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ColorInfo {
    /// 색 형식.
    pub color: SourceColor,
    /// 표본당 비트 수(PNG 1·2·4·8·16, JPEG 8).
    pub file_bits: u8,
    /// 색 영상(RGB·RGBA·YCbCr)의 모든 화소가 r=g=b였는지. 색 영상이 아니면 false.
    pub rgb_is_gray: bool,
    /// 팔레트의 모든 항목이 r=g=b인지. 팔레트가 아니면 false.
    pub palette_is_gray: bool,
    /// 알파 채널을 버렸는지.
    pub alpha_dropped: bool,
    /// 알려 둘 사항(한국어).
    pub notes: Vec<String>,
}

/// 디코드한 회색 영상.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GrayImage {
    /// 폭(화소).
    pub width: usize,
    /// 높이(화소).
    pub height: usize,
    /// 값의 비트 깊이: 8(0~255) 또는 16(0~65535).
    pub bits: u8,
    /// 행 우선 화소 값. 길이는 `width * height`.
    pub data: Vec<u16>,
    /// 원래 색 정보.
    pub info: ColorInfo,
    /// 구조 한 줄 요약(머리의 [`ImageHeader::detail`]과 같다).
    pub detail: String,
}

/// 영상을 디코드하지 못한 이유. 담긴 문장은 한국어이며 그대로 화면에 보여 줘도 된다.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ImageError {
    /// 파일이 중간에 끝났다.
    Truncated(String),
    /// 형식에 맞지 않는 내용.
    Corrupt(String),
    /// 형식은 맞지만 이 프로그램이 지원하지 않는 구성.
    Unsupported(String),
    /// 크기 한도를 넘는다.
    TooLarge(String),
}

impl ImageError {
    /// 화면에 보일 한국어 문장.
    pub fn message(&self) -> &str {
        match self {
            ImageError::Truncated(m)
            | ImageError::Corrupt(m)
            | ImageError::Unsupported(m)
            | ImageError::TooLarge(m) => m,
        }
    }

    /// 오류 종류의 짧은 한국어 이름.
    pub fn kind_label(&self) -> &'static str {
        match self {
            ImageError::Truncated(_) => "잘린 파일",
            ImageError::Corrupt(_) => "손상된 파일",
            ImageError::Unsupported(_) => "지원하지 않는 구성",
            ImageError::TooLarge(_) => "크기 한도 초과",
        }
    }
}

impl fmt::Display for ImageError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.message())
    }
}

impl std::error::Error for ImageError {}

/// 정수 BT.601 휘도 `(299R + 587G + 114B + 500) / 1000`. `pg_tiff`의 RGB → 회색과 같은 식이다.
/// 16비트 값에도 넘침 없이 쓴다(최댓값 65,535,500 < 2³²).
pub fn luma_bt601(r: u16, g: u16, b: u16) -> u16 {
    let sum = 299 * u32::from(r) + 587 * u32::from(g) + 114 * u32::from(b) + 500;
    (sum / 1000) as u16
}

/// 길이 `n`의 0으로 채운 버퍼를 잡는다. 확보하지 못하면 프로그램을 멈추지 않고 오류를 돌려준다.
pub(crate) fn zeroed<T: Copy + Default>(n: usize, what: &str) -> Result<Vec<T>, ImageError> {
    let mut v: Vec<T> = Vec::new();
    v.try_reserve_exact(n).map_err(|_| {
        ImageError::TooLarge(format!(
            "{what}에 필요한 메모리({n}칸)를 확보하지 못했습니다. 더 작은 영상을 올려 주세요."
        ))
    })?;
    v.resize(n, T::default());
    Ok(v)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn luma_matches_tiff_formula() {
        assert_eq!(luma_bt601(0, 0, 0), 0);
        assert_eq!(luma_bt601(255, 255, 255), 255);
        assert_eq!(luma_bt601(65535, 65535, 65535), 65535);
        assert_eq!(luma_bt601(77, 77, 77), 77);
        // 299·255 + 500 = 76745 → 76
        assert_eq!(luma_bt601(255, 0, 0), 76);
        assert_eq!(luma_bt601(0, 255, 0), 150);
        assert_eq!(luma_bt601(0, 0, 255), 29);
    }

    #[test]
    fn limits_are_checked() {
        let l = ImageLimits {
            max_side: 100,
            max_pixels: 5000,
        };
        assert!(l.check(100, 50, "PNG").is_ok());
        assert!(matches!(l.check(0, 5, "PNG"), Err(ImageError::Corrupt(_))));
        assert!(matches!(
            l.check(101, 5, "PNG"),
            Err(ImageError::TooLarge(_))
        ));
        assert!(matches!(
            l.check(100, 51, "PNG"),
            Err(ImageError::TooLarge(_))
        ));
        let d = ImageLimits::default();
        assert!(matches!(
            d.check(u32::MAX, u32::MAX, "JPEG"),
            Err(ImageError::TooLarge(_))
        ));
    }

    #[test]
    fn huge_buffer_is_an_error_not_an_abort() {
        assert!(zeroed::<u16>(usize::MAX / 2, "시험").is_err());
    }
}
