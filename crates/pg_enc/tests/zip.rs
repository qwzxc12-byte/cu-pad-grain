//! ZIP 쓰기 시험: 테스트 안의 작은 읽기 코드(`common::read_zip`)로 끝 기록·중앙 디렉터리·지역 머리를 되읽고,
//! Deflate 항목은 `pg_codec`의 inflate와 기준 inflate로 풀어 넣은 내용과 견준다.
//!
//! python의 zipfile·openpyxl로 여는 확인은 `tools/check_enc.py`가 따로 한다.

mod common;

use common::synth::{self, Rng};
use common::{ZipEntry, inflate_ref, read_zip};
use pg_codec::checksum::crc32;
use pg_codec::inflate::inflate_raw;
use pg_enc::EncError;
use pg_enc::deflate::Level;
use pg_enc::zip::{ZipMethod, ZipWriter};

/// 1980-01-01의 DOS 날짜 값.
const DOS_DATE_1980_01_01: u16 = (1 << 5) | 1;

/// 항목의 내용을 풀어 돌려준다. 방식 0은 그대로, 방식 8은 두 가지 inflate로 풀어 서로 같은지도 본다.
fn entry_content(entry: &ZipEntry) -> Vec<u8> {
    match entry.method {
        0 => {
            assert_eq!(
                entry.compressed_size, entry.size,
                "{}: Stored 항목의 두 크기는 같다",
                entry.name
            );
            entry.stored_bytes.clone()
        }
        8 => {
            let size = entry.size as usize;
            let out = inflate_raw(&entry.stored_bytes, size + 1)
                .unwrap_or_else(|e| panic!("{}: pg_codec inflate 실패: {e}", entry.name));
            let (reference, stats) = inflate_ref(&entry.stored_bytes)
                .unwrap_or_else(|e| panic!("{}: 기준 inflate 실패: {e}", entry.name));
            assert_eq!(
                stats.consumed,
                entry.stored_bytes.len(),
                "{}: deflate 스트림 뒤에 남는 바이트가 없어야 한다",
                entry.name
            );
            assert!(
                out == reference,
                "{}: 두 inflate의 결과가 다르다",
                entry.name
            );
            out
        }
        other => panic!("{}: 쓰지 않는 방식 {other}", entry.name),
    }
}

/// 모든 항목이 공통으로 지켜야 하는 칸들을 확인한다.
fn check_common_fields(entry: &ZipEntry, data: &[u8]) {
    let name = &entry.name;
    assert_eq!(entry.version_needed, 20, "{name}: 풀 때 필요한 버전 2.0");
    assert_eq!(
        entry.version_made_by, 20,
        "{name}: 만든 버전 2.0, 속성 체계 MS-DOS"
    );
    assert_eq!(entry.flags, 0x0800, "{name}: 비트 표시는 UTF-8(비트 11)뿐");
    assert_eq!(entry.time, 0, "{name}: 00:00:00");
    assert_eq!(entry.date, DOS_DATE_1980_01_01, "{name}: 1980-01-01");
    assert_eq!(entry.size as usize, data.len(), "{name}: 원래 크기");
    assert_eq!(entry.crc, crc32(data), "{name}: CRC-32");
    assert_eq!(
        entry.compressed_size as usize,
        entry.stored_bytes.len(),
        "{name}: 압축 크기"
    );
    let expected_attributes = if name.ends_with('/') { 0x10 } else { 0 };
    assert_eq!(
        entry.external_attributes, expected_attributes,
        "{name}: 외부 속성"
    );
    assert!(
        entry_content(entry) == data,
        "{name}: 내용이 넣은 것과 다르다"
    );
}

/// 여러 성질의 항목들: (이름, 내용, 넣을 방식, 실제로 담길 방식 번호).
fn sample_entries() -> Vec<(String, Vec<u8>, ZipMethod, u16)> {
    let text = synth::report_text(200_000, 9);
    let xml = synth::sheet_xml(50_000, 9);
    let random = Rng::new(3).bytes(70_000);
    vec![
        (
            "[Content_Types].xml".into(),
            b"<Types xmlns=\"http://schemas.openxmlformats.org/package/2006/content-types\"><Default Extension=\"xml\" ContentType=\"application/xml\"/><Default Extension=\"rels\" ContentType=\"application/vnd.openxmlformats-package.relationships+xml\"/></Types>".to_vec(),
            ZipMethod::Deflate,
            8,
        ),
        (
            "그대로/한글 이름.txt".into(),
            "가나다라마바사\n".repeat(50).into_bytes(),
            ZipMethod::Stored,
            0,
        ),
        ("압축/보고서 글.txt".into(), text, ZipMethod::Deflate, 8),
        // 줄지 않는 내용은 Deflate로 넣어도 Stored로 담긴다.
        ("압축/난수.bin".into(), random.clone(), ZipMethod::Deflate, 0),
        ("그대로/난수.bin".into(), random, ZipMethod::Stored, 0),
        ("빈 파일".into(), Vec::new(), ZipMethod::Deflate, 0),
        ("빈 파일 2".into(), Vec::new(), ZipMethod::Stored, 0),
        ("폴더/".into(), Vec::new(), ZipMethod::Stored, 0),
        ("a/b/c/d/깊은 경로.xml".into(), xml, ZipMethod::Deflate, 8),
        (
            "with space & symbols (1).bin".into(),
            (0..=255u8).cycle().take(1024).collect(),
            ZipMethod::Stored,
            0,
        ),
        ("한 바이트".into(), vec![0x42], ZipMethod::Deflate, 0),
        ("0 천 개".into(), vec![0u8; 1000], ZipMethod::Deflate, 8),
        ("😀 이모지와 日本語.txt".into(), b"utf-8".to_vec(), ZipMethod::Stored, 0),
    ]
}

fn build(entries: &[(String, Vec<u8>, ZipMethod, u16)]) -> Vec<u8> {
    let mut zip = ZipWriter::new();
    assert!(zip.is_empty());
    for (i, (name, data, method, _)) in entries.iter().enumerate() {
        zip.add(name, data, *method)
            .unwrap_or_else(|e| panic!("{name}: {e}"));
        assert_eq!(zip.len(), i + 1);
    }
    zip.finish().expect("마무리")
}

#[test]
fn archive_roundtrips_through_the_reference_reader() {
    let entries = sample_entries();
    let bytes = build(&entries);
    let read = read_zip(&bytes).unwrap_or_else(|e| panic!("되읽기 실패: {e}"));
    assert_eq!(read.len(), entries.len());
    for (entry, (name, data, _, method)) in read.iter().zip(&entries) {
        assert_eq!(&entry.name, name, "이름과 순서가 넣은 그대로여야 한다");
        assert_eq!(entry.method, *method, "{name}: 담긴 방식");
        check_common_fields(entry, data);
    }
    // 첫 항목은 파일 맨 앞에서 시작한다(xlsx는 [Content_Types].xml이 맨 앞이어야 한다).
    assert_eq!(read[0].offset, 0);
    assert_eq!(bytes[..4], *b"PK\x03\x04");
    let first_name = "[Content_Types].xml".as_bytes();
    assert_eq!(&bytes[30..30 + first_name.len()], first_name);
    // 압축된 항목은 실제로 줄었다.
    for entry in read.iter().filter(|e| e.method == 8) {
        assert!(
            entry.compressed_size < entry.size,
            "{}: {} → {}",
            entry.name,
            entry.size,
            entry.compressed_size
        );
    }
    let text = read
        .iter()
        .find(|e| e.name == "압축/보고서 글.txt")
        .expect("글 항목");
    assert!(
        text.compressed_size < text.size / 5,
        "보고서 글은 1/5 아래로 준다({} → {})",
        text.size,
        text.compressed_size
    );
}

#[test]
fn names_are_written_as_utf8_bytes_with_the_utf8_flag() {
    let name = "한글 폴더/보고서 (최종).xlsx";
    let mut zip = ZipWriter::new();
    zip.add(name, b"x", ZipMethod::Stored).expect("넣기");
    let bytes = zip.finish().expect("마무리");
    // 지역 머리: 비트 표시(6~7번째 바이트)의 비트 11, 이름 길이(26~27번째), 이름은 30번째부터.
    assert_eq!(u16::from_le_bytes([bytes[6], bytes[7]]), 0x0800);
    assert_eq!(
        usize::from(u16::from_le_bytes([bytes[26], bytes[27]])),
        name.len()
    );
    assert_eq!(&bytes[30..30 + name.len()], name.as_bytes());
    let read = read_zip(&bytes).expect("되읽기");
    assert_eq!(read[0].name, name);
    assert_eq!(read[0].flags & 0x0800, 0x0800);
}

#[test]
fn empty_archive_is_a_valid_zip() {
    let bytes = ZipWriter::new().finish().expect("빈 ZIP");
    assert_eq!(bytes.len(), 22);
    assert_eq!(bytes[..4], *b"PK\x05\x06");
    assert!(read_zip(&bytes).expect("되읽기").is_empty());
    assert!(ZipWriter::default().is_empty());
}

#[test]
fn output_is_deterministic_and_does_not_use_the_current_time() {
    let entries = sample_entries();
    let first = build(&entries);
    let second = build(&entries);
    assert!(first == second, "같은 내용이면 같은 바이트여야 한다");
    let from_threads: Vec<Vec<u8>> = std::thread::scope(|scope| {
        let handles: Vec<_> = (0..3).map(|_| scope.spawn(|| build(&entries))).collect();
        handles
            .into_iter()
            .map(|h| h.join().expect("스레드"))
            .collect()
    });
    for bytes in from_threads {
        assert!(bytes == first, "스레드에서 만들어도 같은 바이트여야 한다");
    }
    // 시각 칸은 모두 고정값(1980-01-01 00:00:00)이다.
    for entry in read_zip(&first).expect("되읽기") {
        assert_eq!((entry.date, entry.time), (DOS_DATE_1980_01_01, 0));
    }
}

#[test]
fn bad_names_are_errors_and_leave_the_archive_unchanged() {
    let mut clean = ZipWriter::new();
    clean.add("ok.txt", b"1", ZipMethod::Stored).expect("넣기");
    clean.add("dir/", b"", ZipMethod::Stored).expect("폴더");
    let expected = clean.finish().expect("마무리");

    let mut zip = ZipWriter::new();
    zip.add("ok.txt", b"1", ZipMethod::Stored).expect("넣기");
    let too_long = "가".repeat(21_846); // 65538바이트
    let bad: [(&str, &[u8], &str); 8] = [
        ("", b"x", "비어"),
        ("a\\b.txt", b"x", "역슬래시"),
        ("폴더\\파일.txt", b"x", "역슬래시"),
        ("/abs.txt", b"x", "시작"),
        ("nul\0.txt", b"x", "NUL"),
        ("ok.txt", b"other", "같은 이름"),
        (&too_long, b"", "너무 깁니다"),
        ("dir2/", b"content", "폴더"),
    ];
    for (name, data, hint) in bad {
        for method in [ZipMethod::Stored, ZipMethod::Deflate] {
            let shown: String = name.chars().take(12).collect();
            let err = zip.add(name, data, method).unwrap_err();
            assert!(matches!(err, EncError::BadName(_)), "{shown:?}: {err:?}");
            assert!(
                err.to_string().contains(hint),
                "{shown:?}: 문구에 '{hint}'가 있어야 한다"
            );
            assert_eq!(zip.len(), 1, "오류가 난 항목은 들어가지 않는다");
        }
    }
    // 이름 길이의 한도(65535바이트)는 된다. 대소문자만 다른 이름은 다른 항목이다.
    zip.add("dir/", b"", ZipMethod::Stored).expect("폴더");
    assert!(zip.finish().expect("마무리") == expected);

    let mut zip = ZipWriter::new();
    let longest = "n".repeat(65_535);
    zip.add(&longest, b"", ZipMethod::Stored)
        .expect("65535바이트 이름");
    zip.add("OK.txt", b"", ZipMethod::Stored).expect("대문자");
    zip.add("ok.txt", b"", ZipMethod::Stored).expect("소문자");
    let read = read_zip(&zip.finish().expect("마무리")).expect("되읽기");
    assert_eq!(read.len(), 3);
    assert_eq!(read[0].name.len(), 65_535);
}

#[test]
fn entry_count_limit_is_65535_without_zip64() {
    let mut zip = ZipWriter::new();
    for i in 0..65_535u32 {
        // 내용을 조금 넣어 위치 칸이 실제로 늘어나게 한다.
        let method = if i % 2 == 0 {
            ZipMethod::Stored
        } else {
            ZipMethod::Deflate
        };
        zip.add(&format!("e/{i:05}"), &i.to_le_bytes(), method)
            .unwrap_or_else(|e| panic!("{i}번째: {e}"));
    }
    assert_eq!(zip.len(), 65_535);
    let err = zip.add("one-too-many", b"", ZipMethod::Stored).unwrap_err();
    assert!(matches!(err, EncError::TooLarge(_)), "{err:?}");
    let message = err.to_string();
    assert!(
        message.contains("65535") && message.contains("ZIP64"),
        "{message}"
    );
    // 거절된 뒤에도 그때까지의 항목으로 올바른 파일이 나온다.
    assert_eq!(zip.len(), 65_535);
    let bytes = zip.finish().expect("마무리");
    let read = read_zip(&bytes).expect("되읽기");
    assert_eq!(read.len(), 65_535);
    for (i, entry) in read.iter().enumerate() {
        assert_eq!(entry.name, format!("e/{i:05}"));
        assert_eq!(entry.stored_bytes, (i as u32).to_le_bytes());
        assert_eq!(entry.crc, crc32(&(i as u32).to_le_bytes()));
    }
    // 끝 기록의 항목 수 칸(16비트)이 꽉 찬 값이다.
    let end = bytes.len() - 22;
    assert_eq!(
        u16::from_le_bytes([bytes[end + 10], bytes[end + 11]]),
        65_535
    );
}

#[test]
fn level_and_modified_time_apply_to_later_entries() {
    let text = synth::report_text(60_000, 21);
    let mut zip = ZipWriter::new();
    zip.add("default.txt", &text, ZipMethod::Deflate)
        .expect("기본");
    zip.set_level(Level::Fast);
    zip.add("fast.txt", &text, ZipMethod::Deflate)
        .expect("빠르게");
    zip.set_level(Level::Best);
    zip.add("best.txt", &text, ZipMethod::Deflate)
        .expect("가장 작게");
    zip.set_level(Level::Store);
    zip.add("store.txt", &text, ZipMethod::Deflate)
        .expect("압축 없이");
    zip.set_level(Level::Default);
    zip.set_modified(2026, 11, 27, 13, 45, 59)
        .expect("올바른 시각");
    zip.add("later.txt", &text, ZipMethod::Deflate)
        .expect("시각을 바꾼 뒤");
    // 잘못된 시각은 오류이고 앞서 정한 시각이 남는다.
    assert!(matches!(
        zip.set_modified(2026, 2, 30, 0, 0, 0),
        Err(EncError::BadParam(_))
    ));
    assert!(matches!(
        zip.set_modified(1979, 12, 31, 23, 59, 59),
        Err(EncError::BadParam(_))
    ));
    zip.add("later2.txt", b"", ZipMethod::Stored).expect("넣기");
    let read = read_zip(&zip.finish().expect("마무리")).expect("되읽기");
    let by_name = |name: &str| read.iter().find(|e| e.name == name).expect("항목");

    for name in [
        "default.txt",
        "fast.txt",
        "best.txt",
        "store.txt",
        "later.txt",
    ] {
        assert!(entry_content(by_name(name)) == text, "{name}: 내용");
    }
    assert_eq!(by_name("store.txt").method, 0);
    assert_eq!(by_name("store.txt").compressed_size as usize, text.len());
    for name in ["default.txt", "fast.txt", "best.txt"] {
        assert_eq!(by_name(name).method, 8, "{name}");
    }
    assert!(by_name("best.txt").compressed_size <= by_name("default.txt").compressed_size);
    assert!(by_name("default.txt").compressed_size <= by_name("fast.txt").compressed_size);
    assert_eq!(
        by_name("later.txt").compressed_size,
        by_name("default.txt").compressed_size,
        "수준을 되돌리면 같은 결과가 나온다"
    );

    // 시각: 앞의 항목은 1980-01-01 00:00:00, 뒤의 항목은 2026-11-27 13:45:58(2초 단위로 내림).
    assert_eq!(
        (by_name("default.txt").date, by_name("default.txt").time),
        (DOS_DATE_1980_01_01, 0)
    );
    let date = ((2026 - 1980) << 9) | (11 << 5) | 27;
    let time = (13 << 11) | (45 << 5) | (59 / 2);
    for name in ["later.txt", "later2.txt"] {
        assert_eq!(
            (by_name(name).date, by_name(name).time),
            (date, time),
            "{name}"
        );
    }
}

#[test]
fn xlsx_like_package_keeps_the_order_it_was_given() {
    // xlsx 꾸러미의 뼈대. 실제로 Excel 형식으로 읽히는지는 tools/check_enc.py가 openpyxl로 확인한다.
    let parts: [(&str, &str); 5] = [
        (
            "[Content_Types].xml",
            "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\n<Types xmlns=\"http://schemas.openxmlformats.org/package/2006/content-types\"><Default Extension=\"rels\" ContentType=\"application/vnd.openxmlformats-package.relationships+xml\"/><Default Extension=\"xml\" ContentType=\"application/xml\"/></Types>",
        ),
        (
            "_rels/.rels",
            "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\n<Relationships xmlns=\"http://schemas.openxmlformats.org/package/2006/relationships\"><Relationship Id=\"rId1\" Type=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument\" Target=\"xl/workbook.xml\"/></Relationships>",
        ),
        (
            "xl/workbook.xml",
            "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\n<workbook xmlns=\"http://schemas.openxmlformats.org/spreadsheetml/2006/main\"><sheets><sheet name=\"조건 요약\" sheetId=\"1\"/></sheets></workbook>",
        ),
        (
            "xl/_rels/workbook.xml.rels",
            "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\n<Relationships xmlns=\"http://schemas.openxmlformats.org/package/2006/relationships\"/>",
        ),
        (
            "xl/worksheets/sheet1.xml",
            "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\n<worksheet xmlns=\"http://schemas.openxmlformats.org/spreadsheetml/2006/main\"><sheetData><row r=\"1\"><c r=\"A1\" t=\"inlineStr\"><is><t>조건</t></is></c><c r=\"B1\"><v>123.456</v></c></row></sheetData></worksheet>",
        ),
    ];
    let mut zip = ZipWriter::new();
    for (name, body) in parts {
        zip.add(name, body.as_bytes(), ZipMethod::Deflate)
            .expect("넣기");
    }
    let bytes = zip.finish().expect("마무리");
    let read = read_zip(&bytes).expect("되읽기");
    assert_eq!(
        read.iter().map(|e| e.name.as_str()).collect::<Vec<_>>(),
        parts.iter().map(|p| p.0).collect::<Vec<_>>()
    );
    assert_eq!(read[0].offset, 0);
    for (entry, (_, body)) in read.iter().zip(parts) {
        check_common_fields(entry, body.as_bytes());
    }
}

#[test]
fn large_entries_roundtrip() {
    let entries: Vec<(String, Vec<u8>, ZipMethod, u16)> = vec![
        (
            "큰 글.txt".into(),
            synth::report_text(1_500_000, 33),
            ZipMethod::Deflate,
            8,
        ),
        (
            "큰 난수.bin".into(),
            Rng::new(34).bytes(1 << 20),
            ZipMethod::Deflate,
            0,
        ),
        (
            "사진.raw".into(),
            synth::photo(512, 384, 35),
            ZipMethod::Deflate,
            8,
        ),
        (
            "마스크.raw".into(),
            synth::boundary_mask(512, 384, 96, 36),
            ZipMethod::Deflate,
            8,
        ),
    ];
    let bytes = build(&entries);
    let read = read_zip(&bytes).expect("되읽기");
    assert_eq!(read.len(), entries.len());
    let mut expected_offset = 0u64;
    for (entry, (name, data, _, method)) in read.iter().zip(&entries) {
        assert_eq!(entry.method, *method, "{name}");
        assert_eq!(u64::from(entry.offset), expected_offset, "{name}: 위치");
        check_common_fields(entry, data);
        expected_offset += 30 + name.len() as u64 + u64::from(entry.compressed_size);
    }
    // 전체 크기: 항목들 + 중앙 디렉터리(항목마다 46 + 이름) + 끝 기록 22.
    let central: u64 = entries.iter().map(|e| 46 + e.0.len() as u64).sum();
    assert_eq!(bytes.len() as u64, expected_offset + central + 22);
}
