//! 영역 나누기: Canny 경계 지도에서 grain 번호 지도를 만든다.
//!
//! 계획서(`docs/SPEC.md`) "경계 찾는 순서"의 4(영역 나누기: 경계를 반전한 grain 마스크, 거리 변환, 씨앗, watershed)와
//! 5(정리: 약한 경계 합치기, 작은 영역 정리, 쌍정 띠 남기기)를 맡는다. 5는 논문(Kumar 외 2026)에 없는 단계라서
//! 설정으로 끄고 켤 수 있다.
//!
//! # 부품
//!
//! | 함수 | 하는 일 |
//! |---|---|
//! | [`edt_squared`], [`edt()`] | 정확한 유클리드 거리 변환(제곱 거리는 정수) |
//! | [`label_components`] | 4연결·8연결 성분 번호 매기기(래스터 순) |
//! | [`dilate`], [`erode`] | 마스크 팽창·침식(정사각형) |
//! | [`find_seeds`] | 깊이(dynamics)가 `h` 이상인 봉우리를 씨앗으로 고르기 |
//! | [`watershed()`] | 씨앗에서 시작해 높이가 큰 화소부터 채우기(경계선 화소 없음) |
//! | [`fill_unlabeled`] | 번호 없는 화소를 가장 가까운 번호로 채우기 |
//! | [`build_rag`] | 이웃 영역 그래프(넓이, 밝기, 공유 경계 길이, 받침 비율, 경계 근처 밝기 차) |
//! | [`boundary_mask`] | 번호 지도에서 경계 마스크 만들기 |
//! | [`match_boundaries`], [`compare_label_maps`] | 경계 일치도(정밀도·재현율·F1)와 영역 수 차이 |
//! | [`segment_grains`] | 위 부품을 묶은 흐름 함수 |
//!
//! # 약속
//!
//! - 영상 타입과 좌표는 `pg_img`를 따른다. 번호 지도에서 0은 영역 밖이고 grain 번호는 1부터다.
//! - 마스크 입력은 0이 아닌 값을 모두 1로 본다. 마스크 출력은 0 또는 1만 담는다.
//! - 모든 함수는 한 스레드로 돌고, 같은 입력이면 언제나 비트까지 같은 결과를 낸다. 순서에 기대는 곳
//!   (동률 처리, 번호 매기기)은 함수 문서에 규칙을 적었다. 순회 순서가 정해지지 않은 자료 구조는 쓰지 않는다.
//! - 크기가 0인 영상, 크기가 서로 다른 영상, 버퍼 길이가 맞지 않는 영상, 범위를 벗어난 설정값에는
//!   panic하지 않고 [`SegmentError`]를 돌려준다. 한 변이 [`MAX_SIDE`]를 넘는 영상은 받지 않는다.
//! - 외부 crate 없이 표준 라이브러리만 쓴다.

mod boundaries;
mod common;
mod components;
mod edt;
mod eval;
mod fill;
mod morph;
mod order;
mod pipeline;
mod rag;
mod seeds;
#[cfg(test)]
mod testutil;
mod watershed;

pub use boundaries::boundary_mask;
pub use common::{Connectivity, MAX_SIDE, SegmentError};
pub use components::label_components;
pub use edt::{EDT_INF, edt, edt_squared, sqrt_distance};
pub use eval::{BoundaryScore, LabelScore, compare_label_maps, match_boundaries};
pub use fill::{FillOutput, fill_unlabeled, fill_unlabeled_by_intensity};
pub use morph::{dilate, erode};
pub use pipeline::{
    MAX_EDGE_MARGIN, NO_SUPPORT_RATIO, ROUGH_TORTUOSITY, RegionSummary, SegmentOutput,
    SegmentParams, SegmentStats, TWIN_MIN_ASPECT, TWIN_SIDE_MIN_SHARE, segment_grains,
    segment_grains_zoned, segment_grains_observed, segment_grains_with_piece_recovery, BasinObserver,
};
pub use rag::{
    EdgeStat, FAR_DEPTH, FAR_MIN_SAMPLES, FAR_SKIP, NEAR_DEPTH, Rag, RegionStat, build_rag,
};
pub use seeds::{Seed, SeedSet, find_seeds};
pub use watershed::watershed;
