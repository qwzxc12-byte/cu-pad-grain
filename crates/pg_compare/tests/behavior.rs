//! 결정성, 잘못된 입력 거부, 검사·알림, JSON.

mod common;

use common::{dies, options, pairs};
use pg_base::Value;
use pg_base::rng::Rng;
use pg_compare::{
    Case, CompareError, CompareOptions, DieResult, ManualImage, PairResult, Position, compare,
    manual_check,
};

#[test]
fn input_order_does_not_change_anything() {
    let base = compare(&dies(), &pairs(), &options()).unwrap();
    let base_json = base.to_json().to_json();
    for seed in [1_u64, 7, 12345] {
        let mut d = dies();
        let mut p = pairs();
        let mut rng = Rng::new(seed);
        rng.shuffle(&mut d);
        rng.shuffle(&mut p);
        let r = compare(&d, &p, &options()).unwrap();
        assert_eq!(r, base, "seed={seed}");
        assert_eq!(r.to_json().to_json(), base_json, "seed={seed}");
    }
    let mut d = dies();
    d.reverse();
    let mut p = pairs();
    p.reverse();
    assert_eq!(
        compare(&d, &p, &options()).unwrap().to_json().to_json(),
        base_json
    );
    // 같은 입력으로 세 번 돌려도 같다.
    for _ in 0..3 {
        assert_eq!(
            compare(&dies(), &pairs(), &options())
                .unwrap()
                .to_json()
                .to_json(),
            base_json
        );
    }
}

#[test]
fn condition_order_changes_only_the_order() {
    let base = compare(&dies(), &pairs(), &options()).unwrap();
    let mut o = options();
    o.condition_order = vec![
        "C".into(),
        "B".into(),
        "A".into(),
        "없는 조건".into(),
        "C".into(),
    ];
    let r = compare(&dies(), &pairs(), &o).unwrap();
    assert_eq!(r.conditions, ["C", "B", "A"]);
    let names: Vec<&str> = r.groups[0]
        .conditions
        .iter()
        .map(|c| c.condition.as_str())
        .collect();
    assert_eq!(names, ["C", "B", "A"]);
    for (g, gb) in r.groups.iter().zip(&base.groups) {
        for c in &g.conditions {
            let cb = gb
                .conditions
                .iter()
                .find(|x| x.condition == c.condition)
                .unwrap();
            assert_eq!(c, cb);
        }
        for c in &g.comparisons {
            let cb = gb
                .comparisons
                .iter()
                .find(|x| x.condition == c.condition)
                .unwrap();
            assert_eq!(c, cb);
        }
    }
    // 순서를 주지 않으면 이름순(유니코드 순).
    let mut o = options();
    o.condition_order.clear();
    let mut d = dies();
    for x in &mut d {
        x.condition = match x.condition.as_str() {
            "A" => "다".into(),
            "B" => "가".into(),
            _ => "나".into(),
        };
    }
    let mut p = pairs();
    for x in &mut p {
        x.condition = if x.condition == "B" {
            "가".into()
        } else {
            "나".into()
        };
    }
    o.reference = Some("다".into());
    o.group_references.clear();
    o.bond_references.clear();
    let r = compare(&d, &p, &o).unwrap();
    assert_eq!(r.conditions, ["가", "나", "다"]);
}

fn one(id: &str, cond: &str, v: f64) -> DieResult {
    let mut d = DieResult::new(id, cond, Case::One, Position::Single, 5.0);
    d.intercepts.combined_nm = Some(v);
    d
}

/// 이미지별 결과의 한 필드를 바꾸는 함수.
type DieEdit = Box<dyn Fn(&mut DieResult)>;
/// 접합 쌍 결과의 한 필드를 바꾸는 함수.
type PairEdit = Box<dyn Fn(&mut PairResult)>;

#[test]
fn area_weighting_is_within_each_die_not_between_dies() {
    let mut rows = vec![one("d1", "A", 1.0), one("d2", "A", 2.0),
                        one("d3", "B", 3.0), one("d4", "B", 4.0), one("d5", "A", 5.0)];
    for (d, (count, value)) in rows.iter_mut().zip([(1, 10.0), (100, 30.0), (1, 5.0), (2, 15.0)]) {
        d.grain_count = count;
        d.mean_ecd_nm = Some(4.0);
        d.area_weighted_ecd_nm = Some(value);
    }
    let options = CompareOptions { reference: Some("B".into()), ..CompareOptions::default() };
    let result = compare(&rows, &[], &options).unwrap();
    let g = &result.groups[0];
    let a = g.conditions.iter().find(|c| c.condition == "A").unwrap();
    assert_eq!(a.area_weighted_ecd.n, 2);
    assert_eq!(a.area_weighted_ecd.mean, Some(20.0));
    assert!(a.area_weighted_ecd.ci.is_some());
    let diff = &g.comparisons[0];
    assert_eq!(diff.ecd.diff, Some(0.0));
    assert_eq!(diff.area_weighted_ecd.diff, Some(10.0));
    assert!(diff.area_weighted_ecd.ci.is_some());
}

#[test]
fn rejects_non_finite_values() {
    let o = CompareOptions::default();
    let bad_values = [f64::NAN, f64::INFINITY, f64::NEG_INFINITY];
    for &bad in &bad_values {
        let cases: Vec<DieEdit> = vec![
            Box::new(move |d| d.intercepts.combined_nm = Some(bad)),
            Box::new(move |d| d.intercepts.horizontal_nm = Some(bad)),
            Box::new(move |d| d.intercepts.vertical_nm = Some(bad)),
            Box::new(move |d| d.mean_ecd_nm = Some(bad)),
            Box::new(move |d| d.area_weighted_ecd_nm = Some(bad)),
            Box::new(move |d| d.intercept_count = bad),
            Box::new(move |d| d.pixel_size_nm = bad),
        ];
        for (i, f) in cases.iter().enumerate() {
            let mut d = one("x", "A", 400.0);
            f(&mut d);
            let e = compare(&[d], &[], &o).unwrap_err();
            assert!(
                matches!(e, CompareError::InvalidInput { .. }),
                "{bad} #{i}: {e}"
            );
        }
        let pcases: Vec<PairEdit> = vec![
            Box::new(move |p| p.bridge_length_nm = bad),
            Box::new(move |p| p.overlap_length_nm = bad),
            Box::new(move |p| p.depth_sum_nm = bad),
            Box::new(move |p| p.upper_ecd_sum_nm = bad),
            Box::new(move |p| p.lower_ecd_sum_nm = bad),
        ];
        for (i, f) in pcases.iter().enumerate() {
            let mut p = PairResult::new("p", "A", Case::One);
            p.overlap_length_nm = 100.0;
            f(&mut p);
            let e = compare(&[], &[p], &o).unwrap_err();
            assert!(
                matches!(e, CompareError::InvalidInput { .. }),
                "{bad} #{i}: {e}"
            );
        }
        for o2 in [
            CompareOptions {
                conf: bad,
                ..CompareOptions::default()
            },
            CompareOptions {
                rel_precision_limit: bad,
                ..CompareOptions::default()
            },
            CompareOptions {
                pixel_tolerance: bad,
                ..CompareOptions::default()
            },
            CompareOptions {
                accepted_pixel_nm: vec![(Case::One, bad)],
                ..CompareOptions::default()
            },
        ] {
            assert!(matches!(
                compare(&[one("x", "A", 1.0)], &[], &o2),
                Err(CompareError::InvalidOption { .. })
            ));
        }
        let im = |a: f64, m: f64| ManualImage {
            image_id: "m".into(),
            auto_nm: a,
            manual_nm: m,
            crossings: 60,
        };
        assert!(manual_check("A", &[im(bad, 1.0)], "B", &[]).is_err());
        assert!(manual_check("A", &[], "B", &[im(1.0, bad)]).is_err());
    }
}

#[test]
fn rejects_other_bad_input() {
    let o = CompareOptions::default();
    let e = |d: Vec<DieResult>, p: Vec<PairResult>| compare(&d, &p, &o).unwrap_err();
    // 0 이하 길이, 음수 절편 수, 0 픽셀.
    let mut d = one("x", "A", 0.0);
    assert!(matches!(
        e(vec![d.clone()], vec![]),
        CompareError::InvalidInput { .. }
    ));
    d.intercepts.combined_nm = Some(-1.0);
    assert!(matches!(
        e(vec![d], vec![]),
        CompareError::InvalidInput { .. }
    ));
    let mut d = one("x", "A", 400.0);
    d.intercept_count = -1.0;
    assert!(matches!(
        e(vec![d], vec![]),
        CompareError::InvalidInput { .. }
    ));
    let mut d = one("x", "A", 400.0);
    d.pixel_size_nm = 0.0;
    assert!(matches!(
        e(vec![d], vec![]),
        CompareError::InvalidInput { .. }
    ));
    // 빈 이름.
    assert!(matches!(
        e(vec![one("", "A", 1.0)], vec![]),
        CompareError::InvalidInput { .. }
    ));
    assert!(matches!(
        e(vec![one("x", "  ", 1.0)], vec![]),
        CompareError::InvalidInput { .. }
    ));
    // 같은 이미지·위치가 두 번.
    assert!(matches!(
        e(vec![one("x", "A", 1.0), one("x", "A", 2.0)], vec![]),
        CompareError::Duplicate { .. }
    ));
    // 같은 이미지가 다른 조건·CASE로.
    let mut up = one("x", "B", 1.0);
    up.position = Position::Upper;
    assert!(matches!(
        e(vec![one("x", "A", 1.0), up], vec![]),
        CompareError::Inconsistent { .. }
    ));
    let mut p = PairResult::new("x", "A", Case::Two);
    p.overlap_length_nm = 10.0;
    assert!(matches!(
        e(vec![one("x", "A", 1.0)], vec![p]),
        CompareError::Inconsistent { .. }
    ));
    // 겹침이 0인데 다리가 있음, 걸친 수가 0인데 깊이가 있음.
    let mut p = PairResult::new("p", "A", Case::One);
    p.bridge_length_nm = 5.0;
    assert!(matches!(
        e(vec![], vec![p]),
        CompareError::InvalidInput { .. }
    ));
    let mut p = PairResult::new("p", "A", Case::One);
    p.overlap_length_nm = 5.0;
    p.depth_sum_nm = 3.0;
    assert!(matches!(
        e(vec![], vec![p]),
        CompareError::InvalidInput { .. }
    ));
    // 개수 상한.
    let mut d = one("x", "A", 1.0);
    d.grain_count = u64::MAX;
    assert!(matches!(
        e(vec![d], vec![]),
        CompareError::InvalidInput { .. }
    ));
    // 항목 수 상한.
    let many: Vec<DieResult> = (0..=pg_compare::MAX_ITEMS)
        .map(|i| one(&format!("i{i}"), "A", 400.0))
        .collect();
    assert!(matches!(e(many, vec![]), CompareError::TooMany { .. }));
    // 긴 이름.
    let long = "가".repeat(200);
    assert!(matches!(
        e(vec![one("x", &long, 1.0)], vec![]),
        CompareError::InvalidInput { .. }
    ));
    // 설정: 같은 묶음 기준 두 번.
    let key = pg_compare::GroupKey {
        case: Case::One,
        position: Position::Upper,
    };
    let o2 = CompareOptions {
        group_references: vec![(key, "A".into()), (key, "B".into())],
        ..CompareOptions::default()
    };
    assert!(matches!(
        compare(&[one("x", "A", 1.0)], &[], &o2),
        Err(CompareError::InvalidOption { .. })
    ));
    // 오류 문장은 한국어다.
    let msg = e(vec![one("x", "A", -5.0)], vec![]).to_string();
    assert!(msg.contains("0보다 커야 합니다"), "{msg}");
    // 수동 비교: 같은 id 두 번, 빈 조건 이름.
    let im = |id: &str| ManualImage {
        image_id: id.into(),
        auto_nm: 1.0,
        manual_nm: 1.0,
        crossings: 60,
    };
    assert!(matches!(
        manual_check("A", &[im("a"), im("a")], "B", &[]),
        Err(CompareError::Duplicate { .. })
    ));
    assert!(manual_check("", &[im("a")], "B", &[]).is_err());
}

#[test]
fn empty_input_is_fine() {
    let r = compare(&[], &[], &CompareOptions::default()).unwrap();
    assert!(r.groups.is_empty() && r.bond.is_empty() && r.notices.is_empty());
    assert!(!r.checks.mixed_cases);
    let v = Value::parse(&r.to_json().to_json()).unwrap();
    assert_eq!(
        v.get("groups").and_then(Value::as_array).map(|a| a.len()),
        Some(0)
    );
}

#[test]
fn checks_and_notices() {
    let r = compare(&dies(), &pairs(), &options()).unwrap();
    let c = &r.checks;
    assert!(c.mixed_cases);
    assert_eq!(c.case_counts, [(Case::One, 23), (Case::Two, 4)]);
    assert_eq!(c.pixel_vs_group.len(), 1);
    assert_eq!(c.pixel_vs_group[0].image_id, "a03");
    assert!((c.pixel_vs_group[0].rel_diff - 0.12).abs() < 1e-12);
    assert_eq!(c.pixel_vs_accepted.len(), 1);
    let codes: Vec<&str> = r.notices.iter().map(|n| n.code).collect();
    for want in [
        "mixed_cases",
        "no_accepted_pixel",
        "pixel_vs_group",
        "pixel_vs_accepted",
        "missing_values",
        "single_image",
        "low_precision",
        "bond_line_manual",
        "manual_edits",
        "excluded_images",
    ] {
        assert!(codes.contains(&want), "{want}: {codes:?}");
    }
    // (CASE, 조건)별 장수: 위·아래 pad와 접합 쌍은 같은 이미지로 한 번만 센다.
    let cc = |case: Case, name: &str| {
        c.condition_counts
            .iter()
            .find(|x| x.case == case && x.condition == name)
            .unwrap()
    };
    let c1c = cc(Case::One, "C");
    assert_eq!((c1c.n_images, c1c.n_excluded, c1c.n_manual_edit), (7, 2, 0));
    let c1b = cc(Case::One, "B");
    assert_eq!((c1b.n_images, c1b.n_manual_edit), (11, 1));
    let c1a = cc(Case::One, "A");
    assert_eq!(
        (
            c1a.n_manual_edit,
            c1a.n_pixel_vs_group,
            c1a.n_pixel_vs_accepted
        ),
        (1, 1, 1)
    );
    // 허용 비율을 15%로 넓히면 12% 차이는 표시하지 않는다.
    let mut o = options();
    o.pixel_tolerance = 0.15;
    let r = compare(&dies(), &pairs(), &o).unwrap();
    assert!(r.checks.pixel_vs_group.is_empty() && r.checks.pixel_vs_accepted.is_empty());
    // 합격 설정 픽셀 크기가 다르면 그것과도 견준다(묶음 중앙값과는 같아도).
    let mut o = options();
    o.accepted_pixel_nm = vec![(Case::One, 4.0)];
    let r = compare(&dies(), &pairs(), &o).unwrap();
    assert_eq!(r.checks.pixel_vs_group.len(), 1);
    assert!(r.checks.pixel_vs_accepted.len() > 20);
}

#[test]
fn excluded_images_leave_the_calculation_only() {
    let mut d = vec![
        one("a1", "A", 400.0),
        one("a2", "A", 410.0),
        one("a3", "A", 9000.0),
    ];
    d[2].exclusion = Some("pad 인식 실패".into());
    let r = compare(&d, &[], &CompareOptions::default()).unwrap();
    let c = &r.groups[0].conditions[0];
    assert_eq!(c.combined.n, 2);
    assert_eq!(c.combined.mean, Some(405.0));
    assert_eq!(c.images.len(), 3);
    assert_eq!(c.images[2].exclusion.as_deref(), Some("pad 인식 실패"));
    // 제외한 이미지는 픽셀 크기 중앙값에도 들어가지 않고 표시도 받지 않는다.
    let mut d2 = d.clone();
    d2[2].pixel_size_nm = 50.0;
    let r2 = compare(&d2, &[], &CompareOptions::default()).unwrap();
    assert_eq!(r2.groups[0].pixel_median_nm, Some(5.0));
    assert!(r2.checks.pixel_vs_group.is_empty());
}

#[test]
fn json_round_trip_and_shape() {
    let r = compare(&dies(), &pairs(), &options()).unwrap();
    let text = r.to_json().to_json();
    let v = Value::parse(&text).unwrap();
    for key in [
        "options",
        "format_rules",
        "conditions",
        "groups",
        "bond",
        "checks",
        "notices",
    ] {
        assert!(v.get(key).is_some(), "{key}");
    }
    let g0 = v.get("groups").and_then(|g| g.at(0)).unwrap();
    assert_eq!(g0.get("case").and_then(Value::as_str), Some("case1"));
    assert_eq!(g0.get("position").and_then(Value::as_str), Some("single"));
    let a = g0.get("conditions").and_then(|c| c.at(0)).unwrap();
    let mean = a.get("combined_nm").and_then(|s| s.get("mean")).unwrap();
    // 원값과 표시 글자를 함께 낸다.
    let raw = mean.get("value").and_then(Value::as_f64).unwrap();
    assert!((raw - 419.52).abs() < 1e-9);
    assert_eq!(mean.get("text").and_then(Value::as_str), Some("420"));
    assert_eq!(mean.get("unit").and_then(Value::as_str), Some("nm"));
    let ci = a.get("combined_nm").and_then(|s| s.get("ci")).unwrap();
    assert!(ci.get("lower").and_then(|x| x.get("text")).is_some());
    // 문장은 한국어, 키는 영문.
    let s0 = g0.get("sentences").and_then(|s| s.at(0)).unwrap();
    assert_eq!(
        s0.get("code").and_then(Value::as_str),
        Some("reference_global")
    );
    assert!(
        s0.get("text")
            .and_then(Value::as_str)
            .unwrap()
            .contains("기준 조건은 A입니다")
    );
    // BIF·GPD에는 정확도를 확인하지 않았다는 표시가 있다.
    let b = v.get("bond").and_then(|b| b.at(0)).unwrap();
    let bif = b
        .get("conditions")
        .and_then(|c| c.at(0))
        .and_then(|c| c.get("bif"))
        .unwrap();
    assert_eq!(
        bif.get("accuracy_verified").and_then(Value::as_bool),
        Some(false)
    );
    assert_eq!(
        bif.get("estimate")
            .and_then(|e| e.get("unit"))
            .and_then(Value::as_str),
        Some("percent")
    );
}
