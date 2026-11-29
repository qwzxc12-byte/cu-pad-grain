//! 어떤 바이트열에도 panic하지 않는지 본다.
//!
//! - 작은 파일의 모든 접두 길이(잘린 파일)
//! - 고정 시드로 만든 변형 수만 건(구조 영역에 치우친 바이트 바꾸기, 큰 수 덮어쓰기, 자르기)
//! - 머리말만 맞고 나머지는 무작위인 파일, 태그 번호만 그럴듯한 무작위 IFD
//! - 장비 정보 텍스트의 변형
//!
//! 읽기에 성공한 결과는 스스로 앞뒤가 맞아야 한다(길이, 값 범위). 난수는 모두 고정 시드라
//! 같은 실행 파일에서는 늘 같은 경우를 본다.

mod common;

use common::{TiffBuilder, read_fixture};
use pg_tiff::fei::{
    MAX_PARSED_LINES, MetaBlock, estimate_case, extract_facts, metadata_databar, read_fei,
    read_pixel_size,
};
use pg_tiff::parse::MAX_WARNINGS;
use pg_tiff::rng::SplitMix64;
use pg_tiff::sample::{SampleSpec, sample_fei_tiff, sample_ini};
use pg_tiff::{
    DecodeOptions, Raster, TiffFile, decode_ifd, decode_ifd_with, decode_page, decode_text,
    estimate_databar, parse, tags,
};

#[derive(Default, Debug)]
struct Tally {
    cases: usize,
    parsed: usize,
    decoded: usize,
}

/// 시험이 panic으로 끝날 때 어느 파일의 몇 번째 경우였는지 알려 준다(다시 만들어 볼 수 있게).
struct Context<'a> {
    name: &'a str,
    detail: usize,
}

impl Drop for Context<'_> {
    fn drop(&mut self) {
        if std::thread::panicking() {
            eprintln!("panic이 난 경우: {} / {}", self.name, self.detail);
        }
    }
}

/// 디코드에 성공한 결과가 스스로 앞뒤가 맞는지 본다.
fn check_raster(raster: &Raster) {
    assert!(
        raster.channels == 1 || raster.channels == 3,
        "채널 {}",
        raster.channels
    );
    assert!(
        raster.bits == 8 || raster.bits == 16,
        "비트 {}",
        raster.bits
    );
    assert!(raster.width > 0 && raster.height > 0);
    let pixels = raster.width * raster.height;
    assert_eq!(raster.data.len(), pixels * raster.channels);
    if raster.bits == 8 {
        assert!(raster.data.iter().all(|&v| v <= 255));
    }
    let gray = raster.to_gray();
    assert_eq!((gray.channels, gray.data.len()), (1, pixels));
    let windowed =
        raster.to_u8_percentile(pg_tiff::DEFAULT_LO_PERCENT, pg_tiff::DEFAULT_HI_PERCENT);
    assert_eq!(windowed.image.data.len(), pixels);
    assert!(windowed.lo <= windowed.hi);
    if let Some(bar) = estimate_databar(&windowed.image) {
        assert_eq!(bar.top_row + bar.height, raster.height);
        assert!((0.0..=1.0).contains(&bar.confidence));
    }
}

/// 공개 API를 한 바퀴 돈다. panic하지 않아야 한다.
fn exercise(bytes: &[u8], tally: &mut Tally) {
    tally.cases += 1;
    let Ok(file) = parse(bytes) else {
        return;
    };
    tally.parsed += 1;
    assert_eq!(file.file_len, bytes.len() as u64);
    assert!(!file.pages.is_empty());
    assert!(file.main_page_index() < file.pages.len());
    assert!(file.warnings.len() <= MAX_WARNINGS + 1);
    assert!(!file.structure_line().is_empty());
    for ifd in file.all_ifds() {
        assert!(!ifd.summary().is_empty());
        for entry in &ifd.entries {
            assert!(entry.value_preview(60).chars().count() <= 61);
            let _ = entry.text();
            let _ = entry.first_u64();
            let _ = entry.first_f64();
            let _ = entry.unsigned_values();
            if entry.problem.is_some() {
                assert!(
                    entry.truncated
                        || entry.value.is_empty()
                        || tags::type_size(entry.field_type).is_none()
                );
            }
        }
        let strict = decode_ifd(bytes, &file, ifd);
        if let Ok(raster) = &strict {
            check_raster(raster);
            tally.decoded += 1;
        }
        // 관대 모드도 panic하지 않고, 엄격하게 읽히는 파일은 똑같이 읽는다.
        let lenient = decode_ifd_with(
            bytes,
            &file,
            ifd,
            &DecodeOptions {
                allow_truncated: true,
            },
        );
        match (&strict, &lenient) {
            (Ok(a), Ok(b)) => assert_eq!(a, b),
            (_, Ok(b)) => {
                check_raster(b);
                assert!(b.info.truncated_rows <= b.height);
            }
            _ => {}
        }
    }
    // 없는 쪽 번호도 오류로 돌아와야 한다.
    assert!(decode_page(bytes, &file, file.pages.len()).is_err());
    exercise_fei(&file);
}

fn exercise_fei(file: &TiffFile) {
    let info = read_fei(file);
    let listed: usize = info.facts.groups().iter().map(|g| g.facts.len()).sum();
    assert_eq!(listed == 0, info.facts.is_empty());
    assert!(!info.case.reasons.is_empty());
    assert!(!info.databar.note.is_empty());
    for block in &info.blocks {
        assert!(block.lines.len() <= MAX_PARSED_LINES);
        let _ = block.find_key("StageT");
        let _ = block.get("Beam", "Beam");
        let _ = block.line(0);
        let _ = block.line(usize::MAX);
    }
    for group in info.facts.groups() {
        for fact in group.facts {
            assert!(!fact.copy_line().is_empty());
            assert!(!fact.source.label().is_empty());
        }
    }
}

// ---------------------------------------------------------------------------
// 잘린 파일
// ---------------------------------------------------------------------------

#[test]
fn every_prefix_of_small_files_is_handled() {
    let names = [
        "gray8_none.tif",
        "gray8_lzw.tif",
        "gray8_packbits.tif",
        "gray8_deflate_pred.tif",
        "gray16_deflate_pred.tif",
        "gray16_be_deflate_pred.tif",
        "gray8_tiles32.tif",
        "gray8_bigtiff.tif",
        "gray16_bigtiff_be_tiles.tif",
        "rgb8_planar.tif",
        "rgba8_lzw_pred.tif",
        "palgray_lzw_pred.tif",
        "palcolor_none.tif",
        "pages_thumb_first.tif",
        "fei_pal257.tif",
    ];
    let mut files: Vec<(String, Vec<u8>)> = names
        .iter()
        .map(|n| ((*n).to_string(), read_fixture(n)))
        .collect();
    let sample = SampleSpec {
        width: 96,
        height: 64,
        ..SampleSpec::default()
    };
    files.push(("합성 예시 96x64".to_string(), sample_fei_tiff(&sample)));

    let mut tally = Tally::default();
    for (name, bytes) in &files {
        for len in 0..bytes.len() {
            let _context = Context { name, detail: len };
            exercise(&bytes[..len], &mut tally);
        }
        // 온전한 파일은 읽혀야 한다.
        let file = parse(bytes).unwrap_or_else(|e| panic!("{name}: {e}"));
        let raster = decode_page(bytes, &file, file.main_page_index())
            .unwrap_or_else(|e| panic!("{name}: {e}"));
        check_raster(&raster);
    }
    let total: usize = files.iter().map(|(_, b)| b.len()).sum();
    assert_eq!(tally.cases, total);
    println!(
        "잘린 파일 {}건: 구조 읽힘 {}건, 화소 읽힘 {}건",
        tally.cases, tally.parsed, tally.decoded
    );
}

#[test]
fn truncated_pixel_data_is_never_read_as_a_full_image() {
    // 화소가 파일의 마지막에 있는 파일: 끝에서 1바이트라도 모자라면 주 영상은 읽히지 않는다.
    for name in [
        "gray8_tiles32.tif",
        "gray16_be.tif",
        "rgb16_none.tif",
        "gray8_strips10.tif",
    ] {
        let bytes = read_fixture(name);
        let file = parse(&bytes).unwrap();
        let page = file.main().unwrap();
        // 화소 조각의 끝이 파일 끝과 같은 파일만 본다.
        let offsets = page
            .entry(273)
            .or_else(|| page.entry(324))
            .unwrap()
            .unsigned_values();
        let counts = page
            .entry(279)
            .or_else(|| page.entry(325))
            .unwrap()
            .unsigned_values();
        let end = offsets
            .iter()
            .zip(&counts)
            .map(|(o, c)| o + c)
            .max()
            .unwrap();
        assert_eq!(
            end,
            bytes.len() as u64,
            "{name}: 화소가 파일 끝에 있지 않다"
        );
        for cut in 1..=40 {
            let short = &bytes[..bytes.len() - cut];
            let parsed = parse(short).unwrap_or_else(|e| panic!("{name}: {e}"));
            let result = decode_page(short, &parsed, parsed.main_page_index());
            assert!(result.is_err(), "{name}: {cut}바이트가 모자라는데 읽혔다");
        }
    }
}

// ---------------------------------------------------------------------------
// 고정 시드 변형
// ---------------------------------------------------------------------------

/// 구조가 놓인 구간들(머리말, IFD, 항목 밖 값). 변형을 이쪽에 치우치게 하려는 것이다.
fn structure_regions(bytes: &[u8]) -> Vec<(usize, usize)> {
    let mut regions = vec![(0, 16.min(bytes.len()))];
    let Ok(file) = parse(bytes) else {
        return regions;
    };
    let (head, entry_size, tail) = if file.big_tiff {
        (8, 20, 8)
    } else {
        (2, 12, 4)
    };
    for ifd in file.all_ifds() {
        let start = ifd.offset as usize;
        let end = start + head + ifd.entries.len() * entry_size + tail;
        regions.push((start.min(bytes.len()), end.min(bytes.len())));
        for entry in &ifd.entries {
            if entry.inline {
                continue;
            }
            let size = tags::type_size(entry.field_type).unwrap_or(1);
            let len = entry.count.saturating_mul(size).min(4096) as usize;
            let start = (entry.value_offset as usize).min(bytes.len());
            regions.push((start, (start + len).min(bytes.len())));
        }
    }
    regions.retain(|(start, end)| end > start);
    regions
}

fn pick_position(rng: &mut SplitMix64, len: usize, regions: &[(usize, usize)]) -> usize {
    if len == 0 {
        return 0;
    }
    if rng.below(100) < 65 && !regions.is_empty() {
        let (start, end) = regions[rng.below(regions.len() as u32) as usize];
        start + rng.below((end - start) as u32) as usize
    } else {
        rng.below(len as u32) as usize
    }
}

/// 변형 하나를 가한다.
fn mutate(rng: &mut SplitMix64, bytes: &mut Vec<u8>, regions: &[(usize, usize)]) {
    let len = bytes.len();
    if len < 16 {
        return;
    }
    // 앞선 변형이 파일을 잘랐을 수 있으므로 지금 길이 안으로 맞춘다.
    let pos = pick_position(rng, len, regions).min(len - 1);
    match rng.below(100) {
        0..=34 => bytes[pos] = rng.below(256) as u8,
        35..=49 => {
            bytes[pos] = [0x00, 0xFF, 0x7F, 0x80, 0x01, 0x02, 0x03, 0x10][rng.below(8) as usize]
        }
        50..=57 => bytes[pos] = bytes[pos].wrapping_add(if rng.below(2) == 0 { 1 } else { 0xFF }),
        58..=64 => bytes[pos] ^= 1 << rng.below(8),
        65..=81 => {
            // 4바이트를 큰 수·경계 값으로 덮어쓴다.
            let file_len = len as u32;
            let choices = [
                0,
                1,
                0xFFFF_FFFF,
                0x7FFF_FFFF,
                0x8000_0000,
                0x0001_0000,
                file_len,
                file_len.wrapping_sub(1),
                file_len.wrapping_add(1),
                file_len / 2,
                rng.next_u64() as u32,
            ];
            let value = choices[rng.below(choices.len() as u32) as usize];
            let raw = if rng.below(2) == 0 {
                value.to_le_bytes()
            } else {
                value.to_be_bytes()
            };
            for (i, byte) in raw.iter().enumerate() {
                if let Some(slot) = bytes.get_mut(pos + i) {
                    *slot = *byte;
                }
            }
        }
        82..=89 => {
            // 다른 곳의 8바이트를 가져다 덮는다.
            let from = rng.below(len as u32) as usize;
            for i in 0..8 {
                if from + i < len && pos + i < len {
                    bytes[pos + i] = bytes[from + i];
                }
            }
        }
        90..=95 => bytes.truncate((8 + rng.below(len as u32 - 8) as usize).min(len)),
        _ => {
            // 뒤에 쓰레기를 붙인다.
            for _ in 0..rng.below(64) {
                bytes.push(rng.below(256) as u8);
            }
        }
    }
}

fn mutation_run(name: &str, base: &[u8], seed: u64, count: usize, tally: &mut Tally) {
    let regions = structure_regions(base);
    let mut rng = SplitMix64::new(seed);
    for iteration in 0..count {
        let mut bytes = base.to_vec();
        for _ in 0..=rng.below(3) {
            mutate(&mut rng, &mut bytes, &regions);
        }
        let _context = Context {
            name,
            detail: iteration,
        };
        exercise(&bytes, tally);
    }
}

#[test]
fn fixed_seed_mutations_never_panic() {
    let names = [
        "gray8_none.tif",
        "gray8_lzw.tif",
        "gray8_lzw_pred.tif",
        "gray8_packbits.tif",
        "gray8_deflate.tif",
        "gray16_deflate_pred.tif",
        "gray16_be_deflate_pred.tif",
        "gray8_strips10.tif",
        "gray8_lzw_strips10.tif",
        "gray8_tiles32.tif",
        "gray16_tiles_deflate_pred.tif",
        "gray8_bigtiff.tif",
        "gray16_bigtiff_be_tiles.tif",
        "rgb8_planar.tif",
        "rgb8_tiles_deflate_pred.tif",
        "rgba8_lzw_pred.tif",
        "graya8_deflate_pred.tif",
        "palgray_lzw_pred.tif",
        "palcolor_packbits.tif",
        "pal257_deflate_pred.tif",
        "wiz_gray16_lzw_pred.tif",
        "pages_thumb_first.tif",
        "pages_all_thumbs.tif",
        "fei_pal257.tif",
        "fei_gray16_be.tif",
    ];
    let mut tally = Tally::default();
    for (i, name) in names.iter().enumerate() {
        let base = read_fixture(name);
        mutation_run(name, &base, 0x7153_EED0 + i as u64, 1600, &mut tally);
    }
    // 합성 예시(장비 정보 텍스트가 긴 파일)와 자식 IFD가 있는 파일도 본다.
    for (i, (width, height, bits)) in [(96_u32, 64_u32, 8_u8), (128, 96, 16)]
        .into_iter()
        .enumerate()
    {
        let spec = SampleSpec {
            width,
            height,
            bits,
            ..SampleSpec::default()
        };
        mutation_run(
            "합성 예시",
            &sample_fei_tiff(&spec),
            0x5A3B_1E00 + i as u64,
            1600,
            &mut tally,
        );
    }
    mutation_run(
        "자식 IFD",
        &file_with_children(),
        0xC41D_0000,
        3000,
        &mut tally,
    );

    assert_eq!(tally.cases, names.len() * 1600 + 2 * 1600 + 3000);
    assert!(tally.cases > 40_000);
    // 변형이 머리말에서 전부 걸러지면 깊은 곳을 보지 못한 것이다.
    assert!(tally.parsed * 2 > tally.cases, "{tally:?}");
    assert!(tally.decoded * 10 > tally.cases, "{tally:?}");
    println!(
        "변형 {}건: 구조 읽힘 {}건, 화소 읽힘 {}건",
        tally.cases, tally.parsed, tally.decoded
    );
}

/// SubIFD와 EXIF IFD가 달린 작은 파일.
fn file_with_children() -> Vec<u8> {
    let mut b = TiffBuilder::classic();
    let small = b.blob(&[1, 2, 3, 4, 5, 6]) as u32;
    let large = b.blob(&[5; 48]) as u32;
    let child_entries = common::gray8_entries(&b, 3, 2, small, 6);
    let sub = b.child_ifd(&child_entries);
    let deeper = b.child_ifd(&[
        b.long(330, &[sub as u32]),
        b.ascii(270, "[Beam]\r\nBeam=IBeam\r\n"),
    ]);
    let exif = b.child_ifd(&[
        b.ascii(36867, "2026:11:27 10:15:30"),
        b.long(40965, &[deeper as u32]),
    ]);
    let mut entries = common::gray8_entries(&b, 8, 6, large, 48);
    common::replace(&mut entries, b.long(330, &[sub as u32, deeper as u32]));
    common::replace(&mut entries, b.long(34665, &[exif as u32]));
    common::replace(
        &mut entries,
        b.ascii(
            34682,
            "[Stage]\r\nStageT=0.907571211037051\r\n[Beam]\r\nBeam=IBeam\r\n",
        ),
    );
    b.ifd(&entries);
    b.ifd(&[b.long(254, &[1]), b.long(256, &[3]), b.long(257, &[2])]);
    b.finish()
}

#[test]
fn file_with_children_is_valid_before_mutation() {
    let bytes = file_with_children();
    let file = parse(&bytes).unwrap();
    assert_eq!(file.pages.len(), 2);
    assert_eq!(file.all_ifds().len(), 5, "{:?}", file.warnings);
    let mut tally = Tally::default();
    exercise(&bytes, &mut tally);
    assert_eq!((tally.parsed, tally.decoded), (1, 2));
}

// ---------------------------------------------------------------------------
// 무작위 파일
// ---------------------------------------------------------------------------

#[test]
fn random_bytes_behind_a_valid_header_never_panic() {
    let mut rng = SplitMix64::new(0x6A5B_A6E0);
    let mut tally = Tally::default();
    for _ in 0..8000 {
        let len = 8 + rng.below(700) as usize;
        let mut bytes: Vec<u8> = (0..len).map(|_| rng.below(256) as u8).collect();
        let little = rng.below(2) == 0;
        let big = rng.below(4) == 0;
        bytes[..2].copy_from_slice(if little { b"II" } else { b"MM" });
        let version: u16 = if big { 43 } else { 42 };
        let first = rng.below(len as u32);
        let put16 = |v: u16| {
            if little {
                v.to_le_bytes()
            } else {
                v.to_be_bytes()
            }
        };
        bytes[2..4].copy_from_slice(&put16(version));
        if big && len >= 16 {
            bytes[4..6].copy_from_slice(&put16(8));
            bytes[6..8].copy_from_slice(&put16(0));
            let offset = u64::from(first);
            bytes[8..16].copy_from_slice(&if little {
                offset.to_le_bytes()
            } else {
                offset.to_be_bytes()
            });
        } else if !big {
            bytes[4..8].copy_from_slice(&if little {
                first.to_le_bytes()
            } else {
                first.to_be_bytes()
            });
        }
        // 절반은 IFD의 항목 수를 작게 만들어 항목 읽기까지 가게 한다.
        if rng.below(2) == 0 {
            let at = first as usize;
            if at + 2 <= len {
                bytes[at..at + 2].copy_from_slice(&put16(rng.below(20) as u16));
            }
        }
        exercise(&bytes, &mut tally);
    }
    assert_eq!(tally.cases, 8000);
    assert!(tally.parsed > 800, "{tally:?}");
    println!(
        "무작위 {}건: 구조 읽힘 {}건, 화소 읽힘 {}건",
        tally.cases, tally.parsed, tally.decoded
    );
}

#[test]
fn random_but_plausible_ifds_never_panic() {
    const TAGS: [u16; 32] = [
        254, 255, 256, 257, 258, 259, 262, 266, 270, 273, 274, 277, 278, 279, 282, 283, 284, 296,
        317, 320, 322, 323, 324, 325, 330, 338, 339, 700, 34665, 34682, 34853, 40965,
    ];
    const TYPES: [u16; 12] = [1, 2, 3, 3, 3, 4, 4, 4, 5, 7, 13, 16];
    let mut rng = SplitMix64::new(0x1FD0_0001);
    let mut tally = Tally::default();
    for _ in 0..12_000 {
        let little = rng.below(2) == 0;
        let big = rng.below(5) == 0;
        let mut b = TiffBuilder::new(little, big);
        let blob_len = rng.below(300) as usize;
        let blob: Vec<u8> = (0..blob_len).map(|_| rng.below(256) as u8).collect();
        let data_at = b.blob(&blob);
        let mut ifds = 1 + rng.below(3);
        while ifds > 0 {
            ifds -= 1;
            // 절반은 읽히는 작은 영상에서 시작해, 무작위 항목이 같은 태그를 갈아 치우게 한다.
            let (width, height) = (1 + rng.below(12), 1 + rng.below(12));
            let fits = (width * height) as usize <= blob_len;
            let mut entries = if fits && rng.below(2) == 0 {
                common::gray8_entries(&b, width, height, data_at as u32, width * height)
            } else {
                Vec::new()
            };
            let extra = if entries.is_empty() {
                rng.below(14)
            } else {
                rng.below(4)
            };
            for _ in 0..extra {
                let tag = if rng.below(8) == 0 {
                    rng.below(65_536) as u16
                } else {
                    TAGS[rng.below(32) as usize]
                };
                let field_type = if rng.below(12) == 0 {
                    rng.below(20) as u16
                } else {
                    TYPES[rng.below(12) as usize]
                };
                let count = match rng.below(10) {
                    0 => u64::from(rng.next_u64() as u32),
                    1 => 0,
                    2..=4 => 1 + u64::from(rng.below(40)),
                    _ => 1,
                };
                // 값: 작은 수, 화소 덩어리의 위치, 파일 길이 근처, 무작위 가운데 하나.
                let value = match rng.below(8) {
                    0 => rng.next_u64() as u32,
                    1 => data_at as u32,
                    2 => (b.position() as u32).wrapping_sub(rng.below(16)),
                    3 => 0,
                    4 => 8,
                    5 => 16,
                    _ => 1 + rng.below(12),
                };
                let entry = if rng.below(3) == 0 {
                    b.at_offset(tag, field_type, count, u64::from(value))
                } else {
                    // 값 칸에 값을 직접 둔다(SHORT면 앞 2바이트만 뜻이 있다).
                    let slot = match field_type {
                        3 => b.u16s(&[value as u16, (value >> 16) as u16]),
                        _ => b.u32s(&[value]),
                    };
                    b.raw(tag, field_type, count, slot)
                };
                // 대개는 같은 태그를 갈아 치우고, 가끔은 순서 없이 덧붙인다(중복·역순 태그).
                if rng.below(4) == 0 {
                    entries.push(entry);
                } else {
                    common::replace(&mut entries, entry);
                }
            }
            b.ifd(&entries);
        }
        if rng.below(10) == 0 {
            b.set_next(8);
        }
        let mut bytes = b.finish();
        if rng.below(6) == 0 {
            let keep = 8 + rng.below(bytes.len() as u32 - 8) as usize;
            bytes.truncate(keep);
        }
        exercise(&bytes, &mut tally);
    }
    assert_eq!(tally.cases, 12_000);
    assert!(tally.parsed * 2 > tally.cases, "{tally:?}");
    assert!(tally.decoded > 500, "{tally:?}");
    println!(
        "그럴듯한 무작위 IFD {}건: 구조 읽힘 {}건, 화소 읽힘 {}건",
        tally.cases, tally.parsed, tally.decoded
    );
}

// ---------------------------------------------------------------------------
// 장비 정보 텍스트
// ---------------------------------------------------------------------------

fn exercise_text(raw: &[u8]) {
    let decoded = decode_text(raw);
    assert!(!decoded.text.contains('\0'));
    let block = MetaBlock::from_text(0, "1쪽", 34682, decoded, false);
    assert!(block.lines.len() <= MAX_PARSED_LINES);
    for section in &block.sections {
        for entry in &section.entries {
            assert!(
                entry.line >= 1 && entry.line <= block.lines.len(),
                "줄 번호 {}",
                entry.line
            );
            assert!(!entry.key.is_empty());
        }
    }
    let _ = block.find_key("");
    let _ = block.get("", "");
    let _ = block.section("");
    let facts = extract_facts(std::slice::from_ref(&block), 0, Some(100));
    let case = estimate_case(&facts);
    assert!(!case.reasons.is_empty());
    let pixel = read_pixel_size(&facts, Some(100));
    if let Some(nm) = pixel.width_nm {
        assert!(nm.is_finite() && nm > 0.0);
    }
    let bar = metadata_databar(&facts);
    assert!(!bar.note.is_empty());
    for group in facts.groups() {
        for fact in group.facts {
            assert_eq!(block.line(fact.source.line), fact.source.raw_line);
            if let Some(number) = fact.number {
                assert!(number.is_finite());
            }
        }
    }
}

#[test]
fn hostile_metadata_text_never_panics() {
    let fixed: [&[u8]; 22] = [
        b"",
        b"[",
        b"]",
        b"=",
        b"==",
        b"[]",
        b"[=]",
        b"[a]b=c",
        b"=value only",
        b"key only",
        b"[Stage]\nStageT=",
        b"[Stage]\nStageT=nan\nStageT=inf\nStageT=1e999\nStageT=-\nStageT=.\nStageT=1e",
        b"[Beam]\nBeam=IBeam\n[IBeam]\nHFW=0\n[Scan]\nPixelWidth=0\n[Image]\nResolutionX=0\nResolutionY=-5",
        b"[Beam]\nBeam=\n[]\nHFW=1\n[Stage]\nStageT=9999999999999999999999999999999999999999",
        b"[PrivateFei]\nDatabarHeight=1e30\n[Image]\nResolutionY=18446744073709551616",
        b"[a\r[b\rk=v\r",
        b"\xef\xbb\xbf[Stage]\r\nStageT=0.9\r\n",
        b"\xff\xfe[\0S\0",
        b"\xfe\xff\0[\0S\0t",
        b"[Stage]\0StageT=0.9\0\0\0[Beam]\0Beam=IBeam",
        b"\xff\xff\xff\xff\xff\xff\xff\xff\xff\xff",
        "[한글 구역]\n키=값\n[Stage]\nStageT=52도".as_bytes(),
    ];
    for raw in fixed {
        exercise_text(raw);
    }

    // 아주 긴 줄, 아주 많은 줄.
    let mut long_line = b"[Stage]\nStageT=0.9".to_vec();
    long_line.extend(std::iter::repeat_n(b'7', 1_000_000));
    exercise_text(&long_line);
    let many: String = "k=v\n".repeat(MAX_PARSED_LINES + 500);
    let block = MetaBlock::from_text(0, "1쪽", 34682, decode_text(many.as_bytes()), false);
    assert!(block.lines_truncated);
    assert_eq!(block.lines.len(), MAX_PARSED_LINES);
    exercise_text(many.as_bytes());

    // 합성 예시의 장비 정보를 고정 시드로 망가뜨린다.
    let base = sample_ini(&SampleSpec::default()).into_bytes();
    let mut rng = SplitMix64::new(0x1A1_7E87);
    let inserts: &[u8] = b"[]=\r\n\0 .-+eE0123456789\xff\xfe";
    for _ in 0..4000 {
        let mut raw = base.clone();
        for _ in 0..=rng.below(4) {
            let pos = rng.below(raw.len() as u32) as usize;
            match rng.below(5) {
                0 => raw[pos] = rng.below(256) as u8,
                1 => raw[pos] = inserts[rng.below(inserts.len() as u32) as usize],
                2 => raw.insert(pos, inserts[rng.below(inserts.len() as u32) as usize]),
                3 => {
                    raw.remove(pos);
                }
                _ => raw.truncate(pos.max(1)),
            }
        }
        exercise_text(&raw);
    }
}
