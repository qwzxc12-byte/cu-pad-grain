//! 손으로 조립한 TIFF로 화소 디코드의 가장자리 경우를 본다: 빠진 태그를 관대하게 읽기,
//! 터무니없는 크기·위치·개수, 손상된 압축 데이터, 지원하지 않는 구성의 오류 문장.
//! 어떤 경우에도 panic하지 않고, 크기 태그만 큰 파일에 큰 메모리를 쓰지 않아야 한다.

mod common;

use common::{RawEntry, TiffBuilder, gray8_entries, remove, replace};
use pg_tiff::sample::{SampleSpec, sample_fei_tiff};
use pg_tiff::write::{Palette, PixelData, WriteOptions, write_tiff};
use pg_tiff::{
    DecodeOptions, PaletteScale, Raster, RasterInfo, TiffError, decode_ifd, decode_page,
    decode_page_with, parse,
};

struct Built {
    bytes: Vec<u8>,
    pixels: Vec<u16>,
}

/// IFD를 쓰기 전에 항목을 고치는 함수: (조립기, 항목들, 화소 위치).
type Edit = fn(&TiffBuilder, &mut Vec<RawEntry>, u32);

/// 8비트 회색 w×h(스트립 하나, 화소 값은 i % 251)를 만들되, IFD를 쓰기 전에 항목을 고칠 수 있다.
/// `edit`는 (조립기, 항목들, 화소 위치)를 받는다.
fn build_gray8(w: u32, h: u32, edit: impl FnOnce(&TiffBuilder, &mut Vec<RawEntry>, u32)) -> Built {
    let pixels: Vec<u8> = (0..w * h).map(|i| (i % 251) as u8).collect();
    let mut b = TiffBuilder::classic();
    let at = b.blob(&pixels) as u32;
    let mut entries = gray8_entries(&b, w, h, at, pixels.len() as u32);
    edit(&b, &mut entries, at);
    b.ifd(&entries);
    Built {
        bytes: b.finish(),
        pixels: pixels.iter().map(|&v| u16::from(v)).collect(),
    }
}

fn decode(bytes: &[u8]) -> Result<Raster, TiffError> {
    let file = parse(bytes)?;
    decode_page(bytes, &file, file.main_page_index())
}

fn decode_err(bytes: &[u8]) -> TiffError {
    match decode(bytes) {
        Ok(raster) => panic!(
            "오류여야 하는데 {}x{} 영상이 읽혔다",
            raster.width, raster.height
        ),
        Err(e) => e,
    }
}

fn has_note(raster: &Raster, part: &str) -> bool {
    raster.info.notes.iter().any(|n| n.contains(part))
}

/// 압축된 조각 하나짜리 8비트 회색 영상.
fn compressed_gray8(w: u32, h: u32, compression: u16, data: &[u8], extra: &[RawEntry]) -> Vec<u8> {
    let mut b = TiffBuilder::classic();
    let at = b.blob(data) as u32;
    let mut entries = gray8_entries(&b, w, h, at, data.len() as u32);
    replace(&mut entries, b.short(259, &[compression]));
    for entry in extra {
        replace(&mut entries, entry.clone());
    }
    b.ifd(&entries);
    b.finish()
}

// ---------------------------------------------------------------------------
// 관대하게 읽기
// ---------------------------------------------------------------------------

#[test]
fn hand_built_file_decodes_exactly() {
    let built = build_gray8(5, 4, |_, _, _| {});
    let raster = decode(&built.bytes).unwrap();
    assert_eq!(
        (raster.width, raster.height, raster.channels, raster.bits),
        (5, 4, 1, 8)
    );
    assert_eq!(raster.data, built.pixels);
    assert_eq!(raster.pixel_count(), 20);
    assert_eq!(
        raster.info,
        RasterInfo {
            file_bits: 8,
            ..RasterInfo::default()
        }
    );
}

#[test]
fn missing_or_zero_strip_byte_counts_are_computed_for_uncompressed_data() {
    let built = build_gray8(5, 4, |_, entries, _| remove(entries, 279));
    let raster = decode(&built.bytes).unwrap();
    assert_eq!(raster.data, built.pixels);
    assert!(
        has_note(
            &raster,
            "스트립 길이 태그가 없어 길이를 계산해서 읽었습니다"
        ),
        "{:?}",
        raster.info.notes
    );

    let built = build_gray8(5, 4, |b, entries, _| replace(entries, b.long(279, &[0])));
    let raster = decode(&built.bytes).unwrap();
    assert_eq!(raster.data, built.pixels);
    assert!(
        has_note(
            &raster,
            "길이가 0이거나 적혀 있지 않은 스트립은(는) 길이를 계산해서 읽었습니다"
        ),
        "{:?}",
        raster.info.notes
    );

    // 스트립은 둘인데 길이는 하나만 적혀 있다: 적힌 것은 그대로 쓰고 빠진 것만 계산한다.
    let built = build_gray8(5, 4, |b, entries, at| {
        replace(entries, b.long(278, &[3]));
        replace(entries, b.long(273, &[at, at + 15]));
        replace(entries, b.long(279, &[15]));
    });
    let raster = decode(&built.bytes).unwrap();
    assert_eq!(raster.data, built.pixels);
    assert_eq!(
        raster.info.notes,
        ["길이가 0이거나 적혀 있지 않은 스트립은(는) 길이를 계산해서 읽었습니다."]
    );

    // 길이 태그의 형식이 정수가 아니다.
    let built = build_gray8(5, 4, |b, entries, _| {
        replace(entries, b.ascii(279, "abcdef"))
    });
    let raster = decode(&built.bytes).unwrap();
    assert_eq!(raster.data, built.pixels);
    assert!(
        has_note(&raster, "스트립 길이 태그를 쓸 수 없어"),
        "{:?}",
        raster.info.notes
    );

    // 길이가 필요한 것보다 길게 적혀 있어도(뒤에 여유) 필요한 만큼만 읽는다.
    let built = build_gray8(5, 4, |b, entries, _| replace(entries, b.long(279, &[24])));
    assert_eq!(decode(&built.bytes).unwrap().data, built.pixels);
}

#[test]
fn rows_per_strip_missing_zero_or_huge_means_one_strip() {
    for rows in [None, Some(0), Some(5), Some(1000), Some(u32::MAX)] {
        let built = build_gray8(5, 4, |b, entries, _| match rows {
            None => remove(entries, 278),
            Some(r) => replace(entries, b.long(278, &[r])),
        });
        let raster = decode(&built.bytes).unwrap_or_else(|e| panic!("RowsPerStrip {rows:?}: {e}"));
        assert_eq!(raster.data, built.pixels, "RowsPerStrip {rows:?}");
    }
}

#[test]
fn several_strips_and_a_short_last_strip() {
    // 5x4, RowsPerStrip=3 → 3행짜리와 1행짜리.
    let built = build_gray8(5, 4, |b, entries, at| {
        replace(entries, b.long(278, &[3]));
        replace(entries, b.long(273, &[at, at + 15]));
        replace(entries, b.long(279, &[15, 5]));
    });
    let raster = decode(&built.bytes).unwrap();
    assert_eq!(raster.data, built.pixels);
    assert!(raster.info.notes.is_empty(), "{:?}", raster.info.notes);

    // 스트립 순서가 파일 안에서 뒤바뀌어 있어도 위치 태그대로 읽는다.
    let mut b = TiffBuilder::classic();
    let second = b.blob(&[4, 5, 6]) as u32;
    let first = b.blob(&[1, 2, 3]) as u32;
    let mut entries = gray8_entries(&b, 3, 2, first, 3);
    replace(&mut entries, b.long(278, &[1]));
    replace(&mut entries, b.long(273, &[first, second]));
    replace(&mut entries, b.long(279, &[3, 3]));
    b.ifd(&entries);
    assert_eq!(decode(&b.finish()).unwrap().data, [1, 2, 3, 4, 5, 6]);

    // 위치가 필요한 것보다 많이 적혀 있으면 필요한 만큼만 읽고 알린다.
    let built = build_gray8(5, 4, |b, entries, at| {
        replace(entries, b.long(273, &[at, at, at]));
        replace(entries, b.long(279, &[20, 20, 20]));
    });
    let raster = decode(&built.bytes).unwrap();
    assert_eq!(raster.data, built.pixels);
    assert!(
        has_note(&raster, "스트립 위치가 3개 적혀 있지만 영상에 필요한 1개만"),
        "{:?}",
        raster.info.notes
    );
}

#[test]
fn strip_count_mismatch_is_an_error() {
    // RowsPerStrip=1이면 스트립 4개가 필요한데 위치는 2개뿐.
    let built = build_gray8(5, 4, |b, entries, at| {
        replace(entries, b.long(278, &[1]));
        replace(entries, b.long(273, &[at, at + 5]));
        replace(entries, b.long(279, &[5, 5]));
    });
    let err = decode_err(&built.bytes);
    assert!(matches!(err, TiffError::Corrupt(_)), "{err:?}");
    assert!(
        err.message()
            .contains("영상 5x4에는 스트립 4개가 필요한데 위치 태그에는 2개뿐"),
        "{err}"
    );

    // StripOffsets의 개수가 0.
    let built = build_gray8(5, 4, |b, entries, _| {
        replace(entries, b.raw(273, 4, 0, Vec::new()))
    });
    let err = decode_err(&built.bytes);
    assert!(err.message().contains("위치 태그에는 0개뿐"), "{err}");
}

#[test]
fn strips_outside_the_file_are_errors() {
    let cases: [(&str, Edit, &str); 5] = [
        (
            "위치가 파일 밖",
            |b, e, _| replace(e, b.long(273, &[0x7000_0000])),
            "스트립 1이(가) 파일 범위를 벗어납니다",
        ),
        (
            "길이가 파일 밖",
            |b, e, _| replace(e, b.long(279, &[0x7000_0000])),
            "스트립 1이(가) 파일 범위를 벗어납니다",
        ),
        (
            "길이가 모자람",
            |b, e, _| replace(e, b.long(279, &[19])),
            "스트립 1의 길이가 모자랍니다(필요 20바이트, 적힌 길이 19바이트)",
        ),
        (
            "위치 배열이 파일 밖",
            |b, e, _| replace(e, b.at_offset(273, 4, 5, 0x7000_0000)),
            "태그 273(StripOffsets)의 값이 파일 범위를 벗어납니다",
        ),
        (
            "위치 태그의 형식이 정수가 아님",
            |b, e, _| replace(e, b.raw(273, 12, 1, b.u64s(&[8]))),
            "태그 273(StripOffsets)의 값 형식이 정수 배열이 아닙니다",
        ),
    ];
    for (name, edit, part) in cases {
        let built = build_gray8(5, 4, edit);
        let err = decode_err(&built.bytes);
        assert!(matches!(err, TiffError::Corrupt(_)), "{name}: {err:?}");
        assert!(err.message().contains(part), "{name}: {err}");
    }
}

// ---------------------------------------------------------------------------
// 크기
// ---------------------------------------------------------------------------

#[test]
fn zero_size_is_an_error() {
    let built = build_gray8(5, 4, |b, e, _| replace(e, b.long(256, &[0])));
    let err = decode_err(&built.bytes);
    assert!(matches!(err, TiffError::Corrupt(_)), "{err:?}");
    assert!(
        err.message().contains("영상 크기가 0입니다(폭 0, 높이 4)"),
        "{err}"
    );

    let built = build_gray8(5, 4, |b, e, _| replace(e, b.long(257, &[0])));
    assert!(
        decode_err(&built.bytes)
            .message()
            .contains("영상 크기가 0입니다(폭 5, 높이 0)")
    );

    // 폭이나 높이 태그가 아예 없다.
    let built = build_gray8(5, 4, |_, e, _| remove(e, 257));
    let err = decode_err(&built.bytes);
    assert!(matches!(err, TiffError::Structure(_)), "{err:?}");
    assert!(err.message().contains("폭 또는 높이 태그"), "{err}");
}

#[test]
fn huge_sizes_are_rejected_without_allocating() {
    // 30000 x 30000 = 9억 화소.
    let built = build_gray8(5, 4, |b, e, _| {
        replace(e, b.long(256, &[30_000]));
        replace(e, b.long(257, &[30_000]));
    });
    let err = decode_err(&built.bytes);
    assert!(matches!(err, TiffError::TooLarge(_)), "{err:?}");
    assert!(err.message().contains("화소 수 한도는 4억"), "{err}");

    // 폭 × 높이가 32비트를 넘는다.
    let built = build_gray8(5, 4, |b, e, _| {
        replace(e, b.long(256, &[u32::MAX]));
        replace(e, b.long(257, &[u32::MAX]));
    });
    assert!(matches!(decode_err(&built.bytes), TiffError::TooLarge(_)));

    // BigTIFF: 폭 × 높이가 64비트를 넘는다.
    let mut b = TiffBuilder::new(false, true);
    b.ifd(&[
        b.long8(256, &[1 << 40]),
        b.long8(257, &[1 << 40]),
        b.short(258, &[8]),
        b.short(259, &[1]),
        b.short(262, &[1]),
        b.long8(273, &[16]),
        b.long8(279, &[1]),
    ]);
    assert!(matches!(decode_err(&b.finish()), TiffError::TooLarge(_)));

    // 화소 수는 한도 안(4억)이지만 RGB라 메모리 한도를 넘는다.
    let built = build_gray8(5, 4, |b, e, _| {
        replace(e, b.long(256, &[20_000]));
        replace(e, b.long(257, &[20_000]));
        replace(e, b.short(258, &[8, 8, 8]));
        replace(e, b.short(262, &[2]));
        replace(e, b.short(277, &[3]));
    });
    let err = decode_err(&built.bytes);
    assert!(matches!(err, TiffError::TooLarge(_)), "{err:?}");
    assert!(err.message().contains("필요한 메모리"), "{err}");

    // 화소 수와 메모리는 한도 안이지만 파일에 그만한 데이터가 없다(20바이트뿐).
    let built = build_gray8(5, 4, |b, e, _| {
        replace(e, b.long(256, &[20_000]));
        replace(e, b.long(257, &[20_000]));
        remove(e, 278);
    });
    let err = decode_err(&built.bytes);
    assert!(matches!(err, TiffError::Corrupt(_)), "{err:?}");
    assert!(
        err.message()
            .contains("길이가 모자랍니다(필요 400000000바이트, 적힌 길이 20바이트)"),
        "{err}"
    );

    // 스트립·타일 크기 계산이 넘친다(BigTIFF의 터무니없는 타일 크기).
    let mut b = TiffBuilder::new(true, true);
    b.ifd(&[
        b.long8(256, &[100]),
        b.long8(257, &[100]),
        b.short(258, &[16]),
        b.short(259, &[1]),
        b.short(262, &[1]),
        b.long8(322, &[u64::MAX / 2]),
        b.long8(323, &[u64::MAX / 2]),
        b.long8(324, &[16]),
        b.long8(325, &[1]),
    ]);
    let err = decode_err(&b.finish());
    assert!(matches!(err, TiffError::Corrupt(_)), "{err:?}");
    assert!(err.message().contains("크기 계산이 넘칩니다"), "{err}");
}

#[test]
fn overlapping_strips_cannot_read_more_than_the_file_holds() {
    // 1000x1000, 행마다 스트립 하나. 스트립 1000개가 모두 같은 1000바이트를 가리킨다.
    let mut b = TiffBuilder::classic();
    let row = b.blob(&[7_u8; 1000]) as u32;
    let mut entries = gray8_entries(&b, 1000, 1000, row, 1000);
    replace(&mut entries, b.long(278, &[1]));
    replace(&mut entries, b.long(273, &vec![row; 1000]));
    replace(&mut entries, b.long(279, &vec![1000; 1000]));
    b.ifd(&entries);
    let err = decode_err(&b.finish());
    assert!(matches!(err, TiffError::Corrupt(_)), "{err:?}");
    assert!(err.message().contains("서로 겹칩니다"), "{err}");
}

#[test]
fn compressed_size_bombs_are_rejected_before_decoding() {
    for (code, label) in [
        (5, "LZW"),
        (8, "Deflate"),
        (32946, "Deflate"),
        (32773, "PackBits"),
    ] {
        let bytes = compressed_gray8(
            20_000,
            20_000,
            code,
            &[0x80, 0, 0x20, 0x10, 0, 0, 0, 0, 0, 0],
            &[],
        );
        let err = decode_err(&bytes);
        assert!(matches!(err, TiffError::Corrupt(_)), "{label}: {err:?}");
        assert!(
            err.message().contains(&format!(
                "{label} 압축된 10바이트로는 필요한 400000000바이트가 나올 수 없습니다"
            )),
            "{label}: {err}"
        );
    }
}

// ---------------------------------------------------------------------------
// 압축 데이터
// ---------------------------------------------------------------------------

#[test]
fn hand_encoded_packbits_strip_decodes() {
    // 8x2: 첫 행은 5가 8번(반복 묶음 0xF9 = -7 → 8번), 둘째 행은 1..8(그대로 묶음 0x07 → 8바이트).
    let packed = [0xF9, 5, 0x07, 1, 2, 3, 4, 5, 6, 7, 8];
    let want = [5, 5, 5, 5, 5, 5, 5, 5, 1, 2, 3, 4, 5, 6, 7, 8];
    let bytes = compressed_gray8(8, 2, 32773, &packed, &[]);
    let raster = decode(&bytes).unwrap();
    assert_eq!(raster.data, want);
    assert!(raster.info.notes.is_empty(), "{:?}", raster.info.notes);

    // 압축된 조각의 길이 태그가 없으면 파일 끝까지로 보고 필요한 만큼만 푼다.
    let mut b = TiffBuilder::classic();
    let at = b.blob(&packed) as u32;
    let mut entries = gray8_entries(&b, 8, 2, at, 0);
    replace(&mut entries, b.short(259, &[32773]));
    remove(&mut entries, 279);
    b.ifd(&entries);
    let raster = decode(&b.finish()).unwrap();
    assert_eq!(raster.data, want);
    assert!(
        has_note(&raster, "스트립 길이 태그가 없어"),
        "{:?}",
        raster.info.notes
    );
}

#[test]
fn hand_encoded_lzw_and_deflate_strips_decode_with_and_without_predictor() {
    // TIFF LZW(9비트, 상위 비트 먼저): Clear(256), 7, 258(=7 7), 7, EOI(257) → 7 7 7 7.
    let lzw = [0x80, 0x01, 0xE0, 0x40, 0x78, 0x08];
    assert_eq!(
        decode(&compressed_gray8(2, 2, 5, &lzw, &[])).unwrap().data,
        [7, 7, 7, 7]
    );
    // zlib 저장 블록: 78 01 | 01 | LEN=4 NLEN | 1 2 3 4 | Adler-32(0x0018000B).
    let zlib = [
        0x78, 0x01, 0x01, 0x04, 0x00, 0xFB, 0xFF, 1, 2, 3, 4, 0x00, 0x18, 0x00, 0x0B,
    ];
    for code in [8, 32946] {
        assert_eq!(
            decode(&compressed_gray8(2, 2, code, &zlib, &[]))
                .unwrap()
                .data,
            [1, 2, 3, 4]
        );
    }

    // Predictor=2: 행마다 왼쪽 화소와의 차이를 되돌린다.
    let b = TiffBuilder::classic();
    let predictor = [b.short(317, &[2])];
    assert_eq!(
        decode(&compressed_gray8(2, 2, 5, &lzw, &predictor))
            .unwrap()
            .data,
        [7, 14, 7, 14]
    );
    assert_eq!(
        decode(&compressed_gray8(2, 2, 8, &zlib, &predictor))
            .unwrap()
            .data,
        [1, 3, 3, 7]
    );
    // 8비트 차분은 256에서 한 바퀴 돈다.
    // Adler-32: A = 1+200+100+3+255 = 559(0x022F), B = 201+301+304+559 = 1365(0x0555).
    let wrap = [
        0x78, 0x01, 0x01, 0x04, 0x00, 0xFB, 0xFF, 200, 100, 3, 255, 0x05, 0x55, 0x02, 0x2F,
    ];
    assert_eq!(
        decode(&compressed_gray8(2, 2, 8, &wrap, &predictor))
            .unwrap()
            .data,
        [200, 44, 3, 2]
    );

    // 압축이 없으면 Predictor=2를 적용하지 않고(libtiff 관례) 그 사실을 알린다.
    let built = build_gray8(5, 4, |b, e, _| replace(e, b.short(317, &[2])));
    let raster = decode(&built.bytes).unwrap();
    assert_eq!(raster.data, built.pixels);
    assert!(
        has_note(&raster, "Predictor=2가 적혀 있지만 압축 없음에서는"),
        "{:?}",
        raster.info.notes
    );
}

#[test]
fn corrupt_or_short_compressed_data_is_an_error() {
    let cases: [(u16, &[u8], &str); 6] = [
        (5, &[0xFF; 12], "LZW: 표에 없는 부호"),
        (
            5,
            &[0x80, 0x01, 0xE0, 0x40, 0x78, 0x08],
            "LZW: 4바이트만 나옴",
        ),
        (
            8,
            b"\x78\x9c\xff\xff\xff\xff\xff\xff",
            "Deflate: 예약된 블록 형식",
        ),
        (8, &[0; 12], "Deflate: zlib 머리말 아님"),
        (32773, &[0x05, 1, 2], "PackBits: 그대로 묶음이 중간에 끝남"),
        (32773, &[0xFE, 7], "PackBits: 3바이트만 나옴"),
    ];
    for (code, data, name) in cases {
        let err = decode_err(&compressed_gray8(4, 4, code, data, &[]));
        assert!(matches!(err, TiffError::Corrupt(_)), "{name}: {err:?}");
        assert!(
            err.message().contains("압축을 풀지 못했습니다")
                || err.message().contains("보다 짧습니다"),
            "{name}: {err}"
        );
        assert!(err.message().contains("스트립 1"), "{name}: {err}");
    }
}

#[test]
fn unsupported_compression_is_named() {
    let cases = [
        (7, "JPEG 압축(Compression=7)은 지원하지 않습니다"),
        (6, "옛 방식 JPEG 압축(Compression=6)은 지원하지 않습니다"),
        (
            4,
            "CCITT Group 4 팩스 압축(Compression=4)은 지원하지 않습니다",
        ),
        (
            34712,
            "JPEG 2000 압축(Compression=34712)은 지원하지 않습니다",
        ),
        (
            50000,
            "Zstandard 압축(Compression=50000)은 지원하지 않습니다",
        ),
        (
            12345,
            "알 수 없는 압축 방식(Compression=12345)은 지원하지 않습니다",
        ),
    ];
    for (code, part) in cases {
        let err = decode_err(&compressed_gray8(4, 4, code, &[0; 16], &[]));
        assert!(matches!(err, TiffError::Unsupported(_)), "{code}: {err:?}");
        assert!(err.message().contains(part), "{code}: {err}");
        assert!(
            err.message()
                .contains("지원하는 압축: 없음(1), LZW(5), Deflate(8, 32946), PackBits(32773)"),
            "{code}: {err}"
        );
        assert_eq!(err.kind_label(), "지원하지 않는 구성");
    }
}

// ---------------------------------------------------------------------------
// 표본·색 구성
// ---------------------------------------------------------------------------

#[test]
fn unsupported_layouts_say_which_tag_value() {
    let cases: [(Edit, &str); 9] = [
        (|b, e, _| replace(e, b.short(266, &[2])), "FillOrder=2"),
        (
            |b, e, _| replace(e, b.short(258, &[1])),
            "1비트(흑백 이진) 영상(BitsPerSample=1)",
        ),
        (
            |b, e, _| replace(e, b.short(258, &[12])),
            "표본당 12비트 영상(BitsPerSample=12)",
        ),
        (|_, e, _| remove(e, 258), "BitsPerSample=1"),
        (
            |b, e, _| replace(e, b.short(339, &[3])),
            "실수(부동소수점) 화소(SampleFormat=3)",
        ),
        (
            |b, e, _| replace(e, b.short(339, &[2])),
            "부호 있는 정수 화소(SampleFormat=2)",
        ),
        (
            |b, e, _| replace(e, b.short(262, &[6])),
            "YCbCr 색 구성(PhotometricInterpretation=6)",
        ),
        (
            |b, e, _| replace(e, b.short(277, &[3])),
            "회색 영상에 표본이 3개(SamplesPerPixel=3)",
        ),
        (
            |b, e, _| replace(e, b.short(317, &[3])),
            "부동소수점 예측(Predictor=3)",
        ),
    ];
    for (edit, part) in cases {
        let built = build_gray8(5, 4, edit);
        let err = decode_err(&built.bytes);
        assert!(matches!(err, TiffError::Unsupported(_)), "{part}: {err:?}");
        assert!(err.message().contains(part), "{part}: {err}");
        assert!(err.message().contains("지원하지 않습니다"), "{part}: {err}");
    }
    // 그 밖의 틀린 값.
    let built = build_gray8(5, 4, |b, e, _| replace(e, b.short(317, &[9])));
    assert!(decode_err(&built.bytes).message().contains("Predictor=9"));
    let built = build_gray8(5, 4, |b, e, _| replace(e, b.short(284, &[3])));
    assert!(
        decode_err(&built.bytes)
            .message()
            .contains("PlanarConfiguration=3")
    );
    let built = build_gray8(5, 4, |b, e, _| replace(e, b.short(277, &[0])));
    let err = decode_err(&built.bytes);
    assert!(matches!(err, TiffError::Corrupt(_)), "{err:?}");
    assert!(err.message().contains("SamplesPerPixel이 0"), "{err}");
}

#[test]
fn orientation_and_missing_photometric_are_noted() {
    let built = build_gray8(5, 4, |b, e, _| replace(e, b.short(274, &[6])));
    let raster = decode(&built.bytes).unwrap();
    assert_eq!(raster.data, built.pixels, "저장된 순서 그대로 읽는다");
    assert!(
        has_note(&raster, "Orientation=6(시계 방향 90° 회전 필요)"),
        "{:?}",
        raster.info.notes
    );

    let built = build_gray8(5, 4, |_, e, _| remove(e, 262));
    let raster = decode(&built.bytes).unwrap();
    assert_eq!(raster.data, built.pixels);
    assert!(
        has_note(&raster, "PhotometricInterpretation 태그가 없어"),
        "{:?}",
        raster.info.notes
    );
    assert!(!raster.info.white_is_zero && !raster.info.was_rgb);

    // WhiteIsZero는 값을 뒤집는다.
    let built = build_gray8(5, 4, |b, e, _| replace(e, b.short(262, &[0])));
    let raster = decode(&built.bytes).unwrap();
    let inverted: Vec<u16> = built.pixels.iter().map(|&v| 255 - v).collect();
    assert_eq!(raster.data, inverted);
    assert!(raster.info.white_is_zero);
}

/// 2x2 RGB(표본 교차) 파일을 만들고 항목을 고친다.
fn build_rgb8(edit: impl FnOnce(&TiffBuilder, &mut Vec<RawEntry>)) -> (Vec<u8>, Vec<u16>) {
    let pixels: Vec<u8> = vec![10, 20, 30, 40, 50, 60, 70, 80, 90, 100, 110, 120];
    let mut b = TiffBuilder::classic();
    let at = b.blob(&pixels) as u32;
    let mut entries = gray8_entries(&b, 2, 2, at, 12);
    replace(&mut entries, b.short(258, &[8, 8, 8]));
    replace(&mut entries, b.short(262, &[2]));
    replace(&mut entries, b.short(277, &[3]));
    edit(&b, &mut entries);
    b.ifd(&entries);
    (b.finish(), pixels.iter().map(|&v| u16::from(v)).collect())
}

#[test]
fn rgb_sample_layout_edge_cases() {
    let (bytes, pixels) = build_rgb8(|_, _| {});
    let raster = decode(&bytes).unwrap();
    assert_eq!((raster.channels, raster.bits), (3, 8));
    assert_eq!(raster.data, pixels);
    assert!(raster.info.was_rgb && !raster.info.rgb_is_gray);
    // (299×10 + 587×20 + 114×30 + 500) / 1000 = 18.65 → 18
    assert_eq!(raster.to_gray().data, [18, 48, 78, 108]);

    // BitsPerSample이 하나만 적혀 있으면 모든 표본에 같은 값으로 읽고 알린다.
    let (bytes, pixels) = build_rgb8(|b, e| replace(e, b.short(258, &[8])));
    let raster = decode(&bytes).unwrap();
    assert_eq!(raster.data, pixels);
    assert!(
        has_note(&raster, "BitsPerSample이 하나(8)만"),
        "{:?}",
        raster.info.notes
    );

    // PhotometricInterpretation이 없고 표본이 3개면 RGB로 본다.
    let (bytes, pixels) = build_rgb8(|_, e| remove(e, 262));
    let raster = decode(&bytes).unwrap();
    assert_eq!(raster.data, pixels);
    assert!(raster.info.was_rgb);
    assert!(
        has_note(&raster, "RGB(으)로 읽었습니다"),
        "{:?}",
        raster.info.notes
    );

    let (bytes, _) = build_rgb8(|b, e| replace(e, b.short(258, &[8, 8])));
    let err = decode_err(&bytes);
    assert!(matches!(err, TiffError::Corrupt(_)), "{err:?}");
    assert!(
        err.message()
            .contains("BitsPerSample 개수(2)가 SamplesPerPixel(3)보다 적습니다"),
        "{err}"
    );

    let (bytes, _) = build_rgb8(|b, e| replace(e, b.short(258, &[8, 16, 8])));
    let err = decode_err(&bytes);
    assert!(matches!(err, TiffError::Unsupported(_)), "{err:?}");
    assert!(err.message().contains("BitsPerSample=8,16,8"), "{err}");

    let (bytes, _) = build_rgb8(|b, e| {
        replace(e, b.short(258, &[8, 8, 8, 8, 8]));
        replace(e, b.short(277, &[5]));
    });
    let err = decode_err(&bytes);
    assert!(matches!(err, TiffError::Unsupported(_)), "{err:?}");
    assert!(
        err.message()
            .contains("RGB 영상에 표본이 5개(SamplesPerPixel=5)"),
        "{err}"
    );

    let (bytes, _) = build_rgb8(|b, e| replace(e, b.short(339, &[1, 1, 3])));
    assert!(decode_err(&bytes).message().contains("SampleFormat=3"));

    // 모든 화소가 r=g=b인 RGB.
    let mut b = TiffBuilder::classic();
    let at = b.blob(&[9, 9, 9, 200, 200, 200]) as u32;
    let mut entries = gray8_entries(&b, 2, 1, at, 6);
    replace(&mut entries, b.short(258, &[8, 8, 8]));
    replace(&mut entries, b.short(262, &[2]));
    replace(&mut entries, b.short(277, &[3]));
    b.ifd(&entries);
    let raster = decode(&b.finish()).unwrap();
    assert!(raster.info.rgb_is_gray);
    assert_eq!(raster.to_gray().data, [9, 200]);
}

#[test]
fn planar_rgba_reads_only_the_color_planes() {
    // 3x2, 면 분리, 표본 4개(RGB + 알파). 면마다 스트립 하나.
    let mut b = TiffBuilder::new(false, false);
    let r = b.blob(&[1, 2, 3, 4, 5, 6]) as u32;
    let g = b.blob(&[11, 12, 13, 14, 15, 16]) as u32;
    let bl = b.blob(&[21, 22, 23, 24, 25, 26]) as u32;
    let alpha = b.blob(&[255; 6]) as u32;
    let mut entries = gray8_entries(&b, 3, 2, r, 6);
    replace(&mut entries, b.short(258, &[8, 8, 8, 8]));
    replace(&mut entries, b.short(262, &[2]));
    replace(&mut entries, b.short(277, &[4]));
    replace(&mut entries, b.short(284, &[2]));
    replace(&mut entries, b.short(338, &[2]));
    replace(&mut entries, b.long(273, &[r, g, bl, alpha]));
    replace(&mut entries, b.long(279, &[6, 6, 6, 6]));
    b.ifd(&entries);
    let bytes = b.finish();
    let raster = decode(&bytes).unwrap();
    assert_eq!(raster.channels, 3);
    assert_eq!(
        raster.data,
        [
            1, 11, 21, 2, 12, 22, 3, 13, 23, 4, 14, 24, 5, 15, 25, 6, 16, 26
        ]
    );
    assert!(raster.info.alpha_dropped);
    assert!(has_note(&raster, "알파"), "{:?}", raster.info.notes);

    // 알파 면의 위치가 파일 밖이어도(읽지 않으므로) 색은 읽힌다. 위치 개수가 모자라면 오류다.
    let mut b = TiffBuilder::classic();
    let r = b.blob(&[1, 2]) as u32;
    let mut entries = gray8_entries(&b, 2, 1, r, 2);
    replace(&mut entries, b.short(258, &[8, 8, 8, 8]));
    replace(&mut entries, b.short(262, &[2]));
    replace(&mut entries, b.short(277, &[4]));
    replace(&mut entries, b.short(284, &[2]));
    replace(&mut entries, b.long(273, &[r, r, r, 0x7000_0000]));
    replace(&mut entries, b.long(279, &[2, 2, 2, 2]));
    b.ifd(&entries);
    assert_eq!(decode(&b.finish()).unwrap().data, [1, 1, 1, 2, 2, 2]);

    let mut b = TiffBuilder::classic();
    let r = b.blob(&[1, 2]) as u32;
    let mut entries = gray8_entries(&b, 2, 1, r, 2);
    replace(&mut entries, b.short(258, &[8, 8, 8]));
    replace(&mut entries, b.short(262, &[2]));
    replace(&mut entries, b.short(277, &[3]));
    replace(&mut entries, b.short(284, &[2]));
    replace(&mut entries, b.long(273, &[r, r]));
    replace(&mut entries, b.long(279, &[2, 2]));
    b.ifd(&entries);
    let err = decode_err(&b.finish());
    assert!(
        err.message()
            .contains("스트립 3개가 필요한데 위치 태그에는 2개뿐"),
        "{err}"
    );
}

// ---------------------------------------------------------------------------
// 팔레트
// ---------------------------------------------------------------------------

#[test]
fn palette_errors_are_reported() {
    let ramp: Vec<u16> = (0..768).map(|i| ((i % 256) * 257) as u16).collect();
    // 정상: 회색 계단 팔레트.
    let built = build_gray8(5, 4, |b, e, _| {
        replace(e, b.short(262, &[3]));
        replace(e, b.short(320, &ramp));
    });
    let raster = decode(&built.bytes).unwrap();
    assert_eq!((raster.channels, raster.bits), (1, 16));
    assert!(raster.info.was_palette && raster.info.palette_is_gray);
    assert_eq!(raster.info.palette_scale, PaletteScale::Times257);
    let scaled: Vec<u16> = built.pixels.iter().map(|&v| v * 257).collect();
    assert_eq!(raster.data, scaled);
    let gray = raster.to_gray();
    assert_eq!((gray.bits, &gray.data), (8, &built.pixels));

    let cases: [(Edit, &str); 4] = [
        (
            |b, e, _| replace(e, b.short(262, &[3])),
            "팔레트 영상(PhotometricInterpretation=3)인데 ColorMap 태그(320)가 없습니다",
        ),
        (
            |b, e, _| {
                replace(e, b.short(262, &[3]));
                replace(e, b.short(320, &[0; 30]));
            },
            "ColorMap 항목 수가 모자랍니다(8비트 팔레트에는 768개가 필요한데 30개뿐)",
        ),
        (
            |b, e, _| {
                replace(e, b.short(262, &[3]));
                replace(e, b.long(320, &[0; 768]));
            },
            "ColorMap의 값 형식이 SHORT가 아닙니다",
        ),
        (
            |b, e, _| {
                replace(e, b.short(262, &[3]));
                replace(e, b.at_offset(320, 3, 768, 0x7000_0000));
            },
            "태그 320(ColorMap)의 값이 파일 범위를 벗어납니다",
        ),
    ];
    for (edit, part) in cases {
        let built = build_gray8(5, 4, edit);
        let err = decode_err(&built.bytes);
        assert!(matches!(err, TiffError::Corrupt(_)), "{part}: {err:?}");
        assert!(err.message().contains(part), "{part}: {err}");
    }
}

#[test]
fn sixteen_bit_palettes_keep_all_sixteen_bits() {
    let width = 300_u32;
    let height = 4_u32;
    let pixels: Vec<u16> = (0..width * height).map(|i| (i * 55) as u16).collect();

    // 16비트 회색 계단(항목 i = i): 값이 그대로 나오고 8비트로 뭉개지지 않는다.
    let options = WriteOptions {
        palette: Some(Palette::GrayRamp),
        ..WriteOptions::default()
    };
    let bytes = write_tiff(width, height, PixelData::Gray16(&pixels), &options).unwrap();
    let file = parse(&bytes).unwrap();
    assert_eq!(
        file.structure_line(),
        "TIFF(II) 1쪽 · 300x4 · 16비트 · 팔레트(회색) · 압축 없음 · 스트립 1개"
    );
    let raster = decode_page(&bytes, &file, 0).unwrap();
    assert_eq!(
        (raster.channels, raster.bits, raster.info.file_bits),
        (1, 16, 16)
    );
    assert_eq!(raster.info.palette_scale, PaletteScale::Full16);
    assert_eq!(raster.data, pixels);
    let gray = raster.to_gray();
    assert_eq!((gray.bits, &gray.data), (16, &pixels));

    // 16비트 색 팔레트: 3채널이 된다.
    let mut map = vec![0_u16; 3 * 65_536];
    for i in 0..65_536_usize {
        map[i] = i as u16;
        map[65_536 + i] = 65_535 - i as u16;
        map[2 * 65_536 + i] = (i / 2) as u16;
    }
    let options = WriteOptions {
        palette: Some(Palette::Custom(map)),
        ..WriteOptions::default()
    };
    let bytes = write_tiff(width, height, PixelData::Gray16(&pixels), &options).unwrap();
    let file = parse(&bytes).unwrap();
    assert_eq!(file.pages[0].color_map_is_gray, Some(false));
    let raster = decode_page(&bytes, &file, 0).unwrap();
    assert_eq!((raster.channels, raster.bits), (3, 16));
    assert!(raster.info.was_palette && !raster.info.palette_is_gray);
    let want: Vec<u16> = pixels
        .iter()
        .flat_map(|&v| [v, 65_535 - v, v / 2])
        .collect();
    assert_eq!(raster.data, want);
}

// ---------------------------------------------------------------------------
// 타일
// ---------------------------------------------------------------------------

#[test]
fn hand_built_tiles_are_cropped_to_the_image() {
    // 5x3 영상, 타일 4x2 → 가로 2 × 세로 2 = 타일 4개. 타일은 영상 밖까지 꽉 찬 크기로 저장된다.
    let image: Vec<u8> = (1..=15).collect();
    let mut b = TiffBuilder::classic();
    let mut offsets = Vec::new();
    for ty in 0..2_usize {
        for tx in 0..2_usize {
            let mut tile = vec![99_u8; 8];
            for y in 0..2 {
                for x in 0..4 {
                    let (ix, iy) = (tx * 4 + x, ty * 2 + y);
                    if ix < 5 && iy < 3 {
                        tile[y * 4 + x] = image[iy * 5 + ix];
                    }
                }
            }
            offsets.push(b.blob(&tile) as u32);
        }
    }
    let tile_entries = |b: &TiffBuilder, tile_width: u32, offsets: &[u32]| {
        vec![
            b.long(256, &[5]),
            b.long(257, &[3]),
            b.short(258, &[8]),
            b.short(259, &[1]),
            b.short(262, &[1]),
            b.long(322, &[tile_width]),
            b.long(323, &[2]),
            b.long(324, offsets),
            b.long(325, &vec![8; offsets.len()]),
        ]
    };
    let entries = tile_entries(&b, 4, &offsets);
    b.ifd(&entries);
    let good = b.finish();
    let raster = decode(&good).unwrap();
    assert_eq!((raster.width, raster.height), (5, 3));
    let want: Vec<u16> = image.iter().map(|&v| u16::from(v)).collect();
    assert_eq!(raster.data, want);

    // 타일 수가 모자란다.
    let mut b = TiffBuilder::classic();
    let at = b.blob(&[0; 8]) as u32;
    let entries = tile_entries(&b, 4, &[at, at, at]);
    b.ifd(&entries);
    let err = decode_err(&b.finish());
    assert!(matches!(err, TiffError::Corrupt(_)), "{err:?}");
    assert!(
        err.message()
            .contains("타일 4개가 필요한데 위치 태그에는 3개뿐"),
        "{err}"
    );

    // 타일 폭이 0.
    let mut b = TiffBuilder::classic();
    let at = b.blob(&[0; 8]) as u32;
    let entries = tile_entries(&b, 0, &[at, at, at, at]);
    b.ifd(&entries);
    let err = decode_err(&b.finish());
    assert!(matches!(err, TiffError::Corrupt(_)), "{err:?}");
    assert!(
        err.message()
            .contains("타일 크기가 없거나 0입니다(TileWidth 0, TileLength 2)"),
        "{err}"
    );

    // 타일이 파일 밖.
    let mut b = TiffBuilder::classic();
    let at = b.blob(&[0; 8]) as u32;
    let entries = tile_entries(&b, 4, &[at, at, 0x7000_0000, at]);
    b.ifd(&entries);
    let err = decode_err(&b.finish());
    assert!(
        err.message()
            .contains("타일 3이(가) 파일 범위를 벗어납니다"),
        "{err}"
    );
}

/// 무압축(stored) 블록으로 만든 zlib 스트림.
fn zlib_stored(data: &[u8]) -> Vec<u8> {
    let mut out = vec![0x78, 0x01];
    if data.is_empty() {
        out.extend([1, 0, 0, 0xFF, 0xFF]);
    }
    let mut blocks = data.chunks(65_535).peekable();
    while let Some(block) = blocks.next() {
        out.push(u8::from(blocks.peek().is_none()));
        let n = block.len() as u16;
        out.extend(n.to_le_bytes());
        out.extend((!n).to_le_bytes());
        out.extend_from_slice(block);
    }
    out.extend(pg_codec::checksum::adler32(data).to_be_bytes());
    out
}

/// 8비트 회색 w×h, 타일 tw×th 하나짜리 영상. `data`는 그 타일의 저장된(압축된) 바이트.
fn one_tile_gray8(w: u32, h: u32, tw: u32, th: u32, compression: u16, data: &[u8]) -> Vec<u8> {
    let mut b = TiffBuilder::classic();
    let at = b.blob(data) as u32;
    let entries = vec![
        b.long(256, &[w]),
        b.long(257, &[h]),
        b.short(258, &[8]),
        b.short(259, &[compression]),
        b.short(262, &[1]),
        b.long(322, &[tw]),
        b.long(323, &[th]),
        b.long(324, &[at]),
        b.long(325, &[data.len() as u32]),
    ];
    b.ifd(&entries);
    b.finish()
}

#[test]
fn tiles_far_larger_than_the_image_are_rejected_before_unpacking() {
    // 보고된 폭탄의 꼴: 16x16 영상에 타일 65536x16384(한 장 1GiB). 압축을 풀기 전에 거른다.
    let bytes = one_tile_gray8(16, 16, 65_536, 16_384, 8, &zlib_stored(&[0; 4096]));
    let err = decode_err(&bytes);
    assert!(matches!(err, TiffError::Corrupt(_)), "{err:?}");
    assert!(
        err.message()
            .contains("타일 크기 65536x16384가 영상 16x16에 비해 너무 큽니다"),
        "{err}"
    );
    // 세로만 큰 경우도 같다.
    let err = decode_err(&one_tile_gray8(16, 16, 16, 8192, 1, &[0; 256]));
    assert!(
        err.message()
            .contains("타일 크기 16x8192가 영상 16x16에 비해 너무 큽니다"),
        "{err}"
    );

    // 타일 크기는 영상에 맞지만 한 장의 바이트 수가 결과 버퍼 한도(1GiB)를 넘는다(16비트 32768x32768 = 2GiB).
    let mut b = TiffBuilder::classic();
    let at = b.blob(&[0; 64]) as u32;
    b.ifd(&[
        b.long(256, &[20_000]),
        b.long(257, &[20_000]),
        b.short(258, &[16]),
        b.short(259, &[1]),
        b.short(262, &[1]),
        b.long(322, &[32_768]),
        b.long(323, &[32_768]),
        b.long(324, &[at]),
        b.long(325, &[64]),
    ]);
    let err = decode_err(&b.finish());
    assert!(matches!(err, TiffError::TooLarge(_)), "{err:?}");
    assert!(err.message().contains("타일 한 장"), "{err}");
}

#[test]
fn tiles_only_unpack_the_rows_inside_the_image() {
    // 16x16 영상, 타일 4096x4096(한 장 16MiB). 영상 안에 드는 16행(64KiB)만 풀면 된다.
    // 압축 자료가 그 16행분뿐이어도 읽히고, 풀어 내는 양도 그만큼이다.
    let rows: Vec<u8> = (0..4096 * 16).map(|i| (i % 4096 % 251) as u8).collect();
    let want: Vec<u16> = (0..16 * 16).map(|i| (i % 16) as u16).collect();
    for (label, compression, data) in [
        ("Deflate", 8, zlib_stored(&rows)),
        (
            "PackBits",
            32773,
            rows.chunks(128)
                .flat_map(|c| {
                    let mut run = vec![(c.len() - 1) as u8];
                    run.extend_from_slice(c);
                    run
                })
                .collect(),
        ),
        ("없음", 1, rows.clone()),
    ] {
        let bytes = one_tile_gray8(16, 16, 4096, 4096, compression, &data);
        let raster = decode(&bytes).unwrap_or_else(|e| panic!("{label}: {e}"));
        assert_eq!((raster.width, raster.height), (16, 16), "{label}");
        assert_eq!(raster.data, want, "{label}");
    }

    // 영상보다 큰 정상 타일(16x16 영상에 256x256 타일)은 타일 전체가 저장돼 있어도 그대로 읽힌다.
    let tile: Vec<u8> = (0..256 * 256).map(|i| (i % 256 + i / 256) as u8).collect();
    let want: Vec<u16> = (0..16 * 16)
        .map(|i| u16::from(tile[(i / 16) * 256 + i % 16]))
        .collect();
    for (label, compression, data) in [
        ("Deflate", 8, zlib_stored(&tile)),
        ("없음", 1, tile.clone()),
    ] {
        let raster = decode(&one_tile_gray8(16, 16, 256, 256, compression, &data))
            .unwrap_or_else(|e| panic!("{label}: {e}"));
        assert_eq!(raster.data, want, "{label}");
        assert!(
            raster.info.notes.is_empty(),
            "{label}: {:?}",
            raster.info.notes
        );
    }
    // 4096을 넘더라도 영상 변을 2의 거듭제곱으로 올린 크기까지는 받는다(5000 폭 → 8192 타일).
    let raster = decode(&one_tile_gray8(5000, 2, 8192, 16, 1, &vec![3; 8192 * 2])).unwrap();
    assert_eq!(raster.data, vec![3; 10_000]);
}

// ---------------------------------------------------------------------------
// 끝이 잘린 파일(관대 모드)
// ---------------------------------------------------------------------------

const LENIENT: DecodeOptions = DecodeOptions {
    allow_truncated: true,
};

fn decode_lenient(bytes: &[u8]) -> Result<Raster, TiffError> {
    let file = parse(bytes)?;
    decode_page_with(bytes, &file, file.main_page_index(), &LENIENT)
}

/// IFD를 앞에, 스트립들을 파일 끝에 둔 8비트 영상. 스트립마다 `rows`행.
fn strips_at_end(
    w: u32,
    h: u32,
    rows: u32,
    compression: u16,
    photometric: u16,
    strips: &[Vec<u8>],
) -> Vec<u8> {
    let build = |base: u32| {
        let mut b = TiffBuilder::classic();
        let mut offsets = Vec::new();
        let mut at = base;
        for strip in strips {
            offsets.push(at);
            at += strip.len() as u32;
        }
        let counts: Vec<u32> = strips.iter().map(|s| s.len() as u32).collect();
        b.ifd(&[
            b.long(256, &[w]),
            b.long(257, &[h]),
            b.short(258, &[8]),
            b.short(259, &[compression]),
            b.short(262, &[photometric]),
            b.long(273, &offsets),
            b.short(277, &[1]),
            b.long(278, &[rows]),
            b.long(279, &counts),
        ]);
        let start = b.position() as u32;
        for strip in strips {
            b.blob(strip);
        }
        (start, b.finish())
    };
    let (start, _) = build(0);
    let (again, bytes) = build(start);
    assert_eq!(start, again);
    bytes
}

#[test]
fn truncated_sample_tiff_is_an_error_strictly_and_partly_readable_leniently() {
    let spec = SampleSpec {
        width: 256,
        height: 192,
        ..SampleSpec::default()
    };
    let full = sample_fei_tiff(&spec);
    let whole = decode(&full).unwrap();
    assert_eq!(whole.info.truncated_rows, 0);
    // 잘리지 않은 파일은 관대 모드에서도 똑같이 읽힌다.
    assert_eq!(decode_lenient(&full).unwrap(), whole);

    let cut = &full[..full.len() - 5000];
    let err = decode_err(cut);
    assert!(matches!(err, TiffError::Corrupt(_)), "{err:?}");
    assert!(err.message().contains("파일 범위를 벗어납니다"), "{err}");

    let raster = decode_lenient(cut).unwrap();
    // 끝의 5000바이트 = 19.5행 → 온전한 행은 172행, 못 읽은 행은 20행.
    assert_eq!((raster.width, raster.height), (256, 192));
    assert_eq!(raster.info.truncated_rows, 20);
    let kept = 172 * 256;
    assert_eq!(raster.data[..kept], whole.data[..kept]);
    assert!(raster.data[kept..].iter().all(|&v| v == 0));
    assert!(
        has_note(
            &raster,
            "파일이 잘려 아래 20행을 읽지 못했습니다(검게 보이는 부분)"
        ),
        "{:?}",
        raster.info.notes
    );
    // 장비 정보는 그대로 읽힌다.
    let file = parse(cut).unwrap();
    assert!(pg_tiff::fei::read_fei(&file).facts.beam.is_some());
}

#[test]
fn truncated_compressed_strips_are_zero_filled_leniently() {
    // 8x8, 2행씩 스트립 4개, PackBits(그대로 묶음), WhiteIsZero. 셋째 스트립 가운데에서 파일이 끝난다.
    let image: Vec<u8> = (0..64).map(|i| i as u8 * 3).collect();
    let strips: Vec<Vec<u8>> = image
        .chunks(16)
        .map(|c| {
            let mut s = vec![15_u8];
            s.extend_from_slice(c);
            s
        })
        .collect();
    let full = strips_at_end(8, 8, 2, 32773, 0, &strips);
    let whole = decode(&full).unwrap();
    assert_eq!(whole.data[0], 255);

    let cut = &full[..full.len() - 17 - 8];
    let err = decode_err(cut);
    assert!(
        err.message()
            .contains("스트립 3이(가) 파일 범위를 벗어납니다"),
        "{err}"
    );

    let raster = decode_lenient(cut).unwrap();
    assert_eq!(raster.info.truncated_rows, 4);
    assert_eq!(raster.data[..32], whole.data[..32]);
    // 반전(WhiteIsZero)한 뒤에도 못 읽은 곳은 검은색(0)이다.
    assert!(
        raster.data[32..].iter().all(|&v| v == 0),
        "{:?}",
        raster.data
    );
    assert!(
        has_note(&raster, "파일이 잘려 아래 4행을 읽지 못했습니다"),
        "{:?}",
        raster.info.notes
    );

    // 무압축 스트립이 파일 끝에서 행 가운데가 잘렸다: 온전한 행까지만 쓴다.
    let plain: Vec<Vec<u8>> = image.chunks(16).map(<[u8]>::to_vec).collect();
    let full = strips_at_end(8, 8, 2, 1, 1, &plain);
    let raster = decode_lenient(&full[..full.len() - 21]).unwrap();
    // 마지막 21바이트 = 넷째 스트립 16바이트 + 셋째 스트립의 5바이트 → 셋째 스트립의 둘째 행부터 못 읽는다.
    assert_eq!(raster.info.truncated_rows, 3);
    let want: Vec<u16> = image[..40].iter().map(|&v| u16::from(v)).collect();
    assert_eq!(raster.data[..40], want);
    assert!(raster.data[40..].iter().all(|&v| v == 0));
}

#[test]
fn lenient_mode_does_not_invent_a_large_image_from_a_tiny_file() {
    // 20000x20000이라고 적었지만 화소는 20바이트뿐이다. 관대 모드에서도 큰 메모리를 쓰지 않고 오류다.
    let built = build_gray8(5, 4, |b, e, _| {
        replace(e, b.long(256, &[20_000]));
        replace(e, b.long(257, &[20_000]));
        replace(e, b.long(279, &[400_000_000]));
        remove(e, 278);
    });
    let err = decode_lenient(&built.bytes).unwrap_err();
    assert!(matches!(err, TiffError::Corrupt(_)), "{err:?}");
    assert!(err.message().contains("파일 범위를 벗어납니다"), "{err}");
    // 손상된(잘리지 않은) 압축 자료는 관대 모드에서도 오류다.
    let bytes = compressed_gray8(8, 2, 32773, &[0x7F, 1, 2], &[]);
    assert!(decode_lenient(&bytes).is_err());
}

// ---------------------------------------------------------------------------
// 그 밖
// ---------------------------------------------------------------------------

#[test]
fn decode_needs_the_same_bytes_that_were_parsed() {
    let built = build_gray8(5, 4, |_, _, _| {});
    let file = parse(&built.bytes).unwrap();
    let err = decode_page(&built.bytes[..built.bytes.len() - 1], &file, 0).unwrap_err();
    assert!(matches!(err, TiffError::InvalidInput(_)), "{err:?}");
    assert!(err.message().contains("같은 파일 바이트"), "{err}");
    let err = decode_page(&built.bytes, &file, 7).unwrap_err();
    assert!(matches!(err, TiffError::InvalidInput(_)), "{err:?}");
    assert!(
        err.message().contains("8쪽은 없습니다(이 파일은 1쪽)"),
        "{err}"
    );
}

#[test]
fn images_in_child_ifds_decode_with_decode_ifd() {
    let mut b = TiffBuilder::classic();
    let small = b.blob(&[1, 2, 3, 4]) as u32;
    let large = b.blob(&[5; 36]) as u32;
    let child_entries = gray8_entries(&b, 2, 2, small, 4);
    let child = b.child_ifd(&child_entries);
    let mut entries = gray8_entries(&b, 6, 6, large, 36);
    replace(&mut entries, b.long(330, &[child as u32]));
    b.ifd(&entries);
    let bytes = b.finish();
    let file = parse(&bytes).unwrap();
    assert!(file.warnings.is_empty(), "{:?}", file.warnings);
    let page = &file.pages[0];
    assert_eq!(decode_ifd(&bytes, &file, page).unwrap().data, vec![5; 36]);
    assert_eq!(
        decode_ifd(&bytes, &file, &page.children[0]).unwrap().data,
        [1, 2, 3, 4]
    );
}

#[test]
fn sixteen_bit_values_follow_the_file_byte_order() {
    for little in [true, false] {
        let mut b = TiffBuilder::new(little, false);
        let values = [0_u16, 1, 256, 0x1234, 0xFFFF, 0x00FF];
        let at = b.blob(&b.u16s(&values)) as u32;
        let mut entries = gray8_entries(&b, 3, 2, at, 12);
        replace(&mut entries, b.short(258, &[16]));
        b.ifd(&entries);
        let raster = decode(&b.finish()).unwrap();
        assert_eq!(
            (raster.bits, raster.info.file_bits),
            (16, 16),
            "little={little}"
        );
        assert_eq!(raster.data, values, "little={little}");
    }
    // WhiteIsZero 16비트는 65535에서 뺀다.
    let options = WriteOptions {
        white_is_zero: true,
        ..WriteOptions::default()
    };
    let bytes = write_tiff(3, 1, PixelData::Gray16(&[0, 1, 65_535]), &options).unwrap();
    let raster = decode(&bytes).unwrap();
    assert_eq!(raster.data, [65_535, 65_534, 0]);
    assert!(raster.info.white_is_zero);
}

fn gray16(data: Vec<u16>) -> Raster {
    Raster {
        width: data.len(),
        height: 1,
        channels: 1,
        bits: 16,
        data,
        info: RasterInfo::default(),
    }
}

#[test]
fn percentile_window_is_exact_and_deterministic() {
    // 0..=1000 계단. 화소 1001개, 순위는 0..=1000.
    let ramp = gray16((0..=1000).collect());
    // 기본 창 0.1~99.9%: lo = 순위 floor(0.001×1000)=1의 값 1, hi = 순위 ceil(0.999×1000)=999의 값 999.
    let w = ramp.to_u8_percentile(pg_tiff::DEFAULT_LO_PERCENT, pg_tiff::DEFAULT_HI_PERCENT);
    assert!(w.windowed);
    assert_eq!((w.lo, w.hi), (1, 999));
    assert_eq!(w.image.data[0], 0);
    assert_eq!(w.image.data[1], 0);
    assert_eq!(w.image.data[999], 255);
    assert_eq!(w.image.data[1000], 255);
    // (500−1)×255/998 = 127.5 → 정확히 .5이면 올림.
    assert_eq!(w.image.data[500], 128);
    // (2−1)×255/998 = 0.2555 → 0, (3−1)×255/998 = 0.511 → 1.
    assert_eq!((w.image.data[2], w.image.data[3]), (0, 1));
    // 단조 증가.
    assert!(w.image.data.windows(2).all(|p| p[0] <= p[1]));

    // 0~100%: 최솟값과 최댓값.
    let full = ramp.to_u8_percentile(0.0, 100.0);
    assert_eq!((full.lo, full.hi), (0, 1000));
    assert_eq!(
        (
            full.image.data[0],
            full.image.data[1000],
            full.image.data[500]
        ),
        (0, 255, 128)
    );

    // 인자를 거꾸로 주거나 범위를 벗어나게 주거나 NaN을 줘도 같은 규칙으로 돌려준다.
    assert_eq!(ramp.to_u8_percentile(99.9, 0.1), w);
    assert_eq!(ramp.to_u8_percentile(-5.0, 250.0), full);
    assert_eq!(ramp.to_u8_percentile(f64::NAN, f64::NAN), w);
    assert_eq!(
        ramp.to_u8_percentile(0.1, 99.9),
        w,
        "같은 입력에는 같은 결과"
    );

    // 값이 하나뿐인 영상: lo = hi. v ≤ lo는 0.
    let flat = gray16(vec![500; 64]).to_u8_percentile(0.1, 99.9);
    assert_eq!((flat.lo, flat.hi), (500, 500));
    assert!(flat.image.data.iter().all(|&v| v == 0));
    // 두 값: 아래는 0, 위는 255.
    let two = gray16(vec![100, 100, 100, 900, 900, 900]).to_u8_percentile(0.0, 100.0);
    assert_eq!(two.image.data, [0, 0, 0, 255, 255, 255]);

    // 튀는 값 몇 개는 창 밖으로 밀려난다(화소 10,000개 가운데 1개).
    let mut data = vec![1000_u16; 5000];
    data.extend(vec![2000_u16; 4999]);
    data.push(65_535);
    let spiky = gray16(data).to_u8_percentile(0.1, 99.9);
    assert_eq!((spiky.lo, spiky.hi), (1000, 2000));
    assert_eq!(spiky.image.data[9999], 255);

    // 8비트 입력은 그대로 넘긴다.
    let eight = Raster {
        bits: 8,
        ..gray16(vec![0, 7, 255])
    };
    let passed = eight.to_u8_percentile(0.1, 99.9);
    assert!(!passed.windowed);
    assert_eq!((passed.lo, passed.hi), (0, 255));
    assert_eq!(passed.image.data, [0, 7, 255]);
    assert_eq!((passed.image.width, passed.image.height), (3, 1));

    // 빈 영상도 panic하지 않는다.
    let empty = gray16(Vec::new()).to_u8_percentile(0.1, 99.9);
    assert!(empty.image.data.is_empty());
}
