//! 시험용 압축 스트림을 손으로 만드는 도구: DEFLATE 비트 쓰기와 블록, TIFF LZW 부호기, PackBits 부호기.
//! 압축률은 따지지 않는다. 해제기가 만나야 할 모양을 정확히 만들어 내는 것이 목적이다.

use super::Rng;
use pg_codec::checksum::adler32;
use std::collections::HashMap;

// --------------------------------------------------------------------------
// DEFLATE
// --------------------------------------------------------------------------

/// DEFLATE 방식(낮은 비트부터 채움)의 비트 쓰기.
#[derive(Default)]
pub struct BitWriter {
    bytes: Vec<u8>,
    used: u32,
}

impl BitWriter {
    pub fn new() -> Self {
        Self::default()
    }

    /// 값의 낮은 `n`비트를 낮은 비트부터 쓴다(머리말 값, 덧붙은 비트).
    pub fn bits(&mut self, value: u32, n: u32) {
        for i in 0..n {
            if self.used == 0 {
                self.bytes.push(0);
            }
            let bit = ((value >> i) & 1) as u8;
            *self.bytes.last_mut().unwrap() |= bit << self.used;
            self.used = (self.used + 1) % 8;
        }
    }

    /// 길이 `len`인 Huffman 코드를 높은 비트부터 쓴다.
    pub fn code(&mut self, code: u32, len: u32) {
        for i in (0..len).rev() {
            self.bits((code >> i) & 1, 1);
        }
    }

    /// 다음 바이트 경계까지 0으로 채운다.
    pub fn align(&mut self) {
        self.used = 0;
    }

    /// 바이트 경계에서 바이트들을 그대로 쓴다.
    pub fn raw(&mut self, data: &[u8]) {
        assert_eq!(self.used, 0);
        self.bytes.extend_from_slice(data);
    }

    pub fn bit_len(&self) -> usize {
        self.bytes.len() * 8
            - if self.used == 0 {
                0
            } else {
                8 - self.used as usize
            }
    }

    pub fn finish(self) -> Vec<u8> {
        self.bytes
    }
}

/// RFC 1951 3.2.2의 방법으로 코드 길이에서 코드를 정한다(길이 0은 코드 없음).
pub fn canonical_codes(lens: &[u8]) -> Vec<u32> {
    let mut count = [0u32; 16];
    for &len in lens {
        count[usize::from(len)] += 1;
    }
    count[0] = 0;
    let mut next = [0u32; 16];
    let mut code = 0;
    for len in 1..16 {
        code = (code + count[len - 1]) << 1;
        next[len] = code;
    }
    lens.iter()
        .map(|&len| {
            if len == 0 {
                0
            } else {
                let c = next[usize::from(len)];
                next[usize::from(len)] += 1;
                c
            }
        })
        .collect()
}

pub fn fixed_litlen_lens() -> Vec<u8> {
    let mut lens = vec![8u8; 288];
    lens[144..256].fill(9);
    lens[256..280].fill(7);
    lens
}

pub fn fixed_dist_lens() -> Vec<u8> {
    vec![5u8; 32]
}

const LEN_BASE: [usize; 29] = [
    3, 4, 5, 6, 7, 8, 9, 10, 11, 13, 15, 17, 19, 23, 27, 31, 35, 43, 51, 59, 67, 83, 99, 115, 131,
    163, 195, 227, 258,
];
const LEN_EXTRA: [u32; 29] = [
    0, 0, 0, 0, 0, 0, 0, 0, 1, 1, 1, 1, 2, 2, 2, 2, 3, 3, 3, 3, 4, 4, 4, 4, 5, 5, 5, 5, 0,
];
const DIST_BASE: [usize; 30] = [
    1, 2, 3, 4, 5, 7, 9, 13, 17, 25, 33, 49, 65, 97, 129, 193, 257, 385, 513, 769, 1025, 1537,
    2049, 3073, 4097, 6145, 8193, 12289, 16385, 24577,
];
const DIST_EXTRA: [u32; 30] = [
    0, 0, 0, 0, 1, 1, 2, 2, 3, 3, 4, 4, 5, 5, 6, 6, 7, 7, 8, 8, 9, 9, 10, 10, 11, 11, 12, 12, 13,
    13,
];

/// 길이(3..=258)를 (기호, 덧붙은 비트 수, 덧붙은 값)으로 바꾼다.
pub fn length_symbol(len: usize) -> (usize, u32, u32) {
    assert!((3..=258).contains(&len));
    if len == 258 {
        return (285, 0, 0);
    }
    let index = (0..28).rev().find(|&i| LEN_BASE[i] <= len).unwrap();
    (
        257 + index,
        LEN_EXTRA[index],
        (len - LEN_BASE[index]) as u32,
    )
}

/// 거리(1..=32768)를 (기호, 덧붙은 비트 수, 덧붙은 값)으로 바꾼다.
pub fn distance_symbol(dist: usize) -> (usize, u32, u32) {
    assert!((1..=32768).contains(&dist));
    let index = (0..30).rev().find(|&i| DIST_BASE[i] <= dist).unwrap();
    (index, DIST_EXTRA[index], (dist - DIST_BASE[index]) as u32)
}

/// 길이 기호(257..=285)가 나타내는 길이의 범위 (가장 짧은 것, 가장 긴 것).
pub fn length_range(symbol: usize) -> (usize, usize) {
    assert!((257..=285).contains(&symbol));
    let index = symbol - 257;
    if index == 28 {
        return (258, 258);
    }
    // 284번 기호는 덧붙은 비트로 258까지 나타낼 수 있지만 258은 285번 기호로 쓴다.
    (
        LEN_BASE[index],
        (LEN_BASE[index] + (1 << LEN_EXTRA[index]) - 1).min(257),
    )
}

/// 거리 기호(0..=29)가 나타내는 거리의 범위 (가장 가까운 것, 가장 먼 것).
pub fn distance_range(symbol: usize) -> (usize, usize) {
    assert!(symbol < 30);
    (
        DIST_BASE[symbol],
        DIST_BASE[symbol] + (1 << DIST_EXTRA[symbol]) - 1,
    )
}

/// 압축된 내용의 한 조각.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Token {
    Lit(u8),
    Match { len: usize, dist: usize },
}

/// 토큰들을 풀었을 때 나와야 하는 바이트열.
pub fn expand(tokens: &[Token]) -> Vec<u8> {
    let mut out = Vec::new();
    for &token in tokens {
        match token {
            Token::Lit(byte) => out.push(byte),
            Token::Match { len, dist } => {
                for _ in 0..len {
                    out.push(out[out.len() - dist]);
                }
            }
        }
    }
    out
}

/// 토큰들과 블록 끝 기호를 주어진 코드 길이의 Huffman 코드로 쓴다.
pub fn write_tokens(w: &mut BitWriter, tokens: &[Token], lit_lens: &[u8], dist_lens: &[u8]) {
    let lit_codes = canonical_codes(lit_lens);
    let dist_codes = canonical_codes(dist_lens);
    let put = |w: &mut BitWriter, codes: &[u32], lens: &[u8], symbol: usize| {
        assert!(lens[symbol] != 0, "기호 {symbol}에 코드가 없다");
        w.code(codes[symbol], u32::from(lens[symbol]));
    };
    for &token in tokens {
        match token {
            Token::Lit(byte) => put(w, &lit_codes, lit_lens, usize::from(byte)),
            Token::Match { len, dist } => {
                let (symbol, extra_bits, extra) = length_symbol(len);
                put(w, &lit_codes, lit_lens, symbol);
                w.bits(extra, extra_bits);
                let (symbol, extra_bits, extra) = distance_symbol(dist);
                put(w, &dist_codes, dist_lens, symbol);
                w.bits(extra, extra_bits);
            }
        }
    }
    put(w, &lit_codes, lit_lens, 256);
}

/// 고정 Huffman 블록 하나.
pub fn fixed_block(w: &mut BitWriter, tokens: &[Token], last: bool) {
    w.bits(u32::from(last), 1);
    w.bits(1, 2);
    write_tokens(w, tokens, &fixed_litlen_lens(), &fixed_dist_lens());
}

/// stored 블록 하나(65535바이트 이하).
pub fn stored_block(w: &mut BitWriter, data: &[u8], last: bool) {
    assert!(data.len() <= 0xFFFF);
    w.bits(u32::from(last), 1);
    w.bits(0, 2);
    w.align();
    let len = data.len() as u16;
    w.raw(&len.to_le_bytes());
    w.raw(&(!len).to_le_bytes());
    w.raw(data);
}

/// dynamic 블록의 머리말. 코드 길이 코드는 기호 0..=15에 4비트씩 주는 단순한 것을 쓰고 반복 기호는 쓰지 않는다.
/// `lit_lens`는 257~286개, `dist_lens`는 1~30개.
pub fn dynamic_header(w: &mut BitWriter, lit_lens: &[u8], dist_lens: &[u8], last: bool) {
    assert!((257..=288).contains(&lit_lens.len()));
    assert!((1..=32).contains(&dist_lens.len()));
    w.bits(u32::from(last), 1);
    w.bits(2, 2);
    w.bits((lit_lens.len() - 257) as u32, 5);
    w.bits((dist_lens.len() - 1) as u32, 5);
    w.bits(19 - 4, 4);
    // 순서: 16, 17, 18, 0, 8, 7, 9, 6, 10, 5, 11, 4, 12, 3, 13, 2, 14, 1, 15
    for index in 0..19 {
        w.bits(if index < 3 { 0 } else { 4 }, 3);
    }
    for &len in lit_lens.iter().chain(dist_lens) {
        assert!(len <= 15);
        // 4비트 코드 16개: 코드값이 곧 기호값이다.
        w.code(u32::from(len), 4);
    }
}

/// dynamic 블록 하나.
pub fn dynamic_block(
    w: &mut BitWriter,
    tokens: &[Token],
    lit_lens: &[u8],
    dist_lens: &[u8],
    last: bool,
) {
    dynamic_header(w, lit_lens, dist_lens, last);
    write_tokens(w, tokens, lit_lens, dist_lens);
}

/// 포장 없는 DEFLATE 스트림에 zlib 머리말과 Adler-32를 붙인다.
pub fn zlib_wrap(deflate: &[u8], original: &[u8]) -> Vec<u8> {
    let mut out = vec![0x78, 0x9C];
    out.extend_from_slice(deflate);
    out.extend_from_slice(&adler32(original).to_be_bytes());
    out
}

/// 기호 `n`개 가운데 `used`개에 길이를 주어, 빈 코드가 없는(완전한) 임의의 코드 길이 집합을 만든다.
/// 길이는 `max_len`을 넘지 않는다. `must`에 든 기호는 반드시 코드를 받는다.
pub fn random_complete_lens(
    rng: &mut Rng,
    n: usize,
    used: usize,
    max_len: u8,
    must: &[usize],
) -> Vec<u8> {
    assert!(used >= 2 && used <= n && used >= must.len());
    assert!((1usize << max_len) >= used);
    // 잎 하나에서 시작해, 아무 잎이나 둘로 쪼개기를 되풀이한다(깊이는 max_len까지).
    let mut leaves: Vec<u8> = vec![0];
    while leaves.len() < used {
        let splittable: Vec<usize> = (0..leaves.len()).filter(|&i| leaves[i] < max_len).collect();
        let pick = splittable[rng.below(splittable.len())];
        leaves[pick] += 1;
        let depth = leaves[pick];
        leaves.push(depth);
    }
    // 길이를 받을 기호를 고른다.
    let mut symbols: Vec<usize> = must.to_vec();
    let mut rest: Vec<usize> = (0..n).filter(|s| !must.contains(s)).collect();
    while symbols.len() < used {
        let k = rng.below(rest.len());
        symbols.push(rest.swap_remove(k));
    }
    // 길이를 섞어서 나눠 준다.
    for i in (1..leaves.len()).rev() {
        leaves.swap(i, rng.below(i + 1));
    }
    let mut lens = vec![0u8; n];
    for (symbol, depth) in symbols.into_iter().zip(leaves) {
        lens[symbol] = depth;
    }
    lens
}

// --------------------------------------------------------------------------
// TIFF LZW
// --------------------------------------------------------------------------

/// LZW 방식(높은 비트부터 채움)의 비트 쓰기.
#[derive(Default)]
pub struct MsbWriter {
    bytes: Vec<u8>,
    used: u32,
}

impl MsbWriter {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn put(&mut self, value: u32, n: u32) {
        for i in (0..n).rev() {
            if self.used == 0 {
                self.bytes.push(0);
            }
            let bit = ((value >> i) & 1) as u8;
            *self.bytes.last_mut().unwrap() |= bit << (7 - self.used);
            self.used = (self.used + 1) % 8;
        }
    }

    pub fn finish(self) -> Vec<u8> {
        self.bytes
    }
}

/// 시험용 LZW 부호기의 선택 사항.
#[derive(Clone, Copy)]
pub struct LzwOptions {
    /// 맨 앞에 ClearCode를 쓴다(표준).
    pub initial_clear: bool,
    /// 사전이 차면(4094번을 넣을 차례) ClearCode를 쓰고 새로 시작한다(표준).
    /// 끄면 사전이 가득 찬 뒤에도 ClearCode 없이 12비트 코드를 계속 쓴다.
    pub clear_when_full: bool,
    /// 끝에 EOI를 쓴다(표준).
    pub eoi: bool,
}

impl LzwOptions {
    pub const STANDARD: LzwOptions = LzwOptions {
        initial_clear: true,
        clear_when_full: true,
        eoi: true,
    };
}

/// TIFF 6.0 LZW 부호기(libtiff와 같은 시점에 코드 폭을 늘린다).
pub fn lzw_encode(data: &[u8], options: LzwOptions) -> Vec<u8> {
    let mut w = MsbWriter::new();
    let mut table: HashMap<(u32, u8), u32> = HashMap::new();
    let mut next = 258u32;
    let mut width = 9u32;
    if options.initial_clear {
        w.put(256, width);
    }
    // 코드 하나를 쓴 뒤 "사전에 하나 넣은" 효과를 반영한다. ClearCode를 썼으면 true.
    let after_code = |w: &mut MsbWriter, next: &mut u32, width: &mut u32| -> bool {
        if options.clear_when_full && *next == 4094 {
            w.put(256, *width);
            *next = 258;
            *width = 9;
            true
        } else {
            if *next > (1 << *width) - 1 && *width < 12 {
                *width += 1;
            }
            false
        }
    };
    let mut current: Option<u32> = None;
    for &byte in data {
        let Some(prefix) = current else {
            current = Some(u32::from(byte));
            continue;
        };
        if let Some(&code) = table.get(&(prefix, byte)) {
            current = Some(code);
            continue;
        }
        w.put(prefix, width);
        if next < 4096 {
            table.insert((prefix, byte), next);
            next += 1;
            if after_code(&mut w, &mut next, &mut width) {
                table.clear();
            }
        }
        current = Some(u32::from(byte));
    }
    if let Some(prefix) = current {
        w.put(prefix, width);
        if next < 4096 {
            next += 1;
            after_code(&mut w, &mut next, &mut width);
        }
    }
    if options.eoi {
        w.put(257, width);
    }
    w.finish()
}

// --------------------------------------------------------------------------
// PackBits
// --------------------------------------------------------------------------

/// PackBits 부호기. 같은 바이트가 2번 이상 이어지면 되풀이 런으로, 나머지는 그대로 옮기는 런으로 쓴다.
/// `rng`를 주면 런을 임의의 짧은 조각으로 나누고 가끔 아무 일도 하지 않는 머리 바이트(-128)를 끼워 넣는다.
pub fn packbits_encode(data: &[u8], mut rng: Option<&mut Rng>) -> Vec<u8> {
    let mut out = Vec::new();
    let mut i = 0;
    while i < data.len() {
        if let Some(r) = rng.as_deref_mut()
            && r.below(9) == 0
        {
            out.push(0x80);
        }
        let mut run = 1;
        while i + run < data.len() && data[i + run] == data[i] && run < 128 {
            run += 1;
        }
        if run >= 2 {
            if let Some(r) = rng.as_deref_mut() {
                run = 2 + r.below(run - 1);
            }
            out.push((257 - run) as u8);
            out.push(data[i]);
            i += run;
            continue;
        }
        let mut n = 1;
        while i + n < data.len() && n < 128 && data[i + n] != data[i + n - 1] {
            n += 1;
        }
        if let Some(r) = rng.as_deref_mut() {
            n = 1 + r.below(n);
        }
        out.push((n - 1) as u8);
        out.extend_from_slice(&data[i..i + n]);
        i += n;
    }
    out
}
