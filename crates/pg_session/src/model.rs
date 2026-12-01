//! 세션 상태를 이루는 자료형: 단계, 조건, 분석 종류, 표시(flag), 제외 사유.

use pg_input::Case;

use crate::clock::Timestamp;

/// 분석 화면에서 CASE별로 고르는 경계 검출 전 대비 보정.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ContrastProfile {
    #[default]
    Standard,
    Local,
    WeakSteps,
}

impl ContrastProfile {
    pub const ALL: [Self; 3] = [Self::Standard, Self::Local, Self::WeakSteps];

    pub fn id(self) -> &'static str {
        match self {
            Self::Standard => "standard",
            Self::Local => "local_clahe",
            Self::WeakSteps => "weak_steps",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Standard => "기본 CLAHE",
            Self::Local => "작은 타일 CLAHE",
            Self::WeakSteps => "작은 타일 CLAHE + 약한 단차 강조",
        }
    }

    pub fn from_id(id: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|profile| profile.id() == id)
    }

    pub(crate) fn apply(self, settings: &mut pg_pipeline::Settings) {
        if self != Self::Standard {
            settings.clahe_tile_px = 64;
            settings.clahe_clip_limit = 1.0;
            settings.enhance_weak_steps = self == Self::WeakSteps;
        }
    }
}

/// 세션 단계. 화면 단계는 넷(1 입력 → 2 ROI 확인 → 3 결과 → 4 보고서)이고, 4 보고서는 3 결과 단계에서 연다.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Stage {
    /// 1 입력: 이미지 올리기, 시편·분석 고르기, 픽셀 크기 넣기.
    Collect,
    /// 2 ROI 확인: 자동 ROI(분석 2면 접합선·void도)를 보고 틀린 것만 고친다. 분석은 아직 돌지 않는다.
    Roi,
    /// 3 결과(와 4 보고서): 분석을 돌리고 결과를 본다.
    Results,
}

impl Stage {
    /// 영문 코드.
    pub fn code(self) -> &'static str {
        match self {
            Stage::Collect => "collect",
            Stage::Roi => "roi",
            Stage::Results => "results",
        }
    }

    /// 화면에 보일 이름.
    pub fn label(self) -> &'static str {
        match self {
            Stage::Collect => "1 입력",
            Stage::Roi => "2 ROI 확인",
            Stage::Results => "3 결과",
        }
    }
}

/// 분석 종류. CASE 1(접합 pad 단면)은 둘 가운데 하나, CASE 2(FIB 구조물)는 결정 size만.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Analysis {
    /// 분석 1: 결정 size.
    Grain,
    /// 분석 2: joint void + 결정 size(접합선 위아래를 나눠 재고 BIF·GPD·void를 낸다).
    Joint,
}

impl Analysis {
    /// 영문 코드.
    pub fn code(self) -> &'static str {
        match self {
            Analysis::Grain => "grain",
            Analysis::Joint => "joint",
        }
    }

    /// 화면 이름.
    pub fn label(self) -> &'static str {
        match self {
            Analysis::Grain => "결정 size",
            Analysis::Joint => "joint void + 결정 size",
        }
    }

    /// 영문 코드의 역.
    pub fn from_code(code: &str) -> Option<Analysis> {
        [Analysis::Grain, Analysis::Joint]
            .into_iter()
            .find(|a| a.code() == code)
    }

    /// CASE의 기본 분석: CASE 1은 joint void + 결정 size, CASE 2는 결정 size.
    pub fn default_for(case: Case) -> Analysis {
        match case {
            Case::Case1 => Analysis::Joint,
            Case::Case2 => Analysis::Grain,
        }
    }
}

/// 시편 이름(화면·보고서): CASE 1 = 접합 pad 단면, CASE 2 = FIB 구조물.
pub fn specimen_label(case: Case) -> &'static str {
    match case {
        Case::Case1 => "CASE 1 접합 pad",
        Case::Case2 => "CASE 2 FIB 구조물",
    }
}

/// 조건 하나의 시편·분석 선택.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Setup {
    /// 사용자가 고른 CASE(없으면 장비 정보로 자동 판별한 값).
    pub case: Option<Case>,
    /// 장비 정보로 CASE를 알 수 없는 이미지에만 쓰는 CASE(조건의 CASE를 고르지 않았을 때).
    pub missing_case: Option<Case>,
    /// 사용자가 고른 분석(없으면 CASE의 기본값).
    pub analysis: Option<Analysis>,
}

/// 공정 조건 하나(폴더 이름에서 자동으로 만든다).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Condition {
    /// 고정 id(이름의 해시 `f…`).
    pub id: String,
    /// 조건 이름.
    pub name: String,
    /// 시편·분석 선택.
    pub setup: Setup,
}

/// 조건 이름의 최대 글자 수.
pub const MAX_CONDITION_CHARS: usize = 80;
/// 조건 수의 상한.
pub const MAX_CONDITIONS: usize = 100;
/// 폴더 없이 올린 이미지가 들어가는 조건의 이름.
pub const DEFAULT_CONDITION: &str = "기본 조건";

/// 표시(flag) 종류. 사람이 꼭 봐야 하는 것만 둔다.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum FlagCode {
    /// 자동 ROI를 믿기 어렵거나 찾지 못했다.
    RoiCheck,
    /// 분석 2인데 접합선을 자신 있게 찾지 못했다(후보만 있거나 없음).
    BondCheck,
    /// 분석 2의 void 자동 검출을 눈으로 확인해야 한다.
    VoidCheck,
    /// 이 이미지를 분석하지 못했다.
    AnalysisFailed,
}

impl FlagCode {
    /// 모든 종류(화면 순서).
    pub const ALL: [FlagCode; 4] = [
        FlagCode::RoiCheck,
        FlagCode::BondCheck,
        FlagCode::VoidCheck,
        FlagCode::AnalysisFailed,
    ];

    /// 영문 코드.
    pub fn code(self) -> &'static str {
        match self {
            FlagCode::RoiCheck => "roi_check",
            FlagCode::BondCheck => "bond_check",
            FlagCode::VoidCheck => "void_check",
            FlagCode::AnalysisFailed => "analysis_failed",
        }
    }

    /// 화면 이름.
    pub fn label(self) -> &'static str {
        match self {
            FlagCode::RoiCheck => "ROI 확인",
            FlagCode::BondCheck => "접합선 확인",
            FlagCode::VoidCheck => "void 확인",
            FlagCode::AnalysisFailed => "분석 실패",
        }
    }

    /// 영문 코드의 역.
    pub fn from_code(code: &str) -> Option<FlagCode> {
        FlagCode::ALL.into_iter().find(|f| f.code() == code)
    }
}

/// 표시 하나.
#[derive(Debug, Clone, PartialEq)]
pub struct Flag {
    /// 종류.
    pub code: FlagCode,
    /// 이 이미지에 맞춘 한국어 안내(짧게, 다음 행동 중심).
    pub message: String,
    /// 지문: 표시를 정한 자동 값이 바뀌면 달라진다. [맞음]을 누를 때의 지문과 다르면 다시 확인할 목록에 든다.
    pub sig: String,
    /// [맞음](그대로 쓰기)을 누를 수 있는지.
    pub can_accept: bool,
}

/// 제외 사유.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum ExclusionReason {
    /// 사용자가 [이 이미지 빼기]를 눌렀다.
    ByUser,
    /// 자동 ROI가 구조물을 둘 이상 찾았다(한 이미지에 구조물 하나만 분석한다).
    MultipleStructures,
}

impl ExclusionReason {
    /// 영문 코드.
    pub fn code(self) -> &'static str {
        match self {
            ExclusionReason::ByUser => "by_user",
            ExclusionReason::MultipleStructures => "multiple_structures",
        }
    }

    /// 화면·보고서 이름.
    pub fn label(self) -> &'static str {
        match self {
            ExclusionReason::ByUser => "사용자가 뺌",
            ExclusionReason::MultipleStructures => "구조물이 여러 개라 제외",
        }
    }
}

/// 제외 기록.
#[derive(Debug, Clone, PartialEq)]
pub struct Exclusion {
    /// 사유.
    pub reason: ExclusionReason,
    /// 뺀 시각.
    pub at: Timestamp,
}

/// pg_input의 CASE를 pg_compare의 CASE로.
pub fn compare_case(c: Case) -> pg_compare::Case {
    match c {
        Case::Case1 => pg_compare::Case::One,
        Case::Case2 => pg_compare::Case::Two,
    }
}

/// 이미지 수·메모리 상한.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SessionLimits {
    /// 한 세션에 올릴 수 있는 이미지 수.
    pub max_images: usize,
    /// 분석용 영상 화소 수 합의 상한(대략의 메모리 상한: 화소마다 분석 중 10~20바이트를 쓴다).
    pub max_total_pixels: u64,
    /// 파일 하나의 크기 상한(바이트).
    pub max_file_bytes: u64,
    /// 이미지 한 장의 화소 수 상한.
    pub max_image_pixels: u64,
}

impl Default for SessionLimits {
    fn default() -> Self {
        SessionLimits {
            max_images: 300,
            max_total_pixels: 600_000_000,
            max_file_bytes: 1 << 30,
            max_image_pixels: 64_000_000,
        }
    }
}
