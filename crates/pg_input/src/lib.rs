//! 입력 단계: TIFF·PNG·JPEG 바이트를 분석용 8비트 영상으로 바꾸고, 장비 정보로 CASE·축척·세로 보정·CD를 판단한다.
//!
//! 외부 crate 없이 표준 라이브러리와 이 작업 공간의 crate(`pg_base`, `pg_img`, `pg_tiff`, `pg_codec`)만 쓴다.
//! TIFF 구조·화소·장비 정보 읽기와 CASE 잠정 추정·데이터 바 추정은 확인 exe와 같은 `pg_tiff` 코드를 쓴다.
//! PNG·JPEG는 `pg_codec`이 디코드하며 장비 정보가 없으므로 장비 정보 없는 TIFF와 같은 길(CASE·픽셀 크기를 묻기)로 간다.
//!
//! | 모듈 | 내용 |
//! |------|------|
//! | [`format`] | 형식 가리기(TIFF·PNG·JPEG, WebP·GIF 거절), PNG·JPEG 읽기 |
//! | [`load`] | [`load()`]: 쪽 고르기, 회색·8비트 바꾸기, 데이터 바 잘라 내기, 내용 지문 |
//! | [`meta`] | 보고서 자동 채움용 장비 정보 요약, 숫자 값을 가진 키 목록(CD 항목 고르기) |
//! | [`decide`] | [`decide()`]: CASE, 세로 보정(여기서 한 번만), 축척, 스캔 회전, CD, 물어야 할 항목 |
//! | [`batch`] | 묶음 검사: 같은 내용, 화소 크기 차이, CASE 섞임 |
//! | [`json`] | 판단 결과·규칙·사용자 입력을 JSON으로 내보내고 읽기 |
//! | [`sha256`] | SHA-256 직접 구현 |
//!
//! ```
//! use pg_input::{LoadOptions, Overrides, Rules, decide, load};
//! use pg_tiff::sample::{SampleCase, SampleSpec, sample_fei_tiff};
//!
//! let bytes = sample_fei_tiff(&SampleSpec {
//!     case: SampleCase::Case2,
//!     width: 256,
//!     height: 192,
//!     ..SampleSpec::default()
//! });
//! let image = load(&bytes, "조건A/pad_01.tif", &LoadOptions::default()).unwrap();
//! assert_eq!(image.image.h, 192 - image.databar.rows);
//!
//! let decision = decide(&image.meta, &Overrides::default(), &Rules::default());
//! assert_eq!(decision.case.case, Some(pg_input::Case::Case2));
//! let (w, h) = (decision.scale.px_w_nm.unwrap(), decision.scale.px_h_nm.unwrap());
//! assert!((h / w - 1.0 / 52f64.to_radians().sin()).abs() < 1e-12);
//! ```
//!
//! 단위 해석(각도는 라디안, 길이는 미터)과 장비 보정 배율 규칙은 공개 자료 기준의 **잠정**이다. 결과에
//! `provisional`·`needs_check`·`unverified` 같은 표시로 드러내 사용자가 화면에서 확인·수정할 수 있게 한다.

pub mod batch;
pub mod decide;
pub mod error;
pub mod format;
pub mod json;
pub mod load;
pub mod meta;
pub mod sha256;

pub use batch::{
    CaseMix, DuplicateGroup, PixelSizeCheck, PixelSizeFlag, check_case_mix, compare_pixel_sizes,
    find_duplicates,
};
pub use decide::{
    Case, CaseDecision, CaseStatus, CdReading, CdSource, CdUnit, Decision, DeviceAnswer,
    DeviceCorrection, NeededInput, Overrides, Rules, Scale, ScaleStatus, ScanRotation,
    VerticalCorrection, CASE2_VIEW_DEG, case2_vertical_factor, decide, fib_vertical_factor, read_cd,
};
pub use error::InputError;
pub use format::{SourceFormat, detect_format};
pub use load::{
    DatabarBasis, DatabarCut, InputMeta, LoadOptions, LoadedImage, PageSummary, PixelConversion,
    choose_databar, load, read_meta,
};
pub use meta::{MetaItem, MetaSummary, NumericKey, NumericKeys, numeric_keys, summarize};
pub use sha256::{sha256, sha256_hex};
