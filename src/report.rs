//! 검사 보고 모델. 하나의 [`Report`]에서 JSON(화면용, [`Report::to_json`])과 CLI 텍스트
//! ([`crate::render::render_text`])를 모두 만든다. JSON의 모양은 `src/web.rs` 맨 위 주석에 정리해 두었다.
//!
//! 값의 해석(빔, 스테이지 기울기, CASE, 픽셀 크기, 데이터 바)은 모두 `pg_tiff::fei`와
//! `pg_tiff::estimate_databar`의 것을 그대로 쓴다. 여기서는 그 결과를 모으고 보이기 좋게 정리만 한다.

use pg_base::json::{Obj, Value};
use pg_base::text::format_sig;
use pg_tiff::fei::{
    self, AngleReading, AngleUnit, BeamKind, CaseEstimate, CaseGuess, Fact, FeiFacts, FeiTagState,
    FeiTagStatus, HfwCheck, MetaBlock, MetaDatabar, MetaKind, PixelSize, Source,
};
use pg_tiff::{
    ByteOrder, ChunkLayout, DEFAULT_HI_PERCENT, DEFAULT_LO_PERCENT, DatabarEstimate, Page,
    TiffError, TiffFile,
};

use crate::blocks::{self, DecodedLine, line_sections, mark_empty};
use crate::cdfind::{self, CdSearch, MAX_CD_CANDIDATES};
use crate::transcribe::{self, TranscribeLine};

/// JSON에 싣는 블록 하나의 최대 줄 수. 넘으면 `lines_truncated`로 알린다(CLI `--raw`는 모두 쓴다).
pub const MAX_BLOCK_LINES: usize = 20_000;
/// 태그 값 미리보기의 최대 글자 수.
pub const TAG_PREVIEW_CHARS: usize = 200;
/// 숫자 찾기에 쓰는 태그 하나의 최대 값 개수.
pub const MAX_TAG_NUMBERS: usize = 16;

/// 숫자 찾기에서 보지 않는 태그: 화소 위치·크기와 색표(숫자가 많고 장비 값이 아니다).
const SKIPPED_NUMERIC_TAGS: [u16; 5] = [273, 279, 320, 324, 325];

/// 프로그램 버전.
pub const VERSION: &str = env!("CARGO_PKG_VERSION");

/// 파일 정보.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FileInfo {
    /// 파일 이름(경로 없이).
    pub name: String,
    /// 크기(바이트).
    pub size: u64,
    /// 프로그램이 만든 합성 예시인지.
    pub synthetic: bool,
}

/// 최상위 쪽 하나의 요약.
#[derive(Debug, Clone, PartialEq)]
pub struct PageInfo {
    /// 쪽 번호(0부터).
    pub index: usize,
    /// "1쪽".
    pub label: String,
    /// 폭(화소).
    pub width: Option<u64>,
    /// 높이(화소).
    pub height: Option<u64>,
    /// BitsPerSample 전부.
    pub bits: Vec<u16>,
    /// SamplesPerPixel.
    pub samples: u16,
    /// 색 구성 이름.
    pub photometric: String,
    /// 압축 이름.
    pub compression: String,
    /// 스트립·타일 배치.
    pub layout: ChunkLayout,
    /// 축소판인지.
    pub thumbnail: bool,
    /// 태그 수.
    pub tag_count: usize,
    /// 자식 IFD 이름들.
    pub children: Vec<String>,
    /// 한 줄 요약.
    pub summary: String,
}

/// TIFF 구조 요약.
#[derive(Debug, Clone, PartialEq)]
pub struct TiffInfo {
    /// "TIFF" 또는 "BigTIFF".
    pub format: &'static str,
    /// 바이트 순서.
    pub byte_order: ByteOrder,
    /// 쪽 목록.
    pub pages: Vec<PageInfo>,
    /// 분석 대상 쪽 번호(0부터).
    pub main_page: usize,
    /// 옮겨 적기용 한 줄.
    pub structure_line: String,
}

/// 분석 대상 쪽의 태그 한 줄.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TagRow {
    /// 태그 번호.
    pub tag: u16,
    /// 태그 이름.
    pub name: &'static str,
    /// 형식 이름.
    pub type_name: &'static str,
    /// 형식 번호.
    pub type_code: u16,
    /// 값 개수.
    pub count: u64,
    /// 값 미리보기([`TAG_PREVIEW_CHARS`]자 이내).
    pub preview: String,
    /// 읽으며 생긴 문제.
    pub problem: Option<String>,
}

/// 숫자 찾기용 숫자형 태그 값.
#[derive(Debug, Clone, PartialEq)]
pub struct NumericTag {
    /// 쪽 번호(0부터).
    pub page: usize,
    /// 태그가 있는 곳의 이름. 예: "1쪽".
    pub location: String,
    /// 태그 번호.
    pub tag: u16,
    /// 태그 이름.
    pub name: &'static str,
    /// 값들(앞에서 [`MAX_TAG_NUMBERS`]개까지).
    pub values: Vec<f64>,
}

/// 잠정 해석 값 하나.
#[derive(Debug, Clone, PartialEq)]
pub struct FactItem {
    /// 묶음 이름. 예: "스테이지 기울기".
    pub group: &'static str,
    /// 한국어 꼬리표.
    pub label: String,
    /// 값과 출처.
    pub fact: Fact,
    /// 각도로 읽은 결과(각도 항목만).
    pub angle: Option<AngleReading>,
    /// 참·거짓으로 읽은 결과(켜짐 여부 항목만).
    pub flag: Option<bool>,
    /// 단위를 바꿔 읽은 설명. 예: "미터로 읽으면 3.37 nm".
    pub note: Option<String>,
}

/// 묶음 이름들. CLI와 화면이 이 순서로 묶어 보인다.
pub mod group {
    /// 빔 종류.
    pub const BEAM: &str = "빔 종류";
    /// 스테이지 기울기.
    pub const TILT: &str = "스테이지 기울기";
    /// 픽셀 크기.
    pub const PIXEL: &str = "픽셀 크기";
    /// 기울기 보정.
    pub const CORRECTION: &str = "기울기 보정";
    /// 스캔 회전.
    pub const ROTATION: &str = "스캔 회전";
    /// 해상도.
    pub const RESOLUTION: &str = "해상도";
    /// 데이터 바.
    pub const DATABAR: &str = "데이터 바";
    /// 장비.
    pub const SYSTEM: &str = "장비";
    /// 일시.
    pub const DATE: &str = "일시";
    /// 촬영 조건.
    pub const CONDITION: &str = "촬영 조건";
    /// 사용자 문구.
    pub const USER: &str = "사용자 문구";
}

/// 잠정 해석 전부.
#[derive(Debug, Clone, PartialEq)]
pub struct FactsReport {
    /// 빔 종류.
    pub beam: BeamKind,
    /// 빔 구역 이름.
    pub beam_section: Option<String>,
    /// 스캔 구역 이름.
    pub scan_section: Option<String>,
    /// CASE 잠정 추정과 근거.
    pub case: CaseEstimate,
    /// 픽셀 크기와 HFW 대조.
    pub pixel: PixelSize,
    /// UserTextUnicode를 풀어 본 글자.
    pub user_text_unicode_decoded: Option<String>,
    /// 값마다 출처가 붙은 목록.
    pub items: Vec<FactItem>,
}

/// 화소 디코드가 성공했을 때의 정보.
#[derive(Debug, Clone, PartialEq)]
pub struct DecodeOk {
    /// 폭.
    pub width: usize,
    /// 높이.
    pub height: usize,
    /// 디코드 결과의 채널 수.
    pub channels: usize,
    /// 회색으로 바꾼 값의 비트 깊이(8 또는 16).
    pub bits: u8,
    /// 파일의 표본당 비트 수.
    pub file_bits: u8,
    /// 팔레트 영상인지.
    pub palette: bool,
    /// 팔레트가 회색인지.
    pub palette_gray: bool,
    /// RGB 영상인지.
    pub rgb: bool,
    /// RGB가 모두 회색인지.
    pub rgb_gray: bool,
    /// WhiteIsZero를 반전했는지.
    pub white_is_zero: bool,
    /// 알파를 버렸는지.
    pub alpha_dropped: bool,
    /// 회색 값의 최솟값.
    pub min: u16,
    /// 회색 값의 최댓값.
    pub max: u16,
    /// 8비트화에 쓴 창 아래 값.
    pub window_lo: u16,
    /// 8비트화에 쓴 창 위 값.
    pub window_hi: u16,
    /// 16비트를 창으로 줄였는지(8비트면 false).
    pub windowed: bool,
    /// 파일이 잘려 읽지 못하고 0(검은색)으로 채운 행 수. 0이면 잘리지 않았다.
    pub truncated_rows: usize,
    /// 알려 둘 사항.
    pub notes: Vec<String>,
}

/// 화소 디코드 결과.
#[derive(Debug, Clone, PartialEq)]
pub struct DecodeReport {
    /// 성공했으면 그 정보.
    pub ok: Option<DecodeOk>,
    /// 실패했으면 (종류, 한국어 사유).
    pub error: Option<(&'static str, String)>,
}

/// 데이터 바 판단.
#[derive(Debug, Clone, PartialEq)]
pub struct DatabarReport {
    /// 장비 정보로 본 높이.
    pub meta: MetaDatabar,
    /// 화소로 본 추정.
    pub pixel: Option<DatabarEstimate>,
    /// 둘이 맞는지. 비교할 수 없으면 `None`.
    pub agree: Option<bool>,
    /// 설명(한국어).
    pub summary: String,
}

/// 검사 보고.
#[derive(Debug, Clone, PartialEq)]
pub struct Report {
    /// 파일 정보.
    pub file: FileInfo,
    /// TIFF 구조.
    pub tiff: TiffInfo,
    /// 분석 대상 쪽의 태그.
    pub tags: Vec<TagRow>,
    /// 메타 블록(전체 줄 포함).
    pub blocks: Vec<MetaBlock>,
    /// 잠정 해석.
    pub facts: FactsReport,
    /// 옮겨 적을 줄.
    pub transcribe: Vec<TranscribeLine>,
    /// CD 후보.
    pub cd: CdSearch,
    /// 16진수 `UserTextUnicode`를 풀어 쓴 줄(CD 후보·숫자 찾기가 원문 대신 본다).
    pub decoded_line: Option<DecodedLine>,
    /// 화소 디코드.
    pub decode: DecodeReport,
    /// 데이터 바.
    pub databar: DatabarReport,
    /// 경고(한국어).
    pub warnings: Vec<String>,
    /// 숫자 찾기용 숫자형 태그(JSON에는 싣지 않는다).
    pub numeric_tags: Vec<NumericTag>,
    /// 최상위 쪽의 FEI 장비 정보 태그(34680·34682)마다의 상태(INI, base64 XML, 빈 태그, 그 밖).
    pub fei_tags: Vec<FeiTagStatus>,
}

/// FEI 태그 상태의 짧은 부호.
pub fn fei_tag_state_code(state: FeiTagState) -> &'static str {
    match state {
        FeiTagState::Ini => "ini",
        FeiTagState::Base64Xml => "base64_xml",
        FeiTagState::Empty => "empty",
        FeiTagState::Other => "other",
    }
}

/// 메타 블록 꼴의 짧은 부호.
pub fn meta_kind_code(kind: MetaKind) -> &'static str {
    match kind {
        MetaKind::Ini => "ini",
        MetaKind::Xml => "xml",
        MetaKind::Text => "text",
        MetaKind::Base64Xml => "base64_xml",
    }
}

/// 파일 바이트를 검사해 보고를 만든다. TIFF 구조를 읽지 못하면 그 한국어 사유를 돌려준다.
///
/// 화소 디코드가 실패해도 보고는 만든다(실패 사유는 `decode.error`에 든다).
pub fn inspect(name: &str, bytes: &[u8], synthetic: bool) -> Result<Report, TiffError> {
    let file = pg_tiff::parse(bytes)?;
    let info = fei::read_fei(&file);
    let main_page = file.main_page_index();

    let mut warnings = Vec::new();
    if synthetic {
        warnings.push(
            "이 파일은 프로그램이 만든 합성 예시입니다. 실제 장비 TIFF가 아니므로 값을 옮겨 적지 마세요."
                .to_string(),
        );
    }
    let marked_synthetic = info
        .facts
        .system_type
        .as_ref()
        .is_some_and(|f| f.raw.contains("(synthetic sample)"));
    if marked_synthetic && !synthetic {
        warnings.push(
            "장비 정보의 SystemType에 '(synthetic sample)'이 있습니다. 이 프로그램이 만든 합성 예시 파일로 보입니다."
                .to_string(),
        );
    }
    warnings.extend(file.warnings.iter().cloned());
    warnings.extend(info.warnings.iter().cloned());
    warnings.extend(info.pixel.notes.iter().cloned());

    let (decode, windowed) = decode_main(bytes, &file, main_page);
    if let Some(ok) = &decode.ok {
        warnings.extend(ok.notes.iter().cloned());
    }
    if let Some((_, why)) = &decode.error {
        warnings.push(format!("화소를 읽지 못했습니다: {why}"));
    }
    // 잘린 파일은 아래쪽이 0으로 채워져 있어 화소로 데이터 바를 추정하면 틀린다. 추정하지 않는다.
    let truncated = decode.ok.as_ref().is_some_and(|d| d.truncated_rows > 0);
    let pixel_bar = if truncated {
        None
    } else {
        windowed.as_ref().and_then(pg_tiff::estimate_databar)
    };
    let databar = judge_databar(
        info.databar.clone(),
        pixel_bar,
        decode.ok.is_some(),
        truncated,
    );
    if databar.agree == Some(false) {
        warnings.push(databar.summary.clone());
    }

    let order = blocks::ini_order(&info.blocks, main_page);
    let decoded_line = decoded_user_text_unicode(&info.facts);
    let cd = cdfind::find_cd_candidates(&info.blocks, decoded_line.as_ref());
    let transcribe = transcribe::build(
        &info.blocks,
        &order,
        info.facts.beam_section.as_deref(),
        &cd,
    );
    if cd.truncated() {
        warnings.push(format!(
            "CD 후보가 {}줄이라 앞의 {MAX_CD_CANDIDATES}줄만 보입니다. 나머지는 장비 정보 전체 텍스트에서 찾아 주세요.",
            cd.total
        ));
    }
    for block in &info.blocks {
        if block.lines.len() > MAX_BLOCK_LINES {
            warnings.push(format!(
                "{} 태그 {}({})는 {}줄이라 화면에는 앞의 {MAX_BLOCK_LINES}줄만 보냅니다. 전체는 --cli --raw로 보세요.",
                block.location,
                block.tag,
                block.tag_name,
                block.lines.len()
            ));
        }
    }

    let facts = FactsReport {
        beam: info.facts.beam_kind(),
        beam_section: info.facts.beam_section.clone(),
        scan_section: info.facts.scan_section.clone(),
        case: info.case.clone(),
        pixel: info.pixel.clone(),
        user_text_unicode_decoded: info.facts.user_text_unicode_decoded.clone(),
        items: fact_items(
            &info.facts,
            &stage_tilt_elsewhere(&info.facts, &info.blocks, &order),
        ),
    };

    Ok(Report {
        file: FileInfo {
            name: name.to_string(),
            size: bytes.len() as u64,
            synthetic,
        },
        tiff: tiff_info(&file),
        tags: tag_rows(file.main()),
        numeric_tags: numeric_tags(&file),
        fei_tags: fei::fei_tag_states(&file, &info.blocks),
        blocks: info.blocks,
        facts,
        transcribe,
        cd,
        decoded_line,
        decode,
        databar,
        warnings,
    })
}

/// 16진수 `UserTextUnicode`를 풀어 쓴 줄. 풀지 못했거나 줄이 없으면 `None`.
fn decoded_user_text_unicode(f: &FeiFacts) -> Option<DecodedLine> {
    let fact = f.user_text_unicode.as_ref()?;
    let decoded = f.user_text_unicode_decoded.as_deref()?;
    let user_text = f.user_text.as_ref().map(|u| u.raw.as_str());
    Some(DecodedLine::new(
        fact.source.block,
        fact.source.line,
        &fact.source.section,
        &fact.source.key,
        decoded,
        user_text,
    ))
}

/// `pg_tiff::fei`가 따로 읽지 않는 `StageTa`·`StageTb` 줄(빔 구역·`[Stage] StageTb` 밖). 구역과 상관없이
/// 스테이지 기울기 묶음에 보이려고 찾는다.
fn stage_tilt_elsewhere(f: &FeiFacts, blocks: &[MetaBlock], order: &[usize]) -> Vec<Fact> {
    let known: Vec<&Source> = [&f.stage_tb, &f.beam_stage_ta, &f.beam_stage_tb]
        .into_iter()
        .flatten()
        .map(|fact| &fact.source)
        .collect();
    let mut out = Vec::new();
    for key in ["StageTa", "StageTb"] {
        for hit in blocks::find_all(blocks, order, None, key) {
            if known
                .iter()
                .any(|s| s.block == hit.block && s.line == hit.line)
            {
                continue;
            }
            let raw = hit.value.trim().to_string();
            let (number, suffix) = match fei::parse_number_prefix(&raw) {
                Some((n, rest)) => (Some(n), rest.to_string()),
                None => (None, String::new()),
            };
            out.push(Fact {
                raw,
                number,
                suffix,
                source: hit.source(blocks),
            });
        }
    }
    out
}

fn tiff_info(file: &TiffFile) -> TiffInfo {
    let pages = file
        .pages
        .iter()
        .map(|p| PageInfo {
            index: p.index,
            label: p.label.clone(),
            width: p.width,
            height: p.height,
            bits: p.bits_per_sample.clone(),
            samples: p.samples_per_pixel,
            photometric: p.photometric_name(),
            compression: p.compression_name(),
            layout: p.layout,
            thumbnail: p.is_thumbnail,
            tag_count: p.entries.len(),
            children: p.children.iter().map(|c| c.label.clone()).collect(),
            summary: p.summary(),
        })
        .collect();
    TiffInfo {
        format: file.format_name(),
        byte_order: file.byte_order,
        pages,
        main_page: file.main_page_index(),
        structure_line: file.structure_line(),
    }
}

fn tag_rows(page: Option<&Page>) -> Vec<TagRow> {
    let Some(page) = page else {
        return Vec::new();
    };
    page.entries
        .iter()
        .map(|e| TagRow {
            tag: e.tag,
            name: e.name,
            type_name: e.type_name,
            type_code: e.field_type,
            count: e.count,
            preview: e.value_preview(TAG_PREVIEW_CHARS),
            problem: e.problem.clone(),
        })
        .collect()
}

fn numeric_tags(file: &TiffFile) -> Vec<NumericTag> {
    let mut out = Vec::new();
    for page in file.all_ifds() {
        for entry in &page.entries {
            if SKIPPED_NUMERIC_TAGS.contains(&entry.tag) {
                continue;
            }
            let values: Vec<f64> = match &entry.value {
                pg_tiff::Value::Unsigned(v) => {
                    v.iter().take(MAX_TAG_NUMBERS).map(|&x| x as f64).collect()
                }
                pg_tiff::Value::Signed(v) => {
                    v.iter().take(MAX_TAG_NUMBERS).map(|&x| x as f64).collect()
                }
                pg_tiff::Value::Rational(v) => v
                    .iter()
                    .take(MAX_TAG_NUMBERS)
                    .filter(|r| r.1 != 0)
                    .map(|r| f64::from(r.0) / f64::from(r.1))
                    .collect(),
                pg_tiff::Value::SRational(v) => v
                    .iter()
                    .take(MAX_TAG_NUMBERS)
                    .filter(|r| r.1 != 0)
                    .map(|r| f64::from(r.0) / f64::from(r.1))
                    .collect(),
                pg_tiff::Value::Float(v) => v
                    .iter()
                    .take(MAX_TAG_NUMBERS)
                    .copied()
                    .filter(|x| x.is_finite())
                    .collect(),
                _ => Vec::new(),
            };
            if !values.is_empty() {
                out.push(NumericTag {
                    page: page.index,
                    location: page.label.clone(),
                    tag: entry.tag,
                    name: entry.name,
                    values,
                });
            }
        }
    }
    out
}

/// 주 영상을 디코드해 보고와 8비트 영상(데이터 바 추정용)을 돌려준다.
fn decode_main(
    bytes: &[u8],
    file: &TiffFile,
    page: usize,
) -> (DecodeReport, Option<pg_tiff::Gray8>) {
    // 복사가 끊겨 끝이 잘린 파일도 남은 화소는 보이게 관대하게 읽는다(못 읽은 행은 0, truncated_rows에 셈).
    let lenient = pg_tiff::DecodeOptions {
        allow_truncated: true,
    };
    let raster = match pg_tiff::decode_page_with(bytes, file, page, &lenient) {
        Ok(r) => r,
        Err(e) => {
            return (
                DecodeReport {
                    ok: None,
                    error: Some((e.kind_label(), e.message().to_string())),
                },
                None,
            );
        }
    };
    let channels = raster.channels;
    let info = raster.info.clone();
    let gray = raster.into_gray();
    let (min, max) = gray
        .data
        .iter()
        .fold((u16::MAX, 0_u16), |(lo, hi), &v| (lo.min(v), hi.max(v)));
    let (min, max) = if gray.data.is_empty() {
        (0, 0)
    } else {
        (min, max)
    };
    let windowed = gray.to_u8_percentile(DEFAULT_LO_PERCENT, DEFAULT_HI_PERCENT);
    let mut notes = Vec::new();
    if info.truncated_rows > 0 {
        notes.push(TRUNCATED_NOTE.to_string());
    }
    notes.extend(info.notes);
    let ok = DecodeOk {
        width: gray.width,
        height: gray.height,
        channels,
        bits: gray.bits,
        file_bits: info.file_bits,
        palette: info.was_palette,
        palette_gray: info.palette_is_gray,
        rgb: info.was_rgb,
        rgb_gray: info.rgb_is_gray,
        white_is_zero: info.white_is_zero,
        alpha_dropped: info.alpha_dropped,
        min,
        max,
        window_lo: windowed.lo,
        window_hi: windowed.hi,
        windowed: windowed.windowed,
        truncated_rows: info.truncated_rows,
        notes,
    };
    (
        DecodeReport {
            ok: Some(ok),
            error: None,
        },
        Some(windowed.image),
    )
}

/// 파일이 잘려 화소 일부를 0으로 채웠을 때 화소 디코드 줄과 [경고]에 넣는 문장.
pub const TRUNCATED_NOTE: &str =
    "파일이 잘렸습니다 — 복사가 끊겼을 수 있으니 원본을 다시 복사해 주세요.";

/// 장비 정보로 본 높이와 화소로 본 추정을 견준다.
///
/// `truncated`이면 화소 일부를 0으로 채운 것이라 화소 추정은 하지 않고 '잘린 부분이라 확인 불가'로 적는다.
fn judge_databar(
    meta: MetaDatabar,
    pixel: Option<DatabarEstimate>,
    decoded: bool,
    truncated: bool,
) -> DatabarReport {
    if truncated {
        let summary = match meta.height {
            Some(0) => "장비 정보로는 데이터 바가 없습니다. 화소로는 잘린 부분이라 확인 불가입니다(파일이 잘림).".to_string(),
            Some(m) => format!(
                "장비 정보로는 데이터 바 {m}행입니다. 화소로는 잘린 부분이라 확인 불가입니다(파일이 잘림)."
            ),
            None => "장비 정보에 단서가 없고, 화소로는 잘린 부분이라 확인 불가입니다(파일이 잘림).".to_string(),
        };
        return DatabarReport {
            meta,
            pixel: None,
            agree: None,
            summary,
        };
    }
    let pixel_height = pixel.as_ref().map(|p| p.height as u64);
    let (agree, summary) = match (meta.height, pixel_height) {
        (Some(m), Some(p)) if m == p => (
            Some(true),
            format!(
                "장비 정보와 화소 추정이 모두 데이터 바 {m}행이라고 봅니다(이미지 아래에 붙어 저장됨)."
            ),
        ),
        (Some(0), Some(p)) => (
            Some(false),
            format!(
                "장비 정보는 데이터 바가 없다고 하지만 화소로는 아래쪽 {p}행이 데이터 바처럼 보입니다. 장비 뷰어로 확인해 주세요."
            ),
        ),
        (Some(m), Some(p)) => (
            Some(false),
            format!(
                "장비 정보의 데이터 바 높이({m}행)와 화소 추정({p}행)이 다릅니다. 장비 뷰어로 확인해 주세요."
            ),
        ),
        (Some(0), None) if decoded => (
            Some(true),
            "장비 정보와 화소 추정 모두 데이터 바가 없다고 봅니다.".to_string(),
        ),
        (Some(m), None) if decoded => (
            Some(false),
            format!(
                "장비 정보는 데이터 바 {m}행이라고 하지만 화소로는 데이터 바를 찾지 못했습니다. 장비 뷰어로 확인해 주세요."
            ),
        ),
        (Some(m), None) => (
            None,
            format!(
                "장비 정보로는 데이터 바 {m}행입니다. 화소를 읽지 못해 화소로는 확인하지 못했습니다."
            ),
        ),
        (None, Some(p)) => (
            None,
            format!("장비 정보에는 단서가 없지만 화소로는 아래쪽 {p}행이 데이터 바처럼 보입니다."),
        ),
        (None, None) if decoded => (
            None,
            "장비 정보에 단서가 없고 화소로도 데이터 바를 찾지 못했습니다.".to_string(),
        ),
        (None, None) => (
            None,
            "장비 정보에 단서가 없고 화소도 읽지 못해 데이터 바를 판단할 수 없습니다.".to_string(),
        ),
    };
    DatabarReport {
        meta,
        pixel,
        agree,
        summary,
    }
}

/// 값을 단위를 바꿔 읽는 방법.
#[derive(Clone, Copy)]
enum Note {
    None,
    StageAngle,
    GeneralAngle,
    Flag,
    MeterToNm,
    MeterToUm,
    Volt,
    Ampere,
}

fn make_item(group: &'static str, label: &str, fact: &Fact, note: Note) -> FactItem {
    let mut item = FactItem {
        group,
        label: label.to_string(),
        fact: fact.clone(),
        angle: None,
        flag: None,
        note: None,
    };
    let n = fact.number;
    // 줄은 있는데 값이 비었다(이온빔 영상의 [IBeam] TiltCorrectionIsOn= 등). "없음"과 구분해 그 사실을 보인다.
    if fact.raw.trim().is_empty() {
        item.note = Some(
            "빈 값: 줄은 있지만 = 뒤가 비어 있습니다. 빈 값이라고 그대로 적어 주세요.".to_string(),
        );
        return item;
    }
    match note {
        Note::None => {}
        Note::StageAngle => {
            item.angle = AngleReading::stage_tilt_of(fact);
            item.note = item.angle.map(|a| a.describe());
        }
        Note::GeneralAngle => {
            item.angle = AngleReading::general_of(fact);
            item.note = item.angle.map(|a| a.describe());
        }
        Note::Flag => {
            item.flag = fact.as_bool();
            item.note = Some(match item.flag {
                Some(true) => "켜짐".to_string(),
                Some(false) => "꺼짐".to_string(),
                None => "켜짐·꺼짐으로 읽을 수 없는 값".to_string(),
            });
        }
        Note::MeterToNm => {
            item.note = n
                .map(|v| v * 1e9)
                .filter(|v| v.is_finite())
                .map(|v| format!("미터로 읽으면 {} nm", format_sig(v, 6)));
        }
        Note::MeterToUm => {
            item.note = n
                .map(|v| v * 1e6)
                .filter(|v| v.is_finite())
                .map(|v| format!("미터로 읽으면 {} µm", format_sig(v, 6)));
        }
        Note::Volt => {
            item.note = n.map(|v| format!("볼트로 읽으면 {} kV", format_sig(v / 1e3, 6)));
        }
        Note::Ampere => {
            item.note = n.map(|v| {
                if v.abs() < 1e-9 {
                    format!("암페어로 읽으면 {} pA", format_sig(v * 1e12, 6))
                } else {
                    format!("암페어로 읽으면 {} nA", format_sig(v * 1e9, 6))
                }
            });
        }
    }
    item
}

/// `pg_tiff::fei::FeiFacts`의 값을 묶음·꼬리표와 함께 목록으로 만든다. `stage_elsewhere`는
/// [`stage_tilt_elsewhere`]가 찾은 그 밖의 `StageTa`·`StageTb` 줄이다.
fn fact_items(f: &FeiFacts, stage_elsewhere: &[Fact]) -> Vec<FactItem> {
    use group::*;
    let mut items = Vec::new();
    {
        let mut one = |g: &'static str, label: &str, fact: &Option<Fact>, note: Note| {
            if let Some(fact) = fact {
                items.push(make_item(g, label, fact, note));
            }
        };
        one(BEAM, "빔 종류", &f.beam, Note::None);
        one(BEAM, "스캔 구역 지정", &f.scan, Note::None);
        one(TILT, "스테이지 기울기", &f.stage_t, Note::StageAngle);
        one(TILT, "스테이지 StageTb", &f.stage_tb, Note::StageAngle);
        one(TILT, "빔 구역 StageTa", &f.beam_stage_ta, Note::StageAngle);
        one(TILT, "빔 구역 StageTb", &f.beam_stage_tb, Note::StageAngle);
    }
    for fact in stage_elsewhere {
        let label = if fact.source.section.eq_ignore_ascii_case("Stage") {
            format!("스테이지 {}", fact.source.key)
        } else {
            format!("[{}] {}", fact.source.section, fact.source.key)
        };
        items.push(make_item(TILT, &label, fact, Note::StageAngle));
    }
    for fact in &f.spec_tilt {
        items.push(make_item(TILT, "SpecTilt", fact, Note::StageAngle));
    }
    for fact in &f.pre_tilt {
        items.push(make_item(TILT, "PreTilt", fact, Note::StageAngle));
    }
    for fact in &f.tilt_correction_is_on {
        items.push(make_item(
            CORRECTION,
            "기울기 보정 켜짐 여부",
            fact,
            Note::Flag,
        ));
    }
    for fact in &f.tilt_correction_angle {
        items.push(make_item(
            CORRECTION,
            "기울기 보정 각도",
            fact,
            Note::GeneralAngle,
        ));
    }
    let mut one = |g: &'static str, label: &str, fact: &Option<Fact>, note: Note| {
        if let Some(fact) = fact {
            items.push(make_item(g, label, fact, note));
        }
    };
    one(ROTATION, "스캔 회전", &f.scan_rotation, Note::GeneralAngle);
    one(
        ROTATION,
        "빔 구역 스캔 회전",
        &f.beam_scan_rotation,
        Note::GeneralAngle,
    );
    one(PIXEL, "픽셀 폭", &f.pixel_width, Note::MeterToNm);
    one(PIXEL, "픽셀 높이", &f.pixel_height, Note::MeterToNm);
    one(
        PIXEL,
        "스캔 구역 픽셀 폭",
        &f.scan_pixel_width,
        Note::MeterToNm,
    );
    one(
        PIXEL,
        "스캔 구역 픽셀 높이",
        &f.scan_pixel_height,
        Note::MeterToNm,
    );
    one(PIXEL, "가로 시야(HFW)", &f.hfw, Note::MeterToUm);
    one(PIXEL, "세로 시야(VFW)", &f.vfw, Note::MeterToUm);
    one(
        PIXEL,
        "가로 시야(HorFieldsize)",
        &f.hor_fieldsize,
        Note::MeterToUm,
    );
    one(
        PIXEL,
        "세로 시야(VerFieldsize)",
        &f.ver_fieldsize,
        Note::MeterToUm,
    );
    one(RESOLUTION, "가로 화소 수", &f.resolution_x, Note::None);
    one(RESOLUTION, "세로 화소 수", &f.resolution_y, Note::None);
    one(DATABAR, "데이터 바 높이", &f.databar_height, Note::None);
    one(
        DATABAR,
        "데이터 바 표시 항목",
        &f.databar_selected,
        Note::None,
    );
    one(
        DATABAR,
        "데이터 바 가능 항목",
        &f.databar_available,
        Note::None,
    );
    one(SYSTEM, "장비 모델", &f.system_type, Note::None);
    one(SYSTEM, "장비 종류", &f.system_kind, Note::None);
    one(SYSTEM, "소프트웨어", &f.software, Note::None);
    one(SYSTEM, "빌드 번호", &f.build_nr, Note::None);
    one(SYSTEM, "장비 번호", &f.dnumber, Note::None);
    one(DATE, "촬영 날짜", &f.user_date, Note::None);
    one(DATE, "촬영 시각", &f.user_time, Note::None);
    one(CONDITION, "가속 전압([Beam])", &f.hv, Note::Volt);
    one(CONDITION, "가속 전압(빔 구역)", &f.beam_hv, Note::Volt);
    one(CONDITION, "빔 전류", &f.beam_current, Note::Ampere);
    one(CONDITION, "스폿", &f.spot, Note::None);
    one(CONDITION, "검출기", &f.detector_name, Note::None);
    one(CONDITION, "검출기 방식", &f.detector_mode, Note::None);
    one(CONDITION, "BitShift", &f.bit_shift, Note::None);
    one(USER, "사용자", &f.user_name, Note::None);
    one(USER, "UserText", &f.user_text, Note::None);
    one(USER, "UserTextUnicode", &f.user_text_unicode, Note::None);
    if let (Some(item), Some(decoded)) = (
        items.last_mut().filter(|i| i.label == "UserTextUnicode"),
        &f.user_text_unicode_decoded,
    ) {
        item.note = Some(format!("UTF-16LE 16진수로 풀면: {decoded}"));
    }
    items
}

// ---------------------------------------------------------------------------
// JSON
// ---------------------------------------------------------------------------

/// 출처를 JSON으로.
pub fn source_json(source: &Source, blocks: &[MetaBlock]) -> Value {
    Obj::new()
        .put("block", source.block)
        .put("page", source.page)
        .put(
            "location",
            blocks.get(source.block).map_or("", |b| b.location.as_str()),
        )
        .put("tag", source.tag)
        .put("tag_name", source.tag_name)
        .put("section", source.section.as_str())
        .put("key", source.key.as_str())
        .put("line", source.line)
        .put("raw_line", source.raw_line.as_str())
        .put("label", source.label())
        .build()
}

fn angle_json(a: &AngleReading) -> Value {
    let unit = match a.unit {
        AngleUnit::Radians => "radians",
        AngleUnit::Degrees => "degrees",
        AngleUnit::Undetermined => "undetermined",
    };
    Obj::new()
        .put("raw", a.raw)
        .put("degrees_if_radians", a.degrees_if_radians)
        .put("degrees_if_degrees", a.degrees_if_degrees)
        .put("unit", unit)
        .put("unit_label", a.unit.label())
        .put_opt("degrees", a.degrees)
        .put("describe", a.describe())
        .build()
}

/// CASE 추정의 짧은 부호.
pub fn case_code(guess: CaseGuess) -> &'static str {
    match guess {
        CaseGuess::Case1 => "case1",
        CaseGuess::Case2 => "case2",
        CaseGuess::OtherTilt => "other_tilt",
        CaseGuess::NotIonBeam => "not_ion_beam",
        CaseGuess::Undetermined => "undetermined",
    }
}

/// 빔 종류의 짧은 부호.
pub fn beam_code(beam: BeamKind) -> &'static str {
    match beam {
        BeamKind::Ion => "ion",
        BeamKind::Electron => "electron",
        BeamKind::Unknown => "unknown",
    }
}

fn opt_str(value: Option<&str>) -> Value {
    value.map_or(Value::Null, Value::from)
}

fn hfw_json(h: &HfwCheck) -> Value {
    Obj::new()
        .put("pixel_width_m", h.pixel_width_m)
        .put("resolution_x", h.resolution_x)
        .put("resolution_from_tiff", h.resolution_from_tiff)
        .put("product_m", h.product_m)
        .put("hfw_m", h.hfw_m)
        .put("relative_difference", h.relative_difference)
        .put("consistent", h.consistent)
        .build()
}

fn layout_json(layout: ChunkLayout) -> Value {
    match layout {
        ChunkLayout::None => Obj::new().put("kind", "none").put("count", 0).build(),
        ChunkLayout::Strips { count } => {
            Obj::new().put("kind", "strips").put("count", count).build()
        }
        ChunkLayout::Tiles {
            tile_width,
            tile_length,
            count,
        } => Obj::new()
            .put("kind", "tiles")
            .put("count", count)
            .put("tile_width", tile_width)
            .put("tile_length", tile_length)
            .build(),
    }
}

/// 스트립·타일 배치의 한국어 이름.
pub fn layout_label(layout: ChunkLayout) -> String {
    match layout {
        ChunkLayout::None => "화소 위치 미기록".to_string(),
        ChunkLayout::Strips { count } => format!("스트립 {count}개"),
        ChunkLayout::Tiles {
            tile_width,
            tile_length,
            count,
        } => format!("타일 {count}개({tile_width}x{tile_length})"),
    }
}

/// 바이트 순서의 한국어 이름.
pub fn byte_order_label(order: ByteOrder) -> &'static str {
    match order {
        ByteOrder::Little => "리틀 엔디안",
        ByteOrder::Big => "빅 엔디안",
    }
}

impl Report {
    /// 화면용 JSON(모양은 `src/web.rs` 맨 위 주석).
    pub fn to_json(&self) -> Value {
        let blocks = &self.blocks;
        Obj::new()
            .put("version", VERSION)
            .put(
                "file",
                Obj::new()
                    .put("name", self.file.name.as_str())
                    .put("size", self.file.size)
                    .put("synthetic", self.file.synthetic),
            )
            .put("tiff", self.tiff_json())
            .put(
                "tags",
                self.tags
                    .iter()
                    .map(|t| {
                        Obj::new()
                            .put("tag", t.tag)
                            .put("name", t.name)
                            .put("type", t.type_name)
                            .put("type_code", t.type_code)
                            .put("count", t.count)
                            .put("preview", t.preview.as_str())
                            .put("problem", opt_str(t.problem.as_deref()))
                            .build()
                    })
                    .collect::<Vec<Value>>(),
            )
            .put("meta_blocks", self.blocks_json())
            .put(
                "fei_tags",
                self.fei_tags
                    .iter()
                    .map(|t| {
                        Obj::new()
                            .put("page", t.page)
                            .put("location", t.location.as_str())
                            .put("tag", t.tag)
                            .put("tag_name", pg_tiff::tags::tag_name(t.tag))
                            .put("count", t.count)
                            .put("state", fei_tag_state_code(t.state))
                            .build()
                    })
                    .collect::<Vec<Value>>(),
            )
            .put("facts", self.facts_json())
            .put(
                "transcribe_lines",
                self.transcribe
                    .iter()
                    .map(|t| {
                        Obj::new()
                            .put("label", t.label)
                            .put("required", t.required)
                            .put("requirement", t.requirement())
                            .put("wanted", t.wanted.as_str())
                            .put(
                                "status",
                                if t.found.is_some() {
                                    "found"
                                } else {
                                    "missing"
                                },
                            )
                            .put("copy", opt_str(t.copy.as_deref()))
                            .put(
                                "empty",
                                t.found.is_some()
                                    && t.copy
                                        .as_deref()
                                        .is_some_and(|c| c.ends_with(blocks::EMPTY_VALUE)),
                            )
                            .put("note", opt_str(t.note.as_deref()))
                            .put("kind", t.kind())
                            .put(
                                "source",
                                t.found
                                    .as_ref()
                                    .map_or(Value::Null, |s| source_json(s, blocks)),
                            )
                            .build()
                    })
                    .collect::<Vec<Value>>(),
            )
            .put(
                "cd_candidates",
                Obj::new()
                    .put(
                        "items",
                        self.cd
                            .items
                            .iter()
                            .map(|c| {
                                let b = blocks.get(c.block);
                                Obj::new()
                                    .put("block", c.block)
                                    .put("tag", b.map_or(0, |b| b.tag))
                                    .put("tag_name", b.map_or("", |b| b.tag_name))
                                    .put("location", b.map_or("", |b| b.location.as_str()))
                                    .put("line", c.line)
                                    .put("section", c.section.as_str())
                                    .put("name", c.name.as_str())
                                    .put("raw_line", c.raw_line.as_str())
                                    .put("reason", c.reason.as_str())
                                    .build()
                            })
                            .collect::<Vec<Value>>(),
                    )
                    .put("total", self.cd.total)
                    .put("truncated", self.cd.truncated())
                    .put("limit", MAX_CD_CANDIDATES),
            )
            .put("decode", self.decode_json())
            .put("databar", self.databar_json())
            .put(
                "warnings",
                self.warnings
                    .iter()
                    .map(|w| Value::from(w.as_str()))
                    .collect::<Vec<Value>>(),
            )
            .build()
    }

    fn tiff_json(&self) -> Value {
        let t = &self.tiff;
        let pages: Vec<Value> = t
            .pages
            .iter()
            .map(|p| {
                Obj::new()
                    .put("index", p.index)
                    .put("label", p.label.as_str())
                    .put_opt("width", p.width)
                    .put_opt("height", p.height)
                    .put("bits", p.bits.clone())
                    .put("samples", p.samples)
                    .put("photometric", p.photometric.as_str())
                    .put("compression", p.compression.as_str())
                    .put("layout", layout_json(p.layout))
                    .put("layout_label", layout_label(p.layout))
                    .put("thumbnail", p.thumbnail)
                    .put("tag_count", p.tag_count)
                    .put("children", p.children.clone())
                    .put("summary", p.summary.as_str())
                    .build()
            })
            .collect();
        Obj::new()
            .put("format", t.format)
            .put("byte_order", t.byte_order.mark())
            .put("byte_order_label", byte_order_label(t.byte_order))
            .put("structure_line", t.structure_line.as_str())
            .put("main_page", t.main_page)
            .put("pages", pages)
            .build()
    }

    fn blocks_json(&self) -> Value {
        let list: Vec<Value> = self
            .blocks
            .iter()
            .enumerate()
            .map(|(i, b)| {
                let sections = line_sections(b);
                let lines: Vec<Value> = b
                    .lines
                    .iter()
                    .take(MAX_BLOCK_LINES)
                    .enumerate()
                    .map(|(n, text)| {
                        Obj::new()
                            .put("n", n + 1)
                            .put("section", sections.get(n).copied().unwrap_or(""))
                            .put("text", text.as_str())
                            .build()
                    })
                    .collect();
                Obj::new()
                    .put("index", i)
                    .put("page", b.page)
                    .put("location", b.location.as_str())
                    .put("tag", b.tag)
                    .put("tag_name", b.tag_name)
                    .put("kind", b.kind.label())
                    .put("kind_code", meta_kind_code(b.kind))
                    .put("decoded_xml", opt_str(b.decoded_xml().as_deref()))
                    .put("encoding", b.encoding_label())
                    .put("replaced", b.replaced)
                    .put("value_truncated", b.truncated)
                    .put("total_lines", b.lines.len())
                    .put(
                        "lines_truncated",
                        b.lines.len() > MAX_BLOCK_LINES || b.lines_truncated,
                    )
                    .put("lines", lines)
                    .build()
            })
            .collect();
        Value::Arr(list)
    }

    fn facts_json(&self) -> Value {
        let f = &self.facts;
        let blocks = &self.blocks;
        let case = &f.case;
        let pixel = &f.pixel;
        let items: Vec<Value> = f
            .items
            .iter()
            .map(|item| {
                Obj::new()
                    .put("group", item.group)
                    .put("label", item.label.as_str())
                    .put("raw", item.fact.raw.as_str())
                    .put_opt("number", item.fact.number)
                    .put("suffix", item.fact.suffix.as_str())
                    .put("note", opt_str(item.note.as_deref()))
                    .put("angle", item.angle.as_ref().map_or(Value::Null, angle_json))
                    .put_opt("bool", item.flag)
                    .put("empty", item.fact.raw.trim().is_empty())
                    .put("copy", mark_empty(item.fact.copy_line(), &item.fact.raw))
                    .put("source", source_json(&item.fact.source, blocks))
                    .build()
            })
            .collect();
        Obj::new()
            .put("provisional", true)
            .put(
                "beam",
                Obj::new()
                    .put("kind", beam_code(f.beam))
                    .put("label", f.beam.label())
                    .put("section", opt_str(f.beam_section.as_deref()))
                    .put("scan_section", opt_str(f.scan_section.as_deref())),
            )
            .put(
                "case",
                Obj::new()
                    .put("code", case_code(case.guess))
                    .put("label", case.guess.label())
                    .put(
                        "stage_tilt",
                        case.stage_tilt.as_ref().map_or(Value::Null, angle_json),
                    )
                    .put(
                        "tilt_source",
                        case.tilt_source
                            .as_ref()
                            .map_or(Value::Null, |s| source_json(s, blocks)),
                    )
                    .put("reasons", case.reasons.clone()),
            )
            .put(
                "pixel",
                Obj::new()
                    .put_opt("width_nm", pixel.width_nm)
                    .put_opt("height_nm", pixel.height_nm)
                    .put(
                        "width_source",
                        pixel
                            .width_source
                            .as_ref()
                            .map_or(Value::Null, |s| source_json(s, blocks)),
                    )
                    .put(
                        "height_source",
                        pixel
                            .height_source
                            .as_ref()
                            .map_or(Value::Null, |s| source_json(s, blocks)),
                    )
                    .put("width_from_hfw", pixel.width_from_hfw)
                    .put(
                        "hfw_check",
                        pixel.hfw_check.as_ref().map_or(Value::Null, hfw_json),
                    )
                    .put("notes", pixel.notes.clone()),
            )
            .put(
                "user_text_unicode_decoded",
                opt_str(f.user_text_unicode_decoded.as_deref()),
            )
            .put("items", items)
            .build()
    }

    fn decode_json(&self) -> Value {
        let d = &self.decode;
        let mut obj = Obj::new()
            .put("ok", d.ok.is_some())
            .put("error", opt_str(d.error.as_ref().map(|e| e.1.as_str())))
            .put("error_kind", opt_str(d.error.as_ref().map(|e| e.0)));
        if let Some(ok) = &d.ok {
            obj = obj
                .put("width", ok.width)
                .put("height", ok.height)
                .put("channels", ok.channels)
                .put("bits", ok.bits)
                .put("file_bits", ok.file_bits)
                .put("palette", ok.palette)
                .put("palette_gray", ok.palette_gray)
                .put("rgb", ok.rgb)
                .put("rgb_gray", ok.rgb_gray)
                .put("white_is_zero", ok.white_is_zero)
                .put("alpha_dropped", ok.alpha_dropped)
                .put("min", ok.min)
                .put("max", ok.max)
                .put(
                    "window",
                    Obj::new()
                        .put("lo_percent", DEFAULT_LO_PERCENT)
                        .put("hi_percent", DEFAULT_HI_PERCENT)
                        .put("lo", ok.window_lo)
                        .put("hi", ok.window_hi)
                        .put("applied", ok.windowed),
                )
                .put("truncated_rows", ok.truncated_rows)
                .put("notes", ok.notes.clone());
        }
        obj.build()
    }

    fn databar_json(&self) -> Value {
        let d = &self.databar;
        Obj::new()
            .put_opt("meta_height", d.meta.height)
            .put_opt("meta_from_key", d.meta.from_key)
            .put_opt("meta_from_resolution", d.meta.from_resolution)
            .put("meta_note", d.meta.note.as_str())
            .put(
                "pixel",
                d.pixel.as_ref().map_or(Value::Null, |p| {
                    Obj::new()
                        .put("top_row", p.top_row)
                        .put("height", p.height)
                        .put("confidence", p.confidence)
                        .put("note", p.note.as_str())
                        .build()
                }),
            )
            .put_opt("agree", d.agree)
            .put("summary", d.summary.as_str())
            .build()
    }

    /// 콘솔 한 줄 요약(서버 방식에서 인수로 받은 파일을 읽었을 때).
    pub fn console_summary(&self) -> String {
        let pixel = match self.facts.pixel.width_nm {
            Some(nm) => format!("픽셀 {} nm", format_sig(nm, 4)),
            None => "픽셀 크기 없음".to_string(),
        };
        format!(
            "{} · {} · {} · {}",
            self.tiff.structure_line,
            self.facts.beam.label(),
            self.facts.case.guess.label(),
            pixel
        )
    }
}

#[cfg(test)]
pub(crate) mod test_util {
    //! 시험용: 장비 정보 글을 바꾼 TIFF 만들기.
    use pg_tiff::sample::{SampleSpec, sample_ini};

    /// 장비 정보(34682)에 `ini`를 담은 64x64 8비트 TIFF.
    pub fn tiff_with_ini(ini: &str) -> Vec<u8> {
        let pixels = vec![100_u8; 64 * 64];
        let options = pg_tiff::write::WriteOptions {
            extra_tags: vec![pg_tiff::write::ExtraTag::ascii(
                pg_tiff::fei::TAG_FEI_HELIOS,
                ini,
            )],
            ..Default::default()
        };
        pg_tiff::write::write_tiff(64, 64, pg_tiff::write::PixelData::Gray8(&pixels), &options)
            .expect("시험용 TIFF")
    }

    /// 예시 CASE 1 장비 정보에서 `from`을 `to`로 바꾼 글(바꿀 글이 없으면 시험을 멈춘다).
    pub fn sample_ini_with(changes: &[(&str, &str)]) -> String {
        let mut ini = sample_ini(&SampleSpec::default());
        for (from, to) in changes {
            assert!(ini.contains(from), "{from} 없음");
            ini = ini.replacen(from, to, 1);
        }
        ini
    }

    /// `[Stage]`에 StageTa가 있고 빔 구역([IBeam])에는 StageTa·StageTb가 없는 장비 정보.
    pub fn stage_ta_outside_beam_ini() -> String {
        sample_ini_with(&[
            ("StageTa=0.907571211037051\r\nStageTb=0\r\n", ""),
            (
                "StageTb=0\r\nSpecTilt",
                "StageTa=0.9075712110\r\nStageTb=0\r\nSpecTilt",
            ),
        ])
    }

    /// UserText에는 CD가 없고 16진수 UserTextUnicode를 풀면 CD가 나오는 장비 정보.
    pub fn unicode_only_cd_ini() -> String {
        sample_ini_with(&[("UserText=SAMPLE synthetic CD=512.3nm", "UserText=lot A")])
    }

    /// 시험용 base64 인코더(표준 글자표, `=` 채움).
    pub fn base64(data: &[u8]) -> String {
        const TABLE: &[u8; 64] =
            b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
        let mut out = String::new();
        for chunk in data.chunks(3) {
            let b = [
                chunk[0],
                chunk.get(1).copied().unwrap_or(0),
                chunk.get(2).copied().unwrap_or(0),
            ];
            let n = u32::from(b[0]) << 16 | u32::from(b[1]) << 8 | u32::from(b[2]);
            for i in 0..4 {
                if i <= chunk.len() {
                    out.push(char::from(TABLE[(n >> (18 - 6 * i) & 63) as usize]));
                } else {
                    out.push('=');
                }
            }
        }
        out
    }

    fn tiff_with_tags(extra_tags: Vec<pg_tiff::write::ExtraTag>) -> Vec<u8> {
        let options = pg_tiff::write::WriteOptions {
            extra_tags,
            ..Default::default()
        };
        pg_tiff::write::write_tiff(
            64,
            64,
            pg_tiff::write::PixelData::Gray8(&[90; 4096]),
            &options,
        )
        .expect("시험용 TIFF")
    }

    /// xT 14.5 Hydra 이온빔 꼴(공개 실제 파일 T03과 같은 배치): 34680 base64 XML, 34682 INI(빔 구역의
    /// TiltCorrection 두 줄이 빈 값), 34683 XML.
    pub fn hydra_like_tiff() -> Vec<u8> {
        let xml = "<?xml version=\"1.0\"?>\r\n<Metadata>\r\n  <Tilt>0.274032</Tilt>\r\n</Metadata>";
        let mut payload = vec![0xEF, 0xBB, 0xBF];
        payload.extend_from_slice(xml.as_bytes());
        let ini = "[Beam]\r\nBeam=IBeam\r\nScan=IScan\r\nScanRotation=0\r\n[IBeam]\r\nStageTa=0.274032\r\nTiltCorrectionIsOn=\r\nTiltCorrectionAngle=\r\n[Stage]\r\nStageT=0.274032\r\n[Scan]\r\nPixelWidth=3.59722e-007\r\nPixelHeight=3.59722e-007\r\n";
        tiff_with_tags(vec![
            pg_tiff::write::ExtraTag::ascii(34680, &base64(&payload)),
            pg_tiff::write::ExtraTag::ascii(34682, ini),
            pg_tiff::write::ExtraTag::ascii(34683, "<?xml version=\"1.0\"?><a/>"),
        ])
    }

    /// Slice&View 슬라이스 영상 꼴(공개 실제 파일 T05n과 같은 배치): 34682·34683이 count 1의 빈 값.
    pub fn empty_fei_tag_tiff() -> Vec<u8> {
        tiff_with_tags(vec![
            pg_tiff::write::ExtraTag::ascii(34682, ""),
            pg_tiff::write::ExtraTag::ascii(34683, ""),
        ])
    }
}

#[cfg(test)]
mod tests {
    use super::test_util::*;
    use super::*;
    use pg_tiff::sample::{SampleCase, SampleSpec, sample_fei_tiff};

    #[test]
    fn cd_is_the_first_transcribe_line() {
        let r = report_of(&small(SampleCase::Case1, 8, true));
        let first = &r.transcribe[0];
        assert!(first.cd && first.required);
        assert_eq!(
            first.copy.as_deref(),
            Some("[User] UserText=SAMPLE synthetic CD=512.3nm")
        );
        // 예시의 UserTextUnicode는 UserText와 같은 글이라 CD 후보를 하나만 둔다.
        assert_eq!(r.cd.total, 1);
        assert_eq!(r.transcribe.iter().filter(|t| t.cd).count(), 1);
        let v = r.to_json();
        let tl = v.get("transcribe_lines").and_then(Value::as_array).unwrap();
        assert_eq!(tl[0].get("kind").and_then(Value::as_str), Some("cd"));
        assert_eq!(tl[1].get("kind").and_then(Value::as_str), Some("line"));
        assert_eq!(tl[0].get("note"), Some(&Value::Null));
    }

    #[test]
    fn stage_ta_outside_the_beam_section_is_reported() {
        let r = inspect(
            "m2.tif",
            &tiff_with_ini(&stage_ta_outside_beam_ini()),
            false,
        )
        .unwrap();
        let copies: Vec<&str> = r
            .transcribe
            .iter()
            .filter_map(|t| t.copy.as_deref())
            .collect();
        assert!(
            copies.contains(&"[Stage] StageTa=0.9075712110"),
            "{copies:#?}"
        );
        let missing = r
            .transcribe
            .iter()
            .find(|t| t.wanted == "[IBeam] StageTa")
            .unwrap();
        assert!(missing.note.as_deref().unwrap().contains("다른 구역"));
        // 잠정 해석의 스테이지 기울기 묶음에도 [Stage] StageTa가 보인다.
        let tilt: Vec<String> = r
            .facts
            .items
            .iter()
            .filter(|i| i.group == group::TILT)
            .map(|i| i.fact.copy_line())
            .collect();
        assert!(
            tilt.contains(&"[Stage] StageTa=0.9075712110".to_string()),
            "{tilt:#?}"
        );
        assert!(tilt.contains(&"[Stage] StageTb=0".to_string()));
        // 같은 줄을 두 번 보이지 않는다.
        assert_eq!(
            tilt.iter()
                .filter(|t| t.as_str() == "[Stage] StageTb=0")
                .count(),
            1
        );
        let item = r
            .facts
            .items
            .iter()
            .find(|i| i.fact.copy_line() == "[Stage] StageTa=0.9075712110")
            .unwrap();
        assert_eq!(item.label, "스테이지 StageTa");
        assert!(item.angle.is_some());
    }

    #[test]
    fn json_marks_empty_values_base64_xml_and_fei_tag_states() {
        let r = inspect("hydra.tif", &hydra_like_tiff(), false).unwrap();
        let v = r.to_json();
        let blocks = v.get("meta_blocks").and_then(Value::as_array).unwrap();
        let first = &blocks[0];
        assert_eq!(
            first.get("kind").and_then(Value::as_str),
            Some("base64 XML")
        );
        assert_eq!(
            first.get("kind_code").and_then(Value::as_str),
            Some("base64_xml")
        );
        assert!(
            first
                .get("decoded_xml")
                .and_then(Value::as_str)
                .unwrap()
                .contains("<Tilt>0.274032</Tilt>")
        );
        assert_eq!(blocks[1].get("decoded_xml"), Some(&Value::Null));
        let tags: Vec<(f64, &str)> = v
            .get("fei_tags")
            .and_then(Value::as_array)
            .unwrap()
            .iter()
            .map(|t| {
                (
                    t.get("tag").and_then(Value::as_f64).unwrap(),
                    t.get("state").and_then(Value::as_str).unwrap(),
                )
            })
            .collect();
        assert_eq!(tags, vec![(34680.0, "base64_xml"), (34682.0, "ini")]);
        // 빈 값 줄: 옮겨 적을 줄과 잠정 해석 모두 "(빈 값)"과 empty=true.
        let line = v
            .get("transcribe_lines")
            .and_then(Value::as_array)
            .unwrap()
            .iter()
            .find(|t| t.get("wanted").and_then(Value::as_str) == Some("[IBeam] TiltCorrectionIsOn"))
            .unwrap();
        assert_eq!(
            line.get("copy").and_then(Value::as_str),
            Some("[IBeam] TiltCorrectionIsOn= (빈 값)")
        );
        assert_eq!(line.get("status").and_then(Value::as_str), Some("found"));
        assert_eq!(line.get("empty"), Some(&Value::Bool(true)));
        let item = v
            .get("facts")
            .and_then(|f| f.get("items"))
            .and_then(Value::as_array)
            .unwrap()
            .iter()
            .find(|i| i.get("label").and_then(Value::as_str) == Some("기울기 보정 각도"))
            .unwrap();
        assert_eq!(
            item.get("copy").and_then(Value::as_str),
            Some("[IBeam] TiltCorrectionAngle= (빈 값)")
        );
        assert_eq!(item.get("empty"), Some(&Value::Bool(true)));
        assert!(
            item.get("note")
                .and_then(Value::as_str)
                .unwrap()
                .starts_with("빈 값")
        );
        // base64 한 줄은 CD 후보가 되지 않는다.
        assert!(r.cd.items.iter().all(|c| c.block != 0), "{:#?}", r.cd);

        // 빈 FEI 태그(Slice&View 슬라이스 영상 꼴).
        let empty = inspect("slice.tif", &empty_fei_tag_tiff(), false).unwrap();
        let v = empty.to_json();
        let states: Vec<&str> = v
            .get("fei_tags")
            .and_then(Value::as_array)
            .unwrap()
            .iter()
            .map(|t| t.get("state").and_then(Value::as_str).unwrap())
            .collect();
        assert_eq!(states, vec!["empty"]);
        assert!(
            empty
                .warnings
                .iter()
                .any(|w| w.contains("FEI 장비 정보 태그가 비어 있습니다")),
            "{:?}",
            empty.warnings
        );
    }

    #[test]
    fn decoded_user_text_unicode_is_a_cd_candidate() {
        let r = inspect("m3.tif", &tiff_with_ini(&unicode_only_cd_ini()), false).unwrap();
        assert_eq!(r.cd.total, 1, "{:#?}", r.cd);
        assert_eq!(r.cd.items[0].name, "UserTextUnicode");
        let first = &r.transcribe[0];
        assert!(first.cd);
        assert_eq!(
            first.copy.as_deref(),
            Some("[User] UserTextUnicode(풀어 쓴 글)=SAMPLE synthetic CD=512.3nm")
        );
        assert!(r.decoded_line.is_some());
    }

    fn small(case: SampleCase, bits: u8, with_databar: bool) -> SampleSpec {
        SampleSpec {
            case,
            width: 768,
            height: 547,
            with_databar,
            bits,
            palette: bits == 8,
        }
    }

    fn report_of(spec: &SampleSpec) -> Report {
        inspect("예시.tif", &sample_fei_tiff(spec), true).expect("합성 예시는 읽혀야 한다")
    }

    #[test]
    fn truncated_file_reports_partial_pixels_and_skips_the_databar_guess() {
        let spec = small(SampleCase::Case1, 8, true);
        let full = sample_fei_tiff(&spec);
        let whole = inspect("원본.tif", &full, false).unwrap();
        assert_eq!(whole.decode.ok.as_ref().unwrap().truncated_rows, 0);
        assert!(!whole.warnings.iter().any(|w| w == TRUNCATED_NOTE));

        let cut = &full[..full.len() - 20_000];
        let r = inspect("잘림.tif", cut, false).expect("잘린 파일도 보고는 만든다");
        let ok = r.decode.ok.as_ref().expect("남은 화소는 읽는다");
        assert!(ok.truncated_rows > 0 && ok.truncated_rows < ok.height);
        assert_eq!(ok.notes.first().map(String::as_str), Some(TRUNCATED_NOTE));
        assert!(r.warnings.iter().any(|w| w == TRUNCATED_NOTE));
        assert!(
            r.warnings
                .iter()
                .any(|w| w.contains("행을 읽지 못했습니다"))
        );
        assert!(r.databar.pixel.is_none());
        assert_eq!(r.databar.agree, None);
        assert!(r.databar.summary.contains("잘린 부분이라 확인 불가"));
        // 장비 정보는 그대로 읽힌다.
        assert_eq!(r.facts.case.guess, CaseGuess::Case1);
        let json = r.to_json().to_json();
        assert!(json.contains("\"truncated_rows\":"), "{json}");
        let text = crate::render::render_text(&r, false);
        assert!(text.contains("화소 디코드: 일부만 읽음("), "{text}");
        assert!(text.contains(TRUNCATED_NOTE), "{text}");
    }

    #[test]
    fn case1_sample_report_has_the_key_values() {
        let spec = small(SampleCase::Case1, 8, true);
        let r = report_of(&spec);
        assert_eq!(r.file.name, "예시.tif");
        assert!(r.file.synthetic);
        assert!(r.warnings[0].contains("합성 예시"));
        assert_eq!(r.tiff.format, "TIFF");
        assert_eq!(r.tiff.pages.len(), 1);
        assert!(
            r.tiff
                .structure_line
                .starts_with("TIFF(II) 1쪽 · 768x547 · 8비트")
        );
        assert_eq!(r.facts.beam, BeamKind::Ion);
        assert_eq!(r.facts.case.guess, CaseGuess::Case1);
        let tilt = r.facts.case.stage_tilt.unwrap().degrees.unwrap();
        assert!((tilt - 52.0).abs() < 1e-9, "{tilt}");
        let nm = r.facts.pixel.width_nm.unwrap();
        assert!((nm - 3.37).abs() < 1e-9);
        assert!(r.facts.pixel.hfw_check.unwrap().consistent);
        let bar = spec.databar_height() as u64;
        assert_eq!(r.databar.meta.height, Some(bar));
        assert_eq!(r.databar.pixel.as_ref().map(|p| p.height as u64), Some(bar));
        assert_eq!(r.databar.agree, Some(true));
        let ok = r.decode.ok.as_ref().unwrap();
        assert_eq!((ok.width, ok.height, ok.bits), (768, 547, 8));
        assert!(ok.palette && !ok.windowed);
        assert!(r.tags.iter().any(|t| t.tag == 34682));
        assert!(
            r.tags
                .iter()
                .all(|t| t.preview.chars().count() <= TAG_PREVIEW_CHARS + 1)
        );
        // 각 값에 출처 줄이 붙는다.
        for item in &r.facts.items {
            let block = &r.blocks[item.fact.source.block];
            assert_eq!(block.line(item.fact.source.line), item.fact.source.raw_line);
        }
        let groups: Vec<&str> = r.facts.items.iter().map(|i| i.group).collect();
        for g in [
            group::BEAM,
            group::TILT,
            group::CORRECTION,
            group::ROTATION,
            group::PIXEL,
        ] {
            assert!(groups.contains(&g), "{g}");
        }
        assert_eq!(r.cd.items.len(), 1);
        assert!(
            r.numeric_tags
                .iter()
                .any(|t| t.tag == 256 && t.values == [768.0])
        );
        assert!(!r.numeric_tags.iter().any(|t| t.tag == 273));
    }

    #[test]
    fn case2_sixteen_bit_without_databar() {
        let r = report_of(&small(SampleCase::Case2, 16, false));
        assert_eq!(r.facts.case.guess, CaseGuess::Case2);
        let ok = r.decode.ok.as_ref().unwrap();
        assert_eq!(ok.bits, 16);
        assert!(ok.windowed);
        assert!(ok.window_lo < ok.window_hi);
        assert!(ok.min <= ok.window_lo && ok.window_hi <= ok.max);
        assert_eq!(r.databar.meta.height, Some(0));
        assert!(r.databar.pixel.is_none());
        assert_eq!(r.databar.agree, Some(true));
        // CASE 2 예시에는 기울기 보정 줄이 없다: 필수 줄로 "없음"이 남는다.
        let missing: Vec<&str> = r
            .transcribe
            .iter()
            .filter(|t| t.found.is_none())
            .map(|t| t.wanted.as_str())
            .collect();
        assert_eq!(missing, vec!["TiltCorrectionIsOn", "TiltCorrectionAngle"]);
    }

    #[test]
    fn json_has_the_documented_fields() {
        let r = report_of(&small(SampleCase::Case1, 8, true));
        let v = r.to_json();
        let text = v.to_json();
        let back = Value::parse(&text).unwrap();
        assert_eq!(back, v);
        assert_eq!(v.get("version").and_then(Value::as_str), Some(VERSION));
        let facts = v.get("facts").unwrap();
        assert_eq!(
            facts
                .get("case")
                .and_then(|c| c.get("code"))
                .and_then(Value::as_str),
            Some("case1")
        );
        assert_eq!(
            facts
                .get("beam")
                .and_then(|b| b.get("kind"))
                .and_then(Value::as_str),
            Some("ion")
        );
        let blocks = v.get("meta_blocks").and_then(Value::as_array).unwrap();
        assert_eq!(blocks.len(), 1);
        let lines = blocks[0].get("lines").and_then(Value::as_array).unwrap();
        assert_eq!(lines[0].get("text").and_then(Value::as_str), Some("[User]"));
        assert_eq!(
            lines[1].get("section").and_then(Value::as_str),
            Some("User")
        );
        let tl = v.get("transcribe_lines").and_then(Value::as_array).unwrap();
        assert!(tl.iter().any(|t| {
            t.get("copy").and_then(Value::as_str) == Some("[Stage] StageT=0.907571211037051")
                && t.get("source")
                    .and_then(|s| s.get("section"))
                    .and_then(Value::as_str)
                    == Some("Stage")
        }));
        for key in [
            "file",
            "tiff",
            "tags",
            "meta_blocks",
            "facts",
            "transcribe_lines",
            "cd_candidates",
            "decode",
            "databar",
            "warnings",
        ] {
            assert!(v.get(key).is_some(), "{key}");
        }
        assert_eq!(
            v.get("databar")
                .and_then(|d| d.get("agree"))
                .and_then(Value::as_bool),
            Some(true)
        );
    }

    #[test]
    fn non_tiff_input_is_a_korean_error() {
        let err = inspect("a.txt", b"hello, this is not a tiff file", false).unwrap_err();
        assert!(matches!(err, TiffError::NotTiff(_)), "{err:?}");
        assert!(!err.message().is_empty());
        assert!(inspect("empty", b"", false).is_err());
    }

    #[test]
    fn tiff_without_fei_metadata_still_reports() {
        let pixels = vec![7_u8; 64 * 64];
        let bytes = pg_tiff::write::write_tiff(
            64,
            64,
            pg_tiff::write::PixelData::Gray8(&pixels),
            &pg_tiff::write::WriteOptions::default(),
        )
        .unwrap();
        let r = inspect("plain.tif", &bytes, false).unwrap();
        assert!(r.blocks.is_empty());
        assert_eq!(r.facts.case.guess, CaseGuess::Undetermined);
        assert!(r.warnings.iter().any(|w| w.contains("FEI 장비 정보 태그")));
        assert_eq!(r.transcribe.len(), 10);
        assert!(r.transcribe.iter().all(|t| t.found.is_none()));
        // CD 후보가 없어도 CD 자리가 필수로 맨 앞에 남는다.
        assert!(r.transcribe[0].cd && r.transcribe[0].required);
        assert_eq!(
            r.transcribe[0].note.as_deref(),
            Some(transcribe::CD_NOT_FOUND_NOTE)
        );
        let ok = r.decode.ok.as_ref().unwrap();
        assert_eq!((ok.min, ok.max), (7, 7));
    }
}
