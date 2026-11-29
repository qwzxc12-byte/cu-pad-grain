//! 통합 테스트가 함께 쓰는 도구: 합성 자료, 그리고 인코더와 따로 짠 작은 기준 디코더들.
//!
//! 기준 디코더는 느리지만 규격을 그대로 옮긴 것이라, 인코더가 낸 스트림을 `pg_codec`과 독립적으로 한 번 더 확인하고
//! 블록 종류·거리 같은 스트림의 속을 들여다보는 데 쓴다. 인코더가 지켜야 할 약속(빈틈없는 Huffman 코드 등)은
//! 일반 디코더보다 엄격하게 검사한다.

#![allow(dead_code)]

pub mod synth;

use pg_codec::checksum::{adler32, crc32};

// ---------------------------------------------------------------------------
// 기준 inflate
// ---------------------------------------------------------------------------

/// 기준 inflate가 스트림에서 본 것.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct InflateStats {
    /// 무압축 블록 수.
    pub stored: usize,
    /// 고정 Huffman 블록 수.
    pub fixed: usize,
    /// 동적 Huffman 블록 수.
    pub dynamic: usize,
    /// 스트림이 차지한 입력 바이트 수.
    pub consumed: usize,
    /// 글자 기호 수.
    pub literals: usize,
    /// 일치 기호 수.
    pub matches: usize,
    /// 쓰인 가장 먼 거리.
    pub max_distance: usize,
    /// 쓰인 가장 긴 일치 길이.
    pub max_length: usize,
    /// 동적 블록에서 쓰인 가장 긴 코드 길이.
    pub max_code_len: u8,
}

struct BitReader<'a> {
    data: &'a [u8],
    pos: usize,
    bit: u32,
}

impl BitReader<'_> {
    fn bit(&mut self) -> Result<u32, String> {
        let byte = *self
            .data
            .get(self.pos)
            .ok_or_else(|| "스트림이 중간에 끝났습니다".to_string())?;
        let value = u32::from(byte >> self.bit) & 1;
        self.bit += 1;
        if self.bit == 8 {
            self.bit = 0;
            self.pos += 1;
        }
        Ok(value)
    }

    fn bits(&mut self, n: u32) -> Result<u32, String> {
        let mut value = 0;
        for i in 0..n {
            value |= self.bit()? << i;
        }
        Ok(value)
    }

    fn align(&mut self) {
        if self.bit != 0 {
            self.bit = 0;
            self.pos += 1;
        }
    }
}

struct Huffman {
    count: [u16; 16],
    symbol: Vec<u16>,
}

impl Huffman {
    /// 코드 길이에서 표를 만든다. 넘치는 코드와 빈틈 있는 코드를 모두 거절한다.
    fn new(lens: &[u8], what: &str) -> Result<Self, String> {
        let mut count = [0u16; 16];
        for &l in lens {
            if l > 15 {
                return Err(format!("{what}: 코드 길이가 15를 넘습니다"));
            }
            count[usize::from(l)] += 1;
        }
        count[0] = 0;
        let mut left = 1i32;
        for &c in &count[1..] {
            left = left * 2 - i32::from(c);
            if left < 0 {
                return Err(format!("{what}: 코드가 넘칩니다"));
            }
        }
        if left != 0 {
            return Err(format!("{what}: 코드에 빈틈이 있습니다"));
        }
        let mut offset = [0u16; 16];
        for len in 1..15 {
            offset[len + 1] = offset[len] + count[len];
        }
        let mut symbol = vec![0u16; lens.iter().filter(|&&l| l != 0).count()];
        for (sym, &l) in lens.iter().enumerate() {
            if l != 0 {
                symbol[usize::from(offset[usize::from(l)])] = sym as u16;
                offset[usize::from(l)] += 1;
            }
        }
        Ok(Huffman { count, symbol })
    }

    fn decode(&self, r: &mut BitReader<'_>) -> Result<u16, String> {
        let (mut code, mut first, mut index) = (0i32, 0i32, 0i32);
        for len in 1..16 {
            code |= r.bit()? as i32;
            let count = i32::from(self.count[len]);
            if code - count < first {
                return Ok(self.symbol[(index + (code - first)) as usize]);
            }
            index += count;
            first = (first + count) << 1;
            code <<= 1;
        }
        Err("표에 없는 코드입니다".to_string())
    }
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

/// 포장 없는 DEFLATE 스트림을 규격 그대로 푼다. (원문, 스트림에서 본 것)을 돌려준다.
pub fn inflate_ref(input: &[u8]) -> Result<(Vec<u8>, InflateStats), String> {
    let mut r = BitReader {
        data: input,
        pos: 0,
        bit: 0,
    };
    let mut out: Vec<u8> = Vec::new();
    let mut stats = InflateStats::default();
    loop {
        let last = r.bit()? == 1;
        match r.bits(2)? {
            0 => {
                stats.stored += 1;
                r.align();
                let len = r.bits(16)? as usize;
                let nlen = r.bits(16)? as usize;
                if len != (!nlen & 0xFFFF) {
                    return Err("무압축 블록의 길이와 보수가 맞지 않습니다".to_string());
                }
                let body = input
                    .get(r.pos..r.pos + len)
                    .ok_or_else(|| "무압축 블록이 중간에 끝났습니다".to_string())?;
                out.extend_from_slice(body);
                r.pos += len;
            }
            kind @ (1 | 2) => {
                let (lit, dist) = if kind == 1 {
                    stats.fixed += 1;
                    let mut lens = [8u8; 288];
                    lens[144..256].fill(9);
                    lens[256..280].fill(7);
                    (
                        Huffman::new(&lens, "고정 글자·길이")?,
                        // 고정 거리 코드는 30·31번까지 5비트로 채워야 빈틈이 없다.
                        Huffman::new(&[5u8; 32], "고정 거리")?,
                    )
                } else {
                    stats.dynamic += 1;
                    let hlit = r.bits(5)? as usize + 257;
                    let hdist = r.bits(5)? as usize + 1;
                    let hclen = r.bits(4)? as usize + 4;
                    if hlit > 286 || hdist > 30 {
                        return Err("코드 수가 너무 많습니다".to_string());
                    }
                    const ORDER: [usize; 19] = [
                        16, 17, 18, 0, 8, 7, 9, 6, 10, 5, 11, 4, 12, 3, 13, 2, 14, 1, 15,
                    ];
                    let mut cl = [0u8; 19];
                    for &slot in &ORDER[..hclen] {
                        cl[slot] = r.bits(3)? as u8;
                    }
                    let cl_code = Huffman::new(&cl, "코드 길이 코드")?;
                    let mut lens: Vec<u8> = Vec::with_capacity(hlit + hdist);
                    while lens.len() < hlit + hdist {
                        let sym = cl_code.decode(&mut r)?;
                        let (value, repeat) = match sym {
                            0..=15 => (sym as u8, 1),
                            16 => {
                                let prev = *lens
                                    .last()
                                    .ok_or_else(|| "첫 기호가 반복(16)입니다".to_string())?;
                                (prev, 3 + r.bits(2)? as usize)
                            }
                            17 => (0, 3 + r.bits(3)? as usize),
                            _ => (0, 11 + r.bits(7)? as usize),
                        };
                        if lens.len() + repeat > hlit + hdist {
                            return Err("코드 길이 반복이 범위를 넘습니다".to_string());
                        }
                        lens.extend(std::iter::repeat_n(value, repeat));
                    }
                    if lens[256] == 0 {
                        return Err("블록 끝 기호에 코드가 없습니다".to_string());
                    }
                    let longest = lens.iter().copied().max().unwrap_or(0);
                    stats.max_code_len = stats.max_code_len.max(longest);
                    (
                        Huffman::new(&lens[..hlit], "글자·길이")?,
                        Huffman::new(&lens[hlit..], "거리")?,
                    )
                };
                loop {
                    let sym = usize::from(lit.decode(&mut r)?);
                    if sym < 256 {
                        out.push(sym as u8);
                        stats.literals += 1;
                    } else if sym == 256 {
                        break;
                    } else {
                        let code = sym - 257;
                        if code >= 29 {
                            return Err("쓸 수 없는 길이 기호(286·287)입니다".to_string());
                        }
                        let len = LEN_BASE[code] + r.bits(LEN_EXTRA[code])? as usize;
                        let dcode = usize::from(dist.decode(&mut r)?);
                        if dcode >= 30 {
                            return Err("쓸 수 없는 거리 기호(30·31)입니다".to_string());
                        }
                        let distance = DIST_BASE[dcode] + r.bits(DIST_EXTRA[dcode])? as usize;
                        if distance > out.len() || distance > 32_768 {
                            return Err(format!(
                                "거리 {distance}가 범위를 벗어납니다(지금까지 {}바이트)",
                                out.len()
                            ));
                        }
                        for _ in 0..len {
                            out.push(out[out.len() - distance]);
                        }
                        stats.matches += 1;
                        stats.max_distance = stats.max_distance.max(distance);
                        stats.max_length = stats.max_length.max(len);
                    }
                }
            }
            _ => return Err("블록 종류 3은 쓸 수 없습니다".to_string()),
        }
        if last {
            break;
        }
    }
    r.align();
    stats.consumed = r.pos;
    Ok((out, stats))
}

/// zlib 스트림을 푼다. 머리, 끝의 Adler-32, 남는 바이트가 없는지까지 확인한다.
pub fn zlib_ref(input: &[u8]) -> Result<(Vec<u8>, InflateStats), String> {
    if input.len() < 6 {
        return Err("zlib 스트림이 너무 짧습니다".to_string());
    }
    let (cmf, flg) = (u32::from(input[0]), u32::from(input[1]));
    if cmf != 0x78 {
        return Err(format!("CMF가 0x78이 아닙니다: {cmf:#x}"));
    }
    if !(cmf * 256 + flg).is_multiple_of(31) {
        return Err("머리의 검사 비트(FCHECK)가 맞지 않습니다".to_string());
    }
    if flg & 0x20 != 0 {
        return Err("사전(FDICT)을 쓰면 안 됩니다".to_string());
    }
    let (out, stats) = inflate_ref(&input[2..])?;
    let tail = &input[2 + stats.consumed..];
    if tail.len() != 4 {
        return Err(format!(
            "스트림 뒤에 Adler-32 4바이트가 있어야 하는데 {}바이트가 남았습니다",
            tail.len()
        ));
    }
    let stored = u32::from_be_bytes([tail[0], tail[1], tail[2], tail[3]]);
    if stored != adler32(&out) {
        return Err("Adler-32가 맞지 않습니다".to_string());
    }
    Ok((out, stats))
}

// ---------------------------------------------------------------------------
// PNG 읽기
// ---------------------------------------------------------------------------

/// PNG 파일에서 읽어 낸 것.
#[derive(Debug, Clone)]
pub struct Png {
    pub width: u32,
    pub height: u32,
    pub depth: u8,
    pub color_type: u8,
    /// 청크 이름과 내용 길이(파일에 나온 순서).
    pub chunks: Vec<(String, usize)>,
    pub plte: Vec<u8>,
    pub trns: Vec<u8>,
    /// IDAT 청크들의 내용을 이어 붙인 zlib 스트림.
    pub idat: Vec<u8>,
}

impl Png {
    /// 화소당 채널 수.
    pub fn channels(&self) -> usize {
        match self.color_type {
            0 | 3 => 1,
            4 => 2,
            2 => 3,
            6 => 4,
            other => panic!("모르는 색 종류 {other}"),
        }
    }

    /// 필터 종류 바이트를 뺀 한 행의 바이트 수.
    pub fn row_bytes(&self) -> usize {
        (self.width as usize * self.channels() * usize::from(self.depth)).div_ceil(8)
    }

    /// 필터가 "왼쪽 화소"로 보는 거리.
    pub fn bpp(&self) -> usize {
        (self.channels() * usize::from(self.depth))
            .div_ceil(8)
            .max(1)
    }
}

/// PNG의 서명, 청크 구조, 청크마다의 CRC-32, IHDR의 고정 칸을 확인하고 내용을 꺼낸다.
/// 어긋나면 panic한다(테스트 실패).
pub fn parse_png(bytes: &[u8]) -> Png {
    assert_eq!(&bytes[..8], b"\x89PNG\r\n\x1a\n", "PNG 서명");
    let mut png = Png {
        width: 0,
        height: 0,
        depth: 0,
        color_type: 0,
        chunks: Vec::new(),
        plte: Vec::new(),
        trns: Vec::new(),
        idat: Vec::new(),
    };
    let mut at = 8;
    while at < bytes.len() {
        assert!(at + 12 <= bytes.len(), "청크 머리가 잘렸다");
        let len = u32::from_be_bytes(bytes[at..at + 4].try_into().unwrap()) as usize;
        assert!(len < 1 << 31, "청크 길이는 2^31 미만이어야 한다");
        assert!(at + 12 + len <= bytes.len(), "청크 내용이 잘렸다");
        let kind = &bytes[at + 4..at + 8];
        let data = &bytes[at + 8..at + 8 + len];
        let stored = u32::from_be_bytes(bytes[at + 8 + len..at + 12 + len].try_into().unwrap());
        assert_eq!(stored, crc32(&bytes[at + 4..at + 8 + len]), "청크 CRC-32");
        let name = String::from_utf8(kind.to_vec()).expect("청크 이름은 ASCII");
        match kind {
            b"IHDR" => {
                assert_eq!(len, 13);
                png.width = u32::from_be_bytes(data[..4].try_into().unwrap());
                png.height = u32::from_be_bytes(data[4..8].try_into().unwrap());
                png.depth = data[8];
                png.color_type = data[9];
                assert_eq!(&data[10..13], &[0, 0, 0], "압축·필터·인터레이스 방식은 0");
            }
            b"PLTE" => png.plte = data.to_vec(),
            b"tRNS" => png.trns = data.to_vec(),
            b"IDAT" => png.idat.extend_from_slice(data),
            b"IEND" => {
                assert_eq!(len, 0);
                assert_eq!(at + 12, bytes.len(), "IEND 뒤에 남는 바이트가 없어야 한다");
            }
            _ => {}
        }
        png.chunks.push((name, len));
        at += 12 + len;
    }
    assert_eq!(png.chunks.first().map(|c| c.0.as_str()), Some("IHDR"));
    assert_eq!(png.chunks.last().map(|c| c.0.as_str()), Some("IEND"));
    png
}

/// Paeth 예측값(규격의 정의 그대로).
pub fn paeth(a: u8, b: u8, c: u8) -> u8 {
    let p = i32::from(a) + i32::from(b) - i32::from(c);
    let (pa, pb, pc) = (
        (p - i32::from(a)).abs(),
        (p - i32::from(b)).abs(),
        (p - i32::from(c)).abs(),
    );
    if pa <= pb && pa <= pc {
        a
    } else if pb <= pc {
        b
    } else {
        c
    }
}

/// 필터를 거친 자료를 되돌린다. (행들을 이어 붙인 필터 전 바이트, 행마다 쓰인 필터 종류)를 돌려준다.
pub fn unfilter(filtered: &[u8], row_bytes: usize, bpp: usize) -> (Vec<u8>, Vec<u8>) {
    let stride = row_bytes + 1;
    assert_eq!(
        filtered.len() % stride,
        0,
        "필터 자료 길이가 행 길이의 배수가 아니다"
    );
    let rows = filtered.len() / stride;
    let mut out = vec![0u8; rows * row_bytes];
    let mut kinds = Vec::with_capacity(rows);
    for y in 0..rows {
        let line = &filtered[y * stride..(y + 1) * stride];
        let kind = line[0];
        kinds.push(kind);
        for i in 0..row_bytes {
            let a = if i >= bpp {
                out[y * row_bytes + i - bpp]
            } else {
                0
            };
            let b = if y > 0 {
                out[(y - 1) * row_bytes + i]
            } else {
                0
            };
            let c = if y > 0 && i >= bpp {
                out[(y - 1) * row_bytes + i - bpp]
            } else {
                0
            };
            let predicted = match kind {
                0 => 0,
                1 => a,
                2 => b,
                3 => ((u16::from(a) + u16::from(b)) / 2) as u8,
                4 => paeth(a, b, c),
                other => panic!("모르는 필터 종류 {other}"),
            };
            out[y * row_bytes + i] = line[1 + i].wrapping_add(predicted);
        }
    }
    (out, kinds)
}

// ---------------------------------------------------------------------------
// JPEG 읽기(기본 DCT만)
// ---------------------------------------------------------------------------

const ZIGZAG: [usize; 64] = [
    0, 1, 8, 16, 9, 2, 3, 10, 17, 24, 32, 25, 18, 11, 4, 5, 12, 19, 26, 33, 40, 48, 41, 34, 27, 20,
    13, 6, 7, 14, 21, 28, 35, 42, 49, 56, 57, 50, 43, 36, 29, 22, 15, 23, 30, 37, 44, 51, 58, 59,
    52, 45, 38, 31, 39, 46, 53, 60, 61, 54, 47, 55, 62, 63,
];

/// JPEG 프레임의 성분 하나.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct JpegComponent {
    pub id: u8,
    pub h: usize,
    pub v: usize,
    pub quant_table: usize,
}

/// 기본 JPEG에서 읽어 낸 것.
#[derive(Debug, Clone)]
pub struct Jpeg {
    pub width: usize,
    pub height: usize,
    pub components: Vec<JpegComponent>,
    /// 양자화 표(행 우선). 파일에 없는 번호는 `None`.
    pub quant: [Option<[u16; 64]>; 4],
    /// 파일에 나온 표시(marker) 코드들(순서대로, SOI와 EOI 포함).
    pub markers: Vec<u8>,
    /// APP0의 내용(JFIF 머리).
    pub app0: Vec<u8>,
    /// 회색이면 화소당 1바이트, 색이면 화소당 RGB 3바이트.
    pub pixels: Vec<u8>,
    /// 엔트로피 부호 자료(SOS 머리 뒤부터 EOI 앞까지, 채움 바이트 포함).
    pub scan: Vec<u8>,
}

struct JpegHuffman {
    counts: [u8; 16],
    symbols: Vec<u8>,
}

struct ScanBits<'a> {
    data: &'a [u8],
    pos: usize,
    acc: u32,
    nbits: u32,
}

impl ScanBits<'_> {
    fn bit(&mut self) -> Result<u32, String> {
        if self.nbits == 0 {
            let byte = *self
                .data
                .get(self.pos)
                .ok_or_else(|| "스캔 자료가 중간에 끝났습니다".to_string())?;
            self.pos += 1;
            if byte == 0xFF {
                match self.data.get(self.pos) {
                    Some(0x00) => self.pos += 1,
                    _ => return Err("스캔 자료 안에 표시(marker)가 있습니다".to_string()),
                }
            }
            self.acc = u32::from(byte);
            self.nbits = 8;
        }
        self.nbits -= 1;
        Ok((self.acc >> self.nbits) & 1)
    }

    fn bits(&mut self, n: u32) -> Result<i32, String> {
        let mut value = 0i32;
        for _ in 0..n {
            value = (value << 1) | self.bit()? as i32;
        }
        Ok(value)
    }

    fn decode(&mut self, table: &JpegHuffman) -> Result<u8, String> {
        let mut code = 0i32;
        let mut first = 0i32;
        let mut index = 0usize;
        for &count in &table.counts {
            code = (code << 1) | self.bit()? as i32;
            let count = i32::from(count);
            if code - first < count {
                return table
                    .symbols
                    .get(index + (code - first) as usize)
                    .copied()
                    .ok_or_else(|| "Huffman 표가 잘못됐습니다".to_string());
            }
            index += count as usize;
            first = (first + count) << 1;
        }
        Err("표에 없는 Huffman 코드입니다".to_string())
    }

    /// 크기 등급 `size`의 값을 읽어 부호를 되살린다.
    fn receive_extend(&mut self, size: u32) -> Result<i32, String> {
        if size == 0 {
            return Ok(0);
        }
        let v = self.bits(size)?;
        Ok(if v < (1 << (size - 1)) {
            v - (1 << size) + 1
        } else {
            v
        })
    }
}

fn idct_block(coef: &[f64; 64]) -> [f64; 64] {
    let mut basis = [[0f64; 8]; 8];
    for (x, row) in basis.iter_mut().enumerate() {
        for (u, value) in row.iter_mut().enumerate() {
            let scale = if u == 0 { 0.5f64.sqrt() } else { 1.0 };
            *value =
                0.5 * scale * ((2 * x + 1) as f64 * u as f64 * std::f64::consts::PI / 16.0).cos();
        }
    }
    let mut tmp = [0f64; 64];
    for v in 0..8 {
        for x in 0..8 {
            tmp[v * 8 + x] = (0..8).map(|u| coef[v * 8 + u] * basis[x][u]).sum();
        }
    }
    let mut out = [0f64; 64];
    for y in 0..8 {
        for x in 0..8 {
            out[y * 8 + x] = (0..8).map(|v| tmp[v * 8 + x] * basis[y][v]).sum();
        }
    }
    out
}

/// 기본(baseline) JPEG를 푼다. 인코더가 쓰는 범위(8비트, 성분 1개 또는 3개, 스캔 하나, 재시작 표시 없음)만 다룬다.
pub fn decode_jpeg(data: &[u8]) -> Result<Jpeg, String> {
    if data.len() < 4 || data[..2] != [0xFF, 0xD8] {
        return Err("SOI로 시작하지 않습니다".to_string());
    }
    let mut jpeg = Jpeg {
        width: 0,
        height: 0,
        components: Vec::new(),
        quant: [None; 4],
        markers: vec![0xD8],
        app0: Vec::new(),
        pixels: Vec::new(),
        scan: Vec::new(),
    };
    let mut dc_tables: [Option<JpegHuffman>; 4] = [None, None, None, None];
    let mut ac_tables: [Option<JpegHuffman>; 4] = [None, None, None, None];
    let mut at = 2;
    let scan_tables: Vec<(usize, usize)>;
    loop {
        if at + 4 > data.len() || data[at] != 0xFF {
            return Err(format!("{at}번째 바이트에 표시(marker)가 없습니다"));
        }
        let marker = data[at + 1];
        let len = usize::from(u16::from_be_bytes([data[at + 2], data[at + 3]]));
        if len < 2 || at + 2 + len > data.len() {
            return Err("구획 길이가 잘못됐습니다".to_string());
        }
        let body = &data[at + 4..at + 2 + len];
        jpeg.markers.push(marker);
        at += 2 + len;
        match marker {
            0xE0 => jpeg.app0 = body.to_vec(),
            0xDB => {
                let mut rest = body;
                while !rest.is_empty() {
                    let (precision, id) = (rest[0] >> 4, usize::from(rest[0] & 15));
                    if precision != 0 || id > 3 || rest.len() < 65 {
                        return Err("양자화 표가 잘못됐습니다".to_string());
                    }
                    let mut table = [0u16; 64];
                    for (k, &pos) in ZIGZAG.iter().enumerate() {
                        table[pos] = u16::from(rest[1 + k]);
                    }
                    jpeg.quant[id] = Some(table);
                    rest = &rest[65..];
                }
            }
            0xC0 => {
                if body.len() < 6 || body[0] != 8 {
                    return Err("프레임 머리가 잘못됐습니다".to_string());
                }
                jpeg.height = usize::from(u16::from_be_bytes([body[1], body[2]]));
                jpeg.width = usize::from(u16::from_be_bytes([body[3], body[4]]));
                let count = usize::from(body[5]);
                if body.len() != 6 + 3 * count {
                    return Err("프레임 머리 길이가 성분 수와 맞지 않습니다".to_string());
                }
                for c in body[6..].as_chunks::<3>().0 {
                    jpeg.components.push(JpegComponent {
                        id: c[0],
                        h: usize::from(c[1] >> 4),
                        v: usize::from(c[1] & 15),
                        quant_table: usize::from(c[2]),
                    });
                }
            }
            0xC4 => {
                let mut rest = body;
                while !rest.is_empty() {
                    if rest.len() < 17 {
                        return Err("Huffman 표가 잘렸습니다".to_string());
                    }
                    let (class, id) = (rest[0] >> 4, usize::from(rest[0] & 15));
                    let mut counts = [0u8; 16];
                    counts.copy_from_slice(&rest[1..17]);
                    let total: usize = counts.iter().map(|&c| usize::from(c)).sum();
                    if class > 1 || id > 3 || rest.len() < 17 + total {
                        return Err("Huffman 표가 잘못됐습니다".to_string());
                    }
                    let table = JpegHuffman {
                        counts,
                        symbols: rest[17..17 + total].to_vec(),
                    };
                    if class == 0 {
                        dc_tables[id] = Some(table);
                    } else {
                        ac_tables[id] = Some(table);
                    }
                    rest = &rest[17 + total..];
                }
            }
            0xDA => {
                let count = usize::from(body.first().copied().unwrap_or(0));
                if count != jpeg.components.len() || body.len() != 4 + 2 * count {
                    return Err("스캔 머리가 프레임과 맞지 않습니다".to_string());
                }
                let mut tables = Vec::new();
                for (i, c) in body[1..1 + 2 * count].as_chunks::<2>().0.iter().enumerate() {
                    if c[0] != jpeg.components[i].id {
                        return Err("스캔의 성분 순서가 프레임과 다릅니다".to_string());
                    }
                    tables.push((usize::from(c[1] >> 4), usize::from(c[1] & 15)));
                }
                if body[1 + 2 * count..] != [0, 63, 0] {
                    return Err("스캔의 계수 범위가 0~63이 아닙니다".to_string());
                }
                scan_tables = tables;
                break;
            }
            0xE1..=0xEF | 0xFE => {}
            other => return Err(format!("다루지 않는 표시입니다: {other:#x}")),
        }
    }
    if jpeg.width == 0 || jpeg.height == 0 || jpeg.components.is_empty() {
        return Err("프레임 머리가 없습니다".to_string());
    }
    if data.len() < at + 2 || data[data.len() - 2..] != [0xFF, 0xD9] {
        return Err("EOI로 끝나지 않습니다".to_string());
    }
    jpeg.scan = data[at..data.len() - 2].to_vec();
    jpeg.markers.push(0xD9);

    let hmax = jpeg.components.iter().map(|c| c.h).max().unwrap_or(1);
    let vmax = jpeg.components.iter().map(|c| c.v).max().unwrap_or(1);
    let mcus_x = jpeg.width.div_ceil(8 * hmax);
    let mcus_y = jpeg.height.div_ceil(8 * vmax);
    let mut planes: Vec<(usize, Vec<u8>)> = jpeg
        .components
        .iter()
        .map(|c| {
            let stride = mcus_x * c.h * 8;
            (stride, vec![0u8; stride * mcus_y * c.v * 8])
        })
        .collect();
    let mut reader = ScanBits {
        data: &jpeg.scan,
        pos: 0,
        acc: 0,
        nbits: 0,
    };
    let mut pred = vec![0i32; jpeg.components.len()];
    for my in 0..mcus_y {
        for mx in 0..mcus_x {
            for (ci, comp) in jpeg.components.iter().enumerate() {
                let quant = jpeg.quant[comp.quant_table]
                    .ok_or_else(|| "양자화 표가 없습니다".to_string())?;
                let dc = dc_tables[scan_tables[ci].0]
                    .as_ref()
                    .ok_or_else(|| "DC 표가 없습니다".to_string())?;
                let ac = ac_tables[scan_tables[ci].1]
                    .as_ref()
                    .ok_or_else(|| "AC 표가 없습니다".to_string())?;
                for by in 0..comp.v {
                    for bx in 0..comp.h {
                        let mut coef = [0f64; 64];
                        let size = u32::from(reader.decode(dc)?);
                        if size > 11 {
                            return Err("DC 크기 등급이 11을 넘습니다".to_string());
                        }
                        pred[ci] += reader.receive_extend(size)?;
                        coef[0] = f64::from(pred[ci]) * f64::from(quant[0]);
                        let mut k = 1;
                        while k < 64 {
                            let rs = reader.decode(ac)?;
                            let (run, size) = (usize::from(rs >> 4), u32::from(rs & 15));
                            if size == 0 {
                                if run == 15 {
                                    k += 16;
                                    continue;
                                }
                                break;
                            }
                            k += run;
                            if k > 63 {
                                return Err("AC 계수가 블록을 넘어갑니다".to_string());
                            }
                            let pos = ZIGZAG[k];
                            coef[pos] =
                                f64::from(reader.receive_extend(size)?) * f64::from(quant[pos]);
                            k += 1;
                        }
                        let samples = idct_block(&coef);
                        let (stride, plane) = &mut planes[ci];
                        let x0 = (mx * comp.h + bx) * 8;
                        let y0 = (my * comp.v + by) * 8;
                        for y in 0..8 {
                            for x in 0..8 {
                                let value = (samples[y * 8 + x] + 128.0).round().clamp(0.0, 255.0);
                                plane[(y0 + y) * *stride + x0 + x] = value as u8;
                            }
                        }
                    }
                }
            }
        }
    }
    // 남은 비트는 모두 1이어야 하고, 스캔 자료를 남김없이 써야 한다.
    while reader.nbits > 0 {
        if reader.bit()? != 1 {
            return Err("끝의 채움 비트가 1이 아닙니다".to_string());
        }
    }
    if reader.pos != jpeg.scan.len() {
        return Err(format!(
            "스캔 자료가 {}바이트 남았습니다",
            jpeg.scan.len() - reader.pos
        ));
    }

    let (w, h) = (jpeg.width, jpeg.height);
    if jpeg.components.len() == 1 {
        let (stride, plane) = &planes[0];
        for y in 0..h {
            jpeg.pixels
                .extend_from_slice(&plane[y * stride..y * stride + w]);
        }
    } else if jpeg.components.len() == 3 {
        let sample = |ci: usize, x: usize, y: usize| -> f64 {
            let comp = &jpeg.components[ci];
            let (stride, plane) = &planes[ci];
            f64::from(plane[(y * comp.v / vmax) * stride + x * comp.h / hmax])
        };
        for y in 0..h {
            for x in 0..w {
                let (yy, cb, cr) = (
                    sample(0, x, y),
                    sample(1, x, y) - 128.0,
                    sample(2, x, y) - 128.0,
                );
                let rgb = [
                    yy + 1.402 * cr,
                    yy - 0.344_136 * cb - 0.714_136 * cr,
                    yy + 1.772 * cb,
                ];
                for value in rgb {
                    jpeg.pixels.push(value.round().clamp(0.0, 255.0) as u8);
                }
            }
        }
    } else {
        return Err("성분 수는 1 또는 3이어야 합니다".to_string());
    }
    Ok(jpeg)
}

/// 두 8비트 영상의 PSNR(dB). 완전히 같으면 무한대.
pub fn psnr(a: &[u8], b: &[u8]) -> f64 {
    assert_eq!(a.len(), b.len());
    let mut sum = 0u64;
    for (&x, &y) in a.iter().zip(b) {
        let d = i64::from(x) - i64::from(y);
        sum += (d * d) as u64;
    }
    if sum == 0 {
        return f64::INFINITY;
    }
    let mse = sum as f64 / a.len() as f64;
    10.0 * (255.0f64 * 255.0 / mse).log10()
}

// ---------------------------------------------------------------------------
// ZIP 읽기
// ---------------------------------------------------------------------------

/// ZIP 항목 하나(중앙 디렉터리 기준. 지역 머리와 같은지는 읽을 때 확인한다).
#[derive(Debug, Clone)]
pub struct ZipEntry {
    pub name: String,
    pub version_made_by: u16,
    pub version_needed: u16,
    pub flags: u16,
    pub method: u16,
    pub time: u16,
    pub date: u16,
    pub crc: u32,
    pub compressed_size: u32,
    pub size: u32,
    pub external_attributes: u32,
    pub offset: u32,
    /// 파일에 담긴 그대로의(압축된) 내용.
    pub stored_bytes: Vec<u8>,
}

fn le16(bytes: &[u8], at: usize) -> Result<u16, String> {
    bytes
        .get(at..at + 2)
        .map(|b| u16::from_le_bytes([b[0], b[1]]))
        .ok_or_else(|| "ZIP이 중간에 끝났습니다".to_string())
}

fn le32(bytes: &[u8], at: usize) -> Result<u32, String> {
    bytes
        .get(at..at + 4)
        .map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]))
        .ok_or_else(|| "ZIP이 중간에 끝났습니다".to_string())
}

/// ZIP 파일의 끝 기록, 중앙 디렉터리, 지역 머리를 읽어 서로 맞는지 확인하고 항목들을 돌려준다.
/// 주석 없는 ZIP만 다룬다(인코더가 주석을 쓰지 않는다).
pub fn read_zip(bytes: &[u8]) -> Result<Vec<ZipEntry>, String> {
    if bytes.len() < 22 {
        return Err("ZIP이 너무 짧습니다".to_string());
    }
    let end = bytes.len() - 22;
    if le32(bytes, end)? != 0x0605_4B50 {
        return Err("끝 기록의 서명이 없습니다".to_string());
    }
    if le16(bytes, end + 4)? != 0 || le16(bytes, end + 6)? != 0 || le16(bytes, end + 20)? != 0 {
        return Err("디스크 번호와 주석 길이는 0이어야 합니다".to_string());
    }
    let count = usize::from(le16(bytes, end + 8)?);
    if usize::from(le16(bytes, end + 10)?) != count {
        return Err("끝 기록의 두 항목 수가 다릅니다".to_string());
    }
    let central_size = le32(bytes, end + 12)? as usize;
    let central_offset = le32(bytes, end + 16)? as usize;
    if central_offset + central_size != end {
        return Err("중앙 디렉터리가 끝 기록 바로 앞에 있지 않습니다".to_string());
    }
    let mut entries = Vec::with_capacity(count);
    let mut at = central_offset;
    let mut expected_local = 0usize;
    for _ in 0..count {
        if le32(bytes, at)? != 0x0201_4B50 {
            return Err("중앙 디렉터리 항목의 서명이 없습니다".to_string());
        }
        let name_len = usize::from(le16(bytes, at + 28)?);
        let extra_len = usize::from(le16(bytes, at + 30)?);
        let comment_len = usize::from(le16(bytes, at + 32)?);
        if extra_len != 0 || comment_len != 0 || le16(bytes, at + 34)? != 0 {
            return Err("추가 필드·주석·디스크 번호는 비어 있어야 합니다".to_string());
        }
        let name_bytes = bytes
            .get(at + 46..at + 46 + name_len)
            .ok_or_else(|| "항목 이름이 잘렸습니다".to_string())?;
        let name = String::from_utf8(name_bytes.to_vec())
            .map_err(|_| "항목 이름이 UTF-8이 아닙니다".to_string())?;
        let mut entry = ZipEntry {
            name,
            version_made_by: le16(bytes, at + 4)?,
            version_needed: le16(bytes, at + 6)?,
            flags: le16(bytes, at + 8)?,
            method: le16(bytes, at + 10)?,
            time: le16(bytes, at + 12)?,
            date: le16(bytes, at + 14)?,
            crc: le32(bytes, at + 16)?,
            compressed_size: le32(bytes, at + 20)?,
            size: le32(bytes, at + 24)?,
            external_attributes: le32(bytes, at + 38)?,
            offset: le32(bytes, at + 42)?,
            stored_bytes: Vec::new(),
        };
        // 지역 머리: 중앙 디렉터리와 같은 값이어야 하고, 항목들이 빈틈없이 이어져야 한다.
        let local = entry.offset as usize;
        if local != expected_local {
            return Err(format!(
                "항목 {}의 위치가 앞 항목 끝과 다릅니다",
                entry.name
            ));
        }
        if le32(bytes, local)? != 0x0403_4B50 {
            return Err("지역 머리의 서명이 없습니다".to_string());
        }
        let same = le16(bytes, local + 4)? == entry.version_needed
            && le16(bytes, local + 6)? == entry.flags
            && le16(bytes, local + 8)? == entry.method
            && le16(bytes, local + 10)? == entry.time
            && le16(bytes, local + 12)? == entry.date
            && le32(bytes, local + 14)? == entry.crc
            && le32(bytes, local + 18)? == entry.compressed_size
            && le32(bytes, local + 22)? == entry.size
            && usize::from(le16(bytes, local + 26)?) == name_len
            && le16(bytes, local + 28)? == 0
            && bytes.get(local + 30..local + 30 + name_len) == Some(name_bytes);
        if !same {
            return Err(format!(
                "항목 {}의 지역 머리가 중앙 디렉터리와 다릅니다",
                entry.name
            ));
        }
        let body_at = local + 30 + name_len;
        let body = bytes
            .get(body_at..body_at + entry.compressed_size as usize)
            .ok_or_else(|| "항목 내용이 잘렸습니다".to_string())?;
        entry.stored_bytes = body.to_vec();
        expected_local = body_at + body.len();
        entries.push(entry);
        at += 46 + name_len;
    }
    if at != end {
        return Err("중앙 디렉터리 크기가 항목들과 맞지 않습니다".to_string());
    }
    if expected_local != central_offset {
        return Err("마지막 항목과 중앙 디렉터리 사이에 빈틈이 있습니다".to_string());
    }
    Ok(entries)
}
