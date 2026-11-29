//! 망가진 입력에 대한 검증. 고정 시드로 기준 자료와 시험용 스트림을 변형(비트 뒤집기, 자르기, 임의 바이트 등)해
//! 수천 건을 풀어 보고, panic이 없는지, 출력 상한을 지키는지, 느리지만 단순한 기준 구현과 결과가 같은지 본다.
//! zlib·deflate는 실제 zlib(파이썬)이 같은 변형 입력에 내린 판정과도 맞춰 본다.
//!
//! 더 깊이 보고 싶을 때(시드를 바꿔 가며 수십만 건):
//!     cargo test -p pg_codec --release --test robustness -- --ignored --nocapture

mod common;

use common::build::{
    BitWriter, LzwOptions, Token, dynamic_block, fixed_block, lzw_encode, packbits_encode,
    random_complete_lens, stored_block, zlib_wrap,
};
use common::reference::Expectation;
use common::{Fixture, Kind, Rng, assert_matches_expectation, decode, load_fixtures, mutate};
use pg_codec::CodecError;
use pg_codec::checksum::crc32;
use std::collections::HashMap;

/// 변형한 입력 하나를 여러 상한으로 풀어 기준 구현과 비교한다. 돌려주는 값은 비교한 횟수.
fn compare_at_limits(kind: Kind, input: &[u8], limits: &[usize], what: &str) -> usize {
    let max_limit = limits.iter().copied().max().unwrap_or(0);
    let expectation = Expectation::new(kind, input, max_limit);
    for &limit in limits {
        assert_matches_expectation(kind, input, limit, &expectation, what);
    }
    limits.len()
}

#[test]
fn verdicts_on_mutated_streams_match_zlib() {
    // zlib_mutations.txt: 기준 자료의 입력을 조금 망가뜨렸을 때 zlib이 내린 판정(통과/손상/모자람).
    let fixtures: HashMap<String, Fixture> = load_fixtures()
        .into_iter()
        .map(|f| (f.name.clone(), f))
        .collect();
    let rows = common::read_table("zlib_mutations.txt");
    assert!(rows.len() > 2000, "변형 판정이 {}건뿐이다", rows.len());
    let mut counts = [0usize; 3];
    for (index, row) in rows.iter().enumerate() {
        assert_eq!(row.len(), 7, "칸 수: {row:?}");
        let fixture = &fixtures[&row[0]];
        let a: usize = row[2].parse().unwrap();
        let b: usize = row[3].parse().unwrap();
        let mut input = fixture.input.clone();
        match row[1].as_str() {
            "flip" => input[a / 8] ^= 1 << (a % 8),
            "trunc" => input.truncate(a),
            "set" => input[a] = b as u8,
            other => panic!("모르는 변형: {other}"),
        }
        let what = format!("{} {} {} {}", row[0], row[1], row[2], row[3]);
        let got = decode(fixture.kind, &input, usize::MAX);
        match row[4].as_str() {
            "ok" => {
                let out = got.unwrap_or_else(|err| panic!("{what}: zlib은 풀었는데 {err:?}"));
                assert_eq!(
                    out.len(),
                    row[5].parse::<usize>().unwrap(),
                    "{what}: 출력 길이"
                );
                assert_eq!(
                    crc32(&out),
                    u32::from_str_radix(&row[6], 16).unwrap(),
                    "{what}: 출력 CRC-32"
                );
                counts[0] += 1;
            }
            "corrupt" => {
                assert!(
                    matches!(got, Err(CodecError::Corrupt(_))),
                    "{what}: zlib은 손상이라는데 {:?}",
                    got.map(|out| out.len())
                );
                counts[1] += 1;
            }
            "trunc" => {
                assert!(
                    matches!(got, Err(CodecError::Truncated)),
                    "{what}: zlib은 입력이 모자라다는데 {:?}",
                    got.map(|out| out.len())
                );
                counts[2] += 1;
            }
            other => panic!("모르는 판정: {other}"),
        }
        // 기준 구현도 zlib과 같은 판정을 내는지 일부(세 건에 한 건)를 확인한다.
        if index % 3 == 0 && input.len() < 80_000 {
            let cap = 4 << 20;
            let expectation = Expectation::new(fixture.kind, &input, cap);
            if expectation.produced() <= cap {
                assert_matches_expectation(fixture.kind, &input, cap, &expectation, &what);
            }
        }
    }
    // 세 가지 판정이 모두 넉넉히 들어 있어야 한다.
    assert!(counts.iter().all(|&n| n > 100), "판정 분포 {counts:?}");
}

/// 기준 자료의 입력을 변형해 여러 상한으로 풀고 기준 구현과 비교한다.
/// (변형 입력 수, 풀어 본 횟수, [입력 모자람으로 끝난 수, 손상으로 끝난 수])를 돌려준다.
fn fuzz_fixtures(fixtures: &[Fixture], seed: u64, scale: usize) -> (usize, usize, [usize; 2]) {
    let mut rng = Rng::new(seed);
    let mut inputs = 0usize;
    let mut decodes = 0usize;
    let mut failures = [0usize; 2];
    for fixture in fixtures {
        let rounds = scale
            * match fixture.input.len() {
                0..=4096 => 70,
                4097..=40_000 => 22,
                _ => 5,
            };
        let n = fixture.out_len;
        for round in 0..rounds {
            let input = mutate(&mut rng, &fixture.input);
            let limits = [
                rng.below(3),
                rng.below(n + 1),
                n.saturating_sub(1),
                n,
                n + 1 + rng.below(300),
                n * 2 + 1000,
            ];
            let what = format!("{} 시드 {seed:#x} {round}번째 변형", fixture.name);
            decodes += compare_at_limits(fixture.kind, &input, &limits, &what);
            inputs += 1;
            match decode(fixture.kind, &input, n * 2 + 1000) {
                Err(CodecError::Truncated) => failures[0] += 1,
                Err(CodecError::Corrupt(_)) => failures[1] += 1,
                Ok(_) => {}
            }
        }
    }
    (inputs, decodes, failures)
}

#[test]
fn mutated_fixtures_match_the_reference_and_respect_the_limit() {
    let (inputs, decodes, failures) = fuzz_fixtures(&load_fixtures(), 0xF1B_5E3D, 1);
    assert!(inputs >= 3000, "변형 입력이 {inputs}건뿐이다");
    assert!(decodes >= 15_000);
    // 변형이 실제로 두 가지 오류를 모두 충분히 일으켰는지 확인한다.
    assert!(
        failures[0] > 100 && failures[1] > 300,
        "오류 분포 {failures:?}"
    );
}

/// 상한을 아주 크게 주고 변형한 입력을 푼다. 돌려주는 값은 풀어 본 횟수.
fn fuzz_huge_limit(fixtures: &[Fixture], seed: u64, scale: usize) -> usize {
    let mut rng = Rng::new(seed);
    let limit = 64 << 20;
    let mut cases = 0;
    for fixture in fixtures {
        let rounds = scale * if fixture.input.len() <= 40_000 { 25 } else { 4 };
        for _ in 0..rounds {
            let input = mutate(&mut rng, &fixture.input);
            if let Ok(out) = decode(fixture.kind, &input, limit) {
                assert!(out.len() <= limit, "{}", fixture.name);
                let bound = (out.len() * 2 + 600).max(input.len() * 4 + 4096);
                assert!(
                    out.capacity() <= bound,
                    "{}: 용량 {}, 출력 {}, 입력 {}",
                    fixture.name,
                    out.capacity(),
                    out.len(),
                    input.len()
                );
            }
            cases += 1;
        }
    }
    cases
}

#[test]
fn mutated_fixtures_with_a_huge_limit_do_not_blow_up() {
    // 상한을 아주 크게 줘도 panic 없이 끝나고, 풀린 양이 상한을 넘지 않으며,
    // 메모리는 실제 출력에 비례해서만 쓴다(출력의 두 배 + 처음 잡는 크기 이내).
    assert!(fuzz_huge_limit(&load_fixtures(), 0xB16_0001, 1) >= 1500);
}

/// 아무 바이트나 넣어 기준 구현과 비교한다. 돌려주는 값은 입력 수.
fn fuzz_random_bytes(seed: u64, rounds: usize) -> usize {
    let mut rng = Rng::new(seed);
    let mut cases = 0;
    for kind in Kind::ALL {
        for round in 0..rounds {
            let len = match round % 4 {
                0 => rng.below(8),
                1 => rng.below(40),
                _ => rng.below(400),
            };
            let mut input = rng.bytes(len);
            // 절반은 그럴듯한 머리말로 시작하게 해서 더 깊이 들어가 보게 한다.
            if round % 2 == 0 && !input.is_empty() {
                match kind {
                    Kind::Zlib => {
                        input[0] = 0x78;
                        if input.len() > 1 {
                            input[1] = [0x01, 0x5E, 0x9C, 0xDA][rng.below(4)];
                        }
                    }
                    // 블록 종류를 stored·고정·dynamic으로 골고루.
                    Kind::Deflate => input[0] = (input[0] & 0xF8) | rng.below(6) as u8,
                    Kind::Lzw => input[0] = 0x80,
                    Kind::PackBits => {}
                }
            }
            let limits = [0, 1 + rng.below(8), 300, 5000 + rng.below(100_000)];
            let what = format!("{kind:?} 임의 입력, 시드 {seed:#x} {round}번째");
            compare_at_limits(kind, &input, &limits, &what);
            cases += 1;
        }
    }
    cases
}

#[test]
fn random_bytes_match_the_reference() {
    // 아무 바이트나 넣어도 panic 없이 기준 구현과 같은 결과가 나와야 한다.
    assert_eq!(fuzz_random_bytes(0x0BAD_5EED, 2500), 10_000);
}

/// 임의의 블록들로 이루어진 올바른 DEFLATE 스트림과 그 원문.
fn random_deflate_stream(rng: &mut Rng) -> (Vec<u8>, Vec<u8>) {
    let mut w = BitWriter::new();
    let mut all: Vec<Token> = Vec::new();
    let mut produced = 0usize;
    let blocks = 1 + rng.below(4);
    for block in 0..blocks {
        let last = block + 1 == blocks;
        match rng.below(4) {
            0 => {
                let data = rng.some_bytes(0, 300);
                stored_block(&mut w, &data, last);
                all.extend(data.iter().map(|&b| Token::Lit(b)));
                produced += data.len();
            }
            choice => {
                let mut tokens = Vec::new();
                let count = rng.below(200);
                for _ in 0..count {
                    if produced > 0 && rng.below(4) == 0 {
                        let long = rng.below(4) == 0;
                        let len = 3 + rng.below(if long { 256 } else { 12 });
                        let far = rng.below(3) == 0;
                        let dist = 1 + rng.below(produced.min(if far { 32768 } else { 40 }));
                        tokens.push(Token::Match { len, dist });
                        produced += len;
                    } else {
                        let byte = if rng.below(3) == 0 {
                            rng.byte()
                        } else {
                            b'a' + rng.below(6) as u8
                        };
                        tokens.push(Token::Lit(byte));
                        produced += 1;
                    }
                }
                if choice == 1 {
                    fixed_block(&mut w, &tokens, last);
                } else {
                    // 모든 기호에 코드를 주는 임의의 완전한 코드(깊이 15까지).
                    let lit_lens = random_complete_lens(rng, 286, 286, 15, &[256]);
                    let dist_lens = random_complete_lens(rng, 30, 30, 15, &[]);
                    dynamic_block(&mut w, &tokens, &lit_lens, &dist_lens, last);
                }
                all.extend_from_slice(&tokens);
            }
        }
    }
    (w.finish(), common::build::expand(&all))
}

/// 손으로 만든 DEFLATE·zlib 스트림과 그 변형을 기준 구현과 비교한다. 돌려주는 값은 변형 입력 수.
fn fuzz_handmade_deflate(seed: u64, streams: usize) -> usize {
    let mut rng = Rng::new(seed);
    let mut cases = 0;
    for _ in 0..streams {
        let (deflate, original) = random_deflate_stream(&mut rng);
        let zlib = zlib_wrap(&deflate, &original);
        let n = original.len();
        assert!(decode(Kind::Deflate, &deflate, usize::MAX).unwrap() == original);
        assert!(decode(Kind::Zlib, &zlib, usize::MAX).unwrap() == original);
        for (kind, stream) in [(Kind::Deflate, &deflate), (Kind::Zlib, &zlib)] {
            compare_at_limits(
                kind,
                stream,
                &[0, n / 2, n.saturating_sub(1), n, n + 1],
                "올바른 스트림",
            );
            for round in 0..8 {
                let input = mutate(&mut rng, stream);
                let limits = [rng.below(n + 2), n, n + 1 + rng.below(100), n * 3 + 2000];
                let what = format!("손으로 만든 스트림, 시드 {seed:#x}, {round}번째 변형");
                compare_at_limits(kind, &input, &limits, &what);
                cases += 1;
            }
        }
    }
    cases
}

#[test]
fn mutated_handmade_deflate_streams_match_the_reference() {
    // 임의의 코드(15비트까지)와 임의의 블록 구성으로 만든 스트림은 zlib이 만든 기준 자료가 잘 지나가지 않는
    // 길(보조 표, 드문 코드 길이)을 지나간다. 올바른 것과 변형한 것 모두 기준 구현과 같아야 한다.
    assert_eq!(fuzz_handmade_deflate(0xDEF1_A7E0, 250), 4000);
}

/// 시험용 부호기로 만든 LZW 스트림과 그 변형을 기준 구현과 비교한다. 돌려주는 값은 변형 입력 수.
fn fuzz_lzw(seed: u64, streams: usize) -> usize {
    let mut rng = Rng::new(seed);
    let mut cases = 0;
    for round in 0..streams {
        let n = match round % 3 {
            0 => rng.below(300),
            1 => rng.below(5000),
            _ => 3000 + rng.below(12_000),
        };
        // 글자 종류와 런 길이를 바꿔 가며 여러 성질의 자료를 만든다.
        let alphabet = 1 + rng.below(if round % 2 == 0 { 4 } else { 256 });
        let mut data = Vec::with_capacity(n);
        while data.len() < n {
            let byte = (rng.below(alphabet) * 37 + 2) as u8;
            let long = rng.below(5) == 0;
            let run = 1 + rng.below(if long { 400 } else { 3 });
            data.extend(std::iter::repeat_n(byte, run.min(n - data.len())));
        }
        let options = LzwOptions {
            initial_clear: rng.below(5) != 0,
            clear_when_full: rng.below(3) != 0,
            eoi: rng.below(4) != 0,
        };
        // ClearCode 없이 시작하는 스트림은 첫 글자가 0이나 1이면 오래된 방식으로 보일 수 있다.
        if !options.initial_clear && !data.is_empty() && data[0] < 2 {
            data[0] = 2;
        }
        let stream = lzw_encode(&data, options);
        assert!(
            decode(Kind::Lzw, &stream, usize::MAX).unwrap() == data,
            "시드 {seed:#x} {round}번째: 올바른 스트림"
        );
        compare_at_limits(
            Kind::Lzw,
            &stream,
            &[0, n / 2, n, n + 20],
            "올바른 LZW 스트림",
        );
        for sub in 0..12 {
            let input = mutate(&mut rng, &stream);
            let limits = [rng.below(n + 2), n, n + 1 + rng.below(50), n * 3 + 5000];
            let what = format!("LZW 시드 {seed:#x} {round}-{sub}");
            compare_at_limits(Kind::Lzw, &input, &limits, &what);
            cases += 1;
        }
    }
    cases
}

#[test]
fn mutated_lzw_streams_match_the_reference() {
    assert_eq!(fuzz_lzw(0x0172_7A0B, 300), 3600);
}

/// 시험용 부호기로 만든 PackBits 스트림과 그 변형을 기준 구현과 비교한다. 돌려주는 값은 변형 입력 수.
fn fuzz_packbits(seed: u64, streams: usize) -> usize {
    let mut rng = Rng::new(seed);
    let mut cases = 0;
    for round in 0..streams {
        let n = rng.below(if round % 2 == 0 { 200 } else { 6000 });
        let mut data = Vec::with_capacity(n);
        while data.len() < n {
            let byte = rng.byte();
            let long = rng.below(3) == 0;
            let run = 1 + rng.below(if long { 300 } else { 2 });
            data.extend(std::iter::repeat_n(byte, run.min(n - data.len())));
        }
        let stream = if round % 3 == 0 {
            packbits_encode(&data, None)
        } else {
            packbits_encode(&data, Some(&mut rng))
        };
        assert!(
            decode(Kind::PackBits, &stream, usize::MAX).unwrap() == data,
            "시드 {seed:#x} {round}번째: 올바른 스트림"
        );
        compare_at_limits(
            Kind::PackBits,
            &stream,
            &[0, n / 2, n, n + 20],
            "올바른 PackBits 스트림",
        );
        for sub in 0..12 {
            let input = mutate(&mut rng, &stream);
            let limits = [rng.below(n + 2), n, n + 1 + rng.below(50), n * 3 + 5000];
            let what = format!("PackBits 시드 {seed:#x} {round}-{sub}");
            compare_at_limits(Kind::PackBits, &input, &limits, &what);
            cases += 1;
        }
    }
    cases
}

#[test]
fn mutated_packbits_streams_match_the_reference() {
    assert_eq!(fuzz_packbits(0x9AC4_B175, 300), 3600);
}

#[test]
#[ignore = "오래 걸리는 깊은 점검: --release -- --ignored --nocapture 로 돌린다"]
fn long_fuzz_with_many_seeds() {
    // 위의 검증들을 시드를 바꿔 가며 훨씬 많이 되풀이한다. 평소에는 돌지 않는다.
    let fixtures = load_fixtures();
    let mut inputs = 0usize;
    for round in 0..40u64 {
        let seed = 0xA5A5_0000_0000 + round * 7919;
        inputs += fuzz_fixtures(&fixtures, seed, 1).0;
        inputs += fuzz_huge_limit(&fixtures, seed ^ 0x1111, 1);
        inputs += fuzz_random_bytes(seed ^ 0x2222, 2500);
        inputs += fuzz_handmade_deflate(seed ^ 0x3333, 250);
        inputs += fuzz_lzw(seed ^ 0x4444, 300);
        inputs += fuzz_packbits(seed ^ 0x5555, 300);
    }
    println!("변형·임의 입력 {inputs}건을 기준 구현과 비교했다(모두 일치, panic 없음)");
}
