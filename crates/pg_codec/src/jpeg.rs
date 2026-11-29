//! JPEG 디코더(ITU-T T.81). 결과는 회색 한 채널([`GrayImage`], 8비트)이다.
//!
//! 지원 범위
//! - 허프만 부호화: baseline(SOF0), extended(SOF1, 8비트 정밀도만), progressive(SOF2)
//! - 성분 1개(회색), 3개(YCbCr. Adobe 표시가 RGB라고 하면 RGB)
//! - 표본화 비율: 각 성분의 비율이 최대 비율을 나누어떨어지게 하는 모든 조합(4:4:4, 4:2:2, 4:2:0, 4:4:0 등)
//! - restart 간격(DRI)과 RST 표시, 성분별로 나눈 스캔(non-interleaved)
//!
//! 지원하지 않는 것(한국어 오류로 알린다): 12비트 정밀도, 산술 부호화, 무손실·계층형 JPEG, 성분 2개·4개(CMYK),
//! 높이를 DNL로 나중에 적는 파일. EXIF 방향(Orientation)은 쓰지 않는다(Pillow의 기본 동작과 같다).
//!
//! libjpeg-turbo(Pillow가 쓰는 디코더)의 기본 설정과 같은 결과가 나오도록 아래를 같은 식으로 계산한다.
//! 1. 역DCT: libjpeg의 `jpeg_idct_islow`(정수, 13비트 고정소수점, 1차 결과 2비트 확대)와 같은 계산.
//!    중간값은 `i64`로 계산해 넘치지 않는다. 마지막 값은 `(v & 1023)`로 범위 제한표를 찾는다(libjpeg와 같다).
//! 2. 색 성분 늘리기(upsampling): 2:1 가로는 `h2v1_fancy`, 2:1 가로세로는 `h2v2_fancy`(줄인 폭이 3 이상일 때),
//!    1:2 세로는 `h1v2_fancy`, 그 밖의 정수 배는 화소 복제. 영상 위·아래 가장자리는 첫·끝 행을 되풀이한다.
//! 3. YCbCr → RGB: libjpeg의 16비트 고정소수점 표(`FIX(1.40200)` 등)와 같은 정수 계산, 0~255로 자름.
//! 4. RGB → 회색: [`luma_bt601`](`pg_tiff`와 같은 정수 식). 회색 JPEG는 Y 값을 그대로 쓴다.
//!
//! 안전
//! - 어떤 바이트열에도 panic하지 않는다. 계수 계산은 넘쳐도 정해진 방식(감싸기)으로 계산한다.
//! - 화소 수는 [`ImageLimits`]와, 입력 길이에 비례하는 상한(파일 바이트 × 2048 + 2²⁰화소)으로 거른다.
//!   올바른 JPEG는 8×8 블록마다 적어도 1비트가 필요하므로 이 상한을 넘지 않는다. 스캔은 1000개까지만 읽는다.
//! - 압축 데이터가 모자라 없는 비트를 읽어야 하면(잘린 파일) 오류다.

use crate::decoded::{
    ColorInfo, GrayImage, ImageError, ImageHeader, ImageLimits, SourceColor, luma_bt601, zeroed,
};

/// 지그재그 순서 k번째 계수의 자연 순서(행 우선) 위치.
const ZIGZAG: [usize; 64] = [
    0, 1, 8, 16, 9, 2, 3, 10, 17, 24, 32, 25, 18, 11, 4, 5, 12, 19, 26, 33, 40, 48, 41, 34, 27, 20,
    13, 6, 7, 14, 21, 28, 35, 42, 49, 56, 57, 50, 43, 36, 29, 22, 15, 23, 30, 37, 44, 51, 58, 59,
    52, 45, 38, 31, 39, 46, 53, 60, 61, 54, 47, 55, 62, 63,
];

/// 읽을 스캔 수 상한.
const MAX_SCANS: usize = 1000;
/// 화소 수 상한의 입력 길이 배수.
const PIXELS_PER_BYTE: u64 = 2048;
/// 화소 수 상한의 기본 몫.
const PIXELS_BASE: u64 = 1 << 20;

/// 지그재그 위치 `k`의 자연 순서 위치. 64 이상이면 63(libjpeg가 넘친 위치를 다루는 방식과 같다).
fn nat(k: usize) -> usize {
    ZIGZAG.get(k).copied().unwrap_or(63)
}

/// 바이트열이 JPEG(SOI 다음에 표시)로 시작하는지.
pub fn is_jpeg(bytes: &[u8]) -> bool {
    bytes.len() >= 3 && bytes[0] == 0xFF && bytes[1] == 0xD8 && bytes[2] == 0xFF
}

fn corrupt(m: impl Into<String>) -> ImageError {
    ImageError::Corrupt(m.into())
}

fn truncated() -> ImageError {
    ImageError::Truncated("JPEG 파일이 중간에 끝났습니다(잘린 파일).".to_string())
}

// ───────────────────────── 허프만 표 ─────────────────────────

const FAST_BITS: u32 = 9;

#[derive(Debug, Clone)]
struct Huffman {
    /// 앞 9비트로 바로 찾는 표: (길이 << 8) | 기호. 0이면 9비트보다 긴 부호.
    fast: Vec<u16>,
    /// 길이별 가장 큰 부호(없으면 -1). 1~16.
    maxcode: [i32; 17],
    /// 길이별 (기호 목록 위치 − 가장 작은 부호).
    valoffset: [i32; 17],
    vals: Vec<u8>,
}

impl Huffman {
    fn build(counts: &[u8; 16], vals: &[u8]) -> Result<Huffman, ImageError> {
        let mut fast = vec![0u16; 1 << FAST_BITS];
        let mut maxcode = [-1i32; 17];
        let mut valoffset = [0i32; 17];
        let mut code: i32 = 0;
        let mut k: usize = 0;
        for len in 1..=16usize {
            let n = usize::from(counts[len - 1]);
            valoffset[len] = k as i32 - code;
            for _ in 0..n {
                if code >= (1i32 << len) {
                    return Err(corrupt("허프만 표가 올바르지 않습니다(부호가 넘침)."));
                }
                let sym = *vals
                    .get(k)
                    .ok_or_else(|| corrupt("허프만 표의 기호 수가 모자랍니다."))?;
                if len as u32 <= FAST_BITS {
                    let shift = FAST_BITS - len as u32;
                    let first = (code as usize) << shift;
                    for e in &mut fast[first..first + (1 << shift)] {
                        *e = ((len as u16) << 8) | u16::from(sym);
                    }
                }
                code += 1;
                k += 1;
            }
            if n > 0 {
                maxcode[len] = code - 1;
            }
            // libjpeg와 같은 검사: 길이 len의 부호가 부호 공간을 넘으면(모두 1인 부호 포함) 틀린 표다.
            if code >= (1i32 << len) {
                return Err(corrupt("허프만 표가 올바르지 않습니다(부호가 넘침)."));
            }
            code <<= 1;
        }
        Ok(Huffman {
            fast,
            maxcode,
            valoffset,
            vals: vals.to_vec(),
        })
    }

    fn decode(&self, br: &mut BitReader<'_>) -> Result<u8, ImageError> {
        let peek = br.peek(16);
        let e = self.fast[(peek >> (16 - FAST_BITS)) as usize];
        if e != 0 {
            br.consume(u32::from(e >> 8));
            return Ok(e as u8);
        }
        for len in (FAST_BITS as usize + 1)..=16 {
            let code = (peek >> (16 - len)) as i32;
            if code <= self.maxcode[len] {
                let idx = code + self.valoffset[len];
                let sym = usize::try_from(idx)
                    .ok()
                    .and_then(|i| self.vals.get(i))
                    .copied()
                    .ok_or_else(|| corrupt("허프만 부호가 표 밖을 가리킵니다."))?;
                br.consume(len as u32);
                return Ok(sym);
            }
        }
        Err(corrupt(
            "JPEG 압축 데이터에 허프만 표에 없는 부호가 있습니다(손상된 파일).",
        ))
    }
}

// ───────────────────────── 비트 읽기 ─────────────────────────

/// 엔트로피 부호 구간을 비트로 읽는다. 0xFF 00은 0xFF 한 바이트, 표시(RST 등)를 만나면 그 뒤는 0 비트로 채운다.
struct BitReader<'a> {
    data: &'a [u8],
    pos: usize,
    acc: u64,
    nbits: u32,
    /// `acc`의 비트 가운데 실제 데이터 비트 수(앞쪽부터). 나머지는 채운 0이다.
    real: u32,
    at_marker: bool,
    /// 실제 데이터가 아닌 채운 비트를 쓴 적이 있는지(잘린 파일).
    overrun: bool,
}

impl<'a> BitReader<'a> {
    fn new(data: &'a [u8]) -> Self {
        BitReader {
            data,
            pos: 0,
            acc: 0,
            nbits: 0,
            real: 0,
            at_marker: false,
            overrun: false,
        }
    }

    fn fill(&mut self) {
        while self.nbits <= 56 {
            let mut byte = 0u8;
            let mut real = false;
            if !self.at_marker && self.pos < self.data.len() {
                let x = self.data[self.pos];
                if x == 0xFF {
                    let mut q = self.pos + 1;
                    while q < self.data.len() && self.data[q] == 0xFF {
                        q += 1;
                    }
                    if self.data.get(q) == Some(&0x00) {
                        byte = 0xFF;
                        real = true;
                        self.pos = q + 1;
                    } else {
                        self.at_marker = true;
                    }
                } else {
                    byte = x;
                    real = true;
                    self.pos += 1;
                }
            }
            self.acc = (self.acc << 8) | u64::from(byte);
            self.nbits += 8;
            if real {
                self.real += 8;
            }
        }
    }

    /// 다음 `n`비트(n ≤ 16)를 읽지 않고 본다.
    fn peek(&mut self, n: u32) -> u32 {
        if self.nbits < n {
            self.fill();
        }
        ((self.acc >> (self.nbits - n)) & ((1u64 << n) - 1)) as u32
    }

    fn consume(&mut self, n: u32) {
        self.nbits -= n;
        if n > self.real {
            self.overrun = true;
            self.real = 0;
        } else {
            self.real -= n;
        }
    }

    /// `n`비트(n ≤ 16)를 읽는다.
    fn bits(&mut self, n: u32) -> u32 {
        if n == 0 {
            return 0;
        }
        let v = self.peek(n);
        self.consume(n);
        v
    }

    /// restart 표시(RSTn)로 넘어간다. 남은 비트는 버린다.
    fn restart(&mut self) -> Result<(), ImageError> {
        self.acc = 0;
        self.nbits = 0;
        self.real = 0;
        // 표시가 나올 때까지 넘긴다(채움 바이트 등).
        loop {
            let Some(rel) = self
                .data
                .get(self.pos..)
                .and_then(|d| d.iter().position(|&b| b == 0xFF))
            else {
                return Err(corrupt(
                    "JPEG restart 표시(RST)가 있어야 할 곳에 없습니다(손상되었거나 잘린 파일).",
                ));
            };
            let mut q = self.pos + rel + 1;
            while q < self.data.len() && self.data[q] == 0xFF {
                q += 1;
            }
            match self.data.get(q) {
                Some(0x00) => self.pos = q + 1,
                Some(m) if (0xD0..=0xD7).contains(m) => {
                    self.pos = q + 1;
                    self.at_marker = false;
                    return Ok(());
                }
                _ => {
                    return Err(corrupt(
                        "JPEG restart 표시(RST)가 있어야 할 곳에 다른 표시가 있습니다.",
                    ));
                }
            }
        }
    }
}

fn extend(v: u32, s: u32) -> i32 {
    if s == 0 {
        return 0;
    }
    let v = v as i32;
    if v < (1 << (s - 1)) {
        v - (1 << s) + 1
    } else {
        v
    }
}

// ───────────────────────── 프레임·스캔 ─────────────────────────

#[derive(Debug, Clone)]
struct Comp {
    id: u8,
    h: usize,
    v: usize,
    tq: usize,
    /// 계수 배열의 가로·세로 블록 수(MCU에 맞춰 늘린 것).
    bw: usize,
    bh: usize,
    coefs: Vec<i16>,
    pred: i32,
    /// 첫 스캔 때 고정한 양자화 표(자연 순서).
    q: Option<[u16; 64]>,
}

#[derive(Debug, Clone)]
struct Frame {
    width: usize,
    height: usize,
    kind: u8,
    comps: Vec<Comp>,
    hmax: usize,
    vmax: usize,
    mcux: usize,
    mcuy: usize,
}

impl Frame {
    fn progressive(&self) -> bool {
        self.kind == 0xC2
    }

    /// 성분의 줄인 크기(ceil(W·h/hmax), ceil(H·v/vmax)).
    fn comp_dims(&self, c: &Comp) -> (usize, usize) {
        (
            (self.width * c.h).div_ceil(self.hmax),
            (self.height * c.v).div_ceil(self.vmax),
        )
    }
}

#[derive(Debug, Clone, Copy)]
struct ScanComp {
    index: usize,
    td: usize,
    ta: usize,
}

#[derive(Debug, Clone)]
struct Scan {
    comps: Vec<ScanComp>,
    ss: usize,
    se: usize,
    ah: u32,
    al: u32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Mode {
    Sequential,
    DcFirst,
    DcRefine,
    AcFirst,
    AcRefine,
}

/// 머리만 읽은 프레임 정보.
#[derive(Debug, Clone)]
struct FrameHeader {
    kind: u8,
    width: u16,
    height: u16,
    comps: Vec<(u8, usize, usize, usize)>,
}

fn parse_sof(kind: u8, p: &[u8]) -> Result<FrameHeader, ImageError> {
    if p.len() < 6 {
        return Err(corrupt("JPEG 프레임 머리(SOF)가 너무 짧습니다."));
    }
    let precision = p[0];
    let height = u16::from_be_bytes([p[1], p[2]]);
    let width = u16::from_be_bytes([p[3], p[4]]);
    let nf = usize::from(p[5]);
    if precision != 8 {
        return Err(ImageError::Unsupported(format!(
            "{precision}비트 정밀도 JPEG는 지원하지 않습니다. 8비트 JPEG나 PNG·TIFF로 바꿔 올려 주세요."
        )));
    }
    if height == 0 {
        return Err(ImageError::Unsupported(
            "높이를 나중에(DNL) 적는 JPEG는 지원하지 않습니다. PNG나 TIFF로 바꿔 올려 주세요."
                .to_string(),
        ));
    }
    if width == 0 {
        return Err(corrupt("JPEG 프레임 머리에 적힌 폭이 0입니다."));
    }
    match nf {
        1 | 3 => {}
        4 => {
            return Err(ImageError::Unsupported(
                "CMYK(성분 4개) JPEG는 지원하지 않습니다. PNG나 TIFF로 바꿔 올려 주세요."
                    .to_string(),
            ));
        }
        n => {
            return Err(ImageError::Unsupported(format!(
                "성분이 {n}개인 JPEG는 지원하지 않습니다(회색 1개, 컬러 3개만 받습니다)."
            )));
        }
    }
    if p.len() < 6 + 3 * nf {
        return Err(corrupt("JPEG 프레임 머리(SOF)의 성분 목록이 잘렸습니다."));
    }
    let mut comps = Vec::with_capacity(nf);
    for i in 0..nf {
        let b = &p[6 + 3 * i..9 + 3 * i];
        let (h, v, tq) = (
            usize::from(b[1] >> 4),
            usize::from(b[1] & 15),
            usize::from(b[2]),
        );
        if !(1..=4).contains(&h) || !(1..=4).contains(&v) {
            return Err(corrupt(format!(
                "JPEG 성분 {}의 표본화 비율({h}x{v})이 올바르지 않습니다(1~4).",
                b[0]
            )));
        }
        if tq > 3 {
            return Err(corrupt(format!(
                "JPEG 성분 {}의 양자화 표 번호({tq})가 올바르지 않습니다(0~3).",
                b[0]
            )));
        }
        if comps
            .iter()
            .any(|c: &(u8, usize, usize, usize)| c.0 == b[0])
        {
            return Err(corrupt(format!(
                "JPEG 성분 번호 {}가 두 번 나옵니다.",
                b[0]
            )));
        }
        comps.push((b[0], h, v, tq));
    }
    Ok(FrameHeader {
        kind,
        width,
        height,
        comps,
    })
}

fn sampling_label(fh: &FrameHeader) -> String {
    let c = &fh.comps;
    if c.len() != 3 {
        return String::new();
    }
    let (y, a, b) = (c[0], c[1], c[2]);
    if a.1 != 1 || a.2 != 1 || b.1 != 1 || b.2 != 1 {
        return format!("표본화 {}x{},{}x{},{}x{}", y.1, y.2, a.1, a.2, b.1, b.2);
    }
    match (y.1, y.2) {
        (1, 1) => "4:4:4".to_string(),
        (2, 1) => "4:2:2".to_string(),
        (2, 2) => "4:2:0".to_string(),
        (1, 2) => "4:4:0".to_string(),
        (h, v) => format!("표본화 {h}x{v},1x1,1x1"),
    }
}

/// 성분 3개의 색 공간(libjpeg와 같은 규칙): JFIF면 YCbCr, Adobe면 transform 0은 RGB, 아니면 성분 번호로 짐작.
fn color_of(fh: &FrameHeader, jfif: bool, adobe: Option<u8>) -> SourceColor {
    if fh.comps.len() == 1 {
        return SourceColor::Gray;
    }
    if jfif {
        return SourceColor::YCbCr;
    }
    if let Some(t) = adobe {
        return if t == 0 {
            SourceColor::Rgb
        } else {
            SourceColor::YCbCr
        };
    }
    let ids: Vec<u8> = fh.comps.iter().map(|c| c.0).collect();
    if ids == [82, 71, 66] {
        SourceColor::Rgb
    } else {
        SourceColor::YCbCr
    }
}

fn detail(fh: &FrameHeader, color: SourceColor) -> String {
    let kind = match fh.kind {
        0xC0 => "baseline",
        0xC1 => "extended 허프만",
        _ => "progressive",
    };
    let s = sampling_label(fh);
    if s.is_empty() || color == SourceColor::Gray {
        format!("{kind} · {}", color.label())
    } else {
        format!("{kind} · {} {s}", color.label())
    }
}

/// 다음 표시를 찾는다. 돌려주는 값: (표시 바이트, 표시 바로 뒤 위치). 표시 앞의 군더더기 바이트는 넘긴다.
fn next_marker(bytes: &[u8], mut pos: usize) -> Option<(u8, usize)> {
    loop {
        while pos < bytes.len() && bytes[pos] != 0xFF {
            pos += 1;
        }
        while pos < bytes.len() && bytes[pos] == 0xFF {
            pos += 1;
        }
        let m = *bytes.get(pos)?;
        if m == 0x00 {
            pos += 1;
            continue;
        }
        return Some((m, pos + 1));
    }
}

/// 길이가 있는 조각의 내용과 다음 위치.
fn segment(bytes: &[u8], at: usize) -> Result<(&[u8], usize), ImageError> {
    let head = bytes.get(at..at + 2).ok_or_else(truncated)?;
    let len = usize::from(u16::from_be_bytes([head[0], head[1]]));
    if len < 2 {
        return Err(corrupt("JPEG 조각 길이가 2보다 작습니다."));
    }
    let end = at + len;
    let payload = bytes.get(at + 2..end).ok_or_else(truncated)?;
    Ok((payload, end))
}

/// 스캔의 엔트로피 부호 구간 끝(RST가 아닌 첫 표시의 위치)을 찾는다. 없으면 파일 끝.
fn scan_end(bytes: &[u8], start: usize) -> usize {
    let mut i = start;
    while i + 1 < bytes.len() {
        if bytes[i] == 0xFF {
            let m = bytes[i + 1];
            if m == 0x00 || (0xD0..=0xD7).contains(&m) {
                i += 2;
                continue;
            }
            if m == 0xFF {
                i += 1;
                continue;
            }
            return i;
        }
        i += 1;
    }
    bytes.len()
}

fn unsupported_sof(m: u8) -> ImageError {
    let what = match m {
        0xC3 => "무손실(lossless) JPEG",
        0xC5..=0xC7 => "계층형(hierarchical) JPEG",
        _ => "산술 부호화 JPEG",
    };
    ImageError::Unsupported(format!(
        "{what}는 지원하지 않습니다. 허프만 부호화 JPEG나 PNG·TIFF로 바꿔 올려 주세요."
    ))
}

/// APP 조각에서 JFIF·Adobe 표시를 본다.
fn read_app(m: u8, p: &[u8], jfif: &mut bool, adobe: &mut Option<u8>) {
    if m == 0xE0 && p.starts_with(b"JFIF\0") {
        *jfif = true;
    }
    if m == 0xEE && p.len() >= 12 && p.starts_with(b"Adobe") {
        *adobe = Some(p[11]);
    }
}

/// 머리(SOF)까지만 읽는다. 크기 한도는 보지 않는다.
pub fn read_info(bytes: &[u8]) -> Result<ImageHeader, ImageError> {
    if !is_jpeg(bytes) {
        return Err(corrupt("JPEG 시작 표시(SOI)가 없습니다."));
    }
    let mut pos = 2;
    let mut jfif = false;
    let mut adobe = None;
    loop {
        let (m, at) = next_marker(bytes, pos).ok_or_else(truncated)?;
        match m {
            0xD8..=0xDA => {
                return Err(corrupt(
                    "JPEG 프레임 머리(SOF)가 화소 데이터보다 먼저 나오지 않습니다.",
                ));
            }
            0x01 | 0xD0..=0xD7 => pos = at,
            0xC0..=0xC2 => {
                let (p, _) = segment(bytes, at)?;
                let fh = parse_sof(m, p)?;
                let color = color_of(&fh, jfif, adobe);
                return Ok(ImageHeader {
                    width: u32::from(fh.width),
                    height: u32::from(fh.height),
                    color,
                    file_bits: 8,
                    detail: detail(&fh, color),
                });
            }
            0xC3 | 0xC5..=0xC7 | 0xC9..=0xCB | 0xCD..=0xCF => return Err(unsupported_sof(m)),
            _ => {
                let (p, next) = segment(bytes, at)?;
                read_app(m, p, &mut jfif, &mut adobe);
                pos = next;
            }
        }
    }
}

// ───────────────────────── 블록 디코드 ─────────────────────────

struct BlockCtx<'t> {
    mode: Mode,
    dc: Option<&'t Huffman>,
    ac: Option<&'t Huffman>,
    ss: usize,
    se: usize,
    al: u32,
}

fn need<'t>(t: Option<&'t Huffman>, what: &str) -> Result<&'t Huffman, ImageError> {
    t.ok_or_else(|| {
        corrupt(format!(
            "JPEG 스캔이 정의되지 않은 {what} 허프만 표를 씁니다."
        ))
    })
}

fn decode_block(
    ctx: &BlockCtx<'_>,
    block: &mut [i16],
    br: &mut BitReader<'_>,
    pred: &mut i32,
    eobrun: &mut u32,
) -> Result<(), ImageError> {
    match ctx.mode {
        Mode::Sequential => {
            let dc = need(ctx.dc, "DC")?;
            let ac = need(ctx.ac, "AC")?;
            let s = u32::from(dc.decode(br)?);
            let diff = extend(br.bits(s), s);
            *pred = pred.wrapping_add(diff);
            block[0] = *pred as i16;
            let mut k = 1usize;
            while k < 64 {
                let rs = ac.decode(br)?;
                let (r, s) = (usize::from(rs >> 4), u32::from(rs & 15));
                if s != 0 {
                    k += r;
                    let v = extend(br.bits(s), s);
                    block[nat(k)] = v as i16;
                    k += 1;
                } else if r == 15 {
                    k += 16;
                } else {
                    break;
                }
            }
        }
        Mode::DcFirst => {
            let dc = need(ctx.dc, "DC")?;
            let s = u32::from(dc.decode(br)?);
            let diff = extend(br.bits(s), s);
            *pred = pred.wrapping_add(diff);
            block[0] = (*pred << ctx.al) as i16;
        }
        Mode::DcRefine => {
            if br.bits(1) != 0 {
                block[0] |= (1i32 << ctx.al) as i16;
            }
        }
        Mode::AcFirst => {
            let ac = need(ctx.ac, "AC")?;
            if *eobrun > 0 {
                *eobrun -= 1;
                return Ok(());
            }
            let mut k = ctx.ss;
            while k <= ctx.se {
                let rs = ac.decode(br)?;
                let (r, s) = (u32::from(rs >> 4), u32::from(rs & 15));
                if s != 0 {
                    k += r as usize;
                    let v = extend(br.bits(s), s);
                    block[nat(k)] = (v << ctx.al) as i16;
                } else if r == 15 {
                    k += 15;
                } else {
                    *eobrun = (1u32 << r) + br.bits(r);
                    *eobrun -= 1;
                    break;
                }
                k += 1;
            }
        }
        Mode::AcRefine => {
            let ac = need(ctx.ac, "AC")?;
            let p1: i16 = (1i32 << ctx.al) as i16;
            let m1: i16 = (-1i32 << ctx.al) as i16;
            let refine = |c: &mut i16, br: &mut BitReader<'_>| {
                if br.bits(1) != 0 && (*c & p1) == 0 {
                    *c = if *c >= 0 {
                        c.wrapping_add(p1)
                    } else {
                        c.wrapping_add(m1)
                    };
                }
            };
            let mut k = ctx.ss;
            if *eobrun == 0 {
                while k <= ctx.se {
                    let rs = ac.decode(br)?;
                    let (mut r, s) = (i32::from(rs >> 4), u32::from(rs & 15));
                    let mut value: i16 = 0;
                    if s != 0 {
                        // s는 1이어야 한다(아니면 손상이지만 libjpeg처럼 그대로 진행).
                        value = if br.bits(1) != 0 { p1 } else { m1 };
                    } else if r != 15 {
                        *eobrun = 1u32 << r;
                        if r > 0 {
                            *eobrun += br.bits(r as u32);
                        }
                        break;
                    }
                    while k <= ctx.se {
                        let c = &mut block[nat(k)];
                        if *c != 0 {
                            refine(c, br);
                        } else {
                            if r == 0 {
                                break;
                            }
                            r -= 1;
                        }
                        k += 1;
                    }
                    if value != 0 {
                        block[nat(k)] = value;
                    }
                    k += 1;
                }
            }
            if *eobrun > 0 {
                while k <= ctx.se {
                    let c = &mut block[nat(k)];
                    if *c != 0 {
                        refine(c, br);
                    }
                    k += 1;
                }
                *eobrun -= 1;
            }
        }
    }
    Ok(())
}

fn decode_scan(
    frame: &mut Frame,
    scan: &Scan,
    data: &[u8],
    dc: &[Option<Huffman>; 4],
    ac: &[Option<Huffman>; 4],
    restart_interval: usize,
) -> Result<(), ImageError> {
    let mode = if !frame.progressive() {
        Mode::Sequential
    } else if scan.ss == 0 {
        if scan.ah == 0 {
            Mode::DcFirst
        } else {
            Mode::DcRefine
        }
    } else if scan.ah == 0 {
        Mode::AcFirst
    } else {
        Mode::AcRefine
    };
    let ctxs: Vec<BlockCtx<'_>> = scan
        .comps
        .iter()
        .map(|sc| BlockCtx {
            mode,
            dc: dc[sc.td].as_ref(),
            ac: ac[sc.ta].as_ref(),
            ss: scan.ss,
            se: scan.se,
            al: scan.al,
        })
        .collect();
    let mut br = BitReader::new(data);
    let mut eobrun: u32 = 0;
    for c in &mut frame.comps {
        c.pred = 0;
    }
    fn restart(
        n: usize,
        interval: usize,
        br: &mut BitReader<'_>,
        frame: &mut Frame,
        eobrun: &mut u32,
    ) -> Result<(), ImageError> {
        if interval > 0 && n > 0 && n.is_multiple_of(interval) {
            br.restart()?;
            for c in &mut frame.comps {
                c.pred = 0;
            }
            *eobrun = 0;
        }
        Ok(())
    }
    if scan.comps.len() == 1 {
        let ci = scan.comps[0].index;
        let (dw, dh) = frame.comp_dims(&frame.comps[ci]);
        let (cw, ch) = (dw.div_ceil(8), dh.div_ceil(8));
        for n in 0..cw * ch {
            restart(n, restart_interval, &mut br, frame, &mut eobrun)?;
            let (by, bx) = (n / cw, n % cw);
            let Comp {
                coefs, pred, bw, ..
            } = &mut frame.comps[ci];
            let off = (by * *bw + bx) * 64;
            decode_block(
                &ctxs[0],
                &mut coefs[off..off + 64],
                &mut br,
                pred,
                &mut eobrun,
            )?;
        }
    } else {
        let (mcux, mcuy) = (frame.mcux, frame.mcuy);
        for n in 0..mcux * mcuy {
            restart(n, restart_interval, &mut br, frame, &mut eobrun)?;
            let (my, mx) = (n / mcux, n % mcux);
            for (sc, ctx) in scan.comps.iter().zip(&ctxs) {
                let Comp {
                    coefs,
                    pred,
                    bw,
                    h,
                    v,
                    ..
                } = &mut frame.comps[sc.index];
                for yy in 0..*v {
                    for xx in 0..*h {
                        let (by, bx) = (my * *v + yy, mx * *h + xx);
                        let off = (by * *bw + bx) * 64;
                        decode_block(ctx, &mut coefs[off..off + 64], &mut br, pred, &mut eobrun)?;
                    }
                }
            }
        }
    }
    if br.overrun {
        return Err(ImageError::Truncated(
            "JPEG 화소 데이터가 중간에 끝났습니다(잘렸거나 손상된 파일).".to_string(),
        ));
    }
    Ok(())
}

// ───────────────────────── 역DCT(libjpeg jpeg_idct_islow) ─────────────────────────

const CONST_BITS: i64 = 13;
const PASS1_BITS: i64 = 2;
const FIX_0_298631336: i64 = 2446;
const FIX_0_390180644: i64 = 3196;
const FIX_0_541196100: i64 = 4433;
const FIX_0_765366865: i64 = 6270;
const FIX_0_899976223: i64 = 7373;
const FIX_1_175875602: i64 = 9633;
const FIX_1_501321110: i64 = 12299;
const FIX_1_847759065: i64 = 15137;
const FIX_1_961570560: i64 = 16069;
const FIX_2_053119869: i64 = 16819;
const FIX_2_562915447: i64 = 20995;
const FIX_3_072711026: i64 = 25172;

fn descale(x: i64, n: i64) -> i64 {
    (x + (1 << (n - 1))) >> n
}

/// 범위 제한표(libjpeg의 `IDCT_range_limit`와 같다): 색인은 `(v & 1023)`.
fn range_limit(v: i64) -> u8 {
    let x = (v & 1023) as i32;
    match x {
        0..=127 => (x + 128) as u8,
        128..=511 => 255,
        512..=895 => 0,
        _ => (x - 896) as u8,
    }
}

/// 짝수·홀수 부분을 한 번에 계산한다. 입력 8개(자연 순서 0~7)와 0번·4번 항의 확대 몫을 받아 출력 8개를 낸다.
fn idct_1d(d: [i64; 8]) -> [i64; 8] {
    // 짝수 부분
    let (z2, z3) = (d[2], d[6]);
    let z1 = (z2 + z3) * FIX_0_541196100;
    let tmp2 = z1 + z3 * (-FIX_1_847759065);
    let tmp3 = z1 + z2 * FIX_0_765366865;
    let tmp0 = (d[0] + d[4]) << CONST_BITS;
    let tmp1 = (d[0] - d[4]) << CONST_BITS;
    let tmp10 = tmp0 + tmp3;
    let tmp13 = tmp0 - tmp3;
    let tmp11 = tmp1 + tmp2;
    let tmp12 = tmp1 - tmp2;
    // 홀수 부분
    let (mut t0, mut t1, mut t2, mut t3) = (d[7], d[5], d[3], d[1]);
    let z1 = t0 + t3;
    let z2 = t1 + t2;
    let z3 = t0 + t2;
    let z4 = t1 + t3;
    let z5 = (z3 + z4) * FIX_1_175875602;
    t0 *= FIX_0_298631336;
    t1 *= FIX_2_053119869;
    t2 *= FIX_3_072711026;
    t3 *= FIX_1_501321110;
    let z1 = z1 * (-FIX_0_899976223);
    let z2 = z2 * (-FIX_2_562915447);
    let z3 = z3 * (-FIX_1_961570560) + z5;
    let z4 = z4 * (-FIX_0_390180644) + z5;
    t0 += z1 + z3;
    t1 += z2 + z4;
    t2 += z2 + z3;
    t3 += z1 + z4;
    [
        tmp10 + t3,
        tmp11 + t2,
        tmp12 + t1,
        tmp13 + t0,
        tmp13 - t0,
        tmp12 - t1,
        tmp11 - t2,
        tmp10 - t3,
    ]
}

/// 계수 블록(자연 순서)을 역DCT해 `out`(폭 `stride`)의 8×8 자리에 쓴다.
fn idct_block(coef: &[i16], q: &[u16; 64], out: &mut [u8], stride: usize) {
    let mut ws = [0i64; 64];
    for col in 0..8 {
        let deq = |row: usize| i64::from(coef[row * 8 + col]) * i64::from(q[row * 8 + col]);
        if (1..8).all(|row| coef[row * 8 + col] == 0) {
            let dc = deq(0) << PASS1_BITS;
            for row in 0..8 {
                ws[row * 8 + col] = dc;
            }
            continue;
        }
        let d = [
            deq(0),
            deq(1),
            deq(2),
            deq(3),
            deq(4),
            deq(5),
            deq(6),
            deq(7),
        ];
        let r = idct_1d(d);
        for row in 0..8 {
            ws[row * 8 + col] = descale(r[row], CONST_BITS - PASS1_BITS);
        }
    }
    for row in 0..8 {
        let w = &ws[row * 8..row * 8 + 8];
        let line = &mut out[row * stride..row * stride + 8];
        if w[1..].iter().all(|&x| x == 0) {
            let v = range_limit(descale(w[0], PASS1_BITS + 3));
            line.fill(v);
            continue;
        }
        let r = idct_1d([w[0], w[1], w[2], w[3], w[4], w[5], w[6], w[7]]);
        for (o, &x) in line.iter_mut().zip(&r) {
            *o = range_limit(descale(x, CONST_BITS + PASS1_BITS + 3));
        }
    }
}

// ───────────────────────── 늘리기·색 바꾸기 ─────────────────────────

/// 성분 평면(폭 `stride`, 줄인 크기 `dw`×`dh`)을 영상 크기 `w`×`h`로 늘린다.
#[allow(clippy::too_many_arguments)]
fn upsample(
    plane: &[u8],
    stride: usize,
    dw: usize,
    dh: usize,
    rh: usize,
    rv: usize,
    w: usize,
    h: usize,
) -> Result<Vec<u8>, ImageError> {
    let mut out: Vec<u8> = zeroed(w * h, "JPEG 색 성분")?;
    let at = |x: usize, y: usize| i32::from(plane[y * stride + x]);
    let mut put = |x: usize, y: usize, v: i32| {
        if x < w && y < h {
            out[y * w + x] = v as u8;
        }
    };
    match (rh, rv) {
        (1, 1) => {
            for y in 0..h {
                for x in 0..w {
                    put(x, y, at(x, y));
                }
            }
        }
        (2, 1) if dw > 2 => {
            for y in 0..dh {
                let first = at(0, y);
                put(0, y, first);
                put(1, y, (first * 3 + at(1, y) + 2) >> 2);
                for i in 1..dw - 1 {
                    let c = at(i, y) * 3;
                    put(2 * i, y, (c + at(i - 1, y) + 1) >> 2);
                    put(2 * i + 1, y, (c + at(i + 1, y) + 2) >> 2);
                }
                let last = at(dw - 1, y);
                put(2 * dw - 2, y, (last * 3 + at(dw - 2, y) + 1) >> 2);
                put(2 * dw - 1, y, last);
            }
        }
        (2, 2) if dw > 2 => {
            for y in 0..dh {
                for vv in 0..2 {
                    let far = if vv == 0 {
                        y.saturating_sub(1)
                    } else {
                        (y + 1).min(dh - 1)
                    };
                    let oy = 2 * y + vv;
                    let col = |i: usize| at(i, y) * 3 + at(i, far);
                    let mut this = col(0);
                    let mut next = col(1);
                    put(0, oy, (this * 4 + 8) >> 4);
                    put(1, oy, (this * 3 + next + 7) >> 4);
                    let mut last = this;
                    this = next;
                    for i in 1..dw - 1 {
                        next = col(i + 1);
                        put(2 * i, oy, (this * 3 + last + 8) >> 4);
                        put(2 * i + 1, oy, (this * 3 + next + 7) >> 4);
                        last = this;
                        this = next;
                    }
                    put(2 * dw - 2, oy, (this * 3 + last + 8) >> 4);
                    put(2 * dw - 1, oy, (this * 4 + 7) >> 4);
                }
            }
        }
        (1, 2) => {
            for y in 0..dh {
                for vv in 0..2 {
                    let (far, bias) = if vv == 0 {
                        (y.saturating_sub(1), 1)
                    } else {
                        ((y + 1).min(dh - 1), 2)
                    };
                    for x in 0..dw {
                        put(x, 2 * y + vv, (at(x, y) * 3 + at(x, far) + bias) >> 2);
                    }
                }
            }
        }
        _ => {
            for y in 0..h {
                for x in 0..w {
                    put(x, y, at(x / rh, y / rv));
                }
            }
        }
    }
    Ok(out)
}

/// libjpeg의 YCbCr → RGB 표.
struct YccTables {
    cr_r: [i32; 256],
    cb_b: [i32; 256],
    cr_g: [i32; 256],
    cb_g: [i32; 256],
}

impl YccTables {
    fn new() -> Self {
        const SCALEBITS: i32 = 16;
        const ONE_HALF: i32 = 1 << (SCALEBITS - 1);
        const FIX_1_40200: i32 = 91881;
        const FIX_1_77200: i32 = 116130;
        const FIX_0_71414: i32 = 46802;
        const FIX_0_34414: i32 = 22554;
        let mut t = YccTables {
            cr_r: [0; 256],
            cb_b: [0; 256],
            cr_g: [0; 256],
            cb_g: [0; 256],
        };
        for i in 0..256 {
            let x = i as i32 - 128;
            t.cr_r[i] = (FIX_1_40200 * x + ONE_HALF) >> SCALEBITS;
            t.cb_b[i] = (FIX_1_77200 * x + ONE_HALF) >> SCALEBITS;
            t.cr_g[i] = -FIX_0_71414 * x;
            t.cb_g[i] = -FIX_0_34414 * x + ONE_HALF;
        }
        t
    }

    fn rgb(&self, y: u8, cb: u8, cr: u8) -> (u16, u16, u16) {
        let y = i32::from(y);
        let (cb, cr) = (usize::from(cb), usize::from(cr));
        let clamp = |v: i32| v.clamp(0, 255) as u16;
        (
            clamp(y + self.cr_r[cr]),
            clamp(y + ((self.cb_g[cb] + self.cr_g[cr]) >> 16)),
            clamp(y + self.cb_b[cb]),
        )
    }
}

// ───────────────────────── 전체 디코드 ─────────────────────────

/// JPEG를 회색 한 채널(8비트)로 디코드한다.
pub fn decode(bytes: &[u8], limits: &ImageLimits) -> Result<GrayImage, ImageError> {
    if !is_jpeg(bytes) {
        return Err(corrupt("JPEG 시작 표시(SOI)가 없습니다."));
    }
    let mut qt: [Option<[u16; 64]>; 4] = [None; 4];
    let mut dc: [Option<Huffman>; 4] = [None, None, None, None];
    let mut ac: [Option<Huffman>; 4] = [None, None, None, None];
    let mut restart_interval = 0usize;
    let mut frame: Option<Frame> = None;
    let mut header: Option<FrameHeader> = None;
    let mut jfif = false;
    let mut adobe: Option<u8> = None;
    let mut scans = 0usize;
    let mut notes: Vec<String> = Vec::new();
    let mut pos = 2;
    loop {
        let Some((m, at)) = next_marker(bytes, pos) else {
            if scans > 0 {
                notes.push(
                    "JPEG 끝 표시(EOI)가 없습니다. 있는 화소 데이터는 모두 읽었습니다.".to_string(),
                );
                break;
            }
            return Err(truncated());
        };
        match m {
            0xD9 => break,
            0xD8 => return Err(corrupt("JPEG 시작 표시(SOI)가 두 번 나옵니다.")),
            0x01 | 0xD0..=0xD7 => pos = at,
            0xC0..=0xC2 => {
                let (p, next) = segment(bytes, at)?;
                if frame.is_some() {
                    return Err(corrupt("JPEG 프레임 머리(SOF)가 두 번 나옵니다."));
                }
                let fh = parse_sof(m, p)?;
                frame = Some(make_frame(&fh, bytes.len(), limits)?);
                header = Some(fh);
                pos = next;
            }
            0xC3 | 0xC5..=0xC7 | 0xC9..=0xCB | 0xCD..=0xCF | 0xCC => {
                return Err(unsupported_sof(m));
            }
            0xC4 => {
                let (p, next) = segment(bytes, at)?;
                read_dht(p, &mut dc, &mut ac)?;
                pos = next;
            }
            0xDB => {
                let (p, next) = segment(bytes, at)?;
                read_dqt(p, &mut qt)?;
                pos = next;
            }
            0xDD => {
                let (p, next) = segment(bytes, at)?;
                if p.len() < 2 {
                    return Err(corrupt("JPEG restart 간격 조각(DRI)이 너무 짧습니다."));
                }
                restart_interval = usize::from(u16::from_be_bytes([p[0], p[1]]));
                pos = next;
            }
            0xDA => {
                let (p, next) = segment(bytes, at)?;
                let Some(f) = frame.as_mut() else {
                    return Err(corrupt(
                        "JPEG 스캔(SOS)이 프레임 머리(SOF)보다 먼저 나옵니다.",
                    ));
                };
                scans += 1;
                if scans > MAX_SCANS {
                    return Err(ImageError::Unsupported(format!(
                        "JPEG 스캔이 {MAX_SCANS}개를 넘습니다. 손상된 파일일 수 있습니다."
                    )));
                }
                let scan = parse_sos(p, f)?;
                for sc in &scan.comps {
                    let c = &mut f.comps[sc.index];
                    if c.q.is_none() {
                        c.q = qt[c.tq];
                        if c.q.is_none() {
                            return Err(corrupt(format!(
                                "JPEG 성분 {}의 양자화 표 {}가 정의되지 않았습니다.",
                                c.id, c.tq
                            )));
                        }
                    }
                }
                let end = scan_end(bytes, next);
                decode_scan(f, &scan, &bytes[next..end], &dc, &ac, restart_interval)?;
                pos = end;
            }
            _ => {
                let (p, next) = segment(bytes, at)?;
                read_app(m, p, &mut jfif, &mut adobe);
                pos = next;
            }
        }
    }
    let (Some(frame), Some(fh)) = (frame, header) else {
        return Err(corrupt("JPEG에 프레임 머리(SOF)가 없습니다."));
    };
    if scans == 0 {
        return Err(ImageError::Truncated(
            "JPEG에 화소 데이터(스캔)가 없습니다(잘린 파일).".to_string(),
        ));
    }
    let color = color_of(&fh, jfif, adobe);
    let (w, h) = (frame.width, frame.height);
    let mut planes: Vec<Vec<u8>> = Vec::with_capacity(frame.comps.len());
    let mut frame = frame;
    let comps = std::mem::take(&mut frame.comps);
    // 성분마다 계수 → 평면 → 영상 크기로 늘린 뒤 계수와 평면을 바로 버린다(한꺼번에 들고 있는 메모리를 줄인다).
    for c in comps {
        let stride = c.bw * 8;
        let mut plane: Vec<u8> = zeroed(stride * c.bh * 8, "JPEG 성분 평면")?;
        let q = c.q.unwrap_or([1; 64]);
        for by in 0..c.bh {
            for bx in 0..c.bw {
                let off = (by * c.bw + bx) * 64;
                let start = by * 8 * stride + bx * 8;
                idct_block(&c.coefs[off..off + 64], &q, &mut plane[start..], stride);
            }
        }
        let (dw, dh) = frame.comp_dims(&c);
        let full = upsample(
            &plane,
            stride,
            dw,
            dh,
            frame.hmax / c.h,
            frame.vmax / c.v,
            w,
            h,
        )?;
        drop(plane);
        drop(c);
        planes.push(full);
    }
    let mut data: Vec<u16> = zeroed(w * h, "JPEG 화소")?;
    let mut rgb_is_gray = true;
    match (color, planes.as_slice()) {
        (SourceColor::Gray, [y]) => {
            for (o, &v) in data.iter_mut().zip(y) {
                *o = u16::from(v);
            }
        }
        (SourceColor::Rgb, [r, g, b]) => {
            for (i, o) in data.iter_mut().enumerate() {
                let (r, g, b) = (u16::from(r[i]), u16::from(g[i]), u16::from(b[i]));
                if r != g || g != b {
                    rgb_is_gray = false;
                }
                *o = luma_bt601(r, g, b);
            }
        }
        (_, [y, cb, cr]) => {
            let t = YccTables::new();
            for (i, o) in data.iter_mut().enumerate() {
                let (r, g, b) = t.rgb(y[i], cb[i], cr[i]);
                if r != g || g != b {
                    rgb_is_gray = false;
                }
                *o = luma_bt601(r, g, b);
            }
        }
        _ => return Err(corrupt("JPEG 성분 수가 색 형식과 맞지 않습니다.")),
    }
    Ok(GrayImage {
        width: w,
        height: h,
        bits: 8,
        data,
        info: ColorInfo {
            color,
            file_bits: 8,
            rgb_is_gray: color.is_color() && rgb_is_gray,
            palette_is_gray: false,
            alpha_dropped: false,
            notes,
        },
        detail: detail(&fh, color),
    })
}

fn make_frame(
    fh: &FrameHeader,
    file_len: usize,
    limits: &ImageLimits,
) -> Result<Frame, ImageError> {
    let (w, h) = (u32::from(fh.width), u32::from(fh.height));
    limits.check(w, h, "JPEG")?;
    let pixels = u64::from(w) * u64::from(h);
    let ceiling = (file_len as u64)
        .saturating_mul(PIXELS_PER_BYTE)
        .saturating_add(PIXELS_BASE);
    if pixels > ceiling {
        return Err(ImageError::Truncated(format!(
            "JPEG 파일({file_len}바이트)이 머리에 적힌 크기({w}x{h})에 비해 너무 작습니다. 잘렸거나 손상된 JPEG입니다."
        )));
    }
    let hmax = fh.comps.iter().map(|c| c.1).max().unwrap_or(1);
    let vmax = fh.comps.iter().map(|c| c.2).max().unwrap_or(1);
    for c in &fh.comps {
        if hmax % c.1 != 0 || vmax % c.2 != 0 {
            return Err(ImageError::Unsupported(format!(
                "JPEG 성분 {}의 표본화 비율({}x{})이 최대 비율({hmax}x{vmax})을 나누어떨어지지 않습니다. 지원하지 않는 구성입니다.",
                c.0, c.1, c.2
            )));
        }
    }
    let (w, h) = (w as usize, h as usize);
    let mcux = w.div_ceil(8 * hmax);
    let mcuy = h.div_ceil(8 * vmax);
    let mut comps = Vec::with_capacity(fh.comps.len());
    for &(id, ch, cv, tq) in &fh.comps {
        let (bw, bh) = (mcux * ch, mcuy * cv);
        let coefs: Vec<i16> = zeroed(bw * bh * 64, "JPEG 계수")?;
        comps.push(Comp {
            id,
            h: ch,
            v: cv,
            tq,
            bw,
            bh,
            coefs,
            pred: 0,
            q: None,
        });
    }
    Ok(Frame {
        width: w,
        height: h,
        kind: fh.kind,
        comps,
        hmax,
        vmax,
        mcux,
        mcuy,
    })
}

fn read_dht(
    mut p: &[u8],
    dc: &mut [Option<Huffman>; 4],
    ac: &mut [Option<Huffman>; 4],
) -> Result<(), ImageError> {
    while !p.is_empty() {
        if p.len() < 17 {
            return Err(corrupt("JPEG 허프만 표 조각(DHT)이 잘렸습니다."));
        }
        let (tc, th) = (p[0] >> 4, usize::from(p[0] & 15));
        if tc > 1 || th > 3 {
            return Err(corrupt(format!(
                "JPEG 허프만 표 종류·번호({tc}, {th})가 올바르지 않습니다."
            )));
        }
        let mut counts = [0u8; 16];
        counts.copy_from_slice(&p[1..17]);
        let total: usize = counts.iter().map(|&c| usize::from(c)).sum();
        if total > 256 {
            return Err(corrupt("JPEG 허프만 표의 기호가 256개를 넘습니다."));
        }
        let vals = p
            .get(17..17 + total)
            .ok_or_else(|| corrupt("JPEG 허프만 표 조각(DHT)의 기호 목록이 잘렸습니다."))?;
        if tc == 0 && vals.iter().any(|&s| s > 15) {
            return Err(corrupt("JPEG DC 허프만 표에 15보다 큰 기호가 있습니다."));
        }
        let table = Huffman::build(&counts, vals)?;
        if tc == 0 {
            dc[th] = Some(table);
        } else {
            ac[th] = Some(table);
        }
        p = &p[17 + total..];
    }
    Ok(())
}

fn read_dqt(mut p: &[u8], qt: &mut [Option<[u16; 64]>; 4]) -> Result<(), ImageError> {
    while !p.is_empty() {
        let (pq, tq) = (p[0] >> 4, usize::from(p[0] & 15));
        if pq > 1 || tq > 3 {
            return Err(corrupt(format!(
                "JPEG 양자화 표 정밀도·번호({pq}, {tq})가 올바르지 않습니다."
            )));
        }
        let size = if pq == 0 { 64 } else { 128 };
        let body = p
            .get(1..1 + size)
            .ok_or_else(|| corrupt("JPEG 양자화 표 조각(DQT)이 잘렸습니다."))?;
        let mut table = [0u16; 64];
        for (k, &z) in ZIGZAG.iter().enumerate() {
            table[z] = if pq == 0 {
                u16::from(body[k])
            } else {
                u16::from_be_bytes([body[2 * k], body[2 * k + 1]])
            };
        }
        qt[tq] = Some(table);
        p = &p[1 + size..];
    }
    Ok(())
}

fn parse_sos(p: &[u8], frame: &Frame) -> Result<Scan, ImageError> {
    let ns = usize::from(
        *p.first()
            .ok_or_else(|| corrupt("JPEG 스캔 머리(SOS)가 비어 있습니다."))?,
    );
    if ns == 0 || ns > 4 || ns > frame.comps.len() || p.len() < 4 + 2 * ns {
        return Err(corrupt(
            "JPEG 스캔 머리(SOS)의 성분 수가 올바르지 않습니다.",
        ));
    }
    let mut comps: Vec<ScanComp> = Vec::with_capacity(ns);
    for i in 0..ns {
        let (cs, t) = (p[1 + 2 * i], p[2 + 2 * i]);
        let index = frame
            .comps
            .iter()
            .position(|c| c.id == cs)
            .ok_or_else(|| corrupt(format!("JPEG 스캔이 프레임에 없는 성분 {cs}를 씁니다.")))?;
        if comps.iter().any(|c| c.index == index) {
            return Err(corrupt(format!("JPEG 스캔에 성분 {cs}가 두 번 나옵니다.")));
        }
        let (td, ta) = (usize::from(t >> 4), usize::from(t & 15));
        if td > 3 || ta > 3 {
            return Err(corrupt(
                "JPEG 스캔의 허프만 표 번호가 올바르지 않습니다(0~3).",
            ));
        }
        comps.push(ScanComp { index, td, ta });
    }
    let q = 1 + 2 * ns;
    let (ss, se) = (usize::from(p[q]), usize::from(p[q + 1]));
    let (ah, al) = (u32::from(p[q + 2] >> 4), u32::from(p[q + 2] & 15));
    if ns > 1 {
        let blocks: usize = comps
            .iter()
            .map(|c| frame.comps[c.index].h * frame.comps[c.index].v)
            .sum();
        if blocks > 10 {
            return Err(corrupt(format!(
                "JPEG 스캔의 MCU 블록 수({blocks})가 규격 한도 10을 넘습니다."
            )));
        }
    }
    if frame.progressive() {
        let bad = se > 63
            || ss > se
            || (ss == 0 && se != 0)
            || (ss > 0 && ns != 1)
            || al > 13
            || (ah != 0 && ah != al + 1);
        if bad {
            return Err(corrupt(format!(
                "JPEG progressive 스캔의 범위가 올바르지 않습니다(Ss={ss}, Se={se}, Ah={ah}, Al={al})."
            )));
        }
        Ok(Scan {
            comps,
            ss,
            se,
            ah,
            al,
        })
    } else {
        // 순차 방식은 Ss·Se·Ah·Al을 쓰지 않는다(libjpeg처럼 0, 63, 0, 0으로 본다).
        Ok(Scan {
            comps,
            ss: 0,
            se: 63,
            ah: 0,
            al: 0,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn range_limit_matches_libjpeg_table() {
        assert_eq!(range_limit(0), 128);
        assert_eq!(range_limit(127), 255);
        assert_eq!(range_limit(128), 255);
        assert_eq!(range_limit(511), 255);
        assert_eq!(range_limit(-128), 0);
        assert_eq!(range_limit(-1), 127);
        assert_eq!(range_limit(-129), 0);
        assert_eq!(range_limit(-512), 0);
        // 범위를 크게 벗어나면 libjpeg처럼 1024 주기로 감싼다.
        assert_eq!(range_limit(1024), 128);
    }

    #[test]
    fn idct_of_dc_only_block_is_flat() {
        let mut coef = [0i16; 64];
        coef[0] = 8; // × q 1 → 평균 8/8 = 1 → 129
        let q = [1u16; 64];
        let mut out = [0u8; 64];
        idct_block(&coef, &q, &mut out, 8);
        assert!(out.iter().all(|&v| v == 129), "{out:?}");
    }

    #[test]
    fn huffman_rejects_overfull_table() {
        let mut counts = [0u8; 16];
        counts[0] = 2; // 1비트 부호 2개는 부호 공간을 다 쓴다(모두 1인 부호 포함)
        assert!(Huffman::build(&counts, &[0, 1]).is_err());
        counts[0] = 1;
        counts[1] = 1;
        assert!(Huffman::build(&counts, &[0, 1]).is_ok());
    }

    #[test]
    fn extend_follows_the_standard() {
        assert_eq!(extend(0, 1), -1);
        assert_eq!(extend(1, 1), 1);
        assert_eq!(extend(0, 3), -7);
        assert_eq!(extend(4, 3), 4);
        assert_eq!(extend(0, 0), 0);
    }

    #[test]
    fn garbage_is_rejected_without_panic() {
        let limits = ImageLimits::default();
        assert!(decode(b"", &limits).is_err());
        assert!(decode(&[0xFF, 0xD8, 0xFF], &limits).is_err());
        assert!(decode(&[0xFF, 0xD8, 0xFF, 0xD9], &limits).is_err());
        // 12비트 SOF1.
        let sof = [0xFF, 0xD8, 0xFF, 0xC1, 0, 11, 12, 0, 8, 0, 8, 1, 1, 0x11, 0];
        assert!(matches!(
            decode(&sof, &limits),
            Err(ImageError::Unsupported(_))
        ));
        // 거대한 머리: 파일 길이에 비해 화소가 너무 많다.
        let sof = [
            0xFF, 0xD8, 0xFF, 0xC0, 0, 11, 8, 0x4E, 0x20, 0x4E, 0x20, 1, 1, 0x11, 0,
        ];
        assert!(matches!(
            decode(&sof, &limits),
            Err(ImageError::Truncated(_))
        ));
        assert_eq!(read_info(&sof).unwrap().width, 20000);
        // 산술 부호화.
        let sof = [0xFF, 0xD8, 0xFF, 0xC9, 0, 11, 8, 0, 8, 0, 8, 1, 1, 0x11, 0];
        assert!(matches!(
            decode(&sof, &limits),
            Err(ImageError::Unsupported(_))
        ));
    }
}
