//! 분석 흐름의 오류.

use pg_edge::EdgeError;
use pg_filter::FilterError;
use pg_measure::MeasureError;
use pg_segment::SegmentError;
use std::fmt;

use crate::settings::SettingsError;

/// 분석을 끝내지 못한 이유.
#[derive(Debug, Clone, PartialEq)]
pub enum PipelineError {
    /// 영상의 폭이나 높이가 0이다.
    EmptyImage,
    /// 영상 자료의 길이가 `w * h`와 다르다.
    BadImage { w: usize, h: usize, len: usize },
    /// 마스크의 크기가 영상과 다르다. 크기는 `(폭, 높이)`.
    SizeMismatch {
        what: &'static str,
        expected: (usize, usize),
        actual: (usize, usize),
    },
    /// 분석 영역이 비어 있다.
    EmptyRegion { what: &'static str },
    /// 분석 영역이 너무 작다(화소 수, 또는 가로·세로 폭).
    RegionTooSmall {
        what: &'static str,
        area_px: u64,
        width_px: usize,
        height_px: usize,
    },
    /// 위·아래 pad 마스크가 전체 분석 영역 밖으로 나간다.
    PartOutsideFull {
        what: &'static str,
        x: usize,
        y: usize,
    },
    /// 접합선 없이 위·아래 pad 마스크를 주었다(단독 pad에는 위·아래 마스크가 없다).
    PartMasksWithoutBondLine,
    /// 화소 크기가 올바르지 않다.
    BadScale { px_w_nm: f64, px_h_nm: f64 },
    /// 비교 묶음의 가장 큰 화소 크기가 올바르지 않다.
    BadGroupPixelSize { value_nm: f64 },
    /// 설정값이 잘못됐다.
    Settings(SettingsError),
    /// 줄무늬 줄이기·잡음 제거 단계의 오류.
    Filter(FilterError),
    /// 대비 보정·경계 찾기 단계의 오류.
    Edge(EdgeError),
    DsInference(String),
    /// 영역 나누기 단계의 오류.
    Segment(SegmentError),
    /// 측정 단계의 오류.
    Measure(MeasureError),
    /// 취소 깃발이 켜져 분석을 멈췄다.
    Cancelled,
    /// 이 분석 결과에 없는 pad 부위를 물었다(예: 단독 pad 결과에 위 pad).
    NoSuchPart,
    /// 수동 비교에 준 영역이 분석할 때의 영역과 다르다.
    RegionsChanged,
    /// 수동 비교의 시험선 색인이 범위 밖이다.
    ManualLineOutOfRange { line: usize, count: usize },
    /// 같은 시험선의 수동 값이 두 번 들어 있다.
    ManualDuplicateLine { line: usize },
    /// 수동 비교에서 누른 위치가 유한한 수가 아니다.
    ManualBadPosition { line: usize },
    /// 저장해 둔 단계 결과가 깨졌다(프로그램 결함).
    CacheCorrupt { stage: &'static str },
}

impl fmt::Display for PipelineError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            PipelineError::EmptyImage => write!(f, "영상이 비어 있습니다(폭이나 높이가 0)."),
            PipelineError::BadImage { w, h, len } => write!(
                f,
                "영상 자료의 길이가 맞지 않습니다(폭 {w}, 높이 {h}, 화소 {len}개)."
            ),
            PipelineError::SizeMismatch {
                what,
                expected,
                actual,
            } => write!(
                f,
                "{what}의 크기({} x {})가 영상 크기({} x {})와 다릅니다.",
                actual.0, actual.1, expected.0, expected.1
            ),
            PipelineError::EmptyRegion { what } => {
                write!(
                    f,
                    "{what}이(가) 비어 있습니다. pad 윤곽을 다시 지정해 주세요."
                )
            }
            PipelineError::RegionTooSmall {
                what,
                area_px,
                width_px,
                height_px,
            } => write!(
                f,
                "{what}이(가) 너무 작습니다({area_px}화소, 폭 {width_px} x 높이 {height_px}화소). pad 윤곽을 다시 지정해 주세요."
            ),
            PipelineError::PartOutsideFull { what, x, y } => write!(
                f,
                "{what}이(가) 전체 분석 영역 밖으로 나갑니다(x={x}, y={y})."
            ),
            PipelineError::PartMasksWithoutBondLine => write!(
                f,
                "접합선 없이 위·아래 pad 영역이 들어왔습니다. 접합 쌍이면 접합선을 지정해 주세요."
            ),
            PipelineError::BadScale { px_w_nm, px_h_nm } => write!(
                f,
                "화소 크기가 올바르지 않습니다(가로 {px_w_nm} nm, 세로 {px_h_nm} nm)."
            ),
            PipelineError::BadGroupPixelSize { value_nm } => write!(
                f,
                "비교 묶음의 가장 큰 화소 크기가 올바르지 않습니다({value_nm} nm)."
            ),
            PipelineError::Settings(e) => write!(f, "{e}"),
            PipelineError::Filter(e) => write!(f, "잡음 제거 단계: {e}"),
            PipelineError::Edge(e) => write!(f, "대비 보정·경계 찾기 단계: {e}"),
            PipelineError::DsInference(message) => write!(f, "DS U-Net 경계 추론: {message}"),
            PipelineError::Segment(e) => write!(f, "영역 나누기 단계: {e}"),
            PipelineError::Measure(e) => write!(f, "측정 단계: {e}"),
            PipelineError::Cancelled => write!(f, "분석을 취소했습니다."),
            PipelineError::NoSuchPart => {
                write!(f, "이 분석 결과에는 요청한 pad 부위가 없습니다.")
            }
            PipelineError::RegionsChanged => write!(
                f,
                "분석한 뒤에 pad 영역이 바뀌었습니다. 다시 분석한 뒤에 수동으로 세어 주세요."
            ),
            PipelineError::ManualLineOutOfRange { line, count } => write!(
                f,
                "수동 비교의 시험선 번호 {line}이(가) 범위를 벗어났습니다(시험선 {count}개)."
            ),
            PipelineError::ManualDuplicateLine { line } => {
                write!(f, "같은 시험선({line})의 수동 값이 두 번 들어 있습니다.")
            }
            PipelineError::ManualBadPosition { line } => {
                write!(f, "시험선 {line}에서 누른 위치가 올바른 수가 아닙니다.")
            }
            PipelineError::CacheCorrupt { stage } => write!(
                f,
                "저장해 둔 '{stage}' 결과를 읽지 못했습니다. 프로그램 결함이니 다시 분석해 주세요."
            ),
        }
    }
}

impl std::error::Error for PipelineError {}

impl From<SettingsError> for PipelineError {
    fn from(e: SettingsError) -> Self {
        PipelineError::Settings(e)
    }
}

impl From<FilterError> for PipelineError {
    fn from(e: FilterError) -> Self {
        PipelineError::Filter(e)
    }
}

impl From<EdgeError> for PipelineError {
    fn from(e: EdgeError) -> Self {
        PipelineError::Edge(e)
    }
}

impl From<SegmentError> for PipelineError {
    fn from(e: SegmentError) -> Self {
        PipelineError::Segment(e)
    }
}

impl From<MeasureError> for PipelineError {
    fn from(e: MeasureError) -> Self {
        PipelineError::Measure(e)
    }
}
