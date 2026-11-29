//! 보고서: 보고서 자료([`ReportInput`])에서 (1) 다른 PC의 브라우저에서 그 파일만으로 열리는 HTML 한 파일과
//! (2) Excel(.xlsx) 파일을 만든다. 그래프는 인라인 SVG로 직접 그린다.
//!
//! 외부 crate 없이 표준 라이브러리와 이 작업 공간의 crate(`pg_base`, `pg_enc`, `pg_xlsx`, `pg_compare`,
//! `pg_pipeline`)만 쓴다.
//!
//! # 쓰는 법
//! ```no_run
//! # fn demo(input: &pg_report::ReportInput) -> Result<(), pg_report::ReportError> {
//! let report = pg_report::build_report(input)?;
//! std::fs::write("보고서.html", report.html.as_bytes()).ok();
//! std::fs::write("보고서.xlsx", &report.xlsx).ok();
//! # Ok(()) }
//! ```
//! pg_session이 자료를 JSON으로 넘길 때는 [`ReportInput::from_json`]으로 읽는다(모양은 [`json`] 모듈 설명).
//!
//! # 약속
//! - **같은 자료에서 두 파일을 만든다.** 조건 비교는 [`pg_compare::compare`]를 한 번 돌려 HTML과 Excel이 같은
//!   결과를 쓴다. HTML의 숫자는 pg_compare의 표시 규칙([`pg_compare::format`])으로 반올림한 글자이고, Excel에는
//!   반올림하지 않은 원값을 숫자 칸으로 넣고 같은 자릿수의 표시 형식을 붙인다.
//! - **외부 주소가 없다.** HTML은 style 태그, data URI 그림, 인라인 SVG만 쓰고 스크립트가 없다. 경계 겹쳐 보기
//!   켜고 끄기는 checkbox와 CSS로 한다. 설명문 속 출처는 링크가 아닌 글로 적는다.
//! - **결정적이다.** 같은 자료면 두 번 만든 바이트가 같다. 현재 시각을 읽지 않는다(시각은 호출자가 준 글자).
//!   표의 이미지 순서는 (CASE, 조건 순서, 폴더/파일 이름, id)로 정렬하므로 올린 순서와 상관없다.
//! - **분석을 마치기 전에는 만들지 않는다.** [`ReportInput::confirmed_at`]이 비어 있으면 [`ReportError::NotConfirmed`].
//! - **결과 먼저.** 표지 → 한눈 요약 → CASE별 결과 → 이미지별 결과 → grain 지도 → 제외 이미지 → 부록(값의 정의,
//!   분석 방법과 설정, 이미지별 장비 정보·처리 기록, 프로그램 버전). 화면과 같은 말(시편·분석·부위 이름)을 쓴다.
//! - **잘못된 입력으로 panic하지 않는다.** 길이·개수 상한과 값의 범위를 검사해 [`ReportError`]를 돌려준다.
//!
//! # 모듈
//! - [`model`]: 자료형. 보고서에 적는 항목과 담는 필드의 표가 모듈 설명에 있다.
//! - [`json`]: JSON 읽기·쓰기.
//! - [`svg`]: 그래프(조건별 평균과 신뢰구간, ECD 분포). 프로그램 결과 화면도 같은 함수를 쓸 수 있다.
//! - [`figure`]: grain 지도 그림 인코딩(긴 변 1280화소 JPEG 품질 85 + 투명 PNG 경계).
//! - [`sample`]: 고정된 예시 자료(시험과 `examples/make_sample.rs`가 쓴다).

pub mod figure;
pub mod json;
pub mod model;
pub mod sample;
pub mod svg;

mod html;
mod num;
mod prepare;
mod status;
mod texts;
mod xlsx;

use std::fmt;

pub use crate::model::*;

/// 이미지 수 상한.
pub const MAX_IMAGES: usize = 10_000;
/// 글자(제목, 이름, 사유, 확인 기록 등) 하나의 최대 바이트 수.
pub const MAX_TEXT_BYTES: usize = 64 * 1024;
/// 그림 한 장의 최대 화소 수.
pub const MAX_FIGURE_PIXELS: u64 = 120_000_000;
/// grain 기록·절편 기록 전체의 최대 개수(각각).
pub const MAX_ROWS: usize = 5_000_000;
/// Excel 시트 하나에 쓰는 자료 행의 최대 수(머리 행 제외). 넘으면 앞부분만 쓰고 요약 시트에 적는다.
pub const XLSX_MAX_DATA_ROWS: usize = 1_048_000;

/// 만든 보고서.
#[derive(Debug, Clone, PartialEq)]
pub struct Report {
    /// HTML 한 파일(UTF-8).
    pub html: String,
    /// Excel 파일 바이트.
    pub xlsx: Vec<u8>,
}

/// 보고서를 만들다 생긴 오류. 담긴 문장은 한국어이며 그대로 화면에 보여 줘도 된다.
#[derive(Debug, Clone, PartialEq)]
pub enum ReportError {
    /// 분석을 마치기 전이다.
    NotConfirmed,
    /// 자료 값이 잘못됐다.
    InvalidInput {
        /// 어느 항목인지(예: "이미지 'a.tif'").
        item: String,
        /// 무엇이 잘못됐는지.
        reason: String,
    },
    /// JSON 모양이 잘못됐다.
    Json {
        /// 문제가 된 위치(예: "images[3].parts[0].combined_nm").
        path: String,
        /// 무엇이 잘못됐는지.
        reason: String,
    },
    /// 조건 비교 계산이 실패했다.
    Compare(String),
    /// 그림 인코딩이 실패했다.
    Encode(String),
    /// Excel 쓰기가 실패했다.
    Xlsx(String),
}

impl fmt::Display for ReportError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            ReportError::NotConfirmed => f.write_str(
                "분석을 마치기 전에는 보고서를 만들 수 없습니다. '3 결과'에서 분석이 끝난 뒤 다시 저장해 주세요.",
            ),
            ReportError::InvalidInput { item, reason } => {
                write!(f, "보고서 자료가 잘못됐습니다({item}): {reason}")
            }
            ReportError::Json { path, reason } => {
                write!(f, "보고서 자료 JSON이 잘못됐습니다({path}): {reason}")
            }
            ReportError::Compare(m) => write!(f, "조건 비교를 계산하지 못했습니다: {m}"),
            ReportError::Encode(m) => write!(f, "grain 지도 그림을 만들지 못했습니다: {m}"),
            ReportError::Xlsx(m) => write!(f, "Excel 파일을 만들지 못했습니다: {m}"),
        }
    }
}

impl std::error::Error for ReportError {}

/// HTML과 Excel을 함께 만든다(조건 비교는 한 번만 계산한다).
pub fn build_report(input: &ReportInput) -> Result<Report, ReportError> {
    let prepared = prepare::Prepared::new(input)?;
    let html = html::render(&prepared)?;
    let xlsx = xlsx::render(&prepared)?;
    Ok(Report { html, xlsx })
}

/// HTML만 만든다.
pub fn render_html(input: &ReportInput) -> Result<String, ReportError> {
    let prepared = prepare::Prepared::new(input)?;
    html::render(&prepared)
}

/// Excel만 만든다.
pub fn render_xlsx(input: &ReportInput) -> Result<Vec<u8>, ReportError> {
    let prepared = prepare::Prepared::new(input)?;
    xlsx::render(&prepared)
}

/// 결과 화면에 보낼 그래프 하나(보고서 HTML에 들어가는 것과 같은 SVG).
#[derive(Debug, Clone, PartialEq)]
pub struct ChartSvg {
    /// CASE.
    pub case: pg_compare::Case,
    /// 비교 묶음: `single`·`upper`·`lower`(pad 위치) 또는 접합면 지표 `bond`.
    pub group: &'static str,
    /// 그래프 종류: `means`(조건별 평균 절편 길이)·`ecd`(ECD 분포)·`bif`·`gpd`.
    pub kind: &'static str,
    /// 그래프 제목.
    pub title: String,
    /// 따로 열 수 있는 SVG 글자(xmlns 포함, [`svg::to_standalone`]). `<img>`로 보여도 그려진다.
    pub svg: String,
}

/// 보고서와 같은 그래프들을 만든다(결과 화면용). 순서는 보고서와 같다(CASE → 묶음 → 접합면 지표).
pub fn render_charts(input: &ReportInput) -> Result<Vec<ChartSvg>, ReportError> {
    let p = prepare::Prepared::new(input)?;
    let conf = pg_compare::format::conf_label(p.compare.options.conf);
    let mut out = Vec::new();
    for cv in &p.cases {
        for g in p.compare.groups.iter().filter(|g| g.key.case == cv.case) {
            let (means, hist) = html::group_charts(&p, g, &conf);
            let group = g.key.position.code();
            out.push(ChartSvg {
                case: cv.case,
                group,
                kind: "means",
                title: means.title.clone(),
                svg: svg::to_standalone(&svg::chart_condition_means(&means)),
            });
            out.push(ChartSvg {
                case: cv.case,
                group,
                kind: "ecd",
                title: hist.title.clone(),
                svg: svg::to_standalone(&svg::chart_histograms(&hist)),
            });
        }
        for b in p.compare.bond.iter().filter(|b| b.case == cv.case) {
            let (bif, gpd) = html::bond_charts(b, &conf);
            for (kind, chart) in [("bif", bif), ("gpd", gpd)] {
                out.push(ChartSvg {
                    case: cv.case,
                    group: "bond",
                    kind,
                    title: chart.title.clone(),
                    svg: svg::to_standalone(&svg::chart_condition_means(&chart)),
                });
            }
        }
    }
    Ok(out)
}

/// 저장할 때 권하는 파일 이름 `(HTML, Excel)`. 제목에서 파일 이름에 못 쓰는 글자를 `_`로 바꾼다.
pub fn suggested_file_names(input: &ReportInput) -> (String, String) {
    let title = if input.header.title.trim().is_empty() {
        texts::DEFAULT_TITLE.to_string()
    } else {
        input.header.title.trim().to_string()
    };
    let mut base: String = title
        .chars()
        .map(|c| {
            if c.is_control() || matches!(c, '<' | '>' | ':' | '"' | '/' | '\\' | '|' | '?' | '*') {
                '_'
            } else {
                c
            }
        })
        .take(80)
        .collect();
    base = base.trim_end_matches(['.', ' ']).to_string();
    if base.is_empty() {
        base = "report".to_string();
    }
    (format!("{base}.html"), format!("{base}.xlsx"))
}
