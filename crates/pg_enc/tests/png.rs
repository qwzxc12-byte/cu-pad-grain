//! PNG 쓰기 시험: IDAT를 모아 `pg_codec`의 zlib 해제로 풀고 필터를 되돌려 원본과 견준다.

mod common;

use common::synth::{self, Rng};
use common::{Png, parse_png, unfilter, zlib_ref};
use pg_codec::inflate::zlib_decompress;
use pg_enc::EncError;
use pg_enc::deflate::Level;
use pg_enc::png::{
    PngFilter, PngOptions, encode_gray_alpha8, encode_gray8, encode_gray16, encode_indexed,
    encode_rgb8, encode_rgba8,
};

const FILTERS: [PngFilter; 6] = [
    PngFilter::None,
    PngFilter::Sub,
    PngFilter::Up,
    PngFilter::Average,
    PngFilter::Paeth,
    PngFilter::Adaptive,
];

const SIZES: [(u32, u32); 9] = [
    (1, 1),
    (1, 9),
    (9, 1),
    (2, 2),
    (3, 5),
    (7, 9),
    (16, 16),
    (33, 17),
    (64, 48),
];

/// PNG를 읽어 필터 전 바이트와 행별 필터 종류를 돌려준다(`pg_codec`으로 푼다).
fn decode(bytes: &[u8]) -> (Png, Vec<u8>, Vec<u8>) {
    let png = parse_png(bytes);
    let expected = (png.row_bytes() + 1) * png.height as usize;
    let filtered = zlib_decompress(&png.idat, expected + 1).expect("IDAT를 풀 수 있어야 한다");
    assert_eq!(filtered.len(), expected, "필터 자료 길이");
    let (raw, kinds) = unfilter(&filtered, png.row_bytes(), png.bpp());
    (png, raw, kinds)
}

/// 화소 영상처럼 이웃끼리 닮은 시험 자료(채널마다 다른 기울기와 약한 잡음).
fn smooth_pixels(w: u32, h: u32, channels: usize, seed: u64) -> Vec<u8> {
    let mut rng = Rng::new(seed);
    let mut out = Vec::with_capacity(w as usize * h as usize * channels);
    for y in 0..h {
        for x in 0..w {
            for c in 0..channels as u32 {
                let base = 40 + x * (3 + c) + y * (5 - c);
                out.push((base + rng.below(4)) as u8);
            }
        }
    }
    out
}

/// 한 행에 다섯 필터를 규격 그대로 적용한 결과(견주어 볼 기준).
fn reference_filters(cur: &[u8], prev: &[u8], bpp: usize) -> [Vec<u8>; 5] {
    let mut out: [Vec<u8>; 5] = Default::default();
    for i in 0..cur.len() {
        let a = if i >= bpp { cur[i - bpp] } else { 0 };
        let b = prev[i];
        let c = if i >= bpp { prev[i - bpp] } else { 0 };
        let x = cur[i];
        out[0].push(x);
        out[1].push(x.wrapping_sub(a));
        out[2].push(x.wrapping_sub(b));
        out[3].push(x.wrapping_sub(((u16::from(a) + u16::from(b)) / 2) as u8));
        out[4].push(x.wrapping_sub(common::paeth(a, b, c)));
    }
    out
}

fn check_structure(png: &Png, w: u32, h: u32, depth: u8, color_type: u8) {
    assert_eq!((png.width, png.height), (w, h));
    assert_eq!((png.depth, png.color_type), (depth, color_type));
    // 넣는 청크는 IHDR, (PLTE, tRNS), IDAT..., IEND뿐이고 이 순서다.
    let names: Vec<&str> = png.chunks.iter().map(|c| c.0.as_str()).collect();
    let mut expected = vec!["IHDR"];
    if color_type == 3 {
        expected.push("PLTE");
        if !png.trns.is_empty() {
            expected.push("tRNS");
        }
    }
    let idat_count = names.iter().filter(|&&n| n == "IDAT").count();
    assert!(idat_count >= 1);
    expected.extend(std::iter::repeat_n("IDAT", idat_count));
    expected.push("IEND");
    assert_eq!(names, expected);
    for (name, len) in &png.chunks {
        if name == "IDAT" {
            assert!(*len <= 65_536 && *len > 0, "IDAT 길이 {len}");
        }
    }
}

#[test]
fn eight_bit_formats_roundtrip_with_every_filter() {
    type Encoder = fn(u32, u32, &[u8], &PngOptions) -> Result<Vec<u8>, EncError>;
    let kinds: [(&str, usize, u8, Encoder); 4] = [
        ("회색", 1, 0, encode_gray8),
        ("회색+알파", 2, 4, encode_gray_alpha8),
        ("RGB", 3, 2, encode_rgb8),
        ("RGBA", 4, 6, encode_rgba8),
    ];
    for (name, channels, color_type, encode) in kinds {
        for (w, h) in SIZES {
            let data = smooth_pixels(w, h, channels, u64::from(w * 100 + h));
            for filter in FILTERS {
                for level in [Level::Store, Level::Fast, Level::Default] {
                    let opt = PngOptions { level, filter };
                    let bytes = encode(w, h, &data, &opt).expect("인코딩");
                    let (png, raw, kinds) = decode(&bytes);
                    check_structure(&png, w, h, 8, color_type);
                    assert_eq!(raw, data, "{name} {w}x{h} {filter:?} {level:?}");
                    let fixed = match filter {
                        PngFilter::None => Some(0),
                        PngFilter::Sub => Some(1),
                        PngFilter::Up => Some(2),
                        PngFilter::Average => Some(3),
                        PngFilter::Paeth => Some(4),
                        PngFilter::Adaptive => None,
                    };
                    if let Some(kind) = fixed {
                        assert!(kinds.iter().all(|&k| k == kind), "{name} {filter:?}");
                    }
                }
            }
        }
    }
}

#[test]
fn adaptive_filter_picks_the_smallest_absolute_sum() {
    for (channels, color_type) in [(1usize, 0u8), (3, 2), (4, 6)] {
        let (w, h) = (40u32, 30u32);
        let mut data = smooth_pixels(w, h, channels, 77);
        // 행마다 성질을 달리해 여러 필터가 고루 뽑히게 한다.
        let row = w as usize * channels;
        let mut rng = Rng::new(5);
        for y in 0..h as usize {
            match y % 5 {
                1 => data.copy_within((y - 1) * row..y * row, y * row),
                2 => data[y * row..(y + 1) * row].fill(200),
                3 => {
                    for v in &mut data[y * row..(y + 1) * row] {
                        *v = rng.below(256) as u8;
                    }
                }
                _ => {}
            }
        }
        let opt = PngOptions {
            level: Level::Fast,
            filter: PngFilter::Adaptive,
        };
        let bytes = match channels {
            1 => encode_gray8(w, h, &data, &opt),
            3 => encode_rgb8(w, h, &data, &opt),
            _ => encode_rgba8(w, h, &data, &opt),
        }
        .expect("인코딩");
        let (png, raw, kinds) = decode(&bytes);
        check_structure(&png, w, h, 8, color_type);
        assert_eq!(raw, data);
        let zero = vec![0u8; row];
        let mut used = [false; 5];
        for y in 0..h as usize {
            let cur = &data[y * row..(y + 1) * row];
            let prev = if y == 0 {
                &zero[..]
            } else {
                &data[(y - 1) * row..y * row]
            };
            let sums: Vec<u64> = reference_filters(cur, prev, channels)
                .iter()
                .map(|f| f.iter().map(|&b| u64::from((b as i8).unsigned_abs())).sum())
                .collect();
            let smallest = *sums.iter().min().expect("다섯 개");
            let want = sums.iter().position(|&s| s == smallest).expect("있다");
            assert_eq!(usize::from(kinds[y]), want, "행 {y}: 합 {sums:?}");
            used[want] = true;
        }
        assert!(
            used.iter().filter(|&&u| u).count() >= 3,
            "여러 필터가 쓰여야 한다: {used:?}"
        );
    }
}

#[test]
fn gray16_is_written_big_endian() {
    for (w, h) in SIZES {
        let mut rng = Rng::new(u64::from(w + h * 1000));
        let data: Vec<u16> = (0..w * h)
            .map(|i| (i * 257 + rng.below(50)) as u16)
            .collect();
        for filter in FILTERS {
            let opt = PngOptions {
                level: Level::Default,
                filter,
            };
            let bytes = encode_gray16(w, h, &data, &opt).expect("인코딩");
            let (png, raw, _) = decode(&bytes);
            check_structure(&png, w, h, 16, 0);
            assert_eq!(png.bpp(), 2);
            let back: Vec<u16> = raw
                .as_chunks::<2>()
                .0
                .iter()
                .map(|p| u16::from_be_bytes(*p))
                .collect();
            assert_eq!(back, data, "{w}x{h} {filter:?}");
        }
    }
    // 극단값도 그대로 간다.
    let data = [0u16, 1, 0x00FF, 0x0100, 0x7FFF, 0x8000, 0xFFFE, 0xFFFF];
    let bytes = encode_gray16(4, 2, &data, &PngOptions::default()).expect("인코딩");
    let (_, raw, _) = decode(&bytes);
    assert_eq!(&raw[..4], &[0x00, 0x00, 0x00, 0x01]);
    assert_eq!(&raw[12..], &[0xFF, 0xFE, 0xFF, 0xFF]);
}

/// 색인 PNG의 묶인 비트를 화소별 번호로 되돌린다.
fn unpack_indices(raw: &[u8], w: u32, h: u32, depth: u8) -> Vec<u8> {
    let row_bytes = (w as usize * usize::from(depth)).div_ceil(8);
    let mut out = Vec::with_capacity((w * h) as usize);
    for y in 0..h as usize {
        let row = &raw[y * row_bytes..(y + 1) * row_bytes];
        for x in 0..w as usize {
            let bit = x * usize::from(depth);
            let shift = 8 - usize::from(depth) - (bit % 8);
            let mask = ((1u16 << depth) - 1) as u8;
            out.push((row[bit / 8] >> shift) & mask);
        }
    }
    out
}

#[test]
fn indexed_images_choose_bit_depth_by_palette_size() {
    for (colors, depth) in [
        (1usize, 1u8),
        (2, 1),
        (3, 2),
        (4, 2),
        (5, 4),
        (16, 4),
        (17, 8),
        (255, 8),
        (256, 8),
    ] {
        let palette: Vec<[u8; 3]> = (0..colors)
            .map(|i| [i as u8, (i * 7) as u8, 255 - i as u8])
            .collect();
        for (w, h) in [
            (1u32, 1u32),
            (7, 3),
            (8, 2),
            (9, 5),
            (17, 4),
            (31, 2),
            (64, 33),
        ] {
            let mut rng = Rng::new((colors * 1000) as u64 + u64::from(w));
            let indices: Vec<u8> = (0..w * h).map(|_| rng.below(colors as u32) as u8).collect();
            // 필터 선택 사항은 색인 영상에서 무시된다(늘 필터 없음).
            let opt = PngOptions {
                level: Level::Default,
                filter: PngFilter::Paeth,
            };
            let bytes = encode_indexed(w, h, &indices, &palette, &[], &opt).expect("인코딩");
            let (png, raw, kinds) = decode(&bytes);
            check_structure(&png, w, h, depth, 3);
            assert!(kinds.iter().all(|&k| k == 0), "색인 영상은 필터 없이 쓴다");
            assert_eq!(png.plte.len(), colors * 3);
            assert_eq!(png.plte, palette.concat());
            assert!(png.trns.is_empty());
            assert_eq!(
                unpack_indices(&raw, w, h, depth),
                indices,
                "{colors}색 {w}x{h}"
            );
            // 행 끝의 남는 비트는 0이다.
            let row_bytes = png.row_bytes();
            let used_bits = w as usize * usize::from(depth);
            if !used_bits.is_multiple_of(8) {
                let spare = 8 - used_bits % 8;
                for y in 0..h as usize {
                    assert_eq!(raw[y * row_bytes + row_bytes - 1] & ((1 << spare) - 1), 0);
                }
            }
        }
    }
}

#[test]
fn indexed_transparency_is_trimmed() {
    let palette = [[0u8, 0, 0], [255, 0, 0], [0, 255, 0], [0, 0, 255]];
    let indices = [0u8, 1, 2, 3, 3, 2, 1, 0];
    let opt = PngOptions::default();
    for (alpha, stored) in [
        (&[][..], &[][..]),
        (&[255][..], &[][..]),
        (&[0][..], &[0][..]),
        (&[0, 255, 255, 255][..], &[0][..]),
        (&[255, 128][..], &[255, 128][..]),
        (&[1, 2, 3, 4][..], &[1, 2, 3, 4][..]),
        (&[255, 255, 255, 254][..], &[255, 255, 255, 254][..]),
    ] {
        let bytes = encode_indexed(4, 2, &indices, &palette, alpha, &opt).expect("인코딩");
        let (png, raw, _) = decode(&bytes);
        check_structure(&png, 4, 2, 2, 3);
        assert_eq!(png.trns, stored, "투명도 {alpha:?}");
        assert_eq!(unpack_indices(&raw, 4, 2, 2), indices);
    }
}

#[test]
fn bad_arguments_are_errors_not_panics() {
    let opt = PngOptions::default();
    assert!(matches!(
        encode_gray8(0, 4, &[], &opt),
        Err(EncError::BadSize(_))
    ));
    assert!(matches!(
        encode_gray8(4, 0, &[], &opt),
        Err(EncError::BadSize(_))
    ));
    assert!(matches!(
        encode_rgb8(0x8000_0000, 1, &[], &opt),
        Err(EncError::BadSize(_))
    ));
    assert_eq!(
        encode_gray8(4, 4, &[0; 15], &opt).err(),
        Some(EncError::BadLength {
            expected: 16,
            actual: 15
        })
    );
    assert_eq!(
        encode_gray_alpha8(4, 4, &[0; 16], &opt).err(),
        Some(EncError::BadLength {
            expected: 32,
            actual: 16
        })
    );
    assert_eq!(
        encode_rgb8(2, 2, &[0; 13], &opt).err(),
        Some(EncError::BadLength {
            expected: 12,
            actual: 13
        })
    );
    assert_eq!(
        encode_rgba8(2, 2, &[0; 12], &opt).err(),
        Some(EncError::BadLength {
            expected: 16,
            actual: 12
        })
    );
    assert_eq!(
        encode_gray16(3, 3, &[0u16; 8], &opt).err(),
        Some(EncError::BadLength {
            expected: 9,
            actual: 8
        })
    );
    // 화소 수 계산이 넘치는 크기.
    assert!(encode_rgba8(0x7FFF_FFFF, 0x7FFF_FFFF, &[0; 4], &opt).is_err());
    assert!(encode_gray16(0x7FFF_FFFF, 0x7FFF_FFFF, &[0; 4], &opt).is_err());

    let palette = [[0u8, 0, 0], [255, 255, 255]];
    assert!(matches!(
        encode_indexed(2, 2, &[0; 4], &[], &[], &opt),
        Err(EncError::BadParam(_))
    ));
    let too_many = vec![[0u8; 3]; 257];
    assert!(matches!(
        encode_indexed(2, 2, &[0; 4], &too_many, &[], &opt),
        Err(EncError::BadParam(_))
    ));
    assert!(matches!(
        encode_indexed(2, 2, &[0; 4], &palette, &[0, 0, 0], &opt),
        Err(EncError::BadParam(_))
    ));
    assert!(matches!(
        encode_indexed(2, 2, &[0, 1, 2, 0], &palette, &[], &opt),
        Err(EncError::BadParam(_))
    ));
    assert!(matches!(
        encode_indexed(2, 2, &[0; 3], &palette, &[], &opt),
        Err(EncError::BadLength { .. })
    ));
    assert!(matches!(
        encode_indexed(0, 2, &[], &palette, &[], &opt),
        Err(EncError::BadSize(_))
    ));
    // 오류 문장은 한국어이고 받은 값을 담는다.
    let message = encode_gray8(0, 4, &[], &opt).unwrap_err().to_string();
    assert!(message.contains("0x4"), "{message}");
}

#[test]
fn large_incompressible_image_is_split_into_several_idat_chunks() {
    let (w, h) = (512u32, 384u32);
    let data = Rng::new(123).bytes((w * h) as usize);
    let opt = PngOptions {
        level: Level::Fast,
        filter: PngFilter::None,
    };
    let bytes = encode_gray8(w, h, &data, &opt).expect("인코딩");
    let (png, raw, _) = decode(&bytes);
    check_structure(&png, w, h, 8, 0);
    assert_eq!(raw, data);
    let idat: Vec<usize> = png
        .chunks
        .iter()
        .filter(|c| c.0 == "IDAT")
        .map(|c| c.1)
        .collect();
    assert!(idat.len() >= 3, "IDAT {}개", idat.len());
    // 마지막 것만 빼고 모두 꽉 찬 크기다.
    assert!(idat[..idat.len() - 1].iter().all(|&n| n == 65_536));
    // 난수라 압축되지 않지만 늘어나는 양은 작다.
    assert!(bytes.len() < data.len() + data.len() / 500 + 600);
}

#[test]
fn photo_like_image_roundtrips_and_shrinks() {
    let (w, h) = (384u32, 256u32);
    let data = synth::photo(w as usize, h as usize, 2026);
    let mut sizes = Vec::new();
    for level in [Level::Store, Level::Fast, Level::Default, Level::Best] {
        let opt = PngOptions {
            level,
            filter: PngFilter::Adaptive,
        };
        let bytes = encode_gray8(w, h, &data, &opt).expect("인코딩");
        let (png, raw, kinds) = decode(&bytes);
        check_structure(&png, w, h, 8, 0);
        assert_eq!(raw, data, "{level:?}");
        assert_eq!(kinds.len(), h as usize);
        // 기준 해제기로도 같은 결과가 나온다.
        let (filtered, _) = zlib_ref(&png.idat).expect("기준 zlib 해제");
        assert_eq!(unfilter(&filtered, png.row_bytes(), png.bpp()).0, data);
        sizes.push(bytes.len());
    }
    assert!(sizes[0] > data.len());
    // 잡음이 있는 사진류라도 필터와 Huffman만으로 원본의 65% 아래가 된다.
    assert!(sizes[1] < data.len() * 65 / 100, "fast {}", sizes[1]);
    assert!(sizes[2] < data.len() * 65 / 100, "default {}", sizes[2]);
    // 필터가 없으면 훨씬 크다.
    let plain = encode_gray8(
        w,
        h,
        &data,
        &PngOptions {
            level: Level::Default,
            filter: PngFilter::None,
        },
    )
    .expect("인코딩");
    assert!(plain.len() > sizes[2] * 12 / 10);
}

#[test]
fn boundary_mask_becomes_tiny_as_one_bit_indexed() {
    let (w, h) = (1024usize, 768usize);
    let mask = synth::boundary_mask(w, h, 96, 2026);
    let boundary = mask.iter().filter(|&&m| m != 0).count();
    assert!(boundary > 10_000, "경계 화소 {boundary}개");
    // 0번 색(바탕)은 투명, 1번 색(경계)은 불투명한 빨강.
    let palette = [[0u8, 0, 0], [230, 40, 30]];
    let opt = PngOptions::default();
    let bytes = encode_indexed(w as u32, h as u32, &mask, &palette, &[0], &opt).expect("인코딩");
    let (png, raw, _) = decode(&bytes);
    check_structure(&png, w as u32, h as u32, 1, 3);
    assert_eq!(png.trns, [0]);
    assert_eq!(unpack_indices(&raw, w as u32, h as u32, 1), mask);
    // 경계 화소 하나에 1바이트가 채 들지 않고, 8비트 회색 원본의 3%에 못 미친다.
    assert!(
        bytes.len() < boundary,
        "{}바이트, 경계 화소 {boundary}개",
        bytes.len()
    );
    assert!(bytes.len() < w * h * 3 / 100, "{}바이트", bytes.len());
    // 같은 마스크를 8비트 회색으로 쓰면 더 크다.
    let gray = encode_gray8(w as u32, h as u32, &mask, &opt).expect("인코딩");
    assert!(
        gray.len() > bytes.len(),
        "회색 {} / 색인 {}",
        gray.len(),
        bytes.len()
    );
}

#[test]
fn full_size_boundary_masks_stay_around_a_hundred_kilobytes_or_less() {
    // 3072x2048 경계 마스크. 크기는 경계 화소 수에 달렸다: grain이 성기면(약 256화소, 경계 화소 5만여 개) 60KB쯤,
    // 촘촘하면(약 96화소, 경계 화소 14만여 개) 125KB쯤이다. 상한은 재어 본 값에 10%쯤 여유를 둔 것이다.
    let (w, h) = (3072usize, 2048usize);
    let palette = [[0u8, 0, 0], [230, 40, 30]];
    for (cell, max_default, max_fast) in
        [(256usize, 68_000usize, 72_000usize), (96, 136_000, 140_000)]
    {
        let mask = synth::boundary_mask(w, h, cell, 20_261_127);
        let boundary = mask.iter().filter(|&&m| m != 0).count();
        for (level, limit) in [(Level::Default, max_default), (Level::Fast, max_fast)] {
            let opt = PngOptions {
                level,
                filter: PngFilter::Adaptive,
            };
            let bytes =
                encode_indexed(w as u32, h as u32, &mask, &palette, &[0], &opt).expect("인코딩");
            println!(
                "grain 약 {cell}화소(경계 화소 {boundary}개) {level:?}: {} 바이트",
                bytes.len()
            );
            assert!(
                bytes.len() <= limit,
                "grain 약 {cell}화소 {level:?}: {} 바이트 > {limit}",
                bytes.len()
            );
            let (png, raw, kinds) = decode(&bytes);
            check_structure(&png, w as u32, h as u32, 1, 3);
            assert!(
                kinds.iter().all(|&k| k == 0),
                "색인 영상은 필터를 쓰지 않는다"
            );
            assert!(
                unpack_indices(&raw, w as u32, h as u32, 1) == mask,
                "되읽은 마스크가 다르다"
            );
        }
    }
}

#[test]
fn output_is_deterministic() {
    let data = synth::overlay_rgb(200, 150, 9);
    let opt = PngOptions {
        level: Level::Default,
        filter: PngFilter::Adaptive,
    };
    let first = encode_rgb8(200, 150, &data, &opt).expect("인코딩");
    for _ in 0..3 {
        assert_eq!(encode_rgb8(200, 150, &data, &opt).expect("인코딩"), first);
    }
    let handle = {
        let data = data.clone();
        std::thread::spawn(move || encode_rgb8(200, 150, &data, &opt))
    };
    assert_eq!(handle.join().expect("스레드").expect("인코딩"), first);
    let (png, raw, _) = decode(&first);
    check_structure(&png, 200, 150, 8, 2);
    assert_eq!(raw, data);
}

#[test]
fn default_options_are_default_level_and_adaptive_filter() {
    let opt = PngOptions::default();
    assert_eq!(opt.level, Level::Default);
    assert_eq!(opt.filter, PngFilter::Adaptive);
}
