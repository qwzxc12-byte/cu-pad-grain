//! deflate·zlib 압축 시험: 모든 수준에서 `pg_codec`의 inflate와 기준 inflate 양쪽으로 왕복을 확인한다.

mod common;

use common::synth::{self, Rng};
use common::{inflate_ref, zlib_ref};
use pg_codec::checksum::adler32;
use pg_codec::inflate::{inflate_raw, zlib_decompress};
use pg_enc::deflate::{Level, deflate_raw, zlib_compress};

const LEVELS: [Level; 4] = [Level::Store, Level::Fast, Level::Default, Level::Best];

/// 값이 0~3뿐인 난수(압축은 되지만 긴 일치는 드문 자료).
fn low_entropy(n: usize, seed: u64) -> Vec<u8> {
    Rng::new(seed).bytes(n).iter().map(|b| b & 3).collect()
}

/// 작은 입력과 경계 길이, 성질이 서로 다른 자료들.
fn small_cases() -> Vec<(String, Vec<u8>)> {
    let mut cases: Vec<(String, Vec<u8>)> = vec![
        ("빈 입력".into(), Vec::new()),
        ("1바이트".into(), vec![0x5A]),
        ("2바이트".into(), vec![1, 2]),
        ("같은 3바이트".into(), vec![7; 3]),
        ("같은 4바이트".into(), vec![7; 4]),
        ("abc 반복".into(), b"abc".repeat(50)),
        ("모든 바이트 값".into(), (0..=255u8).collect()),
        (
            "모든 바이트 값 20번".into(),
            (0..=255u8).cycle().take(256 * 20).collect(),
        ),
    ];
    // 최대 일치 길이 258 둘레.
    for n in [257usize, 258, 259, 260, 261, 516, 517, 518, 519, 1000] {
        cases.push((format!("같은 바이트 {n}개"), vec![0xEE; n]));
    }
    // 주기가 짧은 반복(겹치는 복사)과 긴 반복.
    for period in [1usize, 2, 3, 4, 5, 7, 8, 9, 300, 1000] {
        let unit = Rng::new(period as u64).bytes(period);
        cases.push((
            format!("주기 {period} 반복"),
            unit.iter().copied().cycle().take(5000).collect(),
        ));
    }
    // 무압축 블록의 한계 65535 둘레: 압축되는 자료와 안 되는 자료.
    for n in [65_534usize, 65_535, 65_536, 65_537] {
        cases.push((format!("난수 {n}"), Rng::new(n as u64).bytes(n)));
        cases.push((format!("낮은 엔트로피 {n}"), low_entropy(n, n as u64)));
    }
    cases.push(("보고서 글 40KB".into(), synth::report_text(40_000, 1)));
    cases.push(("시트 XML 40KB".into(), synth::sheet_xml(40_000, 2)));
    cases.push(("사진류 96x64".into(), synth::photo(96, 64, 3)));
    // 성질이 바뀌는 자료: 난수 → 0 → 글 → 난수.
    let mut mixed = Rng::new(9).bytes(30_000);
    mixed.extend_from_slice(&[0u8; 30_000]);
    mixed.extend_from_slice(&synth::report_text(30_000, 4));
    mixed.extend_from_slice(&Rng::new(10).bytes(30_000));
    cases.push(("섞인 자료".into(), mixed));
    cases
}

/// 여러 블록에 걸치는 큰 자료들.
fn large_cases() -> Vec<(String, Vec<u8>)> {
    vec![
        ("난수 1MiB".into(), Rng::new(11).bytes(1 << 20)),
        ("같은 바이트 3MiB".into(), vec![0x41; 3 << 20]),
        ("보고서 글 600KB".into(), synth::report_text(600_000, 5)),
        ("시트 XML 600KB".into(), synth::sheet_xml(600_000, 6)),
        ("사진류 512x384".into(), synth::photo(512, 384, 7)),
        (
            "경계 마스크 512x384".into(),
            synth::boundary_mask(512, 384, 96, 8),
        ),
        ("낮은 엔트로피 300KB".into(), low_entropy(300_000, 12)),
    ]
}

/// 기준 inflate로 왕복을 확인하고 스트림에서 본 것을 돌려준다.
fn check_with_reference(name: &str, data: &[u8], level: Level) -> common::InflateStats {
    let raw = deflate_raw(data, level);
    let (back, stats) = inflate_ref(&raw).unwrap_or_else(|e| panic!("{name} {level:?}: {e}"));
    assert!(
        back == data,
        "{name} {level:?}: 기준 inflate로 푼 결과가 원문과 다르다"
    );
    assert_eq!(
        stats.consumed,
        raw.len(),
        "{name} {level:?}: 스트림 뒤에 남는 바이트"
    );
    assert!(stats.max_code_len <= 15);

    let z = zlib_compress(data, level);
    let (back, _) = zlib_ref(&z).unwrap_or_else(|e| panic!("{name} {level:?} zlib: {e}"));
    assert!(
        back == data,
        "{name} {level:?}: zlib 왕복 결과가 원문과 다르다"
    );
    // zlib 스트림은 머리 2바이트 + 같은 deflate 스트림 + Adler-32다.
    assert_eq!(&z[2..z.len() - 4], &raw[..], "{name} {level:?}");
    stats
}

/// `pg_codec`의 inflate로 왕복을 확인한다.
fn check_with_pg_codec(name: &str, data: &[u8], level: Level) {
    let raw = deflate_raw(data, level);
    let back = inflate_raw(&raw, data.len() + 1)
        .unwrap_or_else(|e| panic!("{name} {level:?}: inflate_raw 실패: {e}"));
    assert!(
        back == data,
        "{name} {level:?}: inflate_raw 결과가 원문과 다르다"
    );

    let z = zlib_compress(data, level);
    let back = zlib_decompress(&z, data.len() + 1)
        .unwrap_or_else(|e| panic!("{name} {level:?}: zlib_decompress 실패: {e}"));
    assert!(
        back == data,
        "{name} {level:?}: zlib_decompress 결과가 원문과 다르다"
    );
}

#[test]
fn small_inputs_roundtrip_through_reference_inflate() {
    for (name, data) in small_cases() {
        for level in LEVELS {
            check_with_reference(&name, &data, level);
        }
    }
}

#[test]
fn small_inputs_roundtrip_through_pg_codec_inflate() {
    for (name, data) in small_cases() {
        for level in LEVELS {
            check_with_pg_codec(&name, &data, level);
        }
    }
}

#[test]
fn large_inputs_roundtrip_through_reference_inflate() {
    for (name, data) in large_cases() {
        for level in LEVELS {
            check_with_reference(&name, &data, level);
        }
    }
}

#[test]
fn large_inputs_roundtrip_through_pg_codec_inflate() {
    for (name, data) in large_cases() {
        for level in LEVELS {
            check_with_pg_codec(&name, &data, level);
        }
    }
}

#[test]
fn every_length_up_to_600_roundtrips() {
    // 길이 0부터 차례로: 끝부분 처리(해시를 계산할 수 없는 마지막 몇 바이트, 미뤄 둔 글자)를 빠짐없이 지난다.
    let text = synth::report_text(600, 21);
    let runs: Vec<u8> = (0..600)
        .map(|i| if (i / 37) % 2 == 0 { 0 } else { 0xFF })
        .collect();
    let noise = low_entropy(600, 22);
    for n in 0..=600 {
        for source in [&text, &runs, &noise] {
            let data = &source[..n];
            for level in [Level::Fast, Level::Default, Level::Best] {
                let raw = deflate_raw(data, level);
                let (back, stats) = inflate_ref(&raw).unwrap_or_else(|e| panic!("길이 {n}: {e}"));
                assert_eq!(back, data, "길이 {n} {level:?}");
                assert_eq!(stats.consumed, raw.len());
                let back = inflate_raw(&raw, n + 1).unwrap_or_else(|e| panic!("길이 {n}: {e}"));
                assert_eq!(back, data, "길이 {n} {level:?} (pg_codec)");
            }
        }
    }
}

#[test]
fn random_seeds_roundtrip() {
    // 고정 시드로 만든 여러 모양의 자료: 길이, 글자 종류 수, 반복 정도를 바꿔 가며 확인한다.
    let mut rng = Rng::new(0xDEF1A7E);
    for round in 0..120 {
        let len = rng.below(70_000) as usize;
        let symbols = 1 + rng.below(256);
        let mut data = Vec::with_capacity(len);
        while data.len() < len {
            if !data.is_empty() && rng.below(100) < (round % 5) * 20 {
                // 앞에 나온 조각을 다시 붙인다(거리와 길이는 무작위).
                let dist = 1 + rng.below(data.len().min(40_000) as u32) as usize;
                let run = 1 + rng.below(400) as usize;
                for _ in 0..run {
                    if data.len() >= len {
                        break;
                    }
                    data.push(data[data.len() - dist]);
                }
            } else {
                data.push(rng.below(symbols) as u8);
            }
        }
        let level = [Level::Fast, Level::Default, Level::Best][round as usize % 3];
        check_with_reference(&format!("무작위 {round}"), &data, level);
        check_with_pg_codec(&format!("무작위 {round}"), &data, level);
    }
}

#[test]
fn output_is_deterministic_across_calls_and_threads() {
    let data = synth::report_text(200_000, 31);
    for level in LEVELS {
        let first = zlib_compress(&data, level);
        assert_eq!(first, zlib_compress(&data, level));
        let handles: Vec<_> = (0..4)
            .map(|_| {
                let data = data.clone();
                std::thread::spawn(move || zlib_compress(&data, level))
            })
            .collect();
        for handle in handles {
            assert_eq!(handle.join().expect("스레드"), first);
        }
    }
}

#[test]
fn incompressible_data_goes_to_stored_blocks_with_tiny_overhead() {
    let data = Rng::new(41).bytes(1 << 20);
    for level in LEVELS {
        let raw = deflate_raw(&data, level);
        let (_, stats) = inflate_ref(&raw).expect("난수");
        assert_eq!(
            stats.fixed + stats.dynamic,
            0,
            "{level:?}: 난수는 무압축 블록으로만 담겨야 한다"
        );
        assert!(stats.stored >= 16);
        // 늘어남이 0.1% 안쪽.
        let overhead = raw.len() - data.len();
        assert!(
            overhead * 1000 < data.len(),
            "{level:?}: {overhead}바이트 늘었다"
        );
        let z = zlib_compress(&data, level);
        assert!((z.len() - data.len()) * 1000 < data.len());
    }
    // 무압축 수준은 65535바이트마다 5바이트만 늘어난다.
    let raw = deflate_raw(&data, Level::Store);
    assert_eq!(raw.len(), data.len() + 5 * data.len().div_ceil(65_535));
}

#[test]
fn long_runs_use_maximum_length_matches() {
    let data = vec![0x41u8; 3 << 20];
    for level in [Level::Fast, Level::Default, Level::Best] {
        let raw = deflate_raw(&data, level);
        let (_, stats) = inflate_ref(&raw).expect("같은 바이트");
        assert_eq!(stats.max_length, 258);
        assert_eq!(stats.stored, 0);
        // 258바이트가 몇 비트로 줄어든다.
        assert!(
            raw.len() < data.len() / 200,
            "{level:?}: {}바이트",
            raw.len()
        );
    }
}

#[test]
fn matches_reach_the_full_32k_window_but_not_beyond() {
    // 조각 A, 그 뒤에 서로 닮지 않은 채움, 다시 조각 A. 두 A의 거리가 꼭 32768이면 일치로 잡혀야 하고,
    // 32769이면 창 밖이라 잡히면 안 된다.
    for (gap, reachable) in [(32_768usize, true), (32_769, false)] {
        let piece = Rng::new(51).bytes(200);
        let mut data = piece.clone();
        data.extend_from_slice(&Rng::new(52).bytes(gap - piece.len()));
        data.extend_from_slice(&piece);
        for level in [Level::Fast, Level::Default, Level::Best] {
            let raw = deflate_raw(&data, level);
            let (back, stats) = inflate_ref(&raw).expect("창 시험");
            assert_eq!(back, data);
            assert_eq!(inflate_raw(&raw, data.len() + 1).expect("pg_codec"), data);
            if reachable {
                assert_eq!(stats.max_distance, 32_768, "{level:?}");
                // 난수 구간에서는 탐색을 듬성듬성 하므로 일치가 조각의 첫 바이트부터 잡히지 않을 수 있다.
                assert!(
                    stats.max_length >= 150,
                    "{level:?}: 길이 {}",
                    stats.max_length
                );
            } else {
                assert!(stats.max_distance < 32_768, "{level:?}");
                assert!(
                    stats.max_length < 16,
                    "{level:?}: 길이 {}",
                    stats.max_length
                );
            }
        }
    }
}

#[test]
fn levels_trade_speed_for_size_on_text() {
    for data in [
        synth::report_text(600_000, 61),
        synth::sheet_xml(600_000, 62),
    ] {
        let store = deflate_raw(&data, Level::Store).len();
        let fast = deflate_raw(&data, Level::Fast).len();
        let default = deflate_raw(&data, Level::Default).len();
        let best = deflate_raw(&data, Level::Best).len();
        assert!(store > data.len());
        assert!(fast < data.len() / 3, "fast {fast}");
        assert!(default < fast, "default {default} / fast {fast}");
        assert!(
            best <= default + default / 100,
            "best {best} / default {default}"
        );
        // 글과 XML은 동적 Huffman 블록으로 담긴다.
        let (_, stats) = inflate_ref(&deflate_raw(&data, Level::Default)).expect("글");
        assert!(stats.dynamic >= 1 && stats.stored == 0);
        assert!(stats.matches > 1000);
    }
}

#[test]
fn noisy_image_residuals_are_not_bloated_by_short_matches() {
    // 사진류 영상의 위 화소와의 차(PNG Up 필터와 같은 것)는 글자만으로 담는 편이 작다.
    // 일치를 쓸지 비용으로 판단하므로, Huffman만 쓴 크기(글자 엔트로피 어림)의 102%를 넘지 않아야 한다.
    let (w, h) = (512usize, 384usize);
    let photo = synth::photo(w, h, 71);
    let mut residual = photo.clone();
    for y in (1..h).rev() {
        for x in 0..w {
            residual[y * w + x] = photo[y * w + x].wrapping_sub(photo[(y - 1) * w + x]);
        }
    }
    let mut hist = [0u64; 256];
    for &b in &residual {
        hist[usize::from(b)] += 1;
    }
    let total = residual.len() as f64;
    let entropy_bits: f64 = hist
        .iter()
        .filter(|&&c| c > 0)
        .map(|&c| c as f64 * (total / c as f64).log2())
        .sum();
    let entropy_bytes = (entropy_bits / 8.0) as usize;
    for level in [Level::Fast, Level::Default, Level::Best] {
        let raw = deflate_raw(&residual, level);
        assert!(
            raw.len() < entropy_bytes + entropy_bytes / 50 + 600,
            "{level:?}: {}바이트, 글자 엔트로피 {entropy_bytes}바이트",
            raw.len()
        );
        assert_eq!(
            inflate_raw(&raw, residual.len() + 1).expect("pg_codec"),
            residual
        );
    }
}

#[test]
fn zlib_wrapper_has_valid_header_and_checksum() {
    let data = synth::report_text(10_000, 81);
    for (level, flevel) in [
        (Level::Store, 0u8),
        (Level::Fast, 0),
        (Level::Default, 2),
        (Level::Best, 3),
    ] {
        let z = zlib_compress(&data, level);
        assert_eq!(z[0], 0x78, "방식 8, 창 32KiB");
        assert_eq!(z[1] >> 6, flevel);
        assert_eq!(z[1] & 0x20, 0, "사전 없음");
        assert_eq!((u32::from(z[0]) * 256 + u32::from(z[1])) % 31, 0);
        let tail = &z[z.len() - 4..];
        assert_eq!(
            u32::from_be_bytes([tail[0], tail[1], tail[2], tail[3]]),
            adler32(&data)
        );
    }
}

#[test]
fn store_level_emits_only_stored_blocks() {
    for n in [0usize, 1, 65_535, 65_536, 200_000] {
        let data = synth::report_text(n, 91);
        let raw = deflate_raw(&data, Level::Store);
        let (back, stats) = inflate_ref(&raw).expect("무압축");
        assert_eq!(back, data);
        assert_eq!(stats.fixed + stats.dynamic, 0);
        assert_eq!(stats.stored, n.div_ceil(65_535).max(1));
        assert_eq!(raw.len(), n + 5 * stats.stored);
    }
}
