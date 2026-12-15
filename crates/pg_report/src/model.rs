//! 보고서 자료형 [`ReportInput`]. pg_session이 채워 [`crate::build_report`]에 넘긴다(JSON으로 넘길 때는
//! [`ReportInput::from_json`]).
//!
//! 모든 수치는 반올림하지 않은 원값이다. 표시 글자는 보고서가 pg_compare의 표시 규칙으로 만든다.
//! 시각은 모두 호출자가 만든 "기록용 표시" 글자이며(예: "2026-11-27 14:05"), 보고서는 그대로 적기만 한다.
//!
//! # 보고서에 적는 항목과 담는 곳
//!
//! | 항목 | 필드 |
//! |---|---|
//! | 제목(자동 또는 사용자 입력), 만든 시각, 프로그램 버전 | [`ReportHeader`] |
//! | 분석을 마친 시각(비어 있으면 보고서를 만들지 않는다) | [`ReportInput::confirmed_at`] |
//! | CASE별 설정('고급' 포함) | [`CaseSettings`] |
//! | 조건 순서, 기준 조건(없으면 묶음마다 첫 조건), 픽셀 크기 허용 비율 | [`CompareSetup`] |
//! | 분석 종류(분석 1 결정 size / 분석 2 joint void + 결정 size) | [`ImageRecord::analysis`] |
//! | 촬영 날짜·시각, 장비 모델, 빔 종류·전압·전류, 스테이지 기울기(원문·잠정), 스캔 회전 | [`CaptureInfo`] |
//! | CASE와 판별 방식(자동/사용자), 장비 보정 여부(미확인 포함), 세로 보정 배율 | [`ImageRecord::case`], [`ImageRecord::case_source`], [`TiltCorrection`] |
//! | 픽셀 크기와 출처(장비 정보 원문 또는 사용자 입력) | [`ImageRecord::pixel_w_nm`], [`PixelSource`] |
//! | 16비트를 8비트로 바꿈, 여러 쪽 TIFF의 첫 쪽만 분석, 데이터 바 잘라 냄, 내용이 같은 파일 | [`SourceInfo`] |
//! | 확인 기록(ROI 확인·접합선 확인 등)과 손으로 고친 것 | [`ImageRecord::review_note`] |
//! | 분석 영역의 출처(Cu 자동 ROI·ROI 수동 수정)와 자동·고친 윤곽, 접합선 자동/확인/수동 | [`ImageRecord::region_source`], [`ImageRecord::outline_auto`], [`ImageRecord::bond_line`] |
//! | 뺀 이미지와 사유(사용자가 뺌, 구조물이 여러 개라 제외, 이온빔 영상이 아니라 제외) | [`Exclusion`] |
//! | 부위별 평균 절편·ECD·grain 수·절편 수·구간 길이, 절편 길이 목록, grain별 ECD | [`PartRecord`] |
//! | 접합면 지표 재료(BIF·GPD), 쓴 최소 다리 폭, void 수, IVL 재료, void 목록 | [`BondRecord`], [`VoidRecord`] |
//! | grain 지도 그림(회색 영상 + 경계) | [`Figure`] |
//!
//! 고정 설명문(경계 찾는 순서의 출처 Kumar 외 2026, 쌍정 경계를 grain 경계로 센다는 ASTM과의 차이, ASTM 번호,
//! 최소 면적 기준, BIF·GPD는 정확도를 확인하지 않은 값, 신뢰구간 반폭은 추정 정밀도 등)은 보고서가 스스로 넣는다.

use pg_compare::{BondLineSource, Case, Position};
use pg_pipeline::Settings;

/// 보고서 자료 전체.
#[derive(Debug, Clone, PartialEq)]
pub struct ReportInput {
    /// 보고서 머리(제목, 만든 시각, 프로그램 버전).
    pub header: ReportHeader,
    /// 분석을 마치고 보고서 자료를 만든 시각(기록용 표시). 비어 있으면 분석 전이므로 보고서를 만들지 않는다.
    pub confirmed_at: String,
    /// 비교 설정(조건 순서, 기준 조건, 픽셀 크기 허용 비율).
    pub compare: CompareSetup,
    /// CASE별 분석 설정(이미지가 있는 CASE마다 하나).
    pub case_settings: Vec<CaseSettings>,
    /// 올린 이미지 전부(뺀 이미지와 분석하지 않은 이미지 포함).
    pub images: Vec<ImageRecord>,
}

/// 보고서 머리.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct ReportHeader {
    /// 제목(자동으로 정한 이름 또는 사용자 입력). 비어 있으면 "Cu pad grain size 보고서".
    pub title: String,
    /// 작성자(비어 있으면 적지 않는다).
    pub author: String,
    /// 메모(비어 있으면 적지 않는다, 줄바꿈 살림).
    pub memo: String,
    /// 보고서를 만든 시각(기록용 표시, 호출자가 준다).
    pub created_at: String,
    /// 프로그램 이름과 버전(예: "cu-pad-grain 0.3.0").
    pub program_version: String,
}

/// 비교 설정.
#[derive(Debug, Clone, PartialEq)]
pub struct CompareSetup {
    /// 조건을 보일 순서(화면의 조건 순서). 없는 조건은 뒤에 이름순.
    pub condition_order: Vec<String>,
    /// 전체 기준 조건. 없으면 묶음마다 첫 조건을 기준으로 쓴다.
    pub reference: Option<String>,
    /// 묶음별 기준 조건.
    pub group_references: Vec<(Case, Position, String)>,
    /// 접합면 지표(CASE별)의 기준 조건.
    pub bond_references: Vec<(Case, String)>,
    /// 픽셀 크기 허용 비율(기본 0.05).
    pub pixel_tolerance: f64,
}

impl Default for CompareSetup {
    fn default() -> Self {
        CompareSetup {
            condition_order: Vec::new(),
            reference: None,
            group_references: Vec::new(),
            bond_references: Vec::new(),
            pixel_tolerance: 0.05,
        }
    }
}

/// CASE 하나의 분석 설정.
#[derive(Debug, Clone, PartialEq)]
pub struct CaseSettings {
    /// CASE.
    pub case: Case,
    /// 이번 분석에 쓴 설정('고급' 포함 전부).
    pub settings: Settings,
    /// 설정 이름표(예: "기본 설정"). 비어 있으면 지문 앞 8글자를 쓴다.
    pub version_label: String,
}

/// 분석 종류(화면과 같은 이름).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Default)]
pub enum AnalysisKind {
    /// 분석 1: 결정 size(영역 전체를 한 번에 잰다).
    #[default]
    Grain,
    /// 분석 2: joint void + 결정 size(접합선 위아래를 나눠 재고 BIF·GPD·void 수를 낸다).
    Joint,
}

impl AnalysisKind {
    /// 영문 코드(JSON의 `analysis`).
    pub fn code(self) -> &'static str {
        match self {
            AnalysisKind::Grain => "grain",
            AnalysisKind::Joint => "joint",
        }
    }

    /// 화면 이름.
    pub fn label(self) -> &'static str {
        match self {
            AnalysisKind::Grain => "결정 size",
            AnalysisKind::Joint => "joint void + 결정 size",
        }
    }

    /// 번호를 붙인 이름("분석 1 결정 size").
    pub fn numbered(self) -> &'static str {
        match self {
            AnalysisKind::Grain => "분석 1 결정 size",
            AnalysisKind::Joint => "분석 2 joint void + 결정 size",
        }
    }

    /// 부위로 정해지는 분석 종류(단독 = 분석 1, 위·아래 = 분석 2).
    pub fn of_position(p: Position) -> AnalysisKind {
        match p {
            Position::Single => AnalysisKind::Grain,
            Position::Upper | Position::Lower => AnalysisKind::Joint,
        }
    }

    /// 영문 코드의 역.
    pub fn from_code(code: &str) -> Option<AnalysisKind> {
        [AnalysisKind::Grain, AnalysisKind::Joint]
            .into_iter()
            .find(|a| a.code() == code)
    }
}

/// 시편 이름(화면과 같은 이름): CASE 1 = 접합 pad, CASE 2 = FIB 구조물.
pub fn specimen_label(c: Case) -> &'static str {
    match c {
        Case::One => "CASE 1 접합 pad",
        Case::Two => "CASE 2 FIB 구조물",
    }
}

/// 부위 이름(화면과 같은 이름): 분석 1은 "전체", 분석 2는 "위 pad"·"아래 pad".
pub fn part_label(p: Position) -> &'static str {
    match p {
        Position::Single => "전체",
        Position::Upper => "위 pad",
        Position::Lower => "아래 pad",
    }
}

/// CASE를 정한 방법.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum CaseSource {
    /// 장비 정보(빔 종류, 스테이지 기울기)로 자동 판별.
    #[default]
    Auto,
    /// 사용자가 골랐다.
    User,
}

/// 장비가 저장할 때 적용한 기울기 보정.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub enum TiltCorrection {
    /// 장비 정보에 보정이 꺼져 있다고 기록됨.
    #[default]
    NotApplied,
    /// 장비 정보에 보정 각도와 함께 켜져 있다고 기록됨.
    Applied {
        /// 보정 각도(도).
        angle_deg: f64,
    },
    /// 장비 정보에 기록이 없고 사용자가 "장비가 이미 보정함"이라고 답했다(각도는 모른다).
    AppliedByUser,
    /// 기록이 없거나 사용자가 "모름"을 골랐다. 보정되지 않은 것으로 보고 '장비 보정 여부 미확인'으로 적는다.
    Unknown,
}

/// 픽셀 크기의 출처.
#[derive(Debug, Clone, PartialEq, Default)]
pub enum PixelSource {
    /// TIFF 장비 정보(PixelWidth/PixelHeight 등).
    #[default]
    Metadata,
    /// 사용자가 nm/px로 직접 입력.
    User {
        /// 입력 출처(사용자가 적은 설명, 예: "스케일 바를 보고 계산").
        note: String,
    },
}

/// pad 유형(부위 검사용). 분석 1은 단독, 분석 2는 접합 쌍이다.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum PadKind {
    /// 영역 전체를 한 번에 잰다.
    #[default]
    Single,
    /// 위아래가 접합된 pad 한 쌍.
    Pair,
}

/// 분석에 쓴 영역의 출처.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum RegionSource {
    /// 자동으로 찾은 pad 윤곽(예전 자료).
    #[default]
    PadAuto,
    /// 손으로 고친 pad 윤곽(예전 자료).
    PadEdited,
    /// Cu 자동 ROI.
    CuRoiAuto,
    /// 손으로 고친 ROI.
    CuRoiEdited,
    /// 영상 전체.
    FullImage,
}

impl RegionSource {
    /// 영문 코드(JSON의 `region_source`).
    pub fn code(self) -> &'static str {
        match self {
            RegionSource::PadAuto => "pad_auto",
            RegionSource::PadEdited => "pad_edited",
            RegionSource::CuRoiAuto => "cu_roi_auto",
            RegionSource::CuRoiEdited => "cu_roi_edited",
            RegionSource::FullImage => "full_image",
        }
    }

    /// 보고서에 적는 이름.
    pub fn label(self) -> &'static str {
        match self {
            RegionSource::PadAuto => "pad 자동",
            RegionSource::PadEdited => "pad 수동 수정",
            RegionSource::CuRoiAuto => "Cu 자동 ROI",
            RegionSource::CuRoiEdited => "ROI 수동 수정",
            RegionSource::FullImage => "영상 전체",
        }
    }

    /// 영문 코드의 역.
    pub fn from_code(code: &str) -> Option<RegionSource> {
        [
            RegionSource::PadAuto,
            RegionSource::PadEdited,
            RegionSource::CuRoiAuto,
            RegionSource::CuRoiEdited,
            RegionSource::FullImage,
        ]
        .into_iter()
        .find(|r| r.code() == code)
    }

    /// 손으로 고친 영역인지.
    pub fn is_edited(self) -> bool {
        matches!(self, RegionSource::PadEdited | RegionSource::CuRoiEdited)
    }
}

/// 촬영 정보(TIFF 장비 정보에서 읽은 값). 모르는 값은 `None`.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct CaptureInfo {
    /// 촬영 날짜와 시각(장비 기록 그대로의 표시).
    pub acquired_at: Option<String>,
    /// 장비 모델.
    pub instrument: Option<String>,
    /// 빔 종류 표시(예: "이온빔", "전자빔").
    pub beam: Option<String>,
    /// 빔 전압(V).
    pub voltage_v: Option<f64>,
    /// 빔 전류(A).
    pub current_a: Option<f64>,
    /// 스테이지 기울기(도). 각도 단위는 실제 TIFF로 확인되기 전까지 잠정.
    pub stage_tilt_deg: Option<f64>,
    /// 스테이지 기울기의 장비 정보 원문과 단위 해석(예: "원문 StageT=0.9076 ([Stage]), 라디안으로 읽음 — 잠정").
    pub stage_tilt_raw: Option<String>,
    /// 스캔 회전(도).
    pub scan_rotation_deg: Option<f64>,
}

/// 원본 파일(TIFF·PNG·JPEG) 자체에 관한 정보.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct SourceInfo {
    /// 원본 형식: `"TIFF"`·`"PNG"`·`"JPEG"`. 비어 있으면 TIFF로 본다.
    pub format: String,
    /// 원본 가로(화소).
    pub width: u32,
    /// 원본 세로(화소).
    pub height: u32,
    /// 원본 비트 깊이(8 또는 16).
    pub bits: u16,
    /// 16비트를 백분위 창으로 8비트로 바꿨으면 그 창(아래 %, 위 %).
    pub converted_window: Option<(f64, f64)>,
    /// TIFF의 쪽 수(축소판 제외). 2 이상이면 '첫 쪽만 분석'으로 적는다.
    pub pages: u32,
    /// 잘라 낸 데이터 바 높이(화소). 0이면 자르지 않았다.
    pub databar_px: u32,
    /// 내용까지 같은 다른 파일이 있으면 그 파일 표시 이름.
    pub duplicate_of: Option<String>,
}

impl SourceInfo {
    /// 보고서에 적을 원본 형식. PNG·JPEG는 장비 정보가 없다는 표시를 붙인다.
    pub fn format_label(&self) -> String {
        match self.format.as_str() {
            "" | "TIFF" => "TIFF".to_string(),
            f @ ("PNG" | "JPEG") => format!("{f} (장비 정보 없음)"),
            f => f.to_string(),
        }
    }
}

/// 제외 종류.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ExclusionKind {
    /// 사용자가 뺐다.
    #[default]
    User,
    /// 프로그램이 분석하지 않았다(구조물이 여러 개, 이온빔 영상이 아님 등).
    Unsupported,
}

impl ExclusionKind {
    /// 보고서에 적는 이름.
    pub fn label(self) -> &'static str {
        match self {
            ExclusionKind::User => "사용자가 뺌",
            ExclusionKind::Unsupported => "분석하지 않음",
        }
    }
}

/// 비교에서 뺀 기록.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Exclusion {
    /// 종류.
    pub kind: ExclusionKind,
    /// 사유 코드(영문, 예: "by_user", "multiple_structures", "device_mismatch").
    pub reason_code: String,
    /// 사유 표시(예: "사용자가 뺌", "구조물이 여러 개라 제외", "이온빔 영상이 아니라 제외").
    pub reason: String,
    /// 덧붙인 설명.
    pub note: String,
    /// 뺀 시각(기록용 표시).
    pub at: String,
}

impl Exclusion {
    /// 보고서에 적는 사유(비어 있으면 코드, 그것도 없으면 종류 이름).
    pub fn reason_text(&self) -> &str {
        if !self.reason.trim().is_empty() {
            &self.reason
        } else if !self.reason_code.trim().is_empty() {
            &self.reason_code
        } else {
            self.kind.label()
        }
    }
}

/// 측정 부위 하나(전체, 위 pad, 아래 pad)의 값.
#[derive(Debug, Clone, PartialEq)]
pub struct PartRecord {
    /// 부위.
    pub position: Position,
    /// 합친 평균 절편 길이(nm). 미산출이면 `None`.
    pub combined_nm: Option<f64>,
    /// 가로 평균 절편 길이(nm).
    pub horizontal_nm: Option<f64>,
    /// 세로 평균 절편 길이(nm, CASE 2는 세로 보정 뒤).
    pub vertical_nm: Option<f64>,
    /// 가로 가중 절편 수(½ 절편 포함).
    pub h_intercepts: f64,
    /// 세로 가중 절편 수.
    pub v_intercepts: f64,
    /// 가로 시험선의 Cu 구간 길이 합(nm).
    pub h_length_nm: f64,
    /// 세로 시험선의 Cu 구간 길이 합(nm).
    pub v_length_nm: f64,
    /// 평균 ECD(nm, 잘리지 않은 grain만).
    pub mean_ecd_nm: Option<f64>,
    /// 사진·부위별 면적 가중 평균 ECD(nm, 잘린 결정립 제외).
    pub area_weighted_ecd_nm: Option<f64>,
    /// 평균 ECD에 들어간 grain 수(잘리지 않은 grain).
    pub grain_count: u64,
    /// grain별 기록(잘린 grain 포함). Excel의 'grain별 ECD' 시트와 ECD 분포 그래프에 쓴다.
    pub grains: Vec<GrainRecord>,
    /// 절편 길이 목록. Excel의 '절편 길이' 시트에 쓴다.
    pub intercepts: Vec<InterceptRecord>,
}

impl PartRecord {
    /// 값이 비어 있는 부위 기록.
    pub fn new(position: Position) -> Self {
        PartRecord {
            position,
            combined_nm: None,
            horizontal_nm: None,
            vertical_nm: None,
            h_intercepts: 0.0,
            v_intercepts: 0.0,
            h_length_nm: 0.0,
            v_length_nm: 0.0,
            mean_ecd_nm: None,
            area_weighted_ecd_nm: None,
            grain_count: 0,
            grains: Vec::new(),
            intercepts: Vec::new(),
        }
    }
}

/// grain 하나.
#[derive(Debug, Clone, PartialEq)]
pub struct GrainRecord {
    /// grain 번호.
    pub label: u32,
    /// 넓이(nm²).
    pub area_nm2: f64,
    /// ECD(nm).
    pub ecd_nm: f64,
    /// 영상 테두리나 분석 영역 선에 잘렸는지. 잘린 grain은 ECD 분포와 평균에서 빠진다.
    pub cut: bool,
}

/// 시험선 방향.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Direction {
    /// 가로 시험선.
    #[default]
    Horizontal,
    /// 세로 시험선.
    Vertical,
}

impl Direction {
    /// JSON 코드.
    pub fn code(self) -> &'static str {
        match self {
            Direction::Horizontal => "h",
            Direction::Vertical => "v",
        }
    }

    /// 표시 이름.
    pub fn label(self) -> &'static str {
        match self {
            Direction::Horizontal => "가로",
            Direction::Vertical => "세로",
        }
    }
}

/// 절편 하나.
#[derive(Debug, Clone, PartialEq)]
pub struct InterceptRecord {
    /// 방향.
    pub direction: Direction,
    /// 시험선 번호(방향 안에서 0부터).
    pub line: u32,
    /// 길이(nm).
    pub length_nm: f64,
    /// 무게(온전한 절편 1, 테두리·분석 영역 선에서 잘린 ½ 절편 0.5).
    pub weight: f64,
}

/// 접합 쌍의 접합면 지표 재료(접합선으로 자르기 전 grain 지도에서 잰 값)와 void 수.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct BondRecord {
    /// 다리(최소 폭 이상) 길이 합(nm).
    pub bridge_length_nm: f64,
    /// 겹침 길이(nm).
    pub overlap_length_nm: f64,
    /// 걸친 grain 깊이 합(nm).
    pub depth_sum_nm: f64,
    /// 걸친 grain 수.
    pub depth_count: u64,
    /// 위 pad ECD 합(nm).
    pub upper_ecd_sum_nm: f64,
    /// 위 pad grain 수.
    pub upper_ecd_count: u64,
    /// 아래 pad ECD 합(nm).
    pub lower_ecd_sum_nm: f64,
    /// 아래 pad grain 수.
    pub lower_ecd_count: u64,
    /// 실제로 쓴 최소 다리 폭(nm).
    pub min_bridge_nm: f64,
    /// 계면 void 수: 확정 void 가운데 접합선과의 틈이 자기 두께 이하인 것(IVL에 드는 것). 찾지 않았으면 `None`.
    pub void_count: Option<u64>,
    /// 주변 pore 수: void 검출 띠 안의 확정 void 가운데 계면 void가 아닌 것. 찾지 않았거나 이전 자료면 `None`.
    pub pore_count: Option<u64>,
    /// void 검토 범위: 겹침 구간 열 가운데 접합선 바로 위아래 화소를 void 검출이 본 열의 비율(0~1).
    /// 1보다 작으면 IVL은 잠정이다. 모르면 `None`.
    pub void_coverage: Option<f64>,
    /// 확정 void가 놓인 접합선 길이(nm). IVL의 분자(분모는 `overlap_length_nm`). void를 보지 않았으면 `None`.
    pub void_length_nm: Option<f64>,
    /// 확정·의심 void가 놓인 접합선 길이(nm). 의심 포함 IVL의 분자.
    pub void_length_with_suspected_nm: Option<f64>,
    /// void 목록(접합선을 따라 왼쪽부터).
    pub voids: Vec<VoidRecord>,
}

impl BondRecord {
    fn ratio(&self, num: Option<f64>) -> Option<f64> {
        let n = num?;
        (self.overlap_length_nm > 0.0).then(|| n / self.overlap_length_nm)
    }

    /// IVL(0~1): 겹침 구간 가운데 확정 void가 놓인 접합선 길이의 비율. 없으면 `None`.
    pub fn ivl(&self) -> Option<f64> {
        self.ratio(self.void_length_nm)
    }

    /// 의심 void까지 넣은 IVL(0~1).
    pub fn ivl_with_suspected(&self) -> Option<f64> {
        self.ratio(self.void_length_with_suspected_nm)
    }

    /// IVL이 잠정인지: void를 보지 못한 열이 있거나(검토 범위 < 1) 검토 범위를 모른다.
    pub fn ivl_provisional(&self) -> bool {
        self.void_coverage.is_none_or(|c| c < 1.0)
    }
}

/// void 등급.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum VoidKind {
    /// 확정 void. IVL·void 수에 든다.
    #[default]
    Confirmed,
    /// 의심 void. 의심 포함 IVL에만 든다.
    Suspected,
}

impl VoidKind {
    /// JSON 코드.
    pub fn code(self) -> &'static str {
        match self {
            VoidKind::Confirmed => "confirmed",
            VoidKind::Suspected => "suspected",
        }
    }

    /// 코드에서 읽는다.
    pub fn from_code(code: &str) -> Option<VoidKind> {
        match code {
            "confirmed" => Some(VoidKind::Confirmed),
            "suspected" => Some(VoidKind::Suspected),
            _ => None,
        }
    }

    /// 보고서에 쓰는 이름.
    pub fn label(self) -> &'static str {
        match self {
            VoidKind::Confirmed => "확정",
            VoidKind::Suspected => "의심",
        }
    }
}

/// void 하나(접합선 기준으로 잰 크기).
#[derive(Debug, Clone, PartialEq, Default)]
pub struct VoidRecord {
    /// 등급.
    pub grade: VoidKind,
    /// 접합선을 따라 잰 위치(nm, 영상 왼쪽 끝에서).
    pub x_center_nm: f64,
    /// 접합선 방향 폭(nm).
    pub width_nm: f64,
    /// 접합선에 수직인 두께(nm).
    pub thickness_nm: f64,
    /// 넓이(nm²).
    pub area_nm2: f64,
    /// 계면 void인지(접합선과의 틈이 자기 두께 이하). 거짓이면 주변 pore다. 이전 자료면 `None`.
    pub interface: Option<bool>,
}

/// grain 지도 그림 재료. 좌표계는 [`ImageRecord::analysis_width`]×[`ImageRecord::analysis_height`]의
/// 분석 영상(데이터 바를 잘라 낸 뒤)이다. 그림 크기가 그보다 작으면 윤곽 좌표를 비율대로 줄여 그린다.
#[derive(Debug, Clone, PartialEq)]
pub struct Figure {
    /// 가로(화소).
    pub width: u32,
    /// 세로(화소).
    pub height: u32,
    /// 회색 영상(화소마다 1바이트, 길이 = 가로×세로).
    pub gray: Vec<u8>,
    /// grain 경계 마스크(0 = 경계 아님, 그 밖 = 경계, 길이 = 가로×세로). 비어 있으면 경계 없이 그린다.
    pub boundary: Vec<u8>,
}

/// 이미지 한 장(die 하나)의 기록.
#[derive(Debug, Clone, PartialEq)]
pub struct ImageRecord {
    /// 이미지 id(업로드 안에서 겹치지 않는 이름).
    pub id: String,
    /// 파일 이름.
    pub file_name: String,
    /// 올린 폴더 경로(없으면 빈 글자).
    pub folder: String,
    /// 공정 조건 이름.
    pub condition: String,
    /// CASE. 분석하지 않았거나 정하지 못했으면 `None`일 수 있다.
    pub case: Option<Case>,
    /// CASE를 정한 방법.
    pub case_source: CaseSource,
    /// 분석 종류.
    pub analysis: AnalysisKind,
    /// 장비의 기울기 보정 기록.
    pub tilt_correction: TiltCorrection,
    /// 장비 보정을 무엇으로 정했는지(장비 정보, 사용자 답, 기록 없음 등). 옛 자료에는 없다(빈 글자).
    pub tilt_source: String,
    /// 세로 보정의 근거 문장(장비 정보 원문, 장비 배율, 남은 배율). 옛 자료에는 없다(빈 글자).
    pub tilt_basis: String,
    /// 단면 관찰각(°). 구버전 입력의 미기록과 52°를 구별한다.
    pub view_angle_deg: Option<f64>,
    /// 정면, 공통 또는 사진별 지정.
    pub view_angle_source: String,
    /// 목표 세로 배율과 저장 영상에 이미 적용된 배율.
    pub vertical_target: Option<f64>,
    /// TIFF 기록 또는 사용자의 답으로 확인한 장비의 세로 배율.
    pub vertical_device: Option<f64>,
    /// 프로그램이 실제로 곱한 세로 배율(목표 ÷ 장비).
    pub vertical_scale: f64,
    /// 가로 픽셀 크기(nm/px).
    pub pixel_w_nm: f64,
    /// 세로 픽셀 크기(nm/px, 세로 보정 포함).
    pub pixel_h_nm: f64,
    /// 세로 보정 전의 바탕 픽셀 크기(nm/px, 가로·세로 같음). 옛 자료에는 없다.
    pub pixel_base_nm: Option<f64>,
    /// 장비 정보에 적힌 픽셀 가로(nm/px). 없으면 `None`.
    pub pixel_recorded_w_nm: Option<f64>,
    /// 장비 정보에 적힌 픽셀 세로(nm/px). 없으면 `None`.
    pub pixel_recorded_h_nm: Option<f64>,
    /// 픽셀 크기의 출처.
    pub pixel_source: PixelSource,
    /// 장비 정보에서 읽은 픽셀 크기의 원문과 단위 해석(예: "원문 PixelWidth=8e-09 ([Scan]), 미터로 읽음 — 잠정").
    pub pixel_note: String,
    /// 촬영 정보.
    pub capture: CaptureInfo,
    /// 원본 파일 정보.
    pub source: SourceInfo,
    /// 분석 영상 가로(화소, 데이터 바를 잘라 낸 뒤).
    pub analysis_width: u32,
    /// 분석 영상 세로(화소).
    pub analysis_height: u32,
    /// pad 유형(분석 1 = 단독, 분석 2 = 접합 쌍).
    pub pad_kind: PadKind,
    /// 확인 기록(예: "ROI 확인: 맞음으로 확인 · ROI 수동 수정").
    pub review_note: String,
    /// 분석 영역을 손으로 고쳤다.
    pub pad_edited: bool,
    /// 분석 영역의 출처.
    pub region_source: RegionSource,
    /// 자동으로 찾은 윤곽(분석 영상 화소 좌표의 다각형).
    pub outline_auto: Vec<[f64; 2]>,
    /// 분석에 쓴 윤곽. 고치지 않았으면 비워 두거나 자동 윤곽과 같게 둔다.
    pub outline_used: Vec<[f64; 2]>,
    /// 사용자가 고른 'Cu 내부를 자른 변'(분석에 쓴 윤곽의 변 번호, 변 `i`는 점 `i`에서 다음 점으로).
    pub cut_edges: Vec<usize>,
    /// 접합선을 정한 방법(분석 2만).
    pub bond_line: Option<BondLineSource>,
    /// 자동 접합선 후보가 있지만 아무도 확인하지 않았는지. 참이면 `bond_line`은 `None`.
    pub bond_line_candidate: bool,
    /// 자동 접합선 후보(두 끝점). 없으면 `None`.
    pub bond_line_auto: Option<[[f64; 2]; 2]>,
    /// 분석에 쓴 접합선(두 끝점).
    pub bond_line_used: Option<[[f64; 2]; 2]>,
    /// 비교에서 뺀 기록.
    pub exclusion: Option<Exclusion>,
    /// 부위별 값(분석 1은 '전체' 하나, 분석 2는 위·아래 둘). 분석하지 않은 이미지는 비어 있다.
    pub parts: Vec<PartRecord>,
    /// 접합면 지표 재료와 void 수(분석 2만).
    pub bond: Option<BondRecord>,
    /// grain 지도 그림 재료.
    pub figure: Option<Figure>,
}

impl ImageRecord {
    /// 필수 값만 채운 기록(나머지는 기본값).
    pub fn new(
        id: impl Into<String>,
        file_name: impl Into<String>,
        condition: impl Into<String>,
    ) -> Self {
        ImageRecord {
            id: id.into(),
            file_name: file_name.into(),
            folder: String::new(),
            condition: condition.into(),
            case: None,
            case_source: CaseSource::Auto,
            analysis: AnalysisKind::Grain,
            tilt_correction: TiltCorrection::NotApplied,
            tilt_source: String::new(),
            tilt_basis: String::new(),
            view_angle_deg: None,
            view_angle_source: String::new(),
            vertical_target: None,
            vertical_device: None,
            vertical_scale: 1.0,
            pixel_w_nm: 1.0,
            pixel_h_nm: 1.0,
            pixel_base_nm: None,
            pixel_recorded_w_nm: None,
            pixel_recorded_h_nm: None,
            pixel_source: PixelSource::Metadata,
            pixel_note: String::new(),
            capture: CaptureInfo::default(),
            source: SourceInfo::default(),
            analysis_width: 0,
            analysis_height: 0,
            pad_kind: PadKind::Single,
            review_note: String::new(),
            pad_edited: false,
            region_source: RegionSource::CuRoiAuto,
            outline_auto: Vec::new(),
            outline_used: Vec::new(),
            cut_edges: Vec::new(),
            bond_line: None,
            bond_line_candidate: false,
            bond_line_auto: None,
            bond_line_used: None,
            exclusion: None,
            parts: Vec::new(),
            bond: None,
            figure: None,
        }
    }

    /// 접합선을 정한 방법과 검토 상태(확인하지 않은 후보 포함). 기록이 없거나 선이 없으면 `None`.
    pub fn line_source(&self) -> Option<BondLineSource> {
        match self.bond_line {
            Some(b) => Some(b),
            None if self.bond_line_candidate => Some(BondLineSource::Candidate),
            None => None,
        }
    }

    /// 접합선 칸에 적는 글(HTML·Excel이 함께 쓴다).
    pub fn line_label(&self) -> &'static str {
        if self.is_unanalyzed() || self.analysis != AnalysisKind::Joint {
            return "-";
        }
        match self.line_source() {
            Some(s) => s.label(),
            // 접합면 지표가 있는데 출처가 없으면 옛 자료다.
            None if self.bond.is_some() => "출처 기록 없음",
            None if self.parts.is_empty() => "-",
            None => "접합선 없음",
        }
    }

    /// 분석에 쓴 윤곽(고치지 않아 비어 있으면 자동 윤곽).
    pub fn outline(&self) -> &[[f64; 2]] {
        if self.outline_used.is_empty() {
            &self.outline_auto
        } else {
            &self.outline_used
        }
    }

    /// 보고서에 적는 분석 영역의 출처. `pad_edited`가 참인데 출처가 자동이면 고친 것으로 본다.
    pub fn region(&self) -> RegionSource {
        match (self.region_source, self.pad_edited) {
            (RegionSource::PadAuto, true) => RegionSource::PadEdited,
            (RegionSource::CuRoiAuto, true) => RegionSource::CuRoiEdited,
            (r, _) => r,
        }
    }

    /// 분석에 들어가지 않은 이미지인지(CASE가 없거나 제외 종류가 Unsupported).
    pub fn is_unanalyzed(&self) -> bool {
        self.case.is_none()
            || self
                .exclusion
                .as_ref()
                .is_some_and(|e| e.kind == ExclusionKind::Unsupported)
    }

    /// 비교 계산에 들어가는지.
    pub fn is_included(&self) -> bool {
        !self.is_unanalyzed() && self.exclusion.is_none()
    }

    /// 표에 쓰는 이름(폴더가 있으면 "폴더/파일").
    pub fn display_name(&self) -> String {
        if self.folder.is_empty() {
            self.file_name.clone()
        } else {
            format!(
                "{}/{}",
                self.folder.trim_end_matches(['/', '\\']),
                self.file_name
            )
        }
    }
}
