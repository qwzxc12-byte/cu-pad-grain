//! 화소 디코드: 스트립·타일에서 화소를 읽어 [`Raster`]로 만든다.
//!
//! 지원 범위
//! - 압축: 없음(1), LZW(5), Deflate(8, 32946), PackBits(32773)
//! - Predictor: 1(없음), 2(가로 차분. LZW·Deflate에서만 적용한다 — libtiff와 같다)
//! - 비트 깊이: 8 또는 16(모든 표본이 같아야 함), SampleFormat 1(부호 없는 정수)
//! - 색 구성: 0(WhiteIsZero: 반전), 1(BlackIsZero), 2(RGB), 3(팔레트: ColorMap 적용)
//! - 표본 수: 회색·팔레트 1 또는 2(둘째는 알파: 버림), RGB 3 또는 4(넷째는 알파: 버림)
//! - PlanarConfiguration 1(표본 교차)과 2(표본별 면 분리)
//!
//! 지원하지 않는 구성은 무엇이 지원되지 않는지 태그 값과 함께 말하는 한국어 오류로 돌려준다.
//! 어떤 바이트열에도 panic하지 않는다. 파일에서 온 값으로 하는 계산은 모두 범위와 넘침을 검사한다.

use std::borrow::Cow;

use crate::error::TiffError;
use crate::parse::{ByteOrder, Page, Reader, TiffFile, UArray};
use crate::tags;

/// 화소 수 한도(4억).
pub const MAX_PIXELS: u64 = 400_000_000;
/// 결과 [`Raster`]의 화소 버퍼 한도(1GiB). 넘으면 "필요한 메모리가 지나치다"는 오류다.
pub const MAX_RASTER_BYTES: u64 = 1 << 30;
/// 16비트를 8비트로 줄일 때 쓰는 기본 백분위 창의 아래쪽(%).
pub const DEFAULT_LO_PERCENT: f64 = 0.1;
/// 16비트를 8비트로 줄일 때 쓰는 기본 백분위 창의 위쪽(%).
pub const DEFAULT_HI_PERCENT: f64 = 99.9;

/// 팔레트(ColorMap) 값을 8비트로 정확히 되돌릴 수 있는지.
///
/// ColorMap은 16비트 값이다. 8비트 밝기 v를 v×257(0~65535)이나 v×256(0~65280)으로 적는 것이 흔하며,
/// 이 두 경우에는 v로 정확히 되돌릴 수 있다.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum PaletteScale {
    /// 팔레트 영상이 아니다.
    #[default]
    NotPalette,
    /// 모든 항목이 257의 배수: v×257로 적은 꼴. v = 값 / 257.
    Times257,
    /// 모든 항목이 256의 배수: v×256으로 적은 꼴(Pillow 등). v = 값 / 256.
    Times256,
    /// 그 밖: 16비트 값을 그대로 지켜야 한다.
    Full16,
}

/// 디코드하며 알게 된 부가 정보.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct RasterInfo {
    /// 팔레트(PhotometricInterpretation=3) 영상이었는지.
    pub was_palette: bool,
    /// 팔레트의 모든 항목이 r=g=b(회색)인지. 팔레트가 아니면 false.
    pub palette_is_gray: bool,
    /// 팔레트 값을 8비트로 정확히 되돌릴 수 있는지.
    pub palette_scale: PaletteScale,
    /// RGB(PhotometricInterpretation=2) 영상이었는지.
    pub was_rgb: bool,
    /// RGB의 모든 화소가 r=g=b인지. RGB가 아니면 false.
    pub rgb_is_gray: bool,
    /// WhiteIsZero(PhotometricInterpretation=0)여서 값을 반전했는지.
    pub white_is_zero: bool,
    /// 알파(추가 표본)를 버렸는지.
    pub alpha_dropped: bool,
    /// 파일에 적힌 표본당 비트 수(8 또는 16).
    pub file_bits: u8,
    /// 관대하게 읽은 점 등 알려 둘 사항(한국어).
    pub notes: Vec<String>,
    /// 파일이 잘려 화소를 읽지 못한(0으로 채운) 행 수. [`DecodeOptions::allow_truncated`]를 켰을 때만 0보다 클 수 있다.
    pub truncated_rows: usize,
}

/// 화소 디코드 선택지.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct DecodeOptions {
    /// 파일 끝이 잘린 영상도 읽을 수 있는 데까지 읽는다(기본 false).
    ///
    /// 켜면 파일 끝을 넘는 조각을 오류로 보지 않는다. 무압축 조각은 파일 안에 있는 온전한 행까지 채우고,
    /// 압축 조각은 남은 바이트로 풀리는 온전한 행까지 채운다(풀지 못하면 조각 전체). 못 읽은 곳은 0(검은색)으로 두고
    /// [`RasterInfo::truncated_rows`]와 `notes`에 알린다. 파일 범위 안의 손상된 자료는 켜도 오류다.
    /// 남은 바이트에 비해 영상이 터무니없이 크면(무압축은 16배, 압축은 압축 방식의 최대 비율을 넘으면) 켜도 오류다.
    pub allow_truncated: bool,
}

/// 디코드한 화소.
///
/// `data`는 행 우선, 채널 교차(RGBRGB…)다. `bits`가 8이면 값은 0~255, 16이면 0~65535다.
/// 팔레트 영상은 ColorMap을 적용한 16비트 값이 들어 있다(회색 팔레트는 1채널, 색 팔레트는 3채널).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Raster {
    /// 폭(화소).
    pub width: usize,
    /// 높이(화소).
    pub height: usize,
    /// 채널 수: 1(회색) 또는 3(RGB).
    pub channels: usize,
    /// 값의 비트 깊이: 8 또는 16.
    pub bits: u8,
    /// 화소 값. 길이는 `width * height * channels`.
    pub data: Vec<u16>,
    /// 부가 정보.
    pub info: RasterInfo,
}

/// 8비트 회색 영상. `data`는 행 우선이며 길이는 `width * height`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Gray8 {
    /// 폭(화소).
    pub width: usize,
    /// 높이(화소).
    pub height: usize,
    /// 화소 값(0~255).
    pub data: Vec<u8>,
}

/// [`Raster::to_u8_percentile`]의 결과.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Windowed8 {
    /// 8비트 회색 영상.
    pub image: Gray8,
    /// 쓴 창의 아래 값(이 값 이하는 0이 된다). 8비트 입력을 그대로 넘긴 경우 0.
    pub lo: u16,
    /// 쓴 창의 위 값(이 값 이상은 255가 된다). 8비트 입력을 그대로 넘긴 경우 255.
    pub hi: u16,
    /// 16비트를 창으로 줄였는지. 8비트 입력을 그대로 넘겼으면 false.
    pub windowed: bool,
}

impl Raster {
    /// 화소 수.
    pub fn pixel_count(&self) -> usize {
        self.width.saturating_mul(self.height)
    }

    /// 회색 한 채널로 만든다.
    ///
    /// - 이미 한 채널이면 값 그대로다.
    /// - 세 채널이면 정수 BT.601 휘도 `(299R + 587G + 114B + 500) / 1000`. r=g=b인 화소는 이 식에서도 값 그대로다.
    /// - 팔레트 영상의 16비트 값은 8비트로 뭉개지 않는다. 다만 팔레트의 모든 항목이 257의 배수(또는 256의 배수)여서
    ///   8비트 값으로 정확히 되돌릴 수 있으면 되돌리고 `bits`를 8로 적는다([`PaletteScale`]).
    pub fn to_gray(&self) -> Raster {
        let (data, bits) = self.gray_samples();
        Raster {
            width: self.width,
            height: self.height,
            channels: 1,
            bits,
            data: data.into_owned(),
            info: self.info.clone(),
        }
    }

    /// [`Raster::to_gray`]와 같되, 바꿀 것이 없으면 복사하지 않고 그대로 넘긴다.
    pub fn into_gray(self) -> Raster {
        if self.channels == 1 && self.palette_divisor().is_none() {
            return self;
        }
        self.to_gray()
    }

    /// 8비트 회색으로 만든다(색이 있으면 먼저 [`Raster::to_gray`]와 같은 방식으로 회색으로 바꾼다).
    ///
    /// 8비트 입력은 값 그대로 넘긴다(`windowed`=false, `lo`=0, `hi`=255).
    /// 16비트 입력은 백분위 창 `[lo_pct, hi_pct]`(%)로 줄인다. 기본은 0.1~99.9%다.
    ///
    /// 결정적으로 계산한다(실수 연산 없이 정수로):
    /// - 백분위는 0.0001% 단위 정수 `u`로 반올림한다(0.1% → 1,000). NaN이면 기본값, 범위 밖은 0~100으로 자른다.
    /// - 화소 N개를 값 순으로 세웠을 때 `lo`는 순위 `floor(u_lo × (N−1) / 1,000,000)`의 값,
    ///   `hi`는 순위 `ceil(u_hi × (N−1) / 1,000,000)`의 값이다(순위는 0부터).
    /// - 값 v는 `v ≤ lo`이면 0, `v ≥ hi`이면 255, 그 사이는 `(v−lo)×255/(hi−lo)`를 가장 가까운 정수로
    ///   (정확히 .5이면 올림) 바꾼다. `hi = lo`이면 `v ≤ lo`는 0, 나머지는 255다.
    pub fn to_u8_percentile(&self, lo_pct: f64, hi_pct: f64) -> Windowed8 {
        let (samples, bits) = self.gray_samples();
        if bits <= 8 {
            let data = samples.iter().map(|&v| v.min(255) as u8).collect();
            return Windowed8 {
                image: Gray8 {
                    width: self.width,
                    height: self.height,
                    data,
                },
                lo: 0,
                hi: 255,
                windowed: false,
            };
        }
        let (lo, hi) = percentile_window(&samples, lo_pct, hi_pct);
        let lut = window_lut(lo, hi);
        let data = samples.iter().map(|&v| lut[usize::from(v)]).collect();
        Windowed8 {
            image: Gray8 {
                width: self.width,
                height: self.height,
                data,
            },
            lo,
            hi,
            windowed: true,
        }
    }

    /// 팔레트 값을 8비트로 정확히 되돌릴 수 있으면 나눌 수.
    fn palette_divisor(&self) -> Option<u16> {
        if !self.info.was_palette || self.bits != 16 {
            return None;
        }
        match self.info.palette_scale {
            PaletteScale::Times257 => Some(257),
            PaletteScale::Times256 => Some(256),
            PaletteScale::NotPalette | PaletteScale::Full16 => None,
        }
    }

    /// 회색 한 채널 값과 그 비트 깊이. 바꿀 것이 없으면 빌려 준다.
    fn gray_samples(&self) -> (Cow<'_, [u16]>, u8) {
        let divisor = self.palette_divisor();
        let bits = if divisor.is_some() { 8 } else { self.bits };
        // 나눗수를 상수로 적은 갈래로 나눈다. 화소마다 나눗셈 명령을 쓰지 않게 하려는 것이다
        // (3072x2188 팔레트 영상에서 약 다섯 배 빠르다).
        let data = match (self.channels, divisor) {
            (0, _) => Cow::Owned(Vec::new()),
            (1, None) => Cow::Borrowed(self.data.as_slice()),
            (n, None) => Cow::Owned(map_gray(&self.data, n, |v| v)),
            (n, Some(257)) => Cow::Owned(map_gray(&self.data, n, |v| v / 257)),
            (n, Some(_)) => Cow::Owned(map_gray(&self.data, n, |v| v / 256)),
        };
        (data, bits)
    }
}

/// 채널 교차 화소를 회색 한 채널로 만든다. `shrink`는 표본마다 먼저 적용한다(팔레트 값 되돌리기).
/// 1채널은 값 그대로, 2채널은 첫 표본, 3채널 이상은 앞의 세 표본의 휘도다.
fn map_gray<F: Fn(u16) -> u16>(data: &[u16], channels: usize, shrink: F) -> Vec<u16> {
    match channels {
        0 => Vec::new(),
        1 => data.iter().map(|&v| shrink(v)).collect(),
        2 => data
            .as_chunks::<2>()
            .0
            .iter()
            .map(|p| shrink(p[0]))
            .collect(),
        n => data
            .chunks_exact(n)
            .map(|p| luma(shrink(p[0]), shrink(p[1]), shrink(p[2])))
            .collect(),
    }
}

/// 정수 BT.601 휘도. r=g=b이면 그 값이 그대로 나온다.
fn luma(r: u16, g: u16, b: u16) -> u16 {
    let sum = 299 * u32::from(r) + 587 * u32::from(g) + 114 * u32::from(b) + 500;
    (sum / 1000) as u16
}

/// 백분위(%)를 0.0001% 단위 정수(0~1,000,000)로 바꾼다.
fn percent_units(percent: f64, fallback: f64) -> u128 {
    let p = if percent.is_finite() {
        percent
    } else {
        fallback
    };
    (p.clamp(0.0, 100.0) * 10_000.0).round() as u128
}

/// 백분위 창의 (lo, hi) 값을 구한다.
fn percentile_window(samples: &[u16], lo_pct: f64, hi_pct: f64) -> (u16, u16) {
    if samples.is_empty() {
        return (0, u16::MAX);
    }
    let mut lo_units = percent_units(lo_pct, DEFAULT_LO_PERCENT);
    let mut hi_units = percent_units(hi_pct, DEFAULT_HI_PERCENT);
    if lo_units > hi_units {
        std::mem::swap(&mut lo_units, &mut hi_units);
    }
    let mut histogram = vec![0_u64; 65_536];
    for &v in samples {
        histogram[usize::from(v)] += 1;
    }
    let last = (samples.len() - 1) as u128;
    let rank_lo = (lo_units * last / 1_000_000) as u64;
    let rank_hi = (hi_units * last).div_ceil(1_000_000) as u64;
    (
        value_at_rank(&histogram, rank_lo),
        value_at_rank(&histogram, rank_hi),
    )
}

/// 값 순으로 세웠을 때 `rank`번째(0부터) 화소의 값.
fn value_at_rank(histogram: &[u64], rank: u64) -> u16 {
    let mut seen = 0_u64;
    let mut last_used = 0_u16;
    for (value, &count) in histogram.iter().enumerate() {
        if count == 0 {
            continue;
        }
        last_used = value as u16;
        seen += count;
        if seen > rank {
            return last_used;
        }
    }
    last_used
}

/// 창 [lo, hi]를 0~255로 옮기는 표.
fn window_lut(lo: u16, hi: u16) -> Vec<u8> {
    let span = u32::from(hi.saturating_sub(lo));
    (0..=u16::MAX)
        .map(|v| {
            if v <= lo {
                0
            } else if v >= hi || span == 0 {
                255
            } else {
                // 가장 가까운 정수로, 정확히 .5이면 올림.
                ((u32::from(v - lo) * 510 + span) / (2 * span)) as u8
            }
        })
        .collect()
}

/// 최상위 쪽 `page_index`의 화소를 디코드한다. `bytes`는 [`crate::parse`]에 넣은 것과 같은 파일 바이트여야 한다.
pub fn decode_page(bytes: &[u8], file: &TiffFile, page_index: usize) -> Result<Raster, TiffError> {
    decode_page_with(bytes, file, page_index, &DecodeOptions::default())
}

/// [`decode_page`]와 같되 선택지를 준다.
pub fn decode_page_with(
    bytes: &[u8],
    file: &TiffFile,
    page_index: usize,
    options: &DecodeOptions,
) -> Result<Raster, TiffError> {
    let Some(page) = file.pages.get(page_index) else {
        return Err(TiffError::InvalidInput(format!(
            "{}쪽은 없습니다(이 파일은 {}쪽).",
            page_index + 1,
            file.pages.len()
        )));
    };
    decode_ifd_with(bytes, file, page, options)
}

/// IFD 하나(최상위 쪽이나 자식 IFD)의 화소를 디코드한다.
pub fn decode_ifd(bytes: &[u8], file: &TiffFile, page: &Page) -> Result<Raster, TiffError> {
    decode_ifd_with(bytes, file, page, &DecodeOptions::default())
}

/// [`decode_ifd`]와 같되 선택지를 준다.
pub fn decode_ifd_with(
    bytes: &[u8],
    file: &TiffFile,
    page: &Page,
    options: &DecodeOptions,
) -> Result<Raster, TiffError> {
    if bytes.len() as u64 != file.file_len {
        return Err(TiffError::InvalidInput(format!(
            "구조를 읽을 때의 파일 길이({}바이트)와 지금 받은 길이({}바이트)가 다릅니다. 같은 파일 바이트를 넣어 주세요.",
            file.file_len,
            bytes.len()
        )));
    }
    let reader = Reader {
        bytes,
        little: file.byte_order == ByteOrder::Little,
    };
    let mut notes: Vec<String> = Vec::new();

    // 1) 크기
    let (Some(width), Some(height)) = (page.width, page.height) else {
        return Err(TiffError::Structure(
            "폭 또는 높이 태그(ImageWidth, ImageLength)가 없어 화소를 읽을 수 없습니다."
                .to_string(),
        ));
    };
    if width == 0 || height == 0 {
        return Err(TiffError::Corrupt(format!(
            "영상 크기가 0입니다(폭 {width}, 높이 {height})."
        )));
    }
    let pixels = match width.checked_mul(height) {
        Some(p) if p <= MAX_PIXELS => p,
        _ => {
            return Err(TiffError::TooLarge(format!(
                "영상이 너무 큽니다({width}x{height}). 화소 수 한도는 4억(400,000,000)입니다."
            )));
        }
    };

    // 2) 압축
    let codec = match page.compression {
        1 => Codec::None,
        5 => Codec::Lzw,
        8 | 32946 => Codec::Deflate,
        32773 => Codec::PackBits,
        other => return Err(TiffError::Unsupported(unsupported_compression(other))),
    };

    // 3) 표본 수, 비트 수, 표본 형식, 비트 순서
    let spp = u64::from(page.samples_per_pixel);
    if spp == 0 {
        return Err(TiffError::Corrupt("SamplesPerPixel이 0입니다.".to_string()));
    }
    let bits = uniform_bits(page, &mut notes)?;
    if let Some(&format) = page
        .sample_format
        .iter()
        .take(spp as usize)
        .find(|&&f| f != 1)
    {
        return Err(TiffError::Unsupported(format!(
            "{} 화소(SampleFormat={format})는 지원하지 않습니다. 부호 없는 정수(SampleFormat=1)만 읽습니다.",
            tags::sample_format_name(format)
        )));
    }
    if page.fill_order != 1 {
        return Err(TiffError::Unsupported(format!(
            "FillOrder={}(바이트 안의 비트 순서를 뒤집어 저장)는 지원하지 않습니다. FillOrder=1만 읽습니다.",
            page.fill_order
        )));
    }

    // 4) 색 구성
    let photometric = match page.photometric {
        Some(p) => p,
        None => {
            let assumed = if spp >= 3 { 2 } else { 1 };
            notes.push(format!(
                "PhotometricInterpretation 태그가 없어 표본 수 {spp}개를 보고 {}(으)로 읽었습니다.",
                tags::photometric_name(assumed)
            ));
            assumed
        }
    };
    let (color, base) = match photometric {
        0 => (Color::Gray { invert: true }, 1_u64),
        1 => (Color::Gray { invert: false }, 1),
        2 => (Color::Rgb, 3),
        3 => (Color::Palette, 1),
        other => {
            return Err(TiffError::Unsupported(format!(
                "{} 색 구성(PhotometricInterpretation={other})은 지원하지 않습니다. 지원하는 색 구성: 회색(0, 1), RGB(2), 팔레트(3).",
                tags::photometric_name(other)
            )));
        }
    };
    if spp < base || spp > base + 1 {
        let kind = match color {
            Color::Gray { .. } => "회색",
            Color::Rgb => "RGB",
            Color::Palette => "팔레트",
        };
        return Err(TiffError::Unsupported(format!(
            "{kind} 영상에 표본이 {spp}개(SamplesPerPixel={spp})인 구성은 지원하지 않습니다. {kind} 영상은 표본 {base}개 또는 알파를 더한 {}개만 읽습니다.",
            base + 1
        )));
    }
    let out_ch = base;
    let alpha_dropped = spp > base;

    // 5) 면 배치, 예측, 방향
    let planar = match page.planar_config {
        1 => false,
        2 => spp > 1,
        other => {
            return Err(TiffError::Unsupported(format!(
                "PlanarConfiguration={other}은(는) 지원하지 않습니다. 1(표본 교차)과 2(표본별 면 분리)만 읽습니다."
            )));
        }
    };
    let predictor = match page.predictor {
        1 => false,
        2 => {
            // libtiff는 Predictor를 LZW·Deflate 계열에서만 적용한다. 같은 관례를 따른다.
            let applies = matches!(codec, Codec::Lzw | Codec::Deflate);
            if !applies {
                notes.push(format!(
                    "Predictor=2가 적혀 있지만 {}에서는 libtiff 관례대로 차분 복원을 하지 않았습니다.",
                    codec.label()
                ));
            }
            applies
        }
        3 => {
            return Err(TiffError::Unsupported(
                "부동소수점 예측(Predictor=3)은 지원하지 않습니다. Predictor 1과 2만 읽습니다."
                    .to_string(),
            ));
        }
        other => {
            return Err(TiffError::Unsupported(format!(
                "Predictor={other}은(는) 지원하지 않습니다. Predictor 1과 2만 읽습니다."
            )));
        }
    };
    if page.orientation != 1 {
        notes.push(format!(
            "Orientation={}({}): 회전·뒤집기를 적용하지 않고 저장된 순서대로 읽었습니다.",
            page.orientation,
            tags::orientation_name(page.orientation)
        ));
    }

    // 6) 결과 크기 검사
    let final_ch: u64 = match color {
        // 색 팔레트는 ColorMap을 적용하면 3채널이 된다. 회색인지는 뒤에서 알게 되므로 큰 쪽으로 검사한다.
        Color::Palette if page.color_map_is_gray != Some(true) => 3,
        _ => out_ch,
    };
    let raster_bytes = pixels.saturating_mul(final_ch).saturating_mul(2);
    if raster_bytes > MAX_RASTER_BYTES {
        return Err(TiffError::TooLarge(format!(
            "화소를 담는 데 필요한 메모리(약 {}MiB)가 한도({}MiB)를 넘습니다(영상 {width}x{height}, 채널 {final_ch}개).",
            raster_bytes >> 20,
            MAX_RASTER_BYTES >> 20
        )));
    }

    // 7) 스트립·타일 배치
    let bps: u64 = if bits == 16 { 2 } else { 1 };
    let chunk_samples = if planar { 1 } else { spp };
    let file_planes = if planar { spp } else { 1 };
    let read_planes = if planar { out_ch } else { 1 };
    let overflow = || {
        TiffError::Corrupt(
            "스트립·타일 크기 계산이 넘칩니다(크기 태그가 터무니없이 큼).".to_string(),
        )
    };

    let (tiled, offsets_entry, counts_entry, chunk_w, chunk_h) =
        if let Some(offsets) = page.entry(324) {
            let tile_width = page.entry(322).and_then(|e| e.first_u64()).unwrap_or(0);
            let tile_length = page.entry(323).and_then(|e| e.first_u64()).unwrap_or(0);
            if tile_width == 0 || tile_length == 0 {
                return Err(TiffError::Corrupt(format!(
                    "타일 크기가 없거나 0입니다(TileWidth {tile_width}, TileLength {tile_length})."
                )));
            }
            (true, offsets, page.entry(325), tile_width, tile_length)
        } else if let Some(offsets) = page.entry(273) {
            let rows_per_strip = match page.rows_per_strip {
                Some(r) if r >= 1 && r <= height => r,
                // 태그가 없거나 0이거나 영상 높이보다 크면 스트립 하나가 영상 전체다.
                _ => height,
            };
            (false, offsets, page.entry(279), width, rows_per_strip)
        } else {
            return Err(TiffError::Structure(
                "화소 위치 태그(StripOffsets 또는 TileOffsets)가 없어 화소를 읽을 수 없습니다."
                    .to_string(),
            ));
        };
    let what = if tiled { "타일" } else { "스트립" };

    let across = width.div_ceil(chunk_w);
    let down = height.div_ceil(chunk_h);
    let per_plane = across.checked_mul(down).ok_or_else(overflow)?;
    let row_bytes = chunk_w
        .checked_mul(chunk_samples)
        .and_then(|v| v.checked_mul(bps))
        .ok_or_else(overflow)?;
    // 가장 큰 조각의 바이트 수가 넘치지 않는지 미리 본다.
    let full_chunk_bytes = chunk_h.checked_mul(row_bytes).ok_or_else(overflow)?;
    if tiled {
        // 작은 영상에 터무니없이 큰 타일을 적어 조각 하나에 큰 메모리를 쓰게 하는 파일을 거른다.
        if chunk_w > tile_side_limit(width) || chunk_h > tile_side_limit(height) {
            return Err(TiffError::Corrupt(format!(
                "타일 크기 {chunk_w}x{chunk_h}가 영상 {width}x{height}에 비해 너무 큽니다(크기 태그가 잘못됐을 수 있음)."
            )));
        }
        if full_chunk_bytes > MAX_RASTER_BYTES {
            return Err(TiffError::TooLarge(format!(
                "타일 한 장의 크기(약 {}MiB, {chunk_w}x{chunk_h})가 한도({}MiB)를 넘습니다.",
                full_chunk_bytes >> 20,
                MAX_RASTER_BYTES >> 20
            )));
        }
    }
    let needed = per_plane.checked_mul(file_planes).ok_or_else(overflow)?;

    let offsets = UArray::from_entry(reader, offsets_entry).map_err(TiffError::Corrupt)?;
    if offsets.count < needed {
        return Err(TiffError::Corrupt(format!(
            "{what} 수가 맞지 않습니다: 영상 {width}x{height}에는 {what} {needed}개가 필요한데 위치 태그에는 {}개뿐입니다.",
            offsets.count
        )));
    }
    if offsets.count > needed {
        notes.push(format!(
            "{what} 위치가 {}개 적혀 있지만 영상에 필요한 {needed}개만 읽었습니다.",
            offsets.count
        ));
    }
    let counts = match counts_entry {
        None => {
            notes.push(format!(
                "{what} 길이 태그가 없어 길이를 계산해서 읽었습니다."
            ));
            None
        }
        Some(entry) => match UArray::from_entry(reader, entry) {
            Ok(array) => Some(array),
            Err(why) => {
                notes.push(format!(
                    "{what} 길이 태그를 쓸 수 없어 길이를 계산해서 읽었습니다: {why}"
                ));
                None
            }
        },
    };
    let source = ChunkSource {
        reader,
        offsets,
        counts,
        codec,
        what,
        lenient: options.allow_truncated,
    };
    let tiling = Tiling {
        height,
        chunk_w,
        chunk_h,
        across,
        per_plane,
        row_bytes,
    };
    let total_chunks = per_plane.checked_mul(read_planes).ok_or_else(overflow)?;

    // 8) 미리 검사: 모든 조각의 위치·길이가 파일 안에 있고, 조각끼리 겹쳐 파일보다 큰 양을 읽게 하지 않는지.
    let mut used_bytes = 0_u64;
    let mut computed_lengths = false;
    let mut needed_bytes = 0_u64;
    let mut first_cut: Option<(u64, u64)> = None;
    for k in 0..total_chunks {
        let chunk = tiling.chunk(k);
        let raw = source.raw(chunk.index, chunk.expected)?;
        computed_lengths |= raw.computed;
        if raw.cut && first_cut.is_none() {
            first_cut = Some((chunk.index, chunk.expected));
        }
        needed_bytes = needed_bytes.saturating_add(chunk.expected);
        used_bytes = used_bytes.saturating_add(raw.data.len() as u64);
        if used_bytes > reader.size() {
            return Err(TiffError::Corrupt(format!(
                "{what}들이 파일 안에서 서로 겹칩니다({what} 길이의 합이 파일 길이 {}바이트를 넘음).",
                reader.size()
            )));
        }
    }
    if let Some((index, expected)) = first_cut {
        // 잘린 파일을 관대하게 읽더라도, 남은 바이트에 비해 터무니없이 큰 영상은 만들지 않는다
        // (크기 태그만 큰 작은 파일에 큰 메모리를 쓰지 않도록). 그때는 엄격한 읽기와 같은 오류를 돌려준다.
        let allowed = reader.size().saturating_mul(codec.max_ratio().max(16));
        if needed_bytes > allowed {
            return Err(source.strict_error(index, expected));
        }
    }
    if computed_lengths && source.counts.is_some() {
        notes.push(format!(
            "길이가 0이거나 적혀 있지 않은 {what}은(는) 길이를 계산해서 읽었습니다."
        ));
    }

    // 9) 디코드
    let geom = Geom {
        width: width as usize,
        height: height as usize,
        out_ch: out_ch as usize,
        bps: bps as usize,
        chunk_samples: chunk_samples as usize,
        planar,
        predictor,
        little: reader.little,
    };
    let out_len = (pixels * out_ch) as usize;
    let mut out: Vec<u16> = Vec::new();
    let mut row_buf: Vec<u16> = Vec::new();
    // 파일이 잘려 읽지 못한 곳(관대 모드): (x0, 첫 행, 끝 행(제외), 폭).
    let mut missing: Vec<(usize, usize, usize, usize)> = Vec::new();
    for k in 0..total_chunks {
        let chunk = tiling.chunk(k);
        let piece = source.unpack(chunk.index, chunk.expected)?;
        if out.is_empty() {
            // 첫 조각이 실제로 풀린 뒤에 결과 버퍼를 잡는다(크기 태그만 큰 파일에 미리 큰 메모리를 쓰지 않도록).
            allocate(&mut out, out_len)?;
        }
        store_chunk(
            &geom,
            &piece.data,
            &chunk,
            tiling.chunk_w as usize,
            &mut out,
            &mut row_buf,
        );
        if piece.cut {
            // row_bytes는 0이 아니다(조각 폭·표본 수·표본 바이트가 모두 1 이상).
            let whole_rows = (piece.data.len() as u64 / tiling.row_bytes.max(1)) as usize;
            let read_rows = whole_rows.min(chunk.rows);
            if read_rows < chunk.rows {
                missing.push((
                    chunk.x0,
                    chunk.y0 + read_rows,
                    chunk.y0 + chunk.rows,
                    tiling.chunk_w as usize,
                ));
            }
        }
    }
    if out.is_empty() {
        allocate(&mut out, out_len)?;
    }

    // 10) 색 구성 후처리
    let mut info = RasterInfo {
        alpha_dropped,
        file_bits: bits,
        ..RasterInfo::default()
    };
    if alpha_dropped {
        notes.push(format!(
            "표본 {spp}개 가운데 추가 표본(알파) 1개는 버렸습니다."
        ));
    }
    let mut out_bits = bits;
    let mut channels = out_ch as usize;
    match color {
        Color::Gray { invert } => {
            if invert {
                let max: u16 = if bits == 16 { u16::MAX } else { 255 };
                for v in &mut out {
                    *v = max - (*v).min(max);
                }
                info.white_is_zero = true;
            }
        }
        Color::Rgb => {
            info.was_rgb = true;
            info.rgb_is_gray = out
                .as_chunks::<3>()
                .0
                .iter()
                .all(|p| p[0] == p[1] && p[1] == p[2]);
        }
        Color::Palette => {
            let palette = read_palette(reader, page, bits)?;
            info.was_palette = true;
            info.palette_is_gray = palette.is_gray;
            info.palette_scale = palette.scale;
            out_bits = 16;
            if palette.is_gray {
                for v in &mut out {
                    *v = palette.red[usize::from(*v)];
                }
            } else {
                let mut rgb: Vec<u16> = Vec::new();
                allocate(&mut rgb, out.len().saturating_mul(3))?;
                for (dst, &index) in rgb.as_chunks_mut::<3>().0.iter_mut().zip(&out) {
                    let i = usize::from(index);
                    *dst = [palette.red[i], palette.green[i], palette.blue[i]];
                }
                out = rgb;
                channels = 3;
            }
        }
    }
    if !missing.is_empty() {
        // 반전·팔레트를 거친 뒤에도 못 읽은 곳은 검은색(0)으로 보이게 한다.
        let (w, h) = (width as usize, height as usize);
        for &(x0, y0, y1, chunk_w) in &missing {
            let x1 = x0.saturating_add(chunk_w).min(w);
            for y in y0..y1.min(h) {
                let row = y * w;
                if let Some(span) = out.get_mut((row + x0) * channels..(row + x1) * channels) {
                    span.fill(0);
                }
            }
        }
        let (rows, first) = count_missing_rows(&mut missing, h);
        info.truncated_rows = rows;
        if rows == 0 {
            // 못 읽은 곳이 모두 영상 밖이었다.
        } else if first + rows == h {
            notes.push(format!(
                "파일이 잘려 아래 {rows}행을 읽지 못했습니다(검게 보이는 부분)."
            ));
        } else {
            notes.push(format!(
                "파일이 잘려 {rows}행을 읽지 못했습니다(검게 보이는 부분, {}행부터).",
                first + 1
            ));
        }
    }
    info.notes = notes;

    Ok(Raster {
        width: width as usize,
        height: height as usize,
        channels,
        bits: out_bits,
        data: out,
        info,
    })
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Codec {
    None,
    Lzw,
    Deflate,
    PackBits,
}

impl Codec {
    /// 압축된 1바이트가 풀려서 낼 수 있는 바이트 수의 넉넉한 상한.
    ///
    /// PackBits는 2바이트가 128바이트(64배), Deflate는 약 1,032배, LZW는 9비트 이상인 부호 하나가 최대 4,096바이트다.
    /// 크기 태그만 터무니없이 큰 파일을 압축을 풀기 전에 걸러 내는 데 쓴다.
    fn max_ratio(self) -> u64 {
        match self {
            Codec::None => 1,
            Codec::PackBits => 128,
            Codec::Deflate => 1040,
            Codec::Lzw => 4096,
        }
    }

    fn label(self) -> &'static str {
        match self {
            Codec::None => "압축 없음",
            Codec::Lzw => "LZW",
            Codec::Deflate => "Deflate",
            Codec::PackBits => "PackBits",
        }
    }
}

#[derive(Clone, Copy)]
enum Color {
    Gray { invert: bool },
    Rgb,
    Palette,
}

fn unsupported_compression(code: u16) -> String {
    const SUPPORTED: &str = "지원하는 압축: 없음(1), LZW(5), Deflate(8, 32946), PackBits(32773).";
    let name = tags::compression_name(code);
    if name.starts_with("알 수 없는") {
        format!("알 수 없는 압축 방식(Compression={code})은 지원하지 않습니다. {SUPPORTED}")
    } else {
        format!("{name} 압축(Compression={code})은 지원하지 않습니다. {SUPPORTED}")
    }
}

/// 모든 표본의 비트 수가 같고 8 또는 16인지 본다.
fn uniform_bits(page: &Page, notes: &mut Vec<String>) -> Result<u8, TiffError> {
    let spp = usize::from(page.samples_per_pixel);
    let listed = page.bits_per_sample.as_slice();
    let Some(&first) = listed.first() else {
        return Err(TiffError::Unsupported(
            "BitsPerSample 태그가 없어 TIFF 기본값인 1비트로 봅니다. 1비트(흑백 이진) 영상(BitsPerSample=1)은 지원하지 않습니다. 8비트 또는 16비트만 읽습니다."
                .to_string(),
        ));
    };
    if listed.len() == 1 && spp > 1 {
        notes.push(format!(
            "BitsPerSample이 하나({first})만 적혀 있어 표본 {spp}개에 모두 같은 값으로 읽었습니다."
        ));
    } else if listed.len() < spp {
        return Err(TiffError::Corrupt(format!(
            "BitsPerSample 개수({})가 SamplesPerPixel({spp})보다 적습니다.",
            listed.len()
        )));
    }
    let used = &listed[..listed.len().min(spp)];
    if used.iter().any(|&b| b != first) {
        let parts: Vec<String> = used.iter().take(8).map(u16::to_string).collect();
        return Err(TiffError::Unsupported(format!(
            "표본마다 비트 수가 다른 영상(BitsPerSample={})은 지원하지 않습니다. 모든 표본이 8비트이거나 16비트여야 합니다.",
            parts.join(",")
        )));
    }
    match first {
        8 => Ok(8),
        16 => Ok(16),
        1 => Err(TiffError::Unsupported(
            "1비트(흑백 이진) 영상(BitsPerSample=1)은 지원하지 않습니다. 8비트 또는 16비트만 읽습니다.".to_string(),
        )),
        other => Err(TiffError::Unsupported(format!(
            "표본당 {other}비트 영상(BitsPerSample={other})은 지원하지 않습니다. 8비트 또는 16비트만 읽습니다."
        ))),
    }
}

/// 못 읽은 곳들이 걸친 행 수(겹치는 행은 한 번)와 그 가운데 첫 행. `missing`은 행 순서로 정렬된다.
fn count_missing_rows(
    missing: &mut [(usize, usize, usize, usize)],
    height: usize,
) -> (usize, usize) {
    missing.sort_unstable_by_key(|&(_, y0, y1, _)| (y0, y1));
    let mut rows = 0_usize;
    let mut first = height;
    let mut covered_to = 0_usize;
    for &(_, y0, y1, _) in missing.iter() {
        let (start, end) = (y0.max(covered_to), y1.min(height));
        if start < end {
            first = first.min(start);
            rows += end - start;
            covered_to = end;
        }
    }
    (rows, first)
}

/// 타일 한 변으로 받는 최대 길이: 영상 변을 2의 거듭제곱으로 올린 값과 4096 가운데 큰 값.
///
/// 타일 변은 16의 배수여야 하고(TIFF 6.0), 작은 영상에도 256·512 같은 타일을 흔히 쓴다.
/// 이보다 큰 타일은 정상 파일에서 보기 어렵고, 크기 태그만 키운 파일일 가능성이 크다.
fn tile_side_limit(side: u64) -> u64 {
    side.checked_next_power_of_two()
        .unwrap_or(u64::MAX)
        .max(4096)
}

/// 실패할 수 있는 방식으로 0으로 채운 버퍼를 잡는다.
fn allocate(buffer: &mut Vec<u16>, len: usize) -> Result<(), TiffError> {
    buffer.clear();
    buffer.try_reserve_exact(len).map_err(|_| {
        TiffError::TooLarge(format!(
            "화소를 담을 메모리 {}MiB를 잡지 못했습니다. 다른 프로그램을 닫고 다시 시도해 주세요.",
            (len as u64 * 2) >> 20
        ))
    })?;
    buffer.resize(len, 0);
    Ok(())
}

/// 스트립·타일의 격자.
struct Tiling {
    height: u64,
    /// 조각 폭(스트립은 영상 폭).
    chunk_w: u64,
    /// 조각 높이(스트립은 RowsPerStrip).
    chunk_h: u64,
    /// 가로 조각 수(스트립은 1).
    across: u64,
    /// 면 하나의 조각 수.
    per_plane: u64,
    /// 조각 한 행의 바이트 수.
    row_bytes: u64,
}

struct Chunk {
    /// 위치·길이 배열에서의 번호.
    index: u64,
    plane: usize,
    x0: usize,
    y0: usize,
    /// 이 조각의 데이터 행 수.
    rows: usize,
    /// 풀린 바이트 수.
    expected: u64,
}

impl Tiling {
    /// `k`번째로 읽을 조각. 면 → 세로 → 가로 순서이며, 파일의 위치 배열도 같은 순서다.
    fn chunk(&self, k: u64) -> Chunk {
        let plane = k / self.per_plane;
        let t = k % self.per_plane;
        let x0 = (t % self.across) * self.chunk_w;
        let y0 = (t / self.across) * self.chunk_h;
        // 타일은 영상 밖으로 삐져나가도 늘 꽉 찬 크기로 저장되고, 스트립의 마지막은 남은 행만 있다.
        // 어느 쪽이든 영상 안에 드는 행까지만 풀어 쓴다(행은 앞에서부터 저장되고 차분 복원도 행 단위다).
        // 타일의 나머지 행은 풀지 않으므로, 작은 영상에 큰 타일을 적은 파일도 영상 크기만큼만 메모리를 쓴다.
        let rows = self.chunk_h.min(self.height.saturating_sub(y0));
        Chunk {
            index: k,
            plane: plane as usize,
            x0: x0 as usize,
            y0: y0 as usize,
            rows: rows as usize,
            expected: rows * self.row_bytes,
        }
    }
}

/// 조각의 압축된 바이트를 찾아 푸는 곳.
struct ChunkSource<'a> {
    reader: Reader<'a>,
    offsets: UArray<'a>,
    counts: Option<UArray<'a>>,
    codec: Codec,
    what: &'static str,
    /// 파일 끝을 넘는 조각을 있는 데까지 읽을지([`DecodeOptions::allow_truncated`]).
    lenient: bool,
}

/// 조각의 저장된 바이트.
struct Raw<'a> {
    data: &'a [u8],
    /// 길이를 계산해서 정했는지.
    computed: bool,
    /// 파일 끝에서 잘려 필요한 것보다 적게 있는지(관대 모드에서만 true).
    cut: bool,
}

/// 풀린 조각.
struct Piece<'a> {
    data: Cow<'a, [u8]>,
    /// 파일 끝에서 잘려 `data`가 필요한 길이보다 짧을 수 있는지(관대 모드에서만 true).
    cut: bool,
}

impl<'a> ChunkSource<'a> {
    /// `index`번째 조각의 저장된 바이트. 압축이 없으면 필요한 길이(`expected`)만큼만 돌려준다.
    fn raw(&self, index: u64, expected: u64) -> Result<Raw<'a>, TiffError> {
        self.raw_with(index, expected, self.lenient)
    }

    /// 관대 모드를 끈 읽기가 낼 오류.
    fn strict_error(&self, index: u64, expected: u64) -> TiffError {
        match self.raw_with(index, expected, false) {
            Err(e) => e,
            Ok(_) => TiffError::Corrupt(format!(
                "{} {}이(가) 파일 범위를 벗어납니다.",
                self.what,
                index + 1
            )),
        }
    }

    fn raw_with(&self, index: u64, expected: u64, lenient: bool) -> Result<Raw<'a>, TiffError> {
        let what = self.what;
        let number = index + 1;
        let file_len = self.reader.size();
        let Some(offset) = self.offsets.get(index) else {
            return Err(TiffError::Corrupt(format!(
                "{what} {number}의 위치를 읽을 수 없습니다."
            )));
        };
        let recorded = self
            .counts
            .as_ref()
            .and_then(|c| c.get(index))
            .filter(|&c| c != 0);
        let (len, computed) = match (recorded, self.codec) {
            (Some(len), _) => (len, false),
            // 압축이 없으면 길이는 크기에서 정해진다.
            (None, Codec::None) => (expected, true),
            // 압축된 조각의 길이가 없으면 다음 조각 위치(없으면 파일 끝)까지로 본다(libtiff와 같은 어림).
            (None, _) => {
                let next = self
                    .offsets
                    .get(index + 1)
                    .filter(|&next| next > offset)
                    .unwrap_or(file_len);
                (next.saturating_sub(offset), true)
            }
        };
        let (data, cut) = match self.reader.slice(offset, len) {
            Some(data) => (data, false),
            // 관대 모드: 위치가 파일 안이면 파일 끝까지, 밖이면 빈 조각으로 본다.
            None if lenient => {
                let rest = file_len.saturating_sub(offset);
                (self.reader.slice(offset, rest).unwrap_or(&[]), true)
            }
            None => {
                return Err(TiffError::Corrupt(format!(
                    "{what} {number}이(가) 파일 범위를 벗어납니다(위치 {offset}, 길이 {len}바이트, 파일 길이 {file_len}바이트)."
                )));
            }
        };
        if self.codec == Codec::None {
            if let Some(needed) = usize::try_from(expected).ok().and_then(|n| data.get(..n)) {
                return Ok(Raw {
                    data: needed,
                    computed,
                    cut: false,
                });
            }
            if cut {
                return Ok(Raw {
                    data,
                    computed,
                    cut,
                });
            }
            return Err(TiffError::Corrupt(format!(
                "{what} {number}의 길이가 모자랍니다(필요 {expected}바이트, 적힌 길이 {len}바이트)."
            )));
        }
        if !cut && expected > len.saturating_mul(self.codec.max_ratio()) {
            return Err(TiffError::Corrupt(format!(
                "{what} {number}: {} 압축된 {len}바이트로는 필요한 {expected}바이트가 나올 수 없습니다(크기 태그가 잘못됐을 수 있음).",
                self.codec.label()
            )));
        }
        Ok(Raw {
            data,
            computed,
            cut,
        })
    }

    /// `index`번째 조각을 풀어 `expected`바이트 이상을 돌려준다.
    /// 관대 모드에서 파일 끝에 잘린 조각은 풀린 데까지(풀지 못하면 빈 것)를 `cut`과 함께 돌려준다.
    fn unpack(&self, index: u64, expected: u64) -> Result<Piece<'a>, TiffError> {
        let what = self.what;
        let number = index + 1;
        let raw = self.raw(index, expected)?;
        let Ok(max_output) = usize::try_from(expected) else {
            return Err(TiffError::TooLarge(format!(
                "{what} {number}이(가) 너무 큽니다({expected}바이트)."
            )));
        };
        let cut = raw.cut;
        let unpacked = match self.codec {
            Codec::None => {
                return Ok(Piece {
                    data: Cow::Borrowed(raw.data),
                    cut,
                });
            }
            _ if cut && raw.data.is_empty() => Ok(Vec::new()),
            Codec::Lzw => pg_codec::lzw::decode_tiff_lzw(raw.data, max_output),
            Codec::Deflate => pg_codec::inflate::zlib_decompress(raw.data, max_output),
            Codec::PackBits => pg_codec::packbits::decode_packbits(raw.data, max_output),
        };
        let data = match unpacked {
            Ok(data) => data,
            // 잘린 압축 자료는 대개 끝에서 풀기가 실패한다. 이 조각은 통째로 못 읽은 것으로 둔다.
            Err(_) if cut => Vec::new(),
            Err(e) => {
                return Err(TiffError::Corrupt(format!(
                    "{what} {number}의 {} 압축을 풀지 못했습니다: {e}",
                    self.codec.label()
                )));
            }
        };
        if data.len() < max_output && !cut {
            return Err(TiffError::Corrupt(format!(
                "{what} {number}의 {} 압축을 풀었더니 {}바이트로, 필요한 {expected}바이트보다 짧습니다.",
                self.codec.label(),
                data.len()
            )));
        }
        Ok(Piece {
            data: Cow::Owned(data),
            cut,
        })
    }
}

/// 조각을 결과 버퍼에 옮길 때 쓰는 영상 구성.
struct Geom {
    width: usize,
    height: usize,
    /// 결과에 남기는 채널 수(알파 제외).
    out_ch: usize,
    /// 표본 하나의 바이트 수(1 또는 2).
    bps: usize,
    /// 조각 안에서 화소 하나의 표본 수(면 분리면 1).
    chunk_samples: usize,
    planar: bool,
    predictor: bool,
    little: bool,
}

/// 풀린 조각 하나를 결과 버퍼의 제자리에 옮긴다.
///
/// 순서: (1) 표본 읽기(16비트는 파일의 엔디안대로) → (2) 가로 차분 복원(엔디안 변환 뒤, 표본별)
/// → (3) 영상 안에 드는 부분만, 남길 채널만 옮기기.
fn store_chunk(
    geom: &Geom,
    data: &[u8],
    chunk: &Chunk,
    chunk_w: usize,
    out: &mut [u16],
    row_buf: &mut Vec<u16>,
) {
    let cs = geom.chunk_samples;
    let row_samples = chunk_w * cs;
    let row_bytes = row_samples * geom.bps;
    if chunk.x0 >= geom.width || row_bytes == 0 {
        return;
    }
    let visible = chunk_w.min(geom.width - chunk.x0);
    row_buf.clear();
    row_buf.resize(row_samples, 0);

    for (r, src) in data.chunks_exact(row_bytes).take(chunk.rows).enumerate() {
        let y = chunk.y0 + r;
        if y >= geom.height {
            break;
        }
        if geom.bps == 1 {
            for (dst, &byte) in row_buf.iter_mut().zip(src) {
                *dst = u16::from(byte);
            }
        } else {
            for (dst, &pair) in row_buf.iter_mut().zip(src.as_chunks::<2>().0) {
                *dst = if geom.little {
                    u16::from_le_bytes(pair)
                } else {
                    u16::from_be_bytes(pair)
                };
            }
        }
        if geom.predictor {
            let mask: u16 = if geom.bps == 1 { 0x00FF } else { 0xFFFF };
            match cs {
                1 => undo_differencing::<1>(row_buf, mask),
                2 => undo_differencing::<2>(row_buf, mask),
                3 => undo_differencing::<3>(row_buf, mask),
                4 => undo_differencing::<4>(row_buf, mask),
                // 표본 수는 디코드 전에 4 이하로 검사하지만, 그 밖의 값에도 같은 뜻으로 동작하게 둔다.
                _ => {
                    for i in cs..row_samples {
                        row_buf[i] = row_buf[i].wrapping_add(row_buf[i - cs]) & mask;
                    }
                }
            }
        }
        let base = (y * geom.width + chunk.x0) * geom.out_ch;
        let Some(dst_row) = out.get_mut(base..base + visible * geom.out_ch) else {
            return;
        };
        if geom.planar {
            for (dst, &sample) in dst_row.chunks_exact_mut(geom.out_ch).zip(row_buf.iter()) {
                dst[chunk.plane] = sample;
            }
        } else if cs == geom.out_ch {
            dst_row.copy_from_slice(&row_buf[..visible * cs]);
        } else {
            for (dst, pixel) in dst_row
                .chunks_exact_mut(geom.out_ch)
                .zip(row_buf.chunks_exact(cs))
            {
                dst.copy_from_slice(&pixel[..geom.out_ch]);
            }
        }
    }
}

/// 가로 차분(Predictor=2)을 되돌린다: 표본마다 왼쪽 화소의 같은 표본을 더한다. `N`은 화소당 표본 수.
///
/// 누적 합을 지역 변수로 들고 가서 행 버퍼를 다시 읽지 않는다(행 버퍼를 거치면 화소마다 저장 뒤 읽기를
/// 기다리게 돼 몇 배 느리다). 합은 16비트로 돌게 두고 저장할 때만 `mask`를 씌운다. 8비트에서
/// (합 mod 65536) mod 256 = 합 mod 256이므로 결과는 같다. 첫 화소는 0에 더하므로 그대로다.
fn undo_differencing<const N: usize>(row: &mut [u16], mask: u16) {
    let mut sums = [0_u16; N];
    for pixel in row.as_chunks_mut::<N>().0 {
        for (sum, sample) in sums.iter_mut().zip(pixel.iter_mut()) {
            *sum = sum.wrapping_add(*sample);
            *sample = *sum & mask;
        }
    }
}

struct Palette {
    red: Vec<u16>,
    green: Vec<u16>,
    blue: Vec<u16>,
    is_gray: bool,
    scale: PaletteScale,
}

/// ColorMap(320)을 파일에서 읽는다. 항목은 빨강 전부, 초록 전부, 파랑 전부 순서다.
fn read_palette(reader: Reader<'_>, page: &Page, bits: u8) -> Result<Palette, TiffError> {
    let Some(entry) = page.entry(320) else {
        return Err(TiffError::Corrupt(
            "팔레트 영상(PhotometricInterpretation=3)인데 ColorMap 태그(320)가 없습니다."
                .to_string(),
        ));
    };
    if entry.field_type != 3 {
        return Err(TiffError::Corrupt(format!(
            "ColorMap의 값 형식이 SHORT가 아닙니다(형식 {} {}).",
            entry.field_type, entry.type_name
        )));
    }
    let array = UArray::from_entry(reader, entry).map_err(TiffError::Corrupt)?;
    let size: u64 = 1 << bits;
    if array.count < size * 3 {
        return Err(TiffError::Corrupt(format!(
            "ColorMap 항목 수가 모자랍니다({bits}비트 팔레트에는 {}개가 필요한데 {}개뿐).",
            size * 3,
            array.count
        )));
    }
    // 표준대로면 항목 수는 정확히 3×2^비트다. 더 많으면 3등분한 자리를 각 색의 시작으로 본다.
    let plane = if array.count.is_multiple_of(3) {
        array.count / 3
    } else {
        size
    };
    let read_plane = |start: u64| -> Vec<u16> {
        (0..size)
            .map(|i| array.get(start + i).map_or(0, |v| v as u16))
            .collect()
    };
    let red = read_plane(0);
    let green = read_plane(plane);
    let blue = read_plane(plane * 2);
    let is_gray = red == green && green == blue;
    let all = || red.iter().chain(&green).chain(&blue);
    let scale = if all().all(|&v| v % 257 == 0) {
        PaletteScale::Times257
    } else if all().all(|&v| v % 256 == 0) {
        PaletteScale::Times256
    } else {
        PaletteScale::Full16
    };
    Ok(Palette {
        red,
        green,
        blue,
        is_gray,
        scale,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn raster(channels: usize, bits: u8, data: Vec<u16>, info: RasterInfo) -> Raster {
        let pixels = data.len() / channels;
        Raster {
            width: pixels,
            height: 1,
            channels,
            bits,
            data,
            info,
        }
    }

    #[test]
    fn luma_is_identity_for_gray_and_matches_bt601_rounding() {
        for v in [0_u16, 1, 127, 255, 4096, 65535] {
            assert_eq!(luma(v, v, v), v);
        }
        // (299*255 + 500) / 1000 = 76.745 → 76, (587*255 + 500) / 1000 = 150.185 → 150, (114*255 + 500) / 1000 = 29.57 → 29
        assert_eq!(luma(255, 0, 0), 76);
        assert_eq!(luma(0, 255, 0), 150);
        assert_eq!(luma(0, 0, 255), 29);
        assert_eq!(luma(65535, 65535, 0), 58064);
    }

    #[test]
    fn to_gray_keeps_gray_values_and_uses_luma_for_color() {
        let gray = raster(1, 16, vec![0, 300, 65535], RasterInfo::default());
        assert_eq!(gray.to_gray(), gray);
        let rgb = raster(
            3,
            8,
            vec![10, 10, 10, 255, 0, 0, 1, 2, 3],
            RasterInfo::default(),
        );
        let g = rgb.to_gray();
        assert_eq!((g.channels, g.bits), (1, 8));
        assert_eq!(g.data, vec![10, 76, 2]);
    }

    #[test]
    fn to_gray_restores_exact_8bit_values_from_scaled_palettes() {
        let info257 = RasterInfo {
            was_palette: true,
            palette_is_gray: true,
            palette_scale: PaletteScale::Times257,
            ..RasterInfo::default()
        };
        let g = raster(1, 16, vec![0, 257, 65535, 32896], info257).to_gray();
        assert_eq!(
            (g.bits, g.data.as_slice()),
            (8, [0_u16, 1, 255, 128].as_slice())
        );
        // 한 번 더 불러도 다시 나누지 않는다.
        assert_eq!(g.to_gray().data, vec![0, 1, 255, 128]);

        let info256 = RasterInfo {
            was_palette: true,
            palette_is_gray: true,
            palette_scale: PaletteScale::Times256,
            ..RasterInfo::default()
        };
        let g = raster(1, 16, vec![0, 256, 65280], info256).to_gray();
        assert_eq!((g.bits, g.data.as_slice()), (8, [0_u16, 1, 255].as_slice()));

        // 8비트로 되돌릴 수 없는 팔레트는 16비트 값을 그대로 지킨다.
        let info_full = RasterInfo {
            was_palette: true,
            palette_is_gray: true,
            palette_scale: PaletteScale::Full16,
            ..RasterInfo::default()
        };
        let g = raster(1, 16, vec![0, 1000, 65535], info_full).to_gray();
        assert_eq!(
            (g.bits, g.data.as_slice()),
            (16, [0_u16, 1000, 65535].as_slice())
        );

        // 색 팔레트는 8비트로 되돌린 뒤 휘도를 낸다.
        let color = RasterInfo {
            was_palette: true,
            palette_scale: PaletteScale::Times257,
            ..RasterInfo::default()
        };
        let g = raster(3, 16, vec![65535, 0, 0], color).to_gray();
        assert_eq!((g.bits, g.data.as_slice()), (8, [76_u16].as_slice()));
    }

    #[test]
    fn eight_bit_input_passes_through_unwindowed() {
        let r = raster(1, 8, vec![0, 7, 200, 255], RasterInfo::default());
        let w = r.to_u8_percentile(DEFAULT_LO_PERCENT, DEFAULT_HI_PERCENT);
        assert_eq!(w.image.data, vec![0, 7, 200, 255]);
        assert_eq!((w.lo, w.hi, w.windowed), (0, 255, false));
    }

    #[test]
    fn percentile_window_uses_documented_ranks_and_rounding() {
        // 값 0..=1000이 한 번씩(N=1001). 0.1% → 순위 floor(1000*1000/1e6)=1 → 값 1, 99.9% → 순위 ceil(999000*1000/1e6)=999 → 값 999.
        let data: Vec<u16> = (0..=1000).collect();
        let r = raster(1, 16, data, RasterInfo::default());
        let w = r.to_u8_percentile(0.1, 99.9);
        assert_eq!((w.lo, w.hi, w.windowed), (1, 999, true));
        assert_eq!(w.image.data[0], 0);
        assert_eq!(w.image.data[1], 0);
        assert_eq!(w.image.data[999], 255);
        assert_eq!(w.image.data[1000], 255);
        // (500-1)*255/998 = 127.5 → 정확히 .5는 올림 → 128
        assert_eq!(w.image.data[500], 128);
        // (2-1)*255/998 = 0.2555 → 0, (3-1)*255/998 = 0.511 → 1
        assert_eq!(w.image.data[2], 0);
        assert_eq!(w.image.data[3], 1);
    }

    #[test]
    fn percentile_window_handles_flat_and_odd_arguments() {
        let flat = raster(1, 16, vec![5000; 10], RasterInfo::default());
        let w = flat.to_u8_percentile(0.1, 99.9);
        assert_eq!((w.lo, w.hi), (5000, 5000));
        assert!(w.image.data.iter().all(|&v| v == 0));

        let two = raster(1, 16, vec![100, 100, 100, 900], RasterInfo::default());
        // 창이 뒤집혀 들어와도, NaN이 들어와도 panic하지 않고 같은 결과를 낸다.
        let a = two.to_u8_percentile(0.0, 100.0);
        let b = two.to_u8_percentile(100.0, 0.0);
        assert_eq!(a, b);
        assert_eq!((a.lo, a.hi), (100, 900));
        assert_eq!(a.image.data, vec![0, 0, 0, 255]);
        let c = two.to_u8_percentile(f64::NAN, f64::NAN);
        assert_eq!(c.image.data.len(), 4);
        let empty = raster(1, 16, Vec::new(), RasterInfo::default());
        assert!(empty.to_u8_percentile(0.1, 99.9).image.data.is_empty());
    }

    #[test]
    fn unsupported_compression_message_names_the_method_and_code() {
        assert!(
            unsupported_compression(7).starts_with("JPEG 압축(Compression=7)은 지원하지 않습니다")
        );
        assert!(unsupported_compression(4).contains("CCITT Group 4 팩스 압축(Compression=4)"));
        assert!(unsupported_compression(999).starts_with("알 수 없는 압축 방식(Compression=999)"));
    }
}
