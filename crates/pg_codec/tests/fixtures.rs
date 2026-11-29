//! 기준 자료(tests/fixtures, tools/gen_codec_fixtures.py가 만든 것)로 하는 검증.
//! zlib·deflate 입력은 파이썬 zlib이, LZW·PackBits 스트립은 Pillow(libtiff)가 만든 것이다.

mod common;

use common::{Fixture, Kind, Rng, decode, load_fixtures};
use pg_codec::CodecError;
use pg_codec::checksum::crc32;

/// 출력이 기대와 같은지 확인한다(기대 출력 파일이 없으면 길이와 CRC-32로).
fn assert_full_output(fixture: &Fixture, out: &[u8], what: &str) {
    assert_eq!(
        out.len(),
        fixture.out_len,
        "{}: {what}: 출력 길이",
        fixture.name
    );
    assert_eq!(
        crc32(out),
        fixture.out_crc,
        "{}: {what}: 출력 CRC-32",
        fixture.name
    );
    if let Some(expected) = &fixture.expected {
        assert!(
            out == expected.as_slice(),
            "{}: {what}: 출력 내용",
            fixture.name
        );
    }
}

#[test]
fn manifest_covers_every_kind_and_case() {
    let fixtures = load_fixtures();
    for kind in Kind::ALL {
        assert!(
            fixtures.iter().any(|f| f.kind == kind),
            "{kind:?} 자료가 없다"
        );
    }
    // 빈 입력, 1바이트, 64KB를 넘는 것, 1MB를 넘는 것(기대 출력 없이 CRC만)이 들어 있어야 한다.
    let deflate = |f: &&Fixture| matches!(f.kind, Kind::Zlib | Kind::Deflate);
    assert!(fixtures.iter().filter(deflate).any(|f| f.out_len == 0));
    assert!(fixtures.iter().filter(deflate).any(|f| f.out_len == 1));
    assert!(fixtures.iter().filter(deflate).any(|f| f.out_len > 65536));
    assert!(
        fixtures
            .iter()
            .filter(deflate)
            .any(|f| f.out_len >= 1024 * 1024 && f.expected.is_none())
    );
    // 기준 자료 전체는 2MB 이하.
    let total: u64 = std::fs::read_dir(common::fixture_dir())
        .unwrap()
        .map(|entry| entry.unwrap().metadata().unwrap().len())
        .sum();
    assert!(total <= 2 * 1024 * 1024, "기준 자료가 {total}바이트다");
}

#[test]
fn every_fixture_decodes_to_the_expected_output() {
    for fixture in load_fixtures() {
        // 꼭 맞는 상한, 조금 넉넉한 상한, 아주 큰 상한 모두 같은 결과여야 한다.
        for max_output in [
            fixture.out_len,
            fixture.out_len + 1,
            fixture.out_len + 4096,
            fixture.out_len * 3 + 100_000,
            usize::MAX,
        ] {
            let out = decode(fixture.kind, &fixture.input, max_output)
                .unwrap_or_else(|err| panic!("{}: 상한 {max_output}: {err}", fixture.name));
            assert_full_output(&fixture, &out, &format!("상한 {max_output}"));
            assert!(
                out.capacity() <= max_output,
                "{}: 용량 {}이 상한 {max_output}을 넘었다",
                fixture.name,
                out.capacity()
            );
        }
    }
}

#[test]
fn smaller_limit_stops_exactly_there_with_the_same_prefix() {
    let mut rng = Rng::new(0x5EED_0001);
    for fixture in load_fixtures() {
        let full = match &fixture.expected {
            Some(expected) => expected.clone(),
            None => decode(fixture.kind, &fixture.input, usize::MAX).unwrap(),
        };
        let n = fixture.out_len;
        let mut limits = vec![
            0, 1, 2, 3, 15, 16, 17, 255, 256, 257, 258, 259, 291, 292, 293,
        ];
        limits.extend([n / 3, n / 2, n.saturating_sub(300), n.saturating_sub(2)]);
        limits.push(n.saturating_sub(1));
        for _ in 0..12 {
            limits.push(rng.below(n + 1));
        }
        limits.retain(|&limit| limit < n);
        limits.sort_unstable();
        limits.dedup();
        for limit in limits {
            let out = decode(fixture.kind, &fixture.input, limit)
                .unwrap_or_else(|err| panic!("{}: 상한 {limit}: {err}", fixture.name));
            assert_eq!(
                out.len(),
                limit,
                "{}: 상한 {limit}에서 멈춰야 한다",
                fixture.name
            );
            assert!(
                out == full[..limit],
                "{}: 상한 {limit}: 앞부분이 다르다",
                fixture.name
            );
            assert!(
                out.capacity() <= limit,
                "{}: 상한 {limit}: 용량 {}",
                fixture.name,
                out.capacity()
            );
        }
    }
}

#[test]
fn every_limit_of_small_fixtures_gives_a_prefix() {
    // 작은 자료는 가능한 상한을 하나도 빼지 않고 다 해 본다(빠른 경로와 느린 경로가 갈리는 자리를 모두 지난다).
    for fixture in load_fixtures() {
        let Some(expected) = &fixture.expected else {
            continue;
        };
        if fixture.out_len > 3300 {
            continue;
        }
        for limit in 0..=fixture.out_len {
            let out = decode(fixture.kind, &fixture.input, limit)
                .unwrap_or_else(|err| panic!("{}: 상한 {limit}: {err}", fixture.name));
            assert!(out == expected[..limit], "{}: 상한 {limit}", fixture.name);
        }
    }
}

#[test]
fn huge_limit_allocates_in_proportion_to_the_data() {
    // 상한을 아주 크게 줘도 메모리는 실제 출력의 두 배, 또는 처음 잡는 크기(입력의 4배 + 4096)를 넘지 않는다.
    for fixture in load_fixtures() {
        let out = decode(fixture.kind, &fixture.input, usize::MAX).unwrap();
        let bound = (fixture.out_len * 2 + 600).max(fixture.input.len() * 4 + 4096);
        assert!(
            out.capacity() <= bound,
            "{}: 용량 {}, 출력 {}, 입력 {}",
            fixture.name,
            out.capacity(),
            fixture.out_len,
            fixture.input.len()
        );
    }
}

#[test]
fn every_strict_prefix_of_a_zlib_stream_is_truncated() {
    // 올바른 zlib 스트림을 어디서 자르든 "입력이 모자람"이어야 한다(손상으로 잘못 알리면 안 된다).
    // 블록 머리말, Huffman 코드 중간, 덧붙은 비트 중간, 끝의 Adler-32 등 모든 자리를 지난다.
    let fixtures = load_fixtures();
    let mut checked = 0;
    for fixture in &fixtures {
        if fixture.kind != Kind::Zlib && fixture.kind != Kind::Deflate {
            continue;
        }
        // 큰 입력은 모든 자리를 다 하면 오래 걸리므로 띄엄띄엄 한다.
        let step = match fixture.input.len() {
            0..=4000 => 1,
            4001..=40000 => 37,
            _ => 1009,
        };
        let mut cut = 0;
        while cut < fixture.input.len() {
            let result = decode(fixture.kind, &fixture.input[..cut], usize::MAX);
            assert_eq!(
                result,
                Err(CodecError::Truncated),
                "{}: 앞 {cut}바이트만 주었을 때",
                fixture.name
            );
            checked += 1;
            cut += step;
        }
    }
    assert!(checked > 10_000, "확인한 자리가 {checked}곳뿐이다");
}

#[test]
fn trailing_bytes_after_the_stream_are_ignored() {
    for fixture in load_fixtures() {
        if fixture.kind != Kind::Zlib && fixture.kind != Kind::Deflate {
            continue;
        }
        let mut input = fixture.input.clone();
        input.extend_from_slice(b"\xFF\x00\x12\x34 trailing bytes");
        let out = decode(fixture.kind, &input, usize::MAX)
            .unwrap_or_else(|err| panic!("{}: {err}", fixture.name));
        assert_full_output(&fixture, &out, "뒤에 바이트를 붙였을 때");
    }
}

#[test]
fn lzw_strips_decode_without_the_end_marker_too() {
    // libtiff가 쓴 스트립은 EOI로 끝난다. 마지막 바이트들을 잘라 EOI를 없애도 그때까지 푼 것이 Ok로 나온다.
    for fixture in load_fixtures() {
        if fixture.kind != Kind::Lzw {
            continue;
        }
        let expected = fixture.expected.as_ref().unwrap();
        for cut in 1..=6.min(fixture.input.len()) {
            let input = &fixture.input[..fixture.input.len() - cut];
            let out = decode(Kind::Lzw, input, usize::MAX)
                .unwrap_or_else(|err| panic!("{}: {cut}바이트 잘랐을 때: {err}", fixture.name));
            assert!(
                out.len() <= expected.len() && out == expected[..out.len()],
                "{}: {cut}바이트 잘랐을 때 앞부분이 다르다",
                fixture.name
            );
            // 잘린 만큼만 모자라야 한다(코드 하나는 길어야 수천 바이트).
            assert!(
                expected.len() - out.len() < 4096 * (cut + 1),
                "{}",
                fixture.name
            );
        }
    }
}
