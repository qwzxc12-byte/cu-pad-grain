//! 분석 흐름: 분석 설정과, 이미지 한 장을 설정대로 처리하는 단계별 흐름
//! (줄무늬 줄이기 -> 잡음 제거 -> CLAHE -> Canny -> 영역 나누기 -> 측정).
//!
//! 외부 crate 없이 표준 라이브러리와 이 작업 공간의 crate(`pg_base`, `pg_img`, `pg_filter`, `pg_edge`,
//! `pg_segment`, `pg_measure`)만 쓴다. 분석 영역(pad 윤곽)은 찾지 않고 마스크와 접합선으로 받는다.
//!
//! # 모듈
//!
//! - [`settings`]: [`Settings`](핵심: 분석 영역 방식 + 경계 찾기 5개, 고급), 설명 표([`Settings::describe`]), JSON 내보내기·읽기,
//!   차이 목록([`Settings::diff`]), 지문([`Settings::fingerprint`]), 스키마 버전([`SCHEMA_VERSION`]).
//! - [`pipeline`]: [`analyze`]와 단계별 캐시 [`StageCache`], 진행 알림과 취소([`RunOptions`]).
//! - [`measure`]: S6 측정 결과 타입과, 번호 지도 하나를 S6과 똑같이 재는 [`measure_labels`](합성 이미지 참값용).
//! - [`manual`]: 수동 비교(셀 시험선 목록 [`manual_plan`], 누른 위치로 낸 수동 값 [`manual_compare`]).
//! - [`contrast`]: 밝기 퍼짐 어림과 대비 맞춤([`estimate_contrast_dn`], [`contrast_factor`], [`threshold_unit`]).
//! - [`diagnostics`]: 분석 한 번의 진단 값 [`Diagnostics`]와 설정 안내 [`Diagnostics::hints`].
//! - [`regions`]: 분석 영역 [`Regions`]와 부위 [`PadPart`].
//! - [`rle`]: 번호 지도·마스크의 행 단위 run-length 압축 [`RleImage`].
//! - [`fingerprint`]: 결정적인 128비트 지문 [`Fingerprinter`].
//!
//! # 쓰는 법
//!
//! ```no_run
//! use pg_img::{Gray8, Mask};
//! use pg_pipeline::{AnalysisInput, CachePolicy, PadPart, Regions, RunOptions, Settings, StageCache, analyze};
//!
//! # fn demo(image: Gray8, pad: Mask) -> Result<(), pg_pipeline::PipelineError> {
//! let settings = Settings::default();
//! let regions = Regions::new(pad);
//! let input = AnalysisInput {
//!     image: &image,
//!     regions: &regions,
//!     bond_line: None,
//!     px_w_nm: 2.0,
//!     px_h_nm: 2.0,
//!     settings: &settings,
//!     group_max_px_nm: None,
//! };
//! let mut cache = StageCache::new(CachePolicy::default());
//! let result = analyze(&input, &mut cache, &mut RunOptions::with_threads(8))?;
//! let single = result.part(PadPart::Single).unwrap();
//! println!("평균 절편 길이 {:?} nm", single.mean_intercept_nm.value);
//! # Ok(()) }
//! ```
//!
//! # 약속
//!
//! - 좌표: 화소 `(x, y)`는 `[x, x+1) x [y, y+1)`, 중심 `(x+0.5, y+0.5)`. 번호 지도의 0은 영역 밖, grain 번호는 1부터.
//! - CASE 2의 관찰각과 장비에 따른 세로 보정은 호출자가 `px_h_nm`에 미리 곱해 넘긴다. 이 crate는 보정을 더하지 않는다.
//! - 결과는 결정적이다: 같은 입력·설정이면 스레드 수, 캐시 상태, 호출 순서와 상관없이 같은 값이다(걸린 시간만 다르다).
//! - 잘못된 입력에는 panic하지 않고 [`PipelineError`]를 돌려준다.

pub mod contrast;
pub mod diagnostics;
mod edge_method;
mod weak_steps;
pub use edge_method::EdgeMethod;
pub mod error;
pub mod fingerprint;
pub mod manual;
pub mod measure;
pub mod noise;
pub mod pipeline;
mod previews;
pub use previews::{PreviewKind, ProcessPreviews};
pub mod regions;
pub mod rle;
pub mod settings;

pub use contrast::{
    CONTRAST_FACTOR_RANGE, CONTRAST_REF_DN, contrast_factor, estimate_contrast,
    estimate_contrast_dn, stretch_about, threshold_unit,
};
pub use diagnostics::{Diagnostics, EdgeDiagnostics, Hint, HintKind, edge_diagnostics};
pub use error::PipelineError;
pub use fingerprint::Fingerprinter;
pub use manual::{
    LineClicks, ManualLine, ManualPlan, ManualResult, ManualRun, manual_compare, manual_plan,
};
pub use measure::{
    BondResult, GrainInfo, Measurements, Metric, Missing, PartResult, ShallowStraddler,
    effective_min_bridge_nm, measure_labels, part_lines,
};
pub use noise::{
    NOISE_LAG_PX, NOISE_MIN_PAIRS, NOISE_QUANTILE, NoiseEstimate, estimate_noise,
    estimate_noise_dn, noise_at_lag,
};
pub use pipeline::{
    AnalysisInput, CachePolicy, ImageAnalysis, RunOptions, Stage, StageCache, StageReport,
    StageStatus, analyze, analyze_fresh,
};
pub use regions::{MIN_REGION_PX, MIN_REGION_SIDE_PX, PadPart, Regions};
pub use rle::RleImage;
pub use settings::{
    MAX_CLAHE_TILES_PER_DIR, SCHEMA_VERSION, SettingChange, SettingInfo, SettingKind, SettingValue,
    Settings, SettingsError, Tier,
};

/// 접합선 타입(`pg_measure::BondLine`)을 다시 내보낸다.
pub use pg_measure::BondLine;
