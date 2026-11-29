//! 통합 테스트들이 함께 쓰는 도구: 기준 자료 읽기, 고정 시드 난수, 입력 변형, 기준 구현, 시험용 부호기.
#![allow(dead_code)]

pub mod build;
pub mod reference;

use pg_codec::CodecError;
use pg_codec::checksum::crc32;
use std::path::PathBuf;

/// 압축 종류.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Kind {
    Zlib,
    Deflate,
    Lzw,
    PackBits,
}

impl Kind {
    pub const ALL: [Kind; 4] = [Kind::Zlib, Kind::Deflate, Kind::Lzw, Kind::PackBits];
}

/// 기준 자료 하나.
pub struct Fixture {
    pub name: String,
    pub kind: Kind,
    pub input: Vec<u8>,
    pub out_len: usize,
    pub out_crc: u32,
    /// 기대 출력. 큰 자료는 길이와 CRC-32만 있다.
    pub expected: Option<Vec<u8>>,
}

pub fn fixture_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests")
        .join("fixtures")
}

pub fn read_fixture_file(name: &str) -> Vec<u8> {
    let path = fixture_dir().join(name);
    std::fs::read(&path).unwrap_or_else(|err| panic!("{} 읽기 실패: {err}", path.display()))
}

/// 주석(#)과 빈 줄을 뺀 목록 파일의 줄들을 칸으로 나눠 돌려준다.
pub fn read_table(name: &str) -> Vec<Vec<String>> {
    let text = String::from_utf8(read_fixture_file(name)).expect("목록은 UTF-8이어야 한다");
    text.lines()
        .map(str::trim)
        .filter(|line| !line.is_empty() && !line.starts_with('#'))
        .map(|line| line.split_whitespace().map(str::to_string).collect())
        .collect()
}

pub fn load_fixtures() -> Vec<Fixture> {
    let mut fixtures = Vec::new();
    for cols in read_table("MANIFEST.txt") {
        assert_eq!(cols.len(), 6, "목록의 칸 수가 맞지 않는다: {cols:?}");
        let kind = match cols[1].as_str() {
            "zlib" => Kind::Zlib,
            "deflate" => Kind::Deflate,
            "lzw" => Kind::Lzw,
            "packbits" => Kind::PackBits,
            other => panic!("모르는 종류: {other}"),
        };
        let input = read_fixture_file(&format!("{}.bin", cols[0]));
        assert_eq!(
            input.len(),
            cols[2].parse::<usize>().unwrap(),
            "{}: 입력 길이",
            cols[0]
        );
        let out_len: usize = cols[3].parse().unwrap();
        let out_crc = u32::from_str_radix(&cols[4], 16).unwrap();
        let expected = (cols[5] != "-").then(|| read_fixture_file(&cols[5]));
        if let Some(expected) = &expected {
            assert_eq!(expected.len(), out_len, "{}: 기대 출력 길이", cols[0]);
            assert_eq!(crc32(expected), out_crc, "{}: 기대 출력 CRC-32", cols[0]);
        }
        fixtures.push(Fixture {
            name: cols[0].clone(),
            kind,
            input,
            out_len,
            out_crc,
            expected,
        });
    }
    assert!(!fixtures.is_empty(), "기준 자료가 없다");
    fixtures
}

/// 종류에 맞는 해제 함수를 부른다.
pub fn decode(kind: Kind, input: &[u8], max_output: usize) -> Result<Vec<u8>, CodecError> {
    match kind {
        Kind::Zlib => pg_codec::inflate::zlib_decompress(input, max_output),
        Kind::Deflate => pg_codec::inflate::inflate_raw(input, max_output),
        Kind::Lzw => pg_codec::lzw::decode_tiff_lzw(input, max_output),
        Kind::PackBits => pg_codec::packbits::decode_packbits(input, max_output),
    }
}

/// 빠른 구현의 결과가 기준 구현의 기대와 같은지 확인한다(오류는 종류만 비교).
pub fn assert_matches_reference(kind: Kind, input: &[u8], max_output: usize, what: &str) {
    let expectation = reference::Expectation::new(kind, input, max_output);
    assert_matches_expectation(kind, input, max_output, &expectation, what);
}

/// 기준 구현을 이미 돌려 둔 결과와 비교한다(같은 입력을 여러 상한으로 볼 때 쓴다).
pub fn assert_matches_expectation(
    kind: Kind,
    input: &[u8],
    max_output: usize,
    expectation: &reference::Expectation,
    what: &str,
) {
    let got = decode(kind, input, max_output);
    let want = expectation.at(max_output);
    match (&got, &want) {
        (Ok(a), Ok(b)) => {
            assert!(
                a == b,
                "{what}: 출력이 다르다(길이 {} / 기대 {})",
                a.len(),
                b.len()
            );
            assert!(a.len() <= max_output, "{what}: 출력이 상한을 넘었다");
            assert!(
                a.capacity() <= max_output,
                "{what}: 용량 {}이 상한 {max_output}을 넘었다",
                a.capacity()
            );
        }
        (Err(a), Err(b)) => assert!(
            reference::same_kind(a, b),
            "{what}: 오류 종류가 다르다({a:?} / 기대 {b:?})"
        ),
        _ => panic!(
            "{what}: 결과가 다르다({} / 기대 {})",
            describe(&got),
            describe(&want)
        ),
    }
}

fn describe(result: &Result<Vec<u8>, CodecError>) -> String {
    match result {
        Ok(out) => format!("Ok({}바이트)", out.len()),
        Err(err) => format!("Err({err:?})"),
    }
}

/// 고정 시드 난수(SplitMix64). 테스트 결과가 실행할 때마다 같도록 표준 난수 대신 쓴다.
pub struct Rng(u64);

impl Rng {
    pub fn new(seed: u64) -> Self {
        Rng(seed)
    }

    pub fn next_u64(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }

    /// 0 이상 `n` 미만. `n`은 1 이상.
    pub fn below(&mut self, n: usize) -> usize {
        (self.next_u64() % n as u64) as usize
    }

    pub fn byte(&mut self) -> u8 {
        (self.next_u64() >> 24) as u8
    }

    pub fn bytes(&mut self, n: usize) -> Vec<u8> {
        (0..n).map(|_| self.byte()).collect()
    }

    /// 길이가 `min` 이상 `min + span` 미만인 임의의 바이트열.
    pub fn some_bytes(&mut self, min: usize, span: usize) -> Vec<u8> {
        let n = min + self.below(span);
        self.bytes(n)
    }
}

/// 변형할 위치를 고른다. 머리말이 있는 앞쪽과 끝맺음이 있는 뒤쪽을 더 자주 고른다.
fn pick_position(rng: &mut Rng, len: usize) -> usize {
    match rng.below(10) {
        0..=2 => rng.below(len.min(64)),
        3 => len - 1 - rng.below(len.min(8)),
        _ => rng.below(len),
    }
}

/// 입력을 조금 망가뜨린다: 비트 뒤집기, 자르기, 임의 바이트로 바꾸기, 지우기, 끼워 넣기, 되풀이.
pub fn mutate(rng: &mut Rng, input: &[u8]) -> Vec<u8> {
    let mut data = input.to_vec();
    if data.is_empty() {
        let n = rng.below(8);
        return rng.bytes(n);
    }
    match rng.below(9) {
        0 | 1 => {
            let p = pick_position(rng, data.len());
            data[p] ^= 1 << rng.below(8);
        }
        2 => {
            for _ in 0..2 + rng.below(6) {
                let p = pick_position(rng, data.len());
                data[p] ^= 1 << rng.below(8);
            }
        }
        3 => {
            let p = pick_position(rng, data.len());
            data.truncate(p);
        }
        4 => {
            let p = pick_position(rng, data.len());
            data[p] = rng.byte();
        }
        5 => {
            let p = pick_position(rng, data.len());
            let n = (1 + rng.below(16)).min(data.len() - p);
            for byte in &mut data[p..p + n] {
                *byte = rng.byte();
            }
        }
        6 => {
            let p = pick_position(rng, data.len());
            let n = (1 + rng.below(8)).min(data.len() - p);
            data.drain(p..p + n);
        }
        7 => {
            let p = pick_position(rng, data.len());
            let n = 1 + rng.below(8);
            let extra = rng.bytes(n);
            data.splice(p..p, extra);
        }
        _ => {
            let p = pick_position(rng, data.len());
            let n = (1 + rng.below(32)).min(data.len() - p);
            let chunk = data[p..p + n].to_vec();
            data.splice(p..p, chunk);
        }
    }
    data
}
