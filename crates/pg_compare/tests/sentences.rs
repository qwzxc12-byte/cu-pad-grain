//! 문장 틀의 갈래마다 한 예씩.

use pg_compare::{
    BondLineSource, BondStatus, Case, CompareOptions, DieResult, GroupKey, ManualImage,
    ManualVerdict, NOT_VERIFIED, PairResult, Position, Sentence, compare, manual_check,
};

fn die(id: &str, cond: &str, v: Option<f64>) -> DieResult {
    let mut d = DieResult::new(id, cond, Case::One, Position::Single, 5.0);
    d.intercepts.combined_nm = v;
    d
}

fn dies(cond: &str, values: &[f64]) -> Vec<DieResult> {
    values
        .iter()
        .enumerate()
        .map(|(i, &v)| die(&format!("{cond}{i}"), cond, Some(v)))
        .collect()
}

fn opts(reference: &str) -> CompareOptions {
    CompareOptions {
        reference: Some(reference.into()),
        ..CompareOptions::default()
    }
}

fn find<'a>(list: &'a [Sentence], code: &str) -> &'a str {
    list.iter()
        .find(|s| s.code == code)
        .map(|s| s.text.as_str())
        .unwrap_or_else(|| panic!("{code} 문장이 없습니다: {list:?}"))
}

#[test]
fn spec_example_difference_sentence() {
    // 기준 A 평균 400, 조건 B 평균 412: 차이 12 nm.
    let mut d = dies("A", &[396.0, 398.0, 400.0, 402.0, 404.0]);
    d.extend(dies("B", &[408.0, 410.0, 412.0, 414.0, 416.0]));
    let r = compare(&d, &[], &opts("A")).unwrap();
    let c = &r.groups[0].comparisons[0];
    assert_eq!(
        find(&c.sentences, "diff"),
        "조건 B의 평균 절편 길이는 기준 A보다 12.0 nm 큽니다(변화율 +3.0%, 참고 수치)."
    );
    let ci = c.combined.ci.unwrap();
    let want = format!(
        "차이의 95% 신뢰구간은 {}~{} nm입니다.",
        pg_compare::format::fixed(ci.lower, 1),
        pg_compare::format::fixed(ci.upper, 1)
    );
    assert_eq!(find(&c.sentences, "diff_ci"), want);
    // 조건 요약 문장.
    let a = &r.groups[0].conditions[0];
    assert!(
        find(&a.sentences, "mean_ci")
            .starts_with("조건 A의 평균 절편 길이는 400 nm입니다(die 5개). 95% 신뢰구간은 ")
    );
    // 작으면 "작습니다".
    let r = compare(&d, &[], &opts("B")).unwrap();
    assert!(
        find(&r.groups[0].comparisons[0].sentences, "diff")
            .contains("기준 B보다 12.0 nm 작습니다(변화율 -2.9%")
    );
}

#[test]
fn difference_contains_zero() {
    let mut d = dies("A", &[380.0, 420.0, 400.0, 390.0, 410.0]);
    d.extend(dies("B", &[385.0, 425.0, 402.0, 392.0, 412.0]));
    let r = compare(&d, &[], &opts("A")).unwrap();
    let c = &r.groups[0].comparisons[0];
    assert_eq!(c.combined.contains_zero, Some(true));
    let t = find(&c.sentences, "diff_ci_contains_zero");
    assert!(
        t.ends_with("로 0을 포함하므로, 차이가 있다고 보기 어렵습니다."),
        "{t}"
    );
}

#[test]
fn same_value_and_single_image_branches() {
    let mut d = dies("A", &[400.0, 410.0, 390.0]);
    d.push(die("b0", "B", Some(400.0)));
    let r = compare(&d, &[], &opts("A")).unwrap();
    let g = &r.groups[0];
    assert_eq!(
        find(&g.comparisons[0].sentences, "diff_same"),
        "조건 B의 평균 절편 길이는 기준 A의 값과 같습니다(차이 0 nm)."
    );
    assert_eq!(
        find(&g.comparisons[0].sentences, "diff_no_ci_single"),
        "조건 B의 이미지가 1장뿐이라 차이의 신뢰구간을 낼 수 없습니다."
    );
    assert_eq!(
        find(&g.conditions[1].sentences, "single_image"),
        "조건 B의 평균 절편 길이는 400 nm입니다(이미지 1장). 이미지가 1장뿐이라 신뢰구간을 낼 수 없습니다."
    );
    // 두 쪽 모두 1장.
    let d = vec![die("a", "A", Some(400.0)), die("b", "B", Some(430.0))];
    let r = compare(&d, &[], &opts("A")).unwrap();
    assert_eq!(
        find(&r.groups[0].comparisons[0].sentences, "diff_no_ci_single"),
        "기준 A, 조건 B 모두의 이미지가 1장뿐이라 차이의 신뢰구간을 낼 수 없습니다."
    );
}

#[test]
fn no_data_missing_and_excluded_branches() {
    let mut d = dies("A", &[400.0, 410.0]);
    d.push(die("b0", "B", None));
    let mut ex = die("b1", "B", Some(420.0));
    ex.exclusion = Some("초점 불량".into());
    d.push(ex);
    let r = compare(&d, &[], &opts("A")).unwrap();
    let b = &r.groups[0].conditions[1];
    assert_eq!(
        find(&b.sentences, "no_data"),
        "조건 B에는 평균 절편 길이를 낸 이미지가 없습니다."
    );
    assert_eq!(
        find(&b.sentences, "missing_values"),
        "평균 절편 길이를 내지 못한(미산출) 이미지 1장은 계산에서 뺐습니다."
    );
    assert_eq!(
        find(&b.sentences, "excluded_images"),
        "비교에서 뺀 이미지 1장은 계산에 넣지 않고 목록에만 남겼습니다."
    );
    assert_eq!(
        find(
            &r.groups[0].comparisons[0].sentences,
            "diff_no_condition_data"
        ),
        "조건 B에 쓸 수 있는 평균 절편 길이가 없어 기준 A 대비 차이를 낼 수 없습니다."
    );
    // 기준에 값이 없을 때.
    let r = compare(&d, &[], &opts("B")).unwrap();
    assert_eq!(
        find(
            &r.groups[0].comparisons[0].sentences,
            "diff_no_reference_data"
        ),
        "기준 B에 쓸 수 있는 평균 절편 길이가 없어 차이를 낼 수 없습니다."
    );
}

#[test]
fn low_precision_branches() {
    let mut d = dies("A", &[300.0, 420.0, 520.0, 380.0]);
    d.extend(dies("B", &[400.0, 402.0, 398.0, 401.0]));
    let r = compare(&d, &[], &opts("B")).unwrap();
    let a = &r.groups[0].conditions[0];
    assert!(a.combined.needs_more_dies);
    let t = find(&a.sentences, "low_precision");
    assert!(
        t.starts_with("상대 정확도가 ") && t.ends_with("로 10%를 넘습니다. die를 더 넣어 주세요."),
        "{t}"
    );
    assert_eq!(
        find(&r.groups[0].comparisons[0].sentences, "diff_low_precision"),
        "조건 A의 상대 정확도가 10%를 넘어 차이를 정밀하게 잴 수 없습니다. die를 더 넣어 주세요."
    );
    // 한계를 50%로 올리면 알리지 않는다.
    let mut o = opts("B");
    o.rel_precision_limit = 0.5;
    let r = compare(&d, &[], &o).unwrap();
    assert!(
        !r.groups[0].conditions[0]
            .sentences
            .iter()
            .any(|s| s.code == "low_precision")
    );
}

#[test]
fn reference_branches() {
    let mut d = dies("A", &[400.0, 410.0]);
    d.extend(dies("B", &[420.0, 430.0]));
    let mut up: Vec<DieResult> = dies("B", &[350.0, 360.0])
        .into_iter()
        .chain(dies("C", &[370.0, 380.0]))
        .map(|mut x| {
            x.image_id.push_str("_u");
            x.position = Position::Upper;
            x
        })
        .collect();
    let mut low: Vec<DieResult> = dies("C", &[300.0, 310.0])
        .into_iter()
        .map(|mut x| {
            x.image_id.push_str("_l");
            x.position = Position::Lower;
            x
        })
        .collect();
    d.append(&mut up);
    d.append(&mut low);
    let r = compare(&d, &[], &opts("A")).unwrap();
    assert_eq!(
        find(&r.groups[0].sentences, "reference_global"),
        "CASE 1 단독 pad 묶음의 기준 조건은 A입니다."
    );
    assert_eq!(
        find(&r.groups[1].sentences, "reference_needed"),
        "CASE 1 위 pad 묶음에는 전체 기준 조건(A)이 없습니다. 이 묶음의 기준을 따로 골라 주세요."
    );
    assert_eq!(
        find(&r.groups[2].sentences, "single_condition"),
        "CASE 1 아래 pad 묶음에는 조건이 하나뿐이라 그 조건의 값만 보입니다."
    );
    assert!(r.groups[2].comparisons.is_empty());
    let mut o = opts("A");
    o.group_references = vec![(
        GroupKey {
            case: Case::One,
            position: Position::Upper,
        },
        "C".into(),
    )];
    let r = compare(&d, &[], &o).unwrap();
    assert_eq!(
        find(&r.groups[1].sentences, "reference_group_choice"),
        "CASE 1 위 pad 묶음의 기준 조건은 이 묶음에서 따로 고른 C입니다."
    );
    assert_eq!(r.groups[1].comparisons[0].condition, "B");
    o.group_references[0].1 = "Z".into();
    let r = compare(&d, &[], &o).unwrap();
    assert_eq!(
        find(&r.groups[1].sentences, "reference_choice_ignored"),
        "이 묶음의 기준으로 고른 조건(Z)이 이 묶음에 없어 쓰지 않았습니다."
    );
    // 전체 기준이 없으면.
    let r = compare(&d, &[], &CompareOptions::default()).unwrap();
    assert_eq!(
        find(&r.groups[0].sentences, "reference_needed"),
        "CASE 1 단독 pad 묶음의 기준 조건이 정해지지 않았습니다. 기준을 골라 주세요."
    );
}

fn pair(id: &str, cond: &str, bridge: f64, depth: (f64, u64)) -> PairResult {
    let mut p = PairResult::new(id, cond, Case::One);
    p.bridge_length_nm = bridge;
    p.overlap_length_nm = 2000.0;
    p.depth_sum_nm = depth.0;
    p.depth_count = depth.1;
    p.upper_ecd_sum_nm = 5000.0;
    p.upper_ecd_count = 10;
    p.lower_ecd_sum_nm = 4800.0;
    p.lower_ecd_count = 10;
    p
}

#[test]
fn bond_branches() {
    let p = vec![
        pair("b1", "B", 700.0, (300.0, 3)),
        pair("b2", "B", 760.0, (200.0, 2)),
        pair("b3", "B", 640.0, (450.0, 4)),
        pair("b4", "B", 720.0, (310.0, 3)),
        // C: 2장, 걸친 grain 없음 -> BIF 신뢰구간 없음, GPD 미산출.
        pair("c1", "C", 0.0, (0.0, 0)),
        pair("c2", "C", 0.0, (0.0, 0)),
        // D: 3장 중 1장만 걸친 grain -> die 하나를 빼면 GPD를 못 냄.
        pair("d1", "D", 300.0, (120.0, 2)),
        pair("d2", "D", 280.0, (0.0, 0)),
        pair("d3", "D", 320.0, (0.0, 0)),
    ];
    let mut o = opts("B");
    o.condition_order = vec!["B".into(), "C".into(), "D".into()];
    let r = compare(&[], &p, &o).unwrap();
    let b = &r.bond[0];
    let (cb, cc, cd) = (&b.conditions[0], &b.conditions[1], &b.conditions[2]);
    let t = find(&cb.sentences, "bif");
    assert!(
        t.starts_with("조건 B의 BIF는 35.3%입니다(die 4개). 95% 신뢰구간은 "),
        "{t}"
    );
    assert!(t.ends_with(NOT_VERIFIED));
    let t = find(&cb.sentences, "gpd");
    // 깊이 1260 / 12 = 105 nm, max(위 500, 아래 480) = 500 -> 0.21.
    assert!(
        t.starts_with("조건 B의 GPD는 0.210입니다(die 4개, 걸친 grain 12개). 95% 신뢰구간은 "),
        "{t}"
    );
    assert!(t.ends_with(NOT_VERIFIED));
    assert_eq!(cc.bif.status, BondStatus::FewDies);
    assert_eq!(
        find(&cc.sentences, "bif_no_ci"),
        format!(
            "조건 C의 BIF는 0.0%입니다(die 2개). 유효 die가 3개보다 적어 신뢰구간을 내지 않았습니다. {NOT_VERIFIED}"
        )
    );
    assert_eq!(cc.gpd.status, BondStatus::NoStraddlers);
    assert_eq!(cc.gpd.estimate, None);
    assert_eq!(
        find(&cc.sentences, "gpd_not_computed"),
        "조건 C에는 접합선에 걸친 grain이 없어 GPD를 내지 않았습니다(미산출, die 2개)."
    );
    assert_eq!(cd.gpd.status, BondStatus::LeaveOneOutUndefined);
    assert!(cd.gpd.estimate.is_some() && cd.gpd.ci.is_none());
    assert!(
        find(&cd.sentences, "gpd_no_ci").contains("die 하나를 빼면 값을 낼 수 없는 경우가 있어")
    );
    assert_eq!(cd.n_dies_straddling, 1);
    // 차이 문장.
    let vs_c = b.comparisons.iter().find(|c| c.condition == "C").unwrap();
    assert!(find(&vs_c.sentences, "bif_diff").contains("기준 B보다 35.3%p 작습니다."));
    assert_eq!(
        find(&vs_c.sentences, "bif_diff_no_ci"),
        "어느 한쪽 조건의 신뢰구간이 없어(유효 die 3개 미만 등) 차이의 신뢰구간을 내지 않았습니다."
    );
    assert_eq!(
        find(&vs_c.sentences, "gpd_diff_unavailable"),
        "조건 C 또는 기준 B의 GPD가 없어 차이를 낼 수 없습니다."
    );
    let vs_d = b.comparisons.iter().find(|c| c.condition == "D").unwrap();
    assert!(find(&vs_d.sentences, "bif_diff").ends_with(NOT_VERIFIED));
    let notices: Vec<&str> = r.notices.iter().map(|n| n.code).collect();
    assert!(notices.contains(&"gpd_not_computed"));
}

#[test]
fn bond_ci_and_clipping_branches() {
    let mut p = vec![
        pair("b1", "B", 700.0, (300.0, 3)),
        pair("b2", "B", 760.0, (200.0, 2)),
        pair("b3", "B", 640.0, (450.0, 4)),
        pair("c1", "C", 100.0, (100.0, 1)),
        pair("c2", "C", 1900.0, (150.0, 2)),
        pair("c3", "C", 50.0, (120.0, 1)),
    ];
    p[5].bond_line = BondLineSource::Manual;
    let r = compare(&[], &p, &opts("B")).unwrap();
    let cc = &r.bond[0].conditions[1];
    // C의 BIF는 흩어짐이 커서 구간 하한이 0 아래로 내려가 잘린다.
    assert!(cc.bif.clipped);
    assert!(find(&cc.sentences, "bif").contains("구간의 끝은 0~100% 범위로 잘랐습니다."));
    assert_eq!(cc.bif.ci.unwrap().lower, 0.0);
    let lines = find(&cc.sentences, "bond_line_counts");
    assert_eq!(
        lines,
        "조건 C의 접합선은 자동 2장, 확인 0장, 수동 1장으로 정했습니다. 사용자가 맞춘 접합선('접합선 수동 지정')으로 계산한 값이 들어 있습니다."
    );
    let cmp = &r.bond[0].comparisons[0];
    let any_ci = cmp
        .sentences
        .iter()
        .any(|s| s.code == "bif_diff_ci" || s.code == "bif_diff_ci_contains_zero");
    assert!(any_ci, "{:?}", cmp.sentences);
}

fn mi(id: &str, a: f64, m: f64, k: u64) -> ManualImage {
    ManualImage {
        image_id: id.into(),
        auto_nm: a,
        manual_nm: m,
        crossings: k,
    }
}

#[test]
fn manual_branches() {
    // 불합격: A는 비가 크게 흩어진다(4%보다 크다).
    let a = [
        mi("a1", 560.0, 500.0, 80),
        mi("a2", 600.0, 500.0, 80),
        mi("a3", 520.0, 500.0, 80),
        mi("a4", 580.0, 500.0, 80),
        mi("a5", 540.0, 500.0, 80),
    ];
    let b = [
        mi("b1", 400.0, 400.0, 90),
        mi("b2", 404.0, 400.0, 90),
        mi("b3", 396.0, 400.0, 90),
    ];
    let r = manual_check("A", &a, "B", &b).unwrap();
    assert_eq!(r.verdict, ManualVerdict::Fail);
    let s = &r.sentences;
    assert!(find(s, "manual_fail").starts_with("불합격입니다. 두 조건의 자동/수동 평균 비 차이(조건 A - 조건 B)는 12.0%p이고, 90% 신뢰구간 "));
    assert!(find(s, "manual_fail").ends_with("가 ±10.0%p를 벗어납니다."));
    // 비 1.12, 1.20, 1.04, 1.16, 1.08: sd = √0.004 = 0.0632, 변동계수 5.6%.
    assert_eq!(
        find(s, "manual_scattered"),
        "조건 A의 자동/수동 비가 이미지 사이에서 5.6% 흩어져 4%보다 큽니다. 이미지를 8~10장으로 늘려 주세요."
    );
    assert_eq!(
        find(s, "manual_ratios"),
        "자동/수동 평균 비는 조건 A 1.12, 조건 B 1.00입니다."
    );
    assert_eq!(
        find(s, "manual_common_bias"),
        "두 조건에 공통인 치우침은 +6.0%입니다. 자동 값이 수동 값보다 평균 6.0% 큽니다. 두 조건에 똑같이 나타나는 치우침은 합격 판정에서 허용합니다."
    );
    assert!(find(s, "manual_condition_diff").starts_with(
        "조건 차이(조건 A - 조건 B)는 수동으로 센 값으로 +100 nm, 같은 시험선의 자동 값으로 +160 nm입니다."
    ));
    // 판정 불가: B가 1장.
    let r = manual_check("A", &a, "B", &b[..1]).unwrap();
    assert_eq!(r.verdict, ManualVerdict::Undetermined);
    assert_eq!(
        find(&r.sentences, "manual_undetermined"),
        "판정할 수 없습니다. 조건마다 이미지가 2장 이상 있어야 합니다(조건 A 5장, 조건 B 1장)."
    );
    // 넣은 순서와 상관없다.
    let mut a2 = a.to_vec();
    a2.reverse();
    assert_eq!(
        manual_check("A", &a2, "B", &b).unwrap(),
        manual_check("A", &a, "B", &b).unwrap()
    );
}

#[test]
fn condition_names_starting_with_condition_word_are_not_repeated() {
    // 폴더 이름이 그대로 조건 이름이 되므로 "조건 A 큰 grain" 같은 이름이 흔하다.
    let mut d = dies("조건 A 큰 grain", &[396.0, 398.0, 400.0, 402.0, 404.0]);
    d.extend(dies("조건 B", &[408.0, 410.0, 412.0, 414.0, 416.0]));
    // 1장짜리 조건으로 '정보' 알림도 만든다.
    d.extend(dies("조건 S", &[420.0]));
    let report = compare(&d, &[], &opts("조건 A 큰 grain")).unwrap();
    let json = report.to_json().to_json();
    assert!(!json.contains("조건 조건"), "{json}");
    let cmp = &report.groups[0].comparisons[0];
    assert!(
        cmp.sentences[0]
            .text
            .starts_with("조건 B의 평균 절편 길이는 기준 조건 A 큰 grain보다"),
        "{:?}",
        cmp.sentences
    );
    // 이름에 '조건'이 없으면 지금처럼 앞에 붙인다.
    let mut d = dies("A", &[396.0, 398.0, 400.0]);
    d.extend(dies("B", &[408.0, 410.0, 412.0]));
    let report = compare(&d, &[], &opts("A")).unwrap();
    assert!(
        report.groups[0].comparisons[0].sentences[0]
            .text
            .starts_with("조건 B의 평균 절편 길이는 기준 A보다")
    );
    // 수동 판정 문장도 같다.
    let a = [mi("a1", 500.0, 500.0, 80), mi("a2", 510.0, 500.0, 80)];
    let b = [mi("b1", 400.0, 400.0, 80), mi("b2", 404.0, 400.0, 80)];
    let r = manual_check("조건 A 큰 grain", &a, "조건 B", &b).unwrap();
    for s in &r.sentences {
        assert!(!s.text.contains("조건 조건"), "{}", s.text);
    }
    assert!(
        find(&r.sentences, "manual_condition_diff")
            .starts_with("조건 차이(조건 A 큰 grain - 조건 B)")
    );
}

#[test]
fn manual_ratio_sentence_uses_same_text_as_table() {
    // 평균 비 0.952와 1.01: 표·화면은 비마다 유효 숫자 3자리로 쓴다. 문장도 같아야 한다.
    let a = [mi("a1", 951.52, 1000.0, 80), mi("a2", 951.52, 1000.0, 80)];
    let b = [mi("b1", 1010.0, 1000.0, 80), mi("b2", 1010.0, 1000.0, 80)];
    let r = manual_check("A", &a, "B", &b).unwrap();
    assert_eq!(
        find(&r.sentences, "manual_ratios"),
        "자동/수동 평균 비는 조건 A 0.952, 조건 B 1.01입니다."
    );
}
