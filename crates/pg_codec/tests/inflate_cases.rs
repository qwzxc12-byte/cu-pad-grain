//! 손으로 만든 DEFLATE·zlib 스트림으로 하는 검증: 블록 종류, 잘못된 코드 길이 집합, 쓰이지 않는 기호,
//! 출력 시작 이전을 가리키는 거리, 겹치는 복사, 긴 코드(보조 표), 출력 상한, zlib 머리말과 Adler-32.

mod common;

use common::build::{
    BitWriter, Token, canonical_codes, distance_range, dynamic_block, dynamic_header, expand,
    fixed_block, fixed_litlen_lens, length_range, length_symbol, random_complete_lens,
    stored_block, write_tokens, zlib_wrap,
};
use common::{Kind, Rng, assert_matches_reference};
use pg_codec::CodecError;
use pg_codec::inflate::{inflate_raw, zlib_decompress};

fn is_corrupt<T: std::fmt::Debug>(result: &Result<T, CodecError>) -> bool {
    matches!(result, Err(CodecError::Corrupt(_)))
}

/// 올바른 스트림을 여러 상한으로 풀어 기대 출력의 앞부분이 나오는지, 기준 구현과도 같은지 확인한다.
fn check_valid(deflate: &[u8], expected: &[u8]) {
    let full = inflate_raw(deflate, usize::MAX).expect("올바른 스트림");
    assert!(
        full == expected,
        "전체 출력이 다르다({} / {})",
        full.len(),
        expected.len()
    );
    let n = expected.len();
    let mut limits: Vec<usize> = if n <= 700 {
        (0..=n + 2).collect()
    } else {
        let mut v: Vec<usize> = (0..300).collect();
        v.extend((n - 600..=n + 2).step_by(7));
        v.extend([n / 2, n / 3, n - 293, n - 292, n - 291, n - 1, n, n + 1]);
        v
    };
    limits.sort_unstable();
    limits.dedup();
    let zlib = zlib_wrap(deflate, expected);
    for limit in limits {
        let out = inflate_raw(deflate, limit).expect("상한을 준 올바른 스트림");
        assert!(
            out == expected[..limit.min(n)],
            "상한 {limit}: 앞부분이 다르다"
        );
        assert!(
            out.capacity() <= limit,
            "상한 {limit}: 용량 {}",
            out.capacity()
        );
        let out = zlib_decompress(&zlib, limit).expect("상한을 준 올바른 zlib 스트림");
        assert!(
            out == expected[..limit.min(n)],
            "zlib 상한 {limit}: 앞부분이 다르다"
        );
        assert_matches_reference(Kind::Deflate, deflate, limit, "기준 구현 비교");
        assert_matches_reference(Kind::Zlib, &zlib, limit, "기준 구현 비교(zlib)");
    }
}

fn lits(data: &[u8]) -> Vec<Token> {
    data.iter().map(|&b| Token::Lit(b)).collect()
}

// --------------------------------------------------------------------------
// stored 블록, 블록 종류
// --------------------------------------------------------------------------

#[test]
fn known_tiny_streams() {
    // zlib.compress(b"a")와 raw deflate의 실제 바이트.
    assert_eq!(inflate_raw(&[0x4B, 0x04, 0x00], 100).unwrap(), b"a");
    assert_eq!(
        zlib_decompress(&[0x78, 0x9C, 0x4B, 0x04, 0x00, 0x00, 0x62, 0x00, 0x62], 100).unwrap(),
        b"a"
    );
    // 빈 스트림.
    assert_eq!(inflate_raw(&[0x03, 0x00], 100).unwrap(), b"");
    assert_eq!(
        zlib_decompress(&[0x78, 0x9C, 0x03, 0x00, 0x00, 0x00, 0x00, 0x01], 100).unwrap(),
        b""
    );
    // 길이 0인 stored 블록.
    assert_eq!(
        inflate_raw(&[0x01, 0x00, 0x00, 0xFF, 0xFF], 100).unwrap(),
        b""
    );
    // 입력이 아예 없으면 입력이 모자란 것이다.
    assert_eq!(inflate_raw(&[], 100), Err(CodecError::Truncated));
    assert_eq!(zlib_decompress(&[], 100), Err(CodecError::Truncated));
    assert_eq!(zlib_decompress(&[0x78], 100), Err(CodecError::Truncated));
    assert_eq!(
        zlib_decompress(&[0x78, 0x9C], 100),
        Err(CodecError::Truncated)
    );
}

#[test]
fn stored_blocks_of_awkward_sizes() {
    let mut rng = Rng::new(1);
    for sizes in [
        vec![0usize],
        vec![1],
        vec![5, 0, 7],
        vec![65535],
        vec![65535, 65535, 3],
        vec![0, 0, 0, 1, 0],
        vec![300, 4000, 291, 292, 293],
    ] {
        let mut w = BitWriter::new();
        let mut expected = Vec::new();
        for (i, &size) in sizes.iter().enumerate() {
            let data = rng.bytes(size);
            stored_block(&mut w, &data, i + 1 == sizes.len());
            expected.extend_from_slice(&data);
        }
        check_valid(&w.finish(), &expected);
    }
}

#[test]
fn stored_block_after_unaligned_bits() {
    // 고정 Huffman 블록이 바이트 중간에서 끝난 뒤에 오는 stored 블록은 다음 바이트 경계에서 시작한다.
    for literal_count in 0..12 {
        let head: Vec<u8> = (0..literal_count).map(|i| b'a' + i as u8).collect();
        let mut w = BitWriter::new();
        fixed_block(&mut w, &lits(&head), false);
        stored_block(&mut w, b"STORED", false);
        fixed_block(&mut w, &lits(b"tail"), true);
        let mut expected = head.clone();
        expected.extend_from_slice(b"STOREDtail");
        check_valid(&w.finish(), &expected);
    }
}

#[test]
fn stored_block_length_check() {
    // LEN과 NLEN이 서로 보수가 아니면 손상.
    let bad = [0x01, 0x05, 0x00, 0xFA, 0xFE, b'h', b'e', b'l', b'l', b'o'];
    assert!(is_corrupt(&inflate_raw(&bad, 100)));
    let good = [0x01, 0x05, 0x00, 0xFA, 0xFF, b'h', b'e', b'l', b'l', b'o'];
    assert_eq!(inflate_raw(&good, 100).unwrap(), b"hello");
    // LEN·NLEN이나 내용이 다 오지 않았으면 입력이 모자란 것.
    for cut in 0..good.len() {
        assert_eq!(
            inflate_raw(&good[..cut], 100),
            Err(CodecError::Truncated),
            "{cut}"
        );
    }
    // 4바이트가 다 와야 길이 검사를 한다(3바이트만 있으면 손상이 아니라 모자람).
    assert_eq!(inflate_raw(&bad[..4], 100), Err(CodecError::Truncated));
    assert!(is_corrupt(&inflate_raw(&bad[..5], 100)));
}

#[test]
fn stored_block_and_the_output_limit() {
    let good = [0x01, 0x05, 0x00, 0xFA, 0xFF, b'h', b'e', b'l', b'l', b'o'];
    for limit in 0..=7 {
        assert_eq!(
            inflate_raw(&good, limit).unwrap(),
            &b"hello"[..limit.min(5)]
        );
    }
    // 내용이 3바이트만 왔다. 상한이 3 이하이면 상한에서 멈춘 것이므로 Ok, 넘으면 입력이 모자란 것.
    let short = &good[..8];
    assert_eq!(inflate_raw(short, 3).unwrap(), b"hel");
    assert_eq!(inflate_raw(short, 2).unwrap(), b"he");
    assert_eq!(inflate_raw(short, 4), Err(CodecError::Truncated));
    assert_eq!(inflate_raw(short, usize::MAX), Err(CodecError::Truncated));
}

#[test]
fn reserved_block_type_is_corrupt() {
    // BFINAL=1, BTYPE=3.
    assert!(is_corrupt(&inflate_raw(&[0x07, 0x00, 0x00], 100)));
    assert!(is_corrupt(&inflate_raw(&[0x06, 0x00, 0x00], 100)));
    // 올바른 블록 뒤에 오는 경우.
    let mut w = BitWriter::new();
    fixed_block(&mut w, &lits(b"ok"), false);
    w.bits(1, 1);
    w.bits(3, 2);
    w.bits(0, 16);
    assert!(is_corrupt(&inflate_raw(&w.finish(), 100)));
}

#[test]
fn many_blocks_of_mixed_types() {
    let mut rng = Rng::new(7);
    let mut w = BitWriter::new();
    let mut expected: Vec<u8> = Vec::new();
    for round in 0..60 {
        match round % 3 {
            0 => {
                let data = rng.some_bytes(0, 40);
                stored_block(&mut w, &data, false);
                expected.extend_from_slice(&data);
            }
            1 => {
                let mut tokens = lits(&rng.some_bytes(1, 30));
                if !expected.is_empty() {
                    tokens.push(Token::Match {
                        len: 3 + rng.below(256),
                        dist: 1 + rng.below(expected.len().min(32768)),
                    });
                }
                fixed_block(&mut w, &tokens, false);
                // 앞 블록들의 출력에 이어서 풀리므로 전체를 다시 전개한다.
                let mut joined = lits(&expected);
                joined.extend_from_slice(&tokens);
                expected = expand(&joined);
            }
            _ => {
                let lit_lens = random_complete_lens(&mut rng, 286, 286, 15, &[256]);
                let dist_lens = random_complete_lens(&mut rng, 30, 30, 15, &[]);
                let mut tokens = lits(&rng.some_bytes(1, 50));
                if !expected.is_empty() {
                    tokens.push(Token::Match {
                        len: 3 + rng.below(256),
                        dist: 1 + rng.below(expected.len().min(32768)),
                    });
                }
                dynamic_block(&mut w, &tokens, &lit_lens, &dist_lens, false);
                let mut joined = lits(&expected);
                joined.extend_from_slice(&tokens);
                expected = expand(&joined);
            }
        }
    }
    fixed_block(&mut w, &[], true);
    assert!(expected.len() > 2000);
    check_valid(&w.finish(), &expected);
}

// --------------------------------------------------------------------------
// 고정 Huffman 블록
// --------------------------------------------------------------------------

#[test]
fn fixed_block_every_literal_and_length() {
    // 모든 바이트값(8비트 코드와 9비트 코드), 그리고 모든 복사 길이 3..=258.
    let mut tokens: Vec<Token> = (0..=255u8).map(Token::Lit).collect();
    for len in 3..=258 {
        tokens.push(Token::Match {
            len,
            dist: 1 + (len * 7) % 256,
        });
        tokens.push(Token::Lit((len % 251) as u8));
    }
    let mut w = BitWriter::new();
    fixed_block(&mut w, &tokens, true);
    check_valid(&w.finish(), &expand(&tokens));
}

#[test]
fn fixed_block_every_distance_code() {
    // 거리 기호 0..=29를 모두, 덧붙은 비트의 양 끝값으로 쓴다(최대 거리 32768 포함).
    let mut rng = Rng::new(3);
    let mut tokens = lits(&rng.bytes(33000));
    let bases = [
        1usize, 2, 3, 4, 5, 7, 9, 13, 17, 25, 33, 49, 65, 97, 129, 193, 257, 385, 513, 769, 1025,
        1537, 2049, 3073, 4097, 6145, 8193, 12289, 16385, 24577, 32769,
    ];
    for pair in bases.windows(2) {
        for dist in [pair[0], pair[1] - 1] {
            tokens.push(Token::Match {
                len: 3 + dist % 50,
                dist,
            });
            tokens.push(Token::Lit(dist as u8));
        }
    }
    let mut w = BitWriter::new();
    fixed_block(&mut w, &tokens, true);
    check_valid(&w.finish(), &expand(&tokens));
}

#[test]
fn overlapping_copies_of_every_distance_and_length() {
    // 거리가 길이보다 짧은 복사(앞에서 막 쓴 것을 되풀이)는 틀리기 쉽다. 작은 거리와 모든 길이를 다 해 본다.
    // 뒤에 리터럴을 넉넉히 붙여 빠른 경로로도 지나가고, 상한을 꼭 맞게 줘서 느린 경로로도 지나간다.
    let prefix: Vec<u8> = (0..70u8)
        .map(|i| i.wrapping_mul(37).wrapping_add(11))
        .collect();
    let tail: Vec<u8> = (0..40u8).map(|i| 200 - i).collect();
    for dist in (1..=40).chain([47, 63, 64, 65, 70]) {
        for len in 3..=258 {
            let mut tokens = lits(&prefix);
            tokens.push(Token::Match { len, dist });
            tokens.extend(lits(&tail));
            let expected = expand(&tokens);
            let mut w = BitWriter::new();
            fixed_block(&mut w, &tokens, true);
            let stream = w.finish();
            // 넉넉한 상한: 복사가 빠른 경로에서 일어난다.
            let out = inflate_raw(&stream, usize::MAX).unwrap();
            assert!(out == expected, "거리 {dist}, 길이 {len}: 넉넉한 상한");
            // 꼭 맞는 상한: 끝 근처는 느린 경로다.
            let out = inflate_raw(&stream, expected.len()).unwrap();
            assert!(out == expected, "거리 {dist}, 길이 {len}: 꼭 맞는 상한");
            // 복사 도중에 상한에 걸린다.
            let cut = prefix.len() + len / 2;
            let out = inflate_raw(&stream, cut).unwrap();
            assert!(
                out == expected[..cut],
                "거리 {dist}, 길이 {len}: 복사 도중 상한"
            );
            // 복사만 하고 끝나는 스트림(뒤에 여유 입력이 없다).
            let mut tokens = lits(&prefix);
            tokens.push(Token::Match { len, dist });
            let mut w = BitWriter::new();
            fixed_block(&mut w, &tokens, true);
            let out = inflate_raw(&w.finish(), usize::MAX).unwrap();
            assert!(out == expand(&tokens), "거리 {dist}, 길이 {len}: 끝의 복사");
        }
    }
}

#[test]
fn unused_length_and_distance_symbols_are_corrupt() {
    let lens = fixed_litlen_lens();
    let codes = canonical_codes(&lens);
    // 고정 코드에는 길이 기호 286, 287의 자리가 있지만 쓰이면 안 된다.
    for symbol in [286usize, 287] {
        let mut w = BitWriter::new();
        w.bits(1, 1);
        w.bits(1, 2);
        w.code(codes[usize::from(b'x')], 8);
        w.code(codes[symbol], u32::from(lens[symbol]));
        w.bits(0, 32);
        let stream = w.finish();
        assert!(is_corrupt(&inflate_raw(&stream, 100)), "길이 기호 {symbol}");
        // 그 기호 앞까지만 달라는 상한이면 손상을 보기 전에 멈춘다.
        assert_eq!(inflate_raw(&stream, 1).unwrap(), b"x");
        assert_matches_reference(Kind::Deflate, &stream, 100, "쓰이지 않는 길이 기호");
    }
    // 거리 기호 30, 31도 마찬가지(5비트 코드 11110, 11111).
    for symbol in [30u32, 31] {
        let mut w = BitWriter::new();
        w.bits(1, 1);
        w.bits(1, 2);
        w.code(codes[usize::from(b'x')], 8);
        let (len_symbol, _, _) = length_symbol(3);
        w.code(codes[len_symbol], u32::from(lens[len_symbol]));
        w.code(symbol, 5);
        w.bits(0, 32);
        let stream = w.finish();
        assert!(is_corrupt(&inflate_raw(&stream, 100)), "거리 기호 {symbol}");
        assert_eq!(inflate_raw(&stream, 1).unwrap(), b"x");
        assert_matches_reference(Kind::Deflate, &stream, 100, "쓰이지 않는 거리 기호");
    }
}

#[test]
fn length_258_written_with_symbol_284_is_accepted_like_zlib() {
    // 길이 258은 285번 기호로 쓰는 것이 원칙이지만, 284번 기호에 덧붙은 값 31을 써도 zlib은 받아 준다.
    let lens = fixed_litlen_lens();
    let codes = canonical_codes(&lens);
    let mut w = BitWriter::new();
    w.bits(1, 1);
    w.bits(1, 2);
    w.code(codes[usize::from(b'q')], 8);
    w.code(codes[284], u32::from(lens[284]));
    w.bits(31, 5);
    w.code(0, 5);
    w.code(codes[256], 7);
    let stream = w.finish();
    assert_eq!(inflate_raw(&stream, usize::MAX).unwrap(), vec![b'q'; 259]);
    assert_matches_reference(
        Kind::Deflate,
        &stream,
        usize::MAX - 1,
        "284번 기호로 쓴 258",
    );
    let mut padded = stream.clone();
    padded.extend_from_slice(&[0u8; 40]);
    assert_eq!(inflate_raw(&padded, usize::MAX).unwrap(), vec![b'q'; 259]);
}

#[test]
fn distance_before_the_start_of_output_is_corrupt() {
    for (have, dist) in [
        (0usize, 1usize),
        (1, 2),
        (5, 6),
        (5, 32768),
        (300, 301),
        (1000, 1001),
    ] {
        let mut tokens = lits(&vec![b'z'; have]);
        // expand()가 쓸 수 없는 거리이므로 토큰을 직접 쓴다.
        tokens.push(Token::Match { len: 10, dist });
        let mut w = BitWriter::new();
        w.bits(1, 1);
        w.bits(1, 2);
        write_tokens(&mut w, &tokens, &fixed_litlen_lens(), &[5u8; 32]);
        w.bits(0, 32);
        // 뒤에 입력이 넉넉한 경우(빠른 경로)와 바로 끝나는 경우(느린 경로) 모두.
        let mut long = w.finish();
        assert!(
            is_corrupt(&inflate_raw(&long, usize::MAX)),
            "{have}바이트 뒤 거리 {dist}"
        );
        long.extend_from_slice(&[0u8; 64]);
        assert!(
            is_corrupt(&inflate_raw(&long, usize::MAX)),
            "{have}바이트 뒤 거리 {dist}"
        );
        // 바로 그 거리만큼 있으면 괜찮다.
        let mut tokens = lits(&vec![b'z'; dist]);
        tokens.push(Token::Match { len: 10, dist });
        let mut w = BitWriter::new();
        fixed_block(&mut w, &tokens, true);
        assert_eq!(
            inflate_raw(&w.finish(), usize::MAX).unwrap().len(),
            dist + 10
        );
    }
}

// --------------------------------------------------------------------------
// dynamic Huffman 블록: 코드 길이 집합
// --------------------------------------------------------------------------

/// 리터럴·길이 코드 길이 목록을 만든다(`n`개 기호, 지정한 것만 길이를 준다).
fn lens_with(n: usize, assigned: &[(usize, u8)]) -> Vec<u8> {
    let mut lens = vec![0u8; n];
    for &(symbol, len) in assigned {
        lens[symbol] = len;
    }
    lens
}

#[test]
fn single_distance_code_is_accepted_like_zlib() {
    // 거리 코드가 길이 1짜리 하나뿐인 표("모자란" 집합이지만 zlib이 받아 준다).
    let lit_lens = lens_with(258, &[(97, 1), (256, 2), (257, 2)]);
    let tokens = [Token::Lit(b'a'), Token::Match { len: 3, dist: 1 }];
    let mut w = BitWriter::new();
    dynamic_block(&mut w, &tokens, &lit_lens, &[1], true);
    check_valid(&w.finish(), b"aaaa");

    // 거리 기호 3 하나만 있는 경우(거리 4).
    let tokens = [
        Token::Lit(b'a'),
        Token::Lit(b'a'),
        Token::Lit(b'a'),
        Token::Lit(b'a'),
        Token::Match { len: 3, dist: 4 },
    ];
    let mut w = BitWriter::new();
    dynamic_block(&mut w, &tokens, &lit_lens, &[0, 0, 0, 1], true);
    check_valid(&w.finish(), b"aaaaaaa");

    // 그 표에서 정의되지 않은 코드 "1"을 쓰면 손상이다.
    let lit_codes = canonical_codes(&lit_lens);
    let mut w = BitWriter::new();
    dynamic_header(&mut w, &lit_lens, &[1], true);
    w.code(lit_codes[97], 1);
    w.code(lit_codes[257], 2);
    w.bits(1, 1);
    let mut stream = w.finish();
    assert!(is_corrupt(&inflate_raw(&stream, 100)));
    assert_matches_reference(Kind::Deflate, &stream, 100, "정의되지 않은 거리 코드");
    stream.extend_from_slice(&[0xFF; 40]);
    assert!(is_corrupt(&inflate_raw(&stream, 100)));
    assert_matches_reference(
        Kind::Deflate,
        &stream,
        100,
        "정의되지 않은 거리 코드(빠른 경로)",
    );
}

#[test]
fn block_without_distance_codes() {
    // 거리 코드가 하나도 없는 블록: 리터럴만 있으면 괜찮고, 길이 기호가 나오면 손상이다.
    let lit_lens = lens_with(258, &[(97, 1), (256, 2), (257, 2)]);
    let mut w = BitWriter::new();
    dynamic_block(&mut w, &lits(b"aaa"), &lit_lens, &[0], true);
    check_valid(&w.finish(), b"aaa");

    let lit_codes = canonical_codes(&lit_lens);
    for padding in [0usize, 40] {
        let mut w = BitWriter::new();
        dynamic_header(&mut w, &lit_lens, &[0], true);
        w.code(lit_codes[97], 1);
        w.code(lit_codes[257], 2);
        w.bits(0, 8);
        let mut stream = w.finish();
        stream.extend(std::iter::repeat_n(0u8, padding));
        assert!(is_corrupt(&inflate_raw(&stream, 100)));
        assert_eq!(inflate_raw(&stream, 1).unwrap(), b"a");
        assert_matches_reference(
            Kind::Deflate,
            &stream,
            100,
            "거리 코드 없는 블록의 길이 기호",
        );
    }
}

#[test]
fn single_literal_length_code_is_accepted_like_zlib() {
    // 블록 끝 기호 하나에만 길이 1을 준 표. 빈 블록으로는 쓸 수 있다.
    let lit_lens = lens_with(257, &[(256, 1)]);
    let mut w = BitWriter::new();
    dynamic_block(&mut w, &[], &lit_lens, &[0], true);
    check_valid(&w.finish(), b"");
    // 정의되지 않은 코드 "1"이 오면 손상.
    for padding in [0usize, 40] {
        let mut w = BitWriter::new();
        dynamic_header(&mut w, &lit_lens, &[0], true);
        w.bits(1, 1);
        let mut stream = w.finish();
        stream.extend(std::iter::repeat_n(0xFFu8, padding));
        assert!(is_corrupt(&inflate_raw(&stream, 100)));
        assert_matches_reference(
            Kind::Deflate,
            &stream,
            100,
            "정의되지 않은 리터럴·길이 코드",
        );
    }
}

#[test]
fn bad_code_length_sets_are_corrupt() {
    let good_lit = lens_with(258, &[(97, 1), (256, 2), (257, 2)]);
    let cases: Vec<(&str, Vec<u8>, Vec<u8>)> = vec![
        (
            "리터럴·길이 코드가 모자람(길이 1과 2 하나씩)",
            lens_with(257, &[(97, 1), (256, 2)]),
            vec![1, 1],
        ),
        (
            "리터럴·길이 코드가 모자람(길이 2 하나뿐)",
            lens_with(257, &[(256, 2)]),
            vec![1, 1],
        ),
        (
            "리터럴·길이 코드가 넘침(길이 1 셋)",
            lens_with(257, &[(97, 1), (98, 1), (256, 1)]),
            vec![1, 1],
        ),
        (
            "리터럴·길이 코드가 넘침(길이 15 쪽에서)",
            {
                let mut lens = vec![15u8; 257];
                lens[0] = 1;
                lens[1] = 1;
                lens
            },
            vec![1, 1],
        ),
        (
            "거리 코드가 모자람(길이 2 하나뿐)",
            good_lit.clone(),
            vec![2],
        ),
        (
            "거리 코드가 모자람(길이 1, 2)",
            good_lit.clone(),
            vec![1, 2],
        ),
        (
            "거리 코드가 넘침(길이 1 셋)",
            good_lit.clone(),
            vec![1, 1, 1],
        ),
        (
            "블록 끝 기호에 코드가 없음",
            lens_with(257, &[(97, 1), (98, 1)]),
            vec![1, 1],
        ),
    ];
    for (what, lit_lens, dist_lens) in cases {
        let mut w = BitWriter::new();
        dynamic_header(&mut w, &lit_lens, &dist_lens, true);
        w.bits(0, 32);
        let stream = w.finish();
        assert!(is_corrupt(&inflate_raw(&stream, 100)), "{what}");
        assert_matches_reference(Kind::Deflate, &stream, 100, what);
        // 표가 다 오기 전에 입력이 끝나면 손상이 아니라 모자람이다.
        assert_eq!(
            inflate_raw(&stream[..10], 100),
            Err(CodecError::Truncated),
            "{what}"
        );
    }
    // 같은 틀로 만든 올바른 집합은 통과한다.
    let mut w = BitWriter::new();
    dynamic_block(&mut w, &lits(b"a"), &good_lit, &[1, 1], true);
    check_valid(&w.finish(), b"a");
}

#[test]
fn too_many_length_or_distance_symbols_is_corrupt() {
    let complete_lit = |n: usize| {
        let mut lens = vec![0u8; n];
        lens[0] = 1;
        lens[256] = 1;
        lens
    };
    for (nlit, ndist, bad) in [
        (286usize, 30usize, false),
        (287, 30, true),
        (288, 30, true),
        (286, 31, true),
        (286, 32, true),
        (257, 1, false),
    ] {
        let mut dist_lens = vec![0u8; ndist];
        dist_lens[0] = 1;
        let mut w = BitWriter::new();
        dynamic_block(
            &mut w,
            &[Token::Lit(0)],
            &complete_lit(nlit),
            &dist_lens,
            true,
        );
        let stream = w.finish();
        let result = inflate_raw(&stream, 100);
        if bad {
            assert!(is_corrupt(&result), "기호 수 {nlit}/{ndist}");
            // 기호 수는 머리말 14비트만으로 알 수 있다.
            assert!(
                is_corrupt(&inflate_raw(&stream[..3], 100)),
                "기호 수 {nlit}/{ndist}"
            );
        } else {
            assert_eq!(result.unwrap(), [0u8], "기호 수 {nlit}/{ndist}");
        }
        assert_matches_reference(Kind::Deflate, &stream, 100, "기호 수");
    }
}

/// 코드 길이 코드를 직접 정해서 dynamic 블록 머리말을 쓴다.
/// `pre_lens`는 기호 0..=18의 길이, `ops`는 (코드 길이 코드의 기호, 덧붙은 값) 목록.
fn header_with_precode(
    w: &mut BitWriter,
    nlit: usize,
    ndist: usize,
    pre_lens: &[u8; 19],
    ops: &[(usize, u32)],
) {
    const ORDER: [usize; 19] = [
        16, 17, 18, 0, 8, 7, 9, 6, 10, 5, 11, 4, 12, 3, 13, 2, 14, 1, 15,
    ];
    w.bits(1, 1);
    w.bits(2, 2);
    w.bits((nlit - 257) as u32, 5);
    w.bits((ndist - 1) as u32, 5);
    w.bits(15, 4);
    for &symbol in &ORDER {
        w.bits(u32::from(pre_lens[symbol]), 3);
    }
    let codes = canonical_codes(pre_lens);
    for &(symbol, extra) in ops {
        if pre_lens[symbol] != 0 {
            w.code(codes[symbol], u32::from(pre_lens[symbol]));
        }
        match symbol {
            16 => w.bits(extra, 2),
            17 => w.bits(extra, 3),
            18 => w.bits(extra, 7),
            _ => {}
        }
    }
}

#[test]
fn code_length_repeat_codes() {
    // 코드 길이 코드: 기호 0, 1, 2, 16, 17, 18, 8, 9에 3비트씩(8개 = 완전한 코드).
    let mut pre_lens = [0u8; 19];
    for symbol in [0, 1, 2, 8, 9, 16, 17, 18] {
        pre_lens[symbol] = 3;
    }
    // 리터럴·길이 257개 + 거리 1개.
    //   기호 0: 길이 1 / 1..=255: 0 (18로 138 + 117) / 256: 길이 1 / 거리 0: 길이 1 ... 반복 기호가 경계를 넘나든다.
    let ops = [
        (1usize, 0u32),
        (18, 127), // 0을 138번
        (18, 106), // 0을 117번 -> 여기까지 256개
        (1, 0),    // 256번 기호
        (16, 0),   // 앞의 길이(1)를 3번: 거리 0, 1, 2로 넘어간다
    ];
    let mut w = BitWriter::new();
    header_with_precode(&mut w, 257, 3, &pre_lens, &ops);
    // 거리 코드가 길이 1 셋이면 넘친다 -> 손상이어야 한다.
    w.bits(0, 32);
    let stream = w.finish();
    assert!(is_corrupt(&inflate_raw(&stream, 100)));
    assert_matches_reference(
        Kind::Deflate,
        &stream,
        100,
        "반복이 거리 쪽으로 넘어가 넘침",
    );

    // 거리 기호를 2개만 두면(16으로 3번 = 256번 기호 다음이 아니라 17로 0을 채운다) 올바른 표가 된다.
    let ops = [
        (1usize, 0u32),
        (18, 127),
        (17, 7),  // 0을 10번
        (18, 96), // 0을 107번 -> 1 + 138 + 10 + 107 = 256개
        (1, 0),   // 256번 기호
        (1, 0),   // 거리 0
        (1, 0),   // 거리 1
    ];
    let mut w = BitWriter::new();
    header_with_precode(&mut w, 257, 2, &pre_lens, &ops);
    // 내용: 리터럴 0(코드 "0") 세 번, 블록 끝(코드 "1").
    w.bits(0, 3);
    w.bits(1, 1);
    let stream = w.finish();
    assert_eq!(inflate_raw(&stream, 100).unwrap(), [0u8, 0, 0]);
    assert_matches_reference(Kind::Deflate, &stream, 100, "반복 기호로 만든 표");

    // 맨 앞에 16(앞의 길이 되풀이)이 오면 되풀이할 값이 없으므로 손상.
    let mut w = BitWriter::new();
    header_with_precode(&mut w, 257, 2, &pre_lens, &[(16, 0)]);
    w.bits(0, 32);
    let stream = w.finish();
    assert!(is_corrupt(&inflate_raw(&stream, 100)));
    assert_matches_reference(Kind::Deflate, &stream, 100, "맨 앞의 16");

    // 반복이 정해진 기호 수를 넘으면 손상.
    for ops in [
        vec![(1usize, 0u32), (18, 127), (18, 127)],
        vec![(1, 0), (18, 127), (18, 105), (16, 3)],
        vec![(1, 0), (18, 127), (18, 106), (1, 0), (1, 0), (17, 0)],
    ] {
        let mut w = BitWriter::new();
        header_with_precode(&mut w, 257, 2, &pre_lens, &ops);
        w.bits(0, 32);
        let stream = w.finish();
        assert!(is_corrupt(&inflate_raw(&stream, 100)), "{ops:?}");
        assert_matches_reference(Kind::Deflate, &stream, 100, "기호 수를 넘는 반복");
    }
}

#[test]
fn bad_code_length_code_is_corrupt() {
    // 코드 길이 코드 자체가 모자라거나(길이 1 하나뿐인 것도 여기서는 안 된다) 넘치면 손상.
    let mut one = [0u8; 19];
    one[0] = 1;
    let mut over = [0u8; 19];
    over[0] = 1;
    over[1] = 1;
    over[2] = 1;
    let mut incomplete = [0u8; 19];
    incomplete[0] = 1;
    incomplete[1] = 2;
    for (what, pre_lens) in [("하나뿐", one), ("넘침", over), ("모자람", incomplete)] {
        let mut w = BitWriter::new();
        header_with_precode(&mut w, 257, 1, &pre_lens, &[]);
        w.bits(0, 32);
        let stream = w.finish();
        assert!(is_corrupt(&inflate_raw(&stream, 100)), "{what}");
        assert_matches_reference(Kind::Deflate, &stream, 100, what);
    }
    // 코드 길이 코드가 전부 0이면 zlib은 모든 길이를 0으로 읽고 "블록 끝 기호 없음"으로 끝낸다.
    // 그 전에 입력이 끝나면 모자람이다.
    let zero = [0u8; 19];
    let mut w = BitWriter::new();
    header_with_precode(&mut w, 257, 1, &zero, &[]);
    let head = w.finish();
    assert_eq!(inflate_raw(&head, 100), Err(CodecError::Truncated));
    assert_matches_reference(Kind::Deflate, &head, 100, "전부 0인 코드 길이 코드(모자람)");
    let mut long = head.clone();
    long.extend_from_slice(&[0u8; 40]);
    assert!(is_corrupt(&inflate_raw(&long, 100)));
    assert_matches_reference(Kind::Deflate, &long, 100, "전부 0인 코드 길이 코드");
}

#[test]
fn long_codes_go_through_the_sub_tables() {
    // 15비트까지 가는 임의의 완전한 코드로 임의의 내용을 쓰고 풀어 본다.
    // 1차 표(리터럴·길이 10비트, 거리 8비트)보다 긴 코드가 많이 나온다.
    let mut rng = Rng::new(0xC0DE);
    for round in 0..150 {
        let used_lit = 2 + rng.below(285);
        let lit_lens = random_complete_lens(&mut rng, 286, used_lit, 15, &[256]);
        let used_dist = 2 + rng.below(29);
        let dist_lens = random_complete_lens(&mut rng, 30, used_dist, 15, &[]);
        let lit_symbols: Vec<usize> = (0..256).filter(|&s| lit_lens[s] != 0).collect();
        let len_symbols: Vec<usize> = (257..286).filter(|&s| lit_lens[s] != 0).collect();
        let dist_symbols: Vec<usize> = (0..30).filter(|&s| dist_lens[s] != 0).collect();

        let mut tokens: Vec<Token> = Vec::new();
        let mut produced = 0usize;
        let count = if round % 3 == 0 {
            30
        } else {
            400 + rng.below(600)
        };
        for _ in 0..count {
            let want_match = !len_symbols.is_empty() && produced > 0 && rng.below(3) == 0;
            let mut done = false;
            if want_match {
                // 코드가 있는 길이 기호와 거리 기호 가운데, 지금까지의 출력으로 닿을 수 있는 것을 고른다.
                let (len_lo, len_hi) = length_range(len_symbols[rng.below(len_symbols.len())]);
                let len = len_lo + rng.below(len_hi - len_lo + 1);
                let reachable: Vec<usize> = dist_symbols
                    .iter()
                    .copied()
                    .filter(|&s| distance_range(s).0 <= produced)
                    .collect();
                if !reachable.is_empty() {
                    let (dist_lo, dist_hi) = distance_range(reachable[rng.below(reachable.len())]);
                    let dist = dist_lo + rng.below(dist_hi.min(produced) - dist_lo + 1);
                    tokens.push(Token::Match { len, dist });
                    produced += len;
                    done = true;
                }
            }
            if !done && !lit_symbols.is_empty() {
                tokens.push(Token::Lit(lit_symbols[rng.below(lit_symbols.len())] as u8));
                produced += 1;
            }
        }
        let mut w = BitWriter::new();
        dynamic_block(&mut w, &tokens, &lit_lens, &dist_lens, true);
        let stream = w.finish();
        let expected = expand(&tokens);
        let out =
            inflate_raw(&stream, usize::MAX).unwrap_or_else(|err| panic!("{round}번째: {err}"));
        assert!(out == expected, "{round}번째: 출력이 다르다");
        let out = inflate_raw(&stream, expected.len()).unwrap();
        assert!(out == expected, "{round}번째: 꼭 맞는 상한");
        for limit in [0, 1, expected.len() / 2, expected.len().saturating_sub(1)] {
            assert_matches_reference(Kind::Deflate, &stream, limit, "긴 코드");
        }
        // 어디서 잘라도 손상이 아니라 모자람이어야 한다.
        for _ in 0..20 {
            let cut = rng.below(stream.len());
            assert_eq!(
                inflate_raw(&stream[..cut], usize::MAX),
                Err(CodecError::Truncated),
                "{round}번째: {cut}바이트에서 자름"
            );
        }
    }
}

// --------------------------------------------------------------------------
// zlib 포장
// --------------------------------------------------------------------------

fn sample_zlib() -> (Vec<u8>, Vec<u8>) {
    let mut original = b"zlib wrapper test: ".to_vec();
    assert_eq!(original.len(), 19);
    original.extend(std::iter::repeat_n(b'a', 40));
    original.extend_from_slice(b" bbbbbbbb");
    let mut tokens = lits(&original[..20]);
    tokens.push(Token::Match { len: 39, dist: 1 });
    tokens.extend(lits(&original[59..]));
    assert_eq!(expand(&tokens), original);
    let mut w = BitWriter::new();
    fixed_block(&mut w, &tokens, true);
    (zlib_wrap(&w.finish(), &original), original)
}

#[test]
fn zlib_header_checks() {
    let (stream, original) = sample_zlib();
    assert_eq!(zlib_decompress(&stream, usize::MAX).unwrap(), original);
    // 올바른 머리말들(창 크기 256바이트~32KB, 압축 수준 표시 네 가지)은 모두 받는다.
    for cinfo in 0..=7u8 {
        for flevel in 0..4u8 {
            let cmf = (cinfo << 4) | 8;
            let mut flg = flevel << 6;
            flg += (31 - (u16::from(cmf) * 256 + u16::from(flg)) % 31) as u8 % 31;
            let mut s = stream.clone();
            s[0] = cmf;
            s[1] = flg;
            assert_eq!(
                zlib_decompress(&s, usize::MAX).unwrap(),
                original,
                "{cmf:02x} {flg:02x}"
            );
        }
    }
    let with_header = |cmf: u8, flg: u8| {
        let mut s = stream.clone();
        s[0] = cmf;
        s[1] = flg;
        zlib_decompress(&s, usize::MAX)
    };
    // 검사값(FCHECK)이 틀림.
    assert!(is_corrupt(&with_header(0x78, 0x9D)));
    assert!(is_corrupt(&with_header(0x78, 0x00)));
    // 압축 방식이 8이 아님(검사값은 맞춘다): CMF=0x77 -> 0x7700 % 31 = 30464 % 31.
    let fix = |cmf: u8, flg_base: u8| {
        let rem = (u16::from(cmf) * 256 + u16::from(flg_base)) % 31;
        flg_base + ((31 - rem) % 31) as u8
    };
    assert!(is_corrupt(&with_header(0x77, fix(0x77, 0))));
    assert!(is_corrupt(&with_header(0x70, fix(0x70, 0))));
    // 창 크기가 32KB를 넘음(CINFO=8).
    assert!(is_corrupt(&with_header(0x88, fix(0x88, 0))));
    assert!(is_corrupt(&with_header(0xF8, fix(0xF8, 0))));
    // 미리 정한 사전(FDICT).
    assert!(is_corrupt(&with_header(0x78, fix(0x78, 0x20))));
    // 사전 번호 4바이트가 오기 전에 끝나면 모자람(zlib과 같은 순서).
    let fdict = [0x78, fix(0x78, 0x20), 1, 2, 3];
    assert_eq!(
        zlib_decompress(&fdict, usize::MAX),
        Err(CodecError::Truncated)
    );
    assert!(is_corrupt(&zlib_decompress(
        &[0x78, fix(0x78, 0x20), 1, 2, 3, 4],
        usize::MAX
    )));
    // gzip 머리말(1F 8B)은 zlib이 아니다.
    assert!(is_corrupt(&zlib_decompress(
        &[0x1F, 0x8B, 8, 0, 0, 0, 0, 0],
        usize::MAX
    )));
}

#[test]
fn zlib_adler32_is_checked_when_the_stream_ends() {
    let (stream, original) = sample_zlib();
    let n = original.len();
    // 검사값의 어느 바이트가 틀려도 손상.
    for k in 1..=4 {
        let mut bad = stream.clone();
        bad[stream.len() - k] ^= 0x01;
        assert!(
            is_corrupt(&zlib_decompress(&bad, usize::MAX)),
            "끝에서 {k}번째"
        );
        // 풀린 양이 상한과 꼭 같아도 스트림이 끝난 것이므로 확인한다.
        assert!(
            is_corrupt(&zlib_decompress(&bad, n)),
            "끝에서 {k}번째, 꼭 맞는 상한"
        );
        // 상한이 더 작으면 끝까지 풀지 않았으므로 확인하지 않는다.
        assert_eq!(zlib_decompress(&bad, n - 1).unwrap(), &original[..n - 1]);
        assert_eq!(zlib_decompress(&bad, 0).unwrap(), b"");
    }
    // 내용이 바뀌면(리터럴 하나를 다른 값으로) Adler-32가 잡아낸다.
    let mut tokens = lits(&original[..20]);
    tokens[3] = Token::Lit(b'Z');
    tokens.push(Token::Match { len: 39, dist: 1 });
    tokens.extend(lits(&original[59..]));
    let mut w = BitWriter::new();
    fixed_block(&mut w, &tokens, true);
    let altered = zlib_wrap(&w.finish(), &original);
    assert!(is_corrupt(&zlib_decompress(&altered, usize::MAX)));
    assert!(is_corrupt(&zlib_decompress(&altered, n)));
    assert_eq!(zlib_decompress(&altered, n - 1).unwrap().len(), n - 1);

    // 검사값이 다 오지 않았다: 상한이 출력보다 크면 모자람, 꼭 같으면(상한에서 멈춘 셈) Ok.
    for cut in 1..=4 {
        let short = &stream[..stream.len() - cut];
        assert_eq!(
            zlib_decompress(short, usize::MAX),
            Err(CodecError::Truncated),
            "{cut}"
        );
        assert_eq!(
            zlib_decompress(short, n + 1),
            Err(CodecError::Truncated),
            "{cut}"
        );
        assert_eq!(zlib_decompress(short, n).unwrap(), original, "{cut}");
    }
    // 검사값 뒤에 붙은 바이트는 보지 않는다.
    let mut longer = stream.clone();
    longer.extend_from_slice(&[1, 2, 3, 4, 5]);
    assert_eq!(zlib_decompress(&longer, usize::MAX).unwrap(), original);
}

#[test]
fn at_the_limit_the_rest_of_the_input_is_ignored() {
    // 출력이 상한에 이른 뒤에는 그 뒤가 어떻게 생겼든(잘못된 블록, 잘린 입력) Ok다.
    let body = b"0123456789";
    let mut variants: Vec<(&str, Vec<u8>)> = Vec::new();
    // (1) 뒤에 잘못된 블록 종류가 온다.
    let mut w = BitWriter::new();
    fixed_block(&mut w, &lits(body), false);
    w.bits(1, 1);
    w.bits(3, 2);
    variants.push(("잘못된 블록 종류", w.finish()));
    // (2) 뒤에 출력 시작 이전을 가리키는 복사가 온다.
    let mut w = BitWriter::new();
    w.bits(1, 1);
    w.bits(1, 2);
    let mut tokens = lits(body);
    tokens.push(Token::Match { len: 5, dist: 500 });
    write_tokens(&mut w, &tokens, &fixed_litlen_lens(), &[5u8; 32]);
    variants.push(("너무 먼 거리", w.finish()));
    // (3) 마지막이 아닌 블록에서 입력이 끝난다.
    let mut w = BitWriter::new();
    fixed_block(&mut w, &lits(body), false);
    variants.push(("블록 뒤에서 입력 끝", w.finish()));
    // (4) 블록 끝 기호도 없이 입력이 끝난다.
    let mut w = BitWriter::new();
    fixed_block(&mut w, &lits(body), false);
    let full = w.finish();
    variants.push(("블록 끝 기호 없음", full[..full.len() - 1].to_vec()));

    for (what, deflate) in variants {
        for limit in 0..=body.len() {
            assert_eq!(
                inflate_raw(&deflate, limit).unwrap(),
                &body[..limit],
                "{what}: 상한 {limit}"
            );
            let zlib = zlib_wrap(&deflate, body);
            assert_eq!(
                zlib_decompress(&zlib, limit).unwrap(),
                &body[..limit],
                "{what}: 상한 {limit}"
            );
            assert_matches_reference(Kind::Deflate, &deflate, limit, what);
            assert_matches_reference(Kind::Zlib, &zlib, limit, what);
        }
        // 상한이 더 크면 그 잘못이 드러난다.
        assert!(inflate_raw(&deflate, body.len() + 1).is_err(), "{what}");
        assert_matches_reference(Kind::Deflate, &deflate, body.len() + 1, what);
    }
}

#[test]
fn limit_zero_never_fails() {
    for input in [
        &[][..],
        &[0x07],
        &[0xFF; 20],
        &[0x78, 0x9C],
        &[0x00, 0x01],
        b"garbage!",
    ] {
        assert_eq!(inflate_raw(input, 0).unwrap(), b"");
        assert_eq!(zlib_decompress(input, 0).unwrap(), b"");
    }
}

#[test]
fn growth_beyond_the_first_allocation() {
    // 아주 잘 압축된 입력: 처음 잡는 버퍼(입력의 4배 + 4096)보다 훨씬 많이 풀린다.
    let mut tokens = vec![Token::Lit(7)];
    for _ in 0..4000 {
        tokens.push(Token::Match { len: 258, dist: 1 });
    }
    let mut w = BitWriter::new();
    fixed_block(&mut w, &tokens, true);
    let stream = w.finish();
    let total = 1 + 4000 * 258;
    let out = inflate_raw(&stream, usize::MAX).unwrap();
    assert_eq!(out.len(), total);
    assert!(out.iter().all(|&b| b == 7));
    assert!(out.capacity() <= total * 2 + 600);
    for limit in [0, 1, 4096, 4097, 100_000, total - 1, total] {
        let out = inflate_raw(&stream, limit).unwrap();
        assert_eq!(out.len(), limit);
        assert!(out.capacity() <= limit);
    }
}
