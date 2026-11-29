//! tools/gen_compare_reference.py가 scipy로 계산한 기준값과 견준다.
//!
//! 자료: 조건 3개(A, B, C), 부위 3종(단독, 위, 아래), CASE 2개. 전체 기준 A는 CASE 1 위·아래 묶음에 없어
//! 묶음 기준(B)을 따로 준다. C 단독은 제외 1장을 빼면 1장짜리 조건이고, B 단독에는 미산출 이미지가 있다.
//! 접합 쌍은 B 5장, C 5장(1장 제외, 1장은 걸친 grain 없음)이다.

mod common;

use common::{close, dies, expected, options, pairs, refdata};
use pg_compare::{
    BondStatus, Case, CompareReport, ConditionSummary, ManualImage, ManualVerdict, Position,
    ReferenceState, Stat, StatStatus, compare, manual_check,
};

fn case_code(c: Case) -> &'static str {
    c.code()
}

fn stat_of<'a>(c: &'a ConditionSummary, metric: &str) -> &'a Stat {
    match metric {
        "combined" => &c.combined,
        "horizontal" => &c.horizontal,
        "vertical" => &c.vertical,
        "ecd" => &c.ecd,
        _ => &c.aspect,
    }
}

fn stat_field(s: &Stat, field: &str) -> Option<f64> {
    match field {
        "n" => Some(s.n as f64),
        "mean" => s.mean,
        "sd" => s.sd,
        "lower" => s.ci.map(|c| c.lower),
        "upper" => s.ci.map(|c| c.upper),
        "half_width" => s.ci.map(|c| c.half_width),
        "rel_precision" => s.rel_precision,
        _ => None,
    }
}

/// 기준값 열쇠에 해당하는 계산값.
fn lookup(r: &CompareReport, key: &str) -> Option<f64> {
    let p: Vec<&str> = key.split('/').collect();
    match p.as_slice() {
        ["diff", case, pos, cond, metric, field] => {
            let g = r
                .groups
                .iter()
                .find(|g| case_code(g.key.case) == *case && g.key.position.code() == *pos)?;
            let c = g.comparisons.iter().find(|c| c.condition == *cond)?;
            let d = match *metric {
                "combined" => &c.combined,
                "horizontal" => &c.horizontal,
                "vertical" => &c.vertical,
                _ => &c.ecd,
            };
            match *field {
                "diff" => d.diff,
                "rel_change" => d.rel_change,
                "lower" => d.ci.map(|c| c.lower),
                "upper" => d.ci.map(|c| c.upper),
                "half_width" => d.ci.map(|c| c.half_width),
                _ => None,
            }
        }
        ["bond", case, cond, rest @ ..] => {
            let b = r.bond.iter().find(|b| case_code(b.case) == *case)?;
            let c = b.conditions.iter().find(|c| c.condition == *cond)?;
            match rest {
                ["straddle_grain_count"] => Some(c.straddle_grain_count as f64),
                ["n_dies_straddling"] => Some(c.n_dies_straddling as f64),
                [metric, field] => {
                    let s = if *metric == "bif" { &c.bif } else { &c.gpd };
                    match *field {
                        "estimate" => s.estimate,
                        "n" => Some(s.n_dies as f64),
                        "se" => s.se,
                        "lower" => s.ci.map(|c| c.lower),
                        "upper" => s.ci.map(|c| c.upper),
                        _ => None,
                    }
                }
                _ => None,
            }
        }
        ["bonddiff", case, cond, metric, field] => {
            let b = r.bond.iter().find(|b| case_code(b.case) == *case)?;
            let c = b.comparisons.iter().find(|c| c.condition == *cond)?;
            let d = if *metric == "bif" { &c.bif } else { &c.gpd };
            match *field {
                "diff" => d.diff,
                "lower" => d.ci.map(|c| c.lower),
                "upper" => d.ci.map(|c| c.upper),
                "half_width" => d.ci.map(|c| c.half_width),
                _ => None,
            }
        }
        [case, pos, cond, rest @ ..] if case.starts_with("case") => {
            let g = r
                .groups
                .iter()
                .find(|g| case_code(g.key.case) == *case && g.key.position.code() == *pos)?;
            let c = g.conditions.iter().find(|c| c.condition == *cond)?;
            match rest {
                ["grain_count"] => Some(c.grain_count as f64),
                ["intercept_count"] => Some(c.intercept_count),
                [metric, field] => stat_field(stat_of(c, metric), field),
                _ => None,
            }
        }
        _ => None,
    }
}

#[test]
fn every_reference_value_matches() {
    let r = compare(&dies(), &pairs(), &options()).unwrap();
    let mut checked = 0;
    for &(key, want) in refdata::EXPECTED {
        if key.starts_with("manual/") {
            continue;
        }
        let got = lookup(&r, key).unwrap_or_else(|| panic!("{key}: 값이 없습니다"));
        assert!(close(got, want), "{key}: {got} != {want}");
        checked += 1;
    }
    assert!(checked > 350, "{checked}");
}

#[test]
fn missing_intervals_match_reference() {
    // 기준값에 신뢰구간이 없는 곳(1장짜리)은 계산값에도 없어야 한다.
    let r = compare(&dies(), &pairs(), &options()).unwrap();
    for g in &r.groups {
        for c in &g.conditions {
            for metric in ["combined", "horizontal", "vertical", "ecd", "aspect"] {
                let base = format!(
                    "{}/{}/{}/{metric}",
                    g.key.case.code(),
                    g.key.position.code(),
                    c.condition
                );
                let s = stat_of(c, metric);
                assert_eq!(
                    s.ci.is_some(),
                    expected(&format!("{base}/lower")).is_some(),
                    "{base}"
                );
                assert_eq!(
                    s.mean.is_some(),
                    expected(&format!("{base}/mean")).is_some()
                );
            }
        }
        for c in &g.comparisons {
            let base = format!(
                "diff/{}/{}/{}/combined",
                g.key.case.code(),
                g.key.position.code(),
                c.condition
            );
            assert_eq!(
                c.combined.ci.is_some(),
                expected(&format!("{base}/lower")).is_some(),
                "{base}"
            );
        }
    }
}

#[test]
fn groups_references_and_statuses() {
    let r = compare(&dies(), &pairs(), &options()).unwrap();
    let keys: Vec<(Case, Position)> = r
        .groups
        .iter()
        .map(|g| (g.key.case, g.key.position))
        .collect();
    assert_eq!(
        keys,
        [
            (Case::One, Position::Single),
            (Case::One, Position::Upper),
            (Case::One, Position::Lower),
            (Case::Two, Position::Single),
        ]
    );
    let states: Vec<ReferenceState> = r.groups.iter().map(|g| g.reference.state).collect();
    assert_eq!(
        states,
        [
            ReferenceState::Global,
            ReferenceState::GroupChoice,
            ReferenceState::GroupChoice,
            ReferenceState::Global,
        ]
    );
    let single = &r.groups[0];
    let names: Vec<&str> = single
        .conditions
        .iter()
        .map(|c| c.condition.as_str())
        .collect();
    assert_eq!(names, ["A", "B", "C"]);
    let a = &single.conditions[0];
    assert!(a.is_reference);
    assert_eq!((a.n_images, a.n_manual_edit), (5, 1));
    // a03의 픽셀 5.6은 묶음 중앙값 5.0과 12% 달라 두 검사에 모두 걸린다.
    assert_eq!((a.n_pixel_vs_group, a.n_pixel_vs_accepted), (1, 1));
    let b = &single.conditions[1];
    assert_eq!((b.n_images, b.n_missing, b.combined.n), (6, 1, 5));
    assert_eq!(b.horizontal.n, 6);
    assert_eq!(b.n_pixel_vs_group, 0); // 5.1은 2%라 표시하지 않는다.
    let c = &single.conditions[2];
    assert_eq!((c.n_images, c.n_excluded, c.combined.n), (2, 1, 1));
    assert_eq!(c.combined.status, StatStatus::SingleImage);
    assert_eq!(c.images.len(), 2, "제외한 이미지도 목록에 남는다");
    assert!(!c.images[0].included);
    assert_eq!(c.images[0].exclusion.as_deref(), Some("초점 불량"));
    // 위 pad의 C는 흩어짐이 커서 상대 정확도가 10%를 넘는다.
    let up_c = &r.groups[1].conditions[1];
    assert_eq!(up_c.condition, "C");
    assert_eq!(up_c.combined.status, StatStatus::LowPrecision);
    assert!(up_c.combined.needs_more_dies);
    // 아래 pad B와 C의 차이는 0을 포함한다.
    let low = &r.groups[2].comparisons[0];
    assert_eq!(low.condition, "C");
    assert_eq!(low.combined.contains_zero, Some(true));
    // 접합면 지표.
    assert_eq!(r.bond.len(), 1);
    let bond = &r.bond[0];
    assert_eq!(bond.reference.state, ReferenceState::GroupChoice);
    let bc = &bond.conditions[1];
    assert_eq!(bc.condition, "C");
    assert_eq!((bc.n_images, bc.n_excluded), (5, 1));
    assert_eq!(bc.bif.status, BondStatus::Ok);
    assert_eq!(bc.gpd.status, BondStatus::Ok);
    let bb = &bond.conditions[0];
    assert_eq!(
        (
            bb.line_counts.auto,
            bb.line_counts.confirmed,
            bb.line_counts.manual
        ),
        (3, 1, 1)
    );
}

#[test]
fn needs_choice_without_group_references() {
    let mut o = options();
    o.group_references.clear();
    o.bond_references.clear();
    let r = compare(&dies(), &pairs(), &o).unwrap();
    for g in &r.groups[1..3] {
        assert_eq!(g.reference.state, ReferenceState::NeedsChoice);
        assert!(g.comparisons.is_empty());
        assert!(g.conditions.iter().all(|c| !c.is_reference));
        assert_eq!(g.sentences[0].code, "reference_needed");
        assert!(g.sentences[0].text.contains("전체 기준 조건(A)이 없습니다"));
    }
    assert_eq!(r.bond[0].reference.state, ReferenceState::NeedsChoice);
    assert!(r.bond[0].comparisons.is_empty());
    let need: Vec<_> = r
        .notices
        .iter()
        .filter(|n| n.code == "reference_needed" || n.code == "bond_reference_needed")
        .collect();
    assert_eq!(need.len(), 3);
    // 값 자체는 기준과 상관없이 같다.
    let full = compare(&dies(), &pairs(), &options()).unwrap();
    assert_eq!(
        r.groups[1].conditions[0].combined,
        full.groups[1].conditions[0].combined
    );
}

#[test]
fn manual_check_matches_reference() {
    let to_images = |rows: &[(&str, f64, f64, u64)]| -> Vec<ManualImage> {
        rows.iter()
            .map(|&(id, a, m, k)| ManualImage {
                image_id: id.to_string(),
                auto_nm: a,
                manual_nm: m,
                crossings: k,
            })
            .collect()
    };
    let a = to_images(refdata::MANUAL_A);
    let b = to_images(refdata::MANUAL_B);
    let r = manual_check("A", &a, "B", &b).unwrap();
    let e = |k: &str| expected(&format!("manual/{k}")).unwrap();
    assert!(close(r.a.mean_ratio.unwrap(), e("a/mean_ratio")));
    assert!(close(r.b.mean_ratio.unwrap(), e("b/mean_ratio")));
    assert!(close(r.a.sd.unwrap(), e("a/sd")));
    assert!(close(r.b.cv.unwrap(), e("b/cv")));
    assert!(close(r.ratio_diff.unwrap(), e("ratio_diff")));
    let ci = r.ratio_ci.unwrap();
    assert!(close(ci.lower, e("ratio_lower")));
    assert!(close(ci.upper, e("ratio_upper")));
    assert!(close(r.common_bias.unwrap(), e("common_bias")));
    assert_eq!(r.verdict == ManualVerdict::Pass, e("pass") == 1.0);
    assert!(close(r.manual_diff.diff.unwrap(), e("manual_diff")));
    assert!(close(r.manual_diff.ci.unwrap().lower, e("manual_lower")));
    assert!(close(r.manual_diff.ci.unwrap().upper, e("manual_upper")));
    assert!(close(r.auto_diff.diff.unwrap(), e("auto_diff")));
    assert!(close(r.auto_diff.ci.unwrap().upper, e("auto_upper")));
    // 교차점 49개(m_a3)와 50개(m_b4)는 50개 이하로 표시한다.
    assert_eq!((r.a.n_low_crossings, r.b.n_low_crossings), (1, 1));
    assert!(
        r.a.images
            .iter()
            .find(|x| x.image_id == "m_a3")
            .unwrap()
            .low_crossings
    );
    assert!(
        r.b.images
            .iter()
            .find(|x| x.image_id == "m_b4")
            .unwrap()
            .low_crossings
    );
    assert!(
        !r.b.images
            .iter()
            .find(|x| x.image_id == "m_b1")
            .unwrap()
            .low_crossings
    );
    let codes: Vec<&str> = r.sentences.iter().map(|s| s.code).collect();
    assert_eq!(codes[0], "manual_pass");
    assert!(codes.contains(&"manual_low_crossings"));
    assert!(codes.contains(&"manual_common_bias"));
    assert!(codes.contains(&"manual_condition_diff"));
    assert!(codes.contains(&"manual_tuned_dies"));
}
