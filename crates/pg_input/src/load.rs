//! 올린 파일(TIFF·PNG·JPEG)을 분석용 8비트 영상으로 읽는다: 쪽 고르기, 회색·8비트 바꾸기, 데이터 바 잘라 내기,
//! 내용 지문. 형식은 앞 바이트로 가린다([`crate::format::detect_format`]).

use pg_img::Gray8;
use pg_tiff::fei::{self, FeiInfo, MetaDatabar};
use pg_tiff::{
    DEFAULT_HI_PERCENT, DEFAULT_LO_PERCENT, DatabarEstimate, Raster, RasterInfo, TiffFile,
};

use crate::error::InputError;
use crate::format::{self, SourceFormat, detect_format};
use crate::meta::{MetaSummary, summarize};
use crate::sha256::sha256_hex;

/// 파일 크기 기본 한도(1GiB).
pub const DEFAULT_MAX_FILE_BYTES: u64 = 1 << 30;
/// 주 영상 화소 수 기본 한도(1억 화소).
pub const DEFAULT_MAX_PIXELS: u64 = 100_000_000;

/// 읽기 설정.
#[derive(Debug, Clone, PartialEq)]
pub struct LoadOptions {
    /// 파일 크기 한도(바이트). 넘으면 [`InputError::FileTooLarge`].
    pub max_file_bytes: u64,
    /// 주 영상 화소 수 한도. 넘으면 화소를 읽기 전에 [`InputError::TooManyPixels`].
    pub max_pixels: u64,
    /// 16비트를 8비트로 바꿀 때 백분위 창의 아래쪽(%). 기본 0.1.
    pub lo_percent: f64,
    /// 16비트를 8비트로 바꿀 때 백분위 창의 위쪽(%). 기본 99.9.
    pub hi_percent: f64,
    /// 사용자가 화면에서 정한 데이터 바 높이(행). `Some(0)`은 "자르지 않음"이다. `None`이면 자동.
    pub databar_rows: Option<u32>,
}

impl Default for LoadOptions {
    fn default() -> Self {
        LoadOptions {
            max_file_bytes: DEFAULT_MAX_FILE_BYTES,
            max_pixels: DEFAULT_MAX_PIXELS,
            lo_percent: DEFAULT_LO_PERCENT,
            hi_percent: DEFAULT_HI_PERCENT,
            databar_rows: None,
        }
    }
}

impl LoadOptions {
    /// 설정이 쓸 수 있는 값인지 본다.
    pub fn validate(&self) -> Result<(), InputError> {
        if self.max_file_bytes == 0 || self.max_pixels == 0 {
            return Err(InputError::InvalidOptions(
                "파일 크기 한도와 화소 수 한도는 1 이상이어야 합니다.".to_string(),
            ));
        }
        let ok = |p: f64| p.is_finite() && (0.0..=100.0).contains(&p);
        if !ok(self.lo_percent) || !ok(self.hi_percent) || self.lo_percent >= self.hi_percent {
            return Err(InputError::InvalidOptions(format!(
                "백분위 창은 0~100% 안에서 아래쪽이 위쪽보다 작아야 합니다(지금 {}~{}%).",
                self.lo_percent, self.hi_percent
            )));
        }
        Ok(())
    }
}

/// 쪽 정보.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PageSummary {
    /// 최상위 쪽 수.
    pub total_pages: usize,
    /// 축소판으로 보이는 쪽 수.
    pub thumbnail_pages: usize,
    /// 분석한 쪽 번호(0부터). 축소판이 아닌 첫 쪽이다.
    pub analyzed_page: usize,
    /// 여러 쪽 TIFF라 한 쪽만 분석했는지("첫 쪽만 분석" 표시).
    pub first_page_only: bool,
    /// 화면·보고서에 보일 문장. 한 쪽짜리면 `None`.
    pub note: Option<String>,
}

/// 화소를 회색·8비트로 바꾼 내용.
#[derive(Debug, Clone, PartialEq)]
pub struct PixelConversion {
    /// 파일에 적힌 표본당 비트 수(8 또는 16).
    pub file_bits: u8,
    /// RGB였는지(회색으로 바꿈).
    pub was_rgb: bool,
    /// 팔레트였는지(ColorMap을 적용해 회색으로 바꿈).
    pub was_palette: bool,
    /// WhiteIsZero여서 반전했는지.
    pub white_is_zero: bool,
    /// 알파 채널을 버렸는지.
    pub alpha_dropped: bool,
    /// 16비트 값을 백분위 창으로 8비트로 바꿨는지("8비트로 바꿈" 표시).
    pub converted_to_8bit: bool,
    /// 쓴 창의 아래 값(이 값 이하는 0). 바꾸지 않았으면 0.
    pub window_lo: u16,
    /// 쓴 창의 위 값(이 값 이상은 255). 바꾸지 않았으면 255.
    pub window_hi: u16,
    /// 창을 정한 백분위(%) 아래쪽.
    pub lo_percent: f64,
    /// 창을 정한 백분위(%) 위쪽.
    pub hi_percent: f64,
    /// 화면·보고서에 보일 한 줄 요약.
    pub label: String,
    /// 디코드하며 알게 된 사항(한국어).
    pub notes: Vec<String>,
}

/// 데이터 바 높이를 정한 근거.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DatabarBasis {
    /// 사용자가 화면에서 정했다.
    Manual,
    /// 장비 정보와 화소 추정이 같다(둘 다 "없음"인 경우 포함).
    MetaAndPixels,
    /// 장비 정보로 정했다(화소 추정과 다르거나 화소로는 찾지 못함).
    Meta,
    /// 장비 정보에 단서가 없어 화소 추정으로만 정했다.
    PixelsOnly,
    /// 장비 정보에도 화소에도 단서가 없어 자르지 않았다.
    NoEvidence,
}

impl DatabarBasis {
    /// 기계가 읽는 이름.
    pub fn id(self) -> &'static str {
        match self {
            DatabarBasis::Manual => "manual",
            DatabarBasis::MetaAndPixels => "meta_and_pixels",
            DatabarBasis::Meta => "meta",
            DatabarBasis::PixelsOnly => "pixels_only",
            DatabarBasis::NoEvidence => "no_evidence",
        }
    }

    /// 화면에 보일 이름.
    pub fn label(self) -> &'static str {
        match self {
            DatabarBasis::Manual => "사용자 지정",
            DatabarBasis::MetaAndPixels => "장비 정보와 화소 추정 일치",
            DatabarBasis::Meta => "장비 정보",
            DatabarBasis::PixelsOnly => "화소 추정",
            DatabarBasis::NoEvidence => "단서 없음",
        }
    }

    /// [`DatabarBasis::id`]의 역.
    pub fn from_id(id: &str) -> Option<DatabarBasis> {
        [
            DatabarBasis::Manual,
            DatabarBasis::MetaAndPixels,
            DatabarBasis::Meta,
            DatabarBasis::PixelsOnly,
            DatabarBasis::NoEvidence,
        ]
        .into_iter()
        .find(|b| b.id() == id)
    }
}

/// 잘라 낸 데이터 바.
#[derive(Debug, Clone, PartialEq)]
pub struct DatabarCut {
    /// 잘라 낸 아래 띠의 높이(행). 0이면 자르지 않았다.
    pub rows: usize,
    /// 근거.
    pub basis: DatabarBasis,
    /// 사용자가 화면에서 확인해야 하는지("확인 필요").
    pub needs_check: bool,
    /// 장비 정보로 본 높이(`pg_tiff::fei::metadata_databar`).
    pub meta_rows: Option<u64>,
    /// 화소로 본 높이(`pg_tiff::estimate_databar`).
    pub pixel_rows: Option<usize>,
    /// 화소 추정의 확신 정도(0~1).
    pub pixel_confidence: Option<f64>,
    /// 화면에 보일 설명.
    pub note: String,
}

/// 장비 정보 읽기 결과와 원래 영상 크기. [`crate::decide`]의 입력이다.
#[derive(Debug, Clone, PartialEq)]
pub struct InputMeta {
    /// 원본 형식. PNG·JPEG는 장비 정보가 없다(`fei`는 빈 결과).
    pub format: SourceFormat,
    /// 주 영상 쪽 번호(0부터).
    pub main_page: usize,
    /// 주 영상의 폭(화소).
    pub width: u64,
    /// 주 영상의 높이(화소, 데이터 바 포함).
    pub height: u64,
    /// 파일 구조 한 줄 요약(TIFF는 `pg_tiff`의 요약, PNG·JPEG는 "PNG · 640x480 · 8비트 RGB · 인터레이스 없음" 꼴).
    pub structure_line: String,
    /// TIFF 구조를 읽으며 남긴 경고.
    pub tiff_warnings: Vec<String>,
    /// `pg_tiff::fei::read_fei`의 결과(블록, 값, CASE 잠정 추정, 화소 크기, 데이터 바).
    pub fei: FeiInfo,
    /// 보고서 자동 채움용 요약.
    pub summary: MetaSummary,
    /// 장비 정보의 SystemType에 "(synthetic sample)"이 있는지(이 프로그램이 만든 합성 예시).
    pub synthetic_sample: bool,
}

/// 읽어 낸 이미지.
#[derive(Debug, Clone, PartialEq)]
pub struct LoadedImage {
    /// 올린 파일 이름(경로 포함일 수 있다).
    pub name: String,
    /// 파일 바이트의 SHA-256(소문자 16진 64자). 같은 내용 가려내기에 쓴다.
    pub fingerprint: String,
    /// 파일 크기(바이트).
    pub file_size: u64,
    /// 분석용 8비트 회색 영상(데이터 바를 잘라 낸 것).
    pub image: Gray8,
    /// 원래 폭(화소).
    pub original_width: usize,
    /// 원래 높이(화소, 데이터 바 포함).
    pub original_height: usize,
    /// 쪽 정보.
    pub pages: PageSummary,
    /// 회색·8비트로 바꾼 내용.
    pub pixels: PixelConversion,
    /// 잘라 낸 데이터 바.
    pub databar: DatabarCut,
    /// 잘라 낸 데이터 바 띠(확인 화면용). 장비 정보 글자와 label 칸(조건 이름이 있을 수 있다)이 보이므로
    /// 이름을 가리는 단계에서는 보이지 않는다. 16비트 영상은 영상 전체로 정한 창으로 8비트화한 것이다.
    pub databar_image: Option<Gray8>,
    /// 장비 정보.
    pub meta: InputMeta,
    /// 화면에 보일 경고(한국어).
    pub warnings: Vec<String>,
}

fn file_checks(bytes: &[u8], opts: &LoadOptions) -> Result<(), InputError> {
    opts.validate()?;
    if bytes.is_empty() {
        return Err(InputError::Empty);
    }
    let size = bytes.len() as u64;
    if size > opts.max_file_bytes {
        return Err(InputError::FileTooLarge {
            size,
            limit: opts.max_file_bytes,
        });
    }
    Ok(())
}

fn meta_from_file(file: &TiffFile) -> Result<InputMeta, InputError> {
    let Some(page) = file.main() else {
        return Err(InputError::NoImage(
            "TIFF에 영상 쪽이 하나도 없습니다.".to_string(),
        ));
    };
    let (Some(width), Some(height)) = (page.width, page.height) else {
        return Err(InputError::NoImage(
            "주 영상 쪽에 폭 또는 높이 태그(ImageWidth, ImageLength)가 없습니다.".to_string(),
        ));
    };
    if width == 0 || height == 0 {
        return Err(InputError::NoImage(format!(
            "주 영상의 크기가 {width}x{height}라 분석할 화소가 없습니다."
        )));
    }
    let fei = fei::read_fei(file);
    let summary = summarize(&fei);
    let synthetic_sample = fei
        .facts
        .system_type
        .as_ref()
        .is_some_and(|f| f.raw.contains("(synthetic sample)"));
    Ok(InputMeta {
        format: SourceFormat::Tiff,
        main_page: file.main_page_index(),
        width,
        height,
        structure_line: file.structure_line(),
        tiff_warnings: file.warnings.clone(),
        fei,
        summary,
        synthetic_sample,
    })
}

/// 화소를 읽지 않고 구조와 장비 정보만 읽는다(올린 목록을 빨리 보일 때). 한도 검사는 [`load`]와 같다.
pub fn read_meta(bytes: &[u8], opts: &LoadOptions) -> Result<InputMeta, InputError> {
    file_checks(bytes, opts)?;
    let meta = match detect_format(bytes)? {
        SourceFormat::Tiff => meta_from_file(&pg_tiff::parse(bytes)?)?,
        f => format::plain_meta(f, &format::header(bytes, f)?),
    };
    pixel_limit(&meta, opts)?;
    Ok(meta)
}

fn pixel_limit(meta: &InputMeta, opts: &LoadOptions) -> Result<(), InputError> {
    let too_many = meta
        .width
        .checked_mul(meta.height)
        .is_none_or(|n| n > opts.max_pixels);
    if too_many {
        return Err(InputError::TooManyPixels {
            width: meta.width,
            height: meta.height,
            limit: opts.max_pixels,
        });
    }
    Ok(())
}

fn page_summary(file: &TiffFile) -> PageSummary {
    let total_pages = file.pages.len();
    let thumbnail_pages = file.pages.iter().filter(|p| p.is_thumbnail).count();
    let analyzed_page = file.main_page_index();
    let first_page_only = total_pages > 1;
    let note = first_page_only.then(|| {
        format!(
            "여러 쪽 TIFF입니다({total_pages}쪽, 축소판 {thumbnail_pages}쪽). 축소판이 아닌 첫 쪽({}쪽째)만 분석합니다.",
            analyzed_page + 1
        )
    });
    PageSummary {
        total_pages,
        thumbnail_pages,
        analyzed_page,
        first_page_only,
        note,
    }
}

/// 장비 정보와 화소 추정으로 잘라 낼 데이터 바 높이를 정한다.
///
/// 규칙
/// 1. 사용자가 정한 높이가 있으면 그것을 쓴다(영상 높이보다 작아야 한다).
/// 2. 장비 정보의 높이(`DatabarHeight` 또는 TIFF 높이 − `ResolutionY`)가 있으면 그것을 쓴다. 화소 추정과
///    같거나, 장비 정보의 두 단서가 서로 같으면 확인이 필요 없다. 아니면 "확인 필요"다.
/// 3. 장비 정보에 단서가 없고 화소 추정만 있으면 그것을 쓰고 "확인 필요"다.
/// 4. 둘 다 없으면 자르지 않는다.
///
/// 장비 정보의 높이가 영상 높이 이상이면 쓰지 않고(3·4로 넘어간다) "확인 필요"로 둔다.
pub fn choose_databar(
    meta: &MetaDatabar,
    pixel: Option<&DatabarEstimate>,
    manual: Option<u32>,
    height: usize,
) -> Result<DatabarCut, InputError> {
    let pixel_rows = pixel.map(|p| p.height);
    let pixel_confidence = pixel.map(|p| p.confidence);
    let make = |rows: usize, basis, needs_check, note: String| DatabarCut {
        rows,
        basis,
        needs_check,
        meta_rows: meta.height,
        pixel_rows,
        pixel_confidence,
        note,
    };
    if let Some(rows) = manual {
        let rows = rows as usize;
        if rows >= height {
            return Err(InputError::InvalidOptions(format!(
                "데이터 바 높이 {rows}행이 영상 높이 {height}행 이상입니다. 더 작은 값을 넣어 주세요."
            )));
        }
        let note = if rows == 0 {
            "사용자가 데이터 바를 자르지 않도록 정했습니다.".to_string()
        } else {
            format!("사용자가 정한 대로 아래 {rows}행을 데이터 바로 잘라 냈습니다.")
        };
        return Ok(make(rows, DatabarBasis::Manual, false, note));
    }
    let meta_usable = meta.height.filter(|&m| m < height as u64);
    let mut prefix = String::new();
    if let Some(m) = meta.height
        && meta_usable.is_none()
    {
        prefix = format!(
            "장비 정보의 데이터 바 높이 {m}행이 영상 높이 {height}행 이상이라 쓰지 않았습니다. "
        );
    }
    let meta_bad = !prefix.is_empty();
    match (meta_usable, pixel_rows) {
        (Some(m), p) => {
            let m = m as usize;
            let agrees = p.unwrap_or(0) == m;
            let doubly = meta.from_key.is_some() && meta.from_key == meta.from_resolution;
            let needs_check = !(agrees || doubly);
            let basis = if agrees {
                DatabarBasis::MetaAndPixels
            } else {
                DatabarBasis::Meta
            };
            let mut note = match (m, p) {
                (0, None) => {
                    "장비 정보와 화소 추정 모두 데이터 바가 없다고 봅니다. 자르지 않았습니다."
                        .to_string()
                }
                (0, Some(p)) => format!(
                    "장비 정보는 데이터 바가 없다고 하지만 화소로는 아래 {p}행이 데이터 바처럼 보입니다. 장비 정보대로 자르지 않았습니다."
                ),
                (m, Some(p)) if p == m => {
                    format!(
                        "장비 정보와 화소 추정이 모두 데이터 바 {m}행이라 아래 {m}행을 잘라 냈습니다."
                    )
                }
                (m, Some(p)) => format!(
                    "장비 정보(데이터 바 {m}행)와 화소 추정({p}행)이 다릅니다. 장비 정보대로 아래 {m}행을 잘라 냈습니다."
                ),
                (m, None) => format!(
                    "장비 정보대로 아래 {m}행을 데이터 바로 잘라 냈습니다(화소로는 데이터 바를 찾지 못함)."
                ),
            };
            if needs_check {
                note.push_str(" 확인 필요: 잘린 위치가 맞는지 화면에서 봐 주세요.");
            }
            Ok(make(m, basis, needs_check, note))
        }
        (None, Some(p)) => Ok(make(
            p,
            DatabarBasis::PixelsOnly,
            true,
            format!(
                "{prefix}장비 정보에 데이터 바 단서가 없어 화소 추정대로 아래 {p}행을 잘라 냈습니다. 확인 필요: 잘린 위치가 맞는지 화면에서 봐 주세요."
            ),
        )),
        (None, None) => Ok(make(
            0,
            DatabarBasis::NoEvidence,
            meta_bad,
            format!(
                "{prefix}장비 정보와 화소 어느 쪽에도 데이터 바 단서가 없어 자르지 않았습니다."
            ),
        )),
    }
}

fn to_img(image: pg_tiff::Gray8) -> Result<Gray8, InputError> {
    Gray8::from_vec(image.width, image.height, image.data).map_err(|e| {
        InputError::NoImage(format!("디코드한 화소 수가 영상 크기와 맞지 않습니다: {e}"))
    })
}

/// 8비트 영상의 `start`행부터 `end`행 앞까지를 떼어 낸다. 범위는 호출자가 검사한다.
fn rows_of(image: &Gray8, start: usize, end: usize) -> Option<Gray8> {
    let a = start.checked_mul(image.w)?;
    let b = end.checked_mul(image.w)?;
    let data = image.data.get(a..b)?.to_vec();
    Gray8::from_vec(image.w, end - start, data).ok()
}

/// TIFF를 회색으로 바꾼 방법(화면·보고서 문구의 앞부분).
fn tiff_color_parts(info: &RasterInfo) -> Vec<String> {
    let mut parts: Vec<String> = Vec::new();
    if info.was_rgb {
        parts.push(if info.rgb_is_gray {
            "RGB(모든 화소가 회색)를 회색으로 바꿈".to_string()
        } else {
            "RGB를 휘도(BT.601)로 회색으로 바꿈".to_string()
        });
    }
    if info.was_palette {
        parts.push(if info.palette_is_gray {
            "회색 팔레트를 적용함".to_string()
        } else {
            "색 팔레트를 휘도로 회색으로 바꿈".to_string()
        });
    }
    if info.white_is_zero {
        parts.push("WhiteIsZero라 밝기를 반전함".to_string());
    }
    if info.alpha_dropped {
        parts.push("알파 채널을 버림".to_string());
    }
    parts
}

fn conversion_label(
    mut parts: Vec<String>,
    converted: bool,
    lo: u16,
    hi: u16,
    opts: &LoadOptions,
) -> String {
    if converted {
        parts.push(format!(
            "16비트를 8비트로 바꿈(백분위 {}~{}% 창: {lo}~{hi}, 데이터 바를 뺀 영역 기준)",
            opts.lo_percent, opts.hi_percent
        ));
    } else {
        parts.push("8비트 값을 그대로 씀".to_string());
    }
    parts.join(" · ")
}

/// TIFF 주 영상을 읽는다: (장비 정보, 쪽 정보, 회색 한 채널 화소, 회색 바꾸기 문구).
fn read_tiff(
    bytes: &[u8],
    opts: &LoadOptions,
) -> Result<(InputMeta, PageSummary, Raster, Vec<String>), InputError> {
    let file = pg_tiff::parse(bytes)?;
    let meta = meta_from_file(&file)?;
    pixel_limit(&meta, opts)?;
    let pages = page_summary(&file);
    let raster = pg_tiff::decode_page(bytes, &file, meta.main_page)?;
    let gray = raster.into_gray();
    let parts = tiff_color_parts(&gray.info);
    Ok((meta, pages, gray, parts))
}

/// PNG·JPEG를 읽는다. 돌려주는 꼴은 [`read_tiff`]와 같다.
fn read_plain(
    bytes: &[u8],
    f: SourceFormat,
    opts: &LoadOptions,
) -> Result<(InputMeta, PageSummary, Raster, Vec<String>), InputError> {
    let header = format::header(bytes, f)?;
    let meta = format::plain_meta(f, &header);
    pixel_limit(&meta, opts)?;
    let img = format::decode(bytes, f, opts.max_pixels)?;
    let parts = format::color_parts(f, &img.info);
    let pages = PageSummary {
        total_pages: 1,
        thumbnail_pages: 0,
        analyzed_page: 0,
        first_page_only: false,
        note: None,
    };
    Ok((meta, pages, format::raster_of(img), parts))
}

/// 올린 파일(TIFF·PNG·JPEG)을 읽어 분석용 영상과 장비 정보를 만든다.
///
/// 1. 크기 한도를 보고 형식을 가린 뒤(WebP·GIF는 안내와 함께 거절) 내용 지문(SHA-256)을 만든다.
/// 2. TIFF: 구조를 읽어 축소판이 아닌 첫 쪽을 고르고(여러 쪽이면 "첫 쪽만 분석" 표시) 장비 정보를 읽는다
///    (`pg_tiff::fei::read_fei`). PNG·JPEG: 머리만 읽고 장비 정보는 "없음"으로 둔다.
/// 3. 화소를 디코드해 회색 한 채널로 만든다(RGB·YCbCr·팔레트 → 정수 BT.601 휘도).
/// 4. 영상 전체를 한 번 8비트로 만들어 화소로 데이터 바를 추정하고, 장비 정보와 함께 자를 높이를 정한다
///    (PNG·JPEG는 장비 정보 단서가 없으므로 화소 추정으로만 정하고 "확인 필요"로 둔다).
/// 5. 16비트면(16비트 TIFF·PNG) 데이터 바를 뺀 영역으로 백분위 창을 다시 정해 8비트로 한 번 바꾼다.
pub fn load(bytes: &[u8], name: &str, opts: &LoadOptions) -> Result<LoadedImage, InputError> {
    file_checks(bytes, opts)?;
    let source = detect_format(bytes)?;
    let fingerprint = sha256_hex(bytes);
    let (meta, pages, mut gray, color_parts) = match source {
        SourceFormat::Tiff => read_tiff(bytes, opts)?,
        f => read_plain(bytes, f, opts)?,
    };
    let info = gray.info.clone();
    let (width, height) = (gray.width, gray.height);
    if width as u64 != meta.width || height as u64 != meta.height || width == 0 || height == 0 {
        return Err(InputError::NoImage(format!(
            "디코드한 영상 크기({width}x{height})가 파일 머리에 적힌 크기({}x{})와 다릅니다.",
            meta.width, meta.height
        )));
    }

    // 데이터 바 추정용 8비트 영상(영상 전체로 창을 정한다).
    let provisional = gray
        .to_u8_percentile(opts.lo_percent, opts.hi_percent)
        .image;
    let pixel_bar = pg_tiff::estimate_databar(&provisional);
    let provisional = to_img(provisional)?;
    let databar = choose_databar(
        &meta.fei.databar,
        pixel_bar.as_ref(),
        opts.databar_rows,
        height,
    )?;
    let rows = height - databar.rows;
    let databar_image = if databar.rows > 0 {
        rows_of(&provisional, rows, height)
    } else {
        None
    };

    let sixteen = gray.bits > 8;
    let (image, lo, hi) = if sixteen {
        // 데이터 바를 뺀 영역으로 창을 다시 정한다(gray는 한 채널이다).
        let keep = rows
            .checked_mul(width)
            .ok_or_else(|| InputError::NoImage("영상 크기 계산이 넘칩니다.".to_string()))?;
        gray.data.truncate(keep);
        gray.height = rows;
        let windowed = gray.to_u8_percentile(opts.lo_percent, opts.hi_percent);
        (to_img(windowed.image)?, windowed.lo, windowed.hi)
    } else {
        let image = rows_of(&provisional, 0, rows).ok_or_else(|| {
            InputError::NoImage("데이터 바를 잘라 낸 영상을 만들지 못했습니다.".to_string())
        })?;
        (image, 0, 255)
    };

    let pixels = PixelConversion {
        file_bits: info.file_bits,
        was_rgb: info.was_rgb,
        was_palette: info.was_palette,
        white_is_zero: info.white_is_zero,
        alpha_dropped: info.alpha_dropped,
        converted_to_8bit: sixteen,
        window_lo: lo,
        window_hi: hi,
        lo_percent: opts.lo_percent,
        hi_percent: opts.hi_percent,
        label: conversion_label(color_parts, sixteen, lo, hi, opts),
        notes: info.notes.clone(),
    };

    let mut warnings: Vec<String> = Vec::new();
    if meta.synthetic_sample {
        warnings.push(
            "장비 정보의 SystemType에 '(synthetic sample)'이 있습니다. 이 프로그램이 만든 합성 예시 파일입니다."
                .to_string(),
        );
    }
    if let Some(note) = &pages.note {
        warnings.push(note.clone());
    }
    warnings.extend(meta.tiff_warnings.iter().cloned());
    warnings.extend(meta.fei.warnings.iter().cloned());
    warnings.extend(pixels.notes.iter().cloned());
    if databar.needs_check {
        warnings.push(databar.note.clone());
    }

    Ok(LoadedImage {
        name: name.to_string(),
        fingerprint,
        file_size: bytes.len() as u64,
        image,
        original_width: width,
        original_height: height,
        pages,
        pixels,
        databar,
        databar_image,
        meta,
        warnings,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn meta(
        from_key: Option<u64>,
        from_resolution: Option<u64>,
        height: Option<u64>,
    ) -> MetaDatabar {
        MetaDatabar {
            from_key,
            from_resolution,
            height,
            note: String::new(),
        }
    }

    fn pixel(rows: usize) -> DatabarEstimate {
        DatabarEstimate {
            top_row: 100 - rows,
            height: rows,
            confidence: 0.9,
            note: String::new(),
        }
    }

    #[test]
    fn databar_rules() {
        let cut = |m: &MetaDatabar, p: Option<usize>| {
            choose_databar(m, p.map(pixel).as_ref(), None, 100).unwrap()
        };
        // 장비 정보와 화소가 같다.
        let c = cut(&meta(Some(10), None, Some(10)), Some(10));
        assert_eq!(
            (c.rows, c.basis, c.needs_check),
            (10, DatabarBasis::MetaAndPixels, false)
        );
        // 장비 정보의 두 단서가 같으면 화소가 못 찾아도 확인이 필요 없다.
        let c = cut(&meta(Some(10), Some(10), Some(10)), None);
        assert_eq!(
            (c.rows, c.basis, c.needs_check),
            (10, DatabarBasis::Meta, false)
        );
        // 단서 하나뿐이고 화소와 다르면 확인 필요.
        let c = cut(&meta(Some(10), None, Some(10)), Some(12));
        assert_eq!(
            (c.rows, c.basis, c.needs_check),
            (10, DatabarBasis::Meta, true)
        );
        // 장비 정보는 없다고 하는데 화소는 띠를 봤다: 장비 정보대로 자르지 않고 확인 필요.
        let c = cut(&meta(Some(0), None, Some(0)), Some(8));
        assert_eq!(
            (c.rows, c.basis, c.needs_check),
            (0, DatabarBasis::Meta, true)
        );
        // 화소 추정뿐.
        let c = cut(&meta(None, None, None), Some(8));
        assert_eq!(
            (c.rows, c.basis, c.needs_check),
            (8, DatabarBasis::PixelsOnly, true)
        );
        // 아무 단서 없음.
        let c = cut(&meta(None, None, None), None);
        assert_eq!(
            (c.rows, c.basis, c.needs_check),
            (0, DatabarBasis::NoEvidence, false)
        );
        // 영상보다 큰 장비 정보 값은 쓰지 않는다.
        let c = cut(&meta(Some(500), None, Some(500)), None);
        assert_eq!(
            (c.rows, c.basis, c.needs_check),
            (0, DatabarBasis::NoEvidence, true)
        );
        assert!(c.note.contains("쓰지 않았습니다"));
        // 사용자 지정.
        let c = choose_databar(&meta(Some(10), None, Some(10)), None, Some(0), 100).unwrap();
        assert_eq!((c.rows, c.basis), (0, DatabarBasis::Manual));
        assert!(choose_databar(&meta(None, None, None), None, Some(100), 100).is_err());
    }

    #[test]
    fn basis_ids_roundtrip() {
        for b in [
            DatabarBasis::Manual,
            DatabarBasis::MetaAndPixels,
            DatabarBasis::Meta,
            DatabarBasis::PixelsOnly,
            DatabarBasis::NoEvidence,
        ] {
            assert_eq!(DatabarBasis::from_id(b.id()), Some(b));
        }
        assert_eq!(DatabarBasis::from_id("x"), None);
    }

    #[test]
    fn options_are_validated() {
        assert!(LoadOptions::default().validate().is_ok());
        for (lo, hi) in [(f64::NAN, 99.0), (-1.0, 50.0), (10.0, 10.0), (0.0, 101.0)] {
            let o = LoadOptions {
                lo_percent: lo,
                hi_percent: hi,
                ..LoadOptions::default()
            };
            assert!(o.validate().is_err(), "{lo}~{hi}");
        }
        let o = LoadOptions {
            max_pixels: 0,
            ..LoadOptions::default()
        };
        assert!(o.validate().is_err());
    }
}
