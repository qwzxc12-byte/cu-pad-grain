//! 합성 이미지 평가: pg_synth의 답과 분석 결과를 비교해 완료 기준의 수치를 잰다. 실행 파일에는 들어가지 않는 개발·시험용 crate다.
//!
//! 외부 crate 없이 표준 라이브러리와 이 작업 공간의 crate만 쓴다. 담당 에이전트가 채운다.

pub mod bond_truth;
pub mod grain_eval;
pub mod pad_eval;
