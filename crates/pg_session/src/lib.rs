//! 세션 로직: 올린 이미지, 조건(폴더 이름), 시편·분석 선택, ROI 확인, 분석 작업 큐, 결과와 보고서 자료.
//! HTTP와 무관하다.
//!
//! 외부 crate 없이 표준 라이브러리와 이 작업 공간의 crate만 쓴다.
//!
//! # 사용 순서(사용자 동작 하나 = 메서드 하나)
//!
//! | 단계 | 메서드 |
//! |---|---|
//! | 1 입력 ([`Stage::Collect`]) | [`Session::prepare_upload`] + [`Session::add_prepared`] (또는 [`Session::upload`]), [`Session::load_example`], [`Session::remove_image`], [`Session::clear_images`], [`Session::set_setup`], [`Session::set_pixel_size`], [`Session::rename_condition`], [`Session::start_roi`] |
//! | 2 ROI 확인 ([`Stage::Roi`]) | [`Session::set_roi`], [`Session::reset_roi`], [`Session::set_bond`], [`Session::accept_flag`], [`Session::accept_all`], [`Session::exclude`], [`Session::restore`], [`Session::start_analysis`], [`Session::back_to_collect`] |
//! | 3 결과 ([`Stage::Results`]) | [`Session::results`], [`Session::back_to_roi`] |
//! | 4 보고서 | [`Session::set_report_title`], [`Session::report_input`] |
//! | 언제나 | [`Session::view`], [`Session::picture`] |
//!
//! 작업(void 검출과 grain 분석)은 큐로 돈다: [`SessionHandle::spawn_worker`]가 [`Session::take_job`] → [`Job::run`](잠금 밖) →
//! [`Session::finish_job`]을 되풀이한다. 시험에서는 [`Session::run_pending_jobs`]로 같은 스레드에서 돌린다.
//! void 검출은 2 ROI 확인 단계부터, grain 분석은 3 결과 단계에서만 돈다.
//!
//! # 결정성
//!
//! 이미지 id는 내용 지문과 경로의 해시라 올린 순서와 상관없다. 이미지는 id 순서로 저장하고, 조건은 이름순으로 둔다.
//! 시각은 주입한 시계([`Clock`])로만 읽고 기록에만 쓴다. 같은 입력이면 결과 JSON이 같다.

pub mod clock;
pub mod error;
pub mod example;
mod flags;
pub mod folders;
pub mod image;
mod jobs;
pub mod model;
mod plan;
pub mod render;
mod report;
mod results;
mod review;
pub mod session;
pub mod training;
pub mod views;

pub use pg_pipeline::EdgeMethod;
pub use clock::{Clock, FixedClock, SystemClock, Timestamp};
pub use error::{SessionError, SessionResult};
pub use jobs::{Job, JobOutcome, SessionHandle};
pub use model::{Analysis, ContrastProfile, ExclusionReason, FlagCode, SessionLimits, Stage};
pub use render::{Format, Picture};
pub use report::TZ_OFFSET_RANGE_MIN;
pub use session::{PreparedUpload, RoiTruth, Session, SessionConfig};
pub use views::{MEMORY_NOTICE, PictureKind};

#[cfg(test)]
mod tests;
