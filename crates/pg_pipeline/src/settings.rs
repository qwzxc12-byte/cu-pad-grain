//! 분석 설정: 핵심 설정(분석 영역 방식 + 경계 찾기 5개)과 '고급' 설정, 설명 표, JSON 내보내기·읽기, 차이 목록, 지문.
//!
//! 계획서 "설정 조정 화면에는 핵심 설정 다섯 개 안팎만 쉬운 이름으로 보이고 나머지는 접어 둔 '고급' 칸에 둔다"를 따른다.
//! 화면과 보고서는 [`Settings::describe`]의 표(키, 한국어 이름, 한 줄 설명, 단위, 범위, 기본값, 핵심/고급)를 그대로 쓴다.
//!
//! 설정 하나가 결과를 예측 가능하게 바꾸도록, 값마다 영향을 주는 단계가 하나로 정해져 있다
//! (단계별 캐시도 이 관계로 다시 계산할 단계를 고른다).
//!
//! | 설정 | 영향을 주는 단계 |
//! |---|---|
//! | 분석 영역: Cu 자동 ROI | 없음(세션이 분석 영역을 정할 때 읽는다. 영역이 바뀌면 영역에 기대는 단계가 다시 돈다) |
//! | 커튼 줄무늬 제거, 줄무늬 폭·길이 | S1 줄무늬 줄이기 |
//! | 잡음 제거 세기, template·search 창 | S2 non-local means |
//! | CLAHE clip limit, 타일 크기, 약한 밝기 단차 강조 | S3 대비 보정 |
//! | 경계 민감도, Canny 문턱, L2 | S4 Canny |
//! | 최소 grain 크기, 약한 경계 합치기, 틈 메우기, 씨앗 깊이, 쌍정 띠 | S5 영역 나누기 |
//! | 시험선 수, 최소 구간 길이, 최소 다리 폭, 걸친 grain 최소 깊이 | S6 측정 |
//!
//! | 잡음 맞춤 지수 | S2(영상에서 잰 잡음으로 세기를 정한다) |
//! | 가장자리 여백, 밝기 차 없음 문턱, 구불구불한 경계 배수, 최소 grain 크기(대표 grain 대비), 흐린 조각 넓이 배수 | S5 |
//! | 대비 맞춤 | S3(CLAHE 앞의 늘림)과 S5(DN 문턱의 단위) |
//!
//! # DN으로 적는 값의 뜻
//!
//! DN 단위의 설정은 "기준 영상"에서의 값이다: 잡음 σ가 [`NOISE_REF_DN`] DN이고 grain 밝기 퍼짐이
//! [`crate::CONTRAST_REF_DN`] DN인 영상. 잡음 맞춤(`denoise_adapt`)과 대비 맞춤(`contrast_adapt`)이 켜져 있으면
//! 분석 흐름이 영상에서 잡음과 퍼짐을 재어 실제로 쓰는 값을 정한다.
//! - 잡음 제거 세기: `denoise_h x (잡음 / 4)^지수`([`Settings::effective_denoise_h`]).
//! - Canny(경계 민감도): CLAHE 앞에서 영상을 기준 대비로 늘린다([`crate::contrast_factor`]).
//! - 약한 경계 밝기 차, 밝기 차 없음 문턱, 쌍정 띠 밝기 차: 문턱 단위를 곱한다([`crate::threshold_unit`]).
//! - 흐린 조각의 밝기 차 문턱: 잰 잡음 σ.
//!
//! 그래서 같은 설정값은 대비나 잡음이 다른 영상에서도 같은 뜻을 갖는다. 두 맞춤을 끄면 적은 DN 그대로 쓴다.
//! 기준값(4 DN, 128 DN)은 단위를 정하는 값일 뿐이다(바꾸면 같은 뜻의 설정값이 같은 비율로 바뀐다).
//!
//! 기본값은 합성 이미지(`pg_synth` 사전 설정과 변형, 씨앗 1~999)로 조정한 값이다. 조정 방법과 수치는
//! `pg_eval`의 `grain_table` 예제로 다시 볼 수 있다. 실제 회사 이미지로 확인되기 전까지는 잠정값이다.

use pg_base::{JsonError, Obj, Value};
use crate::EdgeMethod;
use pg_edge::thresholds_from_sensitivity;
use pg_filter::{DestripeMethod, DestripeParams};
use pg_segment::SegmentParams;
use std::fmt;

use crate::fingerprint::Fingerprinter;

/// 설정 JSON의 스키마 버전. 키의 뜻이나 단위가 바뀌면 올린다.
pub const SCHEMA_VERSION: u32 = 1;

/// CLAHE 타일 수의 한 방향 상한. 가로·세로 곱이 `pg_edge`의 상한(65536)을 넘지 않는다.
pub const MAX_CLAHE_TILES_PER_DIR: u32 = 256;

/// 분석 설정 하나. 같은 CASE의 모든 이미지에 함께 적용한다.
///
/// 필드를 직접 고쳐도 되지만, 화면·파일에서 온 값은 [`Settings::set`]이나 [`Settings::from_json`]으로 넣어
/// 범위 검사를 받는다. 분석 흐름은 시작할 때 [`Settings::validate`]로 다시 검사한다.
#[derive(Debug, Clone, PartialEq)]
pub struct Settings {
    // ---- 핵심 ----
    /// 분석 영역을 Cu 자동 ROI로 정할지(끄면 pad 윤곽·접합선 찾기). 분석 흐름은 영역을 입력으로 받으므로
    /// 이 값은 영역을 정하는 쪽(세션)이 읽는다. 지문에는 들어가므로 바꾸면 분석 열쇠가 바뀐다.
    pub auto_cu_roi: bool,
    /// 잡음 제거 세기(non-local means의 `h`, DN). 클수록 많이 뭉갠다.
    pub denoise_h: f64,
    /// 경계 민감도(0~100). Canny 두 문턱을 정한 비율로 함께 움직인다(`pg_edge::thresholds_from_sensitivity`).
    pub edge_sensitivity: f64,
    /// 대비 보정 영상에서 경계 후보를 찾는 방법.
    pub edge_method: EdgeMethod,
    /// Content identity of a locally selected DS checkpoint.
    pub checkpoint_sha256: Option<String>,
    /// 최소 grain 크기(화소 넓이). 이보다 작은 영역은 이웃에 합친다. 0과 1은 합치지 않음.
    pub min_grain_area_px: u32,
    /// 약한 경계 합치기(켬/끔).
    pub merge_weak: bool,
    /// 커튼 줄무늬 제거 세기(0~1). 0이면 끔.
    pub destripe_strength: f64,
    // ---- 고급 ----
    /// non-local means template 창(화소, 홀수 권장).
    pub nlm_template_window: u32,
    /// non-local means search 창(화소, 홀수 권장).
    pub nlm_search_window: u32,
    /// CLAHE clip limit.
    pub clahe_clip_limit: f64,
    /// CLAHE 타일 한 변의 크기(화소). 타일 수는 [`Settings::clahe_tiles`]의 규칙으로 영상 크기에서 정한다.
    pub clahe_tile_px: u32,
    /// ROI에서 반복되는 약한 밝기 단차에 출력 명암을 더 배정한다.
    pub enhance_weak_steps: bool,
    /// Canny 낮은 문턱의 직접 지정값. `None`이면 경계 민감도에서 정한다.
    pub canny_low: Option<f64>,
    /// Canny 높은 문턱의 직접 지정값. `None`이면 경계 민감도에서 정한다.
    pub canny_high: Option<f64>,
    /// Canny에서 L2 기울기 크기를 쓸지(끄면 L1 `|dx| + |dy|`).
    pub canny_l2: bool,
    /// 경계 틈 메우기 반지름(화소, 0~3).
    pub edge_dilate: u32,
    /// watershed 씨앗 깊이(화소). 클수록 씨앗이 줄어 덜 나뉜다.
    pub seed_depth: f64,
    /// 경계 팽창으로 내부가 덮인 닫힌 조각을 별도 영역으로 복원한다.
    pub restore_enclosed_pieces: bool,
    /// 약한 경계로 보는 밝기 차 문턱(DN).
    pub weak_contrast: f64,
    /// 약한 경계로 보는 받침 비율 문턱(0~1).
    pub weak_support: f64,
    /// 쌍정 띠 남기기.
    pub keep_twin_bands: bool,
    /// 쌍정 띠로 보는 최소 밝기 차(DN).
    pub twin_min_contrast: f64,
    /// 쌍정 띠로 남길 수 있는 최소 넓이(화소).
    pub twin_min_area_px: u32,
    /// 영역 가장자리 여백(화소). 분석 영역 바깥에서 이 거리 안의 Canny 경계는 쓰지 않는다.
    pub edge_margin_px: u32,
    /// 밝기 차가 없다고 보는 문턱(DN). 경계 양쪽의 밝기 차가 이보다 작으면 경계선이 있어도 합친다.
    pub flat_contrast: f64,
    /// 구불구불한 경계에는 `flat_contrast`에 이 배수를 곱한 문턱을 쓴다. 1이면 따로 두지 않는다.
    pub rough_factor: f64,
    /// 최소 grain 크기의 상대 기준(%). 대표 grain 넓이의 이 비율보다 작은 영역도 이웃에 합친다. 0이면 쓰지 않는다.
    pub min_grain_area_pct: f64,
    /// 잡음 맞춤 지수(0~3). 0이면 `denoise_h`를 그대로 쓴다. 0보다 크면 영상에서 잰 잡음 크기에 맞춰
    /// 세기를 바꾼다([`Settings::effective_denoise_h`]).
    pub denoise_adapt: f64,
    /// 대비 맞춤. 켜면 분석 영역의 grain 밝기 퍼짐을 재어([`crate::estimate_contrast_dn`]) 경계 민감도와
    /// DN 문턱(약한 경계 밝기 차, 밝기 차 없음 문턱, 쌍정 띠 밝기 차)을 그 퍼짐에 비례하게 쓴다.
    /// 끄면 문턱을 적은 DN 그대로 쓴다.
    pub contrast_adapt: bool,
    /// 흐린 조각 넓이 배수. 넓이가 `최소 grain 크기 x 이 값`보다 작고 이웃과의 밝기 차가 영상에서 잰 잡음 σ보다
    /// 작은 조각도 이웃에 합친다. 1이면 쓰지 않는다.
    pub faint_area_factor: f64,
    /// 커튼 줄무늬로 볼 가장 넓은 폭(화소).
    pub stripe_max_width_px: u32,
    /// 커튼 줄무늬로 볼 가장 짧은 세로 길이(화소).
    pub stripe_min_length_px: u32,
    /// 방향별 시험선 수.
    pub lines_per_dir: u32,
    /// 이보다 짧은 Cu 구간은 버린다(화소).
    pub min_run_px: u32,
    /// BIF 최소 다리 폭(nm). 비교 묶음의 가장 큰 화소 크기 3배보다 작으면 그 값으로 올린다.
    pub min_bridge_nm: f64,
    /// 걸친 grain 최소 깊이(화소 행 수). 반대쪽으로 이 행 수 이하만 넘은 grain은 걸친 grain(다리)으로 세지 않는다.
    /// 0이면 거르지 않는다(계획서 정의 그대로, 기본).
    pub bridge_min_depth_px: u32,
}

impl Default for Settings {
    fn default() -> Self {
        let seg = SegmentParams::default();
        let stripe = DestripeParams::default();
        Settings {
            auto_cu_roi: false,
            denoise_h: 9.0,
            // 경계가 뚜렷한 실제 FIB 그림의 기준 마스크(Juang 2018 Fig.4(c), m14g2_b_ion)에서 정했다
            // (F1 70: 0.766 / 0.910 -> 40: 0.908 / 0.942). 70은 합성 이미지에 맞춘 값이었고, 낮은 문턱이
            // grain 안 밝기 얼룩까지 경계로 잡았다. 합성 보통·열화 이미지(밝기 차 몇 DN의 경계를 일부러 넣은 것)의
            // 평균 절편 오차는 이 값에서 커진다(docs/경계인식-기준마스크-시험.md).
            edge_sensitivity: 40.0,
            edge_method: EdgeMethod::Canny,
            checkpoint_sha256: None,
            min_grain_area_px: seg.min_area_px,
            merge_weak: seg.merge_weak,
            destripe_strength: 1.0,
            nlm_template_window: 7,
            nlm_search_window: 21,
            clahe_clip_limit: 2.0,
            clahe_tile_px: 256,
            enhance_weak_steps: false,
            canny_low: None,
            canny_high: None,
            canny_l2: false,
            edge_dilate: seg.edge_dilate,
            // `pg_segment`의 f32 기본값을 f64로 바로 옮기면 0.35가 0.3499999940395355가 되어 JSON·화면에
            // 꼬리가 보인다. 사람이 적는 10진수 그대로 두려고 가장 짧은 표기를 거쳐 옮긴다.
            seed_depth: f32_as_written(seg.seed_h),
            restore_enclosed_pieces: true,
            weak_contrast: f32_as_written(seg.weak_contrast),
            weak_support: f32_as_written(seg.weak_support),
            keep_twin_bands: seg.keep_twin_bands,
            twin_min_contrast: f32_as_written(seg.twin_min_contrast),
            twin_min_area_px: seg.tiny_area_px,
            edge_margin_px: seg.edge_margin,
            flat_contrast: f32_as_written(seg.flat_contrast),
            rough_factor: f32_as_written(seg.rough_factor),
            denoise_adapt: 1.0,
            contrast_adapt: true,
            faint_area_factor: 3.0,
            min_grain_area_pct: 1.0,
            stripe_max_width_px: stripe.max_stripe_width,
            stripe_min_length_px: stripe.min_stripe_length,
            lines_per_dir: 64,
            min_run_px: 4,
            min_bridge_nm: pg_measure::DEFAULT_MIN_BRIDGE_NM,
            bridge_min_depth_px: 0,
        }
    }
}

/// f32 값을 "사람이 적은 10진수"의 f64로 옮긴다: f32의 가장 짧은 10진 표기(다시 읽으면 같은 f32가 되는 표기)를
/// f64로 읽는다. 예: `0.35f32 -> 0.35`(그냥 넓히면 0.3499999940395355). 유한하지 않은 값은 그대로 넓힌다.
fn f32_as_written(v: f32) -> f64 {
    if !v.is_finite() {
        return f64::from(v);
    }
    format!("{v}").parse::<f64>().unwrap_or(f64::from(v))
}

/// 설정값의 종류.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SettingKind {
    EdgeMethod,
    /// 켬/끔.
    Bool,
    /// 0 이상의 정수.
    Int,
    /// 실수.
    Num,
    /// 실수 또는 "자동"(지정하지 않음, JSON `null`).
    OptNum,
}

impl SettingKind {
    /// 영문 이름(JSON 표에 쓴다).
    pub fn as_str(self) -> &'static str {
        match self {
            SettingKind::EdgeMethod => "edge_method",
            SettingKind::Bool => "bool",
            SettingKind::Int => "int",
            SettingKind::Num => "number",
            SettingKind::OptNum => "number_or_auto",
        }
    }
}

/// 핵심 설정인지 '고급' 설정인지.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Tier {
    /// 화면에 늘 보이는 핵심 설정.
    Core,
    /// 접어 둔 '고급' 칸의 설정.
    Advanced,
}

impl Tier {
    /// 영문 이름.
    pub fn as_str(self) -> &'static str {
        match self {
            Tier::Core => "core",
            Tier::Advanced => "advanced",
        }
    }
}

/// 설정값 하나.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum SettingValue {
    EdgeMethod(EdgeMethod),
    /// 켬/끔.
    Bool(bool),
    /// 정수.
    Int(u32),
    /// 실수.
    Num(f64),
    /// 실수 또는 자동(`None`).
    OptNum(Option<f64>),
}

impl SettingValue {
    /// 값의 종류.
    pub fn kind(&self) -> SettingKind {
        match self {
            SettingValue::EdgeMethod(_) => SettingKind::EdgeMethod,
            SettingValue::Bool(_) => SettingKind::Bool,
            SettingValue::Int(_) => SettingKind::Int,
            SettingValue::Num(_) => SettingKind::Num,
            SettingValue::OptNum(_) => SettingKind::OptNum,
        }
    }

    /// 화면·보고서에 보일 글자. 켬/끔, 정수, 실수(다시 읽으면 같은 값이 되는 가장 짧은 표기), 자동.
    pub fn display(&self) -> String {
        match *self {
            SettingValue::EdgeMethod(m) => m.label().into(),
            SettingValue::Bool(true) => "켬".to_string(),
            SettingValue::Bool(false) => "끔".to_string(),
            SettingValue::Int(v) => v.to_string(),
            SettingValue::Num(v) | SettingValue::OptNum(Some(v)) => format_num(v),
            SettingValue::OptNum(None) => "자동".to_string(),
        }
    }

    /// JSON 값.
    pub fn to_json(&self) -> Value {
        match *self {
            SettingValue::EdgeMethod(m) => Value::from(m.id()),
            SettingValue::Bool(v) => Value::Bool(v),
            SettingValue::Int(v) => Value::from(v),
            SettingValue::Num(v) => Value::Num(v),
            SettingValue::OptNum(v) => v.map_or(Value::Null, Value::Num),
        }
    }
}

/// 실수를 짧게 쓴다(`-0`은 `0`).
fn format_num(v: f64) -> String {
    if v == 0.0 {
        "0".to_string()
    } else {
        format!("{v}")
    }
}

/// 설정 표의 한 줄. 화면과 보고서가 그대로 쓴다.
#[derive(Debug, Clone, PartialEq)]
pub struct SettingInfo {
    /// 영문 식별자(JSON 키).
    pub key: &'static str,
    /// 화면에 보이는 한국어 이름.
    pub name: &'static str,
    /// 한 줄 설명. 고급 값은 원래 이름을 앞에 붙였다(예: "CLAHE clip limit: ...").
    pub description: &'static str,
    /// 단위(없으면 빈 글자).
    pub unit: &'static str,
    /// 값의 종류.
    pub kind: SettingKind,
    /// 핵심/고급.
    pub tier: Tier,
    /// 가장 작은 값(켬/끔은 0).
    pub min: f64,
    /// 가장 큰 값(켬/끔은 1).
    pub max: f64,
    /// 기본값.
    pub default: SettingValue,
}

impl SettingInfo {
    /// JSON 객체(화면용).
    pub fn to_json(&self) -> Value {
        Obj::new()
            .put("key", self.key)
            .put("name", self.name)
            .put("description", self.description)
            .put("unit", self.unit)
            .put("kind", self.kind.as_str())
            .put("tier", self.tier.as_str())
            .put("min", self.min)
            .put("max", self.max)
            .put("default", self.default.to_json())
            .put("default_display", self.default.display())
            .build()
    }
}

/// 두 설정의 차이 하나.
#[derive(Debug, Clone, PartialEq)]
pub struct SettingChange {
    /// 영문 식별자.
    pub key: &'static str,
    /// 한국어 이름.
    pub name: &'static str,
    /// 앞 값.
    pub before: SettingValue,
    /// 뒤 값.
    pub after: SettingValue,
    /// 앞 값을 화면용 글자로.
    pub before_display: String,
    /// 뒤 값을 화면용 글자로.
    pub after_display: String,
}

/// 설정을 다루다 생긴 오류.
#[derive(Debug, Clone, PartialEq)]
pub enum SettingsError {
    /// 없는 키.
    UnknownKey { key: String },
    /// 값의 종류가 다르다(예: 정수 칸에 글자).
    WrongType {
        key: &'static str,
        name: &'static str,
        expected: SettingKind,
    },
    /// 값이 범위를 벗어났다(NaN·무한대 포함).
    OutOfRange {
        key: &'static str,
        name: &'static str,
        value: f64,
        min: f64,
        max: f64,
    },
    /// JSON의 모양이 설정 파일이 아니다.
    NotSettings { reason: &'static str },
    /// 더 새 버전의 프로그램에서 만든 설정 파일이다.
    NewerSchema { found: u64, supported: u32 },
    /// JSON 글자를 읽지 못했다.
    Json { message: String },
}

impl fmt::Display for SettingsError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            SettingsError::UnknownKey { key } => write!(f, "없는 설정 이름입니다({key})."),
            SettingsError::WrongType {
                key,
                name,
                expected,
            } => {
                let what = match expected {
                    SettingKind::EdgeMethod => "지원하는 경계 검출 방법 이름",
                    SettingKind::Bool => "true 또는 false",
                    SettingKind::Int => "0 이상의 정수",
                    SettingKind::Num => "수",
                    SettingKind::OptNum => "수 또는 null(자동)",
                };
                write!(f, "'{name}'({key}) 값은 {what}여야 합니다.")
            }
            SettingsError::OutOfRange {
                key,
                name,
                value,
                min,
                max,
            } => write!(
                f,
                "'{name}'({key}) 값 {}이(가) 범위를 벗어났습니다. {}~{} 사이로 넣어 주세요.",
                format_num(*value),
                format_num(*min),
                format_num(*max)
            ),
            SettingsError::NotSettings { reason } => {
                write!(f, "설정 파일의 모양이 아닙니다: {reason}")
            }
            SettingsError::NewerSchema { found, supported } => write!(
                f,
                "더 새 버전의 프로그램에서 만든 설정 파일입니다(파일 버전 {found}, 이 프로그램은 {supported}까지 읽습니다)."
            ),
            SettingsError::Json { message } => write!(f, "설정 파일을 읽지 못했습니다: {message}"),
        }
    }
}

impl std::error::Error for SettingsError {}

impl From<JsonError> for SettingsError {
    fn from(e: JsonError) -> Self {
        SettingsError::Json {
            message: e.to_string(),
        }
    }
}

/// 설정 표의 정의(값을 읽고 쓰는 함수 포함).
struct Def {
    key: &'static str,
    name: &'static str,
    description: &'static str,
    unit: &'static str,
    kind: SettingKind,
    tier: Tier,
    min: f64,
    max: f64,
    get: fn(&Settings) -> SettingValue,
    set: fn(&mut Settings, SettingValue),
}

macro_rules! def_bool {
    ($key:literal, $field:ident, $tier:expr, $name:literal, $desc:literal) => {
        Def {
            key: $key,
            name: $name,
            description: $desc,
            unit: "",
            kind: SettingKind::Bool,
            tier: $tier,
            min: 0.0,
            max: 1.0,
            get: |s| SettingValue::Bool(s.$field),
            set: |s, v| {
                if let SettingValue::Bool(b) = v {
                    s.$field = b;
                }
            },
        }
    };
}

macro_rules! def_int {
    ($key:literal, $field:ident, $tier:expr, $name:literal, $desc:literal, $unit:literal, $min:expr, $max:expr) => {
        Def {
            key: $key,
            name: $name,
            description: $desc,
            unit: $unit,
            kind: SettingKind::Int,
            tier: $tier,
            min: $min as f64,
            max: $max as f64,
            get: |s| SettingValue::Int(s.$field),
            set: |s, v| {
                if let SettingValue::Int(i) = v {
                    s.$field = i;
                }
            },
        }
    };
}

macro_rules! def_num {
    ($key:literal, $field:ident, $tier:expr, $name:literal, $desc:literal, $unit:literal, $min:expr, $max:expr) => {
        Def {
            key: $key,
            name: $name,
            description: $desc,
            unit: $unit,
            kind: SettingKind::Num,
            tier: $tier,
            min: $min,
            max: $max,
            get: |s| SettingValue::Num(s.$field),
            set: |s, v| {
                if let SettingValue::Num(x) = v {
                    s.$field = x;
                }
            },
        }
    };
}

macro_rules! def_opt {
    ($key:literal, $field:ident, $tier:expr, $name:literal, $desc:literal, $unit:literal, $min:expr, $max:expr) => {
        Def {
            key: $key,
            name: $name,
            description: $desc,
            unit: $unit,
            kind: SettingKind::OptNum,
            tier: $tier,
            min: $min,
            max: $max,
            get: |s| SettingValue::OptNum(s.$field),
            set: |s, v| {
                if let SettingValue::OptNum(x) = v {
                    s.$field = x;
                }
            },
        }
    };
}

use Tier::{Advanced, Core};

/// 설정 표. 이 순서가 화면·보고서·JSON·지문의 순서다(바꾸면 지문이 바뀐다).
static DEFS: &[Def] = &[
    // ---- 핵심(분석 영역 + 경계 찾기 5개) ----
    def_bool!(
        "auto_cu_roi",
        auto_cu_roi,
        Core,
        "분석 영역: Cu 자동 ROI",
        "켜면 pad 윤곽·접합선을 찾지 않고 grain 무늬가 있는 Cu 부분만 분석 영역으로 잡습니다. 접합선이 없어 BIF·GPD와 CD 비교는 하지 않습니다. 끄면 pad 윤곽을 찾습니다."
    ),
    def_num!(
        "denoise_h",
        denoise_h,
        Core,
        "잡음 제거 세기",
        "자글자글한 잡음을 얼마나 지울지 정합니다. 높이면 매끈해지지만 약한 경계도 흐려집니다.",
        "DN",
        0.0,
        50.0
    ),
    def_num!(
        "edge_sensitivity",
        edge_sensitivity,
        Core,
        "경계 민감도",
        "높이면 흐린 경계까지 찾아 grain이 잘게 나뉘고, 낮추면 뚜렷한 경계만 남습니다.",
        "",
        0.0,
        100.0
    ),
    def_int!(
        "min_grain_area_px",
        min_grain_area_px,
        Core,
        "최소 grain 크기",
        "이보다 작은 조각은 가장 비슷한 이웃 grain에 합칩니다. 0이면 합치지 않습니다.",
        "화소",
        0,
        1_000_000
    ),
    def_bool!(
        "merge_weak",
        merge_weak,
        Core,
        "약한 경계 합치기",
        "켜면 밝기 차가 작고 경계선이 거의 없는 곳에서 잘못 나뉜 grain을 합칩니다."
    ),
    def_num!(
        "destripe_strength",
        destripe_strength,
        Core,
        "커튼 줄무늬 제거",
        "위에서 내려오는 세로 줄무늬를 지웁니다. 0은 끔, 0.5는 약하게, 1은 강하게. 세로로 선 얇은 쌍정도 함께 약해집니다.",
        "",
        0.0,
        1.0
    ),
    // ---- 고급 ----
    def_bool!(
        "enhance_weak_steps", enhance_weak_steps, Advanced,
        "약한 밝기 단차 강조",
        "ROI에서 양쪽 밝기가 일정하고 차이가 작은 구간을 찾아 경계 검출 전 명암을 더 벌립니다."
    ),
    Def {
        key: "edge_method", name: "경계 검출 방법",
        description: "대비 보정 영상에서 Watershed에 전달할 경계 후보를 찾는 방법입니다.",
        unit: "", kind: SettingKind::EdgeMethod, tier: Advanced, min: 0.0, max: 0.0,
        get: |s| SettingValue::EdgeMethod(s.edge_method),
        set: |s, v| { if let SettingValue::EdgeMethod(m) = v { s.edge_method = m; } },
    },
    def_int!(
        "nlm_template_window",
        nlm_template_window,
        Advanced,
        "잡음 제거 비교 창",
        "non-local means template window: 서로 견주는 작은 조각의 한 변. 짝수는 하나 큰 홀수로 씁니다.",
        "화소",
        1,
        63
    ),
    def_int!(
        "nlm_search_window",
        nlm_search_window,
        Advanced,
        "잡음 제거 탐색 창",
        "non-local means search window: 비슷한 조각을 찾는 범위의 한 변. 키우면 느려집니다.",
        "화소",
        1,
        255
    ),
    def_num!(
        "clahe_clip_limit",
        clahe_clip_limit,
        Advanced,
        "대비 보정 세기",
        "CLAHE clip limit: 국소 대비를 얼마나 높일지. 0은 제한 없이 평활화합니다.",
        "",
        0.0,
        100.0
    ),
    def_int!(
        "clahe_tile_px",
        clahe_tile_px,
        Advanced,
        "대비 보정 타일 크기",
        "CLAHE tile size: 대비를 따로 맞추는 칸의 한 변. 타일 수는 영상 폭·높이를 이 값으로 나눠 반올림합니다(1~256개).",
        "화소",
        8,
        65_535
    ),
    def_opt!(
        "canny_low",
        canny_low,
        Advanced,
        "Canny 낮은 문턱",
        "Canny low threshold: 이 값을 넘는 기울기는 강한 경계와 이어질 때만 경계가 됩니다. 비우면 경계 민감도에서 정합니다.",
        "",
        0.0,
        4000.0
    ),
    def_opt!(
        "canny_high",
        canny_high,
        Advanced,
        "Canny 높은 문턱",
        "Canny high threshold: 이 값을 넘는 기울기는 바로 경계가 됩니다. 비우면 경계 민감도에서 정합니다.",
        "",
        0.0,
        4000.0
    ),
    def_bool!(
        "canny_l2",
        canny_l2,
        Advanced,
        "Canny L2 기울기",
        "Canny L2gradient: 켜면 기울기 크기를 sqrt(dx²+dy²)로, 끄면 |dx|+|dy|로 잽니다. 문턱 기준이 달라집니다."
    ),
    def_int!(
        "edge_dilate",
        edge_dilate,
        Advanced,
        "경계 틈 메우기",
        "edge dilation radius: 끊긴 경계선을 이 반지름만큼 두껍게 해 짧은 틈을 막습니다.",
        "화소",
        0,
        3
    ),
    def_bool!(
        "restore_enclosed_pieces",
        restore_enclosed_pieces,
        Advanced,
        "닫힌 조각 복원",
        "경계를 두껍게 한 뒤 내부가 사라진 닫힌 조각을 별도 영역으로 셉니다."
    ),
    def_num!(
        "seed_depth",
        seed_depth,
        Advanced,
        "씨앗 간격",
        "watershed seed depth: 거리 지도 봉우리의 깊이가 이 값 이상이어야 씨앗이 됩니다. 키우면 잘록한 곳에서 덜 나뉩니다.",
        "화소",
        0.0,
        100.0
    ),
    def_num!(
        "weak_contrast",
        weak_contrast,
        Advanced,
        "약한 경계 밝기 차",
        "weak boundary contrast: 경계 근처 두 grain의 밝기 차가 이보다 작아야 합칩니다. 키우면 더 많이 합칩니다. '대비 맞춤'이 켜져 있으면 기준 이미지(잡음 4 DN, 밝기 퍼짐 128 DN)에서의 값입니다.",
        "DN",
        0.0,
        255.0
    ),
    def_num!(
        "weak_support",
        weak_support,
        Advanced,
        "약한 경계 받침 비율",
        "weak boundary support: 경계 가운데 Canny 경계선이 받치는 비율이 이보다 작아야 합칩니다.",
        "",
        0.0,
        1.0
    ),
    def_bool!(
        "keep_twin_bands",
        keep_twin_bands,
        Advanced,
        "쌍정 띠 남기기",
        "keep twin bands: 작아도 얇고 길며 양쪽과 밝기 차가 큰 띠는 합치지 않고 grain으로 남깁니다."
    ),
    def_num!(
        "twin_min_contrast",
        twin_min_contrast,
        Advanced,
        "쌍정 띠 밝기 차",
        "twin band contrast: 쌍정 띠로 남기려면 이웃과의 밝기 차가 이 값 이상이어야 합니다. '대비 맞춤'이 켜져 있으면 기준 이미지(잡음 4 DN, 밝기 퍼짐 128 DN)에서의 값입니다.",
        "DN",
        0.0,
        255.0
    ),
    def_int!(
        "twin_min_area_px",
        twin_min_area_px,
        Advanced,
        "쌍정 띠 최소 넓이",
        "twin band minimum area: 이보다 작은 조각은 띠 모양이어도 합칩니다.",
        "화소",
        0,
        1_000_000
    ),
    def_int!(
        "edge_margin_px",
        edge_margin_px,
        Advanced,
        "영역 가장자리 여백",
        "edge margin: pad 윤곽에서 이 거리 안의 경계선은 쓰지 않습니다. 윤곽을 따라 가느다란 가짜 조각이 생기면 늘립니다.",
        "화소",
        0,
        16
    ),
    def_num!(
        "flat_contrast",
        flat_contrast,
        Advanced,
        "밝기 차 없음 문턱",
        "flat contrast: 경계 양쪽 밝기 차가 이보다 작으면 경계선이 뚜렷해도 합칩니다(커튼 줄, 구멍의 테, 접합면의 선이 grain을 가른 곳, 잡음이 만든 경계). 결과에 가장 크게 듣는 값입니다: 0.25만 바꿔도 잡음이 큰 이미지의 grain 수가 눈에 띄게 달라집니다. 덜 나뉘면 낮추고 잘게 쪼개지면 올립니다. '대비 맞춤'이 켜져 있으면 잡음 4 DN, 밝기 퍼짐 128 DN인 이미지 기준의 값입니다. 0이면 쓰지 않습니다.",
        "DN",
        0.0,
        255.0
    ),
    def_num!(
        "rough_factor",
        rough_factor,
        Advanced,
        "구불구불한 경계 배수",
        "rough boundary factor: 구불구불한 경계에는 '밝기 차 없음 문턱'에 이 배수를 곱해 씁니다. 잡음이 만든 경계는 구불구불하고 grain 경계는 곧거나 완만합니다. 1이면 따로 두지 않습니다.",
        "배",
        1.0,
        20.0
    ),
    def_num!(
        "min_grain_area_pct",
        min_grain_area_pct,
        Advanced,
        "최소 grain 크기(대표 grain 대비)",
        "넓이가 대표 grain 넓이의 이 비율보다 작은 영역을 이웃에 합칩니다. 배율이 달라 grain이 화소로 크게 찍힌 이미지에서도 같은 기준으로 잔 조각을 정리합니다. '최소 grain 크기'와 이 값 가운데 큰 쪽을 씁니다. 0이면 쓰지 않습니다.",
        "%",
        0.0,
        20.0
    ),
    def_num!(
        "denoise_adapt",
        denoise_adapt,
        Advanced,
        "잡음 맞춤 지수",
        "noise adaptation: 0이면 잡음 제거 세기를 적은 값 그대로 씁니다. 0보다 크면 이미지에서 잰 잡음이 기준(4 DN)보다 클수록 세기를 키우고 작을수록 줄입니다(세기 x (잡음 / 4)^지수). 잡음이 서로 다른 이미지를 한 설정으로 분석할 때 씁니다.",
        "",
        0.0,
        3.0
    ),
    def_bool!(
        "contrast_adapt",
        contrast_adapt,
        Advanced,
        "대비 맞춤",
        "contrast adaptation: 켜면 이미지에서 잰 잡음과 grain 밝기 퍼짐에 맞춰 경계 민감도와 DN 문턱(약한 경계 밝기 차, 밝기 차 없음 문턱, 쌍정 띠 밝기 차)을 씁니다. 대비가 낮게 찍힌 이미지는 경계를 찾기 전에 기준 대비로 늘리고, 문턱은 잡음과 밝기 퍼짐의 기하 평균에 비례하게 씁니다. 설정값은 잡음 4 DN, 밝기 퍼짐 128 DN인 이미지 기준입니다. 끄면 적은 DN 그대로 씁니다."
    ),
    def_num!(
        "faint_area_factor",
        faint_area_factor,
        Advanced,
        "흐린 조각 넓이 배수",
        "faint piece area factor: 넓이가 최소 grain 크기(화소 기준과 대표 grain 대비 가운데 큰 쪽)의 이 배수보다 작고, 가장 비슷한 이웃과의 밝기 차가 이미지에서 잰 잡음 크기(σ)보다 작은 조각도 이웃에 합칩니다. 잡음이 만든 작고 흐린 조각을 정리합니다. 밝기 차가 뚜렷한 작은 grain과 쌍정은 남습니다. 1이면 쓰지 않습니다.",
        "배",
        1.0,
        100.0
    ),
    def_int!(
        "stripe_max_width_px",
        stripe_max_width_px,
        Advanced,
        "줄무늬 최대 폭",
        "max stripe width: 이 폭 이하의 세로 줄만 커튼 줄무늬로 봅니다. 줄이면 얇은 쌍정이 덜 지워집니다.",
        "화소",
        1,
        255
    ),
    def_int!(
        "stripe_min_length_px",
        stripe_min_length_px,
        Advanced,
        "줄무늬 최소 길이",
        "min stripe length: 이 길이 이상 세로로 이어진 줄만 커튼 줄무늬로 봅니다. 늘리면 짧은 띠가 덜 지워집니다.",
        "화소",
        1,
        65_535
    ),
    def_int!(
        "lines_per_dir",
        lines_per_dir,
        Advanced,
        "시험선 수",
        "test lines per direction: 가로선과 세로선을 각각 몇 개 그을지. 정해진 순서로 놓아 늘려도 앞의 선은 그대로입니다.",
        "개",
        1,
        4096
    ),
    def_int!(
        "min_run_px",
        min_run_px,
        Advanced,
        "최소 구간 길이",
        "minimum run length: 시험선 위의 Cu 구간이 이보다 짧으면 세지 않습니다.",
        "화소",
        0,
        10_000
    ),
    def_num!(
        "min_bridge_nm",
        min_bridge_nm,
        Advanced,
        "BIF 최소 다리 폭",
        "BIF minimum bridge width: 접합선을 넘은 폭이 이보다 좁으면 다리로 세지 않습니다. 비교 묶음의 가장 큰 화소 크기 3배보다 작으면 그 값으로 올립니다.",
        "nm",
        0.0,
        100_000.0
    ),
    def_int!(
        "bridge_min_depth_px",
        bridge_min_depth_px,
        Advanced,
        "걸친 grain 최소 깊이",
        "bridge minimum depth: 접합선 너머로 이 행 수 이하만 넘은 grain은 다리로 세지 않습니다. 경계가 접합선에서 1~2화소 어긋나 생기는 가짜 다리를 거릅니다. 0이면 거르지 않습니다.",
        "화소",
        0,
        1000
    ),
];

fn find_def(key: &str) -> Option<&'static Def> {
    DEFS.iter().find(|d| d.key == key)
}

/// 값의 종류와 범위를 검사한다.
fn check_value(def: &Def, value: SettingValue) -> Result<(), SettingsError> {
    if value.kind() != def.kind {
        return Err(SettingsError::WrongType {
            key: def.key,
            name: def.name,
            expected: def.kind,
        });
    }
    let x = match value {
        SettingValue::EdgeMethod(_) | SettingValue::Bool(_) | SettingValue::OptNum(None) => return Ok(()),
        SettingValue::Int(i) => f64::from(i),
        SettingValue::Num(x) | SettingValue::OptNum(Some(x)) => x,
    };
    // NaN은 범위 검사를 통과하지 못한다.
    if x.is_finite() && x >= def.min && x <= def.max {
        Ok(())
    } else {
        Err(SettingsError::OutOfRange {
            key: def.key,
            name: def.name,
            value: x,
            min: def.min,
            max: def.max,
        })
    }
}

/// JSON 값을 설정값으로 바꾼다(종류만 본다. 범위는 [`check_value`]).
fn value_from_json(def: &Def, v: &Value) -> Result<SettingValue, SettingsError> {
    let wrong = || SettingsError::WrongType {
        key: def.key,
        name: def.name,
        expected: def.kind,
    };
    match def.kind {
        SettingKind::EdgeMethod => v.as_str().and_then(EdgeMethod::from_id).map(SettingValue::EdgeMethod).ok_or_else(wrong),
        SettingKind::Bool => v.as_bool().map(SettingValue::Bool).ok_or_else(wrong),
        SettingKind::Int => {
            let x = v.as_f64().ok_or_else(wrong)?;
            if x.fract() != 0.0 {
                return Err(wrong());
            }
            if !(x >= def.min && x <= def.max) {
                return Err(SettingsError::OutOfRange {
                    key: def.key,
                    name: def.name,
                    value: x,
                    min: def.min,
                    max: def.max,
                });
            }
            // 범위 검사를 지났으므로 u32에 들어간다.
            Ok(SettingValue::Int(x as u32))
        }
        SettingKind::Num => v.as_f64().map(SettingValue::Num).ok_or_else(wrong),
        SettingKind::OptNum => {
            if v.is_null() {
                Ok(SettingValue::OptNum(None))
            } else {
                v.as_f64()
                    .map(|x| SettingValue::OptNum(Some(x)))
                    .ok_or_else(wrong)
            }
        }
    }
}

/// 잡음 맞춤의 기준 잡음(DN). 잰 잡음이 이 값이면 `denoise_h`를 그대로 쓴다.
///
/// 단위를 정하는 값이다: `denoise_h`는 "잡음 σ가 이 값인 영상에서의 세기"로 읽는다. 잡음 맞춤 지수가 1이면
/// 실제 세기는 `(denoise_h / NOISE_REF_DN) x 잰 잡음`이라서, 이 값을 바꾸고 `denoise_h`를 같은 비율로 바꾸면
/// 결과가 같다. 영상의 대비와는 무관하다(영상 전체 밝기를 g배 하면 잡음도 세기도 g배가 된다).
pub const NOISE_REF_DN: f64 = 4.0;

/// 잡음 맞춤으로 `denoise_h`가 바뀔 수 있는 배수의 범위.
pub const DENOISE_ADAPT_RANGE: (f64, f64) = (0.5, 3.0);

/// 잡음 제거 세기의 상한(DN). 잡음 맞춤으로 커진 값도 이 값을 넘지 않는다(설정 범위의 상한과 같다).
pub const DENOISE_H_MAX: f64 = 50.0;

impl Settings {
    /// 실제로 쓰는 잡음 제거 세기. `noise_dn`은 영상에서 잰 잡음([`crate::estimate_noise_dn`])이다.
    ///
    /// `denoise_adapt`가 0이거나 잡음을 잴 수 없었으면(`None`) `denoise_h` 그대로다. 아니면
    /// `denoise_h * (noise_dn / NOISE_REF_DN)^denoise_adapt`를 0.5 DN 단위로 반올림한 값이며,
    /// 배수는 [`DENOISE_ADAPT_RANGE`] 안으로, 결과는 [`DENOISE_H_MAX`] 이하로 자른다.
    pub fn effective_denoise_h(&self, noise_dn: Option<f64>) -> f64 {
        let Some(noise) = noise_dn.filter(|v| v.is_finite() && *v >= 0.0) else {
            return self.denoise_h;
        };
        if self.denoise_adapt <= 0.0 || !self.denoise_adapt.is_finite() {
            return self.denoise_h;
        }
        let factor = (noise / NOISE_REF_DN)
            .powf(self.denoise_adapt)
            .clamp(DENOISE_ADAPT_RANGE.0, DENOISE_ADAPT_RANGE.1);
        // 0.5 DN 단위로 맞춘다: 분석 영역을 조금 고쳐 잰 잡음이 살짝 달라져도 세기가 그대로면
        // 잡음 제거(가장 오래 걸리는 단계)를 다시 하지 않는다.
        let h = (self.denoise_h * factor * 2.0).round() / 2.0;
        h.min(DENOISE_H_MAX.max(self.denoise_h))
    }

    /// 설정 표: 모든 설정의 키, 한국어 이름, 한 줄 설명, 단위, 종류, 핵심/고급, 범위, 기본값.
    /// 순서는 핵심 설정이 먼저이고 고정이다.
    pub fn describe() -> Vec<SettingInfo> {
        let d = Settings::default();
        DEFS.iter()
            .map(|def| SettingInfo {
                key: def.key,
                name: def.name,
                description: def.description,
                unit: def.unit,
                kind: def.kind,
                tier: def.tier,
                min: def.min,
                max: def.max,
                default: (def.get)(&d),
            })
            .collect()
    }

    /// 설정 표를 JSON 배열로(화면용).
    pub fn describe_json() -> Value {
        Value::Arr(
            Settings::describe()
                .iter()
                .map(SettingInfo::to_json)
                .collect(),
        )
    }

    /// 설정 키 목록(표 순서).
    pub fn keys() -> Vec<&'static str> {
        DEFS.iter().map(|d| d.key).collect()
    }

    /// 키로 값을 읽는다. 없는 키면 `None`.
    pub fn get(&self, key: &str) -> Option<SettingValue> {
        find_def(key).map(|d| (d.get)(self))
    }

    /// 키로 값을 쓴다. 없는 키, 다른 종류, 범위 밖이면 오류이고 값은 바뀌지 않는다.
    pub fn set(&mut self, key: &str, value: SettingValue) -> Result<(), SettingsError> {
        let def = find_def(key).ok_or_else(|| SettingsError::UnknownKey {
            key: key.to_string(),
        })?;
        check_value(def, value)?;
        (def.set)(self, value);
        Ok(())
    }

    /// 모든 값이 범위 안인지 검사한다. 처음 걸린 값의 오류를 돌려준다.
    pub fn validate(&self) -> Result<(), SettingsError> {
        for def in DEFS {
            check_value(def, (def.get)(self))?;
        }
        Ok(())
    }

    /// JSON으로 내보낸다: `{"schema_version": 1, "values": {키: 값, ...}}`. 키 순서는 설정 표 순서다.
    pub fn to_json(&self) -> Value {
        let mut values = Obj::new();
        if let Some(id) = &self.checkpoint_sha256 {
            values.set("checkpoint_sha256", id);
        }
        for def in DEFS {
            values.set(def.key, (def.get)(self).to_json());
        }
        Obj::new()
            .put("schema_version", SCHEMA_VERSION)
            .put("values", values)
            .build()
    }

    /// JSON 글자로 내보낸다(2칸 들여쓰기).
    pub fn to_json_string(&self) -> String {
        self.to_json().to_json_pretty()
    }

    /// JSON에서 읽는다.
    ///
    /// - 모양: `{"schema_version": n, "values": {...}}`. `schema_version`이 없으면 지금 버전으로 본다.
    ///   지금보다 큰 버전이면 오류([`SettingsError::NewerSchema`]).
    /// - 모르는 키는 무시하고, 빠진 키는 기본값을 쓴다. 같은 키가 여러 번 나오면 마지막 값을 쓴다.
    /// - 종류가 다르거나 범위를 벗어난 값은 오류다(정수 칸의 소수, 범위 밖의 수, 수 칸의 글자 등).
    pub fn from_json(v: &Value) -> Result<Settings, SettingsError> {
        if v.as_object().is_none() {
            return Err(SettingsError::NotSettings {
                reason: "맨 바깥이 객체가 아닙니다.",
            });
        }
        if let Some(sv) = v.get("schema_version") {
            let n = sv.as_u64().ok_or(SettingsError::NotSettings {
                reason: "schema_version이 0 이상의 정수가 아닙니다.",
            })?;
            if n > u64::from(SCHEMA_VERSION) {
                return Err(SettingsError::NewerSchema {
                    found: n,
                    supported: SCHEMA_VERSION,
                });
            }
        }
        let values =
            v.get("values")
                .and_then(Value::as_object)
                .ok_or(SettingsError::NotSettings {
                    reason: "values 객체가 없습니다.",
                })?;
        let mut s = Settings::default();
        for (key, val) in values {
            if key == "checkpoint_sha256" {
                let id = val.as_str().filter(|s| s.len() == 64 && s.bytes().all(|b| b.is_ascii_hexdigit()))
                    .ok_or(SettingsError::NotSettings { reason: "가중치 SHA-256 값이 올바르지 않습니다." })?;
                s.checkpoint_sha256 = Some(id.to_owned());
                continue;
            }
            let Some(def) = find_def(key) else {
                continue;
            };
            let value = value_from_json(def, val)?;
            check_value(def, value)?;
            (def.set)(&mut s, value);
        }
        Ok(s)
    }

    /// JSON 글자에서 읽는다. 규칙은 [`Settings::from_json`]과 같다.
    pub fn from_json_str(text: &str) -> Result<Settings, SettingsError> {
        Settings::from_json(&Value::parse(text)?)
    }

    /// 두 설정의 차이 목록(설정 표 순서). 실수는 비트가 같으면 같은 값이다(`-0`과 `0`은 같다).
    pub fn diff(&self, other: &Settings) -> Vec<SettingChange> {
        DEFS.iter()
            .filter_map(|def| {
                let before = (def.get)(self);
                let after = (def.get)(other);
                if same_value(before, after) {
                    None
                } else {
                    Some(SettingChange {
                        key: def.key,
                        name: def.name,
                        before,
                        after,
                        before_display: before.display(),
                        after_display: after.display(),
                    })
                }
            })
            .collect()
    }

    /// 설정의 지문(16진수 32글자). 값이 모두 같으면 같은 글자이고, 하나라도 다르면 (사실상) 다른 글자다.
    /// 스키마 버전도 들어간다. 캐시 열쇠와 설정 버전 표시에 쓴다.
    pub fn fingerprint(&self) -> String {
        let mut f = Fingerprinter::new();
        if let Some(id) = &self.checkpoint_sha256 {
            f.str("checkpoint_sha256").str(id);
        }
        f.str("pg_pipeline.settings").u64(u64::from(SCHEMA_VERSION));
        for def in DEFS {
            // Canny 설정의 지문은 검출 방법을 추가하기 전 버전과 같게 유지한다.
            if (def.key == "edge_method" && self.edge_method == EdgeMethod::Canny)
                || (def.key == "enhance_weak_steps" && !self.enhance_weak_steps)
            {
                continue;
            }
            f.str(def.key);
            hash_value(&mut f, (def.get)(self));
        }
        f.finish()
    }

    /// Canny에 실제로 쓸 두 문턱 `(low, high)`.
    ///
    /// 규칙: 경계 민감도로 두 문턱을 정한 뒤, `canny_low`·`canny_high` 가운데 지정한 것은 그 값으로 바꾼다.
    /// `low > high`가 되면 Canny가 OpenCV처럼 둘을 맞바꿔 쓴다.
    pub fn canny_thresholds(&self) -> Result<(f64, f64), SettingsError> {
        let (low, high) = thresholds_from_sensitivity(self.edge_sensitivity).map_err(|_| {
            SettingsError::OutOfRange {
                key: "edge_sensitivity",
                name: "경계 민감도",
                value: self.edge_sensitivity,
                min: 0.0,
                max: 100.0,
            }
        })?;
        Ok((
            self.canny_low.unwrap_or(low),
            self.canny_high.unwrap_or(high),
        ))
    }

    /// 영상 크기에서 CLAHE 타일 수 `(가로, 세로)`를 정한다.
    ///
    /// 규칙: 방향마다 `round(영상 길이 / clahe_tile_px)`(반은 올림)를 1~[`MAX_CLAHE_TILES_PER_DIR`]로 자른다.
    /// 예: 3072x2048, 타일 256화소 -> 12 x 8. 타일 크기가 0이면 1로 본다.
    pub fn clahe_tiles(&self, w: usize, h: usize) -> (u32, u32) {
        let t = self.clahe_tile_px.max(1) as usize;
        let count = |len: usize| -> u32 {
            let n = len.saturating_add(t / 2) / t;
            n.clamp(1, MAX_CLAHE_TILES_PER_DIR as usize) as u32
        };
        (count(w), count(h))
    }

    /// 줄무늬 줄이기 설정. 세기가 0이면 `None`(S1을 건너뛴다). 추정 방법은 중앙값 방식으로 고정이다.
    pub fn destripe_params(&self) -> Option<DestripeParams> {
        if self.destripe_strength > 0.0 {
            Some(DestripeParams {
                strength: self.destripe_strength as f32,
                max_stripe_width: self.stripe_max_width_px,
                min_stripe_length: self.stripe_min_length_px,
                method: DestripeMethod::Median,
            })
        } else {
            None
        }
    }

    /// 영역 나누기 설정(`pg_segment::segment_grains`).
    pub fn segment_params(&self) -> SegmentParams {
        SegmentParams {
            edge_dilate: self.edge_dilate,
            seed_h: self.seed_depth as f32,
            min_area_px: self.min_grain_area_px,
            merge_weak: self.merge_weak,
            weak_contrast: self.weak_contrast as f32,
            weak_support: self.weak_support as f32,
            keep_twin_bands: self.keep_twin_bands,
            twin_min_contrast: self.twin_min_contrast as f32,
            tiny_area_px: self.twin_min_area_px,
            edge_margin: self.edge_margin_px,
            flat_contrast: self.flat_contrast as f32,
            rough_factor: self.rough_factor as f32,
            min_area_rel: (self.min_grain_area_pct / 100.0) as f32,
            contrast_scale: 1.0,
            faint_area_factor: self.faint_area_factor as f32,
            faint_contrast: 0.0,
        }
    }

    /// 영역 나누기 설정에 대비 배수를 넣은 것. 대비 맞춤이 꺼져 있으면 배수는 1이다.
    /// `factor`는 [`crate::threshold_unit`]이 낸 문턱 단위, `noise_dn`은 영상에서 잰 잡음 σ([`crate::estimate_noise_dn`])다.
    /// 잡음은 흐린 조각 정리의 밝기 차 문턱이 된다(잴 수 없었으면 그 규칙을 쓰지 않는다).
    pub fn segment_params_scaled(&self, factor: f64, noise_dn: Option<f64>) -> SegmentParams {
        let scale = if self.contrast_adapt && factor.is_finite() && factor > 0.0 {
            factor as f32
        } else {
            1.0
        };
        let faint = noise_dn
            .filter(|v| v.is_finite() && *v > 0.0)
            .map_or(0.0, |v| v.min(255.0) as f32);
        SegmentParams {
            contrast_scale: scale,
            faint_contrast: faint,
            ..self.segment_params()
        }
    }
}

fn same_value(a: SettingValue, b: SettingValue) -> bool {
    let num = |x: f64, y: f64| x == y || (x.is_nan() && y.is_nan()) || x.to_bits() == y.to_bits();
    match (a, b) {
        (SettingValue::EdgeMethod(x), SettingValue::EdgeMethod(y)) => x == y,
        (SettingValue::Bool(x), SettingValue::Bool(y)) => x == y,
        (SettingValue::Int(x), SettingValue::Int(y)) => x == y,
        (SettingValue::Num(x), SettingValue::Num(y)) => num(x, y),
        (SettingValue::OptNum(None), SettingValue::OptNum(None)) => true,
        (SettingValue::OptNum(Some(x)), SettingValue::OptNum(Some(y))) => num(x, y),
        _ => false,
    }
}

fn hash_value(f: &mut Fingerprinter, v: SettingValue) {
    match v {
        SettingValue::EdgeMethod(m) => { f.str(m.id()); }
        SettingValue::Bool(b) => {
            f.bool(b);
        }
        SettingValue::Int(i) => {
            f.u64(u64::from(i));
        }
        SettingValue::Num(x) => {
            f.f64(x);
        }
        SettingValue::OptNum(x) => {
            f.opt_f64(x);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn table_has_core_settings_and_unique_keys() {
        let table = Settings::describe();
        let core: Vec<&str> = table
            .iter()
            .filter(|i| i.tier == Tier::Core)
            .map(|i| i.key)
            .collect();
        assert_eq!(
            core,
            vec![
                "auto_cu_roi",
                "denoise_h",
                "edge_sensitivity",
                "min_grain_area_px",
                "merge_weak",
                "destripe_strength"
            ]
        );
        let mut keys = Settings::keys();
        let n = keys.len();
        keys.sort_unstable();
        keys.dedup();
        assert_eq!(keys.len(), n, "키가 겹친다");
        for info in &table {
            assert!(info.min <= info.max, "{}", info.key);
            assert!(
                info.name.chars().any(|c| ('가'..='힣').contains(&c)),
                "{}",
                info.key
            );
            assert!(!info.description.is_empty());
        }
        Settings::default().validate().unwrap();
    }

    #[test]
    fn every_default_passes_its_own_range_check() {
        let d = Settings::default();
        for def in DEFS {
            assert_eq!(check_value(def, (def.get)(&d)), Ok(()), "{}", def.key);
        }
    }

    #[test]
    fn json_round_trip_and_lenient_reading() {
        let s = Settings {
            denoise_h: 12.5,
            canny_high: Some(90.0),
            merge_weak: false,
            lines_per_dir: 100,
            ..Settings::default()
        };
        let text = s.to_json_string();
        let back = Settings::from_json_str(&text).unwrap();
        assert_eq!(back, s);
        assert_eq!(back.fingerprint(), s.fingerprint());

        // 모르는 키는 무시, 빠진 키는 기본값.
        let t = r#"{"schema_version": 1, "values": {"future_key": 3, "denoise_h": 4}}"#;
        let r = Settings::from_json_str(t).unwrap();
        let expect = Settings {
            denoise_h: 4.0,
            ..Settings::default()
        };
        assert_eq!(r, expect);
        // 버전이 없어도 읽는다.
        assert!(Settings::from_json_str(r#"{"values": {}}"#).is_ok());
    }

    #[test]
    fn json_rejects_bad_values() {
        let bad = [
            r#"{"values": {"denoise_h": 51}}"#,
            r#"{"values": {"denoise_h": -1}}"#,
            r#"{"values": {"lines_per_dir": 2.5}}"#,
            r#"{"values": {"lines_per_dir": 0}}"#,
            r#"{"values": {"merge_weak": 1}}"#,
            r#"{"values": {"edge_sensitivity": "high"}}"#,
            r#"{"values": {"canny_low": 5000}}"#,
            r#"{"values": {"edge_dilate": 4}}"#,
            r#"{"schema_version": 99, "values": {}}"#,
            r#"[1, 2]"#,
            r#"{"schema_version": 1}"#,
            r#"{"values": "#,
        ];
        for t in bad {
            assert!(Settings::from_json_str(t).is_err(), "{t}");
        }
        // 자동(null)은 받는다.
        let s = Settings::from_json_str(r#"{"values": {"canny_low": null, "canny_high": 80}}"#)
            .unwrap();
        assert_eq!((s.canny_low, s.canny_high), (None, Some(80.0)));
    }

    #[test]
    fn set_checks_kind_and_range() {
        let mut s = Settings::default();
        assert!(s.set("denoise_h", SettingValue::Num(10.0)).is_ok());
        assert_eq!(s.denoise_h, 10.0);
        assert!(matches!(
            s.set("denoise_h", SettingValue::Num(f64::NAN)),
            Err(SettingsError::OutOfRange { .. })
        ));
        assert!(matches!(
            s.set("denoise_h", SettingValue::Int(3)),
            Err(SettingsError::WrongType { .. })
        ));
        assert!(matches!(
            s.set("nope", SettingValue::Bool(true)),
            Err(SettingsError::UnknownKey { .. })
        ));
        assert_eq!(s.denoise_h, 10.0);
        assert_eq!(s.get("merge_weak"), Some(SettingValue::Bool(true)));
        s.denoise_h = f64::INFINITY;
        assert!(s.validate().is_err());
    }

    #[test]
    fn diff_and_fingerprint() {
        let a = Settings::default();
        let mut b = a.clone();
        assert!(a.diff(&b).is_empty());
        assert_eq!(a.fingerprint(), b.fingerprint());
        b.edge_sensitivity = 35.0;
        b.canny_low = Some(30.0);
        let d = a.diff(&b);
        assert_eq!(d.len(), 2);
        assert_eq!(d[0].key, "edge_sensitivity");
        assert_eq!(d[0].before_display, "40");
        assert_eq!(d[0].after_display, "35");
        assert_eq!(d[1].before_display, "자동");
        assert_eq!(d[1].after_display, "30");
        assert_ne!(a.fingerprint(), b.fingerprint());
        // -0과 0은 같은 값이다.
        let mut zero = a.clone();
        zero.destripe_strength = 0.0;
        let mut c = a.clone();
        c.destripe_strength = -0.0;
        assert_eq!(c.fingerprint(), zero.fingerprint());
        assert!(zero.diff(&c).is_empty());
    }

    #[test]
    fn auto_cu_roi_is_a_core_switch_that_round_trips() {
        // 기본은 끔(지금까지처럼 pad를 찾는다). 맨 앞 핵심 설정이고 켬/끔 값이다.
        let d = Settings::default();
        assert!(!d.auto_cu_roi);
        let info = &Settings::describe()[0];
        assert_eq!(info.key, "auto_cu_roi");
        assert_eq!((info.kind, info.tier), (SettingKind::Bool, Tier::Core));
        assert_eq!(info.default, SettingValue::Bool(false));
        assert!(info.name.contains("Cu 자동 ROI"));
        // set·diff·지문·JSON에 들어간다.
        let mut on = d.clone();
        on.set("auto_cu_roi", SettingValue::Bool(true)).unwrap();
        assert!(on.auto_cu_roi);
        assert_ne!(on.fingerprint(), d.fingerprint());
        let ch = d.diff(&on);
        assert_eq!(ch.len(), 1);
        assert_eq!(
            (
                ch[0].key,
                ch[0].before_display.as_str(),
                ch[0].after_display.as_str()
            ),
            ("auto_cu_roi", "끔", "켬")
        );
        let back = Settings::from_json_str(&on.to_json_string()).unwrap();
        assert_eq!(back, on);
        assert!(on.to_json_string().contains("\"auto_cu_roi\": true"));
        // 이 키가 없는 예전 파일(합격 설정 등)은 끔으로 읽는다. 종류가 틀리면 오류.
        let old = Settings::from_json_str(r#"{"schema_version": 1, "values": {"denoise_h": 9}}"#)
            .unwrap();
        assert!(!old.auto_cu_roi);
        assert!(Settings::from_json_str(r#"{"values": {"auto_cu_roi": 1}}"#).is_err());
        // 분석 단계가 쓰는 값(영역 나누기 등)은 바뀌지 않는다.
        assert_eq!(on.segment_params(), d.segment_params());
    }

    #[test]
    fn derived_parameters() {
        let s = Settings::default();
        assert_eq!(s.clahe_tiles(3072, 2048), (12, 8));
        assert_eq!(s.clahe_tiles(100, 10), (1, 1));
        let mut t = s.clone();
        t.clahe_tile_px = 8;
        assert_eq!(t.clahe_tiles(32_768, 32_768), (256, 256));
        let (low, high) = s.canny_thresholds().unwrap();
        assert!(low < high);
        let mut u = s.clone();
        u.canny_high = Some(100.0);
        assert_eq!(u.canny_thresholds().unwrap(), (low, 100.0));
        u.destripe_strength = 0.0;
        assert!(u.destripe_params().is_none());
        u.destripe_strength = 0.5;
        assert_eq!(u.destripe_params().unwrap().strength, 0.5);
        // 영역 나누기 설정은 `pg_segment`의 기본값에 상대 최소 넓이와 흐린 조각 넓이 배수를 더한 것이다.
        let expect = SegmentParams {
            min_area_rel: (s.min_grain_area_pct / 100.0) as f32,
            faint_area_factor: 3.0,
            ..SegmentParams::default()
        };
        assert_eq!(s.segment_params(), expect);
        // 문턱 단위와 잰 잡음은 영상에서 재어 넣는다. 대비 맞춤을 끄면 단위는 1이다.
        let scaled = s.segment_params_scaled(0.6, Some(5.0));
        assert_eq!((scaled.contrast_scale, scaled.faint_contrast), (0.6, 5.0));
        let off = Settings {
            contrast_adapt: false,
            ..Settings::default()
        };
        assert_eq!(off.segment_params_scaled(0.6, None).contrast_scale, 1.0);
        assert_eq!(off.segment_params_scaled(0.6, None).faint_contrast, 0.0);
        // f32 기본값이 10진수 그대로 넘어온다(0.35가 0.3499999940395355가 되지 않는다).
        assert_eq!(s.weak_support, 0.35);
        assert!(s.to_json_string().contains("\"weak_support\": 0.35,"));
    }

    #[test]
    fn effective_denoise_h_follows_measured_noise() {
        let mut s = Settings {
            denoise_h: 10.0,
            denoise_adapt: 1.0,
            ..Settings::default()
        };
        // 잴 수 없으면 그대로, 기준 잡음이면 그대로, 잡음에 비례.
        assert_eq!(s.effective_denoise_h(None), 10.0);
        assert_eq!(s.effective_denoise_h(Some(f64::NAN)), 10.0);
        assert!((s.effective_denoise_h(Some(NOISE_REF_DN)) - 10.0).abs() < 1e-12);
        assert!((s.effective_denoise_h(Some(2.0 * NOISE_REF_DN)) - 20.0).abs() < 1e-9);
        assert!((s.effective_denoise_h(Some(0.5 * NOISE_REF_DN)) - 5.0).abs() < 1e-9);
        // 배수와 결과는 범위 안으로 자른다.
        assert!((s.effective_denoise_h(Some(0.0)) - 10.0 * DENOISE_ADAPT_RANGE.0).abs() < 1e-9);
        s.denoise_h = 5.0;
        assert!((s.effective_denoise_h(Some(1e9)) - 5.0 * DENOISE_ADAPT_RANGE.1).abs() < 1e-9);
        s.denoise_h = 40.0;
        assert_eq!(s.effective_denoise_h(Some(1e9)), DENOISE_H_MAX);
        // 지수 0이면 쓰지 않는다.
        s.denoise_adapt = 0.0;
        assert_eq!(s.effective_denoise_h(Some(40.0)), 40.0);
        // 잡음이 클수록 세기가 줄지 않는다.
        s.denoise_adapt = 1.5;
        s.denoise_h = 8.0;
        let mut last = 0.0;
        for k in 0..200 {
            let h = s.effective_denoise_h(Some(k as f64 * 0.25));
            assert!(h >= last && h.is_finite());
            last = h;
        }
    }
}
