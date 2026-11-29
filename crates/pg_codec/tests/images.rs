//! PNG·JPEG 디코더를 고정 파일(tools/gen_image_fixtures.py가 만든 합성 그림)과 대조한다.
//!
//! 기준
//! - PNG: 원래 배열을 같은 규칙으로 회색으로 바꾼 값과 화소마다 같아야 한다(차이 0).
//! - JPEG: Pillow 12(libjpeg-turbo 3.1)로 디코드한 값과 비교해 최대 차이 2 DN 이하, 평균 절대 차이 0.25 DN 이하.
//!   역DCT·색 늘리기·YCbCr 변환을 libjpeg-turbo의 기본 설정과 같은 정수 계산으로 하므로 실제로는 0이 나온다
//!   (`jpeg_matches_pillow`가 최댓값을 출력한다). 허용치는 libjpeg와 계산이 달라질 때를 대비한 것이다.
//! - 잘린 파일·바이트를 바꾼 파일·거대한 머리는 panic 없이 오류(또는 읽힘)여야 한다.

use std::path::PathBuf;

use pg_codec::decoded::{GrayImage, ImageError, ImageLimits};
use pg_codec::{jpeg, png};

const JPEG_MAX_DIFF: u16 = 2;
const JPEG_MEAN_DIFF: f64 = 0.25;

struct Case {
    file: String,
    width: usize,
    height: usize,
    bits: u8,
    bytes: Vec<u8>,
    expected: Vec<u16>,
}

fn dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/img")
}

fn cases() -> Vec<Case> {
    let list = std::fs::read_to_string(dir().join("cases.txt")).expect("cases.txt");
    let mut out = Vec::new();
    for line in list.lines() {
        if line.starts_with('#') || line.trim().is_empty() {
            continue;
        }
        let f: Vec<&str> = line.split_whitespace().collect();
        let stem = f[0].rsplit_once('.').unwrap().0;
        let raw = std::fs::read(dir().join(format!("{stem}.gray"))).unwrap();
        out.push(Case {
            file: f[0].to_string(),
            width: f[1].parse().unwrap(),
            height: f[2].parse().unwrap(),
            bits: f[3].parse().unwrap(),
            bytes: std::fs::read(dir().join(f[0])).unwrap(),
            expected: raw
                .as_chunks::<2>()
                .0
                .iter()
                .map(|&c| u16::from_le_bytes(c))
                .collect(),
        });
    }
    assert!(out.len() >= 30, "고정 파일이 모자랍니다");
    out
}

fn decode(c: &Case) -> Result<GrayImage, ImageError> {
    if c.file.ends_with(".png") {
        png::decode(&c.bytes, &ImageLimits::default())
    } else {
        jpeg::decode(&c.bytes, &ImageLimits::default())
    }
}

#[test]
fn png_matches_source_exactly() {
    let mut n = 0;
    for c in cases().iter().filter(|c| c.file.ends_with(".png")) {
        let img = decode(c).unwrap_or_else(|e| panic!("{}: {e}", c.file));
        assert_eq!(
            (img.width, img.height, img.bits),
            (c.width, c.height, c.bits),
            "{}",
            c.file
        );
        assert_eq!(img.data, c.expected, "{}", c.file);
        let info = png::read_info(&c.bytes).unwrap();
        assert_eq!(
            (info.width as usize, info.height as usize),
            (c.width, c.height)
        );
        assert_eq!(info.detail, img.detail);
        n += 1;
    }
    assert!(n >= 20);
}

#[test]
fn png_color_info_is_reported() {
    let all = cases();
    let get = |name: &str| {
        let c = all.iter().find(|c| c.file == name).unwrap();
        decode(c).unwrap()
    };
    let rgba = get("rgba8.png");
    assert!(rgba.info.alpha_dropped);
    assert!(rgba.info.color.is_color());
    assert!(!rgba.info.rgb_is_gray);
    let pal = get("pal8.png");
    assert!(pal.info.palette_is_gray);
    assert!(pal.info.notes.iter().any(|n| n.contains("tRNS")));
    assert!(!get("pal4.png").info.palette_is_gray);
    let g1 = get("g1_a7.png");
    assert_eq!(g1.info.file_bits, 1);
    assert_eq!(g1.detail, "1비트 회색 · Adam7 인터레이스");
    assert_eq!(get("g16.png").bits, 16);
    assert_eq!(get("rgb16.png").bits, 16);
}

#[test]
fn jpeg_matches_pillow() {
    let mut worst: Vec<String> = Vec::new();
    let mut n = 0;
    for c in cases().iter().filter(|c| c.file.ends_with(".jpg")) {
        let img = decode(c).unwrap_or_else(|e| panic!("{}: {e}", c.file));
        assert_eq!(
            (img.width, img.height, img.bits),
            (c.width, c.height, 8),
            "{}",
            c.file
        );
        assert_eq!(img.data.len(), c.expected.len());
        let mut max = 0u16;
        let mut sum = 0u64;
        for (&a, &b) in img.data.iter().zip(&c.expected) {
            let d = a.abs_diff(b);
            max = max.max(d);
            sum += u64::from(d);
        }
        let mean = sum as f64 / img.data.len() as f64;
        worst.push(format!("{}: 최대 {max}, 평균 {mean:.4}", c.file));
        assert!(
            max <= JPEG_MAX_DIFF && mean <= JPEG_MEAN_DIFF,
            "{}: Pillow와 차이가 큽니다(최대 {max}, 평균 {mean:.4})",
            c.file
        );
        let info = jpeg::read_info(&c.bytes).unwrap();
        assert_eq!(info.detail, img.detail);
        n += 1;
    }
    println!("{}", worst.join("\n"));
    assert!(n >= 15);
}

#[test]
fn jpeg_details() {
    let all = cases();
    let detail = |name: &str| {
        let c = all.iter().find(|c| c.file == name).unwrap();
        jpeg::read_info(&c.bytes).unwrap().detail
    };
    assert_eq!(detail("j420.jpg"), "baseline · YCbCr 4:2:0");
    assert_eq!(detail("j422.jpg"), "baseline · YCbCr 4:2:2");
    assert_eq!(detail("j444_prog.jpg"), "progressive · YCbCr 4:4:4");
    assert_eq!(detail("jg_base.jpg"), "baseline · 회색");
    assert_eq!(detail("j420_sof1.jpg"), "extended 허프만 · YCbCr 4:2:0");
}

/// 잘린 파일: 어느 길이에서도 panic하지 않는다. 화소 데이터 중간에서 자르면 오류다.
#[test]
fn truncated_files_never_panic() {
    for c in cases() {
        let len = c.bytes.len();
        let step = (len / 60).max(1);
        let mut errors = 0;
        for n in (0..len).step_by(step) {
            let r = if c.file.ends_with(".png") {
                png::decode(&c.bytes[..n], &ImageLimits::default())
            } else {
                jpeg::decode(&c.bytes[..n], &ImageLimits::default())
            };
            if r.is_err() {
                errors += 1;
            }
        }
        // 앞쪽 절반에서 자른 것은 모두 오류여야 한다.
        let half = &c.bytes[..len / 2];
        let r = if c.file.ends_with(".png") {
            png::decode(half, &ImageLimits::default())
        } else {
            jpeg::decode(half, &ImageLimits::default())
        };
        assert!(r.is_err(), "{}: 절반만 남은 파일을 읽었습니다", c.file);
        assert!(errors > 0, "{}", c.file);
    }
}

/// 결정적 바이트 바꾸기: panic하지 않고, 같은 입력에는 같은 결과가 나온다.
#[test]
fn mutated_files_never_panic() {
    let mut state: u32 = 0x1234_5678;
    let mut next = || {
        state ^= state << 13;
        state ^= state >> 17;
        state ^= state << 5;
        state
    };
    for c in cases() {
        for round in 0..40 {
            let mut b = c.bytes.clone();
            let flips = 1 + (round % 4);
            for _ in 0..flips {
                let at = next() as usize % b.len();
                b[at] = next() as u8;
            }
            let a = if c.file.ends_with(".png") {
                png::decode(&b, &ImageLimits::default())
            } else {
                jpeg::decode(&b, &ImageLimits::default())
            };
            let again = if c.file.ends_with(".png") {
                png::decode(&b, &ImageLimits::default())
            } else {
                jpeg::decode(&b, &ImageLimits::default())
            };
            assert_eq!(a, again, "{} {round}", c.file);
        }
    }
}

/// 머리의 크기만 거대하게 바꾼 파일: 화소를 읽기 전에(메모리를 잡기 전에) 오류다.
#[test]
fn huge_headers_are_rejected_early() {
    let all = cases();
    let png_case = all.iter().find(|c| c.file == "rgb8.png").unwrap();
    let mut b = png_case.bytes.clone();
    // IHDR 폭·높이(16~23바이트)를 20000x20000으로, CRC는 다시 계산.
    b[16..20].copy_from_slice(&20_000u32.to_be_bytes());
    b[20..24].copy_from_slice(&20_000u32.to_be_bytes());
    let crc = pg_codec::checksum::crc32(&b[12..29]);
    b[29..33].copy_from_slice(&crc.to_be_bytes());
    assert_eq!(png::read_info(&b).unwrap().width, 20_000);
    assert!(matches!(
        png::decode(&b, &ImageLimits::default()),
        Err(ImageError::Truncated(_))
    ));
    let small = ImageLimits {
        max_side: 20_000,
        max_pixels: 1_000_000,
    };
    assert!(matches!(
        png::decode(&b, &small),
        Err(ImageError::TooLarge(_))
    ));

    let jpg = all.iter().find(|c| c.file == "j420.jpg").unwrap();
    let mut b = jpg.bytes.clone();
    let at = b.windows(2).position(|w| w == [0xFF, 0xC0]).unwrap();
    // SOF: FF C0 len(2) P(1) Y(2) X(2)
    b[at + 5..at + 7].copy_from_slice(&20_000u16.to_be_bytes());
    b[at + 7..at + 9].copy_from_slice(&20_000u16.to_be_bytes());
    assert!(matches!(
        jpeg::decode(&b, &ImageLimits::default()),
        Err(ImageError::Truncated(_))
    ));
    b[at + 7..at + 9].copy_from_slice(&30_000u16.to_be_bytes());
    assert!(matches!(
        jpeg::decode(&b, &ImageLimits::default()),
        Err(ImageError::TooLarge(_))
    ));
}

#[test]
fn error_messages_are_korean_sentences() {
    let e = png::decode(b"\x89PNG\r\n\x1a\nxx", &ImageLimits::default()).unwrap_err();
    assert!(e.message().contains("PNG"), "{e}");
    let e = jpeg::decode(&[0xFF, 0xD8, 0xFF, 0xE0, 0, 4, 0], &ImageLimits::default()).unwrap_err();
    assert!(e.message().contains("JPEG"), "{e}");
    assert_eq!(e.kind_label(), "잘린 파일");
}
