//! 합성 TIFF로 읽기와 판단을 확인한다.

mod common;

use common::*;
use pg_input::{
    Case, CaseStatus, CdSource, CdUnit, DatabarBasis, DeviceAnswer, DeviceCorrection, InputError,
    LoadOptions, NeededInput, Overrides, Rules, ScaleStatus, decide, load, numeric_keys, read_meta,
    sha256_hex,
};
use pg_tiff::fei::{CaseGuess, TAG_FEI_HELIOS};
use pg_tiff::sample::{SampleCase, SampleSpec, sample_fei_tiff};

fn inv_sin52() -> f64 {
    1.0 / 52f64.to_radians().sin()
}

fn close(a: f64, b: f64) -> bool {
    (a - b).abs() <= 1e-12 * a.abs().max(b.abs()).max(1.0)
}

fn decide_default(bytes: &[u8]) -> (pg_input::LoadedImage, pg_input::Decision) {
    let image = load(bytes, "시험/pad.tif", &LoadOptions::default()).unwrap();
    let decision = decide(&image.meta, &Overrides::default(), &Rules::default());
    (image, decision)
}

#[test]
fn case1_sample_is_auto_case1_with_square_pixels_and_cut_databar() {
    let spec = spec(SampleCase::Case1);
    let bytes = sample_fei_tiff(&spec);
    let (image, d) = decide_default(&bytes);

    assert_eq!(image.fingerprint, sha256_hex(&bytes));
    assert_eq!(image.fingerprint.len(), 64);
    assert_eq!((image.original_width, image.original_height), (256, 192));
    let bar = spec.databar_height() as usize;
    assert!(bar > 0);
    assert_eq!(image.databar.rows, bar);
    assert_eq!(image.databar.basis, DatabarBasis::MetaAndPixels);
    assert!(!image.databar.needs_check);
    assert_eq!((image.image.w, image.image.h), (256, 192 - bar));
    assert_eq!(image.databar_image.as_ref().map(|b| b.h), Some(bar));
    assert!(!image.pixels.converted_to_8bit);
    assert!(image.pixels.was_palette);
    assert!(!image.pages.first_page_only);
    assert!(image.meta.synthetic_sample);

    assert_eq!(d.case.status, CaseStatus::Auto);
    assert_eq!(d.case.case, Some(Case::Case1));
    assert_eq!(d.case.auto, CaseGuess::Case1);
    assert!((d.case.tilt_deg.unwrap() - 52.0).abs() < 1e-9);
    assert_eq!(d.case.tilt_raw.as_deref(), Some(TILT_52_RAD));
    assert_eq!(d.vertical.factor, 1.0);
    assert_eq!(d.vertical.device, DeviceCorrection::MetaOff);
    assert!(!d.vertical.unverified);
    assert_eq!(d.scale.status, ScaleStatus::FromMeta);
    assert!(close(d.scale.px_w_nm.unwrap(), 3.37));
    assert!(close(d.scale.px_h_nm.unwrap(), 3.37));
    assert!(d.needs.is_empty());
    assert!(d.ready);
    assert!(!d.excluded());
    assert!(d.status_line().contains("CASE 1"));
    // 확인 exe와 같은 근거 문장(pg_tiff의 추정)을 그대로 쓴다.
    assert_eq!(d.case.reasons, image.meta.fei.case.reasons);
}

#[test]
fn meta_summary_fills_report_fields_with_sources() {
    let bytes = sample_fei_tiff(&spec(SampleCase::Case1));
    let image = load(&bytes, "a.tif", &LoadOptions::default()).unwrap();
    let s = &image.meta.summary;
    assert_eq!(s.date.as_ref().unwrap().raw, "11/27/2026");
    assert_eq!(s.time.as_ref().unwrap().raw, "10:15:30 AM");
    assert!(s.model.as_ref().unwrap().raw.starts_with("Helios 5"));
    assert_eq!(s.beam.as_ref().unwrap().raw, "IBeam");
    let kv = s.voltage.as_ref().unwrap();
    assert_eq!((kv.value, kv.unit), (Some(30.0), "kV"));
    assert_eq!(kv.source.section, "IBeam");
    let na = s.current.as_ref().unwrap();
    assert!(close(na.value.unwrap(), 0.04));
    let tilt = s.stage_tilt.as_ref().unwrap();
    assert_eq!(tilt.raw, TILT_52_RAD);
    assert!((tilt.value.unwrap() - 52.0).abs() < 1e-9);
    assert_eq!(tilt.source.key, "StageT");
    assert!(close(s.pixel_width.as_ref().unwrap().value.unwrap(), 3.37));
    assert!(close(s.pixel_height.as_ref().unwrap().value.unwrap(), 3.37));
    assert!(close(
        s.hfw.as_ref().unwrap().value.unwrap(),
        3.37e-3 * 256.0
    ));
    assert_eq!(s.scan_rotation.as_ref().unwrap().value, Some(0.0));
    assert_eq!(s.tilt_correction_on.as_ref().unwrap().value, Some(0.0));
    assert_eq!(s.tilt_correction_angle.as_ref().unwrap().value, Some(0.0));
    assert_eq!(s.items().len(), 13);
    for item in s.items() {
        assert!(item.source.line > 0, "{}", item.id);
        assert_eq!(item.source.tag, TAG_FEI_HELIOS);
    }
}

#[test]
fn case2_vertical_factor_is_applied_exactly_once() {
    let bytes = sample_fei_tiff(&spec(SampleCase::Case2));
    let (_, d) = decide_default(&bytes);
    assert_eq!(d.case.case, Some(Case::Case2));
    assert_eq!(d.case.status, CaseStatus::Auto);
    let (w, h) = (d.scale.px_w_nm.unwrap(), d.scale.px_h_nm.unwrap());
    assert!(close(w, 3.37));
    assert!(close(h / w, inv_sin52()));
    assert!(close(d.vertical.target, inv_sin52()));
    assert_eq!(d.vertical.device_factor, 1.0);
    assert!(close(d.vertical.factor, inv_sin52()));
    // 예시 CASE 2에는 기울기 보정 줄이 없다: 보정 안 된 것으로 보고 미확인으로 표시하되 묻지는 않는다.
    assert_eq!(d.vertical.device, DeviceCorrection::NoRecord);
    assert!(d.vertical.unverified);
    assert!(d.needs.is_empty());
    assert!(d.ready);
    // 바탕 값(base)에는 세로 보정이 들어 있지 않다.
    assert!(close(d.scale.base_nm.unwrap(), 3.37));
}

#[test]
fn custom_fib_angle_is_not_the_stage_or_device_angle() {
    for degrees in [-52.0, 0.0, 90.1, f64::NAN, f64::INFINITY] {
        assert!(pg_input::fib_vertical_factor(degrees).is_none());
    }
    let spec2 = spec(SampleCase::Case2);
    let bytes = tiff_edited(&spec2, |ini| {
        let ini = insert_after_section(ini, "IBeam", "TiltCorrectionIsOn=yes");
        insert_after_section(ini, "IBeam", &format!("TiltCorrectionAngle={}", 30f64.to_radians()))
    });
    let (image, _) = decide_default(&bytes);
    for theta in [30.0_f64, 38.0, 45.0, 52.0, 60.0, 90.0] {
        let rules = Rules { fib_angle_deg: theta, ..Rules::default() };
        let d = decide(&image.meta, &Overrides::default(), &rules);
        assert_eq!(d.case.case, Some(Case::Case2));
        assert_eq!(d.vertical.view_angle_deg, Some(theta));
        let ratio = d.scale.px_h_nm.unwrap() / d.scale.px_w_nm.unwrap();
        assert!(close(ratio, 30f64.to_radians().cos() / theta.to_radians().sin()));
        assert!(close(d.vertical.device_factor * ratio, 1.0 / theta.to_radians().sin()));
    }
    let (front, _) = decide_default(&sample_fei_tiff(&spec(SampleCase::Case1)));
    let custom = Overrides { fib_angle_deg: Some(45.0), ..Overrides::default() };
    let face = decide(&front.meta, &custom, &Rules::default());
    assert_eq!(face.vertical.view_angle_deg, Some(90.0));
    assert_eq!(face.vertical.target, 1.0);
}

#[test]
fn device_tilt_correction_leaves_only_the_remaining_factor() {
    let spec2 = spec(SampleCase::Case2);
    let with_correction = |angle_rad: f64| {
        tiff_edited(&spec2, |ini| {
            let ini = insert_after_section(ini, "IBeam", "TiltCorrectionIsOn=yes");
            insert_after_section(ini, "IBeam", &format!("TiltCorrectionAngle={angle_rad}"))
        })
    };
    // 38°로 보정했으면 1/cos 38° = 1/sin 52°라 남은 배율은 1이다.
    let (_, d) = decide_default(&with_correction(38f64.to_radians()));
    assert_eq!(d.vertical.device, DeviceCorrection::MetaOn);
    assert!(d.vertical.provisional);
    assert!(close(d.vertical.device_factor, inv_sin52()));
    assert!(close(d.vertical.factor, 1.0));
    let (w, h) = (d.scale.px_w_nm.unwrap(), d.scale.px_h_nm.unwrap());
    assert!(close(h / w, 1.0));
    assert!((d.vertical.device_angle_deg.unwrap() - 38.0).abs() < 1e-9);
    assert!(d.warnings.iter().any(|w| w.contains("전자빔 전용")));

    // 52°로 보정했으면(윗면 기준 모드, 1.62배) 남은 배율은 cos 52° / sin 52°.
    let (_, d) = decide_default(&with_correction(52f64.to_radians()));
    let ratio = d.scale.px_h_nm.unwrap() / d.scale.px_w_nm.unwrap();
    let expected = 52f64.to_radians().cos() / 52f64.to_radians().sin();
    assert!(close(ratio, expected));
    // 최종 세로 배율(장비 배율 × 남은 배율)은 언제나 1/sin 52°다.
    assert!(close(
        d.vertical.device_factor * d.vertical.factor,
        inv_sin52()
    ));

    // 켜짐인데 각도가 없으면 읽을 수 없음: 보정 안 된 것으로 보고 미확인.
    let bytes = tiff_edited(&spec2, |ini| {
        insert_after_section(ini, "IBeam", "TiltCorrectionIsOn=yes")
    });
    let (_, d) = decide_default(&bytes);
    assert_eq!(d.vertical.device, DeviceCorrection::Unreadable);
    assert!(d.vertical.unverified);
    assert!(close(d.vertical.factor, inv_sin52()));

    // EBeam 구역에만 켜짐이 있으면 이 이온빔 영상의 기록으로 보지 않는다.
    let bytes = tiff_edited(&spec2, |ini| {
        format!("{ini}\r\n[EBeam]\r\nTiltCorrectionIsOn=yes\r\nTiltCorrectionAngle=0.5\r\n")
    });
    let (image, d) = decide_default(&bytes);
    assert_eq!(d.vertical.device, DeviceCorrection::NoRecord);
    assert!(image.meta.summary.tilt_correction_on.is_none());
}

#[test]
fn electron_beam_is_excluded_and_cannot_be_overridden() {
    let bytes = tiff_edited(&spec(SampleCase::Case1), |ini| {
        set_value(ini, "Beam", "IBeam", "EBeam")
    });
    let (image, d) = decide_default(&bytes);
    assert_eq!(d.case.status, CaseStatus::Excluded);
    assert_eq!(d.case.auto, CaseGuess::NotIonBeam);
    assert_eq!(d.case.case, None);
    assert!(d.case.summary.contains("전자빔"), "{}", d.case.summary);
    assert!(d.case.summary.contains("52.00°"), "{}", d.case.summary);
    assert!(d.needs.is_empty());
    assert!(!d.ready);
    assert!(d.excluded());

    let o = Overrides {
        case: Some(Case::Case1),
        ..Overrides::default()
    };
    let d = decide(&image.meta, &o, &Rules::default());
    assert_eq!(d.case.status, CaseStatus::Excluded);
    assert!(d.case.override_rejected);
    assert!(!d.ready);
    assert!(d.warnings.iter().any(|w| w.contains("다시 찍어야")));
}

#[test]
fn other_tilt_is_excluded_with_beam_and_tilt_in_the_reason() {
    let rad30 = 30f64.to_radians().to_string();
    let bytes = tiff_edited(&spec(SampleCase::Case1), |ini| {
        let ini = set_value(ini, "StageT", TILT_52_RAD, &rad30);
        set_value(ini, "StageTa", TILT_52_RAD, &rad30)
    });
    let (_, d) = decide_default(&bytes);
    assert_eq!(d.case.status, CaseStatus::Excluded);
    assert_eq!(d.case.auto, CaseGuess::OtherTilt);
    assert!(d.case.summary.contains("30.00°"), "{}", d.case.summary);
    assert!(d.case.summary.contains("이온빔"), "{}", d.case.summary);
}

#[test]
fn tilt_written_in_degrees_or_radians_gives_the_same_case() {
    let degrees = tiff_edited(&spec(SampleCase::Case1), |ini| {
        let ini = set_value(ini, "StageT", TILT_52_RAD, "52");
        set_value(ini, "StageTa", TILT_52_RAD, "52")
    });
    let radians = sample_fei_tiff(&spec(SampleCase::Case1));
    for bytes in [degrees, radians] {
        let (_, d) = decide_default(&bytes);
        assert_eq!(d.case.case, Some(Case::Case1));
        assert!((d.case.tilt_deg.unwrap() - 52.0).abs() < 1e-9);
    }
    // 단위 글자가 붙은 경우.
    let suffixed = tiff_edited(&spec(SampleCase::Case1), |ini| {
        set_value(ini, "StageT", TILT_52_RAD, "52 deg")
    });
    assert_eq!(decide_default(&suffixed).1.case.case, Some(Case::Case1));
}

#[test]
fn tolerance_comes_from_rules_and_default_matches_pg_tiff() {
    let make = |deg: f64| {
        let raw = deg.to_radians().to_string();
        tiff_edited(&spec(SampleCase::Case1), move |ini| {
            let ini = set_value(ini, "StageT", TILT_52_RAD, &raw);
            set_value(ini, "StageTa", TILT_52_RAD, &raw)
        })
    };
    for deg in [
        -3.0, -1.0, 0.0, 1.9, 2.5, 30.0, 49.0, 50.5, 52.0, 53.9, 54.5, 60.0,
    ] {
        let image = load(&make(deg), "t.tif", &LoadOptions::default()).unwrap();
        let d = decide(&image.meta, &Overrides::default(), &Rules::default());
        assert_eq!(d.case.auto, image.meta.fei.case.guess, "{deg}°");
    }
    let image = load(&make(53.5), "t.tif", &LoadOptions::default()).unwrap();
    let strict = Rules {
        tilt_tolerance_deg: 1.0,
        ..Rules::default()
    };
    let d = decide(&image.meta, &Overrides::default(), &strict);
    assert_eq!(d.case.status, CaseStatus::Excluded);
    assert!(d.case.reasons.last().unwrap().contains("± 1°"));
    let loose = Rules {
        tilt_tolerance_deg: 2.0,
        ..Rules::default()
    };
    assert_eq!(
        decide(&image.meta, &Overrides::default(), &loose).case.case,
        Some(Case::Case1)
    );
    // 쓸 수 없는 허용 오차는 기본값으로 바꾸고 알린다.
    let broken = Rules {
        tilt_tolerance_deg: f64::NAN,
        ..Rules::default()
    };
    let d = decide(&image.meta, &Overrides::default(), &broken);
    assert_eq!(d.case.case, Some(Case::Case1));
    assert!(d.warnings.iter().any(|w| w.contains("기본값")));
}

#[test]
fn no_metadata_asks_case_and_pixel_size_then_device_correction() {
    let spec = spec(SampleCase::Case2);
    let bytes = tiff_with(&spec, None);
    let image = load(&bytes, "x.tif", &LoadOptions::default()).unwrap();
    // 장비 정보가 없어도 화소로 데이터 바를 찾아 자르고 "확인 필요"로 둔다.
    assert_eq!(image.databar.basis, DatabarBasis::PixelsOnly);
    assert!(image.databar.needs_check);
    assert_eq!(image.databar.rows, spec.databar_height() as usize);
    assert!(image.warnings.iter().any(|w| w.contains("확인 필요")));

    let d = decide(&image.meta, &Overrides::default(), &Rules::default());
    assert_eq!(d.case.status, CaseStatus::NeedsInput);
    assert_eq!(d.needs, vec![NeededInput::Case, NeededInput::PixelSize]);
    assert!(!d.ready);
    assert_eq!(d.status_line(), "CASE와 화소 크기 입력 필요");

    // CASE 2와 화소 크기를 넣으면 장비 보정 여부를 묻는다.
    let mut o = Overrides {
        case: Some(Case::Case2),
        pixel_size_nm: Some(5.0),
        ..Overrides::default()
    };
    let d = decide(&image.meta, &o, &Rules::default());
    assert_eq!(d.case.status, CaseStatus::Manual);
    assert_eq!(d.scale.status, ScaleStatus::Manual);
    assert_eq!(d.needs, vec![NeededInput::DeviceCorrection]);
    assert!(d.vertical.unverified);
    assert!(d.ready);

    o.device_corrected = Some(DeviceAnswer::Unknown);
    let d = decide(&image.meta, &o, &Rules::default());
    assert!(d.needs.is_empty());
    assert_eq!(d.vertical.device, DeviceCorrection::UserUnknown);
    assert!(d.vertical.unverified);
    assert!(close(d.scale.px_h_nm.unwrap(), 5.0 * inv_sin52()));
    assert!(d.status_line().contains("장비 보정 여부 미확인"));

    o.device_corrected = Some(DeviceAnswer::Yes);
    let d = decide(&image.meta, &o, &Rules::default());
    assert_eq!(d.vertical.device, DeviceCorrection::UserYes);
    assert!(close(d.scale.px_h_nm.unwrap(), 5.0));
    assert!(!d.vertical.unverified);

    o.device_corrected = Some(DeviceAnswer::No);
    let d = decide(&image.meta, &o, &Rules::default());
    assert!(close(d.scale.px_h_nm.unwrap(), 5.0 * inv_sin52()));

    // CASE 1을 고르면 장비 보정은 묻지 않는다.
    let o = Overrides {
        case: Some(Case::Case1),
        pixel_size_nm: Some(5.0),
        ..Overrides::default()
    };
    let d = decide(&image.meta, &o, &Rules::default());
    assert!(d.needs.is_empty());
    assert!(close(d.scale.px_h_nm.unwrap(), 5.0));

    // 잘못된 화소 크기는 쓰지 않고 다시 묻는다.
    let o = Overrides {
        case: Some(Case::Case1),
        pixel_size_nm: Some(-1.0),
        ..Overrides::default()
    };
    let d = decide(&image.meta, &o, &Rules::default());
    assert_eq!(d.needs, vec![NeededInput::PixelSize]);
    assert!(d.warnings.iter().any(|w| w.contains("쓸 수 없습니다")));
}

#[test]
fn missing_beam_asks_only_case() {
    let bytes = tiff_edited(&spec(SampleCase::Case1), |ini| remove_key(ini, "Beam"));
    let (_, d) = decide_default(&bytes);
    assert_eq!(d.case.status, CaseStatus::NeedsInput);
    assert_eq!(d.needs, vec![NeededInput::Case]);
    assert!(d.case.summary.contains("CASE 입력 필요"));
    assert!(close(d.scale.px_w_nm.unwrap(), 3.37));
    assert_eq!(d.scale.px_h_nm, None);
}

#[test]
fn missing_pixel_size_asks_only_pixel_size() {
    let bytes = tiff_edited(&spec(SampleCase::Case1), |ini| {
        let ini = remove_key(ini, "PixelWidth");
        let ini = remove_key(ini, "PixelHeight");
        let ini = remove_key(ini, "HFW");
        remove_key(ini, "HorFieldsize")
    });
    let (image, d) = decide_default(&bytes);
    assert_eq!(d.case.status, CaseStatus::Auto);
    assert_eq!(d.needs, vec![NeededInput::PixelSize]);
    assert_eq!(d.scale.status, ScaleStatus::NeedsInput);
    assert!(!d.ready);
    let o = Overrides {
        pixel_size_nm: Some(2.5),
        ..Overrides::default()
    };
    let d = decide(&image.meta, &o, &Rules::default());
    assert!(d.ready);
    assert_eq!(d.scale.status, ScaleStatus::Manual);
    assert!(d.scale.source.is_none());
    assert!(d.scale.basis.contains("수동 입력"));
}

#[test]
fn pixel_height_recorded_differently_is_not_used_as_a_second_correction() {
    let bytes = tiff_edited(&spec(SampleCase::Case2), |ini| {
        set_value(ini, "PixelHeight", "3.37e-09", "4.2766e-09")
    });
    let (_, d) = decide_default(&bytes);
    assert!(close(d.scale.base_nm.unwrap(), 3.37));
    assert!(close(
        d.scale.px_h_nm.unwrap() / d.scale.px_w_nm.unwrap(),
        inv_sin52()
    ));
    assert!(d.warnings.iter().any(|w| w.contains("PixelHeight")));
}

#[test]
fn scan_rotation_off_axis_or_upside_down_warns() {
    let rotated = |raw: &str| {
        let raw = raw.to_string();
        tiff_edited(&spec(SampleCase::Case2), move |ini| {
            set_value(ini, "ScanRotation", "0", &raw)
        })
    };
    let (_, d) = decide_default(&rotated(&std::f64::consts::FRAC_PI_2.to_string()));
    assert!(d.scan_rotation.off_axis);
    assert!((d.scan_rotation.deg.unwrap() - 90.0).abs() < 1e-9);
    assert!(d.warnings.iter().any(|w| w.contains("세로 보정 방향")));
    let (_, d) = decide_default(&rotated(&std::f64::consts::PI.to_string()));
    assert!(!d.scan_rotation.off_axis);
    assert!(d.scan_rotation.upside_down);
    let (_, d) = decide_default(&sample_fei_tiff(&spec(SampleCase::Case2)));
    assert!(!d.scan_rotation.off_axis && !d.scan_rotation.upside_down);
    assert!(d.scan_rotation.warning.is_none());
}

#[test]
fn sixteen_bit_is_windowed_once_on_the_area_without_databar() {
    let spec16 = SampleSpec {
        bits: 16,
        ..spec(SampleCase::Case1)
    };
    let bytes = sample_fei_tiff(&spec16);
    let image = load(&bytes, "16.tif", &LoadOptions::default()).unwrap();
    assert!(image.pixels.converted_to_8bit);
    assert_eq!(image.pixels.file_bits, 16);
    let bar = spec16.databar_height() as usize;
    assert_eq!(image.databar.rows, bar);

    // 같은 계산을 손으로: 데이터 바를 뺀 행으로 pg_tiff의 백분위 창.
    let file = pg_tiff::parse(&bytes).unwrap();
    let mut raster = pg_tiff::decode_page(&bytes, &file, 0).unwrap().into_gray();
    raster.height -= bar;
    raster.data.truncate(raster.width * raster.height);
    let expected = raster.to_u8_percentile(0.1, 99.9);
    assert_eq!(
        (image.pixels.window_lo, image.pixels.window_hi),
        (expected.lo, expected.hi)
    );
    assert_eq!(image.image.data, expected.image.data);
    assert!(image.pixels.label.contains("8비트로 바꿈"));
}

#[test]
fn databar_absent_or_set_by_user() {
    let no_bar = SampleSpec {
        with_databar: false,
        ..spec(SampleCase::Case1)
    };
    let image = load(&sample_fei_tiff(&no_bar), "n.tif", &LoadOptions::default()).unwrap();
    assert_eq!(image.databar.rows, 0);
    assert_eq!(image.databar.basis, DatabarBasis::MetaAndPixels);
    assert!(image.databar_image.is_none());
    assert_eq!(image.image.h, 192);

    let bytes = sample_fei_tiff(&spec(SampleCase::Case1));
    let opts = LoadOptions {
        databar_rows: Some(10),
        ..LoadOptions::default()
    };
    let image = load(&bytes, "m.tif", &opts).unwrap();
    assert_eq!(
        (image.databar.rows, image.databar.basis),
        (10, DatabarBasis::Manual)
    );
    assert_eq!(image.image.h, 182);
    let opts = LoadOptions {
        databar_rows: Some(192),
        ..LoadOptions::default()
    };
    assert!(matches!(
        load(&bytes, "m.tif", &opts),
        Err(InputError::InvalidOptions(_))
    ));
    // 장비 정보의 데이터 바가 영상보다 크면 쓰지 않는다.
    let bytes = tiff_edited(&spec(SampleCase::Case1), |ini| {
        let rows = spec(SampleCase::Case1).databar_height().to_string();
        let ini = set_value(ini, "DatabarHeight", &rows, "5000");
        remove_key(ini, "ResolutionY")
    });
    let image = load(&bytes, "big.tif", &LoadOptions::default()).unwrap();
    assert_eq!(image.databar.basis, DatabarBasis::PixelsOnly);
    assert!(image.databar.needs_check);
}

#[test]
fn multi_page_uses_first_non_thumbnail_page() {
    let ini = pg_tiff::sample::sample_ini(&SampleSpec {
        with_databar: false,
        width: 64,
        height: 48,
        ..SampleSpec::default()
    });
    let thumb = PageSpec {
        width: 16,
        height: 12,
        samples: 1,
        data: pattern(16, 12, 1, 1),
        subfile: 1,
        ascii: vec![],
    };
    let main = PageSpec {
        width: 64,
        height: 48,
        samples: 1,
        data: pattern(64, 48, 1, 2),
        subfile: 0,
        ascii: vec![(TAG_FEI_HELIOS, ini.clone())],
    };
    let bytes = multi_page_tiff(&[thumb, main]);
    let image = load(&bytes, "p.tif", &LoadOptions::default()).unwrap();
    assert_eq!(image.pages.total_pages, 2);
    assert_eq!(image.pages.thumbnail_pages, 1);
    assert_eq!(image.pages.analyzed_page, 1);
    assert!(image.pages.first_page_only);
    assert!(
        image
            .pages
            .note
            .as_ref()
            .unwrap()
            .contains("첫 쪽(2쪽째)만")
    );
    assert_eq!((image.image.w, image.image.h), (64, 48));
    assert_eq!(image.image.data, pattern(64, 48, 1, 2));

    let second = PageSpec {
        width: 32,
        height: 32,
        samples: 1,
        data: pattern(32, 32, 1, 3),
        subfile: 0,
        ascii: vec![],
    };
    let first = PageSpec {
        width: 64,
        height: 48,
        samples: 1,
        data: pattern(64, 48, 1, 4),
        subfile: 0,
        ascii: vec![(TAG_FEI_HELIOS, ini)],
    };
    let image = load(
        &multi_page_tiff(&[first, second]),
        "q.tif",
        &LoadOptions::default(),
    )
    .unwrap();
    assert_eq!(image.pages.analyzed_page, 0);
    assert!(image.pages.first_page_only);
    assert_eq!(image.image.data, pattern(64, 48, 1, 4));
    let d = decide(&image.meta, &Overrides::default(), &Rules::default());
    assert_eq!(d.case.case, Some(Case::Case1));
}

#[test]
fn rgb_is_converted_to_gray() {
    let rgb = pattern(40, 40, 3, 9);
    let page = PageSpec {
        width: 40,
        height: 40,
        samples: 3,
        data: rgb.clone(),
        subfile: 0,
        ascii: vec![],
    };
    let image = load(
        &multi_page_tiff(&[page]),
        "rgb.tif",
        &LoadOptions::default(),
    )
    .unwrap();
    assert!(image.pixels.was_rgb);
    assert!(!image.pages.first_page_only);
    let luma = |p: &[u8; 3]| {
        ((299 * u32::from(p[0]) + 587 * u32::from(p[1]) + 114 * u32::from(p[2]) + 500) / 1000) as u8
    };
    let expected: Vec<u8> = rgb.as_chunks::<3>().0.iter().map(luma).collect();
    assert_eq!(image.image.data, expected);
}

#[test]
fn cd_is_read_with_configurable_rules() {
    let bytes = sample_fei_tiff(&spec(SampleCase::Case1));
    let image = load(&bytes, "cd.tif", &LoadOptions::default()).unwrap();
    // 기본 규칙은 비어 있다.
    let d = decide(&image.meta, &Overrides::default(), &Rules::default());
    assert_eq!(d.cd.value_nm, None);
    assert!(d.cd.note.contains("규칙이 없습니다"));

    let rules = Rules {
        cd_sources: vec![
            CdSource {
                section: Some("User".to_string()),
                key: "CriticalDimension".to_string(),
                marker: None,
                unit: CdUnit::Nanometer,
            },
            CdSource {
                section: Some("user".to_string()),
                key: "usertext".to_string(),
                marker: Some("cd=".to_string()),
                unit: CdUnit::Auto,
            },
        ],
        ..Rules::default()
    };
    let d = decide(&image.meta, &Overrides::default(), &rules);
    assert!(close(d.cd.value_nm.unwrap(), 512.3));
    assert_eq!(d.cd.rule_index, Some(1));
    assert_eq!(d.cd.unit, Some(CdUnit::Nanometer));
    assert!(!d.cd.unit_guessed);
    assert_eq!(d.cd.source.as_ref().unwrap().key, "UserText");

    // 미터 단위로 정한 규칙(시험용으로 PixelWidth를 CD처럼 읽는다).
    let rules = Rules {
        cd_sources: vec![CdSource {
            section: Some("Scan".to_string()),
            key: "PixelWidth".to_string(),
            marker: None,
            unit: CdUnit::Meter,
        }],
        ..Rules::default()
    };
    let d = decide(&image.meta, &Overrides::default(), &rules);
    assert!(close(d.cd.value_nm.unwrap(), 3.37));

    // 단위 글자 없는 값은 크기로 짐작하고 그 사실을 적는다.
    let bytes = tiff_edited(&spec(SampleCase::Case1), |ini| {
        insert_after_section(ini, "User", "PadCD=2.5")
    });
    let image = load(&bytes, "cd2.tif", &LoadOptions::default()).unwrap();
    let rules = Rules {
        cd_sources: vec![CdSource {
            section: None,
            key: "PadCD".to_string(),
            marker: None,
            unit: CdUnit::Auto,
        }],
        ..Rules::default()
    };
    let d = decide(&image.meta, &Overrides::default(), &rules);
    assert!(close(d.cd.value_nm.unwrap(), 2500.0));
    assert!(d.cd.unit_guessed);
    assert!(d.cd.note.contains("짐작"));

    // 숫자 값을 가진 키 목록(화면에서 CD 항목 고르기).
    let keys = numeric_keys(&image.meta.fei.blocks, image.meta.main_page, 1000);
    assert!(!keys.truncated());
    assert!(
        keys.keys
            .iter()
            .any(|k| k.source.key == "PadCD" && k.number == 2.5)
    );
    assert!(keys.keys.iter().any(|k| k.source.key == "StageT"));
    assert!(!keys.keys.iter().any(|k| k.source.key == "UserText"));
    let few = numeric_keys(&image.meta.fei.blocks, image.meta.main_page, 3);
    assert_eq!(few.keys.len(), 3);
    assert!(few.truncated());
    assert_eq!(few.total, keys.total);
}

#[test]
fn read_meta_matches_load() {
    let bytes = sample_fei_tiff(&spec(SampleCase::Case2));
    let meta = read_meta(&bytes, &LoadOptions::default()).unwrap();
    let image = load(&bytes, "r.tif", &LoadOptions::default()).unwrap();
    assert_eq!(meta, image.meta);
}

#[test]
fn results_are_deterministic() {
    let bytes = sample_fei_tiff(&SampleSpec {
        bits: 16,
        ..spec(SampleCase::Case2)
    });
    let a = load(&bytes, "d.tif", &LoadOptions::default()).unwrap();
    let b = load(&bytes, "d.tif", &LoadOptions::default()).unwrap();
    assert_eq!(a, b);
    let rules = Rules::default();
    assert_eq!(
        decide(&a.meta, &Overrides::default(), &rules),
        decide(&b.meta, &Overrides::default(), &rules)
    );
    assert_eq!(a.to_json().to_json(), b.to_json().to_json());
}

#[test]
fn bad_input_returns_errors_without_panicking() {
    let opts = LoadOptions::default();
    assert_eq!(load(&[], "e.tif", &opts), Err(InputError::Empty));
    let garbage = b"this is not a tiff file at all, just text".to_vec();
    assert!(matches!(
        load(&garbage, "g.tif", &opts),
        Err(InputError::Tiff(_))
    ));
    let message = load(&garbage, "g.tif", &opts).unwrap_err().message();
    assert!(message.contains("TIFF"), "{message}");

    let bytes = sample_fei_tiff(&spec(SampleCase::Case1));
    // 잘린 파일: 여러 길이에서 panic하지 않고 오류이거나(대부분) 읽힌다.
    let mut errors = 0;
    for len in (0..bytes.len())
        .step_by(97)
        .chain([bytes.len() - 1, bytes.len() / 2])
    {
        if load(&bytes[..len], "t.tif", &opts).is_err() {
            errors += 1;
        }
    }
    assert!(errors > 0);
    assert!(load(&bytes[..bytes.len() / 2], "t.tif", &opts).is_err());
    // 쓰레기 바이트로 뒤를 채운 TIFF 머리말.
    let mut fake = b"II*\0".to_vec();
    fake.extend(pattern(200, 1, 1, 77));
    assert!(load(&fake, "f.tif", &opts).is_err());
    // 결정적 난수 바이트를 이곳저곳 바꾼 파일.
    for seed in 0..40_u32 {
        let mut broken = bytes.clone();
        let noise = pattern(16, 1, 1, seed);
        for (k, &v) in noise.iter().enumerate() {
            let at = (usize::from(v) * 131 + k * 977 + seed as usize * 31) % broken.len();
            broken[at] = v;
        }
        let _ = load(&broken, "n.tif", &opts);
        if let Ok(meta) = read_meta(&broken, &opts) {
            let _ = decide(&meta, &Overrides::default(), &Rules::default());
        }
    }

    let small = LoadOptions {
        max_file_bytes: 100,
        ..LoadOptions::default()
    };
    assert!(matches!(
        load(&bytes, "s.tif", &small),
        Err(InputError::FileTooLarge { .. })
    ));
    let few = LoadOptions {
        max_pixels: 1000,
        ..LoadOptions::default()
    };
    assert!(matches!(
        load(&bytes, "s.tif", &few),
        Err(InputError::TooManyPixels {
            width: 256,
            height: 192,
            ..
        })
    ));
    let bad_window = LoadOptions {
        lo_percent: 50.0,
        hi_percent: 10.0,
        ..LoadOptions::default()
    };
    assert!(matches!(
        load(&bytes, "s.tif", &bad_window),
        Err(InputError::InvalidOptions(_))
    ));
}
