//! 이 이미지를 어떻게 다룰지의 판단: CASE, 세로 보정, 축척, 스캔 회전, CD, 사용자에게 물을 항목.
//!
//! CASE 추정의 근거(빔 종류, 스테이지 기울기와 그 단위 해석)는 `pg_tiff::fei::estimate_case`가 정한 것을
//! 그대로 쓴다. 확인 exe와 본 프로그램이 같은 판단을 쓰게 하려는 것이다. 여기서 더하는 것은 허용 오차를
//! 설정([`Rules::tilt_tolerance_deg`])으로 바꿀 수 있게 한 것과, 사용자가 정한 값(덮어쓰기)과 세로 보정·축척·CD다.
//!
//! **세로 보정은 이 모듈의 [`decide`] 한 곳에서만 계산한다.** 결과의 `px_h_nm`에 이미 들어 있으므로
//! 다른 단계는 세로 배율을 다시 곱하지 않는다.

use pg_base::text::format_sig;
use pg_tiff::fei::{
    AngleReading, BeamKind, CASE_TILT_TOLERANCE_DEG, CASE1_STAGE_TILT_DEG, CASE2_STAGE_TILT_DEG,
    CaseGuess, Fact, MetaBlock, Source, parse_number_prefix,
};

use crate::load::InputMeta;
use crate::meta::{ini_block_order, pick_by_section, source_of};

/// CASE 2 기본 단면 관찰각(°). 스테이지 기울기와 구분한다.
pub const CASE2_VIEW_DEG: f64 = 52.0;

/// 단면과 빔 사이 관찰각으로부터 목표 세로 배율을 구한다. 정면은 90°다.
pub fn fib_vertical_factor(degrees: f64) -> Option<f64> {
    if !(degrees > 0.0 && degrees <= 90.0) {
        return None;
    }
    let factor = 1.0 / degrees.to_radians().sin();
    (factor * PIXEL_NM_RANGE.1).is_finite().then_some(factor)
}
/// 화소 크기로 받아들이는 범위(nm/px). 밖이면 단위가 잘못됐을 가능성이 크다.
pub const PIXEL_NM_RANGE: (f64, f64) = (0.001, 1.0e6);
/// 장비 기울기 보정 각도의 |cos|가 이보다 작으면(약 87° 이상) 배율을 믿을 수 없어 쓰지 않는다.
const MIN_ABS_COS: f64 = 0.05;

/// CASE 2의 기본 목표 세로 배율 1/sin 52°(약 1.269).
pub fn case2_vertical_factor() -> f64 {
    1.0 / CASE2_VIEW_DEG.to_radians().sin()
}

/// 측정 CASE.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Case {
    /// CASE 1(정면 90° 관찰): 이온빔, 스테이지 기울기 52°. 길이를 그대로 쓴다.
    Case1,
    /// CASE 2(FIB 단면). 이온빔, 스테이지 기울기 0°. 세로만 관찰각에 맞춘다.
    Case2,
}

impl Case {
    /// 기계가 읽는 이름("case1", "case2").
    pub fn id(self) -> &'static str {
        match self {
            Case::Case1 => "case1",
            Case::Case2 => "case2",
        }
    }

    /// 화면에 보일 이름.
    pub fn label(self) -> &'static str {
        match self {
            Case::Case1 => "CASE 1(정면 90° 관찰)",
            Case::Case2 => "CASE 2(FIB 단면)",
        }
    }

    /// [`Case::id`]의 역.
    pub fn from_id(id: &str) -> Option<Case> {
        match id {
            "case1" => Some(Case::Case1),
            "case2" => Some(Case::Case2),
            _ => None,
        }
    }

    /// 별도 설정이 없는 기본 목표 세로 배율. 실제 배율은 VerticalCorrection에 기록한다.
    pub fn target_vertical_factor(self) -> f64 {
        match self {
            Case::Case1 => 1.0,
            Case::Case2 => case2_vertical_factor(),
        }
    }
}

/// "장비가 저장할 때 높이를 보정했는가"에 대한 사용자의 답.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DeviceAnswer {
    /// 예: 장비가 이미 높이를 맞게(1/sin 52°) 보정해 저장했다.
    Yes,
    /// 아니오: 보정하지 않고 저장했다.
    No,
    /// 모름: 보정되지 않은 것으로 보고 '장비 보정 여부 미확인'으로 적는다.
    Unknown,
}

impl DeviceAnswer {
    /// 기계가 읽는 이름.
    pub fn id(self) -> &'static str {
        match self {
            DeviceAnswer::Yes => "yes",
            DeviceAnswer::No => "no",
            DeviceAnswer::Unknown => "unknown",
        }
    }

    /// [`DeviceAnswer::id`]의 역.
    pub fn from_id(id: &str) -> Option<DeviceAnswer> {
        match id {
            "yes" => Some(DeviceAnswer::Yes),
            "no" => Some(DeviceAnswer::No),
            "unknown" => Some(DeviceAnswer::Unknown),
            _ => None,
        }
    }
}

/// CD 값의 단위.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CdUnit {
    /// 미터.
    Meter,
    /// 마이크로미터.
    Micrometer,
    /// 나노미터.
    Nanometer,
    /// 값 뒤의 단위 글자(nm, um, µm, m)로 정하고, 없으면 크기로 짐작한다(잠정, "단위 짐작" 표시).
    Auto,
}

impl CdUnit {
    /// 기계가 읽는 이름.
    pub fn id(self) -> &'static str {
        match self {
            CdUnit::Meter => "m",
            CdUnit::Micrometer => "um",
            CdUnit::Nanometer => "nm",
            CdUnit::Auto => "auto",
        }
    }

    /// [`CdUnit::id`]의 역.
    pub fn from_id(id: &str) -> Option<CdUnit> {
        match id {
            "m" => Some(CdUnit::Meter),
            "um" => Some(CdUnit::Micrometer),
            "nm" => Some(CdUnit::Nanometer),
            "auto" => Some(CdUnit::Auto),
            _ => None,
        }
    }

    /// nm로 바꾸는 배수. `Auto`는 `None`.
    fn to_nm(self) -> Option<f64> {
        match self {
            CdUnit::Meter => Some(1e9),
            CdUnit::Micrometer => Some(1e3),
            CdUnit::Nanometer => Some(1.0),
            CdUnit::Auto => None,
        }
    }
}

/// 장비 정보에서 CD를 읽는 규칙 하나. 실제 TIFF로 확인되기 전이라 설정으로 둔다.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CdSource {
    /// 구역 이름(대소문자 무시). `None`이면 어느 구역이든.
    pub section: Option<String>,
    /// 키 이름(대소문자 무시).
    pub key: String,
    /// 값 안에서 숫자 앞에 오는 표시(대소문자 무시). 예: `UserText=... CD=512.3nm`이면 "CD=".
    /// `None`이면 값의 맨 앞에서 숫자를 읽는다.
    pub marker: Option<String>,
    /// 값의 단위.
    pub unit: CdUnit,
}

/// 판단 규칙(설정). 화면에서 바꾸고 JSON으로 저장한다.
#[derive(Debug, Clone, PartialEq)]
pub struct Rules {
    /// CASE 2에서 사진별 지정이 없을 때 적용할 단면 관찰각(°).
    pub fib_angle_deg: f64,
    /// CASE 판정의 스테이지 기울기 허용 오차(°). 기본 2.0(잠정). 0 이상 26 미만.
    pub tilt_tolerance_deg: f64,
    /// 스캔 회전이 0°·180°에서 이만큼(°) 넘게 벗어나면 경고한다. 기본 2.0. 0 이상 45 이하.
    pub scan_rotation_tolerance_deg: f64,
    /// 화소 크기가 기준과 이 비율 이상 다르면 표시한다. 기본 0.05(5%). 0 초과 1 이하.
    pub pixel_size_ratio: f64,
    /// 장비 정보의 PixelWidth와 PixelHeight가 이 비율 넘게 다르면 경고한다. 기본 0.01(1%). 0 이상 1 미만.
    pub pixel_aspect_tolerance: f64,
    /// CD를 읽는 규칙. 앞에서부터 보고 처음 숫자를 얻은 규칙을 쓴다. 기본은 비어 있다
    /// (공개 자료에서 CD 항목을 찾지 못했다 — 실제 TIFF로 확인한 뒤 넣는다).
    pub cd_sources: Vec<CdSource>,
}

impl Default for Rules {
    fn default() -> Self {
        Rules {
            fib_angle_deg: CASE2_VIEW_DEG,
            tilt_tolerance_deg: CASE_TILT_TOLERANCE_DEG,
            scan_rotation_tolerance_deg: 2.0,
            pixel_size_ratio: 0.05,
            pixel_aspect_tolerance: 0.01,
            cd_sources: Vec::new(),
        }
    }
}

impl Rules {
    /// 범위를 벗어난 값을 기본값으로 바꾼 규칙과, 바꾼 항목마다의 경고 문장.
    pub fn sanitized(&self) -> (Rules, Vec<String>) {
        let default = Rules::default();
        let mut warnings = Vec::new();
        let mut pick = |name: &str, value: f64, ok: bool, fallback: f64| {
            if value.is_finite() && ok {
                value
            } else {
                warnings.push(format!(
                    "설정 '{name}' 값 {value}는 쓸 수 없어 기본값 {fallback}을 썼습니다."
                ));
                fallback
            }
        };
        let t = self.tilt_tolerance_deg;
        let r = self.scan_rotation_tolerance_deg;
        let p = self.pixel_size_ratio;
        let a = self.pixel_aspect_tolerance;
        let rules = Rules {
            fib_angle_deg: pick(
                "FIB 관찰각(°)",
                self.fib_angle_deg,
                fib_vertical_factor(self.fib_angle_deg).is_some(),
                default.fib_angle_deg,
            ),
            tilt_tolerance_deg: pick(
                "기울기 허용 오차(°)",
                t,
                (0.0..26.0).contains(&t),
                default.tilt_tolerance_deg,
            ),
            scan_rotation_tolerance_deg: pick(
                "스캔 회전 허용 오차(°)",
                r,
                (0.0..=45.0).contains(&r),
                default.scan_rotation_tolerance_deg,
            ),
            pixel_size_ratio: pick(
                "화소 크기 차이 비율",
                p,
                p > 0.0 && p <= 1.0,
                default.pixel_size_ratio,
            ),
            pixel_aspect_tolerance: pick(
                "가로·세로 화소 크기 차이 허용",
                a,
                (0.0..1.0).contains(&a),
                default.pixel_aspect_tolerance,
            ),
            cd_sources: self
                .cd_sources
                .iter()
                .filter(|s| !s.key.trim().is_empty())
                .cloned()
                .collect(),
        };
        if rules.cd_sources.len() != self.cd_sources.len() {
            warnings.push("키 이름이 빈 CD 규칙은 뺐습니다.".to_string());
        }
        (rules, warnings)
    }
}

/// 사용자가 이 이미지에 정한 값. 정하지 않은 항목은 `None`.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Overrides {
    /// 이 사진의 CASE 2 단면 관찰각(°). 지정하지 않으면 공통 각도를 사용한다.
    pub fib_angle_deg: Option<f64>,
    /// 사용자가 정한 CASE. 장비 정보로 제외가 확인된 이미지에는 쓰지 않는다.
    pub case: Option<Case>,
    /// "장비가 높이를 보정했는가"의 답. 장비 정보에 읽을 수 있는 보정 기록이 없을 때만 쓴다.
    pub device_corrected: Option<DeviceAnswer>,
    /// 사용자가 넣은 화소 크기(nm/px, 가로·세로 같은 정사각 화소). 있으면 장비 정보보다 먼저 쓴다.
    pub pixel_size_nm: Option<f64>,
}

/// CASE 판단 상태.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CaseStatus {
    /// 장비 정보로 자동 판별했다.
    Auto,
    /// 사용자가 정했다(자동 판별과 구분해 표시한다).
    Manual,
    /// 장비 정보로 두 CASE와 다르다고 확인돼 분석에서 뺀다(다시 찍어야 한다).
    Excluded,
    /// 판별에 필요한 값이 없어 사용자에게 물어야 한다("CASE 입력 필요").
    NeedsInput,
}

impl CaseStatus {
    /// 기계가 읽는 이름.
    pub fn id(self) -> &'static str {
        match self {
            CaseStatus::Auto => "auto",
            CaseStatus::Manual => "manual",
            CaseStatus::Excluded => "excluded",
            CaseStatus::NeedsInput => "needs_input",
        }
    }

    /// 화면에 보일 이름.
    pub fn label(self) -> &'static str {
        match self {
            CaseStatus::Auto => "자동 판별",
            CaseStatus::Manual => "사용자 지정",
            CaseStatus::Excluded => "제외",
            CaseStatus::NeedsInput => "CASE 입력 필요",
        }
    }

    /// [`CaseStatus::id`]의 역.
    pub fn from_id(id: &str) -> Option<CaseStatus> {
        [
            CaseStatus::Auto,
            CaseStatus::Manual,
            CaseStatus::Excluded,
            CaseStatus::NeedsInput,
        ]
        .into_iter()
        .find(|s| s.id() == id)
    }
}

/// CASE 판단.
#[derive(Debug, Clone, PartialEq)]
pub struct CaseDecision {
    /// 상태.
    pub status: CaseStatus,
    /// 쓸 CASE. 제외·입력 필요면 `None`.
    pub case: Option<Case>,
    /// 장비 정보만으로 본 판정([`Rules::tilt_tolerance_deg`] 적용).
    pub auto: CaseGuess,
    /// 빔 종류.
    pub beam: BeamKind,
    /// 스테이지 기울기 원문 값.
    pub tilt_raw: Option<String>,
    /// 스테이지 기울기(°, `pg_tiff`의 잠정 단위 해석).
    pub tilt_deg: Option<f64>,
    /// 스테이지 기울기의 출처.
    pub tilt_source: Option<Source>,
    /// 사용자가 정한 CASE를 받아들이지 않았는지(제외가 확인된 이미지).
    pub override_rejected: bool,
    /// 근거 문장들(한국어).
    pub reasons: Vec<String>,
    /// 한 문장 요약(화면의 상태 칸, 보고서의 사유 칸).
    pub summary: String,
}

/// 장비가 저장할 때 넣은 높이 보정의 상태.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DeviceCorrection {
    /// CASE가 정해지지 않아 판단하지 않았다.
    Undecided,
    /// 장비 정보: 기울기 보정 꺼짐.
    MetaOff,
    /// 장비 정보: 기울기 보정 켜짐과 각도(장비 배율 = 1/cos(각도)로 보는 잠정 규칙).
    MetaOn,
    /// 장비 정보에 이 영상의 보정 기록이 없다. 보정되지 않은 것으로 본다.
    NoRecord,
    /// 보정 기록이 있지만 읽을 수 없다(값·각도). 보정되지 않은 것으로 본다.
    Unreadable,
    /// 사용자 답: 장비가 보정했다(남은 배율 1).
    UserYes,
    /// 사용자 답: 보정하지 않았다.
    UserNo,
    /// 사용자 답: 모름. 보정되지 않은 것으로 보고 '장비 보정 여부 미확인'으로 적는다.
    UserUnknown,
}

impl DeviceCorrection {
    /// 기계가 읽는 이름.
    pub fn id(self) -> &'static str {
        match self {
            DeviceCorrection::Undecided => "undecided",
            DeviceCorrection::MetaOff => "meta_off",
            DeviceCorrection::MetaOn => "meta_on",
            DeviceCorrection::NoRecord => "no_record",
            DeviceCorrection::Unreadable => "unreadable",
            DeviceCorrection::UserYes => "user_yes",
            DeviceCorrection::UserNo => "user_no",
            DeviceCorrection::UserUnknown => "user_unknown",
        }
    }

    /// 화면에 보일 이름.
    pub fn label(self) -> &'static str {
        match self {
            DeviceCorrection::Undecided => "판단 안 함(CASE 미정)",
            DeviceCorrection::MetaOff => "장비 보정 꺼짐(장비 정보)",
            DeviceCorrection::MetaOn => "장비 보정 켜짐(장비 정보)",
            DeviceCorrection::NoRecord => "장비 보정 기록 없음",
            DeviceCorrection::Unreadable => "장비 보정 기록을 읽을 수 없음",
            DeviceCorrection::UserYes => "장비가 보정함(사용자 답)",
            DeviceCorrection::UserNo => "장비가 보정하지 않음(사용자 답)",
            DeviceCorrection::UserUnknown => "장비 보정 여부 미확인",
        }
    }

    /// [`DeviceCorrection::id`]의 역.
    pub fn from_id(id: &str) -> Option<DeviceCorrection> {
        [
            DeviceCorrection::Undecided,
            DeviceCorrection::MetaOff,
            DeviceCorrection::MetaOn,
            DeviceCorrection::NoRecord,
            DeviceCorrection::Unreadable,
            DeviceCorrection::UserYes,
            DeviceCorrection::UserNo,
            DeviceCorrection::UserUnknown,
        ]
        .into_iter()
        .find(|s| s.id() == id)
    }
}

/// 세로 보정.
#[derive(Debug, Clone, PartialEq)]
pub struct VerticalCorrection {
    /// 세로 배율 계산에 쓴 단면 관찰각(°). 스테이지나 장비 보정 각도와 다르다.
    pub view_angle_deg: Option<f64>,
    /// 최종 세로 배율(원래 찍힌 화소 기준). CASE 1은 1, CASE 2는 1/sin(관찰각).
    pub target: f64,
    /// 장비가 저장할 때 이미 넣은 배율(없으면 1).
    pub device_factor: f64,
    /// 남은 배율 = target ÷ device_factor. 세로 화소 크기에 한 번만 곱한다.
    pub factor: f64,
    /// 장비 보정 상태.
    pub device: DeviceCorrection,
    /// 장비 보정 각도(°). 보정 켜짐일 때만.
    pub device_angle_deg: Option<f64>,
    /// 장비 보정 기록(`TiltCorrectionIsOn`)의 출처.
    pub device_source: Option<Source>,
    /// '장비 보정 여부 미확인'(보정되지 않은 것으로 가정했다). 보고서에 그대로 적는다.
    pub unverified: bool,
    /// 잠정 규칙(장비 배율 = 1/cos(각도) 등)에 기댄 결과인지.
    pub provisional: bool,
    /// 근거 문장.
    pub basis: String,
}

/// 축척 상태.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ScaleStatus {
    /// 장비 정보의 화소 크기.
    FromMeta,
    /// 사용자가 넣은 값('수동 입력').
    Manual,
    /// 화소 크기를 알 수 없어 입력이 필요하다("화소 크기 입력 필요").
    NeedsInput,
}

impl ScaleStatus {
    /// 기계가 읽는 이름.
    pub fn id(self) -> &'static str {
        match self {
            ScaleStatus::FromMeta => "meta",
            ScaleStatus::Manual => "manual",
            ScaleStatus::NeedsInput => "needs_input",
        }
    }

    /// 화면에 보일 이름.
    pub fn label(self) -> &'static str {
        match self {
            ScaleStatus::FromMeta => "장비 정보",
            ScaleStatus::Manual => "수동 입력",
            ScaleStatus::NeedsInput => "화소 크기 입력 필요",
        }
    }

    /// [`ScaleStatus::id`]의 역.
    pub fn from_id(id: &str) -> Option<ScaleStatus> {
        [
            ScaleStatus::FromMeta,
            ScaleStatus::Manual,
            ScaleStatus::NeedsInput,
        ]
        .into_iter()
        .find(|s| s.id() == id)
    }
}

/// 축척.
///
/// 가로·세로 화소 크기가 다르게 기록된 경우의 규칙: 찍힌 화소는 정사각형으로 보고 장비 정보의
/// `PixelWidth`(없으면 `PixelHeight`)를 가로·세로 모두의 바탕 값으로 쓴다. `PixelHeight`가
/// [`Rules::pixel_aspect_tolerance`]보다 더 다르면 경고만 한다(장비가 세로 보정을 `PixelHeight`에 넣었을 수
/// 있어서, 그 값을 쓰면 세로 보정이 두 번 들어갈 수 있다). 세로 보정은 [`VerticalCorrection::factor`] 한 곳에서만 넣는다.
#[derive(Debug, Clone, PartialEq)]
pub struct Scale {
    /// 상태.
    pub status: ScaleStatus,
    /// 장비 정보의 화소 폭(nm/px). 없으면 `None`.
    pub recorded_w_nm: Option<f64>,
    /// 장비 정보의 화소 높이(nm/px). 없으면 `None`.
    pub recorded_h_nm: Option<f64>,
    /// 세로 보정 전의 바탕 화소 크기(nm/px, 가로·세로 같음).
    pub base_nm: Option<f64>,
    /// 최종 가로 화소 크기(nm/px).
    pub px_w_nm: Option<f64>,
    /// 최종 세로 화소 크기(nm/px) = 바탕 값 × 세로 보정의 남은 배율. CASE가 정해지지 않았으면 `None`.
    pub px_h_nm: Option<f64>,
    /// 바탕 값의 출처(수동 입력이면 `None`).
    pub source: Option<Source>,
    /// 근거 문장.
    pub basis: String,
    /// 알려 둘 사항.
    pub notes: Vec<String>,
}

/// 스캔 회전 검사.
#[derive(Debug, Clone, PartialEq)]
pub struct ScanRotation {
    /// 원문 값.
    pub raw: Option<String>,
    /// 해석한 각도(°).
    pub deg: Option<f64>,
    /// 출처.
    pub source: Option<Source>,
    /// 0°·180°에서 허용 오차 넘게 벗어났는지(세로 보정 방향이 달라질 수 있음).
    pub off_axis: bool,
    /// 180° 근처인지(위아래가 뒤집혔을 수 있음).
    pub upside_down: bool,
    /// 경고 문장(문제가 없으면 `None`).
    pub warning: Option<String>,
}

/// CD 읽기 결과.
#[derive(Debug, Clone, PartialEq)]
pub struct CdReading {
    /// CD(nm). 못 읽었으면 `None`.
    pub value_nm: Option<f64>,
    /// 읽은 값의 원문.
    pub raw: Option<String>,
    /// 출처.
    pub source: Option<Source>,
    /// 쓴 규칙의 번호([`Rules::cd_sources`]의 0부터).
    pub rule_index: Option<usize>,
    /// 실제로 쓴 단위.
    pub unit: Option<CdUnit>,
    /// 단위를 값의 크기로 짐작했는지(잠정).
    pub unit_guessed: bool,
    /// 설명.
    pub note: String,
}

/// 사용자에게 물어야 할 항목.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NeededInput {
    /// CASE.
    Case,
    /// 장비가 높이를 보정했는가(예/아니오/모름).
    DeviceCorrection,
    /// 화소 크기(nm/px).
    PixelSize,
}

impl NeededInput {
    /// 기계가 읽는 이름.
    pub fn id(self) -> &'static str {
        match self {
            NeededInput::Case => "case",
            NeededInput::DeviceCorrection => "device_correction",
            NeededInput::PixelSize => "pixel_size",
        }
    }

    /// 화면에 보일 질문.
    pub fn question(self) -> &'static str {
        match self {
            NeededInput::Case => {
                "이 이미지의 CASE를 골라 주세요. CASE 1은 스테이지 52°에서 정면으로, CASE 2는 스테이지 0°에서 단면을 찍은 이온빔 이미지입니다."
            }
            NeededInput::DeviceCorrection => {
                "장비가 저장할 때 높이(기울기)를 보정했습니까? 모르면 '모름'을 고르세요. 보정되지 않은 것으로 계산하고 보고서에 '장비 보정 여부 미확인'으로 적습니다."
            }
            NeededInput::PixelSize => {
                "화소 크기(nm/px)를 넣어 주세요. 장비 정보에 화소 크기가 없습니다. 가로·세로가 같은 값으로 쓰입니다."
            }
        }
    }

    /// [`NeededInput::id`]의 역.
    pub fn from_id(id: &str) -> Option<NeededInput> {
        [
            NeededInput::Case,
            NeededInput::DeviceCorrection,
            NeededInput::PixelSize,
        ]
        .into_iter()
        .find(|s| s.id() == id)
    }
}

/// 이미지 한 장의 판단 결과.
#[derive(Debug, Clone, PartialEq)]
pub struct Decision {
    /// CASE.
    pub case: CaseDecision,
    /// 세로 보정.
    pub vertical: VerticalCorrection,
    /// 축척(세로 보정 포함한 최종 화소 크기).
    pub scale: Scale,
    /// 스캔 회전.
    pub scan_rotation: ScanRotation,
    /// CD.
    pub cd: CdReading,
    /// 사용자에게 물어야 할 항목(이 이미지에 필요한 것만).
    pub needs: Vec<NeededInput>,
    /// 분석할 수 있는지(CASE와 화소 크기가 정해졌고 제외되지 않음).
    pub ready: bool,
    /// 화면에 보일 경고(한국어).
    pub warnings: Vec<String>,
}

impl Decision {
    /// 제외된 이미지인지.
    pub fn excluded(&self) -> bool {
        self.case.status == CaseStatus::Excluded
    }

    /// 화면의 상태 칸에 보일 한 줄. CASE·관찰각·판별 방식·보정된 화소 크기를 보인다.
    pub fn status_line(&self) -> String {
        match self.case.status {
            CaseStatus::Excluded => return self.case.summary.clone(),
            CaseStatus::NeedsInput if self.needs.contains(&NeededInput::PixelSize) => {
                return "CASE와 화소 크기 입력 필요".to_string();
            }
            CaseStatus::NeedsInput => return "CASE 입력 필요".to_string(),
            _ => {}
        }
        let mut parts: Vec<String> = Vec::new();
        if let Some(case) = self.case.case {
            parts.push(case.label().to_string());
            if case == Case::Case2 && let Some(angle) = self.vertical.view_angle_deg {
                parts.push(format!("관찰각 {angle}°"));
            }
        }
        parts.push(self.case.status.label().to_string());
        match (self.scale.px_w_nm, self.scale.px_h_nm) {
            (Some(w), Some(h)) => parts.push(format!(
                "{}×{} nm/px({})",
                format_sig(w, 4),
                format_sig(h, 4),
                self.scale.status.label()
            )),
            _ => parts.push(self.scale.status.label().to_string()),
        }
        if self.needs.contains(&NeededInput::DeviceCorrection) {
            parts.push("장비 보정 여부 답 필요".to_string());
        } else if self.vertical.unverified {
            parts.push("장비 보정 여부 미확인".to_string());
        }
        parts.join(" · ")
    }
}

/// 빔 종류와 기울기(°)로 판정한다. `pg_tiff::fei::estimate_case`와 같은 비교(경계 포함)를 허용 오차만 바꿔 쓴다.
fn classify(beam: BeamKind, tilt_deg: Option<f64>, tolerance: f64) -> CaseGuess {
    match beam {
        BeamKind::Electron => CaseGuess::NotIonBeam,
        BeamKind::Unknown => CaseGuess::Undetermined,
        BeamKind::Ion => match tilt_deg {
            None => CaseGuess::Undetermined,
            Some(d) if (d - CASE1_STAGE_TILT_DEG).abs() <= tolerance => CaseGuess::Case1,
            Some(d) if (d - CASE2_STAGE_TILT_DEG).abs() <= tolerance => CaseGuess::Case2,
            Some(_) => CaseGuess::OtherTilt,
        },
    }
}

fn guess_case(guess: CaseGuess) -> Option<Case> {
    match guess {
        CaseGuess::Case1 => Some(Case::Case1),
        CaseGuess::Case2 => Some(Case::Case2),
        _ => None,
    }
}

fn deg_text(d: Option<f64>) -> String {
    d.map_or_else(|| "알 수 없음".to_string(), |d| format!("{d:.2}°"))
}

fn decide_case(
    meta: &InputMeta,
    overrides: &Overrides,
    rules: &Rules,
    warnings: &mut Vec<String>,
) -> CaseDecision {
    let est = &meta.fei.case;
    let tolerance = rules.tilt_tolerance_deg;
    let tilt_deg = est.stage_tilt.and_then(|r| r.degrees);
    let auto = classify(est.beam, tilt_deg, tolerance);
    // 허용 오차가 pg_tiff와 같으면 근거 문장을 그대로 쓴다(확인 exe와 같은 문장). 다르면 결론 문장만 바꾼다
    // (pg_tiff는 근거 문장들 뒤에 결론 문장 하나를 붙인다).
    let mut reasons = est.reasons.clone();
    if tolerance != CASE_TILT_TOLERANCE_DEG {
        reasons.pop();
        reasons.push(match auto {
            CaseGuess::Case1 => format!(
                "이온빔이고 스테이지 기울기 {}가 {CASE1_STAGE_TILT_DEG}° ± {tolerance}° 안이므로 CASE 1(정면 90° 관찰)로 판별합니다(잠정).",
                deg_text(tilt_deg)
            ),
            CaseGuess::Case2 => format!(
                "이온빔이고 스테이지 기울기 {}가 {CASE2_STAGE_TILT_DEG}° ± {tolerance}° 안이므로 CASE 2(FIB 단면)로 판별합니다(잠정).",
                deg_text(tilt_deg)
            ),
            CaseGuess::OtherTilt => format!(
                "이온빔이지만 스테이지 기울기 {}가 {CASE1_STAGE_TILT_DEG}° ± {tolerance}°도 {CASE2_STAGE_TILT_DEG}° ± {tolerance}°도 아니어서 두 CASE와 다릅니다.",
                deg_text(tilt_deg)
            ),
            CaseGuess::NotIonBeam => {
                "전자빔으로 찍은 영상입니다. 두 CASE는 모두 이온빔이므로 해당하지 않습니다.".to_string()
            }
            CaseGuess::Undetermined => "판별에 필요한 값(빔 종류, 스테이지 기울기)이 모자라 CASE를 판별할 수 없습니다.".to_string(),
        });
    }
    let tilt_fact: Option<&Fact> = est.tilt_source.as_ref().and_then(|src| {
        [
            meta.fei.facts.stage_t.as_ref(),
            meta.fei.facts.beam_stage_ta.as_ref(),
        ]
        .into_iter()
        .flatten()
        .find(|f| f.source == *src)
    });
    let tilt_raw = tilt_fact.map(|f| f.raw.clone());
    let beam_text = match &meta.fei.facts.beam {
        Some(f) => format!("{}(원문 {})", est.beam.label(), f.raw),
        None => "기록 없음".to_string(),
    };
    let tilt_text = match (&tilt_raw, tilt_deg) {
        (Some(raw), Some(d)) => format!("{d:.2}°(원문 {raw})"),
        (Some(raw), None) => format!("단위를 정할 수 없음(원문 {raw})"),
        (None, _) => "기록 없음".to_string(),
    };

    let mut override_rejected = false;
    let (status, case, summary) = match auto {
        CaseGuess::NotIonBeam | CaseGuess::OtherTilt => {
            if overrides.case.is_some() {
                override_rejected = true;
                warnings.push(
                    "장비 정보로 두 CASE와 다르다고 확인된 이미지라 사용자가 정한 CASE를 쓰지 않았습니다. 이 die는 다시 찍어야 합니다."
                        .to_string(),
                );
            }
            let why = if auto == CaseGuess::NotIonBeam {
                "전자빔으로 찍었습니다. 두 CASE는 모두 이온빔입니다".to_string()
            } else {
                format!(
                    "이온빔이지만 스테이지 기울기가 {CASE1_STAGE_TILT_DEG}° ± {tolerance}°도 {CASE2_STAGE_TILT_DEG}° ± {tolerance}°도 아닙니다"
                )
            };
            let summary = format!(
                "제외: {why}(빔 {beam_text}, 스테이지 기울기 {tilt_text}). 비교에서 빼며, 이 die는 두 CASE 가운데 하나로 다시 찍어야 합니다."
            );
            (CaseStatus::Excluded, None, summary)
        }
        CaseGuess::Case1 | CaseGuess::Case2 => {
            let auto_case = guess_case(auto);
            match (overrides.case, auto_case) {
                (Some(user), Some(a)) if user != a => {
                    warnings.push(format!(
                        "장비 정보로는 {}인데 사용자가 {}로 정했습니다. 사용자가 정한 CASE를 씁니다.",
                        a.label(),
                        user.label()
                    ));
                    (
                        CaseStatus::Manual,
                        Some(user),
                        format!(
                            "{}(사용자 지정, 장비 정보로는 {}: 빔 {beam_text}, 스테이지 기울기 {tilt_text}).",
                            user.label(),
                            a.label()
                        ),
                    )
                }
                (_, a) => (
                    CaseStatus::Auto,
                    a,
                    format!(
                        "{}(자동 판별: 빔 {beam_text}, 스테이지 기울기 {tilt_text}).",
                        a.map_or("", Case::label)
                    ),
                ),
            }
        }
        CaseGuess::Undetermined => match overrides.case {
            Some(user) => (
                CaseStatus::Manual,
                Some(user),
                format!(
                    "{}(사용자 지정: 장비 정보로는 판별할 수 없음 — 빔 {beam_text}, 스테이지 기울기 {tilt_text}).",
                    user.label()
                ),
            ),
            None => (
                CaseStatus::NeedsInput,
                None,
                format!(
                    "CASE 입력 필요: 장비 정보로 CASE를 판별할 수 없습니다(빔 {beam_text}, 스테이지 기울기 {tilt_text})."
                ),
            ),
        },
    };
    CaseDecision {
        status,
        case,
        auto,
        beam: est.beam,
        tilt_raw,
        tilt_deg,
        tilt_source: est.tilt_source.clone(),
        override_rejected,
        reasons,
        summary,
    }
}

/// 장비 정보의 기울기 보정 기록.
struct DeviceRecord<'a> {
    state: DeviceCorrection,
    factor: f64,
    angle_deg: Option<f64>,
    on_fact: Option<&'a Fact>,
    note: String,
}

fn device_record<'a>(meta: &'a InputMeta, warnings: &mut Vec<String>) -> DeviceRecord<'a> {
    let facts = &meta.fei.facts;
    let beam_section = facts.beam_section.as_deref();
    let (on, on_conflict) = pick_by_section(&facts.tilt_correction_is_on, beam_section);
    if on_conflict {
        let all: Vec<String> = facts
            .tilt_correction_is_on
            .iter()
            .map(Fact::copy_line)
            .collect();
        warnings.push(format!(
            "기울기 보정 기록(TiltCorrectionIsOn)이 구역마다 다릅니다: {}. 이 영상의 빔 구역 값을 썼습니다.",
            all.join(", ")
        ));
    }
    let Some(on) = on else {
        return DeviceRecord {
            state: DeviceCorrection::NoRecord,
            factor: 1.0,
            angle_deg: None,
            on_fact: None,
            note: "장비 정보에 이 영상의 기울기 보정 기록(TiltCorrectionIsOn)이 없습니다."
                .to_string(),
        };
    };
    match on.as_bool() {
        None => DeviceRecord {
            state: DeviceCorrection::Unreadable,
            factor: 1.0,
            angle_deg: None,
            on_fact: Some(on),
            note: format!(
                "기울기 보정 기록 {}을 켜짐·꺼짐으로 읽을 수 없습니다.",
                on.copy_line()
            ),
        },
        Some(false) => DeviceRecord {
            state: DeviceCorrection::MetaOff,
            factor: 1.0,
            angle_deg: None,
            on_fact: Some(on),
            note: format!(
                "장비 정보 {}: 장비가 높이를 보정하지 않았습니다.",
                on.copy_line()
            ),
        },
        Some(true) => {
            let section = on.source.section.as_str();
            let (angle, _) = pick_by_section(&facts.tilt_correction_angle, Some(section));
            let reading = angle.and_then(AngleReading::general_of);
            let degrees = reading.and_then(|r| r.degrees);
            let cos = degrees.map(|d| d.to_radians().cos().abs());
            match (angle, degrees, cos) {
                (Some(a), Some(d), Some(c)) if c >= MIN_ABS_COS => DeviceRecord {
                    state: DeviceCorrection::MetaOn,
                    factor: 1.0 / c,
                    angle_deg: Some(d),
                    on_fact: Some(on),
                    note: format!(
                        "장비 정보 {}, {}: 장비가 세로를 1/cos({d:.2}°) = {}배로 늘려 저장한 것으로 봅니다(잠정 규칙).",
                        on.copy_line(),
                        a.copy_line(),
                        format_sig(1.0 / c, 6)
                    ),
                },
                (Some(a), _, _) => DeviceRecord {
                    state: DeviceCorrection::Unreadable,
                    factor: 1.0,
                    angle_deg: degrees,
                    on_fact: Some(on),
                    note: format!(
                        "기울기 보정이 켜져 있지만 보정 각도 {}로 장비 배율을 정할 수 없습니다.",
                        a.copy_line()
                    ),
                },
                (None, _, _) => DeviceRecord {
                    state: DeviceCorrection::Unreadable,
                    factor: 1.0,
                    angle_deg: None,
                    on_fact: Some(on),
                    note: format!(
                        "기울기 보정이 켜져 있지만({}) 보정 각도(TiltCorrectionAngle)가 없습니다.",
                        on.copy_line()
                    ),
                },
            }
        }
    }
}

fn decide_vertical(
    meta: &InputMeta,
    case: &CaseDecision,
    overrides: &Overrides,
    rules: &Rules,
    needs: &mut Vec<NeededInput>,
    warnings: &mut Vec<String>,
) -> VerticalCorrection {
    let Some(which) = case.case else {
        return VerticalCorrection {
            view_angle_deg: None,
            target: 1.0,
            device_factor: 1.0,
            factor: 1.0,
            device: DeviceCorrection::Undecided,
            device_angle_deg: None,
            device_source: None,
            unverified: false,
            provisional: false,
            basis: "CASE가 정해지지 않아 세로 보정을 정하지 않았습니다.".to_string(),
        };
    };
    let angle = match which {
        Case::Case1 => 90.0,
        Case::Case2 => match overrides.fib_angle_deg {
            Some(value) if fib_vertical_factor(value).is_some() => value,
            Some(_) => {
                warnings.push("사진별 FIB 관찰각이 유효하지 않아 공통 각도를 사용했습니다.".into());
                rules.fib_angle_deg
            }
            None => rules.fib_angle_deg,
        },
    };
    let target = 1.0 / angle.to_radians().sin();
    let record = device_record(meta, warnings);
    let target_text = match which {
        Case::Case1 => "CASE 1이라 최종 세로 배율은 1입니다".to_string(),
        Case::Case2 => format!(
            "CASE 2의 {} 관찰각 {angle}°를 적용해 목표 세로 배율은 1/sin({angle}°) = {}입니다",
            if overrides.fib_angle_deg == Some(angle) { "사진별" } else { "공통" },
            format_sig(target, 6)
        ),
    };
    let mut provisional = false;
    let mut unverified = false;
    let (device, device_factor, note) = match record.state {
        DeviceCorrection::MetaOff => (DeviceCorrection::MetaOff, 1.0, record.note.clone()),
        DeviceCorrection::MetaOn => {
            provisional = true;
            if case.beam == BeamKind::Ion {
                warnings.push(
                    "이온빔 영상인데 장비의 기울기 보정이 켜져 있습니다(설명서상 기울기 보정은 전자빔 전용). 장비 배율을 1/cos(보정 각도)로 보고 남은 배율만 곱했습니다(잠정). 실제 TIFF로 확인해 주세요."
                        .to_string(),
                );
            }
            (DeviceCorrection::MetaOn, record.factor, record.note.clone())
        }
        _ => {
            // 읽을 수 있는 기록이 없다: 사용자 답을 쓰고, 없으면 보정되지 않은 것으로 본다.
            let unreadable = record.state == DeviceCorrection::Unreadable;
            if unreadable && overrides.device_corrected.is_none() {
                warnings.push(format!(
                    "{} 보정되지 않은 것으로 계산했습니다.",
                    record.note
                ));
            }
            match overrides.device_corrected {
                Some(DeviceAnswer::Yes) => (
                    DeviceCorrection::UserYes,
                    target,
                    format!(
                        "{} 사용자가 '장비가 보정함'이라고 답해, 이미 최종 배율로 저장된 것으로 봅니다.",
                        record.note
                    ),
                ),
                Some(DeviceAnswer::No) => (
                    DeviceCorrection::UserNo,
                    1.0,
                    format!("{} 사용자가 '보정하지 않음'이라고 답했습니다.", record.note),
                ),
                Some(DeviceAnswer::Unknown) => {
                    unverified = which == Case::Case2;
                    (
                        DeviceCorrection::UserUnknown,
                        1.0,
                        format!(
                            "{} 사용자가 '모름'이라고 답해 보정되지 않은 것으로 봅니다(장비 보정 여부 미확인).",
                            record.note
                        ),
                    )
                }
                None => {
                    if which == Case::Case2 {
                        unverified = true;
                        if case.status == CaseStatus::Manual {
                            needs.push(NeededInput::DeviceCorrection);
                        }
                    }
                    (
                        record.state,
                        1.0,
                        format!("{} 보정되지 않은 것으로 봅니다.", record.note),
                    )
                }
            }
        }
    };
    if overrides.device_corrected.is_some()
        && matches!(device, DeviceCorrection::MetaOff | DeviceCorrection::MetaOn)
    {
        warnings.push(
            "장비 정보에 기울기 보정 기록이 있어 '장비가 높이를 보정했는가'의 답 대신 장비 정보를 썼습니다."
                .to_string(),
        );
    }
    let factor = target / device_factor;
    if which == Case::Case1 && device == DeviceCorrection::MetaOn {
        warnings.push(format!(
            "CASE 1 영상인데 장비 기울기 보정이 켜져 있어 세로에 {}배를 곱해 되돌렸습니다(잠정).",
            format_sig(factor, 6)
        ));
    }
    let basis = format!(
        "{target_text}. {note} 장비 배율 {}, 남은 배율 {}을 세로 화소 크기에 한 번만 곱합니다.",
        format_sig(device_factor, 6),
        format_sig(factor, 6)
    );
    VerticalCorrection {
        view_angle_deg: Some(angle),
        target,
        device_factor,
        factor,
        device,
        device_angle_deg: if device == DeviceCorrection::MetaOn {
            record.angle_deg
        } else {
            None
        },
        device_source: record.on_fact.map(|f| f.source.clone()),
        unverified,
        provisional,
        basis,
    }
}

fn valid_pixel_nm(v: f64) -> bool {
    v.is_finite() && v >= PIXEL_NM_RANGE.0 && v <= PIXEL_NM_RANGE.1
}

fn decide_scale(
    meta: &InputMeta,
    case: &CaseDecision,
    vertical: &VerticalCorrection,
    overrides: &Overrides,
    rules: &Rules,
    needs: &mut Vec<NeededInput>,
) -> Scale {
    let pixel = &meta.fei.pixel;
    let mut notes: Vec<String> = pixel.notes.clone();
    let recorded_w = pixel.width_nm.filter(|v| valid_pixel_nm(*v));
    let recorded_h = pixel.height_nm.filter(|v| valid_pixel_nm(*v));
    if let (Some(w), Some(h)) = (recorded_w, recorded_h) {
        let diff = (w - h).abs() / w.max(h);
        if diff > rules.pixel_aspect_tolerance {
            notes.push(format!(
                "장비 정보의 화소 폭({} nm)과 높이({} nm)가 {:.1}% 다릅니다(높이 ÷ 폭 = {}). 장비가 세로 보정을 PixelHeight에 넣었을 수 있어 화소 폭을 가로·세로 모두에 썼습니다. 확인해 주세요.",
                format_sig(w, 6),
                format_sig(h, 6),
                diff * 100.0,
                format_sig(h / w, 6)
            ));
        }
    }

    let manual = overrides.pixel_size_nm;
    if let Some(v) = manual
        && !valid_pixel_nm(v)
    {
        notes.push(format!(
            "입력한 화소 크기 {v} nm/px는 쓸 수 없습니다({}~{} nm/px 안의 값을 넣어 주세요).",
            PIXEL_NM_RANGE.0, PIXEL_NM_RANGE.1
        ));
    }
    let manual = manual.filter(|v| valid_pixel_nm(*v));
    let (status, base, source, basis) = if let Some(v) = manual {
        if recorded_w.is_some() {
            notes.push(format!(
                "장비 정보의 화소 크기({} nm/px) 대신 입력한 값을 썼습니다.",
                format_sig(recorded_w.unwrap_or(0.0), 6)
            ));
        }
        (
            ScaleStatus::Manual,
            Some(v),
            None,
            format!("수동 입력: {} nm/px(가로·세로 같음).", format_sig(v, 6)),
        )
    } else if let Some(w) = recorded_w {
        let how = if pixel.width_from_hfw {
            "HFW ÷ 가로 화소 수로 계산"
        } else {
            "PixelWidth"
        };
        (
            ScaleStatus::FromMeta,
            Some(w),
            pixel.width_source.clone(),
            format!(
                "장비 정보({how}, 미터로 읽음 — 잠정): {} nm/px를 가로·세로의 바탕 값으로 씁니다.",
                format_sig(w, 6)
            ),
        )
    } else if let Some(h) = recorded_h {
        (
            ScaleStatus::FromMeta,
            Some(h),
            pixel.height_source.clone(),
            format!(
                "장비 정보에 화소 폭이 없어 화소 높이(PixelHeight, 미터로 읽음 — 잠정) {} nm/px를 가로·세로의 바탕 값으로 씁니다.",
                format_sig(h, 6)
            ),
        )
    } else {
        if case.status != CaseStatus::Excluded {
            needs.push(NeededInput::PixelSize);
        }
        (
            ScaleStatus::NeedsInput,
            None,
            None,
            "화소 크기 입력 필요: 장비 정보에 화소 크기가 없습니다.".to_string(),
        )
    };
    let px_h = match (base, case.case) {
        (Some(b), Some(_)) => Some(b * vertical.factor).filter(|v| v.is_finite()),
        _ => None,
    };
    Scale {
        status,
        recorded_w_nm: pixel.width_nm,
        recorded_h_nm: pixel.height_nm,
        base_nm: base,
        px_w_nm: base,
        px_h_nm: px_h,
        source,
        basis,
        notes,
    }
}

fn decide_rotation(meta: &InputMeta, rules: &Rules, warnings: &mut Vec<String>) -> ScanRotation {
    let facts = &meta.fei.facts;
    let tolerance = rules.scan_rotation_tolerance_deg;
    let read = |f: &Fact| AngleReading::general_of(f).and_then(|r| r.degrees);
    if let (Some(a), Some(b)) = (&facts.scan_rotation, &facts.beam_scan_rotation)
        && let (Some(x), Some(y)) = (read(a), read(b))
        && axis_distance(x - y) > tolerance
    {
        warnings.push(format!(
            "스캔 회전 기록이 둘입니다: {}와 {}. 앞의 값을 썼습니다.",
            a.copy_line(),
            b.copy_line()
        ));
    }
    let Some(fact) = facts
        .scan_rotation
        .as_ref()
        .or(facts.beam_scan_rotation.as_ref())
    else {
        return ScanRotation {
            raw: None,
            deg: None,
            source: None,
            off_axis: false,
            upside_down: false,
            warning: None,
        };
    };
    let deg = read(fact);
    let mut out = ScanRotation {
        raw: Some(fact.raw.clone()),
        deg,
        source: Some(fact.source.clone()),
        off_axis: false,
        upside_down: false,
        warning: None,
    };
    match deg {
        None => {
            out.warning = Some(format!(
                "스캔 회전 {}을 각도로 읽을 수 없습니다. 세로 보정 방향이 맞는지 확인해 주세요.",
                fact.copy_line()
            ));
        }
        Some(d) => {
            let r = d.rem_euclid(360.0);
            let to_zero = r.min(360.0 - r);
            let to_180 = (r - 180.0).abs();
            if to_zero.min(to_180) > tolerance {
                out.off_axis = true;
                out.warning = Some(format!(
                    "스캔 회전이 {d:.2}°입니다(0°·180°에서 {tolerance}° 넘게 벗어남). 영상의 세로가 시료의 높이 방향이 아니어서 세로 보정 방향이 달라질 수 있습니다. 확인해 주세요."
                ));
            } else if to_180 <= tolerance {
                out.upside_down = true;
                out.warning = Some(format!(
                    "스캔 회전이 {d:.2}°입니다. 영상의 위아래가 뒤집혀 위 pad와 아래 pad가 바뀌었을 수 있습니다. 확인해 주세요."
                ));
            }
        }
    }
    if let Some(w) = &out.warning {
        warnings.push(w.clone());
    }
    out
}

/// 두 각도의 차이를 0°·180° 축 기준으로 잰다(같은 축이면 0).
fn axis_distance(diff: f64) -> f64 {
    let r = diff.rem_euclid(180.0);
    r.min(180.0 - r)
}

/// 값 글자에서 CD 숫자와 그 뒤 글자를 읽는다. `marker`가 있으면 그 표시 뒤에서 읽는다.
fn cd_number<'a>(value: &'a str, marker: Option<&str>) -> Option<(f64, &'a str)> {
    match marker.map(str::trim).filter(|m| !m.is_empty()) {
        None => parse_number_prefix(value),
        Some(m) => {
            // ASCII 소문자화는 바이트 길이를 바꾸지 않으므로 찾은 위치를 원문에 그대로 쓸 수 있다.
            let lower_value = value.to_ascii_lowercase();
            let lower_marker = m.to_ascii_lowercase();
            let at = lower_value.find(&lower_marker)?;
            let rest = value.get(at + lower_marker.len()..)?;
            parse_number_prefix(rest)
        }
    }
}

/// 단위 글자에서 단위를 읽는다.
fn unit_from_suffix(suffix: &str) -> Option<CdUnit> {
    let s = suffix.trim().to_lowercase();
    if s.starts_with("nm") {
        Some(CdUnit::Nanometer)
    } else if s.starts_with("um") || s.starts_with("µm") || s.starts_with("μm") {
        Some(CdUnit::Micrometer)
    } else if s == "m" || s.starts_with("m ") {
        Some(CdUnit::Meter)
    } else {
        None
    }
}

/// 단위 글자가 없을 때 크기로 짐작한다(잠정): 0.001 미만은 미터, 0.05~50은 µm, 50 이상은 nm.
fn unit_from_magnitude(n: f64) -> Option<CdUnit> {
    let a = n.abs();
    if a > 0.0 && a < 1e-3 {
        Some(CdUnit::Meter)
    } else if (0.05..50.0).contains(&a) {
        Some(CdUnit::Micrometer)
    } else if a >= 50.0 {
        Some(CdUnit::Nanometer)
    } else {
        None
    }
}

/// 규칙 목록으로 장비 정보에서 CD를 읽는다. 처음 숫자를 얻은 규칙을 쓴다.
pub fn read_cd(blocks: &[MetaBlock], main_page: usize, rules: &[CdSource]) -> CdReading {
    let mut out = CdReading {
        value_nm: None,
        raw: None,
        source: None,
        rule_index: None,
        unit: None,
        unit_guessed: false,
        note: String::new(),
    };
    if rules.is_empty() {
        out.note = "CD 항목 규칙이 없습니다. 실제 TIFF의 장비 정보에서 CD 줄을 확인한 뒤 설정의 'CD 항목'에 넣어 주세요."
            .to_string();
        return out;
    }
    let order = ini_block_order(blocks, main_page);
    let mut misses: Vec<String> = Vec::new();
    for (index, rule) in rules.iter().enumerate() {
        let mut found_key = false;
        for &b in &order {
            for section in &blocks[b].sections {
                if let Some(want) = &rule.section
                    && !section.name.trim().eq_ignore_ascii_case(want.trim())
                {
                    continue;
                }
                for entry in &section.entries {
                    if !entry.key.trim().eq_ignore_ascii_case(rule.key.trim()) {
                        continue;
                    }
                    found_key = true;
                    let Some((n, suffix)) = cd_number(&entry.value, rule.marker.as_deref()) else {
                        continue;
                    };
                    let (unit, guessed) = match rule.unit {
                        CdUnit::Auto => match unit_from_suffix(suffix) {
                            Some(u) => (Some(u), false),
                            None => (unit_from_magnitude(n), true),
                        },
                        u => (Some(u), false),
                    };
                    let nm = unit
                        .and_then(CdUnit::to_nm)
                        .map(|k| n * k)
                        .filter(|v| v.is_finite() && *v > 0.0);
                    let Some(nm) = nm else {
                        continue;
                    };
                    let source = source_of(blocks, b, &section.name, &entry.key, entry.line);
                    let unit = unit.unwrap_or(CdUnit::Nanometer);
                    out.note = format!(
                        "CD {} nm({}{}). 규칙 {}번째로 읽었습니다.{}",
                        format_sig(nm, 6),
                        source.label(),
                        if entry.value.is_empty() {
                            String::new()
                        } else {
                            format!(", 원문 {}", entry.value)
                        },
                        index + 1,
                        if guessed {
                            format!(
                                " 단위 글자가 없어 크기로 {}라고 짐작했습니다(잠정). 규칙에 단위를 정해 주세요.",
                                unit.id()
                            )
                        } else {
                            String::new()
                        }
                    );
                    out.value_nm = Some(nm);
                    out.raw = Some(entry.value.clone());
                    out.source = Some(source);
                    out.rule_index = Some(index);
                    out.unit = Some(unit);
                    out.unit_guessed = guessed;
                    return out;
                }
            }
        }
        let place = rule
            .section
            .as_deref()
            .map_or_else(String::new, |s| format!("[{s}] "));
        misses.push(if found_key {
            format!("{place}{}의 값에서 CD 숫자를 읽지 못함", rule.key)
        } else {
            format!("{place}{} 줄이 없음", rule.key)
        });
    }
    out.note = format!("CD를 찾지 못했습니다: {}.", misses.join(", "));
    out
}

/// 이 이미지를 어떻게 다룰지 판단한다.
///
/// - CASE: 이온빔 + 스테이지 기울기 52° ± 허용 오차 → CASE 1, 0° ± 허용 오차 → CASE 2, 전자빔이거나 기울기가
///   둘 다 아니면 제외, 판별에 필요한 값이 없으면 "CASE 입력 필요". 사용자가 정한 CASE는 [`CaseStatus::Manual`]로
///   구분하고, 제외가 확인된 이미지에는 쓰지 않는다.
/// - 세로 보정: 최종 세로 배율이 CASE 1은 1, CASE 2는 1/sin(관찰각)이 되게 남은 배율을 정한다. 장비가 이미 넣은
///   보정(TiltCorrectionIsOn 켜짐 + TiltCorrectionAngle)은 1/cos(각도)배로 보는 잠정 규칙이다.
/// - 축척: 수동 입력 → 장비 정보 순서. 최종 `px_h_nm`에는 세로 보정이 한 번 들어가 있다.
/// - CD: [`Rules::cd_sources`]의 규칙으로 읽는다.
pub fn decide(meta: &InputMeta, overrides: &Overrides, rules: &Rules) -> Decision {
    let (rules, mut warnings) = rules.sanitized();
    let mut needs: Vec<NeededInput> = Vec::new();
    let case = decide_case(meta, overrides, &rules, &mut warnings);
    if case.status == CaseStatus::NeedsInput {
        needs.push(NeededInput::Case);
    }
    let vertical = decide_vertical(meta, &case, overrides, &rules, &mut needs, &mut warnings);
    let scale = decide_scale(meta, &case, &vertical, overrides, &rules, &mut needs);
    warnings.extend(scale.notes.iter().cloned());
    let scan_rotation = decide_rotation(meta, &rules, &mut warnings);
    let cd = read_cd(&meta.fei.blocks, meta.main_page, &rules.cd_sources);
    let ready = case.case.is_some() && scale.px_w_nm.is_some() && scale.px_h_nm.is_some();
    // 순서를 고정한다: CASE, 장비 보정, 화소 크기.
    needs.sort_by_key(|n| match n {
        NeededInput::Case => 0,
        NeededInput::DeviceCorrection => 1,
        NeededInput::PixelSize => 2,
    });
    needs.dedup();
    Decision {
        case,
        vertical,
        scale,
        scan_rotation,
        cd,
        needs,
        ready,
        warnings,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn classify_matches_boundaries() {
        let ion = BeamKind::Ion;
        assert_eq!(classify(ion, Some(50.0), 2.0), CaseGuess::Case1);
        assert_eq!(classify(ion, Some(54.0), 2.0), CaseGuess::Case1);
        assert_eq!(classify(ion, Some(54.01), 2.0), CaseGuess::OtherTilt);
        assert_eq!(classify(ion, Some(-2.0), 2.0), CaseGuess::Case2);
        assert_eq!(classify(ion, Some(-52.0), 2.0), CaseGuess::OtherTilt);
        assert_eq!(classify(ion, None, 2.0), CaseGuess::Undetermined);
        assert_eq!(
            classify(BeamKind::Electron, Some(52.0), 2.0),
            CaseGuess::NotIonBeam
        );
        assert_eq!(
            classify(BeamKind::Unknown, Some(52.0), 2.0),
            CaseGuess::Undetermined
        );
    }

    #[test]
    fn case2_factor_value() {
        assert!((case2_vertical_factor() - 1.269_018_215_072_578_8).abs() < 1e-9);
        assert_eq!(Case::Case1.target_vertical_factor(), 1.0);
    }

    #[test]
    fn cd_number_with_and_without_marker() {
        assert_eq!(cd_number("512.3nm", None), Some((512.3, "nm")));
        assert_eq!(
            cd_number("SAMPLE synthetic CD=512.3nm", Some("cd=")),
            Some((512.3, "nm"))
        );
        assert_eq!(cd_number("한글 CD= 2.5 um", Some("CD=")), Some((2.5, "um")));
        assert_eq!(cd_number("no number", Some("CD=")), None);
        assert_eq!(cd_number("CD=", Some("CD=")), None);
        assert_eq!(cd_number("abc", None), None);
    }

    #[test]
    fn cd_units() {
        assert_eq!(unit_from_suffix("nm"), Some(CdUnit::Nanometer));
        assert_eq!(unit_from_suffix(" µm"), Some(CdUnit::Micrometer));
        assert_eq!(unit_from_suffix("um"), Some(CdUnit::Micrometer));
        assert_eq!(unit_from_suffix("m"), Some(CdUnit::Meter));
        assert_eq!(unit_from_suffix("mm"), None);
        assert_eq!(unit_from_suffix(""), None);
        assert_eq!(unit_from_magnitude(5.123e-7), Some(CdUnit::Meter));
        assert_eq!(unit_from_magnitude(2.5), Some(CdUnit::Micrometer));
        assert_eq!(unit_from_magnitude(512.3), Some(CdUnit::Nanometer));
        assert_eq!(unit_from_magnitude(0.01), None);
        assert_eq!(unit_from_magnitude(0.0), None);
    }

    #[test]
    fn axis_distance_wraps() {
        assert!((axis_distance(179.0) - 1.0).abs() < 1e-12);
        assert!((axis_distance(-1.0) - 1.0).abs() < 1e-12);
        assert!((axis_distance(90.0) - 90.0).abs() < 1e-12);
        assert!(axis_distance(360.0).abs() < 1e-12);
    }

    #[test]
    fn rules_are_sanitized() {
        let rules = Rules {
            fib_angle_deg: CASE2_VIEW_DEG,
            tilt_tolerance_deg: 30.0,
            scan_rotation_tolerance_deg: f64::INFINITY,
            pixel_size_ratio: 0.0,
            pixel_aspect_tolerance: -1.0,
            cd_sources: vec![CdSource {
                section: None,
                key: "  ".to_string(),
                marker: None,
                unit: CdUnit::Auto,
            }],
        };
        let (fixed, warnings) = rules.sanitized();
        assert_eq!(fixed, Rules::default());
        assert_eq!(warnings.len(), 5);
        let (same, none) = Rules::default().sanitized();
        assert_eq!(same, Rules::default());
        assert!(none.is_empty());
    }
}
