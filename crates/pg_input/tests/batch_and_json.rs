//! 묶음 검사와 JSON 내보내기·읽기.

mod common;

use common::*;
use pg_base::Value;
use pg_input::{
    Case, CdSource, CdUnit, Decision, DeviceAnswer, LoadOptions, Overrides, Rules, check_case_mix,
    compare_pixel_sizes, decide, find_duplicates, load,
};
use pg_tiff::sample::{SampleCase, sample_fei_tiff};

#[test]
fn same_content_uploaded_twice_is_found() {
    let a = sample_fei_tiff(&spec(SampleCase::Case1));
    let b = sample_fei_tiff(&spec(SampleCase::Case2));
    let opts = LoadOptions::default();
    let la = load(&a, "조건A/pad_01.tif", &opts).unwrap();
    let lb = load(&b, "조건A/pad_02.tif", &opts).unwrap();
    let la2 = load(&a.clone(), "조건B/pad_01.tif", &opts).unwrap();
    assert_eq!(la.fingerprint, la2.fingerprint);
    assert_ne!(la.fingerprint, lb.fingerprint);

    let items = [
        (la.name.as_str(), la.fingerprint.as_str()),
        (lb.name.as_str(), lb.fingerprint.as_str()),
        (la2.name.as_str(), la2.fingerprint.as_str()),
    ];
    let groups = find_duplicates(&items);
    assert_eq!(groups.len(), 1);
    assert_eq!(groups[0].indices, vec![0, 2]);
    assert!(groups[0].message.contains("조건A/pad_01.tif"));
    assert!(groups[0].message.contains("조건B/pad_01.tif"));
    // 대문자 지문도 같은 것으로 본다. 빈 지문은 무시한다.
    let upper = la.fingerprint.to_ascii_uppercase();
    let groups = find_duplicates(&[("x", upper.as_str()), ("y", &la.fingerprint), ("z", "")]);
    assert_eq!(groups[0].indices, vec![0, 1]);
    assert!(find_duplicates(&[("x", "a"), ("y", "b")]).is_empty());
}

#[test]
fn pixel_size_six_percent_off_is_flagged() {
    let base = 3.37;
    let check = compare_pixel_sizes(
        &[Some(base), Some(base), Some(base * 1.06), None],
        None,
        0.05,
    );
    assert_eq!(check.median_nm, Some(base));
    assert_eq!(check.flagged_count, 1);
    assert!(check.items[2].flagged);
    assert!((check.items[2].vs_median.unwrap() - 0.06).abs() < 1e-12);
    assert!(
        check.items[2]
            .message
            .as_ref()
            .unwrap()
            .contains("배율 다름")
    );
    assert!(!check.items[0].flagged);
    assert_eq!(check.items[3].px_nm, None);
    assert!(!check.items[3].flagged);

    // 4%는 표시하지 않는다.
    let check = compare_pixel_sizes(&[Some(base), Some(base * 1.04), Some(base)], None, 0.05);
    assert_eq!(check.flagged_count, 0);

    // 정확히 5%는 표시한다("이상").
    let check = compare_pixel_sizes(&[Some(100.0), Some(105.0), Some(100.0)], None, 0.05);
    assert!(check.items[1].flagged);

    // 합격 설정의 화소 크기와 견준다: 묶음 안에서는 같아도 합격 때와 6% 다르면 모두 표시.
    let check = compare_pixel_sizes(&[Some(base), Some(base)], Some(base * 1.06), 0.05);
    assert_eq!(check.flagged_count, 2);
    assert!(
        check.items[0]
            .message
            .as_ref()
            .unwrap()
            .contains("합격 설정")
    );

    // 짝수 개의 중앙값은 가운데 둘의 평균. 순서와 상관없다.
    let a = compare_pixel_sizes(&[Some(1.0), Some(4.0), Some(2.0), Some(3.0)], None, 0.05);
    let b = compare_pixel_sizes(&[Some(3.0), Some(2.0), Some(4.0), Some(1.0)], None, 0.05);
    assert_eq!(a.median_nm, Some(2.5));
    assert_eq!(a.median_nm, b.median_nm);
    // 잘못된 값은 비교하지 않는다.
    let c = compare_pixel_sizes(&[Some(f64::NAN), Some(-1.0), Some(0.0)], None, f64::NAN);
    assert_eq!(c.median_nm, None);
    assert_eq!(c.ratio, 0.05);
    assert_eq!(c.flagged_count, 0);
}

#[test]
fn case_mix_is_reported() {
    let mix = check_case_mix(&[
        Some(Case::Case1),
        Some(Case::Case2),
        None,
        Some(Case::Case1),
    ]);
    assert_eq!((mix.case1, mix.case2, mix.undecided), (2, 1, 1));
    assert!(mix.mixed);
    assert!(mix.message.unwrap().contains("섞여"));
    let one = check_case_mix(&[Some(Case::Case2), Some(Case::Case2)]);
    assert!(!one.mixed && one.message.is_none());
}

fn roundtrip(d: &Decision) {
    let text = d.to_json().to_json_pretty();
    let parsed = Value::parse(&text).unwrap();
    let back = Decision::from_json(&parsed).unwrap();
    assert_eq!(&back, d, "{text}");
}

#[test]
fn decision_json_roundtrips() {
    let rules = Rules {
        cd_sources: vec![CdSource {
            section: Some("User".to_string()),
            key: "UserText".to_string(),
            marker: Some("CD=".to_string()),
            unit: CdUnit::Auto,
        }],
        ..Rules::default()
    };
    for case in [SampleCase::Case1, SampleCase::Case2] {
        let bytes = sample_fei_tiff(&spec(case));
        let image = load(&bytes, "j.tif", &LoadOptions::default()).unwrap();
        let d = decide(&image.meta, &Overrides::default(), &rules);
        roundtrip(&d);
        let json = d.to_json();
        assert_eq!(json.get("ready").and_then(Value::as_bool), Some(true));
        assert!(json.get("status_line").and_then(Value::as_str).is_some());
        let info = image.to_json();
        assert_eq!(
            info.get("fingerprint").and_then(Value::as_str),
            Some(image.fingerprint.as_str())
        );
        assert!(info.get("meta").and_then(|m| m.get("stage_tilt")).is_some());
    }
    // 장비 정보 없음 + 사용자 입력, 전자빔 제외.
    let bytes = tiff_with(&spec(SampleCase::Case2), None);
    let image = load(&bytes, "k.tif", &LoadOptions::default()).unwrap();
    let o = Overrides {
        case: Some(Case::Case2),
        fib_angle_deg: Some(47.5),
        device_corrected: Some(DeviceAnswer::Unknown),
        pixel_size_nm: Some(4.0),
    };
    roundtrip(&decide(&image.meta, &o, &Rules::default()));
    roundtrip(&decide(
        &image.meta,
        &Overrides::default(),
        &Rules::default(),
    ));
    let bytes = tiff_edited(&spec(SampleCase::Case1), |ini| {
        set_value(ini, "Beam", "IBeam", "EBeam")
    });
    let image = load(&bytes, "e.tif", &LoadOptions::default()).unwrap();
    roundtrip(&decide(&image.meta, &o, &Rules::default()));
}

#[test]
fn rules_and_overrides_json_roundtrip_and_defaults() {
    let rules = Rules {
        fib_angle_deg: 47.5,
        tilt_tolerance_deg: 1.5,
        scan_rotation_tolerance_deg: 3.0,
        pixel_size_ratio: 0.07,
        pixel_aspect_tolerance: 0.02,
        cd_sources: vec![
            CdSource {
                section: None,
                key: "CD".to_string(),
                marker: None,
                unit: CdUnit::Micrometer,
            },
            CdSource {
                section: Some("User".to_string()),
                key: "UserText".to_string(),
                marker: Some("CD=".to_string()),
                unit: CdUnit::Auto,
            },
        ],
    };
    let text = rules.to_json().to_json();
    assert_eq!(Rules::from_json_text(&text).unwrap(), rules);
    assert_eq!(Rules::from_json_text("{}").unwrap(), Rules::default());
    assert_eq!(
        Rules::from_json_text(r#"{"pixel_size_ratio":0.1}"#)
            .unwrap()
            .pixel_size_ratio,
        0.1
    );
    assert!(Rules::from_json_text(r#"{"tilt_tolerance_deg":"2"}"#).is_err());
    assert!(Rules::from_json_text(r#"{"cd_sources":[{"unit":"nm"}]}"#).is_err());
    assert!(Rules::from_json_text(r#"{"cd_sources":[{"key":"CD","unit":"inch"}]}"#).is_err());
    assert!(Rules::from_json_text("[1,2").is_err());
    assert!(Rules::from_json_text("[]").is_err());

    let o = Overrides {
        case: Some(Case::Case1),
        fib_angle_deg: None,
        device_corrected: Some(DeviceAnswer::No),
        pixel_size_nm: Some(3.3),
    };
    assert_eq!(Overrides::from_json(&o.to_json()).unwrap(), o);
    assert_eq!(
        Overrides::from_json(&Value::parse("{}").unwrap()).unwrap(),
        Overrides::default()
    );
    assert!(Overrides::from_json(&Value::parse(r#"{"case":"case3"}"#).unwrap()).is_err());
    assert!(Decision::from_json(&Value::parse("{}").unwrap()).is_err());
}
