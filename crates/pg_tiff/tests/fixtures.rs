//! `tools/gen_tiff_fixtures.py`가 Pillow(libtiff)와 tifffile로 만든 fixture 전부에서,
//! 구조는 tifffile이 읽은 값과, 화소는 원본 배열에서 따로 계산한 기대값과 정확히 같은지 본다.
//!
//! 화소 시험은 압축 방식별로 나눠 두었다. 어느 압축에서 틀렸는지 시험 이름으로 바로 보인다.

mod common;

use std::collections::BTreeSet;

use common::{Case, fixture_dir, manifest, read_expected, read_fixture};
use pg_tiff::fei::{CaseGuess, TAG_FEI_HELIOS, read_fei};
use pg_tiff::{ChunkLayout, PaletteScale, Raster, TiffError, TiffFile, decode_page, parse, tags};

fn opt<T: ToString>(value: Option<T>) -> String {
    value.map_or_else(|| "없음".to_string(), |v| v.to_string())
}

/// 값이 기대와 다르면 문제 목록에 적는다.
fn check(problems: &mut Vec<String>, case: &Case, what: &str, got: impl ToString, want: &str) {
    let got = got.to_string();
    if got != want {
        problems.push(format!("{}: {what} = {got} (기대 {want})", case.file()));
    }
}

fn good_cases() -> Vec<Case> {
    manifest()
        .into_iter()
        .filter(|c| !c.is_error_case())
        .collect()
}

#[test]
fn manifest_and_folder_list_the_same_files() {
    let cases = manifest();
    let listed: BTreeSet<String> = cases.iter().map(|c| c.file().to_string()).collect();
    assert_eq!(
        listed.len(),
        cases.len(),
        "manifest에 같은 파일이 두 번 있습니다"
    );

    let mut on_disk = BTreeSet::new();
    let mut total = 0_u64;
    for item in std::fs::read_dir(fixture_dir()).expect("fixture 폴더") {
        let item = item.expect("폴더 항목");
        let name = item.file_name().to_string_lossy().to_string();
        total += item.metadata().expect("파일 정보").len();
        if name.ends_with(".tif") {
            on_disk.insert(name);
        }
    }
    assert_eq!(listed, on_disk, "manifest와 폴더의 .tif 목록이 다릅니다");
    assert!(
        total <= 2 * 1024 * 1024,
        "fixture 합계가 2MB를 넘습니다({total}바이트)"
    );

    let good = cases.iter().filter(|c| !c.is_error_case()).count();
    let bad = cases.len() - good;
    assert!(
        good >= 80,
        "화소를 견주는 fixture가 너무 적습니다({good}개)"
    );
    assert!(
        bad >= 10,
        "지원하지 않는 구성 fixture가 너무 적습니다({bad}개)"
    );
}

#[test]
fn structure_matches_tifffile_for_every_fixture() {
    let mut problems = Vec::new();
    let mut checked = 0;
    for case in &good_cases() {
        let bytes = read_fixture(case.file());
        let file = match parse(&bytes) {
            Ok(file) => file,
            Err(e) => {
                problems.push(format!("{}: 구조를 읽지 못함: {e}", case.file()));
                continue;
            }
        };
        checked += 1;
        check(
            &mut problems,
            case,
            "order",
            file.byte_order.mark(),
            case.get("order"),
        );
        check(
            &mut problems,
            case,
            "big",
            u8::from(file.big_tiff),
            case.get("big"),
        );
        check(
            &mut problems,
            case,
            "pages",
            file.pages.len(),
            case.get("pages"),
        );
        check(
            &mut problems,
            case,
            "main",
            file.main_page_index(),
            case.get("main"),
        );
        check(
            &mut problems,
            case,
            "file_len",
            file.file_len,
            &bytes.len().to_string(),
        );
        let Some(page) = file.main() else {
            problems.push(format!("{}: 주 영상 쪽이 없음", case.file()));
            continue;
        };
        check(&mut problems, case, "w", opt(page.width), case.get("w"));
        check(&mut problems, case, "h", opt(page.height), case.get("h"));
        let bits: Vec<String> = page.bits_per_sample.iter().map(u16::to_string).collect();
        check(
            &mut problems,
            case,
            "fbits",
            bits.join("/"),
            case.get("fbits"),
        );
        check(
            &mut problems,
            case,
            "spp",
            page.samples_per_pixel,
            case.get("spp"),
        );
        check(
            &mut problems,
            case,
            "comp",
            page.compression,
            case.get("comp"),
        );
        check(
            &mut problems,
            case,
            "photo",
            opt(page.photometric),
            case.get("photo"),
        );
        check(
            &mut problems,
            case,
            "planar",
            page.planar_config,
            case.get("planar"),
        );
        check(
            &mut problems,
            case,
            "pred",
            page.predictor,
            case.get("pred"),
        );
        match page.layout {
            ChunkLayout::Strips { count } => {
                check(&mut problems, case, "layout", "strips", case.get("layout"));
                check(&mut problems, case, "chunks", count, case.get("chunks"));
                if let Some(rps) = case.opt("rps") {
                    check(&mut problems, case, "rps", opt(page.rows_per_strip), rps);
                }
            }
            ChunkLayout::Tiles {
                tile_width,
                tile_length,
                count,
            } => {
                check(&mut problems, case, "layout", "tiles", case.get("layout"));
                check(&mut problems, case, "chunks", count, case.get("chunks"));
                check(
                    &mut problems,
                    case,
                    "tw",
                    tile_width,
                    case.opt("tw").unwrap_or("없음"),
                );
                check(
                    &mut problems,
                    case,
                    "tl",
                    tile_length,
                    case.opt("tl").unwrap_or("없음"),
                );
            }
            ChunkLayout::None => {
                problems.push(format!("{}: 화소 위치 태그를 찾지 못함", case.file()))
            }
        }
        let tag_list: Vec<String> = page.entries.iter().map(|e| e.tag.to_string()).collect();
        check(
            &mut problems,
            case,
            "tags",
            tag_list.join(","),
            case.get("tags"),
        );

        // 모든 항목이 문제 없이, 이름과 함께 읽혀야 한다.
        for ifd in file.all_ifds() {
            for entry in &ifd.entries {
                if entry.problem.is_some() || entry.truncated {
                    problems.push(format!(
                        "{}: {} 태그 {} 에 문제: {:?}",
                        case.file(),
                        ifd.label,
                        entry.tag,
                        entry.problem
                    ));
                }
                if entry.name == tags::UNKNOWN || entry.type_name == tags::UNKNOWN {
                    problems.push(format!(
                        "{}: 태그 {} 의 이름·형식을 모름",
                        case.file(),
                        entry.tag
                    ));
                }
                if entry.count != 0 && entry.value.is_empty() {
                    problems.push(format!(
                        "{}: 태그 {} 의 값이 비어 있음",
                        case.file(),
                        entry.tag
                    ));
                }
            }
        }

        // 경고는 "전부 축소판"인 파일에서만 나와야 한다.
        if case.flag("allthumbs") {
            if !file.warnings.iter().any(|w| w.contains("축소판")) {
                problems.push(format!(
                    "{}: 축소판 경고가 없음: {:?}",
                    case.file(),
                    file.warnings
                ));
            }
        } else if !file.warnings.is_empty() {
            problems.push(format!("{}: 뜻밖의 경고: {:?}", case.file(), file.warnings));
        }
    }
    assert!(
        checked >= 80,
        "구조를 견준 fixture가 너무 적습니다({checked}개)"
    );
    assert!(
        problems.is_empty(),
        "구조 불일치 {}건:\n{}",
        problems.len(),
        problems.join("\n")
    );
}

#[test]
fn structure_line_reads_like_the_copy_sheet() {
    let expected = [
        (
            "gray8_none.tif",
            "TIFF(II) 1쪽 · 67x43 · 8비트 · 회색 · 압축 없음 · 스트립 1개",
        ),
        (
            "gray16_be.tif",
            "TIFF(MM) 1쪽 · 67x43 · 16비트 · 회색 · 압축 없음 · 스트립 1개",
        ),
        (
            "gray8_bigtiff.tif",
            "BigTIFF(II) 1쪽 · 67x43 · 8비트 · 회색 · 압축 없음 · 스트립 1개",
        ),
        (
            "fei_pal257.tif",
            "TIFF(II) 1쪽 · 67x43 · 8비트 · 팔레트(회색) · 압축 없음 · 스트립 1개",
        ),
        (
            "palcolor_lzw.tif",
            "TIFF(II) 1쪽 · 67x43 · 8비트 · 팔레트(색) · LZW · 스트립 1개",
        ),
        (
            "wiz_gray8_packbits.tif",
            "TIFF(II) 1쪽 · 67x43 · 8비트 · 회색(WhiteIsZero) · PackBits · 스트립 1개",
        ),
        (
            "rgb16_planar_be_tiles.tif",
            "TIFF(MM) 1쪽 · 67x43 · 16비트x3 · RGB · Deflate · 타일 27개(32x16)",
        ),
        (
            "gray8_deflate32946.tif",
            "TIFF(II) 1쪽 · 67x43 · 8비트 · 회색 · Deflate(옛 번호) · 스트립 1개",
        ),
        (
            "pages_thumb_first.tif",
            "TIFF(II) 3쪽(주 영상 2쪽째) · 67x43 · 8비트 · 회색 · 압축 없음 · 스트립 1개",
        ),
    ];
    for (name, line) in expected {
        let file = parse(&read_fixture(name)).unwrap_or_else(|e| panic!("{name}: {e}"));
        assert_eq!(file.structure_line(), line, "{name}");
    }
}

fn scale_name(scale: PaletteScale) -> &'static str {
    match scale {
        PaletteScale::NotPalette => "none",
        PaletteScale::Times257 => "257",
        PaletteScale::Times256 => "256",
        PaletteScale::Full16 => "full",
    }
}

/// 첫 불일치 위치를 알려 주는 비교.
fn compare_pixels(problems: &mut Vec<String>, case: &Case, what: &str, got: &[u16], want: &[u16]) {
    if got.len() != want.len() {
        problems.push(format!(
            "{}: {what} 길이 {} (기대 {})",
            case.file(),
            got.len(),
            want.len()
        ));
        return;
    }
    if let Some(i) = got.iter().zip(want).position(|(a, b)| a != b) {
        let wrong = got.iter().zip(want).filter(|(a, b)| a != b).count();
        problems.push(format!(
            "{}: {what} 값이 {wrong}곳에서 다름. 첫 불일치는 {i}번째: {} (기대 {})",
            case.file(),
            got[i],
            want[i]
        ));
    }
}

fn check_raster(problems: &mut Vec<String>, case: &Case, file: &TiffFile, bytes: &[u8]) {
    let raster = match decode_page(bytes, file, file.main_page_index()) {
        Ok(raster) => raster,
        Err(e) => {
            problems.push(format!("{}: 화소를 읽지 못함: {e}", case.file()));
            return;
        }
    };
    check(problems, case, "width", raster.width, case.get("w"));
    check(problems, case, "height", raster.height, case.get("h"));
    check(problems, case, "ch", raster.channels, case.get("ch"));
    check(problems, case, "rbits", raster.bits, case.get("rbits"));
    let want = read_expected(case.get("expect"));
    compare_pixels(problems, case, "화소", &raster.data, &want);

    let info = &raster.info;
    check(
        problems,
        case,
        "palette",
        u8::from(info.was_palette),
        case.get("palette"),
    );
    check(
        problems,
        case,
        "palgray",
        u8::from(info.palette_is_gray),
        case.get("palgray"),
    );
    check(
        problems,
        case,
        "scale",
        scale_name(info.palette_scale),
        case.get("scale"),
    );
    check(
        problems,
        case,
        "rgb",
        u8::from(info.was_rgb),
        case.get("rgb"),
    );
    check(
        problems,
        case,
        "rgbgray",
        u8::from(info.rgb_is_gray),
        case.get("rgbgray"),
    );
    check(
        problems,
        case,
        "wiz",
        u8::from(info.white_is_zero),
        case.get("wiz"),
    );
    check(
        problems,
        case,
        "alpha",
        u8::from(info.alpha_dropped),
        case.get("alpha"),
    );
    let file_bits = case.get("fbits").split('/').next().unwrap_or("");
    check(problems, case, "file_bits", info.file_bits, file_bits);

    // Predictor=2가 적혀 있지만 적용하지 않은 파일은 그 사실을 알려야 한다.
    let predictor_note = info.notes.iter().any(|n| n.contains("Predictor=2"));
    if predictor_note != case.flag("prednote") {
        problems.push(format!(
            "{}: Predictor 안내가 {} (기대 {}): {:?}",
            case.file(),
            predictor_note,
            case.flag("prednote"),
            info.notes
        ));
    }
    // 알파를 버렸으면 그것도 알려야 한다.
    if info.alpha_dropped && !info.notes.iter().any(|n| n.contains("알파")) {
        problems.push(format!("{}: 알파를 버렸다는 안내가 없음", case.file()));
    }

    // 회색 한 채널.
    let gray = raster.to_gray();
    check(problems, case, "gray ch", gray.channels, "1");
    check(problems, case, "graybits", gray.bits, case.get("graybits"));
    let want_gray = read_expected(case.get("gray"));
    compare_pixels(problems, case, "회색 화소", &gray.data, &want_gray);
    let moved: Raster = raster.clone().into_gray();
    if moved != gray {
        problems.push(format!(
            "{}: into_gray와 to_gray의 결과가 다름",
            case.file()
        ));
    }

    // 8비트 회색: 8비트는 값 그대로, 16비트는 창으로 줄인다.
    let windowed =
        raster.to_u8_percentile(pg_tiff::DEFAULT_LO_PERCENT, pg_tiff::DEFAULT_HI_PERCENT);
    if windowed.image.data.len() != raster.width * raster.height {
        problems.push(format!("{}: 8비트 영상의 길이가 다름", case.file()));
    }
    if gray.bits == 8 {
        let same = windowed
            .image
            .data
            .iter()
            .zip(&want_gray)
            .all(|(&a, &b)| u16::from(a) == b);
        if windowed.windowed || (windowed.lo, windowed.hi) != (0, 255) || !same {
            problems.push(format!("{}: 8비트 값이 그대로 넘어오지 않음", case.file()));
        }
    } else if !windowed.windowed || windowed.lo > windowed.hi {
        problems.push(format!(
            "{}: 16비트 창이 이상함(lo {}, hi {}, windowed {})",
            case.file(),
            windowed.lo,
            windowed.hi,
            windowed.windowed
        ));
    }

    // 같은 입력에는 같은 결과.
    match decode_page(bytes, file, file.main_page_index()) {
        Ok(again) if again == raster => {}
        _ => problems.push(format!("{}: 두 번 읽은 결과가 다름", case.file())),
    }
}

/// 압축 번호가 `codes`에 드는 fixture 전부의 화소를 견준다.
fn pixels_match(codes: &[u64], at_least: usize) {
    let mut problems = Vec::new();
    let mut checked = 0;
    for case in &good_cases() {
        if !codes.contains(&case.num("comp")) {
            continue;
        }
        let bytes = read_fixture(case.file());
        match parse(&bytes) {
            Ok(file) => check_raster(&mut problems, case, &file, &bytes),
            Err(e) => problems.push(format!("{}: 구조를 읽지 못함: {e}", case.file())),
        }
        checked += 1;
    }
    assert!(
        checked >= at_least,
        "압축 {codes:?} fixture가 너무 적습니다({checked}개, 적어도 {at_least}개)"
    );
    assert!(
        problems.is_empty(),
        "압축 {codes:?} fixture {checked}개 가운데 불일치 {}건:\n{}",
        problems.len(),
        problems.join("\n")
    );
}

#[test]
fn pixels_match_for_uncompressed_fixtures() {
    pixels_match(&[1], 25);
}

#[test]
fn pixels_match_for_lzw_fixtures() {
    pixels_match(&[5], 14);
}

#[test]
fn pixels_match_for_deflate_fixtures() {
    pixels_match(&[8, 32946], 20);
}

#[test]
fn pixels_match_for_packbits_fixtures() {
    pixels_match(&[32773], 7);
}

#[test]
fn every_page_of_multi_page_files_decodes() {
    let g8 = read_expected("gray8.bin");
    let g16 = read_expected("gray16.bin");
    // 축소판은 원본을 4화소마다 하나씩 뽑은 것이다(17x11).
    let thumb: Vec<u16> = (0..43)
        .step_by(4)
        .flat_map(|y| (0..67).step_by(4).map(move |x| (y, x)))
        .map(|(y, x)| g8[y * 67 + x])
        .collect();

    let bytes = read_fixture("pages_thumb_first.tif");
    let file = parse(&bytes).unwrap();
    assert_eq!(file.pages.len(), 3);
    assert_eq!(file.main_page_index(), 1);
    let flags: Vec<bool> = file.pages.iter().map(|p| p.is_thumbnail).collect();
    assert_eq!(flags, [true, false, false]);
    assert!(
        file.pages[0].summary().ends_with("· 축소판"),
        "{}",
        file.pages[0].summary()
    );
    let page0 = decode_page(&bytes, &file, 0).unwrap();
    assert_eq!((page0.width, page0.height, page0.bits), (17, 11, 8));
    assert_eq!(page0.data, thumb);
    assert_eq!(decode_page(&bytes, &file, 1).unwrap().data, g8);
    let page2 = decode_page(&bytes, &file, 2).unwrap();
    assert_eq!((page2.bits, &page2.data), (16, &g16));
    // 없는 쪽은 오류다(panic이 아니라).
    let err = decode_page(&bytes, &file, 3).unwrap_err();
    assert!(matches!(err, TiffError::InvalidInput(_)), "{err:?}");
    assert!(err.message().contains("4쪽은 없습니다"), "{err}");

    let bytes = read_fixture("pages_all_thumbs.tif");
    let file = parse(&bytes).unwrap();
    assert!(file.pages.iter().all(|p| p.is_thumbnail));
    assert_eq!(file.main_page_index(), 1, "전부 축소판이면 가장 큰 쪽");
    assert!(
        file.warnings
            .iter()
            .any(|w| w.contains("2쪽을 주 영상으로")),
        "{:?}",
        file.warnings
    );
    assert_eq!(decode_page(&bytes, &file, 0).unwrap().data, thumb);
    assert_eq!(decode_page(&bytes, &file, 1).unwrap().data, g8);
    assert_eq!(decode_page(&bytes, &file, 2).unwrap().data, thumb);
}

#[test]
fn unsupported_fixtures_say_exactly_what_is_unsupported() {
    let mut problems = Vec::new();
    let mut checked = 0;
    for case in manifest().iter().filter(|c| c.is_error_case()) {
        checked += 1;
        let bytes = read_fixture(case.file());
        let file = match parse(&bytes) {
            Ok(file) => file,
            Err(e) => {
                problems.push(format!("{}: 구조는 읽혀야 하는데 실패: {e}", case.file()));
                continue;
            }
        };
        match decode_page(&bytes, &file, file.main_page_index()) {
            Ok(_) => problems.push(format!("{}: 지원하지 않는 구성인데 읽힘", case.file())),
            Err(e) => {
                if !matches!(e, TiffError::Unsupported(_)) {
                    problems.push(format!(
                        "{}: 오류 종류가 '지원하지 않음'이 아님: {e:?}",
                        case.file()
                    ));
                }
                if !e.message().contains(case.get("error")) {
                    problems.push(format!(
                        "{}: 오류 문장에 '{}'이(가) 없음: {e}",
                        case.file(),
                        case.get("error")
                    ));
                }
                if !e.message().contains("지원하지 않습니다") {
                    problems.push(format!(
                        "{}: 오류 문장이 한국어 안내가 아님: {e}",
                        case.file()
                    ));
                }
            }
        }
    }
    assert!(
        checked >= 10,
        "지원하지 않는 구성 fixture가 너무 적습니다({checked}개)"
    );
    assert!(problems.is_empty(), "{}", problems.join("\n"));
}

#[test]
fn fei_fixtures_carry_device_metadata() {
    let mut checked = 0;
    for case in good_cases().iter().filter(|c| c.flag("fei")) {
        checked += 1;
        let name = case.file();
        let file = parse(&read_fixture(name)).unwrap();
        let info = read_fei(&file);
        let block = info
            .blocks
            .iter()
            .find(|b| b.tag == TAG_FEI_HELIOS)
            .unwrap_or_else(|| panic!("{name}: 34682 블록이 없음"));
        assert_eq!(block.tag_name, "FEI_HELIOS", "{name}");
        assert_eq!(
            block.get("Stage", "StageT").map(|e| e.value.as_str()),
            Some("0.907571211037051")
        );
        assert_eq!(
            block.get("user", "usertext").map(|e| e.value.as_str()),
            Some("FIXTURE synthetic CD=512.3nm")
        );

        let tilt = info.facts.stage_t.as_ref().expect("StageT");
        assert_eq!(tilt.number, Some(0.907571211037051), "{name}");
        assert_eq!(tilt.source.section, "Stage");
        assert_eq!(tilt.source.raw_line, "StageT=0.907571211037051");
        assert_eq!(block.line(tilt.source.line), "StageT=0.907571211037051");
        assert_eq!(
            info.case.guess,
            CaseGuess::Case1,
            "{name}: {:?}",
            info.case.reasons
        );
        let nm = info.pixel.width_nm.expect("픽셀 폭");
        assert!((nm - 3.37).abs() < 1e-9, "{name}: {nm}");
        let hfw = info.pixel.hfw_check.expect("HFW 검사");
        assert!(
            hfw.consistent && !hfw.resolution_from_tiff,
            "{name}: {hfw:?}"
        );
        assert_eq!(info.databar.from_key, Some(5), "{name}");
        assert_eq!(
            info.databar.from_resolution,
            Some(5),
            "{name}: TIFF 높이 43 − ResolutionY 38"
        );
        assert_eq!(info.databar.height, Some(5), "{name}");
        assert!(info.warnings.is_empty(), "{name}: {:?}", info.warnings);
    }
    assert_eq!(checked, 2);

    // ImageDescription도 블록으로 나온다.
    let file = parse(&read_fixture("fei_pal257.tif")).unwrap();
    let info = read_fei(&file);
    let description = info.blocks.iter().find(|b| b.tag == 270).expect("270 블록");
    assert_eq!(description.text, "fixture description line");
    // 장비 정보가 없는 파일은 그 사실을 알린다.
    let plain = read_fei(&parse(&read_fixture("gray8_none.tif")).unwrap());
    assert!(plain.facts.is_empty());
    assert_eq!(plain.case.guess, CaseGuess::Undetermined);
    assert!(
        plain.warnings.iter().any(|w| w.contains("34682")),
        "{:?}",
        plain.warnings
    );
}
