//! 대비 맞춤: 같은 장면을 대비만 낮춰 찍은 영상에서도 같은 설정이 같은 뜻을 갖는지, 진단 값과 새 설정 키가
//! 약속대로 움직이는지.

mod common;

use common::{regions_of, synth};
use pg_img::{Gray8, Image};
use pg_pipeline::{
    AnalysisInput, ImageAnalysis, Regions, RunOptions, SettingValue, Settings, analyze_fresh,
};
use pg_synth::{Case, Layout, Preset};

fn analyze_image(image: &Gray8, regions: &Regions, settings: &Settings) -> ImageAnalysis {
    let input = AnalysisInput {
        image,
        regions,
        bond_line: None,
        px_w_nm: 4.0,
        px_h_nm: 4.0,
        settings,
        group_max_px_nm: None,
    };
    analyze_fresh(&input, &mut RunOptions::with_threads(2)).unwrap()
}

/// 밝기를 128을 중심으로 `gain`배 한 영상(잡음도 함께 줄어든다: 장비의 대비 손잡이를 낮춘 것과 같다).
fn scaled(image: &Gray8, gain: f64) -> Gray8 {
    Image {
        w: image.w,
        h: image.h,
        data: image
            .data
            .iter()
            .map(|&v| {
                (128.0 + (f64::from(v) - 128.0) * gain)
                    .round()
                    .clamp(0.0, 255.0) as u8
            })
            .collect(),
    }
}

#[test]
fn halving_the_contrast_keeps_the_result_when_adaptation_is_on() {
    let s = synth(Preset::Clean, Layout::Single, Case::Case1, 5, 512, 344);
    let regions = regions_of(&s);
    let low = scaled(&s.gray8, 0.5);
    let on = Settings::default();
    assert!(on.contrast_adapt);

    let a = analyze_image(&s.gray8, &regions, &on);
    let b = analyze_image(&low, &regions, &on);
    // 잰 퍼짐과 잡음이 절반쯤이 된다.
    let (ca, cb) = (
        a.diagnostics.contrast_dn.unwrap(),
        b.diagnostics.contrast_dn.unwrap(),
    );
    assert!((cb / ca - 0.5).abs() < 0.06, "퍼짐 {ca} -> {cb}");
    // 문턱 단위도 절반쯤이 된다(잡음과 퍼짐의 기하 평균).
    let (ua, ub) = (a.diagnostics.threshold_unit, b.diagnostics.threshold_unit);
    assert!((ub / ua - 0.5).abs() < 0.15, "문턱 단위 {ua} -> {ub}");
    assert!(b.diagnostics.contrast_factor < a.diagnostics.contrast_factor);
    // 영역 수와 평균 절편이 크게 달라지지 않는다.
    let (na, nb) = (f64::from(a.n_regions), f64::from(b.n_regions));
    assert!((nb / na - 1.0).abs() < 0.15, "영역 수 {na} -> {nb}");
    let mean = |r: &ImageAnalysis| {
        r.part(pg_pipeline::PadPart::Single)
            .unwrap()
            .mean_intercept_nm
            .value
            .unwrap()
    };
    assert!((mean(&b) / mean(&a) - 1.0).abs() < 0.10);

    // 끄면 문턱 단위와 대비 배수는 1이고 퍼짐은 재지 않는다.
    let off = Settings {
        contrast_adapt: false,
        ..Settings::default()
    };
    let c = analyze_image(&low, &regions, &off);
    assert_eq!(c.diagnostics.threshold_unit, 1.0);
    assert_eq!(c.diagnostics.contrast_factor, 1.0);
    assert_eq!(c.diagnostics.contrast_dn, None);
}

#[test]
fn diagnostics_are_filled_and_deterministic() {
    let s = synth(Preset::Normal, Layout::Single, Case::Case1, 7, 384, 256);
    let regions = regions_of(&s);
    let settings = Settings::default();
    let a = analyze_image(&s.gray8, &regions, &settings);
    let b = analyze_image(&s.gray8, &regions, &settings);
    assert_eq!(a.diagnostics, b.diagnostics);
    let d = a.diagnostics;
    assert!(d.noise_dn.unwrap() > 1.0 && d.noise_dn.unwrap() < 12.0);
    assert!(d.contrast_dn.unwrap() > 20.0);
    assert!(d.denoise_h > 0.0);
    let e = d.edges;
    assert!(e.core_px > 0 && e.edge_px > 0 && e.boundary_px > 0);
    assert!(e.supported_boundary_px <= e.boundary_px);
    assert!(e.unused_edge_px <= e.edge_px && e.vertical_edge_px <= e.edge_px);
    assert!(e.mixed_px <= e.interior_px && e.interior_px <= e.core_px);
    for r in [
        e.support_ratio(),
        e.unused_ratio(),
        e.vertical_share(),
        e.mixed_share(),
        e.edge_fraction(),
    ] {
        let v = r.unwrap();
        assert!((0.0..=1.0).contains(&v));
    }
    // 안내는 문장이 있고 종류가 겹치지 않는다.
    let hints = d.hints(&settings);
    for (i, h) in hints.iter().enumerate() {
        assert!(!h.message.is_empty() && !h.kind.key().is_empty());
        assert!(hints[..i].iter().all(|o| o.kind != h.kind));
    }
}

#[test]
fn new_keys_round_trip_and_old_json_still_reads() {
    // 새 키가 설정 표와 JSON에 있다.
    let keys = Settings::keys();
    assert!(keys.contains(&"contrast_adapt") && keys.contains(&"faint_area_factor"));
    let mut s = Settings::default();
    s.set("contrast_adapt", SettingValue::Bool(false)).unwrap();
    s.set("faint_area_factor", SettingValue::Num(5.0)).unwrap();
    assert!(s.set("faint_area_factor", SettingValue::Num(0.5)).is_err());
    let back = Settings::from_json_str(&s.to_json_string()).unwrap();
    assert_eq!(back, s);
    assert_eq!(back.fingerprint(), s.fingerprint());
    assert_ne!(s.fingerprint(), Settings::default().fingerprint());

    // 새 키가 없는 예전 JSON은 그대로 읽히고, 없는 키는 기본값이 된다.
    let old = r#"{"schema_version": 1, "values": {"denoise_h": 9, "flat_contrast": 3, "weak_support": 0.35}}"#;
    let r = Settings::from_json_str(old).unwrap();
    assert_eq!(r.flat_contrast, 3.0);
    assert!(r.contrast_adapt);
    assert_eq!(r.faint_area_factor, Settings::default().faint_area_factor);

    // 기본값은 사람이 적는 10진수 그대로 JSON에 나온다(f32를 넓힌 꼬리가 없다).
    let text = Settings::default().to_json_string();
    assert!(text.contains("\"weak_support\": 0.35,"), "{text}");
    assert!(!text.contains("99999") && !text.contains("00000"), "{text}");
}
