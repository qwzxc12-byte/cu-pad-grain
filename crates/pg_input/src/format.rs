//! 올린 파일의 형식 가리기(앞 바이트의 매직 넘버)와 PNG·JPEG 읽기.
//!
//! - TIFF·BigTIFF: `II*\0`, `MM\0*`, `II+\0`, `MM\0+`. 그 밖의 모르는 바이트도 TIFF로 읽어 `pg_tiff`의 자세한 오류를 낸다.
//! - PNG: 8바이트 서명. JPEG: `FF D8 FF`. 디코드는 `pg_codec`(표준 라이브러리만 씀)이 한다.
//! - WebP(`RIFF....WEBP`)와 GIF는 받지 않고 "PNG나 TIFF로 바꿔 올려 달라"는 안내를 낸다.
//!
//! PNG·JPEG에는 FEI 장비 정보가 없다. 장비 정보 없는 TIFF와 같은 길로 간다: CASE·픽셀 크기는 사용자가 넣고,
//! 데이터 바는 화소 추정(`pg_tiff::estimate_databar`)으로만 정해 "확인 필요"로 둔다.

use pg_codec::decoded::{ColorInfo, GrayImage, ImageError, ImageHeader, ImageLimits, SourceColor};
use pg_tiff::fei::{FeiFacts, FeiInfo, estimate_case, metadata_databar, read_pixel_size};
use pg_tiff::{PaletteScale, Raster, RasterInfo};

use crate::error::InputError;
use crate::load::InputMeta;
use crate::meta::summarize;

/// WebP를 올렸을 때의 안내.
pub const WEBP_MESSAGE: &str = "WebP는 지원하지 않습니다. PNG나 TIFF로 바꿔 올려 주세요.";
/// GIF를 올렸을 때의 안내.
pub const GIF_MESSAGE: &str = "GIF는 지원하지 않습니다. PNG나 TIFF로 바꿔 올려 주세요.";

/// 올린 파일의 형식.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SourceFormat {
    /// TIFF·BigTIFF(장비 정보를 담을 수 있다).
    Tiff,
    /// PNG(장비 정보 없음).
    Png,
    /// JPEG(장비 정보 없음).
    Jpeg,
}

impl SourceFormat {
    /// 기계가 읽는 이름.
    pub fn id(self) -> &'static str {
        match self {
            SourceFormat::Tiff => "tiff",
            SourceFormat::Png => "png",
            SourceFormat::Jpeg => "jpeg",
        }
    }

    /// 화면·보고서에 보일 이름.
    pub fn label(self) -> &'static str {
        match self {
            SourceFormat::Tiff => "TIFF",
            SourceFormat::Png => "PNG",
            SourceFormat::Jpeg => "JPEG",
        }
    }

    /// [`SourceFormat::id`]의 역.
    pub fn from_id(id: &str) -> Option<SourceFormat> {
        [SourceFormat::Tiff, SourceFormat::Png, SourceFormat::Jpeg]
            .into_iter()
            .find(|f| f.id() == id)
    }

    /// FEI 장비 정보를 담을 수 있는 형식인지(TIFF만).
    pub fn carries_device_info(self) -> bool {
        self == SourceFormat::Tiff
    }
}

/// 앞 바이트로 형식을 가린다. WebP·GIF는 안내 문장과 함께 [`InputError::Unsupported`]다.
pub fn detect_format(bytes: &[u8]) -> Result<SourceFormat, InputError> {
    if pg_codec::png::is_png(bytes) {
        return Ok(SourceFormat::Png);
    }
    if pg_codec::jpeg::is_jpeg(bytes) {
        return Ok(SourceFormat::Jpeg);
    }
    if bytes.len() >= 12 && &bytes[0..4] == b"RIFF" && &bytes[8..12] == b"WEBP" {
        return Err(InputError::Unsupported(WEBP_MESSAGE.to_string()));
    }
    if bytes.starts_with(b"GIF87a") || bytes.starts_with(b"GIF89a") {
        return Err(InputError::Unsupported(GIF_MESSAGE.to_string()));
    }
    Ok(SourceFormat::Tiff)
}

fn image_error(format: SourceFormat, error: ImageError) -> InputError {
    InputError::Image {
        format: format.label(),
        error,
    }
}

/// PNG·JPEG의 머리만 읽는다.
pub(crate) fn header(bytes: &[u8], format: SourceFormat) -> Result<ImageHeader, InputError> {
    let r = match format {
        SourceFormat::Png => pg_codec::png::read_info(bytes),
        SourceFormat::Jpeg => pg_codec::jpeg::read_info(bytes),
        SourceFormat::Tiff => {
            return Err(InputError::NoImage(
                "TIFF는 pg_tiff로 읽어야 합니다.".to_string(),
            ));
        }
    };
    r.map_err(|e| image_error(format, e))
}

/// PNG·JPEG를 회색 한 채널로 디코드한다. `max_pixels`는 [`crate::LoadOptions::max_pixels`]다.
pub(crate) fn decode(
    bytes: &[u8],
    format: SourceFormat,
    max_pixels: u64,
) -> Result<GrayImage, InputError> {
    let limits = ImageLimits {
        max_pixels: max_pixels.min(pg_codec::decoded::DEFAULT_MAX_PIXELS),
        ..ImageLimits::default()
    };
    let r = match format {
        SourceFormat::Png => pg_codec::png::decode(bytes, &limits),
        SourceFormat::Jpeg => pg_codec::jpeg::decode(bytes, &limits),
        SourceFormat::Tiff => {
            return Err(InputError::NoImage(
                "TIFF는 pg_tiff로 읽어야 합니다.".to_string(),
            ));
        }
    };
    r.map_err(|e| image_error(format, e))
}

/// 장비 정보 없는 그림의 [`InputMeta`]. 장비 정보 읽기 결과는 "아무 항목도 없음"이다.
pub(crate) fn plain_meta(format: SourceFormat, h: &ImageHeader) -> InputMeta {
    let facts = FeiFacts::default();
    let width = u64::from(h.width);
    let fei = FeiInfo {
        blocks: Vec::new(),
        case: estimate_case(&facts),
        pixel: read_pixel_size(&facts, Some(width)),
        databar: metadata_databar(&facts),
        facts,
        warnings: vec![no_device_info_warning(format)],
    };
    let summary = summarize(&fei);
    InputMeta {
        format,
        main_page: 0,
        width,
        height: u64::from(h.height),
        structure_line: format!(
            "{} · {}x{} · {}",
            format.label(),
            h.width,
            h.height,
            h.detail
        ),
        tiff_warnings: Vec::new(),
        fei,
        summary,
        synthetic_sample: false,
    }
}

/// PNG·JPEG에 장비 정보가 없다는 알림.
pub fn no_device_info_warning(format: SourceFormat) -> String {
    format!(
        "{} 파일에는 장비 정보가 없습니다. CASE와 픽셀 크기(nm/px)를 직접 넣어 주세요.",
        format.label()
    )
}

/// 디코드한 회색 영상을 TIFF와 같은 처리 흐름에 넣을 [`Raster`]로 바꾼다.
pub(crate) fn raster_of(img: GrayImage) -> Raster {
    let info = &img.info;
    let raster_info = RasterInfo {
        was_palette: info.color == SourceColor::Palette,
        palette_is_gray: info.palette_is_gray,
        palette_scale: PaletteScale::NotPalette,
        was_rgb: info.color.is_color(),
        rgb_is_gray: info.rgb_is_gray,
        white_is_zero: false,
        alpha_dropped: info.alpha_dropped,
        file_bits: info.file_bits,
        notes: info.notes.clone(),
        truncated_rows: 0,
    };
    Raster {
        width: img.width,
        height: img.height,
        channels: 1,
        bits: img.bits,
        data: img.data,
        info: raster_info,
    }
}

/// 회색으로 바꾼 방법(화면·보고서 문구의 앞부분).
pub(crate) fn color_parts(format: SourceFormat, info: &ColorInfo) -> Vec<String> {
    let mut parts = Vec::new();
    match info.color {
        SourceColor::YCbCr => parts.push(if info.rgb_is_gray {
            "YCbCr(모든 화소가 회색)를 회색으로 바꿈".to_string()
        } else {
            "YCbCr를 RGB로 바꾼 뒤 휘도(BT.601)로 회색으로 바꿈".to_string()
        }),
        SourceColor::Rgb | SourceColor::Rgba => parts.push(if info.rgb_is_gray {
            "RGB(모든 화소가 회색)를 회색으로 바꿈".to_string()
        } else {
            "RGB를 휘도(BT.601)로 회색으로 바꿈".to_string()
        }),
        SourceColor::Palette => parts.push(if info.palette_is_gray {
            "회색 팔레트를 적용함".to_string()
        } else {
            "색 팔레트를 휘도로 회색으로 바꿈".to_string()
        }),
        SourceColor::Gray | SourceColor::GrayAlpha => {
            if info.file_bits < 8 {
                parts.push(format!("{}비트 회색 값을 0~255로 늘림", info.file_bits));
            }
        }
    }
    if info.alpha_dropped {
        parts.push("알파 채널을 버림".to_string());
    }
    if format == SourceFormat::Jpeg {
        parts.push("JPEG 압축 손실이 있을 수 있음".to_string());
    }
    parts
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn magic_numbers() {
        assert_eq!(
            detect_format(b"\x89PNG\r\n\x1a\n...."),
            Ok(SourceFormat::Png)
        );
        assert_eq!(
            detect_format(&[0xFF, 0xD8, 0xFF, 0xE0]),
            Ok(SourceFormat::Jpeg)
        );
        assert_eq!(detect_format(b"II*\0abcd"), Ok(SourceFormat::Tiff));
        assert_eq!(detect_format(b"MM\0*abcd"), Ok(SourceFormat::Tiff));
        assert_eq!(detect_format(b"garbage"), Ok(SourceFormat::Tiff));
        assert_eq!(
            detect_format(b"RIFF\x10\0\0\0WEBPVP8 "),
            Err(InputError::Unsupported(WEBP_MESSAGE.to_string()))
        );
        assert!(matches!(
            detect_format(b"GIF89a.."),
            Err(InputError::Unsupported(_))
        ));
        for f in [SourceFormat::Tiff, SourceFormat::Png, SourceFormat::Jpeg] {
            assert_eq!(SourceFormat::from_id(f.id()), Some(f));
        }
    }
}
