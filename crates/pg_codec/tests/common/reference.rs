//! 느리지만 단순한 기준 구현. 빠른 구현과 결과를 맞대어 보는 데만 쓴다.
//!
//! 기준 구현은 출력 상한 없이(시험 시간을 지키려는 `cap`까지만) 풀고, 오류가 나기 전까지 만든 출력과 오류를
//! 함께 돌려준다. 상한 `limit`을 준 빠른 구현의 기대 결과는 [`Expectation`]이 이 결과에서 끌어낸다.

use super::Kind;
use pg_codec::CodecError;
use pg_codec::checksum::adler32;

/// 기준 구현으로 푼 결과.
pub struct Outcome {
    /// 오류가 나기 전까지(또는 끝까지, 또는 `cap`까지) 만든 출력.
    pub out: Vec<u8>,
    /// 오류로 끝났으면 그 오류.
    pub err: Option<CodecError>,
    /// 깨끗이 끝났을 때 그다음에 읽을 바이트 위치(바이트 경계로 올림).
    pub end: usize,
    /// 출력이 `cap`에 이르러 더 풀지 않았다.
    pub capped: bool,
}

fn corrupt() -> CodecError {
    CodecError::Corrupt("기준 구현이 본 형식 오류".to_string())
}

/// 오류 종류만 비교한다(설명 문구는 구현마다 다르다).
pub fn same_kind(a: &CodecError, b: &CodecError) -> bool {
    matches!(
        (a, b),
        (CodecError::Truncated, CodecError::Truncated)
            | (CodecError::Corrupt(_), CodecError::Corrupt(_))
    )
}

/// zlib 스트림이 깨끗이 끝났을 때 뒤에 붙은 Adler-32의 상태.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Trailer {
    /// zlib이 아니거나, 스트림이 끝까지 가지 못했다.
    NotChecked,
    Good,
    Bad,
    /// 4바이트가 다 오지 않았다.
    Missing,
}

/// 기준 구현을 한 번 돌린 결과에서, 여러 출력 상한에 대한 기대 결과를 끌어낸다.
///
/// 약속: 출력이 상한에 이르면 그 뒤의 입력(오류 포함)은 보지 않는다. 단 zlib에서 출력이 상한과 꼭 같고
/// 스트림도 깨끗이 끝났으면 "끝까지 푼" 것이므로 Adler-32를 확인한다.
pub struct Expectation {
    max_limit: usize,
    /// zlib 머리말에서 난 오류.
    header_err: Option<CodecError>,
    outcome: Outcome,
    trailer: Trailer,
}

impl Expectation {
    /// `max_limit` 이하의 상한에 대해 물어볼 수 있게 기준 구현을 돌린다.
    pub fn new(kind: Kind, input: &[u8], max_limit: usize) -> Self {
        let cap = max_limit.saturating_add(1);
        let empty = || Outcome {
            out: Vec::new(),
            err: None,
            end: 0,
            capped: false,
        };
        let (header_err, outcome, trailer) = match kind {
            Kind::Deflate => (None, inflate(input, cap), Trailer::NotChecked),
            Kind::Lzw => (None, lzw(input, cap), Trailer::NotChecked),
            Kind::PackBits => (None, packbits(input, cap), Trailer::NotChecked),
            Kind::Zlib => match zlib_header(input) {
                Err(err) => (Some(err), empty(), Trailer::NotChecked),
                Ok(body) => {
                    let outcome = inflate(body, cap);
                    let trailer = if outcome.err.is_some() || outcome.capped {
                        Trailer::NotChecked
                    } else {
                        match body.get(outcome.end..outcome.end + 4) {
                            Some(t) => {
                                let want = u32::from_be_bytes([t[0], t[1], t[2], t[3]]);
                                if adler32(&outcome.out) == want {
                                    Trailer::Good
                                } else {
                                    Trailer::Bad
                                }
                            }
                            None => Trailer::Missing,
                        }
                    };
                    (None, outcome, trailer)
                }
            },
        };
        Expectation {
            max_limit,
            header_err,
            outcome,
            trailer,
        }
    }

    /// 출력 상한 `limit`으로 풀었을 때의 기대 결과.
    pub fn at(&self, limit: usize) -> Result<Vec<u8>, CodecError> {
        assert!(limit <= self.max_limit, "준비한 것보다 큰 상한을 물었다");
        if let Some(err) = &self.header_err {
            // 상한이 0이면 처음부터 상한에 이른 것이다.
            return if limit == 0 {
                Ok(Vec::new())
            } else {
                Err(err.clone())
            };
        }
        let out = &self.outcome.out;
        if out.len() > limit {
            return Ok(out[..limit].to_vec());
        }
        let at_limit = out.len() == limit;
        if let Some(err) = &self.outcome.err {
            return if at_limit {
                Ok(out.clone())
            } else {
                Err(err.clone())
            };
        }
        assert!(!self.outcome.capped);
        match self.trailer {
            Trailer::NotChecked | Trailer::Good => Ok(out.clone()),
            Trailer::Bad => Err(corrupt()),
            Trailer::Missing if at_limit => Ok(out.clone()),
            Trailer::Missing => Err(CodecError::Truncated),
        }
    }

    /// 기준 구현이 (상한 없이) 만든 출력의 길이. `max_limit + 1`에서 멈췄을 수 있다.
    pub fn produced(&self) -> usize {
        self.outcome.out.len()
    }
}

// --------------------------------------------------------------------------
// DEFLATE / zlib
// --------------------------------------------------------------------------

struct Bits<'a> {
    data: &'a [u8],
    /// 지금까지 읽은 비트 수.
    pos: usize,
}

impl Bits<'_> {
    fn bit(&mut self) -> Result<u32, CodecError> {
        let byte = *self.data.get(self.pos / 8).ok_or(CodecError::Truncated)?;
        let bit = (byte >> (self.pos % 8)) & 1;
        self.pos += 1;
        Ok(u32::from(bit))
    }

    /// `n`비트를 낮은 비트부터 읽는다. 다 없으면 하나도 읽지 않는다.
    fn bits(&mut self, n: u32) -> Result<u32, CodecError> {
        if self.pos + n as usize > self.data.len() * 8 {
            return Err(CodecError::Truncated);
        }
        let mut value = 0;
        for i in 0..n {
            value |= self.bit()? << i;
        }
        Ok(value)
    }
}

#[derive(PartialEq, Eq, Clone, Copy)]
enum Shape {
    /// 빈 코드가 없는 완전한 코드.
    Complete,
    /// 길이 1짜리 코드 하나뿐(나머지 "1"은 정의되지 않음).
    OneBit,
    /// 코드가 하나도 없다.
    Empty,
}

struct Code {
    count: [i32; 16],
    /// 길이, 기호 순으로 늘어놓은 기호.
    symbols: Vec<u16>,
    shape: Shape,
    is_precode: bool,
}

/// zlib과 같은 기준으로 코드 길이 집합을 받아들이거나 거절한다.
fn make_code(lens: &[u8], is_precode: bool) -> Result<Code, CodecError> {
    let mut count = [0i32; 16];
    for &len in lens {
        count[usize::from(len)] += 1;
    }
    let mut symbols = Vec::new();
    for len in 1..16u8 {
        for (symbol, &l) in lens.iter().enumerate() {
            if l == len {
                symbols.push(symbol as u16);
            }
        }
    }
    let max = (1..16).rev().find(|&l| count[l] != 0).unwrap_or(0);
    if max == 0 {
        return Ok(Code {
            count,
            symbols,
            shape: Shape::Empty,
            is_precode,
        });
    }
    let mut left = 1i32;
    for &n in &count[1..] {
        left = left * 2 - n;
        if left < 0 {
            return Err(corrupt());
        }
    }
    let shape = if left == 0 {
        Shape::Complete
    } else if !is_precode && max == 1 {
        Shape::OneBit
    } else {
        return Err(corrupt());
    };
    Ok(Code {
        count,
        symbols,
        shape,
        is_precode,
    })
}

/// 한 비트씩 읽으며 기호 하나를 푼다.
fn decode_symbol(code: &Code, bits: &mut Bits) -> Result<usize, CodecError> {
    if code.shape == Shape::Empty {
        // zlib은 1비트를 보고 판단한다. 코드 길이 코드에서는 그 비트가 "길이 0"으로 읽힌다.
        bits.bit()?;
        return if code.is_precode {
            Ok(0)
        } else {
            Err(corrupt())
        };
    }
    let mut value = 0i32;
    let mut first = 0i32;
    let mut index = 0i32;
    for len in 1..16 {
        value |= bits.bit()? as i32;
        let count = code.count[len];
        if value - count < first {
            return Ok(usize::from(
                code.symbols[(index + (value - first)) as usize],
            ));
        }
        if code.shape == Shape::OneBit {
            return Err(corrupt());
        }
        index += count;
        first += count;
        first <<= 1;
        value <<= 1;
    }
    Err(corrupt())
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
const ORDER: [usize; 19] = [
    16, 17, 18, 0, 8, 7, 9, 6, 10, 5, 11, 4, 12, 3, 13, 2, 14, 1, 15,
];

/// 블록의 기호들을 푼다. 출력이 `cap`에 이르면 `Ok(true)`.
fn codes(
    bits: &mut Bits,
    out: &mut Vec<u8>,
    cap: usize,
    lit: &Code,
    dist: &Code,
) -> Result<bool, CodecError> {
    loop {
        let symbol = decode_symbol(lit, bits)?;
        if symbol < 256 {
            if out.len() >= cap {
                return Ok(true);
            }
            out.push(symbol as u8);
        } else if symbol == 256 {
            return Ok(false);
        } else {
            let index = symbol - 257;
            if index >= 29 {
                return Err(corrupt());
            }
            let len = LEN_BASE[index] + bits.bits(LEN_EXTRA[index])? as usize;
            let dsym = decode_symbol(dist, bits)?;
            if dsym >= 30 {
                return Err(corrupt());
            }
            let distance = DIST_BASE[dsym] + bits.bits(DIST_EXTRA[dsym])? as usize;
            if distance > out.len() {
                return Err(corrupt());
            }
            for _ in 0..len {
                if out.len() >= cap {
                    return Ok(true);
                }
                let byte = out[out.len() - distance];
                out.push(byte);
            }
        }
    }
}

fn dynamic_codes(bits: &mut Bits) -> Result<(Code, Code), CodecError> {
    let nlen = bits.bits(5)? as usize + 257;
    let ndist = bits.bits(5)? as usize + 1;
    let ncode = bits.bits(4)? as usize + 4;
    if nlen > 286 || ndist > 30 {
        return Err(corrupt());
    }
    let mut pre_lens = [0u8; 19];
    for &symbol in ORDER.iter().take(ncode) {
        pre_lens[symbol] = bits.bits(3)? as u8;
    }
    let pre = make_code(&pre_lens, true)?;
    let mut lens = vec![0u8; nlen + ndist];
    let mut have = 0;
    while have < lens.len() {
        let symbol = decode_symbol(&pre, bits)?;
        if symbol < 16 {
            lens[have] = symbol as u8;
            have += 1;
            continue;
        }
        // 덧붙은 비트까지 다 읽은 다음에 검사한다(zlib과 같은 순서).
        let (repeat, value) = match symbol {
            16 => {
                let repeat = 3 + bits.bits(2)? as usize;
                if have == 0 {
                    return Err(corrupt());
                }
                (repeat, lens[have - 1])
            }
            17 => (3 + bits.bits(3)? as usize, 0),
            _ => (11 + bits.bits(7)? as usize, 0),
        };
        if have + repeat > lens.len() {
            return Err(corrupt());
        }
        lens[have..have + repeat].fill(value);
        have += repeat;
    }
    if lens[256] == 0 {
        return Err(corrupt());
    }
    let lit = make_code(&lens[..nlen], false)?;
    let dist = make_code(&lens[nlen..], false)?;
    Ok((lit, dist))
}

fn inflate_inner(bits: &mut Bits, out: &mut Vec<u8>, cap: usize) -> Result<bool, CodecError> {
    loop {
        let last = bits.bits(1)?;
        let capped = match bits.bits(2)? {
            0 => {
                bits.pos = bits.pos.div_ceil(8) * 8;
                let len = bits.bits(16)?;
                let nlen = bits.bits(16)?;
                if len != (!nlen & 0xFFFF) {
                    return Err(corrupt());
                }
                let start = bits.pos / 8;
                let avail = bits.data.len() - start;
                let n = (len as usize).min(avail);
                let room = cap - out.len();
                // 있는 만큼은 옮긴 것으로 친다(상한이 그 안에 있으면 상한에서 멈춘 것이 된다).
                out.extend_from_slice(&bits.data[start..start + n.min(room)]);
                if n > room {
                    true
                } else {
                    bits.pos += n * 8;
                    if n < len as usize {
                        return Err(CodecError::Truncated);
                    }
                    false
                }
            }
            1 => {
                let mut lens = [8u8; 288];
                lens[144..256].fill(9);
                lens[256..280].fill(7);
                let lit = make_code(&lens, false)?;
                let dist = make_code(&[5u8; 32], false)?;
                codes(bits, out, cap, &lit, &dist)?
            }
            2 => {
                let (lit, dist) = dynamic_codes(bits)?;
                codes(bits, out, cap, &lit, &dist)?
            }
            _ => return Err(corrupt()),
        };
        if capped {
            return Ok(true);
        }
        if last == 1 {
            return Ok(false);
        }
    }
}

/// 포장 없는 DEFLATE를 기준 구현으로 푼다. 출력은 `cap`바이트까지만 만든다.
pub fn inflate(data: &[u8], cap: usize) -> Outcome {
    let mut bits = Bits { data, pos: 0 };
    let mut out = Vec::new();
    let result = inflate_inner(&mut bits, &mut out, cap);
    Outcome {
        out,
        capped: matches!(result, Ok(true)),
        err: result.err(),
        end: bits.pos.div_ceil(8),
    }
}

/// zlib 머리말을 확인하고 그 뒤의 DEFLATE 부분을 돌려준다(확인 순서는 zlib과 같다).
fn zlib_header(data: &[u8]) -> Result<&[u8], CodecError> {
    if data.len() < 2 {
        return Err(CodecError::Truncated);
    }
    let (cmf, flg) = (u32::from(data[0]), u32::from(data[1]));
    if (cmf * 256 + flg) % 31 != 0 || cmf & 0x0F != 8 || cmf >> 4 > 7 {
        return Err(corrupt());
    }
    if flg & 0x20 != 0 {
        return Err(if data.len() < 6 {
            CodecError::Truncated
        } else {
            corrupt()
        });
    }
    Ok(&data[2..])
}

// --------------------------------------------------------------------------
// TIFF LZW
// --------------------------------------------------------------------------

/// TIFF 6.0 LZW를 정의 그대로(문자열 사전을 그대로 들고) 푼다. 출력은 `cap`바이트까지만 만든다.
pub fn lzw(data: &[u8], cap: usize) -> Outcome {
    let mut out: Vec<u8> = Vec::new();
    let outcome = |out: Vec<u8>, err: Option<CodecError>, capped: bool| Outcome {
        out,
        err,
        end: 0,
        capped,
    };
    if data.len() >= 2 && data[0] == 0 && data[1] & 1 == 1 {
        return outcome(out, Some(corrupt()), false);
    }
    let mut table: Vec<Vec<u8>> = (0..258u32)
        .map(|i| if i < 256 { vec![i as u8] } else { Vec::new() })
        .collect();
    let mut width = 9usize;
    let mut bitpos = 0usize;
    let mut old: Option<Vec<u8>> = None;
    loop {
        if bitpos + width > data.len() * 8 {
            return outcome(out, None, false);
        }
        let mut code = 0usize;
        for _ in 0..width {
            code = (code << 1) | usize::from((data[bitpos / 8] >> (7 - bitpos % 8)) & 1);
            bitpos += 1;
        }
        if code == 256 {
            table.truncate(258);
            width = 9;
            old = None;
            continue;
        }
        if code == 257 {
            return outcome(out, None, false);
        }
        let entry = match &old {
            None => {
                if code > 255 {
                    return outcome(out, Some(corrupt()), false);
                }
                table[code].clone()
            }
            Some(prev) => {
                let entry = if code < table.len() {
                    table[code].clone()
                } else if code == table.len() && table.len() < 4096 {
                    let mut s = prev.clone();
                    s.push(prev[0]);
                    s
                } else {
                    return outcome(out, Some(corrupt()), false);
                };
                if table.len() < 4096 {
                    let mut added = prev.clone();
                    added.push(entry[0]);
                    table.push(added);
                    if table.len() + 1 == (1 << width) && width < 12 {
                        width += 1;
                    }
                }
                entry
            }
        };
        for &byte in &entry {
            if out.len() >= cap {
                return outcome(out, None, true);
            }
            out.push(byte);
        }
        if out.len() >= cap {
            return outcome(out, None, true);
        }
        old = Some(entry);
    }
}

// --------------------------------------------------------------------------
// PackBits
// --------------------------------------------------------------------------

/// PackBits를 정의 그대로 푼다. 런 도중에 입력이 끝나면 있는 만큼 옮긴 뒤 `Truncated`.
pub fn packbits(data: &[u8], cap: usize) -> Outcome {
    let mut out = Vec::new();
    let mut err = None;
    let mut i = 0;
    'outer: while i < data.len() {
        let head = data[i];
        i += 1;
        if head < 128 {
            for k in 0..usize::from(head) + 1 {
                if out.len() >= cap {
                    break 'outer;
                }
                match data.get(i + k) {
                    Some(&byte) => out.push(byte),
                    None => {
                        err = Some(CodecError::Truncated);
                        break 'outer;
                    }
                }
            }
            i += usize::from(head) + 1;
        } else if head > 128 {
            if out.len() >= cap {
                break;
            }
            let Some(&byte) = data.get(i) else {
                err = Some(CodecError::Truncated);
                break;
            };
            i += 1;
            for _ in 0..257 - usize::from(head) {
                if out.len() >= cap {
                    break 'outer;
                }
                out.push(byte);
            }
        }
    }
    let capped = out.len() >= cap;
    Outcome {
        out,
        err,
        end: 0,
        capped,
    }
}
