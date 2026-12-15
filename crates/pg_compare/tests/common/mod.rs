//! 시험에서 함께 쓰는 자료: tools/gen_compare_reference.py가 만든 시험 자료를 입력 자료형으로 바꾼다.

#![allow(dead_code)]

#[allow(
    dead_code,
    clippy::approx_constant,
    clippy::excessive_precision,
    clippy::unreadable_literal
)]
pub mod refdata {
    include!("../fixtures/reference_values.rs");
}

use pg_compare::{
    BondLineSource, Case, CompareOptions, DieMarks, DieResult, GroupKey, Intercepts, PairResult,
    Position,
};

pub fn case_of(n: u8) -> Case {
    if n == 1 { Case::One } else { Case::Two }
}

pub fn pos_of(s: &str) -> Position {
    match s {
        "single" => Position::Single,
        "upper" => Position::Upper,
        _ => Position::Lower,
    }
}

/// 기준값 자료의 이미지별 결과.
pub fn dies() -> Vec<DieResult> {
    refdata::DIES
        .iter()
        .map(|r| DieResult {
            image_id: r.id.to_string(),
            condition: r.cond.to_string(),
            case: case_of(r.case),
            position: pos_of(r.pos),
            intercepts: Intercepts {
                combined_nm: r.comb,
                horizontal_nm: r.h,
                vertical_nm: r.v,
            },
            mean_ecd_nm: r.ecd,
            area_weighted_ecd_nm: None,
            grain_count: r.grains,
            intercept_count: r.icount,
            pixel_size_nm: r.px,
            exclusion: r.excl.map(str::to_string),
            marks: DieMarks {
                pad_edited: r.pad_edited,
                bond_line_manual: r.line_manual,
                ..DieMarks::default()
            },
        })
        .collect()
}

/// 기준값 자료의 접합 쌍 결과(모두 CASE 1).
pub fn pairs() -> Vec<PairResult> {
    refdata::PAIRS
        .iter()
        .map(|p| PairResult {
            image_id: p.id.to_string(),
            condition: p.cond.to_string(),
            case: Case::One,
            bridge_length_nm: p.bridge,
            overlap_length_nm: p.overlap,
            depth_sum_nm: p.depth_sum,
            depth_count: p.depth_n,
            upper_ecd_sum_nm: p.up_sum,
            upper_ecd_count: p.up_n,
            lower_ecd_sum_nm: p.lo_sum,
            lower_ecd_count: p.lo_n,
            bond_line: match p.line {
                "manual" => BondLineSource::Manual,
                "confirmed" => BondLineSource::Confirmed,
                _ => BondLineSource::Auto,
            },
            exclusion: p.excl.map(str::to_string),
        })
        .collect()
}

/// 기준값 스크립트와 같은 비교 설정.
pub fn options() -> CompareOptions {
    CompareOptions {
        condition_order: vec!["A".into(), "B".into(), "C".into()],
        reference: Some("A".into()),
        group_references: vec![
            (
                GroupKey {
                    case: Case::One,
                    position: Position::Upper,
                },
                "B".into(),
            ),
            (
                GroupKey {
                    case: Case::One,
                    position: Position::Lower,
                },
                "B".into(),
            ),
        ],
        bond_references: vec![(Case::One, "B".into())],
        accepted_pixel_nm: vec![(Case::One, 5.0)],
        ..CompareOptions::default()
    }
}

/// 기준값 하나.
pub fn expected(key: &str) -> Option<f64> {
    refdata::EXPECTED
        .iter()
        .find(|(k, _)| *k == key)
        .map(|&(_, v)| v)
}

/// 상대 오차 1e-9(0 근처는 절대 오차 1e-12) 안에서 같은지.
pub fn close(got: f64, want: f64) -> bool {
    if got == want {
        return true;
    }
    let d = (got - want).abs();
    d <= 1e-12 || d <= 1e-9 * want.abs()
}
