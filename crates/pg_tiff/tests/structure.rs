//! 손으로 조립한 TIFF로 구조 읽기를 본다: v0.1 시험 6개에 해당하는 것, 모든 값 형식, 한도,
//! 깨진 연결, 자식 IFD, 주 영상 고르기. 어떤 경우에도 panic하지 않고 한국어로 사유를 남겨야 한다.

mod common;

use common::{RawEntry, TiffBuilder, gray8_entries};
use pg_tiff::fei::{AngleReading, AngleUnit, MetaKind, read_fei};
use pg_tiff::parse::{MAX_ENTRY_WARNINGS, MAX_WARNINGS};
use pg_tiff::{
    ByteOrder, ChunkLayout, IfdKind, Limits, TextEncoding, TiffError, Value, decode_page,
    decode_text, parse, parse_with_limits, tags,
};

/// v0.1 시험이 쓰던 조립기 그대로: ASCII 태그 하나만 든 클래식 TIFF.
fn classic(tag: u16, value: &[u8]) -> Vec<u8> {
    let mut file = b"II\x2a\0\x08\0\0\0\x01\0".to_vec();
    file.extend(tag.to_le_bytes());
    file.extend(2_u16.to_le_bytes());
    file.extend((value.len() as u32).to_le_bytes());
    if value.len() <= 4 {
        file.extend(value);
        file.resize(22, 0);
    } else {
        file.extend(26_u32.to_le_bytes());
    }
    file.extend(0_u32.to_le_bytes());
    if value.len() > 4 {
        file.extend(value);
    }
    file
}

fn has_warning(file: &pg_tiff::TiffFile, part: &str) -> bool {
    file.warnings.iter().any(|w| w.contains(part))
}

// ---------------------------------------------------------------------------
// v0.1의 시험 6개에 해당하는 것
// ---------------------------------------------------------------------------

#[test]
fn vendor_text_keeps_units_and_section() {
    let s = "[Stage]\r\nStageT=0.907571 rad";
    let file = parse(&classic(34682, s.as_bytes())).unwrap();
    let entry = &file.pages[0].entries[0];
    assert_eq!(
        (entry.tag, entry.name, entry.type_name, entry.count),
        (34682, "FEI_HELIOS", "ASCII", s.len() as u64)
    );
    assert!(!entry.inline);
    assert_eq!(entry.value_offset, 26);
    let text = entry.text().unwrap();
    assert_eq!(text.text, s, "원문(단위, 구역, 줄바꿈)을 그대로 지킨다");
    assert_eq!((text.encoding, text.replaced), (TextEncoding::Ascii, 0));

    let info = read_fei(&file);
    let block = &info.blocks[0];
    assert_eq!(block.kind, MetaKind::Ini);
    assert_eq!(block.lines, ["[Stage]", "StageT=0.907571 rad"]);
    let fact = info.facts.stage_t.as_ref().unwrap();
    assert_eq!(fact.raw, "0.907571 rad");
    assert_eq!(fact.number, Some(0.907571));
    assert_eq!(fact.suffix, "rad");
    assert_eq!(fact.copy_line(), "[Stage] StageT=0.907571 rad");
    assert_eq!(
        fact.source.label(),
        "FEI_HELIOS(34682) [Stage] StageT · 2번째 줄"
    );
    let reading = AngleReading::stage_tilt_of(fact).unwrap();
    assert_eq!(reading.unit, AngleUnit::Radians);
    assert!((reading.degrees.unwrap() - 52.0).abs() < 0.001);
}

#[test]
fn inline_text_is_not_an_offset() {
    let file = parse(&classic(270, b"FIB\0")).unwrap();
    let entry = &file.pages[0].entries[0];
    assert!(entry.inline);
    assert_eq!(
        entry.value_offset, 18,
        "값은 항목의 값 칸에 그대로 들어 있다"
    );
    assert_eq!(entry.value, Value::Ascii(b"FIB\0".to_vec()));
    assert_eq!(entry.text().unwrap().text, "FIB");
    assert!(entry.problem.is_none() && !entry.truncated);
}

/// v0.1은 값이 파일 끝에서 잘리면 파일 전체를 거부했다. 지금은 읽힌 부분을 지키고 문제를 알린다.
#[test]
fn truncated_payload_is_flagged_and_partial_text_is_kept() {
    let mut bytes = classic(34682, b"[Beam]\nBeam=Ion");
    bytes.pop();
    let file = parse(&bytes).unwrap();
    let entry = &file.pages[0].entries[0];
    assert!(entry.truncated);
    let problem = entry.problem.as_deref().unwrap();
    assert!(problem.contains("파일 범위를 벗어납니다"), "{problem}");
    assert!(problem.contains("14바이트만 읽었습니다"), "{problem}");
    assert_eq!(entry.text().unwrap().text, "[Beam]\nBeam=Io");
    assert!(has_warning(
        &file,
        "1쪽 태그 34682(FEI_HELIOS): 값이 파일 범위를 벗어납니다"
    ));

    let info = read_fei(&file);
    assert!(info.blocks[0].truncated);
    assert!(
        info.warnings.iter().any(|w| w.contains("잘렸습니다")),
        "{:?}",
        info.warnings
    );
}

/// v0.1은 IFD 연결이 순환하면 파일 전체를 거부했다. 지금은 읽은 쪽까지 돌려주고 경고한다.
#[test]
fn directory_cycle_stops_with_a_warning() {
    let mut bytes = classic(270, b"one");
    bytes[22..26].copy_from_slice(&8_u32.to_le_bytes());
    let file = parse(&bytes).unwrap();
    assert_eq!(file.pages.len(), 1);
    assert_eq!(file.pages[0].next_offset, 8);
    assert!(has_warning(&file, "순환"), "{:?}", file.warnings);

    // 두 쪽이 서로를 가리키는 경우.
    let mut b = TiffBuilder::classic();
    let first = b.ifd(&[b.long(256, &[4]), b.long(257, &[4])]);
    b.ifd(&[b.long(256, &[5]), b.long(257, &[5])]);
    b.set_next(first);
    let file = parse(&b.finish()).unwrap();
    assert_eq!(file.pages.len(), 2);
    assert!(
        has_warning(&file, "IFD 연결이 순환합니다: 3번째 IFD"),
        "{:?}",
        file.warnings
    );
}

#[test]
fn extracts_utf16_device_metadata() {
    let mut payload = vec![0xff, 0xfe];
    for c in "CD=12 nm\0".encode_utf16() {
        payload.extend(c.to_le_bytes());
    }
    let decoded = decode_text(&payload);
    assert_eq!(decoded.text, "CD=12 nm");
    assert_eq!(decoded.encoding, TextEncoding::Utf16Le);

    // BOM 없이 UNDEFINED 형식 태그에 든 UTF-16 장비 정보도 읽힌다(리틀·빅 엔디안 모두).
    let ini = "[Beam]\r\nBeam=IBeam\r\n[Stage]\r\nStageT=0\r\n";
    for (little, encoding) in [
        (true, TextEncoding::Utf16Le),
        (false, TextEncoding::Utf16Be),
    ] {
        let mut raw = Vec::new();
        for c in ini.encode_utf16() {
            raw.extend(if little {
                c.to_le_bytes()
            } else {
                c.to_be_bytes()
            });
        }
        let mut b = TiffBuilder::classic();
        b.ifd(&[b.bytes(34682, 7, &raw)]);
        let info = read_fei(&parse(&b.finish()).unwrap());
        assert_eq!(info.blocks[0].encoding, encoding);
        assert_eq!(info.blocks[0].text, ini);
        assert_eq!(info.facts.beam.as_ref().unwrap().raw, "IBeam");
        assert_eq!(info.facts.stage_t.as_ref().unwrap().number, Some(0.0));
    }
}

#[test]
fn inspects_big_endian_bigtiff() {
    let mut bytes = b"MM\0\x2b\0\x08\0\0".to_vec();
    bytes.extend(16_u64.to_be_bytes());
    bytes.extend(1_u64.to_be_bytes());
    bytes.extend(256_u16.to_be_bytes());
    bytes.extend(16_u16.to_be_bytes());
    bytes.extend(1_u64.to_be_bytes());
    bytes.extend(2048_u64.to_be_bytes());
    bytes.extend(0_u64.to_be_bytes());
    let file = parse(&bytes).unwrap();
    assert_eq!(
        (file.format_name(), file.pages[0].width),
        ("BigTIFF", Some(2048))
    );
    assert_eq!(file.byte_order, ByteOrder::Big);
    assert!(file.big_tiff);
    let entry = &file.pages[0].entries[0];
    assert_eq!(
        (entry.name, entry.type_name, entry.inline),
        ("ImageWidth", "LONG8", true)
    );
    assert_eq!(entry.value_offset, 36);
}

// ---------------------------------------------------------------------------
// 머리말
// ---------------------------------------------------------------------------

#[test]
fn inputs_that_are_not_tiff_are_explained() {
    let cases: [(&[u8], &str); 9] = [
        (b"", "빈 파일"),
        (b"II", "너무 짧습니다(2바이트)"),
        (b"MM\0\x2a\0\0", "너무 짧습니다(6바이트)"),
        (b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR", "PNG 영상"),
        (b"\xff\xd8\xff\xe0\0\x10JFIF", "JPEG 영상"),
        (b"hello, world", "'II'나 'MM'으로 시작하지 않습니다"),
        (
            b"II\x2c\0\x08\0\0\0",
            "42(TIFF)나 43(BigTIFF)이 아닙니다(읽은 값 44)",
        ),
        (b"II\x2b\0\x08\0\0\0", "BigTIFF 머리말이 잘렸습니다"),
        (
            b"II\x2b\0\x04\0\0\0\x10\0\0\0\0\0\0\0",
            "BigTIFF 머리말이 올바르지 않습니다",
        ),
    ];
    for (bytes, part) in cases {
        let err = parse(bytes).unwrap_err();
        assert!(matches!(err, TiffError::NotTiff(_)), "{bytes:?}: {err:?}");
        assert!(err.message().contains(part), "{bytes:?}: {err}");
        assert_eq!(err.to_string(), err.message());
    }
    // 머리말은 맞지만 첫 IFD가 없거나 읽을 수 없다.
    let err = parse(b"II\x2a\0\0\0\0\0").unwrap_err();
    assert!(matches!(err, TiffError::Structure(_)), "{err:?}");
    assert!(err.message().contains("첫 IFD 위치가 0"), "{err}");
    let err = parse(b"II\x2a\0\x40\0\0\0").unwrap_err();
    assert!(matches!(err, TiffError::Structure(_)), "{err:?}");
    assert!(err.message().contains("첫 IFD를 읽을 수 없습니다"), "{err}");
    assert!(err.message().contains("파일 범위를 벗어납니다"), "{err}");
    let err = parse(b"MM\0\x2a\xff\xff\xff\xff").unwrap_err();
    assert!(matches!(err, TiffError::Structure(_)), "{err:?}");
}

// ---------------------------------------------------------------------------
// 값 형식
// ---------------------------------------------------------------------------

#[test]
fn every_value_type_is_decoded_in_both_byte_orders_and_formats() {
    for (little, big) in [(true, false), (false, false), (true, true), (false, true)] {
        let mut b = TiffBuilder::new(little, big);
        let entries = vec![
            b.raw(60001, 1, 5, vec![1, 2, 3, 250, 5]),
            b.raw(60002, 2, 6, b"hello\0".to_vec()),
            b.raw(60003, 3, 3, b.u16s(&[1, 65535, 3])),
            b.raw(60004, 4, 2, b.u32s(&[1, 4_000_000_000])),
            b.raw(60005, 5, 2, b.u32s(&[1, 3, 4_000_000_000, 7])),
            b.raw(60006, 6, 3, vec![0xFF, 5, 0x80]),
            b.raw(60007, 7, 5, vec![0xDE, 0xAD, 0xBE, 0xEF, 1]),
            b.raw(60008, 8, 2, b.u16s(&[(-2_i16) as u16, 300])),
            b.raw(60009, 9, 2, b.u32s(&[(-70_000_i32) as u32, 5])),
            b.raw(60010, 10, 1, b.u32s(&[(-1_i32) as u32, 3])),
            b.raw(
                60011,
                11,
                2,
                b.u32s(&[1.5_f32.to_bits(), (-0.25_f32).to_bits()]),
            ),
            b.raw(60012, 12, 1, b.u64s(&[std::f64::consts::PI.to_bits()])),
            b.raw(60013, 13, 1, b.u32s(&[77])),
            b.raw(60016, 16, 1, b.u64s(&[1 << 40])),
            b.raw(60017, 17, 1, b.u64s(&[(-(1_i64 << 40)) as u64])),
            b.raw(60018, 18, 1, b.u64s(&[0x1_0000_0001])),
        ];
        let sizes: Vec<usize> = entries
            .iter()
            .map(|e| match &e.payload {
                common::Payload::Auto(data) | common::Payload::Slot(data) => data.len(),
            })
            .collect();
        b.ifd(&entries);
        let file = parse(&b.finish()).unwrap();
        assert_eq!(file.big_tiff, big);
        assert_eq!(
            file.byte_order,
            if little {
                ByteOrder::Little
            } else {
                ByteOrder::Big
            }
        );

        let expected: Vec<(u16, &str, Value)> = vec![
            (60001, "BYTE", Value::Bytes(vec![1, 2, 3, 250, 5])),
            (60002, "ASCII", Value::Ascii(b"hello\0".to_vec())),
            (60003, "SHORT", Value::Unsigned(vec![1, 65535, 3])),
            (60004, "LONG", Value::Unsigned(vec![1, 4_000_000_000])),
            (
                60005,
                "RATIONAL",
                Value::Rational(vec![(1, 3), (4_000_000_000, 7)]),
            ),
            (60006, "SBYTE", Value::Signed(vec![-1, 5, -128])),
            (
                60007,
                "UNDEFINED",
                Value::Bytes(vec![0xDE, 0xAD, 0xBE, 0xEF, 1]),
            ),
            (60008, "SSHORT", Value::Signed(vec![-2, 300])),
            (60009, "SLONG", Value::Signed(vec![-70_000, 5])),
            (60010, "SRATIONAL", Value::SRational(vec![(-1, 3)])),
            (60011, "FLOAT", Value::Float(vec![1.5, -0.25])),
            (60012, "DOUBLE", Value::Float(vec![std::f64::consts::PI])),
            (60013, "IFD", Value::Unsigned(vec![77])),
            (60016, "LONG8", Value::Unsigned(vec![1 << 40])),
            (60017, "SLONG8", Value::Signed(vec![-(1 << 40)])),
            (60018, "IFD8", Value::Unsigned(vec![0x1_0000_0001])),
        ];
        let page = &file.pages[0];
        assert_eq!(page.entries.len(), expected.len());
        let slot = if big { 8 } else { 4 };
        for ((entry, (tag, type_name, value)), size) in
            page.entries.iter().zip(&expected).zip(&sizes)
        {
            let at = format!("little={little} big={big} 태그 {tag}");
            assert_eq!(entry.tag, *tag, "{at}");
            assert_eq!(entry.name, tags::UNKNOWN, "{at}");
            assert_eq!(entry.type_name, *type_name, "{at}");
            assert_eq!(&entry.value, value, "{at}");
            assert_eq!(entry.count as usize, value.len(), "{at}");
            assert_eq!(entry.inline, *size <= slot, "{at}");
            assert!(
                entry.problem.is_none() && !entry.truncated,
                "{at}: {:?}",
                entry.problem
            );
            assert!(!entry.value_preview(60).is_empty(), "{at}");
        }
        // 숫자 꺼내기.
        assert_eq!(page.entries[0].first_u64(), Some(1));
        assert_eq!(page.entries[2].unsigned_values(), [1, 65535, 3]);
        assert_eq!(page.entries[4].first_f64(), Some(1.0 / 3.0));
        assert_eq!(
            page.entries[5].first_u64(),
            None,
            "음수는 부호 없는 값으로 주지 않는다"
        );
        assert_eq!(page.entries[9].first_f64(), Some(-1.0 / 3.0));
        assert_eq!(page.entries[10].first_f64(), Some(1.5));
        assert_eq!(page.entries[1].text().unwrap().text, "hello");
        assert_eq!(page.entries[2].bytes(), None);
    }
}

#[test]
fn unknown_tag_and_unknown_type_are_recorded_not_fatal() {
    let mut b = TiffBuilder::classic();
    b.ifd(&[
        b.long(256, &[7]),
        b.raw(60000, 99, 3, vec![1, 2, 3, 4]),
        b.raw(60001, 0, 1, vec![0; 4]),
        b.long(257, &[5]),
    ]);
    let file = parse(&b.finish()).unwrap();
    let page = &file.pages[0];
    assert_eq!((page.width, page.height), (Some(7), Some(5)));
    let odd = &page.entries[1];
    assert_eq!((odd.name, odd.type_name), ("알 수 없음", "알 수 없음"));
    assert_eq!(odd.value, Value::Unreadable);
    assert_eq!(odd.count, 3);
    assert!(
        odd.problem
            .as_deref()
            .unwrap()
            .contains("알 수 없는 값 형식(99)")
    );
    assert_eq!(odd.value_preview(40), "(읽지 못함)");
    assert!(
        page.entries[2]
            .problem
            .as_deref()
            .unwrap()
            .contains("알 수 없는 값 형식(0)")
    );
    assert!(has_warning(
        &file,
        "1쪽 태그 60000(알 수 없음): 알 수 없는 값 형식(99)"
    ));
    assert_eq!(tags::tag_name(256), "ImageWidth");
    assert!(
        tags::known_tag_count() >= 60,
        "이름을 아는 태그가 60개 이상이어야 한다"
    );
}

#[test]
fn numeric_arrays_are_capped_and_flagged() {
    let mut b = TiffBuilder::classic();
    let values: Vec<u32> = (0..70_000).collect();
    let entries = vec![b.long(60100, &values), b.short(60101, &[7, 8, 9])];
    b.ifd(&entries);
    let bytes = b.finish();

    let file = parse(&bytes).unwrap();
    let big = &file.pages[0].entries[0];
    assert_eq!(big.count, 70_000, "파일에 적힌 개수는 그대로 보여 준다");
    assert_eq!(big.value.len(), 65_536);
    assert!(big.truncated);
    assert!(
        big.problem.as_deref().unwrap().contains("한도 65536개"),
        "{:?}",
        big.problem
    );
    assert_eq!(big.unsigned_values()[65_535], 65_535);
    assert!(
        big.value_preview(200).ends_with("… (전체 70000개)"),
        "{}",
        big.value_preview(200)
    );
    let small = &file.pages[0].entries[1];
    assert_eq!(small.value, Value::Unsigned(vec![7, 8, 9]));
    assert!(!small.truncated && small.problem.is_none());

    let limits = Limits {
        max_numbers_per_tag: 4,
        ..Limits::default()
    };
    let limited = parse_with_limits(&bytes, &limits).unwrap();
    assert_eq!(
        limited.pages[0].entries[0].value,
        Value::Unsigned(vec![0, 1, 2, 3])
    );
    assert_eq!(
        limited.pages[0].entries[1].value,
        Value::Unsigned(vec![7, 8, 9])
    );
    assert!(!limited.pages[0].entries[1].truncated);
}

#[test]
fn text_is_limited_per_tag_and_per_file() {
    let text = "abcdefghijklmnopqrs"; // NUL까지 20바이트
    let mut b = TiffBuilder::classic();
    let entries: Vec<RawEntry> = (0..4).map(|i| b.ascii(60200 + i, text)).collect();
    b.ifd(&entries);
    let bytes = b.finish();

    // 태그당 한도.
    let limits = Limits {
        max_bytes_per_tag: 10,
        ..Limits::default()
    };
    let file = parse_with_limits(&bytes, &limits).unwrap();
    for entry in &file.pages[0].entries {
        assert_eq!(entry.value, Value::Ascii(b"abcdefghij".to_vec()));
        assert!(entry.truncated);
        assert_eq!(entry.count, 20);
        assert!(
            entry
                .problem
                .as_deref()
                .unwrap()
                .contains("태그당 한도 10바이트"),
            "{:?}",
            entry.problem
        );
    }

    // 파일당 한도: 20 + 5 + 0 + 0.
    let limits = Limits {
        max_bytes_per_file: 25,
        ..Limits::default()
    };
    let file = parse_with_limits(&bytes, &limits).unwrap();
    let lens: Vec<usize> = file.pages[0]
        .entries
        .iter()
        .map(|e| e.value.len())
        .collect();
    assert_eq!(lens, [20, 5, 0, 0]);
    assert!(file.pages[0].entries[0].problem.is_none());
    for entry in &file.pages[0].entries[1..] {
        assert!(entry.truncated);
        assert!(
            entry
                .problem
                .as_deref()
                .unwrap()
                .contains("파일당 한도 25바이트"),
            "{:?}",
            entry.problem
        );
    }

    // 기본 한도에서는 모두 읽힌다.
    let file = parse(&bytes).unwrap();
    assert!(
        file.pages[0]
            .entries
            .iter()
            .all(|e| e.value.len() == 20 && !e.truncated)
    );
    assert!(
        file.pages[0]
            .entries
            .iter()
            .all(|e| e.text().unwrap().text == text)
    );
}

#[test]
fn absurd_counts_and_offsets_are_flagged() {
    // BigTIFF: 개수 × 크기가 64비트를 넘는다.
    let mut b = TiffBuilder::new(true, true);
    b.ifd(&[b.raw(60300, 12, u64::MAX, Vec::new()), b.long(256, &[3])]);
    let file = parse(&b.finish()).unwrap();
    let entry = &file.pages[0].entries[0];
    assert_eq!(entry.value, Value::Unreadable);
    assert!(entry.truncated);
    assert!(
        entry
            .problem
            .as_deref()
            .unwrap()
            .contains("터무니없이 큽니다"),
        "{:?}",
        entry.problem
    );
    assert_eq!(file.pages[0].width, Some(3), "뒤의 항목은 그대로 읽힌다");

    // 클래식: 개수가 42억, 위치는 파일 안. 파일에 있는 만큼만(한도까지) 읽는다.
    let mut b = TiffBuilder::classic();
    b.ifd(&[
        b.at_offset(60301, 4, 0xFFFF_FFFF, 8),
        b.at_offset(60302, 3, 10, 0xFFFF_FFF0),
        b.at_offset(60303, 2, 0xFFFF_FFFF, 0xFFFF_FFFF),
    ]);
    let bytes = b.finish();
    let file = parse(&bytes).unwrap();
    let entries = &file.pages[0].entries;
    assert_eq!(entries[0].value.len(), (bytes.len() - 8) / 4);
    assert!(entries[0].truncated);
    assert!(
        entries[0]
            .problem
            .as_deref()
            .unwrap()
            .contains("파일 범위를 벗어납니다")
    );
    assert_eq!(entries[1].value, Value::Unsigned(Vec::new()));
    assert!(entries[1].truncated);
    assert!(
        entries[1]
            .problem
            .as_deref()
            .unwrap()
            .contains("파일 안에 있는 0바이트만")
    );
    assert_eq!(entries[2].value, Value::Ascii(Vec::new()));
    assert!(entries[2].truncated);
    assert_eq!(
        file.warnings.len(),
        4,
        "항목 3개의 경고와 '영상 없음' 경고: {:?}",
        file.warnings
    );
}

#[test]
fn overlapping_values_cannot_multiply_memory() {
    let mut b = TiffBuilder::classic();
    let at = b.blob(&vec![0x41_u8; 60_000]);
    let entries: Vec<RawEntry> = (0..2000)
        .map(|i| b.at_offset(42_000 + i, 7, 60_000, at))
        .collect();
    b.ifd(&entries);
    let bytes = b.finish();
    let file = parse(&bytes).unwrap();
    let kept: u64 = file.pages[0]
        .entries
        .iter()
        .map(|e| e.value.len() as u64)
        .sum();
    assert!(
        kept <= 4 * bytes.len() as u64,
        "읽어 둔 값 {kept}바이트가 파일 길이의 4배를 넘는다"
    );
    assert!(kept >= bytes.len() as u64);
    let flagged = file.pages[0]
        .entries
        .iter()
        .filter(|e| e.truncated && e.problem.as_deref().is_some_and(|p| p.contains("겹쳐")))
        .count();
    assert!(flagged >= 1990, "{flagged}");
    // 항목 경고는 한도까지만 적고 나머지는 건수만 적는다. 구조 경고("영상 없음")는 밀려나지 않는다.
    assert_eq!(
        file.warnings.len(),
        MAX_ENTRY_WARNINGS + 2,
        "항목 경고 + '영상 없음' + 생략 건수"
    );
    assert!(file.warnings.len() <= MAX_WARNINGS + 1);
    assert!(has_warning(&file, "폭과 높이"));
    assert!(
        file.warnings.last().unwrap().contains("생략했습니다"),
        "{:?}",
        file.warnings.last()
    );
}

#[test]
fn value_preview_is_short_and_readable() {
    let mut b = TiffBuilder::classic();
    let unreadable: Vec<u8> = (0..20).collect();
    let longs: Vec<u32> = (100..120).collect();
    b.ifd(&[
        b.ascii(270, "line1\r\nline2"),
        b.bytes(60400, 1, &unreadable),
        b.short(60401, &[1, 2, 3]),
        b.long(60402, &longs),
        b.raw(60403, 5, 2, b.u32s(&[1, 4, 5, 0])),
        b.bytes(60404, 7, b"plain readable text"),
    ]);
    let file = parse(&b.finish()).unwrap();
    let e = &file.pages[0].entries;
    assert_eq!(e[0].value_preview(80), "line1 ⏎ line2");
    assert_eq!(e[0].value_preview(5), "line1…");
    assert_eq!(
        e[1].value_preview(200),
        "바이트 20개: 00 01 02 03 04 05 06 07 08 09 0A 0B 0C 0D 0E 0F …"
    );
    assert_eq!(e[2].value_preview(80), "1, 2, 3");
    assert_eq!(
        e[3].value_preview(200),
        "100, 101, 102, 103, 104, 105, 106, 107, 108, 109, 110, 111 … (전체 20개)"
    );
    assert_eq!(e[4].value_preview(80), "1/4 (=0.25), 5/0");
    assert_eq!(e[5].value_preview(80), "plain readable text");
    assert_eq!(e[4].first_f64(), Some(0.25));
}

// ---------------------------------------------------------------------------
// IFD 연결과 한도
// ---------------------------------------------------------------------------

#[test]
fn ifd_chain_limit_stops_with_a_warning() {
    let mut b = TiffBuilder::classic();
    for i in 0..5 {
        b.ifd(&[b.long(256, &[10 + i]), b.long(257, &[10])]);
    }
    let bytes = b.finish();
    let file = parse(&bytes).unwrap();
    assert_eq!(file.pages.len(), 5);
    assert!(file.warnings.is_empty(), "{:?}", file.warnings);
    let labels: Vec<&str> = file.pages.iter().map(|p| p.label.as_str()).collect();
    assert_eq!(labels, ["1쪽", "2쪽", "3쪽", "4쪽", "5쪽"]);
    assert_eq!(file.pages[4].index, 4);

    let limits = Limits {
        max_ifds: 3,
        ..Limits::default()
    };
    let file = parse_with_limits(&bytes, &limits).unwrap();
    assert_eq!(file.pages.len(), 3);
    assert!(
        has_warning(&file, "IFD가 한도 3개를 넘어 3쪽까지만"),
        "{:?}",
        file.warnings
    );
}

#[test]
fn too_many_entries_fails_the_first_ifd_but_only_warns_later() {
    // 첫 IFD의 항목 수가 한도를 넘는다 → 오류.
    let mut bytes = b"II\x2a\0\x08\0\0\0".to_vec();
    bytes.extend(9000_u16.to_le_bytes());
    bytes.resize(8 + 2 + 9000 * 12 + 4, 0);
    let err = parse(&bytes).unwrap_err();
    assert!(matches!(err, TiffError::Structure(_)), "{err:?}");
    assert!(
        err.message().contains("항목 수 9000개가 한도 8192개"),
        "{err}"
    );

    // 둘째 IFD가 그러면 앞의 쪽은 돌려준다.
    let mut b = TiffBuilder::classic();
    b.ifd(&[b.long(256, &[4]), b.long(257, &[4])]);
    let mut fake = 9000_u16.to_le_bytes().to_vec();
    fake.resize(2 + 9000 * 12 + 4, 0);
    let at = b.blob(&fake);
    b.set_next(at);
    let file = parse(&b.finish()).unwrap();
    assert_eq!(file.pages.len(), 1);
    assert!(
        has_warning(&file, "2번째 IFD를 읽을 수 없어 앞의 1쪽까지만 읽었습니다"),
        "{:?}",
        file.warnings
    );
    assert!(has_warning(&file, "한도 8192개"));

    // 한도를 줄이면 작은 IFD도 걸린다.
    let mut b = TiffBuilder::classic();
    b.ifd(&[b.long(256, &[4]), b.long(257, &[4])]);
    let limits = Limits {
        max_entries_per_ifd: 1,
        ..Limits::default()
    };
    assert!(parse_with_limits(&b.finish(), &limits).is_err());
}

#[test]
fn broken_later_ifd_keeps_earlier_pages() {
    let mut b = TiffBuilder::classic();
    b.ifd(&[b.long(256, &[4]), b.long(257, &[4])]);
    b.ifd(&[b.long(256, &[5]), b.long(257, &[5])]);
    b.set_next(0x00FF_FFFF);
    let file = parse(&b.finish()).unwrap();
    assert_eq!(file.pages.len(), 2);
    assert!(
        has_warning(&file, "3번째 IFD를 읽을 수 없어 앞의 2쪽까지만 읽었습니다"),
        "{:?}",
        file.warnings
    );
}

#[test]
fn ifd_cut_at_end_of_file_keeps_the_readable_entries() {
    let mut b = TiffBuilder::classic();
    let strip = b.blob(&[9_u8; 16]);
    let entries = gray8_entries(&b, 4, 4, strip as u32, 16);
    let ifd = b.ifd(&entries) as usize;
    let full = b.finish();
    assert_eq!(full.len(), ifd + 2 + 9 * 12 + 4);
    assert_eq!(
        decode_page(&full, &parse(&full).unwrap(), 0).unwrap().data,
        vec![9; 16]
    );

    // 항목 3개와 조금만 남긴다.
    let cut = &full[..ifd + 2 + 3 * 12 + 5];
    let file = parse(cut).unwrap();
    assert_eq!(file.pages[0].entries.len(), 3);
    assert!(
        has_warning(&file, "항목 9개 중 3개만 읽었습니다"),
        "{:?}",
        file.warnings
    );
    assert_eq!(
        (file.pages[0].width, file.pages[0].height),
        (Some(4), Some(4))
    );
    assert_eq!(file.pages[0].layout, ChunkLayout::None);
    let err = decode_page(cut, &file, 0).unwrap_err();
    assert!(matches!(err, TiffError::Structure(_)), "{err:?}");
    assert!(err.message().contains("화소 위치 태그"), "{err}");

    // 항목이 하나도 들어가지 않으면 첫 IFD를 읽을 수 없다.
    let err = parse(&full[..ifd + 2 + 5]).unwrap_err();
    assert!(
        err.message().contains("항목 9개가 파일 끝을 넘어갑니다"),
        "{err}"
    );
    // IFD 위치만 있고 항목 수조차 없다.
    assert!(parse(&full[..ifd + 1]).is_err());

    // 항목은 다 있고 "다음 IFD 위치"만 잘렸다.
    let cut = &full[..full.len() - 2];
    let file = parse(cut).unwrap();
    assert_eq!(file.pages[0].entries.len(), 9);
    assert!(
        has_warning(&file, "다음 IFD 위치를 읽을 수 없습니다"),
        "{:?}",
        file.warnings
    );
    assert_eq!(decode_page(cut, &file, 0).unwrap().data, vec![9; 16]);
}

#[test]
fn empty_ifd_is_readable_with_warnings() {
    let mut b = TiffBuilder::classic();
    b.ifd(&[]);
    let file = parse(&b.finish()).unwrap();
    assert_eq!(file.pages.len(), 1);
    assert!(file.pages[0].entries.is_empty());
    assert!(has_warning(&file, "항목이 하나도 없는 IFD"));
    assert!(has_warning(&file, "폭과 높이"));
    assert_eq!(file.main_page_index(), 0);
    assert_eq!(
        file.structure_line(),
        "TIFF(II) 1쪽 · 크기 미기록 · 비트 수 미기록 · 색 구성 미기록 · 압축 없음 · 화소 위치 미기록"
    );
    let err = decode_page(&[], &file, 0).unwrap_err();
    assert!(matches!(err, TiffError::InvalidInput(_)), "{err:?}");
}

#[test]
fn overlapping_ifds_are_stopped_by_the_entry_budget() {
    // IFD A(항목 4000개) 안에 IFD B(항목 3990개)가 겹쳐 있다. 둘을 다 읽으면 파일 길이의 두 배를 읽게 된다.
    let mut bytes = b"II\x2a\0\x08\0\0\0".to_vec();
    bytes.extend(4000_u16.to_le_bytes());
    bytes.resize(8 + 2 + 4000 * 12, 0);
    bytes[22..24].copy_from_slice(&3990_u16.to_le_bytes()); // A의 둘째 항목 자리 = B의 항목 수
    bytes.extend(22_u32.to_le_bytes()); // A의 다음 IFD = B
    let file = parse(&bytes).unwrap();
    assert_eq!(file.pages.len(), 1);
    assert_eq!(file.pages[0].entries.len(), 4000);
    assert!(
        file.warnings
            .iter()
            .any(|w| w.contains("2번째 IFD") && w.contains("겹쳐")),
        "{:?}",
        &file.warnings[file.warnings.len().saturating_sub(3)..]
    );
}

// ---------------------------------------------------------------------------
// 자식 IFD
// ---------------------------------------------------------------------------

#[test]
fn sub_ifds_and_exif_become_children() {
    for (little, big) in [(true, false), (false, false), (true, true), (false, true)] {
        let mut b = TiffBuilder::new(little, big);
        let sub1 = b.child_ifd(&[b.long(256, &[8]), b.long(257, &[6])]);
        let sub2 = b.child_ifd(&[b.long(256, &[4]), b.long(257, &[3])]);
        let exif = b.child_ifd(&[b.ascii(36867, "2026:11:27 10:15:30")]);
        let subs = if big {
            b.raw(330, 18, 2, b.u64s(&[sub1, sub2]))
        } else {
            b.raw(330, 13, 2, b.u32s(&[sub1 as u32, sub2 as u32]))
        };
        let exif_pointer = if big {
            b.long8(34665, &[exif])
        } else {
            b.long(34665, &[exif as u32])
        };
        b.ifd(&[b.long(256, &[16]), b.long(257, &[12]), subs, exif_pointer]);
        let file = parse(&b.finish()).unwrap();
        let at = format!("little={little} big={big}");
        assert!(file.warnings.is_empty(), "{at}: {:?}", file.warnings);
        assert_eq!(file.pages.len(), 1, "{at}");
        let page = &file.pages[0];
        let kinds: Vec<IfdKind> = page.children.iter().map(|c| c.kind).collect();
        assert_eq!(
            kinds,
            [IfdKind::SubIfd, IfdKind::SubIfd, IfdKind::Exif],
            "{at}"
        );
        let labels: Vec<&str> = page.children.iter().map(|c| c.label.as_str()).collect();
        assert_eq!(
            labels,
            ["1쪽의 SubIFD 1", "1쪽의 SubIFD 2", "1쪽의 EXIF IFD"],
            "{at}"
        );
        assert_eq!(
            (page.children[0].width, page.children[0].height),
            (Some(8), Some(6)),
            "{at}"
        );
        assert_eq!(
            (page.children[1].width, page.children[1].height),
            (Some(4), Some(3)),
            "{at}"
        );
        assert_eq!(page.children[0].offset, sub1, "{at}");
        assert_eq!(
            page.children[2].entries[0].text().unwrap().text,
            "2026:11:27 10:15:30",
            "{at}"
        );
        assert!(page.children.iter().all(|c| c.index == 0), "{at}");
        assert_eq!(page.kind, IfdKind::Main);
        assert_eq!(file.all_ifds().len(), 4, "{at}");
        assert_eq!(file.main_page_index(), 0, "{at}");
    }
}

#[test]
fn child_ifd_cycles_depth_and_fanout_are_bounded() {
    // 자식이 자기 자신을 가리킨다.
    let mut b = TiffBuilder::classic();
    let own = b.position() + b.position() % 2;
    let child = b.child_ifd(&[b.at_offset(330, 13, 1, own)]);
    assert_eq!(child, own);
    b.ifd(&[
        b.long(256, &[4]),
        b.long(257, &[4]),
        b.long(330, &[child as u32]),
    ]);
    let file = parse(&b.finish()).unwrap();
    assert_eq!(file.all_ifds().len(), 2);
    assert!(
        has_warning(&file, "이미 읽은 IFD입니다(순환 또는 중복)"),
        "{:?}",
        file.warnings
    );

    // 주 IFD의 SubIFD가 주 IFD 자신을 가리킨다.
    let mut b = TiffBuilder::classic();
    let own = b.position() + b.position() % 2;
    let main = b.ifd(&[
        b.long(256, &[4]),
        b.long(257, &[4]),
        b.at_offset(330, 4, 1, own),
    ]);
    assert_eq!(main, own);
    let file = parse(&b.finish()).unwrap();
    assert_eq!(file.all_ifds().len(), 1);
    assert!(has_warning(&file, "이미 읽은 IFD"), "{:?}", file.warnings);

    // 깊이: 주 → c1 → c2 → c3 까지만 읽고 c4부터는 읽지 않는다.
    let mut b = TiffBuilder::classic();
    let c5 = b.child_ifd(&[b.long(256, &[1])]);
    let c4 = b.child_ifd(&[b.long(330, &[c5 as u32])]);
    let c3 = b.child_ifd(&[b.long(330, &[c4 as u32])]);
    let c2 = b.child_ifd(&[b.long(330, &[c3 as u32])]);
    let c1 = b.child_ifd(&[b.long(330, &[c2 as u32])]);
    b.ifd(&[
        b.long(256, &[4]),
        b.long(257, &[4]),
        b.long(330, &[c1 as u32]),
    ]);
    let file = parse(&b.finish()).unwrap();
    assert_eq!(file.all_ifds().len(), 4, "{:?}", file.warnings);
    assert!(
        has_warning(&file, "자식 IFD 깊이 한도 3단계"),
        "{:?}",
        file.warnings
    );
    assert_eq!(file.pages[0].children[0].children[0].children[0].offset, c3);

    // 자식이 40개: 앞의 32개만 읽는다.
    let mut b = TiffBuilder::classic();
    let offsets: Vec<u32> = (0..40)
        .map(|i| b.child_ifd(&[b.long(256, &[i + 1])]) as u32)
        .collect();
    b.ifd(&[b.long(256, &[4]), b.long(257, &[4]), b.long(330, &offsets)]);
    let file = parse(&b.finish()).unwrap();
    assert_eq!(file.pages[0].children.len(), 32);
    assert_eq!(file.pages[0].children[31].width, Some(32));
    assert!(
        has_warning(&file, "SubIFD가 40개라 앞의 32개만"),
        "{:?}",
        file.warnings
    );

    // 자식 위치가 파일 밖이거나 0이다.
    let mut b = TiffBuilder::classic();
    b.ifd(&[
        b.long(256, &[4]),
        b.long(257, &[4]),
        b.long(330, &[0, 0x7FFF_FFF0]),
        b.long(34665, &[0]),
    ]);
    let file = parse(&b.finish()).unwrap();
    assert!(file.pages[0].children.is_empty());
    assert!(
        has_warning(&file, "1쪽의 SubIFD 2을(를) 읽을 수 없습니다"),
        "{:?}",
        file.warnings
    );
    assert_eq!(
        file.warnings.len(),
        1,
        "위치 0은 '없음'이라 경고하지 않는다: {:?}",
        file.warnings
    );
}

// ---------------------------------------------------------------------------
// 쪽 모델과 주 영상
// ---------------------------------------------------------------------------

#[test]
fn main_page_is_the_first_page_that_is_not_a_thumbnail() {
    // 영상이 없는 쪽(설명만) → 축소판(NewSubfileType 비트 0) → 축소판(SubfileType=2) → 본 영상.
    let mut b = TiffBuilder::classic();
    b.ifd(&[b.ascii(270, "설명만 있는 쪽")]);
    b.ifd(&[b.long(254, &[1]), b.long(256, &[40]), b.long(257, &[30])]);
    b.ifd(&[b.short(255, &[2]), b.long(256, &[50]), b.long(257, &[30])]);
    b.ifd(&[b.long(254, &[0]), b.long(256, &[20]), b.long(257, &[10])]);
    b.ifd(&[b.long(256, &[900]), b.long(257, &[800])]);
    let file = parse(&b.finish()).unwrap();
    let flags: Vec<bool> = file.pages.iter().map(|p| p.is_thumbnail).collect();
    assert_eq!(flags, [false, true, true, false, false]);
    assert_eq!(
        file.main_page_index(),
        3,
        "축소판이 아닌 첫 영상 쪽(뒤에 더 큰 쪽이 있어도)"
    );
    assert_eq!(file.main().unwrap().width, Some(20));
    assert!(file.warnings.is_empty(), "{:?}", file.warnings);
    assert!(
        file.structure_line()
            .starts_with("TIFF(II) 5쪽(주 영상 4쪽째) · 20x10")
    );

    // 전부 축소판이면 화소 수가 가장 큰 쪽(같으면 앞쪽).
    let mut b = TiffBuilder::classic();
    for (w, h) in [(10, 10), (30, 20), (20, 30), (5, 5)] {
        b.ifd(&[b.long(254, &[1]), b.long(256, &[w]), b.long(257, &[h])]);
    }
    let file = parse(&b.finish()).unwrap();
    assert_eq!(file.main_page_index(), 1);
    assert!(
        has_warning(&file, "모든 쪽이 축소판"),
        "{:?}",
        file.warnings
    );

    // 영상이 있는 쪽이 하나도 없다.
    let mut b = TiffBuilder::classic();
    b.ifd(&[b.ascii(270, "a")]);
    b.ifd(&[b.long(256, &[4])]);
    let file = parse(&b.finish()).unwrap();
    assert_eq!(file.main_page_index(), 0);
    assert!(has_warning(
        &file,
        "폭과 높이(ImageWidth, ImageLength)가 적힌 쪽이 없습니다"
    ));
}

#[test]
fn page_model_fields_and_defaults() {
    // 태그가 거의 없는 쪽: TIFF 기본값.
    let mut b = TiffBuilder::classic();
    b.ifd(&[b.long(256, &[4]), b.long(257, &[4])]);
    let file = parse(&b.finish()).unwrap();
    let page = &file.pages[0];
    assert!(
        page.bits_per_sample.is_empty()
            && page.sample_format.is_empty()
            && page.extra_samples.is_empty()
    );
    assert_eq!(
        (
            page.samples_per_pixel,
            page.compression,
            page.planar_config,
            page.predictor
        ),
        (1, 1, 1, 1)
    );
    assert_eq!((page.fill_order, page.orientation), (1, 1));
    assert_eq!(
        (page.photometric, page.rows_per_strip, page.resolution_unit),
        (None, None, None)
    );
    assert_eq!(page.layout, ChunkLayout::None);
    assert_eq!((page.has_color_map, page.color_map_is_gray), (false, None));
    assert_eq!(page.pixel_count(), Some(16));
    assert_eq!(page.photometric_name(), "색 구성 미기록");

    // 태그를 다 적은 쪽.
    let mut b = TiffBuilder::new(false, false);
    b.ifd(&[
        b.long(254, &[2]),
        b.short(256, &[640]),
        b.short(257, &[480]),
        b.short(258, &[16, 16, 16, 16]),
        b.short(259, &[5]),
        b.short(262, &[2]),
        b.short(266, &[2]),
        b.short(274, &[6]),
        b.short(277, &[4]),
        b.short(278, &[64]),
        b.raw(282, 5, 1, b.u32s(&[300, 1])),
        b.raw(283, 5, 1, b.u32s(&[72, 0])),
        b.short(284, &[2]),
        b.short(296, &[3]),
        b.short(317, &[2]),
        b.short(322, &[128]),
        b.short(323, &[96]),
        b.long(324, &[8; 80]),
        b.short(338, &[2]),
        b.short(339, &[1, 1, 1, 1]),
    ]);
    let file = parse(&b.finish()).unwrap();
    let page = &file.pages[0];
    assert_eq!((page.width, page.height), (Some(640), Some(480)));
    assert_eq!(page.bits_per_sample, [16, 16, 16, 16]);
    assert_eq!((page.compression, page.photometric), (5, Some(2)));
    assert_eq!(
        (page.fill_order, page.orientation, page.samples_per_pixel),
        (2, 6, 4)
    );
    assert_eq!(page.rows_per_strip, Some(64));
    assert_eq!(page.x_resolution, Some(300.0));
    assert_eq!(page.y_resolution, None, "분모가 0인 RATIONAL은 값이 없다");
    assert_eq!(
        (page.planar_config, page.resolution_unit, page.predictor),
        (2, Some(3), 2)
    );
    assert_eq!(
        page.layout,
        ChunkLayout::Tiles {
            tile_width: 128,
            tile_length: 96,
            count: 80
        }
    );
    assert_eq!(
        (page.extra_samples.as_slice(), page.sample_format.as_slice()),
        (&[2][..], &[1, 1, 1, 1][..])
    );
    assert_eq!((page.new_subfile_type, page.is_thumbnail), (Some(2), false));
    assert_eq!(
        page.summary(),
        "640x480 · 16비트x4 · RGB · LZW · 타일 80개(128x96)"
    );
    assert_eq!(
        file.structure_line(),
        format!("TIFF(MM) 1쪽 · {}", page.summary())
    );

    // 팔레트: ColorMap이 회색인지 색인지.
    for (gray, name) in [(true, "팔레트(회색)"), (false, "팔레트(색)")] {
        let mut map: Vec<u16> = (0..768).map(|i| ((i % 256) * 257) as u16).collect();
        if !gray {
            map[300] = 1;
        }
        let mut b = TiffBuilder::classic();
        b.ifd(&[
            b.long(256, &[4]),
            b.long(257, &[4]),
            b.short(258, &[8]),
            b.short(262, &[3]),
            b.short(320, &map),
        ]);
        let file = parse(&b.finish()).unwrap();
        assert_eq!(file.pages[0].color_map_is_gray, Some(gray));
        assert!(file.pages[0].has_color_map);
        assert!(
            file.pages[0].summary().contains(name),
            "{}",
            file.pages[0].summary()
        );
    }
}

#[test]
fn duplicate_tags_use_the_first_value_and_warn() {
    let mut b = TiffBuilder::classic();
    b.ifd(&[b.long(256, &[5]), b.long(256, &[9]), b.long(257, &[4])]);
    let file = parse(&b.finish()).unwrap();
    assert_eq!(file.pages[0].width, Some(5));
    assert_eq!(file.pages[0].entries.len(), 3, "항목은 모두 기록한다");
    assert!(
        has_warning(&file, "태그 256(ImageWidth)이(가) 두 번 이상"),
        "{:?}",
        file.warnings
    );
}
