//! 합성 예시 TIFF와 장비 정보 해석을 본다: 빔, 스테이지 기울기와 각도 규칙, CASE 잠정 추정,
//! 픽셀 크기, 데이터 바(장비 정보와 화소 추정), 그리고 시험용 TIFF 쓰기.

mod common;

use common::TiffBuilder;
use pg_tiff::fei::{
    AngleReading, AngleUnit, BeamKind, CASE_TILT_TOLERANCE_DEG, CASE1_STAGE_TILT_DEG,
    CASE2_STAGE_TILT_DEG, CaseGuess, FeiFacts, FeiTagState, MetaBlock, MetaKind, TAG_FEI_HELIOS,
    TILT_DEGREE_MAX_ABS, TILT_RADIAN_MAX_ABS, decode_hex_utf16le, estimate_case, extract_facts,
    fei_tag_states, metadata_databar, parse_number_prefix, read_fei, read_pixel_size,
};
use pg_tiff::rng::SplitMix64;
use pg_tiff::sample::{SampleCase, SampleSpec, sample_fei_tiff, sample_ini, sample_pixels};
use pg_tiff::write::{ExtraTag, Palette, PixelData, Resolution, WriteOptions, write_tiff};
use pg_tiff::{
    ChunkLayout, DEFAULT_HI_PERCENT, DEFAULT_LO_PERCENT, Gray8, PaletteScale, TextEncoding,
    TiffError, Value, decode_page, decode_text, estimate_databar, parse,
};

// ---------------------------------------------------------------------------
// 합성 예시 TIFF
// ---------------------------------------------------------------------------

#[test]
fn default_sample_matches_the_documented_example() {
    let spec = SampleSpec::default();
    let bytes = sample_fei_tiff(&spec);
    assert_eq!(
        bytes,
        sample_fei_tiff(&spec),
        "같은 구성에는 같은 바이트가 나와야 한다"
    );
    let file = parse(&bytes).unwrap();
    assert!(file.warnings.is_empty(), "{:?}", file.warnings);
    assert_eq!(
        file.structure_line(),
        "TIFF(II) 1쪽 · 3072x2188 · 8비트 · 팔레트(회색) · 압축 없음 · 스트립 1개"
    );
    let page = file.main().unwrap();
    // 해상도 태그: 1cm ÷ 3.37nm = 2,967,359 화소/cm.
    assert_eq!(
        (page.x_resolution, page.y_resolution),
        (Some(2_967_359.0), Some(2_967_359.0))
    );
    assert_eq!(page.resolution_unit, Some(3));

    let info = read_fei(&file);
    assert!(info.warnings.is_empty(), "{:?}", info.warnings);
    assert_eq!(info.blocks.len(), 1);
    let block = &info.blocks[0];
    assert_eq!(
        (block.tag, block.tag_name, block.kind),
        (TAG_FEI_HELIOS, "FEI_HELIOS", MetaKind::Ini)
    );
    assert_eq!(
        (block.encoding, block.replaced, block.truncated),
        (TextEncoding::Ascii, 0, false)
    );
    assert_eq!(
        block.text,
        sample_ini(&spec),
        "태그 원문이 그대로 나와야 한다"
    );

    // 빔과 CASE.
    assert_eq!(info.facts.beam_kind(), BeamKind::Ion);
    assert_eq!(info.facts.beam_section.as_deref(), Some("IBeam"));
    assert_eq!(info.facts.scan_section.as_deref(), Some("IScan"));
    assert_eq!(info.case.guess, CaseGuess::Case1);
    assert_eq!(info.case.guess.label(), "CASE 1(정면 90° 관찰)");
    let tilt = info.case.stage_tilt.unwrap();
    assert_eq!(tilt.unit, AngleUnit::Radians);
    assert!((tilt.degrees.unwrap() - 52.0).abs() < 1e-9);
    let source = info.case.tilt_source.as_ref().unwrap();
    assert_eq!(
        (source.section.as_str(), source.key.as_str()),
        ("Stage", "StageT")
    );
    assert_eq!(source.raw_line, "StageT=0.907571211037051");
    assert_eq!(block.line(source.line), source.raw_line);
    assert!(
        info.case
            .reasons
            .iter()
            .any(|r| r.contains("52.00°") && r.contains("CASE 1(정면 90° 관찰)로 추정합니다(잠정)")),
        "{:?}",
        info.case.reasons
    );

    // 픽셀 크기와 HFW 검사.
    assert!((info.pixel.width_nm.unwrap() - 3.37).abs() < 1e-9);
    assert!((info.pixel.height_nm.unwrap() - 3.37).abs() < 1e-9);
    assert!(!info.pixel.width_from_hfw);
    assert_eq!(info.pixel.width_source.as_ref().unwrap().section, "Scan");
    let check = info.pixel.hfw_check.unwrap();
    assert!(check.consistent && !check.resolution_from_tiff);
    assert_eq!(check.resolution_x, 3072.0);
    assert!((check.hfw_m - 1.035264e-05).abs() < 1e-18);
    assert!(
        check.relative_difference < 1e-9,
        "{}",
        check.relative_difference
    );
    assert!(info.pixel.notes.is_empty(), "{:?}", info.pixel.notes);

    // 데이터 바(장비 정보).
    assert_eq!(
        (
            info.databar.from_key,
            info.databar.from_resolution,
            info.databar.height
        ),
        (Some(140), Some(140), Some(140))
    );

    // 옮겨 적는 값들.
    let facts = &info.facts;
    assert_eq!(
        facts.user_text.as_ref().unwrap().raw,
        "SAMPLE synthetic CD=512.3nm"
    );
    assert_eq!(
        facts.user_text_unicode_decoded.as_deref(),
        Some("SAMPLE synthetic CD=512.3nm")
    );
    assert_eq!(
        facts.system_type.as_ref().unwrap().raw,
        "Helios 5 (synthetic sample)"
    );
    assert_eq!(facts.hv.as_ref().unwrap().number, Some(30000.0));
    assert_eq!(facts.beam_hv.as_ref().unwrap().source.section, "IBeam");
    assert_eq!(
        facts.spot.as_ref().unwrap().raw,
        "",
        "값이 빈 줄도 '있음'으로 읽는다"
    );
    assert_eq!(facts.detector_name.as_ref().unwrap().raw, "CDEM");
    assert_eq!(facts.tilt_correction_is_on.len(), 1);
    assert_eq!(facts.tilt_correction_is_on[0].as_bool(), Some(false));
    assert_eq!(
        facts.tilt_correction_is_on[0].copy_line(),
        "[IBeam] TiltCorrectionIsOn=no"
    );
    assert_eq!(facts.tilt_correction_angle[0].number, Some(0.0));
    assert_eq!(facts.spec_tilt.len(), 1);
    assert!(
        facts.pre_tilt.is_empty(),
        "예시에 없는 키는 지어내지 않는다"
    );
    let titles: Vec<&str> = facts.groups().iter().map(|g| g.title).collect();
    assert_eq!(
        titles,
        [
            "빔 종류",
            "스테이지 기울기",
            "기울기 보정",
            "스캔 회전",
            "축척(픽셀 크기)",
            "데이터 바",
            "촬영 조건",
            "장비와 사용자"
        ]
    );
    assert!(facts.groups().iter().all(|g| !g.facts.is_empty()));

    // 화소: 팔레트를 적용하면 16비트, 회색으로 바꾸면 원래 8비트 값.
    let raster = decode_page(&bytes, &file, 0).unwrap();
    assert_eq!(
        (raster.width, raster.height, raster.channels, raster.bits),
        (3072, 2188, 1, 16)
    );
    assert!(raster.info.was_palette && raster.info.palette_is_gray);
    assert_eq!(raster.info.palette_scale, PaletteScale::Times257);
    let image = sample_pixels(&spec);
    let gray = raster.to_gray();
    assert_eq!(gray.bits, 8);
    assert_eq!(gray.data, image.data);

    // 데이터 바(화소): 장비 정보와 같은 답이 나와야 한다.
    let windowed = raster.to_u8_percentile(DEFAULT_LO_PERCENT, DEFAULT_HI_PERCENT);
    assert!(!windowed.windowed);
    let bar = estimate_databar(&windowed.image).expect("데이터 바를 찾아야 한다");
    assert_eq!((bar.top_row, bar.height), (2048, 140));
    assert!(bar.confidence >= 0.9, "{}", bar.confidence);
    assert!(bar.note.contains("140행"), "{}", bar.note);
    assert_eq!(Some(bar.height as u64), info.databar.height);
    assert_eq!(
        estimate_databar(&windowed.image),
        Some(bar),
        "같은 입력에는 같은 결과"
    );
}

fn check_sample(spec: &SampleSpec) {
    let at = format!("{spec:?}");
    let bytes = sample_fei_tiff(spec);
    let file = parse(&bytes).unwrap_or_else(|e| panic!("{at}: {e}"));
    assert!(file.warnings.is_empty(), "{at}: {:?}", file.warnings);
    assert_eq!(file.pages.len(), 1, "{at}");
    let page = file.main().unwrap();
    assert_eq!(
        (page.width, page.height),
        (Some(u64::from(spec.width)), Some(u64::from(spec.height))),
        "{at}"
    );
    assert_eq!(page.bits_per_sample, [u16::from(spec.bits)], "{at}");
    assert_eq!(
        page.photometric,
        Some(if spec.palette { 3 } else { 1 }),
        "{at}"
    );
    assert_eq!(page.layout, ChunkLayout::Strips { count: 1 }, "{at}");

    let bar = spec.databar_height();
    let info = read_fei(&file);
    assert!(info.warnings.is_empty(), "{at}: {:?}", info.warnings);
    let (want_case, want_degrees) = match spec.case {
        SampleCase::Case1 => (CaseGuess::Case1, 52.0),
        SampleCase::Case2 => (CaseGuess::Case2, 0.0),
    };
    assert_eq!(info.case.guess, want_case, "{at}: {:?}", info.case.reasons);
    assert_eq!(info.case.beam, BeamKind::Ion, "{at}");
    let degrees = info.case.stage_tilt.unwrap().degrees.unwrap();
    assert!((degrees - want_degrees).abs() < 1e-9, "{at}: {degrees}");
    // 기울기 보정 키는 CASE 1 예시에만 있다("키 없음" 경로).
    let has_correction = usize::from(spec.case == SampleCase::Case1);
    assert_eq!(
        info.facts.tilt_correction_is_on.len(),
        has_correction,
        "{at}"
    );
    assert_eq!(
        info.facts.tilt_correction_angle.len(),
        has_correction,
        "{at}"
    );

    assert!((info.pixel.width_nm.unwrap() - 3.37).abs() < 1e-9, "{at}");
    assert!((info.pixel.height_nm.unwrap() - 3.37).abs() < 1e-9, "{at}");
    let check = info.pixel.hfw_check.unwrap();
    assert!(
        check.consistent && !check.resolution_from_tiff,
        "{at}: {check:?}"
    );
    assert!(check.relative_difference < 1e-9, "{at}: {check:?}");
    assert_eq!(check.resolution_x, f64::from(spec.width), "{at}");

    assert_eq!(info.databar.from_key, Some(u64::from(bar)), "{at}");
    assert_eq!(
        info.databar.from_resolution,
        (bar > 0).then_some(u64::from(bar)),
        "{at}"
    );
    assert_eq!(
        info.databar.height,
        Some(u64::from(bar)),
        "{at}: {}",
        info.databar.note
    );
    assert_eq!(
        info.facts.resolution_y.as_ref().unwrap().number,
        Some(f64::from(spec.image_rows())),
        "{at}"
    );
    assert_eq!(spec.image_rows() + bar, spec.height, "{at}");

    let raster = decode_page(&bytes, &file, 0).unwrap_or_else(|e| panic!("{at}: {e}"));
    let image = sample_pixels(spec);
    assert_eq!(
        (image.width, image.height, image.bits),
        (spec.width, spec.height, spec.bits),
        "{at}"
    );
    assert_eq!(image.databar_height, bar, "{at}");
    let gray = raster.to_gray();
    assert_eq!(gray.bits, spec.bits, "{at}");
    assert!(
        gray.data == image.data,
        "{at}: 디코드한 화소가 만든 화소와 다르다"
    );
    assert_eq!(raster.info.was_palette, spec.palette, "{at}");

    let windowed = raster.to_u8_percentile(DEFAULT_LO_PERCENT, DEFAULT_HI_PERCENT);
    assert_eq!(windowed.windowed, spec.bits == 16, "{at}");
    let estimate = estimate_databar(&windowed.image);
    if spec.with_databar {
        let estimate = estimate.unwrap_or_else(|| panic!("{at}: 데이터 바를 찾지 못했다"));
        assert_eq!(
            (estimate.top_row, estimate.height),
            (spec.image_rows() as usize, bar as usize),
            "{at}"
        );
        assert!(estimate.confidence >= 0.6, "{at}: {}", estimate.confidence);
    } else {
        assert!(
            estimate.is_none(),
            "{at}: 없는 데이터 바를 찾았다: {estimate:?}"
        );
    }
}

#[test]
fn samples_of_many_shapes_agree_between_metadata_and_pixels() {
    let sizes = [
        (64, 64),
        (96, 64),
        (256, 192),
        (333, 517),
        (640, 480),
        (768, 547),
        (1024, 768),
        (1536, 1094),
        (2000, 300),
        (300, 2000),
    ];
    let kinds = [(8, true), (8, false), (16, false)];
    let mut checked = 0;
    for case in [SampleCase::Case1, SampleCase::Case2] {
        for (width, height) in sizes {
            for (bits, palette) in kinds {
                for with_databar in [true, false] {
                    check_sample(&SampleSpec {
                        case,
                        width,
                        height,
                        with_databar,
                        bits,
                        palette,
                    });
                    checked += 1;
                }
            }
        }
    }
    assert_eq!(checked, 120);
}

#[test]
fn sample_specs_out_of_range_are_normalized() {
    let odd = SampleSpec {
        case: SampleCase::Case2,
        width: 10,
        height: 20,
        with_databar: true,
        bits: 12,
        palette: true,
    };
    let bytes = sample_fei_tiff(&odd);
    let file = parse(&bytes).unwrap();
    assert_eq!(
        file.structure_line(),
        "TIFF(II) 1쪽 · 64x64 · 8비트 · 팔레트(회색) · 압축 없음 · 스트립 1개"
    );
    assert_eq!(bytes, sample_fei_tiff(&odd.normalized()));
    // 16비트에서는 팔레트를 쓰지 않는다.
    let sixteen = SampleSpec {
        width: 80,
        height: 70,
        bits: 16,
        palette: true,
        ..SampleSpec::default()
    };
    let file = parse(&sample_fei_tiff(&sixteen)).unwrap();
    assert_eq!(
        file.structure_line(),
        "TIFF(II) 1쪽 · 80x70 · 16비트 · 회색 · 압축 없음 · 스트립 1개"
    );
}

#[test]
fn sample_ini_follows_the_public_layout() {
    let spec = SampleSpec::default();
    let ini = sample_ini(&spec);
    // 줄 끝은 모두 \r\n.
    assert_eq!(ini.matches("\r\n").count(), ini.matches('\n').count());
    assert_eq!(ini.matches("\r\n").count(), ini.matches('\r').count());
    assert!(ini.ends_with("\r\n"));
    assert!(ini.is_ascii());

    let block = MetaBlock::from_text(0, "1쪽", TAG_FEI_HELIOS, decode_text(ini.as_bytes()), false);
    let sections: Vec<&str> = block.sections.iter().map(|s| s.name.as_str()).collect();
    assert_eq!(
        sections,
        [
            "User",
            "System",
            "Beam",
            "IBeam",
            "GIS",
            "Scan",
            "IScan",
            "Stage",
            "Image",
            "Vacuum",
            "Specimen",
            "Detectors",
            "CDEM",
            "Accessories",
            "PrivateFei"
        ]
    );
    let beam_keys: Vec<&str> = block
        .section("Beam")
        .unwrap()
        .entries
        .iter()
        .map(|e| e.key.as_str())
        .collect();
    assert_eq!(
        beam_keys,
        [
            "HV",
            "Spot",
            "StigmatorX",
            "StigmatorY",
            "BeamShiftX",
            "BeamShiftY",
            "ScanRotation",
            "ImageMode",
            "FineStageBias",
            "Beam",
            "Scan"
        ]
    );
    let stage_keys: Vec<&str> = block
        .section("Stage")
        .unwrap()
        .entries
        .iter()
        .map(|e| e.key.as_str())
        .collect();
    assert_eq!(
        stage_keys,
        [
            "StageX",
            "StageY",
            "StageZ",
            "StageR",
            "StageT",
            "StageTb",
            "SpecTilt",
            "WorkingDistance"
        ]
    );
    // 단위: 각도는 라디안, 길이는 미터.
    assert_eq!(
        block.get("Stage", "StageT").unwrap().value,
        "0.907571211037051"
    );
    assert_eq!(block.get("Scan", "PixelWidth").unwrap().value, "3.37e-09");
    assert_eq!(block.get("IBeam", "HFW").unwrap().value, "1.035264e-05");
    assert_eq!(block.get("IBeam", "VFW").unwrap().value, "6.90176e-06");
    assert_eq!(block.get("Beam", "HV").unwrap().value, "30000");
    assert_eq!(block.get("Image", "ResolutionX").unwrap().value, "3072");
    assert_eq!(block.get("Image", "ResolutionY").unwrap().value, "2048");
    assert_eq!(
        block.get("PrivateFei", "DatabarHeight").unwrap().value,
        "140"
    );
    assert_eq!(
        block.get("System", "SystemType").unwrap().value,
        "Helios 5 (synthetic sample)"
    );
    assert_eq!(
        block.get("User", "UserText").unwrap().value,
        "SAMPLE synthetic CD=512.3nm"
    );
    // 대소문자를 가리지 않고 찾는다. 같은 키가 여러 구역에 있으면 find_key가 모두 준다.
    assert_eq!(
        block.get("stage", "STAGET").unwrap().line,
        block.get("Stage", "StageT").unwrap().line
    );
    let widths: Vec<&str> = block
        .find_key("PixelWidth")
        .iter()
        .map(|h| h.section)
        .collect();
    assert_eq!(widths, ["Scan", "IScan"]);
    assert_eq!(block.get_all("IBeam", "HV").len(), 1);
    // 실제 CD 항목 이름은 아직 모른다. CD라는 키를 지어내지 않는다.
    assert!(block.find_key("CD").is_empty());
    assert!(
        block
            .sections
            .iter()
            .flat_map(|s| &s.entries)
            .all(|e| !e.key.to_ascii_lowercase().starts_with("cd"))
    );

    // CASE 2 예시: 기울기 0, 기울기 보정 키 없음.
    let case2 = sample_ini(&SampleSpec {
        case: SampleCase::Case2,
        ..spec
    });
    let block2 = MetaBlock::from_text(
        0,
        "1쪽",
        TAG_FEI_HELIOS,
        decode_text(case2.as_bytes()),
        false,
    );
    assert_eq!(block2.get("Stage", "StageT").unwrap().value, "0");
    assert_eq!(block2.get("IBeam", "StageTa").unwrap().value, "0");
    assert!(block2.find_key("TiltCorrectionIsOn").is_empty());
    assert!(block2.find_key("TiltCorrectionAngle").is_empty());
    assert_eq!(block.find_key("TiltCorrectionIsOn")[0].section, "IBeam");
    // 데이터 바가 없으면 ResolutionY가 TIFF 높이와 같다.
    let no_bar = sample_ini(&SampleSpec {
        with_databar: false,
        ..spec
    });
    assert!(no_bar.contains("ResolutionY=2188\r\n") && no_bar.contains("DatabarHeight=0\r\n"));
}

// ---------------------------------------------------------------------------
// 각도 규칙
// ---------------------------------------------------------------------------

#[test]
fn stage_tilt_angle_rule_is_provisional_but_explicit() {
    use AngleUnit::{Degrees, Radians, Undetermined};
    let cases = [
        (0.0, Radians, Some(0.0)),
        (0.907571211037051, Radians, Some(52.0)),
        (-0.907571211037051, Radians, Some(-52.0)),
        (1.1, Radians, Some(1.1_f64.to_degrees())),
        (1.1000001, Degrees, Some(1.1000001)),
        (-1.5, Degrees, Some(-1.5)),
        (52.0, Degrees, Some(52.0)),
        (90.0, Degrees, Some(90.0)),
        (90.5, Undetermined, None),
        (-400.0, Undetermined, None),
        (f64::NAN, Undetermined, None),
        (f64::INFINITY, Undetermined, None),
    ];
    for (raw, unit, degrees) in cases {
        let reading = AngleReading::stage_tilt(raw);
        assert_eq!(reading.unit, unit, "{raw}");
        match (reading.degrees, degrees) {
            (Some(got), Some(want)) => assert!((got - want).abs() < 1e-9, "{raw}: {got}"),
            (None, None) => {}
            other => panic!("{raw}: {other:?}"),
        }
        if raw.is_finite() {
            // 어느 쪽으로 정했든 두 읽기를 모두 보여 준다.
            assert_eq!(reading.degrees_if_degrees, raw);
            assert!((reading.degrees_if_radians - raw.to_degrees()).abs() < 1e-9);
        }
    }
    // 규칙의 경계는 이름 붙은 상수다.
    assert_eq!((TILT_RADIAN_MAX_ABS, TILT_DEGREE_MAX_ABS), (1.1, 90.0));
    assert_eq!(
        (
            CASE1_STAGE_TILT_DEG,
            CASE2_STAGE_TILT_DEG,
            CASE_TILT_TOLERANCE_DEG
        ),
        (52.0, 0.0, 2.0)
    );

    assert_eq!(
        AngleReading::stage_tilt(0.907571211037051).describe(),
        "0.907571211037051 → 라디안으로 읽어 52.00° (도로 읽으면 0.91°)"
    );
    assert_eq!(
        AngleReading::stage_tilt(52.0).describe(),
        "52 → 도로 읽어 52.00° (라디안으로 읽으면 2979.38°)"
    );
    assert_eq!(
        AngleReading::stage_tilt(120.0).describe(),
        "120 → 단위 판단 보류 (라디안이면 6875.49°, 도이면 120.00°)"
    );

    // 일반 각도(스캔 회전 등): 2π 이하는 라디안, 360 이하는 도.
    assert_eq!(AngleReading::general(std::f64::consts::PI).unit, Radians);
    assert_eq!(AngleReading::general(std::f64::consts::TAU).unit, Radians);
    assert_eq!(AngleReading::general(6.3).unit, Degrees);
    assert_eq!(AngleReading::general(-180.0).unit, Degrees);
    assert_eq!(AngleReading::general(361.0).unit, Undetermined);

    // 값에 단위가 붙어 있으면 그것을 따른다.
    let facts = facts_from(
        "[Stage]\nStageT=0.9 deg\nStageTb=52 rad\n[Beam]\nScanRotation=90°",
        None,
    );
    let tilt = AngleReading::stage_tilt_of(facts.stage_t.as_ref().unwrap()).unwrap();
    assert_eq!((tilt.unit, tilt.degrees), (Degrees, Some(0.9)));
    let tilt_b = AngleReading::stage_tilt_of(facts.stage_tb.as_ref().unwrap()).unwrap();
    assert_eq!(tilt_b.unit, Radians);
    let rotation = AngleReading::general_of(facts.scan_rotation.as_ref().unwrap()).unwrap();
    assert_eq!((rotation.unit, rotation.degrees), (Degrees, Some(90.0)));
    // 숫자가 아니면 읽기가 없다.
    let facts = facts_from("[Stage]\nStageT=tilted", None);
    assert!(AngleReading::stage_tilt_of(facts.stage_t.as_ref().unwrap()).is_none());
}

#[test]
fn number_prefix_keeps_the_unit_suffix() {
    assert_eq!(parse_number_prefix("0.907571 rad"), Some((0.907571, "rad")));
    assert_eq!(parse_number_prefix("3.37e-09"), Some((3.37e-09, "")));
    assert_eq!(parse_number_prefix("  -12.5E+3mm "), Some((-12500.0, "mm")));
    assert_eq!(parse_number_prefix("30000"), Some((30000.0, "")));
    assert_eq!(parse_number_prefix(".5"), Some((0.5, "")));
    assert_eq!(parse_number_prefix("5."), Some((5.0, "")));
    assert_eq!(parse_number_prefix("1e"), Some((1.0, "e")));
    assert_eq!(parse_number_prefix("2 e5"), Some((2.0, "e5")));
    for not_a_number in ["", " ", "abc", "-", "+", ".", "e5", "nan", "inf", "0x10z"] {
        let parsed = parse_number_prefix(not_a_number);
        if not_a_number == "0x10z" {
            assert_eq!(parsed, Some((0.0, "x10z")), "앞의 0만 숫자다");
        } else {
            assert_eq!(parsed, None, "{not_a_number:?}");
        }
    }
    // 유한하지 않은 값은 숫자로 치지 않는다.
    assert_eq!(parse_number_prefix("1e999"), None);
    assert_eq!(decode_hex_utf16le("41004200"), Some("AB".to_string()));
    assert_eq!(decode_hex_utf16le("4100420"), None);
    assert_eq!(decode_hex_utf16le("SAMPLE"), None);
}

// ---------------------------------------------------------------------------
// CASE 잠정 추정
// ---------------------------------------------------------------------------

fn facts_from(ini: &str, image_height: Option<u64>) -> FeiFacts {
    let block = MetaBlock::from_text(0, "1쪽", TAG_FEI_HELIOS, decode_text(ini.as_bytes()), false);
    extract_facts(std::slice::from_ref(&block), 0, image_height)
}

#[test]
fn case_estimate_follows_beam_and_stage_tilt() {
    use CaseGuess::{Case1, Case2, NotIonBeam, OtherTilt, Undetermined};
    let ion = "[Beam]\nBeam=IBeam\n";
    let cases: Vec<(String, CaseGuess, &str)> = vec![
        (
            format!("{ion}[Stage]\nStageT=0.907571211037051"),
            Case1,
            "CASE 1(정면 90° 관찰)로 추정합니다(잠정)",
        ),
        (
            format!("{ion}[Stage]\nStageT=52"),
            Case1,
            "도로 읽어 52.00°",
        ),
        (format!("{ion}[Stage]\nStageT=52 deg"), Case1, "52.00°"),
        (format!("{ion}[Stage]\nStageT=0.875"), Case1, "50.13°"),
        (format!("{ion}[Stage]\nStageT=0.94"), Case1, "53.86°"),
        (
            format!("{ion}[Stage]\nStageT=0"),
            Case2,
            "CASE 2(52° 비스듬히 관찰)로 추정합니다(잠정)",
        ),
        (format!("{ion}[Stage]\nStageT=0.02"), Case2, "1.15°"),
        (format!("{ion}[Stage]\nStageT=-0.03"), Case2, "-1.72°"),
        (format!("{ion}[Stage]\nStageT=0.9 deg"), Case2, "0.90°"),
        (
            format!("{ion}[Stage]\nStageT=0.05"),
            OtherTilt,
            "두 CASE와 다릅니다",
        ),
        (format!("{ion}[Stage]\nStageT=0.86"), OtherTilt, "49.27°"),
        (
            format!("{ion}[Stage]\nStageT=7"),
            OtherTilt,
            "도로 읽어 7.00°",
        ),
        (format!("{ion}[Stage]\nStageT=54.5"), OtherTilt, "54.50°"),
        (
            "[Beam]\nBeam=EBeam\n[Stage]\nStageT=0.907571211037051".to_string(),
            NotIonBeam,
            "전자빔으로 찍은 영상입니다",
        ),
        (
            "[Stage]\nStageT=0.907571211037051".to_string(),
            Undetermined,
            "[Beam] Beam 줄이 없어",
        ),
        (
            "[Beam]\nBeam=XBeam\n[Stage]\nStageT=0".to_string(),
            Undetermined,
            "IBeam(이온빔)도 EBeam(전자빔)도 아닌 값",
        ),
        (ion.to_string(), Undetermined, "스테이지 기울기 값이 없어"),
        (
            format!("{ion}[Stage]\nStageT=120"),
            Undetermined,
            "단위를 정할 수 없어",
        ),
        (
            format!("{ion}[Stage]\nStageT=abc"),
            Undetermined,
            "숫자로 읽을 수 없습니다",
        ),
        (
            format!("{ion}[Stage]\nStageT="),
            Undetermined,
            "숫자로 읽을 수 없습니다",
        ),
        (
            format!("{ion}[IBeam]\nStageTa=0.907571211037051"),
            Case1,
            "[Stage] StageT가 없어 빔 구역의 StageTa를 썼습니다(잠정)",
        ),
        (
            "[BEAM]\nbeam=ibeam\n[STAGE]\nstaget=0.907571211037051".to_string(),
            Case1,
            "이온빔",
        ),
    ];
    for (ini, guess, reason) in &cases {
        let facts = facts_from(ini, None);
        let case = estimate_case(&facts);
        assert_eq!(case.guess, *guess, "{ini:?}: {:?}", case.reasons);
        assert!(
            case.reasons.iter().any(|r| r.contains(reason)),
            "{ini:?}: '{reason}'이(가) 근거에 없다: {:?}",
            case.reasons
        );
        // 근거는 사람이 읽는 문장이다: 빔 → 기울기 → 결론.
        assert!(case.reasons.len() >= 3, "{ini:?}: {:?}", case.reasons);
        assert!(case.reasons[0].starts_with("빔: "), "{ini:?}");
        assert!(case.reasons[1].starts_with("스테이지 기울기"), "{ini:?}");
        assert_eq!(case.beam, facts.beam_kind());
    }

    // 두 기록이 다르면 [Stage] StageT로 판단하되 알린다.
    let facts = facts_from(
        "[Beam]\nBeam=IBeam\n[IBeam]\nStageTa=0\n[Stage]\nStageT=0.907571211037051",
        None,
    );
    let case = estimate_case(&facts);
    assert_eq!(case.guess, Case1);
    assert_eq!(case.tilt_source.as_ref().unwrap().section, "Stage");
    assert!(
        case.reasons
            .iter()
            .any(|r| r
                .contains("주의: [Stage] StageT(52.00°)와 빔 구역의 StageTa(0.00°)가 다릅니다")),
        "{:?}",
        case.reasons
    );

    // 빔 구역은 [Beam] Beam 값이 가리키는 구역이다. 그 구역이 없으면 빔 구역 값도 없다.
    let facts = facts_from("[Beam]\nBeam=IBeam\n[EBeam]\nStageTa=0.9\nHFW=1e-5", None);
    assert_eq!(facts.beam_section, None);
    assert!(facts.beam_stage_ta.is_none() && facts.hfw.is_none());
    let facts = facts_from(
        "[Beam]\nBeam=EBeam\nScan=EScan\n[EBeam]\nHFW=2e-5\n[EScan]\nPixelWidth=1e-8",
        None,
    );
    assert_eq!(facts.beam_section.as_deref(), Some("EBeam"));
    assert_eq!(facts.scan_section.as_deref(), Some("EScan"));
    assert_eq!(facts.hfw.as_ref().unwrap().number, Some(2e-5));
    assert_eq!(facts.scan_pixel_width.as_ref().unwrap().number, Some(1e-8));
    assert_eq!(estimate_case(&facts).guess.label(), "이온빔 아님");
}

// ---------------------------------------------------------------------------
// 픽셀 크기
// ---------------------------------------------------------------------------

#[test]
fn pixel_size_is_read_in_nanometres_and_checked_against_hfw() {
    let head = "[Beam]\nBeam=IBeam\nScan=IScan\n";
    // 모두 있고 서로 맞는다.
    let facts = facts_from(
        &format!(
            "{head}[IBeam]\nHFW=1e-05\n[Scan]\nPixelWidth=1e-08\nPixelHeight=2e-08\n[Image]\nResolutionX=1000"
        ),
        None,
    );
    let pixel = read_pixel_size(&facts, Some(4096));
    assert!((pixel.width_nm.unwrap() - 10.0).abs() < 1e-9);
    assert!((pixel.height_nm.unwrap() - 20.0).abs() < 1e-9);
    let check = pixel.hfw_check.unwrap();
    assert!(check.consistent && !check.resolution_from_tiff, "{check:?}");
    assert_eq!(
        (check.resolution_x, check.hfw_m, check.pixel_width_m),
        (1000.0, 1e-05, 1e-08)
    );
    assert!(pixel.notes.is_empty(), "{:?}", pixel.notes);
    assert_eq!(
        pixel.width_source.as_ref().unwrap().label(),
        "FEI_HELIOS(34682) [Scan] PixelWidth · 7번째 줄"
    );

    // HFW와 1% 넘게 다르면 알린다. 1% 안이면 맞는 것으로 본다.
    for (hfw, consistent) in [
        ("1.02e-05", false),
        ("1.005e-05", true),
        ("0.98e-05", false),
        ("0.995e-05", true),
    ] {
        let facts = facts_from(
            &format!(
                "{head}[IBeam]\nHFW={hfw}\n[Scan]\nPixelWidth=1e-08\n[Image]\nResolutionX=1000"
            ),
            None,
        );
        let pixel = read_pixel_size(&facts, None);
        assert_eq!(pixel.hfw_check.unwrap().consistent, consistent, "HFW={hfw}");
        assert_eq!(
            pixel
                .notes
                .iter()
                .any(|n| n.contains("축척을 확인해 주세요")),
            !consistent,
            "HFW={hfw}: {:?}",
            pixel.notes
        );
    }

    // ResolutionX가 없으면 TIFF 폭으로 견준다.
    let facts = facts_from(
        &format!("{head}[IBeam]\nHFW=1e-05\n[Scan]\nPixelWidth=2e-08"),
        None,
    );
    let pixel = read_pixel_size(&facts, Some(500));
    let check = pixel.hfw_check.unwrap();
    assert!(check.consistent && check.resolution_from_tiff, "{check:?}");
    assert!(
        read_pixel_size(&facts, None).hfw_check.is_none(),
        "가로 화소 수를 모르면 견주지 않는다"
    );

    // PixelWidth가 없으면 HFW ÷ 가로 화소 수로 계산하고 그 사실을 적는다.
    let facts = facts_from(
        &format!("{head}[IBeam]\nHFW=1e-05\n[Image]\nResolutionX=1000"),
        None,
    );
    let pixel = read_pixel_size(&facts, None);
    assert!(pixel.width_from_hfw);
    assert!((pixel.width_nm.unwrap() - 10.0).abs() < 1e-9);
    assert_eq!(pixel.height_nm, None);
    assert_eq!(pixel.width_source.as_ref().unwrap().key, "HFW");
    assert!(
        pixel.notes.iter().any(|n| n.contains("HFW ÷ 가로 화소 수")),
        "{:?}",
        pixel.notes
    );
    // 빔 구역 HFW가 없으면 [Scan] HorFieldsize를 쓴다.
    let facts = facts_from(
        "[Scan]\nHorFieldsize=4e-06\n[Image]\nResolutionX=2000",
        None,
    );
    let pixel = read_pixel_size(&facts, None);
    assert!((pixel.width_nm.unwrap() - 2.0).abs() < 1e-9);
    assert_eq!(pixel.width_source.as_ref().unwrap().key, "HorFieldsize");

    // [Scan]에 없으면 스캔 구역([IScan])의 값을 쓴다. 둘이 다르면 [Scan]을 쓰고 알린다.
    let facts = facts_from(
        &format!("{head}[IScan]\nPixelWidth=5e-09\nPixelHeight=5e-09"),
        None,
    );
    let pixel = read_pixel_size(&facts, None);
    assert!((pixel.width_nm.unwrap() - 5.0).abs() < 1e-9);
    assert_eq!(pixel.width_source.as_ref().unwrap().section, "IScan");
    let facts = facts_from(
        &format!("{head}[Scan]\nPixelWidth=4e-09\n[IScan]\nPixelWidth=5e-09"),
        None,
    );
    let pixel = read_pixel_size(&facts, None);
    assert!((pixel.width_nm.unwrap() - 4.0).abs() < 1e-9);
    assert!(
        pixel
            .notes
            .iter()
            .any(|n| n.contains("[Scan]의 값을 썼습니다")),
        "{:?}",
        pixel.notes
    );

    // 0이나 음수, 숫자가 아닌 값은 쓰지 않는다. 아무것도 없으면 직접 입력하라고 알린다.
    for bad in ["0", "-3.37e-09", "abc", "", "1e999"] {
        let facts = facts_from(
            &format!("[Scan]\nPixelWidth={bad}\nPixelHeight={bad}"),
            None,
        );
        let pixel = read_pixel_size(&facts, Some(100));
        assert_eq!(
            (pixel.width_nm, pixel.height_nm),
            (None, None),
            "PixelWidth={bad}"
        );
        assert!(
            pixel.notes.iter().any(|n| n.contains("직접 입력")),
            "PixelWidth={bad}: {:?}",
            pixel.notes
        );
    }
    // 미터가 아닌 것으로 보이는 값은 읽되 알린다. 넘치는 값은 쓰지 않는다.
    let pixel = read_pixel_size(&facts_from("[Scan]\nPixelWidth=3.37", None), None);
    assert!((pixel.width_nm.unwrap() - 3.37e9).abs() < 1.0);
    assert!(
        pixel
            .notes
            .iter()
            .any(|n| n.contains("현미경 영상으로 보기 어려운 값")),
        "{:?}",
        pixel.notes
    );
    let pixel = read_pixel_size(&facts_from("[Scan]\nPixelWidth=1e305", None), None);
    assert_eq!(pixel.width_nm, None);
}

// ---------------------------------------------------------------------------
// 데이터 바
// ---------------------------------------------------------------------------

/// 데이터 바 시험 한 건: (INI, TIFF 높이, 키, 높이 차, 결론, 설명에 들어갈 말).
type DatabarCase = (
    &'static str,
    Option<u64>,
    Option<u64>,
    Option<u64>,
    Option<u64>,
    &'static str,
);

#[test]
fn metadata_databar_combines_key_and_resolution() {
    let cases: [DatabarCase; 10] = [
        (
            "[Image]\nResolutionY=2048\n[PrivateFei]\nDatabarHeight=140",
            Some(2188),
            Some(140),
            Some(140),
            Some(140),
            "같습니다",
        ),
        (
            "[PrivateFei]\nDatabarHeight=140",
            Some(2188),
            Some(140),
            None,
            Some(140),
            "ResolutionY로는 확인하지 못함",
        ),
        (
            "[Image]\nResolutionY=2048\n[PrivateFei]\nDatabarHeight=100",
            Some(2188),
            Some(100),
            Some(140),
            Some(100),
            "두 줄을 확인해 주세요",
        ),
        (
            "[Image]\nResolutionY=2048\n[PrivateFei]\nDatabarHeight=0",
            Some(2188),
            Some(0),
            Some(140),
            Some(140),
            "TIFF 높이가 ResolutionY보다 140행 큽니다",
        ),
        (
            "[Image]\nResolutionY=2048",
            Some(2188),
            None,
            Some(140),
            Some(140),
            "140행",
        ),
        (
            "[Image]\nResolutionY=2188\n[PrivateFei]\nDatabarHeight=0",
            Some(2188),
            Some(0),
            None,
            Some(0),
            "데이터 바가 없는 것으로 봅니다",
        ),
        (
            "[Image]\nResolutionY=2188",
            Some(2188),
            None,
            None,
            None,
            "단서가 없습니다",
        ),
        (
            "[Image]\nResolutionY=4096",
            Some(2188),
            None,
            None,
            None,
            "단서가 없습니다",
        ),
        (
            "[Image]\nResolutionY=2048",
            None,
            None,
            None,
            None,
            "단서가 없습니다",
        ),
        (
            "[Image]\nResolutionY=20.5\n[PrivateFei]\nDatabarHeight=12.5",
            Some(100),
            None,
            None,
            None,
            "단서가 없습니다",
        ),
    ];
    for (ini, height, key, difference, result, word) in cases {
        let facts = facts_from(ini, height);
        let bar = metadata_databar(&facts);
        assert_eq!(
            (bar.from_key, bar.from_resolution, bar.height),
            (key, difference, result),
            "{ini:?}"
        );
        assert!(bar.note.contains(word), "{ini:?}: {}", bar.note);
        assert_eq!(facts.databar_from_resolution, difference, "{ini:?}");
    }
}

/// 잡음이 있는 영상(밝기 `base` ± `noise`).
fn noisy_image(width: usize, height: usize, base: u8, noise: u32, seed: u64) -> Gray8 {
    let mut rng = SplitMix64::new(seed);
    let data = (0..width * height)
        .map(|_| {
            (i32::from(base) + rng.below(2 * noise + 1) as i32 - noise as i32).clamp(0, 255) as u8
        })
        .collect();
    Gray8 {
        width,
        height,
        data,
    }
}

/// 아래 `rows`행을 데이터 바처럼 칠한다: 균일한 바탕에, 가운데 절반 높이에 글자 같은 세로 획.
fn paint_bar(image: &mut Gray8, rows: usize, background: u8, ink: u8) {
    let top = image.height - rows;
    for y in top..image.height {
        let text_row = (y - top) * 4 >= rows && (y - top) * 4 < rows * 3;
        for x in 0..image.width {
            let in_text = x * 10 >= image.width && x * 10 < image.width * 9;
            let stroke = text_row && in_text && x % 5 < 2;
            image.data[y * image.width + x] = if stroke { ink } else { background };
        }
    }
}

#[test]
fn pixel_databar_estimate_finds_bars_and_nothing_else() {
    // 데이터 바가 있는 영상: 높이의 2%, 6.4%, 20%, 25%.
    for (width, height, rows) in [
        (640, 1000, 20),
        (1024, 1094, 70),
        (400, 300, 60),
        (512, 400, 100),
        (96, 64, 8),
    ] {
        for (background, ink) in [(0, 255), (30, 220), (255, 0)] {
            let mut image = noisy_image(width, height, 110, 25, 7);
            paint_bar(&mut image, rows, background, ink);
            let at = format!("{width}x{height} 띠 {rows}행 바탕 {background}");
            let bar = estimate_databar(&image).unwrap_or_else(|| panic!("{at}: 찾지 못했다"));
            assert_eq!((bar.top_row, bar.height), (height - rows, rows), "{at}");
            assert!(
                (0.5..=1.0).contains(&bar.confidence),
                "{at}: {}",
                bar.confidence
            );
            assert!(
                bar.note.contains(&format!("아래 {rows}행")),
                "{at}: {}",
                bar.note
            );
            assert_eq!(
                estimate_databar(&image),
                Some(bar),
                "{at}: 같은 입력에는 같은 결과"
            );
        }
    }

    // 맨 윗줄이 밝은 구분선(폭 전체 252)인 실제 FEI 꼴의 바: 구분선까지 띠다(장비 정보 DatabarHeight와 같다).
    for (width, height, rows) in [(1536, 1103, 79), (512, 471, 29), (768, 551, 39)] {
        let mut image = noisy_image(width, height, 110, 25, 19);
        paint_bar(&mut image, rows, 0, 255);
        let top = height - rows;
        for v in &mut image.data[top * width..(top + 1) * width] {
            *v = 252;
        }
        let at = format!("{width}x{height} 구분선 있는 띠 {rows}행");
        let bar = estimate_databar(&image).unwrap_or_else(|| panic!("{at}: 찾지 못했다"));
        assert_eq!((bar.top_row, bar.height), (top, rows), "{at}");
        assert!(bar.note.contains("구분선"), "{at}: {}", bar.note);
    }

    // 데이터 바가 없는 영상들.
    let plain = noisy_image(640, 480, 110, 25, 11);
    assert_eq!(estimate_databar(&plain), None, "잡음뿐인 영상");
    assert_eq!(
        estimate_databar(&noisy_image(640, 480, 40, 6, 12)),
        None,
        "어두운 영상"
    );
    let flat = Gray8 {
        width: 640,
        height: 480,
        data: vec![0; 640 * 480],
    };
    assert_eq!(estimate_databar(&flat), None, "완전히 검은 영상");
    // 아래쪽이 어둡고 고르지만 글자가 없다(절연막).
    let mut dark_bottom = noisy_image(640, 480, 110, 25, 13);
    for v in &mut dark_bottom.data[640 * 400..] {
        *v = 0;
    }
    assert_eq!(estimate_databar(&dark_bottom), None, "글자 없는 검은 띠");
    // 아래쪽이 포화됐다.
    let mut bright_bottom = noisy_image(640, 480, 110, 25, 14);
    for v in &mut bright_bottom.data[640 * 420..] {
        *v = 255;
    }
    assert_eq!(estimate_databar(&bright_bottom), None, "글자 없는 흰 띠");
    // 띠가 너무 높거나(30%) 너무 낮다(1%).
    let mut tall = noisy_image(640, 1000, 110, 25, 15);
    paint_bar(&mut tall, 300, 0, 255);
    assert_eq!(estimate_databar(&tall), None, "높이의 30%인 띠");
    let mut thin = noisy_image(640, 1000, 110, 25, 16);
    paint_bar(&mut thin, 10, 0, 255);
    assert_eq!(estimate_databar(&thin), None, "높이의 1%인 띠");
    // 영상 전체가 띠 같은 무늬다(경계가 없다).
    let mut all_bar = noisy_image(320, 240, 110, 25, 17);
    paint_bar(&mut all_bar, 240, 0, 255);
    assert_eq!(estimate_databar(&all_bar), None, "전체가 띠 무늬");

    // 너무 작은 영상, 길이가 맞지 않는 영상: None(panic하지 않는다).
    let tiny = noisy_image(20, 20, 110, 25, 18);
    assert_eq!(estimate_databar(&tiny), None);
    let broken = Gray8 {
        width: 640,
        height: 480,
        data: vec![0; 100],
    };
    assert_eq!(estimate_databar(&broken), None);
    let empty = Gray8 {
        width: 0,
        height: 0,
        data: Vec::new(),
    };
    assert_eq!(estimate_databar(&empty), None);
}

// ---------------------------------------------------------------------------
// 메타 블록 모으기
// ---------------------------------------------------------------------------

/// 4x3 회색 영상에 추가 태그를 붙인 TIFF.
fn tiff_with_tags(extra_tags: Vec<ExtraTag>) -> Vec<u8> {
    let options = WriteOptions {
        extra_tags,
        ..WriteOptions::default()
    };
    write_tiff(4, 3, PixelData::Gray8(&[7; 12]), &options).unwrap()
}

#[test]
fn metadata_blocks_come_from_every_text_tag() {
    let xml = "<?xml version=\"1.0\"?>\r\n<Metadata xmlns=\"x\">\r\n  <Stage tilt=\"0.9\">a=b</Stage>\r\n</Metadata>";
    let xmp = b"<x:xmpmeta xmlns:x=\"adobe:ns:meta/\"><rdf:RDF/></x:xmpmeta>";
    let bytes = tiff_with_tags(vec![
        ExtraTag::ascii(270, "ImageJ=1.53\nunit=nm"),
        ExtraTag::ascii(305, "tiny"),
        ExtraTag::bytes(700, xmp),
        ExtraTag::ascii(34680, "[Beam]\r\nBeam=EBeam\r\n"),
        ExtraTag::ascii(34683, xml),
        ExtraTag::undefined(60000, &[0, 1, 2, 3, 250, 251, 252, 253, 254, 255, 9, 8]),
        ExtraTag::undefined(60001, b"Detector=CDEM mode=SE"),
        ExtraTag::ascii(60002, "   "),
    ]);
    let file = parse(&bytes).unwrap();
    let info = read_fei(&file);
    // 270·700·34680·34683은 내용이 있으면 언제나, 그 밖의 태그는 읽을 만한 글(8자 이상)일 때만.
    let found: Vec<(u16, MetaKind)> = info.blocks.iter().map(|b| (b.tag, b.kind)).collect();
    assert_eq!(
        found,
        [
            (270, MetaKind::Text),
            (700, MetaKind::Xml),
            (34680, MetaKind::Ini),
            (34683, MetaKind::Xml),
            (60001, MetaKind::Text),
        ]
    );
    let names: Vec<&str> = info.blocks.iter().map(|b| b.tag_name).collect();
    assert_eq!(
        names,
        [
            "ImageDescription",
            "XMP",
            "FEI_SFEG",
            "FEI_TITAN",
            "알 수 없음"
        ]
    );
    assert!(
        info.blocks
            .iter()
            .all(|b| b.location == "1쪽" && b.page == 0)
    );

    // 원문은 그대로, 줄 단위로도 볼 수 있다.
    let titan = &info.blocks[3];
    assert_eq!(titan.text, xml);
    assert_eq!(titan.lines.len(), 4);
    assert_eq!(titan.line(3), "  <Stage tilt=\"0.9\">a=b</Stage>");
    assert!(
        titan.sections.is_empty(),
        "XML 줄의 속성을 키=값으로 읽지 않는다"
    );
    assert_eq!(info.blocks[1].text.as_bytes(), xmp);
    // 구역 없는 키=값(ImageDescription)도 찾을 수 있다.
    let description = &info.blocks[0];
    assert_eq!(description.get("", "unit").unwrap().value, "nm");
    assert_eq!(description.find_key("ImageJ")[0].line, 1);

    // 34682가 없으면 34680(FEI_SFEG)에서 값을 읽는다.
    let beam = info.facts.beam.as_ref().unwrap();
    assert_eq!((beam.source.tag, beam.source.tag_name), (34680, "FEI_SFEG"));
    assert_eq!(
        (beam.source.block, beam.source.page, beam.source.line),
        (2, 0, 2)
    );
    assert_eq!(info.case.guess, CaseGuess::NotIonBeam);
    assert!(info.warnings.is_empty(), "{:?}", info.warnings);

    // FEI 태그가 없고 다른 텍스트만 있으면 그 사실을 알린다.
    let plain = read_fei(
        &parse(&tiff_with_tags(vec![ExtraTag::ascii(
            270,
            "ImageJ=1.53\nunit=nm",
        )]))
        .unwrap(),
    );
    assert_eq!(plain.blocks.len(), 1);
    assert!(plain.facts.is_empty());
    assert!(
        plain
            .warnings
            .iter()
            .any(|w| w.contains("FEI 장비 정보 태그") && w.contains("없습니다")),
        "{:?}",
        plain.warnings
    );
    // FEI 태그는 있는데 아는 항목이 하나도 없다.
    let odd = read_fei(
        &parse(&tiff_with_tags(vec![ExtraTag::ascii(
            34682,
            "nothing useful here",
        )]))
        .unwrap(),
    );
    assert!(
        odd.warnings
            .iter()
            .any(|w| w.contains("알려진 항목을 하나도 읽지 못했습니다")),
        "{:?}",
        odd.warnings
    );
    // ImageDescription에 FEI 꼴의 INI가 들어 있으면(다시 저장한 파일) 거기서도 읽는다.
    let resaved = read_fei(
        &parse(&tiff_with_tags(vec![ExtraTag::ascii(
            270,
            "[Beam]\nBeam=IBeam\n[Stage]\nStageT=0",
        )]))
        .unwrap(),
    );
    assert_eq!(resaved.blocks[0].kind, MetaKind::Ini);
    assert_eq!(resaved.case.guess, CaseGuess::Case2);
    assert!(
        resaved.warnings.iter().any(|w| w.contains("34682")),
        "FEI 태그 자체는 없다고 알린다"
    );
}

/// 시험용 base64 인코더(표준 글자표, `=` 채움).
fn base64(data: &[u8]) -> String {
    const TABLE: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::new();
    for chunk in data.chunks(3) {
        let b = [
            chunk[0],
            chunk.get(1).copied().unwrap_or(0),
            chunk.get(2).copied().unwrap_or(0),
        ];
        let n = u32::from(b[0]) << 16 | u32::from(b[1]) << 8 | u32::from(b[2]);
        for i in 0..4 {
            if i <= chunk.len() {
                out.push(char::from(TABLE[(n >> (18 - 6 * i) & 63) as usize]));
            } else {
                out.push('=');
            }
        }
    }
    out
}

/// xT 14.5 Hydra·PFIB 꼴(공개 실제 파일 T03·T05·T09·T17과 같은 배치): 34680에 BOM + XML의 base64 한 줄
/// (끝이 `=`), 34682에 INI, 34683에 XML.
#[test]
fn hydra_style_base64_xml_in_34680_is_not_ini() {
    let xml = "<?xml version=\"1.0\" encoding=\"utf-8\"?><Metadata><Stage><Tilt>0.274032</Tilt></Stage><Note>Ab</Note></Metadata>";
    let mut payload = vec![0xEF, 0xBB, 0xBF];
    payload.extend_from_slice(xml.as_bytes());
    let encoded = base64(&payload);
    assert!(
        encoded.starts_with("77u/PD94") && encoded.ends_with('='),
        "{encoded}"
    );
    let ini = "[User]\r\nDate=08/05/2021\r\n[Beam]\r\nBeam=IBeam\r\nScan=IScan\r\n[IBeam]\r\nStageTa=0.274032\r\nTiltCorrectionIsOn=\r\nTiltCorrectionAngle=\r\n[Stage]\r\nStageT=0.274032\r\n[Scan]\r\nPixelWidth=3.59722e-007\r\nPixelHeight=3.59722e-007\r\n";
    let titan = "<?xml version=\"1.0\"?><Metadata><Beam>IBeam</Beam></Metadata>";
    let bytes = tiff_with_tags(vec![
        ExtraTag::ascii(34680, &encoded),
        ExtraTag::ascii(34682, ini),
        ExtraTag::ascii(34683, titan),
    ]);
    let info = read_fei(&parse(&bytes).unwrap());
    let kinds: Vec<(u16, MetaKind)> = info.blocks.iter().map(|b| (b.tag, b.kind)).collect();
    assert_eq!(
        kinds,
        [
            (34680, MetaKind::Base64Xml),
            (34682, MetaKind::Ini),
            (34683, MetaKind::Xml)
        ]
    );
    let sfeg = &info.blocks[0];
    assert!(
        sfeg.sections.is_empty(),
        "base64 전체가 키인 항목이 생기면 안 된다"
    );
    assert_eq!(sfeg.text, encoded, "원문은 그대로");
    assert_eq!(sfeg.decoded_xml().as_deref(), Some(xml));
    // 값은 34682에서 읽고, 경고가 없다(INI 장비 정보가 있다).
    assert!(info.warnings.is_empty(), "{:?}", info.warnings);
    assert_eq!(info.facts.beam_kind(), BeamKind::Ion);
    assert_eq!(info.facts.stage_t.as_ref().unwrap().source.tag, 34682);
    // 빔 구역의 TiltCorrectionIsOn·Angle은 빈 값으로 저장된다('no'가 아니다). 빈 값도 '있음'으로 읽는다.
    let on = &info.facts.tilt_correction_is_on;
    assert_eq!(on.len(), 1);
    assert_eq!((on[0].raw.as_str(), on[0].as_bool()), ("", None));
    assert_eq!(on[0].copy_line(), "[IBeam] TiltCorrectionIsOn=");
    assert_eq!(info.facts.tilt_correction_angle[0].number, None);
    let states: Vec<(u16, FeiTagState)> = fei_tag_states(&parse(&bytes).unwrap(), &info.blocks)
        .iter()
        .map(|t| (t.tag, t.state))
        .collect();
    assert_eq!(
        states,
        [(34680, FeiTagState::Base64Xml), (34682, FeiTagState::Ini)]
    );

    // 34682 없이 base64 XML만 있으면 "FEI 태그 있음"으로 보지 않고 그 사실을 알린다.
    let only = read_fei(&parse(&tiff_with_tags(vec![ExtraTag::ascii(34680, &encoded)])).unwrap());
    assert!(only.facts.is_empty());
    assert!(
        only.warnings
            .iter()
            .any(|w| w.contains("base64로 인코딩한 XML") && w.contains("34680(FEI_SFEG)")),
        "{:?}",
        only.warnings
    );
    assert!(
        !only.warnings.iter().any(|w| w.contains("알려진 항목")),
        "{:?}",
        only.warnings
    );
}

/// Auto Slice&View 슬라이스 영상 꼴(공개 실제 파일 T05n과 같은 배치): 34682·34683이 count 1의 빈 값.
#[test]
fn empty_fei_tags_get_their_own_guidance() {
    let bytes = tiff_with_tags(vec![ExtraTag::ascii(34682, ""), ExtraTag::ascii(34683, "")]);
    let file = parse(&bytes).unwrap();
    let entry = file.main().unwrap().entry(34682).unwrap();
    assert_eq!(entry.count, 1);
    let info = read_fei(&file);
    assert!(info.blocks.is_empty());
    assert!(info.facts.is_empty());
    let states = fei_tag_states(&file, &info.blocks);
    assert_eq!(states.len(), 1);
    assert_eq!(
        (states[0].tag, states[0].count, states[0].state),
        (34682, 1, FeiTagState::Empty)
    );
    assert!(
        info.warnings
            .iter()
            .any(|w| w.contains("FEI 장비 정보 태그가 비어 있습니다")
                && w.contains("Slice&View")
                && w.contains("nm/px를 직접 넣으세요")),
        "{:?}",
        info.warnings
    );
    assert!(
        !info.warnings.iter().any(|w| w.contains("알려진 항목")
            || w.contains("태그(34682 FEI_HELIOS, 34680 FEI_SFEG)가 없습니다")),
        "{:?}",
        info.warnings
    );
}

#[test]
fn values_prefer_helios_tag_and_the_main_page() {
    // 한 쪽에 34680과 34682가 모두 있으면 34682가 먼저다. 34682에 없는 값은 34680에서 찾는다.
    let bytes = tiff_with_tags(vec![
        ExtraTag::ascii(34680, "[Beam]\nBeam=EBeam\n[Stage]\nStageT=0\n"),
        ExtraTag::ascii(34682, "[Beam]\nBeam=IBeam\n"),
    ]);
    let info = read_fei(&parse(&bytes).unwrap());
    assert_eq!(info.facts.beam.as_ref().unwrap().raw, "IBeam");
    assert_eq!(info.facts.beam.as_ref().unwrap().source.tag, 34682);
    assert_eq!(info.facts.stage_t.as_ref().unwrap().source.tag, 34680);
    assert_eq!(info.case.guess, CaseGuess::Case2);

    // 축소판(1쪽)과 본 영상(2쪽)에 장비 정보가 따로 있으면 주 영상 쪽의 것을 쓴다.
    let mut b = TiffBuilder::classic();
    b.ifd(&[
        b.long(254, &[1]),
        b.long(256, &[4]),
        b.long(257, &[3]),
        b.ascii(
            34682,
            "[Beam]\r\nBeam=EBeam\r\n[Image]\r\nResolutionY=2\r\n",
        ),
    ]);
    b.ifd(&[
        b.long(256, &[400]),
        b.long(257, &[300]),
        b.ascii(
            34682,
            "[Beam]\r\nBeam=IBeam\r\n[Stage]\r\nStageT=0.907571211037051\r\n",
        ),
    ]);
    let file = parse(&b.finish()).unwrap();
    assert_eq!(file.main_page_index(), 1);
    let info = read_fei(&file);
    assert_eq!(info.blocks.len(), 2);
    let locations: Vec<&str> = info.blocks.iter().map(|b| b.location.as_str()).collect();
    assert_eq!(locations, ["1쪽", "2쪽"]);
    let beam = info.facts.beam.as_ref().unwrap();
    assert_eq!(
        (beam.raw.as_str(), beam.source.page, beam.source.block),
        ("IBeam", 1, 1)
    );
    assert_eq!(info.case.guess, CaseGuess::Case1);
    // 주 영상 쪽에 없는 값은 다른 쪽에서라도 찾아 출처와 함께 보인다. 높이 차는 주 영상(300행)으로 계산한다.
    let resolution = info.facts.resolution_y.as_ref().unwrap();
    assert_eq!((resolution.number, resolution.source.page), (Some(2.0), 0));
    assert_eq!(info.facts.databar_from_resolution, Some(298));

    // 자식 IFD(EXIF)에 든 텍스트도 블록으로 나오고, 어디에 있는지 적힌다.
    let mut b = TiffBuilder::classic();
    let exif = b.child_ifd(&[b.ascii(37510, "UserComment: measured after polish")]);
    b.ifd(&[
        b.long(256, &[4]),
        b.long(257, &[3]),
        b.long(34665, &[exif as u32]),
    ]);
    let info = read_fei(&parse(&b.finish()).unwrap());
    assert_eq!(info.blocks.len(), 1);
    assert_eq!(info.blocks[0].location, "1쪽의 EXIF IFD");
    assert_eq!(info.blocks[0].text, "UserComment: measured after polish");
}

// ---------------------------------------------------------------------------
// 텍스트 읽기
// ---------------------------------------------------------------------------

#[test]
fn text_decoding_keeps_content() {
    // 줄바꿈과 탭은 지키고, 끝의 NUL은 뺀다. 가운데 NUL은 줄바꿈으로 바꾼다.
    let ascii = decode_text(b"a=1\r\n\tb=2\0c=3\0\0\0");
    assert_eq!(ascii.text, "a=1\r\n\tb=2\nc=3");
    assert_eq!((ascii.encoding, ascii.replaced), (TextEncoding::Ascii, 0));
    // UTF-8(한글).
    let utf8 = decode_text("메모=구리 패드\n".as_bytes());
    assert_eq!(
        (utf8.text.as_str(), utf8.encoding),
        ("메모=구리 패드\n", TextEncoding::Utf8)
    );
    // UTF-8이 아닌 바이트는 Latin-1로 읽어 내용을 버리지 않는다.
    let latin = decode_text(b"Width=5\xb5m");
    assert_eq!(
        (latin.text.as_str(), latin.encoding),
        ("Width=5\u{b5}m", TextEncoding::Latin1)
    );
    // 제어 문자는 U+FFFD로 바꾸고 센다.
    let control = decode_text(b"ab\x01\x02cd");
    assert_eq!(control.text, "ab\u{fffd}\u{fffd}cd");
    assert_eq!(control.replaced, 2);
    // BOM이 있는 UTF-16(빅 엔디안).
    let mut be = vec![0xfe, 0xff];
    for unit in "HFW=1 µm".encode_utf16() {
        be.extend(unit.to_be_bytes());
    }
    let decoded = decode_text(&be);
    assert_eq!(
        (decoded.text.as_str(), decoded.encoding),
        ("HFW=1 µm", TextEncoding::Utf16Be)
    );
    assert_eq!(decode_text(b"").text, "");
    assert_eq!(decode_text(b"\0\0\0").text, "");
}

#[test]
fn utf8_metadata_with_a_stray_byte_keeps_hangul_and_warns_once() {
    let mut text = "[Beam]\r\nBeam=IBeam\r\n[User]\r\nUserText=한글 시료\r\nNote=20.7 "
        .as_bytes()
        .to_vec();
    text.push(0xB5);
    text.extend(b"m\r\n\0");
    let mut b = TiffBuilder::classic();
    b.ifd(&[
        b.long(256, &[4]),
        b.long(257, &[3]),
        b.bytes(34682, 2, &text),
    ]);
    let info = read_fei(&parse(&b.finish()).unwrap());
    let block = &info.blocks[0];
    let value = |key: &str| block.get("User", key).map(|e| e.value.as_str());
    assert_eq!(value("UserText"), Some("한글 시료"));
    assert_eq!(value("Note"), Some("20.7 µm"));
    assert_eq!(block.encoding, TextEncoding::Utf8Mixed);
    assert_eq!(block.latin1_spots, 1);
    assert_eq!(
        block.encoding_label(),
        "UTF-8(일부 바이트는 Latin-1로 읽음 1곳)"
    );
    assert_eq!(info.facts.beam.as_ref().unwrap().raw, "IBeam");
    assert_eq!(info.warnings.len(), 1, "{:?}", info.warnings);
    assert!(
        info.warnings[0].contains(
            "장비 정보에 읽을 수 없는 글자가 1곳 있습니다. 한글 등이 깨져 보일 수 있습니다. 숫자 줄에는 영향이 없습니다"
        ),
        "{:?}",
        info.warnings
    );

    // 제어 문자가 조금 섞인 경우도 비율과 상관없이 같은 경고를 낸다.
    let mut b = TiffBuilder::classic();
    b.ifd(&[
        b.long(256, &[4]),
        b.long(257, &[3]),
        b.bytes(34682, 2, b"[Beam]\r\nBeam=IBeam\r\nNote=a\x01b\r\n\0"),
    ]);
    let info = read_fei(&parse(&b.finish()).unwrap());
    assert_eq!(info.warnings.len(), 1, "{:?}", info.warnings);
    assert!(info.warnings[0].contains("읽을 수 없는 글자가 1곳 있습니다"));
}

// ---------------------------------------------------------------------------
// 쓰기
// ---------------------------------------------------------------------------

#[test]
fn written_tiffs_read_back_exactly() {
    let (width, height) = (37_u32, 23_u32);
    let pixels8: Vec<u8> = (0..width * height).map(|i| (i * 7 % 256) as u8).collect();
    let pixels16: Vec<u16> = (0..width * height)
        .map(|i| (i * 771 % 65_536) as u16)
        .collect();
    for rows in [None, Some(1), Some(7), Some(23), Some(1000)] {
        let options = WriteOptions {
            rows_per_strip: rows,
            resolution: Some(Resolution {
                x: (300, 1),
                y: (600, 2),
                unit: 2,
            }),
            extra_tags: vec![
                ExtraTag::ascii(34682, "[Beam]\r\nBeam=IBeam\r\n"),
                ExtraTag::ascii(270, "설명 description"),
                ExtraTag::bytes(60000, &[1, 2, 3, 4, 5]),
                ExtraTag::undefined(60001, &[9; 3]),
            ],
            ..WriteOptions::default()
        };
        let strips = u64::from(height.div_ceil(rows.unwrap_or(height).min(height)));
        for bits in [8, 16] {
            let at = format!("RowsPerStrip {rows:?}, {bits}비트");
            let bytes = if bits == 8 {
                write_tiff(width, height, PixelData::Gray8(&pixels8), &options)
            } else {
                write_tiff(width, height, PixelData::Gray16(&pixels16), &options)
            }
            .unwrap_or_else(|e| panic!("{at}: {e}"));
            let file = parse(&bytes).unwrap_or_else(|e| panic!("{at}: {e}"));
            assert!(file.warnings.is_empty(), "{at}: {:?}", file.warnings);
            assert_eq!(
                (file.byte_order.mark(), file.big_tiff),
                ("II", false),
                "{at}"
            );
            let page = &file.pages[0];
            assert_eq!(page.layout, ChunkLayout::Strips { count: strips }, "{at}");
            assert_eq!(page.bits_per_sample, [bits], "{at}");
            assert_eq!(
                (page.compression, page.photometric, page.samples_per_pixel),
                (1, Some(1), 1),
                "{at}"
            );
            assert_eq!(
                (page.x_resolution, page.y_resolution, page.resolution_unit),
                (Some(300.0), Some(300.0), Some(2))
            );
            // 태그는 번호순이어야 한다(TIFF 규칙).
            let tags: Vec<u16> = page.entries.iter().map(|e| e.tag).collect();
            assert!(tags.windows(2).all(|p| p[0] < p[1]), "{at}: {tags:?}");
            assert!(
                page.entries
                    .iter()
                    .all(|e| e.problem.is_none() && !e.truncated),
                "{at}"
            );
            assert_eq!(
                page.entry(270).unwrap().text().unwrap().text,
                "설명 description",
                "{at}"
            );
            assert_eq!(page.entry(34682).unwrap().type_name, "ASCII", "{at}");
            assert_eq!(
                page.entry(34682).unwrap().bytes().unwrap().last(),
                Some(&0),
                "ASCII는 NUL로 끝난다"
            );
            assert_eq!(
                page.entry(60000).unwrap().value,
                Value::Bytes(vec![1, 2, 3, 4, 5]),
                "{at}"
            );
            assert_eq!(page.entry(60000).unwrap().type_name, "BYTE", "{at}");
            assert_eq!(
                page.entry(60001).unwrap().value,
                Value::Bytes(vec![9; 3]),
                "{at}"
            );
            assert_eq!(
                (
                    page.entry(60001).unwrap().type_name,
                    page.entry(60001).unwrap().inline
                ),
                ("UNDEFINED", true)
            );
            let raster = decode_page(&bytes, &file, 0).unwrap_or_else(|e| panic!("{at}: {e}"));
            let want: Vec<u16> = if bits == 8 {
                pixels8.iter().map(|&v| u16::from(v)).collect()
            } else {
                pixels16.clone()
            };
            assert_eq!((raster.bits, &raster.data), (bits as u8, &want), "{at}");
            assert!(
                raster.info.notes.is_empty(),
                "{at}: {:?}",
                raster.info.notes
            );
            assert_eq!(read_fei(&file).facts.beam_kind(), BeamKind::Ion, "{at}");
        }
    }

    // 직접 준 8비트 팔레트(256배 꼴).
    let map: Vec<u16> = (0..768).map(|i| ((i % 256) * 256) as u16).collect();
    let options = WriteOptions {
        palette: Some(Palette::Custom(map)),
        ..WriteOptions::default()
    };
    let bytes = write_tiff(width, height, PixelData::Gray8(&pixels8), &options).unwrap();
    let file = parse(&bytes).unwrap();
    let raster = decode_page(&bytes, &file, 0).unwrap();
    assert_eq!(raster.info.palette_scale, PaletteScale::Times256);
    let gray = raster.to_gray();
    assert_eq!(gray.bits, 8);
    assert!(
        gray.data
            .iter()
            .zip(&pixels8)
            .all(|(&a, &b)| a == u16::from(b))
    );
}

#[test]
fn writer_rejects_bad_requests() {
    let pixels = [0_u8; 12];
    let ok = WriteOptions::default();
    let cases: Vec<(Result<Vec<u8>, TiffError>, &str)> = vec![
        (
            write_tiff(0, 3, PixelData::Gray8(&pixels), &ok),
            "폭과 높이는 1 이상",
        ),
        (
            write_tiff(4, 0, PixelData::Gray8(&pixels), &ok),
            "폭과 높이는 1 이상",
        ),
        (
            write_tiff(5, 3, PixelData::Gray8(&pixels), &ok),
            "화소 수가 맞지 않습니다",
        ),
        (
            write_tiff(
                4,
                3,
                PixelData::Gray8(&pixels),
                &WriteOptions {
                    rows_per_strip: Some(0),
                    ..WriteOptions::default()
                },
            ),
            "RowsPerStrip은 1 이상",
        ),
        (
            write_tiff(
                4,
                3,
                PixelData::Gray8(&pixels),
                &WriteOptions {
                    extra_tags: vec![ExtraTag::ascii(256, "x")],
                    ..WriteOptions::default()
                },
            ),
            "추가 태그로 줄 수 없습니다",
        ),
        (
            write_tiff(
                4,
                3,
                PixelData::Gray8(&pixels),
                &WriteOptions {
                    extra_tags: vec![ExtraTag::ascii(270, "a"), ExtraTag::ascii(270, "b")],
                    ..WriteOptions::default()
                },
            ),
            "두 번 들어 있습니다",
        ),
        (
            write_tiff(
                4,
                3,
                PixelData::Gray8(&pixels),
                &WriteOptions {
                    palette: Some(Palette::Custom(vec![0; 100])),
                    ..WriteOptions::default()
                },
            ),
            "ColorMap 길이가 맞지 않습니다",
        ),
    ];
    for (result, part) in cases {
        let err = result.expect_err(part);
        assert!(matches!(err, TiffError::InvalidInput(_)), "{part}: {err:?}");
        assert!(err.message().contains(part), "{part}: {err}");
        assert_eq!(err.kind_label(), "잘못된 요청");
    }
    assert!(write_tiff(4, 3, PixelData::Gray8(&pixels), &ok).is_ok());
}
