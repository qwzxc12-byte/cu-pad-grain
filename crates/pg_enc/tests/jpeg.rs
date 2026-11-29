//! JPEG 인코더 통합 테스트.
//!
//! 두 가지 길로 확인한다. 둘 다 python 없이 돈다.
//!
//! 1. **기준 파일**(`tests/fixtures/jpeg/`): 지금 인코더의 결과가 기준 JPEG와 바이트까지 같은지 본다.
//!    기준 파일은 `tools/check_enc.py --write-fixtures`가 만들며, 같은 스크립트가 Pillow(libjpeg-turbo)로 열어
//!    원본과의 PSNR·크기를 같은 품질의 Pillow 인코딩과 견주어 통과한 것만 남긴다.
//! 2. **테스트 안의 기준 디코더**(`common::decode_jpeg`): 인코더와 따로 짠 작은 기본 JPEG 디코더(부동소수 IDCT)로
//!    여러 크기·품질의 결과를 풀어 원본과의 PSNR을 본다. 디코더는 채움 비트가 1인지, 스캔 자료를 남김없이
//!    썼는지, 스캔 안에 표시(marker)가 없는지도 확인한다.
//!
//! PSNR 바닥값은 재어 본 값보다 2dB쯤 낮게 잡았다(예: 사진류 회색 품질 75는 40dB 안팎이 나온다).

mod common;

use std::path::PathBuf;

use common::synth::{self, Rng};
use common::{Jpeg, JpegComponent, decode_jpeg, psnr};
use pg_codec::checksum::crc32;
use pg_enc::EncError;
use pg_enc::jpeg::{Subsampling, encode_gray_jpeg, encode_rgb_jpeg};

const MANIFEST: &str = include_str!("fixtures/jpeg/MANIFEST.txt");

const SAMPLINGS: [Subsampling; 2] = [Subsampling::S444, Subsampling::S420];

// ---------------------------------------------------------------------------
// 도우미
// ---------------------------------------------------------------------------

/// 기준 JPEG 하나와 그 원본.
struct Fixture {
    name: String,
    jpg: Vec<u8>,
    raw: Vec<u8>,
    w: u32,
    h: u32,
    quality: u8,
    /// 회색이면 `None`.
    sampling: Option<Subsampling>,
    size: usize,
    crc: u32,
}

fn read_fixture(name: &str) -> Vec<u8> {
    let path: PathBuf = [
        env!("CARGO_MANIFEST_DIR"),
        "tests",
        "fixtures",
        "jpeg",
        name,
    ]
    .iter()
    .collect();
    std::fs::read(&path)
        .unwrap_or_else(|e| panic!("기준 파일을 읽을 수 없다: {} ({e})", path.display()))
}

/// 목록(MANIFEST.txt)에 적힌 기준 파일을 모두 읽는다.
fn load_fixtures() -> Vec<Fixture> {
    let mut out = Vec::new();
    for line in MANIFEST.lines() {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let cols: Vec<&str> = line.split_whitespace().collect();
        assert_eq!(cols.len(), 8, "목록의 줄을 읽을 수 없다: {line}");
        let sampling = match cols[5] {
            "-" => None,
            "444" => Some(Subsampling::S444),
            "420" => Some(Subsampling::S420),
            other => panic!("모르는 표본 방식: {other}"),
        };
        out.push(Fixture {
            name: cols[0].to_string(),
            jpg: read_fixture(cols[0]),
            raw: read_fixture(cols[1]),
            w: cols[2].parse().expect("가로"),
            h: cols[3].parse().expect("세로"),
            quality: cols[4].parse().expect("품질"),
            sampling,
            size: cols[6].parse().expect("바이트 수"),
            crc: u32::from_str_radix(cols[7], 16).expect("CRC-32"),
        });
    }
    out
}

fn encode_fixture(f: &Fixture) -> Vec<u8> {
    match f.sampling {
        None => encode_gray_jpeg(f.w, f.h, &f.raw, f.quality),
        Some(sampling) => encode_rgb_jpeg(f.w, f.h, &f.raw, f.quality, sampling),
    }
    .expect("기준 입력은 올바른 크기와 품질이다")
}

fn decode(bytes: &[u8]) -> Jpeg {
    decode_jpeg(bytes).unwrap_or_else(|e| panic!("기준 디코더가 풀지 못했다: {e}"))
}

/// 행 우선 영상의 왼쪽 위 `w`x`h` 부분을 잘라 낸다.
fn crop(src: &[u8], src_w: usize, channels: usize, w: usize, h: usize) -> Vec<u8> {
    let mut out = Vec::with_capacity(w * h * channels);
    for y in 0..h {
        let start = y * src_w * channels;
        out.extend_from_slice(&src[start..start + w * channels]);
    }
    out
}

/// SOS까지의 구획을 (표시 코드, 내용)으로 나눈다.
fn segments(bytes: &[u8]) -> Vec<(u8, Vec<u8>)> {
    assert_eq!(bytes[..2], [0xFF, 0xD8]);
    let mut at = 2;
    let mut out = Vec::new();
    loop {
        assert_eq!(bytes[at], 0xFF, "{at}번째 바이트에 표시가 있어야 한다");
        let marker = bytes[at + 1];
        let len = usize::from(u16::from_be_bytes([bytes[at + 2], bytes[at + 3]]));
        out.push((marker, bytes[at + 4..at + 2 + len].to_vec()));
        at += 2 + len;
        if marker == 0xDA {
            return out;
        }
    }
}

/// 색이 완만하게 바뀌는 RGB 영상(색차를 줄여도 손실이 작은 종류).
fn smooth_rgb(w: usize, h: usize) -> Vec<u8> {
    let mut out = Vec::with_capacity(w * h * 3);
    for y in 0..h {
        for x in 0..w {
            out.push((40 + x * 180 / w.max(1)) as u8);
            out.push((60 + y * 150 / h.max(1)) as u8);
            out.push((220 - (x + y) * 160 / (w + h).max(1)) as u8);
        }
    }
    out
}

/// 밝기 성분의 표준 양자화 표(ITU-T T.81 부록 K.1, 행 우선).
const LUMA_BASE: [u16; 64] = [
    16, 11, 10, 16, 24, 40, 51, 61, //
    12, 12, 14, 19, 26, 58, 60, 55, //
    14, 13, 16, 24, 40, 57, 69, 56, //
    14, 17, 22, 29, 51, 87, 80, 62, //
    18, 22, 37, 56, 68, 109, 103, 77, //
    24, 35, 55, 64, 81, 104, 113, 92, //
    49, 64, 78, 87, 103, 121, 120, 101, //
    72, 92, 95, 98, 112, 100, 103, 99,
];

/// 색차 성분의 표준 양자화 표(부록 K.2, 행 우선).
const CHROMA_BASE: [u16; 64] = [
    17, 18, 24, 47, 99, 99, 99, 99, //
    18, 21, 26, 66, 99, 99, 99, 99, //
    24, 26, 56, 99, 99, 99, 99, 99, //
    47, 66, 99, 99, 99, 99, 99, 99, //
    99, 99, 99, 99, 99, 99, 99, 99, //
    99, 99, 99, 99, 99, 99, 99, 99, //
    99, 99, 99, 99, 99, 99, 99, 99, //
    99, 99, 99, 99, 99, 99, 99, 99,
];

/// IJG(libjpeg) 방식의 품질 조정. 인코더와 따로 적은 식이다.
fn ijg_scaled(base: &[u16; 64], quality: u32) -> [u16; 64] {
    let scale = if quality < 50 {
        5000 / quality
    } else {
        200 - 2 * quality
    };
    base.map(|b| ((u32::from(b) * scale + 50) / 100).clamp(1, 255) as u16)
}

// ---------------------------------------------------------------------------
// 기준 파일
// ---------------------------------------------------------------------------

#[test]
fn encoder_output_matches_the_pillow_checked_fixtures_byte_for_byte() {
    let fixtures = load_fixtures();
    assert_eq!(fixtures.len(), 40, "기준 JPEG는 회색 20개와 RGB 20개다");
    let mut gray = 0;
    let mut rgb = 0;
    for f in &fixtures {
        // 기준 파일이 목록과 맞는지 먼저 본다(파일만 바뀌고 목록이 남는 일을 막는다).
        assert_eq!(f.jpg.len(), f.size, "{}: 목록의 바이트 수", f.name);
        assert_eq!(crc32(&f.jpg), f.crc, "{}: 목록의 CRC-32", f.name);
        let channels = if f.sampling.is_some() { 3 } else { 1 };
        assert_eq!(
            f.raw.len(),
            f.w as usize * f.h as usize * channels,
            "{}: 원본 길이",
            f.name
        );
        let got = encode_fixture(f);
        assert!(
            got == f.jpg,
            "{}: 인코더의 결과가 기준 파일과 다르다(길이 {} 대 {})",
            f.name,
            got.len(),
            f.jpg.len()
        );
        if f.sampling.is_some() {
            rgb += 1;
        } else {
            gray += 1;
        }
    }
    assert_eq!((gray, rgb), (20, 20));
}

#[test]
fn fixtures_decode_to_the_source_within_quality_dependent_error() {
    for f in &load_fixtures() {
        let jpeg = decode(&f.jpg);
        assert_eq!(
            (jpeg.width, jpeg.height),
            (f.w as usize, f.h as usize),
            "{}",
            f.name
        );
        assert_eq!(jpeg.pixels.len(), f.raw.len(), "{}", f.name);
        let db = psnr(&jpeg.pixels, &f.raw);
        println!("{:28} {:6.2} dB", f.name, db);
        // 기준 원본은 잡음과 날카로운 선·사각형이 있어 손실이 큰 편이다. 색차를 줄이면 색 선이 번져 더 낮다.
        let floor = match (f.sampling, f.quality) {
            (None, 100) => 56.0,
            (None, 90) => 33.5,
            (None, 75) => 30.0,
            (None, _) => 22.0,
            (Some(Subsampling::S444), 90) => 30.0,
            (Some(Subsampling::S444), _) => 26.0,
            (Some(Subsampling::S420), _) => 17.5,
        };
        assert!(db >= floor, "{}: PSNR {db:.2} dB < {floor} dB", f.name);
    }
}

// ---------------------------------------------------------------------------
// 기준 디코더로 되읽기
// ---------------------------------------------------------------------------

const SIZES: [(usize, usize); 9] = [
    (1, 1),
    (7, 9),
    (8, 8),
    (9, 7),
    (16, 16),
    (17, 33),
    (64, 48),
    (100, 75),
    (256, 192),
];

#[test]
fn gray_images_of_many_sizes_and_qualities_roundtrip() {
    let photo = synth::photo(256, 192, 2026);
    for &(w, h) in &SIZES {
        let src = crop(&photo, 256, 1, w, h);
        let mut last_db = 0.0f64;
        let mut last_size = 0usize;
        for quality in [30u8, 75, 90, 100] {
            let bytes = encode_gray_jpeg(w as u32, h as u32, &src, quality).expect("인코딩");
            let jpeg = decode(&bytes);
            assert_eq!((jpeg.width, jpeg.height), (w, h));
            assert_eq!(jpeg.components.len(), 1);
            let db = psnr(&jpeg.pixels, &src);
            println!(
                "회색 {w}x{h} q{quality}: {} 바이트, {db:.2} dB",
                bytes.len()
            );
            let floor = match quality {
                100 => 55.0,
                90 => 42.0,
                75 => 38.0,
                _ => 33.0,
            };
            assert!(
                db >= floor,
                "{w}x{h} q{quality}: PSNR {db:.2} dB < {floor} dB"
            );
            // 품질을 올리면 더 정확해지고 파일은 커진다(같을 수는 있다).
            assert!(db >= last_db - 0.01, "{w}x{h} q{quality}: PSNR이 낮아졌다");
            assert!(
                bytes.len() >= last_size,
                "{w}x{h} q{quality}: 파일이 작아졌다"
            );
            last_db = db;
            last_size = bytes.len();
        }
    }
}

#[test]
fn larger_gray_photo_compresses_well_at_usual_qualities() {
    let (w, h) = (512usize, 384usize);
    let photo = synth::photo(w, h, 7);
    let mut sizes = Vec::new();
    for (quality, floor_db, max_fraction) in [(75u8, 38.0, 0.20), (90, 42.0, 0.30)] {
        let bytes = encode_gray_jpeg(w as u32, h as u32, &photo, quality).expect("인코딩");
        let jpeg = decode(&bytes);
        let db = psnr(&jpeg.pixels, &photo);
        let fraction = bytes.len() as f64 / photo.len() as f64;
        println!(
            "회색 {w}x{h} q{quality}: {} 바이트({:.1}%), {db:.2} dB",
            bytes.len(),
            fraction * 100.0
        );
        assert!(db >= floor_db, "q{quality}: PSNR {db:.2} dB");
        assert!(
            fraction <= max_fraction,
            "q{quality}: 원본의 {:.1}%",
            fraction * 100.0
        );
        sizes.push(bytes.len());
    }
    assert!(sizes[0] < sizes[1]);
}

#[test]
fn rgb_images_roundtrip_with_both_chroma_samplings() {
    // 회색 바탕에 폭 1화소의 빨간 경계선을 그린 영상: 색차를 줄이면(4:2:0) 선이 번져 PSNR이 크게 떨어진다.
    let overlay = synth::overlay_rgb(256, 192, 2026);
    for &(w, h) in &SIZES {
        let src = crop(&overlay, 256, 3, w, h);
        for quality in [30u8, 75, 90, 100] {
            let mut db_by_sampling = [0.0f64; 2];
            let mut size_by_sampling = [0usize; 2];
            for (i, sampling) in SAMPLINGS.into_iter().enumerate() {
                let bytes =
                    encode_rgb_jpeg(w as u32, h as u32, &src, quality, sampling).expect("인코딩");
                let jpeg = decode(&bytes);
                assert_eq!((jpeg.width, jpeg.height), (w, h));
                assert_eq!(jpeg.components.len(), 3);
                assert_eq!(jpeg.pixels.len(), src.len());
                let db = psnr(&jpeg.pixels, &src);
                println!(
                    "겹침 그림 {w}x{h} q{quality} {sampling:?}: {} 바이트, {db:.2} dB",
                    bytes.len()
                );
                let floor = match (sampling, quality) {
                    (Subsampling::S444, 100) => 52.0,
                    (Subsampling::S444, 90) => 30.0,
                    (Subsampling::S444, 75) => 24.5,
                    (Subsampling::S444, _) => 20.0,
                    (Subsampling::S420, 100) => 21.0,
                    (Subsampling::S420, 90) => 20.5,
                    (Subsampling::S420, 75) => 19.5,
                    (Subsampling::S420, _) => 18.5,
                };
                assert!(
                    db >= floor,
                    "{w}x{h} q{quality} {sampling:?}: PSNR {db:.2} dB < {floor} dB"
                );
                db_by_sampling[i] = db;
                size_by_sampling[i] = bytes.len();
            }
            // 색차를 줄이지 않은 쪽이 더 정확하다(색 선이 없는 작은 조각에서는 같다).
            assert!(db_by_sampling[0] >= db_by_sampling[1] - 0.01);
            if w >= 64 {
                assert!(
                    size_by_sampling[1] < size_by_sampling[0],
                    "4:2:0이 더 작아야 한다"
                );
            }
        }
    }
}

#[test]
fn smooth_color_images_survive_chroma_subsampling() {
    let mut failures = Vec::new();
    for &(w, h) in &[
        (16usize, 16usize),
        (33, 17),
        (40, 24),
        (100, 75),
        (256, 192),
    ] {
        let src = smooth_rgb(w, h);
        for sampling in SAMPLINGS {
            for quality in [75u8, 90] {
                let bytes =
                    encode_rgb_jpeg(w as u32, h as u32, &src, quality, sampling).expect("인코딩");
                let jpeg = decode(&bytes);
                let db = psnr(&jpeg.pixels, &src);
                // 작은 영상은 화소마다 색이 크게 바뀌어서, 색차를 줄였다가 (기준 디코더처럼) 가장 가까운 값으로
                // 되돌리면 오차가 크다. 완만한 큰 영상에서는 4:2:0도 4:4:4에 가깝다.
                let floor = match (sampling, quality, w >= 100) {
                    (Subsampling::S444, 90, _) => 44.0,
                    (Subsampling::S444, _, _) => 38.0,
                    (Subsampling::S420, 90, true) => 42.5,
                    (Subsampling::S420, _, true) => 41.0,
                    (Subsampling::S420, _, false) => 31.0,
                };
                println!(
                    "색 기울기 {w}x{h} q{quality} {sampling:?}: {} 바이트, {db:.2} dB",
                    bytes.len()
                );
                if db < floor {
                    failures.push(format!(
                        "{w}x{h} q{quality} {sampling:?}: PSNR {db:.2} dB < {floor} dB"
                    ));
                }
            }
        }
    }
    assert!(failures.is_empty(), "{failures:#?}");
}

#[test]
fn flat_images_stay_flat_for_sizes_that_are_not_multiples_of_eight() {
    // 가장자리 화소를 복제해 블록을 채우면 평평한 영상의 블록은 DC 계수만 남아, 풀었을 때도 완전히 평평하다.
    // (0이나 128로 채웠다면 블록 안에 계단이 생겨 낮은 품질에서 물결 무늬가 보인다.)
    let sizes = [
        (1usize, 1usize),
        (3, 5),
        (7, 9),
        (9, 7),
        (13, 21),
        (17, 33),
        (40, 24),
    ];
    for &(w, h) in &sizes {
        for value in [0u8, 1, 77, 127, 128, 200, 254, 255] {
            for quality in [30u8, 75, 100] {
                let src = vec![value; w * h];
                let bytes = encode_gray_jpeg(w as u32, h as u32, &src, quality).expect("인코딩");
                let jpeg = decode(&bytes);
                let first = jpeg.pixels[0];
                assert!(
                    jpeg.pixels.iter().all(|&p| p == first),
                    "{w}x{h} 값 {value} q{quality}: 풀어 보니 평평하지 않다"
                );
                // DC 양자화 간격이 q이면 밝기 오차는 q/16 이하다.
                let q0 = u32::from(ijg_scaled(&LUMA_BASE, u32::from(quality))[0]);
                let tolerance = q0.div_ceil(16).max(1) as i32;
                assert!(
                    (i32::from(first) - i32::from(value)).abs() <= tolerance,
                    "{w}x{h} 값 {value} q{quality}: {first}"
                );
            }
        }
        for color in [
            [0u8, 0, 0],
            [255, 255, 255],
            [230, 40, 30],
            [20, 220, 60],
            [10, 20, 250],
            [128, 128, 128],
        ] {
            for sampling in SAMPLINGS {
                for quality in [75u8, 100] {
                    let src = color.repeat(w * h);
                    let bytes = encode_rgb_jpeg(w as u32, h as u32, &src, quality, sampling)
                        .expect("인코딩");
                    let jpeg = decode(&bytes);
                    let first = [jpeg.pixels[0], jpeg.pixels[1], jpeg.pixels[2]];
                    assert!(
                        jpeg.pixels.as_chunks::<3>().0.iter().all(|p| *p == first),
                        "{w}x{h} 색 {color:?} q{quality} {sampling:?}: 풀어 보니 평평하지 않다"
                    );
                    for c in 0..3 {
                        // 색 변환의 반올림과 DC 양자화가 겹쳐도 5단계를 넘지 않는다.
                        assert!(
                            (i32::from(first[c]) - i32::from(color[c])).abs() <= 5,
                            "{w}x{h} 색 {color:?} q{quality} {sampling:?}: {first:?}"
                        );
                    }
                }
            }
        }
    }
}

#[test]
fn every_quality_from_1_to_100_produces_a_decodable_file() {
    let (w, h) = (24usize, 24usize);
    let gray = crop(&synth::photo(64, 64, 5), 64, 1, w, h);
    // 색 기울기에 회색 영상의 무늬를 섞은 RGB.
    let rgb: Vec<u8> = smooth_rgb(w, h)
        .as_chunks::<3>()
        .0
        .iter()
        .zip(&gray)
        .flat_map(|(color, &g)| {
            color
                .iter()
                .map(move |&c| ((u16::from(c) + u16::from(g)) / 2) as u8)
        })
        .collect();
    let (mut worst_gray, mut worst_rgb) = (f64::INFINITY, f64::INFINITY);
    for quality in 1..=100u8 {
        let bytes = encode_gray_jpeg(w as u32, h as u32, &gray, quality).expect("인코딩");
        let jpeg = decode(&bytes);
        assert_eq!((jpeg.width, jpeg.height), (w, h));
        // 양자화 표가 품질에 맞게 들어 있다.
        assert_eq!(
            jpeg.quant[0],
            Some(ijg_scaled(&LUMA_BASE, u32::from(quality))),
            "품질 {quality}"
        );
        let db = psnr(&jpeg.pixels, &gray);
        worst_gray = worst_gray.min(db);
        // 품질 1에서도 블록 평균 밝기는 남는다(재어 보면 가장 낮은 값이 29dB쯤이다).
        assert!(db >= 25.0, "품질 {quality}: 영상이 망가졌다({db:.2} dB)");
        for sampling in SAMPLINGS {
            let bytes =
                encode_rgb_jpeg(w as u32, h as u32, &rgb, quality, sampling).expect("인코딩");
            let jpeg = decode(&bytes);
            assert_eq!((jpeg.width, jpeg.height), (w, h));
            assert_eq!(
                jpeg.quant[1],
                Some(ijg_scaled(&CHROMA_BASE, u32::from(quality)))
            );
            let db = psnr(&jpeg.pixels, &rgb);
            worst_rgb = worst_rgb.min(db);
            assert!(db >= 17.0, "품질 {quality} {sampling:?}: {db:.2} dB");
        }
    }
    println!("가장 낮은 PSNR: 회색 {worst_gray:.2} dB, RGB {worst_rgb:.2} dB");
}

#[test]
fn extreme_blocks_use_the_largest_categories_without_breaking_the_stream() {
    // 왼쪽 절반: 8x8 블록마다 0과 255를 번갈아 → 이웃 블록의 DC 차가 가장 크다(품질 100에서 ±2040, 크기 등급 11).
    // 오른쪽 절반: 화소마다 0과 255를 번갈아(바둑판) → 가장 큰 AC 계수가 나온다.
    let (w, h) = (64usize, 64usize);
    let mut src = vec![0u8; w * h];
    for y in 0..h {
        for x in 0..w {
            let on = if x < 32 {
                (x / 8 + y / 8) % 2 == 1
            } else {
                (x + y) % 2 == 1
            };
            src[y * w + x] = if on { 255 } else { 0 };
        }
    }
    for quality in [1u8, 10, 30, 50, 75, 90, 100] {
        let bytes = encode_gray_jpeg(w as u32, h as u32, &src, quality).expect("인코딩");
        let jpeg = decode(&bytes);
        let db = psnr(&jpeg.pixels, &src);
        println!("극단 무늬 q{quality}: {} 바이트, {db:.2} dB", bytes.len());
        if quality == 100 {
            assert!(db >= 45.0, "품질 100: PSNR {db:.2} dB");
        }
        // 블록 무늬 쪽(왼쪽 절반)은 DC만으로 표현되므로 어느 품질에서도 거의 그대로다.
        let left: Vec<u8> = (0..h)
            .flat_map(|y| jpeg.pixels[y * w..y * w + 32].to_vec())
            .collect();
        let left_src: Vec<u8> = (0..h)
            .flat_map(|y| src[y * w..y * w + 32].to_vec())
            .collect();
        let left_db = psnr(&left, &left_src);
        assert!(
            left_db >= 20.0,
            "품질 {quality}: 블록 무늬 PSNR {left_db:.2} dB"
        );
        // 색으로 넣어도(R=G=B) 같은 극단값이 밝기 성분에 들어간다.
        let rgb: Vec<u8> = src.iter().flat_map(|&v| [v, v, v]).collect();
        for sampling in SAMPLINGS {
            let bytes =
                encode_rgb_jpeg(w as u32, h as u32, &rgb, quality, sampling).expect("인코딩");
            let jpeg = decode(&bytes);
            assert_eq!(jpeg.pixels.len(), rgb.len());
        }
    }
}

#[test]
fn random_noise_roundtrips_and_stuffs_ff_bytes() {
    let noise = Rng::new(11).bytes(64 * 64);
    let bytes = encode_gray_jpeg(64, 64, &noise, 100).expect("인코딩");
    assert_eq!(bytes[bytes.len() - 2..], [0xFF, 0xD9]);
    let jpeg = decode(&bytes);
    assert!(psnr(&jpeg.pixels, &noise) >= 50.0);
    // 스캔 자료 안의 0xFF 뒤에는 늘 0x00이 온다(표시와 헷갈리지 않게). 이 자료에서는 그런 자리가 실제로 나온다.
    let mut stuffed = 0;
    let mut i = 0;
    while i < jpeg.scan.len() {
        if jpeg.scan[i] == 0xFF {
            assert_eq!(
                jpeg.scan.get(i + 1),
                Some(&0x00),
                "스캔 {i}번째의 0xFF 뒤에 0x00이 없다"
            );
            stuffed += 1;
            i += 2;
        } else {
            i += 1;
        }
    }
    assert!(stuffed > 0, "0xFF가 한 번도 나오지 않아 확인이 되지 않았다");
    // 낮은 품질에서는 0이 길게 이어지는 블록(0 열여섯 기호)이 많다. 그것도 풀린다.
    for quality in [5u8, 30, 60] {
        let bytes = encode_gray_jpeg(64, 64, &noise, quality).expect("인코딩");
        let jpeg = decode(&bytes);
        assert_eq!(jpeg.pixels.len(), noise.len());
    }
}

#[test]
fn smallest_images_have_the_expected_scan_bits() {
    // 회색 1x1, 값 128: DC 차 0("00") + 블록 끝("1010") + 채움 "11" = 0x2B.
    let jpeg = decode(&encode_gray_jpeg(1, 1, &[128], 75).expect("인코딩"));
    assert_eq!(jpeg.scan, [0x2B]);
    assert_eq!(jpeg.pixels, [128]);
    // RGB 1x1 회색(128): 4:4:4는 밝기 블록 하나("001010")와 색차 블록 둘("0000"씩) + 채움 "11".
    let gray = [128u8, 128, 128];
    let jpeg = decode(&encode_rgb_jpeg(1, 1, &gray, 75, Subsampling::S444).expect("인코딩"));
    assert_eq!(jpeg.scan, [0x28, 0x03]);
    assert_eq!(jpeg.pixels, gray);
    // 4:2:0은 MCU에 밝기 블록이 넷이다. 영상 밖의 셋은 DC 차 0인 평평한 블록으로 채운다: "001010" 네 번 + "0000" 두 번.
    let jpeg = decode(&encode_rgb_jpeg(1, 1, &gray, 75, Subsampling::S420).expect("인코딩"));
    assert_eq!(jpeg.scan, [0x28, 0xA2, 0x8A, 0x00]);
    assert_eq!(jpeg.pixels, gray);
    // 회색 1x1, 값 255, 품질 100: DC 1016(크기 등급 10: "11111110" + "1111111000") + 블록 끝 + 채움.
    let jpeg = decode(&encode_gray_jpeg(1, 1, &[255], 100).expect("인코딩"));
    assert_eq!(jpeg.scan, [0xFE, 0xFE, 0x2B]);
    assert_eq!(jpeg.pixels, [255]);
}

// ---------------------------------------------------------------------------
// 파일 구조
// ---------------------------------------------------------------------------

#[test]
fn file_layout_is_baseline_jfif_with_one_table_per_segment() {
    let photo = synth::photo(40, 24, 3);
    let bytes = encode_gray_jpeg(40, 24, &photo, 75).expect("인코딩");
    let jpeg = decode(&bytes);
    // SOI, APP0, DQT, SOF0, DHT(DC), DHT(AC), SOS, EOI.
    assert_eq!(
        jpeg.markers,
        [0xD8, 0xE0, 0xDB, 0xC0, 0xC4, 0xC4, 0xDA, 0xD9]
    );
    // JFIF 1.01, 밀도 단위 없음, 1:1, 미리보기 없음.
    assert_eq!(jpeg.app0, b"JFIF\0\x01\x01\x00\x00\x01\x00\x01\x00\x00");
    assert_eq!((jpeg.width, jpeg.height), (40, 24));
    assert_eq!(
        jpeg.components,
        [JpegComponent {
            id: 1,
            h: 1,
            v: 1,
            quant_table: 0
        }]
    );
    let segs = segments(&bytes);
    let dht: Vec<&Vec<u8>> = segs.iter().filter(|s| s.0 == 0xC4).map(|s| &s.1).collect();
    // 표준 표: DC는 기호 12개, AC는 162개. 첫 바이트는 (종류 << 4) | 번호.
    assert_eq!(
        dht.iter().map(|d| (d[0], d.len())).collect::<Vec<_>>(),
        [(0x00, 1 + 16 + 12), (0x10, 1 + 16 + 162)]
    );
    // 스캔 머리: 성분 1개, 표 번호 0/0, 계수 0~63.
    assert_eq!(segs.last().expect("SOS").1, [1, 1, 0x00, 0, 63, 0]);

    let rgb = synth::overlay_rgb(40, 24, 3);
    for (sampling, y_factor) in [(Subsampling::S444, 1), (Subsampling::S420, 2)] {
        let bytes = encode_rgb_jpeg(40, 24, &rgb, 75, sampling).expect("인코딩");
        let jpeg = decode(&bytes);
        assert_eq!(
            jpeg.markers,
            [
                0xD8, 0xE0, 0xDB, 0xDB, 0xC0, 0xC4, 0xC4, 0xC4, 0xC4, 0xDA, 0xD9
            ]
        );
        assert_eq!(
            jpeg.components,
            [
                JpegComponent {
                    id: 1,
                    h: y_factor,
                    v: y_factor,
                    quant_table: 0
                },
                JpegComponent {
                    id: 2,
                    h: 1,
                    v: 1,
                    quant_table: 1
                },
                JpegComponent {
                    id: 3,
                    h: 1,
                    v: 1,
                    quant_table: 1
                },
            ]
        );
        let segs = segments(&bytes);
        let dht: Vec<&Vec<u8>> = segs.iter().filter(|s| s.0 == 0xC4).map(|s| &s.1).collect();
        assert_eq!(
            dht.iter().map(|d| (d[0], d.len())).collect::<Vec<_>>(),
            [(0x00, 29), (0x10, 179), (0x01, 29), (0x11, 179)]
        );
        assert_eq!(
            segs.last().expect("SOS").1,
            [3, 1, 0x00, 2, 0x11, 3, 0x11, 0, 63, 0]
        );
    }
}

#[test]
fn quantization_tables_follow_ijg_quality_scaling() {
    let rgb = [10u8, 200, 90];
    for quality in [1u32, 2, 10, 25, 30, 49, 50, 51, 75, 90, 95, 99, 100] {
        let jpeg =
            decode(&encode_rgb_jpeg(1, 1, &rgb, quality as u8, Subsampling::S444).expect("인코딩"));
        assert_eq!(
            jpeg.quant[0],
            Some(ijg_scaled(&LUMA_BASE, quality)),
            "밝기 표, 품질 {quality}"
        );
        assert_eq!(
            jpeg.quant[1],
            Some(ijg_scaled(&CHROMA_BASE, quality)),
            "색차 표, 품질 {quality}"
        );
        assert_eq!(jpeg.quant[2], None);
        assert_eq!(jpeg.quant[3], None);
    }
    // 잘 알려진 값: 품질 50은 표준 표 그대로, 100은 모두 1, 1은 모두 255, 75의 첫 줄은 8 6 5 8 12 20 26 31.
    let table = |quality: u8| {
        decode(&encode_gray_jpeg(1, 1, &[0], quality).expect("인코딩")).quant[0].expect("표 0")
    };
    assert_eq!(table(50), LUMA_BASE);
    assert!(table(100).iter().all(|&q| q == 1));
    assert!(table(1).iter().all(|&q| q == 255));
    assert_eq!(table(75)[..8], [8, 6, 5, 8, 12, 20, 26, 31]);
}

#[test]
fn largest_allowed_dimensions_are_written_correctly() {
    // 프레임 머리의 크기 칸은 16비트다. 한도인 65535를 가로와 세로에 한 번씩 써 본다.
    let line = synth::photo(65_535, 1, 9);
    let jpeg = decode(&encode_gray_jpeg(65_535, 1, &line, 75).expect("가로 65535"));
    assert_eq!((jpeg.width, jpeg.height), (65_535, 1));
    assert!(psnr(&jpeg.pixels, &line) >= 30.0);
    let jpeg = decode(&encode_gray_jpeg(1, 65_535, &line, 75).expect("세로 65535"));
    assert_eq!((jpeg.width, jpeg.height), (1, 65_535));
    assert!(psnr(&jpeg.pixels, &line) >= 30.0);
}

// ---------------------------------------------------------------------------
// 잘못된 입력, 결정성
// ---------------------------------------------------------------------------

#[test]
fn bad_arguments_are_errors_not_panics() {
    // 크기 0
    for (w, h) in [(0u32, 0u32), (0, 5), (5, 0)] {
        assert!(matches!(
            encode_gray_jpeg(w, h, &[], 75),
            Err(EncError::BadSize(_))
        ));
        assert!(matches!(
            encode_rgb_jpeg(w, h, &[], 75, Subsampling::S420),
            Err(EncError::BadSize(_))
        ));
    }
    // 65535를 넘는 크기: 자료가 있든 없든 크기 오류이고, 큰 메모리를 잡지 않는다.
    for (w, h) in [(65_536u32, 1u32), (1, 65_536), (u32::MAX, u32::MAX)] {
        let err = encode_gray_jpeg(w, h, &[0; 4], 75).unwrap_err();
        assert!(matches!(err, EncError::BadSize(_)), "{w}x{h}: {err:?}");
        assert!(err.to_string().contains("65535"), "{err}");
        assert!(matches!(
            encode_rgb_jpeg(w, h, &[0; 4], 75, Subsampling::S444),
            Err(EncError::BadSize(_))
        ));
    }
    // 크기는 한도 안이지만 자료가 턱없이 모자라다.
    assert_eq!(
        encode_gray_jpeg(65_535, 65_535, &[], 75).err(),
        Some(EncError::BadLength {
            expected: 65_535 * 65_535,
            actual: 0
        })
    );
    assert_eq!(
        encode_rgb_jpeg(65_535, 65_535, &[1, 2, 3], 75, Subsampling::S420).err(),
        Some(EncError::BadLength {
            expected: 65_535 * 65_535 * 3,
            actual: 3
        })
    );
    // 길이가 하나 모자라거나 남는다.
    for len in [0usize, 11, 13, 36] {
        assert_eq!(
            encode_gray_jpeg(4, 3, &vec![0; len], 75).err(),
            Some(EncError::BadLength {
                expected: 12,
                actual: len as u64
            })
        );
    }
    for len in [0usize, 12, 35, 37] {
        assert_eq!(
            encode_rgb_jpeg(4, 3, &vec![0; len], 75, Subsampling::S444).err(),
            Some(EncError::BadLength {
                expected: 36,
                actual: len as u64
            })
        );
    }
    // 품질 범위
    for quality in [0u8, 101, 200, 255] {
        let err = encode_gray_jpeg(1, 1, &[0], quality).unwrap_err();
        assert!(matches!(err, EncError::BadParam(_)), "{quality}: {err:?}");
        assert!(err.to_string().contains("1~100"), "{err}");
        assert!(matches!(
            encode_rgb_jpeg(1, 1, &[0; 3], quality, Subsampling::S420),
            Err(EncError::BadParam(_))
        ));
    }
    for quality in [1u8, 100] {
        assert!(encode_gray_jpeg(1, 1, &[0], quality).is_ok());
    }
    // 길이 오류의 문구에는 기대한 개수와 받은 개수가 들어 있다.
    let message = encode_gray_jpeg(4, 3, &[0; 5], 75).unwrap_err().to_string();
    assert!(message.contains("12") && message.contains('5'), "{message}");
}

#[test]
fn output_is_deterministic_across_calls_and_threads() {
    let gray = synth::photo(96, 72, 31);
    let rgb = synth::overlay_rgb(96, 72, 31);
    let make = |gray: &[u8], rgb: &[u8]| -> Vec<Vec<u8>> {
        vec![
            encode_gray_jpeg(96, 72, gray, 80).expect("회색"),
            encode_rgb_jpeg(96, 72, rgb, 80, Subsampling::S444).expect("4:4:4"),
            encode_rgb_jpeg(96, 72, rgb, 80, Subsampling::S420).expect("4:2:0"),
        ]
    };
    let first = make(&gray, &rgb);
    assert_eq!(make(&gray, &rgb), first, "같은 입력이면 같은 바이트");
    let from_threads: Vec<Vec<Vec<u8>>> = std::thread::scope(|scope| {
        let handles: Vec<_> = (0..4).map(|_| scope.spawn(|| make(&gray, &rgb))).collect();
        handles
            .into_iter()
            .map(|h| h.join().expect("스레드"))
            .collect()
    });
    for result in from_threads {
        assert_eq!(result, first, "스레드에서 돌려도 같은 바이트");
    }
    // 기본 색차 표본 방식은 4:2:0이다.
    assert_eq!(Subsampling::default(), Subsampling::S420);
}
