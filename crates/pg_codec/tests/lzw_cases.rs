//! 손으로 만든 TIFF LZW 스트림으로 하는 검증: 코드 폭이 바뀌는 자리, ClearCode와 EOI, 방금 만들어질 번호를
//! 바로 쓰는 코드, 가득 찬 사전, 잘못된 코드, 오래된 방식 알아채기, 출력 상한.

mod common;

use common::build::{LzwOptions, MsbWriter, lzw_encode};
use common::{Kind, Rng, assert_matches_reference};
use pg_codec::CodecError;
use pg_codec::lzw::decode_tiff_lzw;

const CLEAR: u32 = 256;
const EOI: u32 = 257;

/// 9비트 코드들을 그대로 묶는다(사전이 511번에 못 미치는 짧은 스트림용).
fn pack9(codes: &[u32]) -> Vec<u8> {
    let mut w = MsbWriter::new();
    for &code in codes {
        w.put(code, 9);
    }
    w.finish()
}

fn is_corrupt(result: &Result<Vec<u8>, CodecError>) -> bool {
    matches!(result, Err(CodecError::Corrupt(_)))
}

/// 여러 상한으로 풀어 앞부분이 맞는지, 기준 구현과도 같은지 확인한다.
fn check_valid(stream: &[u8], expected: &[u8]) {
    let full = decode_tiff_lzw(stream, usize::MAX).expect("올바른 스트림");
    assert!(
        full == expected,
        "전체 출력이 다르다({} / {})",
        full.len(),
        expected.len()
    );
    let n = expected.len();
    let mut limits: Vec<usize> = if n <= 600 {
        (0..=n + 2).collect()
    } else {
        let mut v: Vec<usize> = (0..40).collect();
        v.extend((n - 300..=n + 2).step_by(11));
        v.extend([
            n / 3,
            n / 2,
            n - 17,
            n - 16,
            n - 15,
            n - 1,
            n,
            n + 1,
            n + 16,
            n + 17,
        ]);
        v
    };
    limits.sort_unstable();
    limits.dedup();
    for limit in limits {
        let out = decode_tiff_lzw(stream, limit).expect("상한을 준 올바른 스트림");
        assert!(
            out == expected[..limit.min(n)],
            "상한 {limit}: 앞부분이 다르다"
        );
        assert!(
            out.capacity() <= limit,
            "상한 {limit}: 용량 {}",
            out.capacity()
        );
        assert_matches_reference(Kind::Lzw, stream, limit, "기준 구현 비교");
    }
}

#[test]
fn tiff_specification_example() {
    // TIFF 6.0 명세의 예: 7 7 7 8 8 7 7 6 6 -> 256 7 258 8 8 258 6 6 257.
    let stream = pack9(&[CLEAR, 7, 258, 8, 8, 258, 6, 6, EOI]);
    check_valid(&stream, &[7, 7, 7, 8, 8, 7, 7, 6, 6]);
    // 9비트 코드 9개 = 81비트 = 11바이트. 첫 바이트는 0x80(ClearCode의 위쪽 8비트).
    assert_eq!(stream.len(), 11);
    assert_eq!(stream[0], 0x80);
}

#[test]
fn empty_and_tiny_inputs() {
    assert_eq!(decode_tiff_lzw(&[], 100).unwrap(), b"");
    // 코드 하나(9비트)가 안 되는 입력은 아무것도 내지 않는다.
    assert_eq!(decode_tiff_lzw(&[0x80], 100).unwrap(), b"");
    assert_eq!(decode_tiff_lzw(&pack9(&[CLEAR, EOI]), 100).unwrap(), b"");
    assert_eq!(decode_tiff_lzw(&pack9(&[EOI]), 100).unwrap(), b"");
    assert_eq!(decode_tiff_lzw(&pack9(&[CLEAR]), 100).unwrap(), b"");
    assert_eq!(
        decode_tiff_lzw(&pack9(&[CLEAR, 65, EOI]), 100).unwrap(),
        b"A"
    );
    assert_eq!(decode_tiff_lzw(&pack9(&[CLEAR, 65, EOI]), 0).unwrap(), b"");
}

#[test]
fn code_that_is_about_to_be_defined() {
    // 방금 만들어질 번호를 바로 쓰는 코드: 앞 문자열 + 그 첫 글자.
    check_valid(&pack9(&[CLEAR, 65, 258, EOI]), b"AAA");
    check_valid(&pack9(&[CLEAR, 65, 258, 259, 260, EOI]), b"AAAAAAAAAA");
    check_valid(&pack9(&[CLEAR, 65, 66, 258, 260, EOI]), b"ABABABA");
    // 같은 바이트가 길게 이어지는 자료는 이런 코드가 줄줄이 나온다(문자열 길이 1, 2, 3, ...).
    for n in [1usize, 2, 3, 10, 500, 5000, 300_000] {
        let data = vec![0x33u8; n];
        check_valid(&lzw_encode(&data, LzwOptions::STANDARD), &data);
    }
}

#[test]
fn clear_and_end_codes() {
    // 연달아 오는 ClearCode, ClearCode 바로 뒤의 EOI.
    check_valid(
        &pack9(&[CLEAR, CLEAR, CLEAR, 65, 66, CLEAR, CLEAR, 67, 258, EOI]),
        b"ABCCC",
    );
    check_valid(&pack9(&[CLEAR, 65, 66, CLEAR, EOI]), b"AB");
    // ClearCode 뒤에는 사전이 비므로 258번은 다시 "방금 만들어질 번호"가 된다.
    check_valid(
        &pack9(&[CLEAR, 65, 66, 258, CLEAR, 67, 258, EOI]),
        b"ABABCCC",
    );
    // EOI 뒤의 내용은 보지 않는다.
    let mut stream = pack9(&[CLEAR, 65, 66, EOI]);
    stream.extend_from_slice(&[0xFF, 0xFF, 0x12, 0x34, 0x00]);
    check_valid(&stream, b"AB");
}

#[test]
fn stream_without_leading_clear_code() {
    // ClearCode 없이 시작해도 빈 사전에서 시작한 것으로 보고 푼다.
    check_valid(&pack9(&[65, 66, 258, EOI]), b"ABAB");
    let data: Vec<u8> = (0..4000u32).map(|i| 2 + (i * 7 % 250) as u8).collect();
    let options = LzwOptions {
        initial_clear: false,
        ..LzwOptions::STANDARD
    };
    check_valid(&lzw_encode(&data, options), &data);
    // 다만 첫 코드가 글자가 아니면 손상이다.
    assert!(is_corrupt(&decode_tiff_lzw(&pack9(&[258, 65, EOI]), 100)));
    assert!(is_corrupt(&decode_tiff_lzw(&pack9(&[300, 65, EOI]), 100)));
}

#[test]
fn stream_without_end_code() {
    // EOI 없이 입력이 끝나면 그때까지 푼 것이 Ok로 나온다.
    check_valid(&pack9(&[CLEAR, 65, 66, 258]), b"ABAB");
    let mut rng = Rng::new(11);
    for n in [1usize, 2, 100, 253, 254, 255, 256, 3000, 20_000] {
        let data: Vec<u8> = (0..n).map(|_| (rng.below(7) * 31) as u8).collect();
        let options = LzwOptions {
            eoi: false,
            ..LzwOptions::STANDARD
        };
        check_valid(&lzw_encode(&data, options), &data);
    }
}

#[test]
fn undefined_codes_are_corrupt() {
    // 사전에 없는 번호(다음에 만들어질 번호보다 큰 것).
    assert!(is_corrupt(&decode_tiff_lzw(
        &pack9(&[CLEAR, 65, 259, EOI]),
        100
    )));
    assert!(is_corrupt(&decode_tiff_lzw(
        &pack9(&[CLEAR, 65, 66, 67, 261, EOI]),
        100
    )));
    assert!(is_corrupt(&decode_tiff_lzw(&pack9(&[CLEAR, 65, 511]), 100)));
    // ClearCode 바로 뒤에는 글자만 올 수 있다(사전이 비었으므로 258도 안 된다).
    assert!(is_corrupt(&decode_tiff_lzw(
        &pack9(&[CLEAR, 258, EOI]),
        100
    )));
    assert!(is_corrupt(&decode_tiff_lzw(
        &pack9(&[CLEAR, 65, 66, CLEAR, 258, EOI]),
        100
    )));
    // 그 잘못된 코드에 이르기 전에 상한에 닿으면 Ok.
    assert_eq!(
        decode_tiff_lzw(&pack9(&[CLEAR, 65, 259, EOI]), 1).unwrap(),
        b"A"
    );
    assert_eq!(
        decode_tiff_lzw(&pack9(&[CLEAR, 65, 66, 67, 261, EOI]), 3).unwrap(),
        b"ABC"
    );
    for codes in [
        vec![CLEAR, 65, 259, EOI],
        vec![CLEAR, 258, EOI],
        vec![CLEAR, 65, 66, CLEAR, 258, EOI],
        vec![300],
    ] {
        let stream = pack9(&codes);
        for limit in 0..5 {
            assert_matches_reference(Kind::Lzw, &stream, limit, "잘못된 코드");
        }
    }
}

#[test]
fn old_style_lzw_is_reported_clearly() {
    // TIFF 5.0 이전 방식은 코드를 낮은 비트부터 묶는다. 그 스트림은 0x00, 0x01(ClearCode 256)로 시작한다.
    let mut old = vec![0x00u8, 0x01];
    old.extend_from_slice(&[0x41, 0x04, 0x0C]);
    let err = decode_tiff_lzw(&old, 100).unwrap_err();
    match &err {
        CodecError::Corrupt(why) => {
            assert!(why.contains("오래된 LZW 방식은 지원하지 않습니다"), "{why}")
        }
        other => panic!("Corrupt여야 한다: {other:?}"),
    }
    assert!(err.to_string().contains("오래된 LZW"));
    // 둘째 바이트의 가장 낮은 비트가 1이면 모두 해당한다.
    assert!(is_corrupt(&decode_tiff_lzw(&[0x00, 0xFF, 0x00], 100)));
    assert!(is_corrupt(&decode_tiff_lzw(&[0x00, 0x03], 100)));
    // 첫 바이트가 0x00이어도 둘째 바이트의 가장 낮은 비트가 0이면 지금 방식으로 푼다(글자 0으로 시작하는 스트림).
    let stream = pack9(&[0, 2, 258, EOI]);
    assert_eq!(stream[0], 0x00);
    assert_eq!(stream[1] & 1, 0);
    assert_eq!(decode_tiff_lzw(&stream, 100).unwrap(), [0, 2, 0, 2]);
    // 한 바이트뿐이면 판단하지 않는다.
    assert_eq!(decode_tiff_lzw(&[0x00], 100).unwrap(), b"");
    // 출력 상한이 0이면 입력을 보지 않는다.
    assert_eq!(decode_tiff_lzw(&old, 0).unwrap(), b"");
}

/// 여러 성질의 자료.
fn sample_data(rng: &mut Rng, kind: usize, n: usize) -> Vec<u8> {
    match kind {
        // 압축이 안 되는 잡음.
        0 => rng.bytes(n),
        // 글자 종류가 적은 자료(문자열이 길게 자란다).
        1 => (0..n).map(|_| b"ACGT"[rng.below(4)]).collect(),
        // 긴 런과 짧은 런이 섞인 자료.
        2 => {
            let mut data = Vec::with_capacity(n);
            while data.len() < n {
                let byte = rng.byte();
                let run = if rng.below(4) == 0 {
                    1 + rng.below(700)
                } else {
                    1 + rng.below(4)
                };
                data.extend(std::iter::repeat_n(byte, run.min(n - data.len())));
            }
            data
        }
        // 부드럽게 변하는 값 + 약한 잡음(영상 줄과 비슷하다).
        3 => (0..n)
            .map(|i| (128.0 + 90.0 * (i as f64 / 40.0).sin()) as u8 + rng.below(3) as u8)
            .collect(),
        // 주기가 긴 반복.
        _ => {
            let period = rng.some_bytes(50, 400);
            (0..n).map(|i| period[i % period.len()]).collect()
        }
    }
}

#[test]
fn round_trips_through_the_test_encoder() {
    // 시험용 부호기(libtiff와 같은 시점에 폭을 늘린다)로 만든 스트림을 풀면 원문이 나와야 한다.
    let mut rng = Rng::new(0x1234);
    for kind in 0..5 {
        for n in [
            1usize, 2, 3, 100, 253, 254, 255, 600, 766, 1790, 3836, 3837, 9000, 70_000,
        ] {
            let data = sample_data(&mut rng, kind, n);
            let stream = lzw_encode(&data, LzwOptions::STANDARD);
            let out = decode_tiff_lzw(&stream, usize::MAX)
                .unwrap_or_else(|err| panic!("자료 {kind}, 길이 {n}: {err}"));
            assert!(out == data, "자료 {kind}, 길이 {n}");
            let out = decode_tiff_lzw(&stream, n).unwrap();
            assert!(out == data, "자료 {kind}, 길이 {n}, 꼭 맞는 상한");
            assert_matches_reference(Kind::Lzw, &stream, n + 5, "부호기로 만든 스트림");
        }
    }
}

#[test]
fn every_length_around_the_width_changes() {
    // 코드 폭이 9 -> 10 -> 11 -> 12비트로 바뀌는 자리와 사전이 차서 ClearCode가 나오는 자리 근처에서
    // 스트림이 끝나도록 모든 길이를 해 본다(끝의 EOI가 어느 폭으로 쓰이는지가 걸린 자리다).
    // 압축이 안 되는 자료는 바이트 하나가 거의 코드 하나다.
    let mut rng = Rng::new(0xED6E);
    let source = rng.bytes(4200);
    for (lo, hi) in [(240usize, 270usize), (750, 790), (1770, 1810), (3820, 3860)] {
        for n in lo..=hi {
            for eoi in [true, false] {
                let options = LzwOptions {
                    eoi,
                    ..LzwOptions::STANDARD
                };
                let stream = lzw_encode(&source[..n], options);
                let out = decode_tiff_lzw(&stream, usize::MAX)
                    .unwrap_or_else(|err| panic!("길이 {n}, EOI {eoi}: {err}"));
                assert!(out == source[..n], "길이 {n}, EOI {eoi}");
                assert_matches_reference(Kind::Lzw, &stream, n + 3, "폭이 바뀌는 자리");
            }
        }
    }
}

#[test]
fn full_table_without_clear_code_keeps_decoding() {
    // 사전이 가득 찬 뒤에 ClearCode 없이 12비트 코드가 계속 오는 스트림(일부 부호기가 이렇게 쓴다).
    // 사전에 더 넣지 않고 계속 풀어야 한다.
    let mut rng = Rng::new(0xF011);
    let options = LzwOptions {
        clear_when_full: false,
        ..LzwOptions::STANDARD
    };
    for kind in 0..5 {
        let data = sample_data(&mut rng, kind, 120_000);
        let stream = lzw_encode(&data, options);
        check_valid(&stream, &data);
    }
    // EOI도 ClearCode도 없이.
    let data = sample_data(&mut rng, 0, 50_000);
    let options = LzwOptions {
        initial_clear: true,
        clear_when_full: false,
        eoi: false,
    };
    check_valid(&lzw_encode(&data, options), &data);
}

#[test]
fn highly_compressible_input_grows_the_buffer() {
    // 처음 잡는 버퍼(입력의 4배 + 4096)보다 훨씬 많이 풀리는 입력.
    let data = vec![0u8; 2_000_000];
    let stream = lzw_encode(&data, LzwOptions::STANDARD);
    assert!(stream.len() * 100 < data.len());
    let out = decode_tiff_lzw(&stream, usize::MAX).unwrap();
    assert!(out == data);
    assert!(
        out.capacity() <= data.len() * 2 + 64,
        "용량 {}",
        out.capacity()
    );
    for limit in [
        1usize,
        4095,
        4096,
        4097,
        123_456,
        data.len() - 1,
        data.len(),
    ] {
        let out = decode_tiff_lzw(&stream, limit).unwrap();
        assert_eq!(out.len(), limit);
        assert!(out.capacity() <= limit);
    }
}

#[test]
fn truncated_streams_give_a_prefix() {
    // LZW는 어디서 잘려도(코드 중간이라도) 그때까지 푼 것이 Ok로 나온다. 호출자가 길이로 판단한다.
    let mut rng = Rng::new(0x7256);
    let data = sample_data(&mut rng, 3, 6000);
    let stream = lzw_encode(&data, LzwOptions::STANDARD);
    let mut last_len = 0;
    for cut in 0..stream.len() {
        let out = decode_tiff_lzw(&stream[..cut], usize::MAX)
            .unwrap_or_else(|err| panic!("{cut}바이트에서 자름: {err}"));
        assert!(
            out.len() <= data.len() && out == data[..out.len()],
            "{cut}바이트에서 자름"
        );
        assert!(out.len() >= last_len, "입력이 늘면 출력이 줄지 않는다");
        last_len = out.len();
    }
    assert!(last_len > data.len() - 200);
}
