//! DEFLATE(RFC 1951) 해제와 zlib(RFC 1950) 포장 해제.
//!
//! 공개 함수는 [`inflate_raw`]와 [`zlib_decompress`] 둘이다. 이름과 인자는 다른 crate가 쓰고 있으니 바꾸지 않는다.
//!
//! 구현 요약
//! - stored, fixed Huffman, dynamic Huffman 블록을 모두 푼다.
//! - Huffman 코드는 표로 푼다. 리터럴·길이 코드는 1차 표 10비트, 거리 코드는 1차 표 8비트이고
//!   그보다 긴 코드는 보조 표로 넘긴다.
//! - 입력과 출력에 여유가 넉넉한 동안은 검사를 줄인 빠른 경로로 풀고, 입력 끝이나 출력 상한 근처에서는
//!   기호 하나마다 모든 검사를 하는 느린 경로로 푼다.
//! - 무엇을 손상으로 보고 무엇을 받아 주는지는 zlib과 같게 맞췄다. 코드 길이 집합이 넘치거나 모자라면 손상이지만,
//!   길이 1짜리 코드 하나뿐인 리터럴·길이/거리 표와 코드가 하나도 없는 거리 표는 zlib처럼 받아 주고,
//!   거기서 정의되지 않은 코드가 실제로 쓰였을 때 손상으로 알린다.
//! - 입력이 모자라 판단할 수 없으면 [`CodecError::Truncated`], 형식이 틀렸으면 [`CodecError::Corrupt`]다.

use crate::checksum::adler32;
use crate::{CodecError, corrupt, grow_zeroed, initial_capacity};

/// 리터럴·길이 1차 표의 비트 수.
const LIT_BITS: u32 = 10;
const LIT_SIZE: usize = 1 << LIT_BITS;
/// 거리 1차 표의 비트 수.
const DIST_BITS: u32 = 8;
const DIST_SIZE: usize = 1 << DIST_BITS;
/// 코드 길이 코드(dynamic 블록 머리말) 표의 비트 수. 이 코드는 7비트를 넘지 않는다.
const PRE_BITS: u32 = 7;
const PRE_SIZE: usize = 1 << PRE_BITS;
/// DEFLATE Huffman 코드의 최대 길이.
const MAX_CODE_BITS: usize = 15;
/// 한 표에 들어갈 수 있는 기호 수의 최대(고정 리터럴·길이 표의 288).
const MAX_SYMBOLS: usize = 288;

// 표 항목(u32)의 배치
//   비트 16..=31  내용: 리터럴 바이트 / 길이·거리의 기준값 / 보조 표가 시작하는 위치 / 코드 길이 코드의 기호
//   비트 15       리터럴
//   비트 14       예외(보조 표로 가기, 블록 끝, 정의되지 않은 코드)
//   비트 13       보조 표로 가기
//   비트 12       블록 끝
//   비트 8..=11   이 항목에서 쓰는 코드 비트 수. 보조 표로 가는 항목에서는 보조 표의 비트 수
//   비트 0..=7    이 항목에서 버릴 비트 수 = 코드 비트 수 + 덧붙은 비트 수. 보조 표로 가는 항목에서는 1차 표의 비트 수
const E_LITERAL: u32 = 1 << 15;
const E_EXCEPT: u32 = 1 << 14;
const E_SUBTABLE: u32 = 1 << 13;
const E_EOB: u32 = 1 << 12;

/// 빠른 경로를 한 바퀴 도는 데 필요한 입력 여유. 8바이트 읽기를 두 번 하고 그 사이에 최대 7바이트를 나아간다.
const FAST_IN_MARGIN: usize = 16;
/// 빠른 경로를 한 바퀴 도는 데 필요한 출력 여유. 리터럴 2개 + 최대 길이 258 복사 + 뭉텅이 복사가 넘치는 몫.
const FAST_OUT_MARGIN: usize = 2 + 258 + 32;

const LEN_BASE: [u16; 29] = [
    3, 4, 5, 6, 7, 8, 9, 10, 11, 13, 15, 17, 19, 23, 27, 31, 35, 43, 51, 59, 67, 83, 99, 115, 131,
    163, 195, 227, 258,
];
const LEN_EXTRA: [u8; 29] = [
    0, 0, 0, 0, 0, 0, 0, 0, 1, 1, 1, 1, 2, 2, 2, 2, 3, 3, 3, 3, 4, 4, 4, 4, 5, 5, 5, 5, 0,
];
const DIST_BASE: [u16; 30] = [
    1, 2, 3, 4, 5, 7, 9, 13, 17, 25, 33, 49, 65, 97, 129, 193, 257, 385, 513, 769, 1025, 1537,
    2049, 3073, 4097, 6145, 8193, 12289, 16385, 24577,
];
const DIST_EXTRA: [u8; 30] = [
    0, 0, 0, 0, 1, 1, 2, 2, 3, 3, 4, 4, 5, 5, 6, 6, 7, 7, 8, 8, 9, 9, 10, 10, 11, 11, 12, 12, 13,
    13,
];
/// dynamic 블록 머리말에서 코드 길이 코드의 길이가 적히는 순서.
const PRECODE_ORDER: [usize; 19] = [
    16, 17, 18, 0, 8, 7, 9, 6, 10, 5, 11, 4, 12, 3, 13, 2, 14, 1, 15,
];

/// 포장 없는 DEFLATE 스트림을 푼다. 출력이 `max_output`에 이르면 멈추고 `Ok`를 돌려준다.
///
/// 마지막 블록이 끝난 뒤에 남은 입력은 보지 않는다.
pub fn inflate_raw(input: &[u8], max_output: usize) -> Result<Vec<u8>, CodecError> {
    let mut inflater = Inflater::new(input, max_output)?;
    inflater.run()?;
    Ok(inflater.finish())
}

/// zlib 스트림(2바이트 머리말 + DEFLATE + Adler-32)을 푼다.
/// 스트림 끝까지 풀었을 때만 Adler-32를 확인하고, `max_output`에서 멈춘 경우에는 확인하지 않는다.
///
/// - 머리말은 압축 방식(8), 창 크기(32KB 이하), 검사값(FCHECK)을 확인한다. 미리 정한 사전(FDICT)을 쓰는
///   스트림은 풀 수 없으므로 손상으로 알린다.
/// - 풀린 양이 `max_output`과 꼭 같고 그 자리에서 스트림도 깨끗이 끝났다면 "끝까지 푼" 것이므로 Adler-32를
///   확인한다(불일치는 `Corrupt`). 그 자리에서 스트림이 더 이어지거나, 끝을 확인하다가 입력이 모자라거나 형식이
///   틀린 것은 "남은 입력"의 일이므로 무시하고 `Ok`를 돌려준다.
/// - 스트림이 끝난 뒤에 남은 입력은 보지 않는다.
pub fn zlib_decompress(input: &[u8], max_output: usize) -> Result<Vec<u8>, CodecError> {
    let body = match zlib_body(input) {
        Ok(body) => body,
        // 출력 상한이 0이면 처음부터 상한에 이른 것이므로 입력을 따지지 않는다.
        Err(_) if max_output == 0 => return Ok(Vec::new()),
        Err(err) => return Err(err),
    };
    let mut inflater = Inflater::new(body, max_output)?;
    let end = inflater.run()?;
    let trailer_at = inflater.byte_position();
    let out = inflater.finish();
    if end == End::Finished {
        let trailer = trailer_at
            .checked_add(4)
            .and_then(|trailer_end| body.get(trailer_at..trailer_end));
        match trailer {
            Some(&[a, b, c, d]) => {
                if adler32(&out) != u32::from_be_bytes([a, b, c, d]) {
                    return Err(corrupt(
                        "Adler-32 검사값이 맞지 않습니다(풀린 데이터가 원본과 다릅니다)",
                    ));
                }
            }
            // 검사값 4바이트가 다 오지 않았다. 출력이 상한에 이르렀다면 남은 입력의 일이라 넘어간다.
            _ if out.len() >= max_output => {}
            _ => return Err(CodecError::Truncated),
        }
    }
    Ok(out)
}

/// zlib 머리말 2바이트를 확인하고 그 뒤의 DEFLATE 부분을 돌려준다.
fn zlib_body(input: &[u8]) -> Result<&[u8], CodecError> {
    let (&[cmf, flg], body) = input
        .split_first_chunk::<2>()
        .ok_or(CodecError::Truncated)?;
    if (u32::from(cmf) * 256 + u32::from(flg)) % 31 != 0 {
        return Err(corrupt("zlib 머리말의 검사값(FCHECK)이 맞지 않습니다"));
    }
    if cmf & 0x0F != 8 {
        return Err(corrupt("zlib 머리말의 압축 방식이 DEFLATE(8)가 아닙니다"));
    }
    if cmf >> 4 > 7 {
        return Err(corrupt("zlib 머리말의 창 크기가 32KB를 넘습니다"));
    }
    if flg & 0x20 != 0 {
        // 사전 번호 4바이트까지는 와야 "사전이 필요한 스트림"이라고 말할 수 있다(zlib과 같은 순서).
        if body.len() < 4 {
            return Err(CodecError::Truncated);
        }
        return Err(corrupt(
            "미리 정한 사전(FDICT)을 쓰는 zlib 스트림은 지원하지 않습니다",
        ));
    }
    Ok(body)
}

/// 스트림이 어떻게 끝났는지.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum End {
    /// 마지막 블록의 끝까지 풀었다.
    Finished,
    /// 출력이 `max_output`에 이르러 멈췄다.
    Limit,
}

/// 블록 안에서 한 걸음 나아간 결과.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Step {
    Continue,
    BlockEnd,
    Limit,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum TableKind {
    Precode,
    LitLen,
    Dist,
}

/// 정의되지 않은 코드 항목. `bits`비트를 보면 정의되지 않았음을 알 수 있다.
const fn invalid_entry(bits: u32) -> u32 {
    E_EXCEPT | (bits << 8) | bits
}

/// 기호 하나의 표 항목을 만든다. `code_bits`는 이 표(1차 또는 보조)에서 쓰는 코드 비트 수.
fn make_entry(kind: TableKind, symbol: usize, code_bits: u32) -> u32 {
    let plain = (code_bits << 8) | code_bits;
    match kind {
        TableKind::Precode => ((symbol as u32) << 16) | plain,
        TableKind::LitLen => {
            if symbol < 256 {
                ((symbol as u32) << 16) | E_LITERAL | plain
            } else if symbol == 256 {
                E_EXCEPT | E_EOB | plain
            } else {
                // 257..=285는 길이. 286, 287은 고정 코드에 자리만 있고 쓰이지 않는 기호다.
                match (LEN_BASE.get(symbol - 257), LEN_EXTRA.get(symbol - 257)) {
                    (Some(&base), Some(&extra)) => {
                        (u32::from(base) << 16) | (code_bits << 8) | (code_bits + u32::from(extra))
                    }
                    _ => invalid_entry(code_bits),
                }
            }
        }
        // 0..=29는 거리. 30, 31은 고정 코드에 자리만 있고 쓰이지 않는 기호다.
        TableKind::Dist => match (DIST_BASE.get(symbol), DIST_EXTRA.get(symbol)) {
            (Some(&base), Some(&extra)) => {
                (u32::from(base) << 16) | (code_bits << 8) | (code_bits + u32::from(extra))
            }
            _ => invalid_entry(code_bits),
        },
    }
}

/// 코드 길이 목록 `lens`로 해제 표를 만든다.
///
/// `primary`는 길이가 `1 << primary_bits`인 1차 표이고, 그보다 긴 코드는 `sub`에 보조 표를 만들어 잇는다.
/// 넘치는 집합과 모자란 집합은 `Corrupt`다. 단, zlib처럼 다음 둘은 받아 준다.
/// - 리터럴·길이/거리 표에서 길이 1짜리 코드 하나뿐인 집합: 남는 코드 "1"은 정의되지 않은 코드로 둔다.
/// - 코드가 하나도 없는 집합: 모든 코드를 정의되지 않은 코드로 둔다.
fn build_table(
    kind: TableKind,
    lens: &[u8],
    primary: &mut [u32],
    primary_bits: u32,
    sub: &mut Vec<u32>,
) -> Result<(), CodecError> {
    sub.clear();
    let primary_mask = (1usize << primary_bits) - 1;
    if lens.len() > MAX_SYMBOLS || primary.len() != primary_mask + 1 || primary_mask >= LIT_SIZE {
        return Err(corrupt("Huffman 표를 만들 수 없습니다(내부 크기 오류)"));
    }

    let mut count = [0u16; MAX_CODE_BITS + 1];
    for &len in lens {
        match count.get_mut(usize::from(len)) {
            Some(slot) => *slot += 1,
            None => return Err(corrupt("Huffman 코드 길이가 15비트를 넘습니다")),
        }
    }
    let max_len = (1..=MAX_CODE_BITS)
        .rev()
        .find(|&len| count[len] != 0)
        .unwrap_or(0);
    if max_len == 0 {
        // 코드가 하나도 없다. zlib은 이 표를 그대로 두고, 실제로 코드를 읽을 때 1비트를 보고 판단한다.
        // 코드 길이 코드에서는 그 1비트가 "길이 0"으로 읽힌다(결국 블록 끝 기호가 없어 손상이 된다).
        let entry = match kind {
            TableKind::Precode => make_entry(TableKind::Precode, 0, 1),
            TableKind::LitLen | TableKind::Dist => invalid_entry(1),
        };
        primary.fill(entry);
        return Ok(());
    }

    // 넘침·모자람 검사(Kraft 부등식).
    let mut left: i32 = 1;
    for &n in &count[1..] {
        left = (left << 1) - i32::from(n);
        if left < 0 {
            return Err(corrupt(match kind {
                TableKind::Precode => "코드 길이 코드가 넘칩니다(코드가 겹칩니다)",
                TableKind::LitLen => "리터럴·길이 코드가 넘칩니다(코드가 겹칩니다)",
                TableKind::Dist => "거리 코드가 넘칩니다(코드가 겹칩니다)",
            }));
        }
    }
    if left > 0 {
        if kind == TableKind::Precode || max_len != 1 {
            return Err(corrupt(match kind {
                TableKind::Precode => "코드 길이 코드가 모자랍니다(빈 코드가 있습니다)",
                TableKind::LitLen => "리터럴·길이 코드가 모자랍니다(빈 코드가 있습니다)",
                TableKind::Dist => "거리 코드가 모자랍니다(빈 코드가 있습니다)",
            }));
        }
        // 길이 1짜리 코드 하나뿐: 나머지 절반은 정의되지 않은 코드다.
        primary.fill(invalid_entry(1));
    }

    // 길이별 첫 코드(RFC 1951 3.2.2).
    let mut next_code = [0u32; MAX_CODE_BITS + 1];
    let mut code = 0u32;
    for len in 1..=MAX_CODE_BITS {
        let shorter = if len > 1 {
            u32::from(count[len - 1])
        } else {
            0
        };
        code = (code + shorter) << 1;
        next_code[len] = code;
    }

    // 1단계: 기호마다 코드를 정하고(비트 순서를 뒤집어 표의 색인으로 쓴다), 보조 표가 필요한 곳의 크기를 잰다.
    let mut reversed = [0u16; MAX_SYMBOLS];
    let mut sub_bits = [0u8; LIT_SIZE];
    for (&len, slot) in lens.iter().zip(reversed.iter_mut()) {
        let len = usize::from(len);
        if len == 0 {
            continue;
        }
        let code = next_code[len];
        next_code[len] += 1;
        let rev = ((code & 0xFFFF) as u16).reverse_bits() >> (16 - len);
        *slot = rev;
        if len as u32 > primary_bits {
            let prefix = usize::from(rev) & primary_mask;
            sub_bits[prefix] = sub_bits[prefix].max((len as u32 - primary_bits) as u8);
        }
    }
    if max_len as u32 > primary_bits {
        for (prefix, &bits) in sub_bits.iter().enumerate().take(primary_mask + 1) {
            if bits == 0 {
                continue;
            }
            let offset = sub.len();
            if offset > 0xFFFF {
                return Err(corrupt("Huffman 보조 표가 너무 큽니다(내부 크기 오류)"));
            }
            sub.resize(offset + (1usize << bits), invalid_entry(1));
            primary[prefix] = ((offset as u32) << 16)
                | E_EXCEPT
                | E_SUBTABLE
                | (u32::from(bits) << 8)
                | primary_bits;
        }
    }

    // 2단계: 표를 채운다. 길이 L인 코드는 아래 L비트가 그 코드인 모든 칸에 들어간다.
    for (symbol, (&len, &rev)) in lens.iter().zip(reversed.iter()).enumerate() {
        let len = u32::from(len);
        if len == 0 {
            continue;
        }
        let rev = usize::from(rev);
        if len <= primary_bits {
            let entry = make_entry(kind, symbol, len);
            let mut index = rev;
            while index <= primary_mask {
                primary[index] = entry;
                index += 1usize << len;
            }
        } else {
            let pointer = primary[rev & primary_mask];
            let offset = (pointer >> 16) as usize;
            let size = 1usize << ((pointer >> 8) & 0xF);
            let rest = len - primary_bits;
            let entry = make_entry(kind, symbol, rest);
            let mut index = rev >> primary_bits;
            while index < size {
                if let Some(slot) = sub.get_mut(offset + index) {
                    *slot = entry;
                }
                index += 1usize << rest;
            }
        }
    }
    Ok(())
}

/// `pos`부터 8바이트를 little-endian 64비트로 읽는다. 8바이트가 안 남았으면 0(빠른 경로에서는 일어나지 않는다).
#[inline(always)]
fn load_u64_le(input: &[u8], pos: usize) -> u64 {
    match input.get(pos..).and_then(|rest| rest.first_chunk::<8>()) {
        Some(chunk) => u64::from_le_bytes(*chunk),
        None => 0,
    }
}

/// 이미 쓴 출력에서 `distance`만큼 앞의 내용을 `len`바이트 복사한다(겹쳐도 된다). 넘치게 쓰지 않는다.
/// 호출자는 `1 <= distance <= pos`와 `pos + len <= out.len()`을 지킨다.
#[inline]
fn copy_match(out: &mut [u8], pos: usize, distance: usize, len: usize) {
    let src = pos - distance;
    if distance >= len {
        out.copy_within(src..src + len, pos);
    } else if distance == 1 {
        let byte = out[src];
        out[pos..pos + len].fill(byte);
    } else {
        // 겹치는 복사: 주기가 distance인 무늬다. 이미 만든 부분을 두 배씩 늘려 가며 복사한다.
        let mut done = 0;
        let mut avail = distance;
        while done < len {
            let n = avail.min(len - done);
            out.copy_within(src..src + n, pos + done);
            done += n;
            avail += n;
        }
    }
}

struct Inflater<'a> {
    input: &'a [u8],
    /// 비트 버퍼로 옮긴 입력 바이트 수.
    pos: usize,
    /// 아직 쓰지 않은 비트. 가장 낮은 비트가 다음 비트다.
    /// `bitcnt`번째 이상의 비트는 0이거나, 입력에서 이어지는 진짜 다음 비트다(다시 채울 때 같은 값이 겹쳐 들어온다).
    bitbuf: u64,
    /// `bitbuf`에서 유효한 비트 수(0..=63). 지금까지 쓴 비트 수는 `pos * 8 - bitcnt`.
    bitcnt: u32,
    /// 출력 작업 버퍼. 길이는 `max_output`을 넘지 않고, `out_pos` 뒤는 아직 쓰지 않은 자리다.
    out: Vec<u8>,
    out_pos: usize,
    max_output: usize,
    lit: [u32; LIT_SIZE],
    dist: [u32; DIST_SIZE],
    lit_sub: Vec<u32>,
    dist_sub: Vec<u32>,
    /// `lit`·`dist`에 고정 Huffman 표가 들어 있는지.
    fixed_ready: bool,
}

impl<'a> Inflater<'a> {
    fn new(input: &'a [u8], max_output: usize) -> Result<Self, CodecError> {
        let mut out = Vec::new();
        grow_zeroed(
            &mut out,
            initial_capacity(input.len(), max_output),
            max_output,
        )?;
        Ok(Inflater {
            input,
            pos: 0,
            bitbuf: 0,
            bitcnt: 0,
            out,
            out_pos: 0,
            max_output,
            lit: [invalid_entry(1); LIT_SIZE],
            dist: [invalid_entry(1); DIST_SIZE],
            lit_sub: Vec::new(),
            dist_sub: Vec::new(),
            fixed_ready: false,
        })
    }

    /// 푼 출력을 꺼낸다.
    fn finish(mut self) -> Vec<u8> {
        self.out.truncate(self.out_pos);
        self.out
    }

    /// 지금까지 쓴 비트를 바이트 단위로 올림한 위치(바이트 경계에 맞춘 다음 읽을 자리).
    fn byte_position(&self) -> usize {
        self.pos - (self.bitcnt / 8) as usize
    }

    fn run(&mut self) -> Result<End, CodecError> {
        match self.run_blocks() {
            Ok(end) => Ok(end),
            // 출력이 상한에 이른 뒤에 만난 오류는 "남은 입력"의 일이므로 무시한다.
            Err(_) if self.out_pos >= self.max_output => Ok(End::Limit),
            Err(err) => Err(err),
        }
    }

    fn run_blocks(&mut self) -> Result<End, CodecError> {
        loop {
            self.need(3)?;
            let last = self.take(1) == 1;
            let step = match self.take(2) {
                0 => self.stored_block()?,
                1 => {
                    self.use_fixed_tables()?;
                    self.huffman_block()?
                }
                2 => {
                    self.read_dynamic_tables()?;
                    self.huffman_block()?
                }
                _ => return Err(corrupt("DEFLATE 블록 종류가 잘못되었습니다(3)")),
            };
            if step == Step::Limit {
                return Ok(End::Limit);
            }
            if last {
                return Ok(End::Finished);
            }
        }
    }

    /// 입력이 남아 있는 한 비트 버퍼를 56비트 이상으로 채운다.
    #[inline]
    fn refill(&mut self) {
        while self.bitcnt < 56 {
            let Some(&byte) = self.input.get(self.pos) else {
                break;
            };
            self.bitbuf |= u64::from(byte) << self.bitcnt;
            self.pos += 1;
            self.bitcnt += 8;
        }
    }

    /// `n`비트(32 이하)가 준비되게 한다. 입력이 모자라면 `Truncated`.
    #[inline]
    fn need(&mut self, n: u32) -> Result<(), CodecError> {
        if self.bitcnt < n {
            self.refill();
            if self.bitcnt < n {
                return Err(CodecError::Truncated);
            }
        }
        Ok(())
    }

    /// 준비된 비트에서 `n`비트(32 이하)를 꺼낸다. 먼저 `need`로 확인해 둔다.
    #[inline]
    fn take(&mut self, n: u32) -> u32 {
        let value = (self.bitbuf & ((1u64 << n) - 1)) as u32;
        self.drop_bits(n);
        value
    }

    /// 준비된 비트에서 `n`비트를 버린다. 호출자는 `n <= bitcnt`를 지킨다.
    #[inline]
    fn drop_bits(&mut self, n: u32) {
        self.bitbuf >>= n & 63;
        self.bitcnt -= n;
    }

    /// stored 블록: 바이트 경계에 맞춘 뒤 LEN, NLEN, 그리고 LEN바이트를 그대로 옮긴다.
    fn stored_block(&mut self) -> Result<Step, CodecError> {
        self.drop_bits(self.bitcnt & 7);
        self.need(32)?;
        let len = self.take(16);
        let nlen = self.take(16);
        if len != (!nlen & 0xFFFF) {
            return Err(corrupt(
                "stored 블록의 길이(LEN)와 그 보수(NLEN)가 맞지 않습니다",
            ));
        }
        // 비트 버퍼에 남은 것은 바이트 단위이므로 입력 위치로 되돌린다.
        self.pos = self.byte_position();
        self.bitbuf = 0;
        self.bitcnt = 0;

        let len = len as usize;
        let room = self.max_output - self.out_pos;
        let n = len.min(room);
        let src = self
            .pos
            .checked_add(n)
            .and_then(|end| self.input.get(self.pos..end))
            .ok_or(CodecError::Truncated)?;
        if self.out.len() - self.out_pos < n {
            grow_zeroed(&mut self.out, self.out_pos + n, self.max_output)?;
        }
        match self.out.get_mut(self.out_pos..self.out_pos + n) {
            Some(dst) => dst.copy_from_slice(src),
            None => return Err(corrupt("출력 버퍼 크기가 맞지 않습니다(내부 오류)")),
        }
        self.out_pos += n;
        self.pos += n;
        if n < len {
            return Ok(Step::Limit);
        }
        Ok(Step::BlockEnd)
    }

    /// 고정 Huffman 표(RFC 1951 3.2.6)를 준비한다.
    fn use_fixed_tables(&mut self) -> Result<(), CodecError> {
        if self.fixed_ready {
            return Ok(());
        }
        let mut lens = [8u8; MAX_SYMBOLS];
        lens[144..256].fill(9);
        lens[256..280].fill(7);
        build_table(
            TableKind::LitLen,
            &lens,
            &mut self.lit,
            LIT_BITS,
            &mut self.lit_sub,
        )?;
        build_table(
            TableKind::Dist,
            &[5u8; 32],
            &mut self.dist,
            DIST_BITS,
            &mut self.dist_sub,
        )?;
        self.fixed_ready = true;
        Ok(())
    }

    /// dynamic 블록 머리말을 읽어 리터럴·길이 표와 거리 표를 만든다.
    fn read_dynamic_tables(&mut self) -> Result<(), CodecError> {
        self.fixed_ready = false;
        self.need(14)?;
        let nlen = self.take(5) as usize + 257;
        let ndist = self.take(5) as usize + 1;
        let ncode = self.take(4) as usize + 4;
        if nlen > 286 || ndist > 30 {
            return Err(corrupt("길이 또는 거리 기호의 수가 너무 많습니다"));
        }

        let mut pre_lens = [0u8; 19];
        for &symbol in PRECODE_ORDER.iter().take(ncode) {
            self.need(3)?;
            pre_lens[symbol] = self.take(3) as u8;
        }
        let mut pre = [0u32; PRE_SIZE];
        let mut no_sub = Vec::new();
        build_table(
            TableKind::Precode,
            &pre_lens,
            &mut pre,
            PRE_BITS,
            &mut no_sub,
        )?;

        let total = nlen + ndist;
        let mut lens = [0u8; 286 + 30];
        let mut have = 0usize;
        while have < total {
            self.refill();
            let entry = pre[(self.bitbuf as usize) & (PRE_SIZE - 1)];
            let bits = entry & 0xFF;
            let symbol = entry >> 16;
            let (extra_bits, base) = match symbol {
                0..=15 => (0, 1),
                16 => (2, 3),
                17 => (3, 3),
                _ => (7, 11),
            };
            if self.bitcnt < bits + extra_bits {
                return Err(CodecError::Truncated);
            }
            self.drop_bits(bits);
            let repeat = base + self.take(extra_bits) as usize;
            let value = match symbol {
                0..=15 => symbol as u8,
                16 => {
                    if have == 0 {
                        return Err(corrupt(
                            "코드 길이 반복(16)이 맨 앞에 나와 되풀이할 값이 없습니다",
                        ));
                    }
                    lens[have - 1]
                }
                _ => 0,
            };
            if have + repeat > total {
                return Err(corrupt("코드 길이 반복이 정해진 기호 수를 넘습니다"));
            }
            lens[have..have + repeat].fill(value);
            have += repeat;
        }

        if lens[256] == 0 {
            return Err(corrupt("블록 끝 기호(256)에 코드가 없습니다"));
        }
        build_table(
            TableKind::LitLen,
            &lens[..nlen],
            &mut self.lit,
            LIT_BITS,
            &mut self.lit_sub,
        )?;
        build_table(
            TableKind::Dist,
            &lens[nlen..total],
            &mut self.dist,
            DIST_BITS,
            &mut self.dist_sub,
        )
    }

    /// Huffman 블록 하나를 블록 끝 기호나 출력 상한까지 푼다.
    fn huffman_block(&mut self) -> Result<Step, CodecError> {
        loop {
            if self.input.len() - self.pos >= FAST_IN_MARGIN {
                if self.out.len() - self.out_pos < FAST_OUT_MARGIN {
                    grow_zeroed(
                        &mut self.out,
                        self.out_pos.saturating_add(FAST_OUT_MARGIN),
                        self.max_output,
                    )?;
                }
                if self.out.len() - self.out_pos >= FAST_OUT_MARGIN && self.decode_fast()? {
                    return Ok(Step::BlockEnd);
                }
            }
            match self.decode_one()? {
                Step::Continue => {}
                step => return Ok(step),
            }
        }
    }

    /// 빠른 경로. 입력이 `FAST_IN_MARGIN`바이트 이상, 출력 자리가 `FAST_OUT_MARGIN`바이트 이상 남은 동안만 돈다.
    /// 블록 끝 기호를 만났으면 `true`, 여유가 모자라 느린 경로에 넘겨야 하면 `false`를 돌려준다.
    ///
    /// 한 바퀴에 쓰는 비트 수: 채운 뒤 56비트 이상에서 리터럴 2개(각 10비트 이하)와 세 번째 기호
    /// (코드 15비트 + 덧붙은 5비트 이하)까지 40비트 이하, 다시 채운 뒤 거리(코드 15비트 + 덧붙은 13비트) 28비트 이하.
    fn decode_fast(&mut self) -> Result<bool, CodecError> {
        let input = self.input;
        let lit = &self.lit;
        let dist = &self.dist;
        let lit_sub = self.lit_sub.as_slice();
        let dist_sub = self.dist_sub.as_slice();
        let out = self.out.as_mut_slice();
        let (Some(in_last), Some(out_last)) = (
            input.len().checked_sub(FAST_IN_MARGIN),
            out.len().checked_sub(FAST_OUT_MARGIN),
        ) else {
            return Ok(false);
        };
        let mut pos = self.pos;
        let mut bitbuf = self.bitbuf;
        let mut bitcnt = self.bitcnt;
        let mut out_pos = self.out_pos;
        let mut block_end = false;

        while pos <= in_last && out_pos <= out_last {
            // 8바이트를 한 번에 읽어 56비트 이상으로 채운다.
            bitbuf |= load_u64_le(input, pos) << bitcnt;
            pos += ((63 - bitcnt) >> 3) as usize;
            bitcnt |= 56;

            let mut entry = lit[(bitbuf as usize) & (LIT_SIZE - 1)];
            if entry & E_LITERAL != 0 {
                bitbuf >>= entry & 63;
                bitcnt -= entry & 0xFF;
                out[out_pos] = (entry >> 16) as u8;
                out_pos += 1;
                entry = lit[(bitbuf as usize) & (LIT_SIZE - 1)];
                if entry & E_LITERAL != 0 {
                    bitbuf >>= entry & 63;
                    bitcnt -= entry & 0xFF;
                    out[out_pos] = (entry >> 16) as u8;
                    out_pos += 1;
                    entry = lit[(bitbuf as usize) & (LIT_SIZE - 1)];
                }
            }
            if entry & (E_LITERAL | E_EXCEPT) != 0 {
                if entry & E_SUBTABLE != 0 {
                    bitbuf >>= entry & 63;
                    bitcnt -= entry & 0xFF;
                    let index = (entry >> 16) as usize
                        + ((bitbuf as usize) & ((1usize << ((entry >> 8) & 0xF)) - 1));
                    entry = lit_sub.get(index).copied().unwrap_or(invalid_entry(1));
                }
                if entry & E_LITERAL != 0 {
                    bitbuf >>= entry & 63;
                    bitcnt -= entry & 0xFF;
                    out[out_pos] = (entry >> 16) as u8;
                    out_pos += 1;
                    continue;
                }
                if entry & E_EXCEPT != 0 {
                    if entry & E_EOB != 0 {
                        bitbuf >>= entry & 63;
                        bitcnt -= entry & 0xFF;
                        block_end = true;
                        break;
                    }
                    return Err(bad_litlen_code());
                }
            }

            // 길이: 기준값 + 덧붙은 비트.
            let total = entry & 0xFF;
            let code_bits = (entry >> 8) & 0xF;
            let length = (entry >> 16) as usize
                + (((bitbuf >> code_bits) as usize) & ((1usize << (total - code_bits)) - 1));
            bitbuf >>= total & 63;
            bitcnt -= total;

            // 거리.
            bitbuf |= load_u64_le(input, pos) << bitcnt;
            pos += ((63 - bitcnt) >> 3) as usize;
            bitcnt |= 56;
            let mut entry = dist[(bitbuf as usize) & (DIST_SIZE - 1)];
            if entry & E_EXCEPT != 0 {
                if entry & E_SUBTABLE != 0 {
                    bitbuf >>= entry & 63;
                    bitcnt -= entry & 0xFF;
                    let index = (entry >> 16) as usize
                        + ((bitbuf as usize) & ((1usize << ((entry >> 8) & 0xF)) - 1));
                    entry = dist_sub.get(index).copied().unwrap_or(invalid_entry(1));
                }
                if entry & E_EXCEPT != 0 {
                    return Err(bad_distance_code());
                }
            }
            let total = entry & 0xFF;
            let code_bits = (entry >> 8) & 0xF;
            let distance = (entry >> 16) as usize
                + (((bitbuf >> code_bits) as usize) & ((1usize << (total - code_bits)) - 1));
            bitbuf >>= total & 63;
            bitcnt -= total;
            if distance > out_pos {
                return Err(distance_too_far());
            }

            // 복사. 출력 여유가 넉넉하므로 짧은 복사는 16바이트 뭉텅이로 넘치게 쓴다(넘친 자리는 곧 덮어쓴다).
            let src = out_pos - distance;
            if distance >= length {
                if length <= 16 {
                    out.copy_within(src..src + 16, out_pos);
                } else if length <= 32 {
                    out.copy_within(src..src + 16, out_pos);
                    out.copy_within(src + 16..src + 32, out_pos + 16);
                } else {
                    out.copy_within(src..src + length, out_pos);
                }
            } else {
                copy_match(out, out_pos, distance, length);
            }
            out_pos += length;
        }

        self.pos = pos;
        self.bitbuf = bitbuf;
        self.bitcnt = bitcnt;
        self.out_pos = out_pos;
        Ok(block_end)
    }

    /// 느린 경로: 기호 하나(리터럴, 블록 끝, 또는 길이+거리)를 모든 검사와 함께 푼다.
    ///
    /// 비트가 모자란 채로 표를 보면 모자란 자리는 0으로 읽힌다. 찾은 항목이 요구하는 비트 수가 가진 비트 수
    /// 이하일 때만 그 항목이 진짜이고, 아니면 입력이 모자란 것이다(zlib과 같은 판단).
    fn decode_one(&mut self) -> Result<Step, CodecError> {
        self.refill();
        let mut entry = self.lit[(self.bitbuf as usize) & (LIT_SIZE - 1)];
        if entry & E_SUBTABLE != 0 {
            let primary_bits = entry & 0xFF;
            if self.bitcnt < primary_bits {
                return Err(CodecError::Truncated);
            }
            self.drop_bits(primary_bits);
            let index = (entry >> 16) as usize
                + ((self.bitbuf as usize) & ((1usize << ((entry >> 8) & 0xF)) - 1));
            entry = self.lit_sub.get(index).copied().unwrap_or(invalid_entry(1));
        }
        let total = entry & 0xFF;
        if total > self.bitcnt {
            return Err(CodecError::Truncated);
        }
        if entry & E_LITERAL != 0 {
            if self.out_pos >= self.max_output {
                return Ok(Step::Limit);
            }
            if self.out_pos >= self.out.len() {
                grow_zeroed(&mut self.out, self.out_pos + 1, self.max_output)?;
            }
            let Some(slot) = self.out.get_mut(self.out_pos) else {
                return Err(corrupt("출력 버퍼 크기가 맞지 않습니다(내부 오류)"));
            };
            *slot = (entry >> 16) as u8;
            self.out_pos += 1;
            self.drop_bits(total);
            return Ok(Step::Continue);
        }
        if entry & E_EXCEPT != 0 {
            if entry & E_EOB != 0 {
                self.drop_bits(total);
                return Ok(Step::BlockEnd);
            }
            return Err(bad_litlen_code());
        }

        // 길이 기호. 출력이 이미 상한이면 더 풀 수 없다.
        if self.out_pos >= self.max_output {
            return Ok(Step::Limit);
        }
        let code_bits = (entry >> 8) & 0xF;
        let length = (entry >> 16) as usize
            + (((self.bitbuf >> code_bits) as usize) & ((1usize << (total - code_bits)) - 1));
        self.drop_bits(total);

        self.refill();
        let mut entry = self.dist[(self.bitbuf as usize) & (DIST_SIZE - 1)];
        if entry & E_SUBTABLE != 0 {
            let primary_bits = entry & 0xFF;
            if self.bitcnt < primary_bits {
                return Err(CodecError::Truncated);
            }
            self.drop_bits(primary_bits);
            let index = (entry >> 16) as usize
                + ((self.bitbuf as usize) & ((1usize << ((entry >> 8) & 0xF)) - 1));
            entry = self
                .dist_sub
                .get(index)
                .copied()
                .unwrap_or(invalid_entry(1));
        }
        let total = entry & 0xFF;
        if total > self.bitcnt {
            return Err(CodecError::Truncated);
        }
        if entry & E_EXCEPT != 0 {
            return Err(bad_distance_code());
        }
        let code_bits = (entry >> 8) & 0xF;
        let distance = (entry >> 16) as usize
            + (((self.bitbuf >> code_bits) as usize) & ((1usize << (total - code_bits)) - 1));
        self.drop_bits(total);
        if distance > self.out_pos {
            return Err(distance_too_far());
        }

        let n = length.min(self.max_output - self.out_pos);
        if self.out.len() - self.out_pos < n {
            grow_zeroed(&mut self.out, self.out_pos + n, self.max_output)?;
        }
        if self.out.len() - self.out_pos < n {
            return Err(corrupt("출력 버퍼 크기가 맞지 않습니다(내부 오류)"));
        }
        copy_match(&mut self.out, self.out_pos, distance, n);
        self.out_pos += n;
        if n < length {
            return Ok(Step::Limit);
        }
        Ok(Step::Continue)
    }
}

fn bad_litlen_code() -> CodecError {
    corrupt("정의되지 않았거나 쓰이지 않는 리터럴·길이 코드가 나왔습니다")
}

fn bad_distance_code() -> CodecError {
    corrupt("정의되지 않았거나 쓰이지 않는 거리 코드가 나왔습니다")
}

fn distance_too_far() -> CodecError {
    corrupt("복사 거리가 출력의 시작보다 앞을 가리킵니다")
}

#[cfg(test)]
mod tests {
    //! 안쪽 부품(표 만들기, 겹치는 복사)의 검증. 스트림을 통째로 푸는 검증은 `tests/` 아래에 있다.
    use super::*;

    /// RFC 1951의 방법 그대로 기호별 (코드, 길이)를 구한다.
    fn canonical(lens: &[u8]) -> Vec<(u32, u32)> {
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
                let code = next[usize::from(len)];
                next[usize::from(len)] += 1;
                (code, u32::from(len))
            })
            .collect()
    }

    /// 표를 만들고, 모든 기호의 코드가 (뒤에 어떤 비트가 오든) 제 항목으로 풀리는지 확인한다.
    fn check_table(kind: TableKind, lens: &[u8], primary_bits: u32) {
        let mut primary = vec![0u32; 1 << primary_bits];
        let mut sub = Vec::new();
        build_table(kind, lens, &mut primary, primary_bits, &mut sub)
            .expect("올바른 코드 길이 집합");
        for (symbol, &(code, len)) in canonical(lens).iter().enumerate() {
            if len == 0 {
                continue;
            }
            let reversed = (code as u16).reverse_bits() >> (16 - len);
            for padding in [0u32, 0x7FFF, 0x2AAA, 0x5555] {
                // 코드 뒤에 다른 비트가 이어진 15비트.
                let stream = (u32::from(reversed) | (padding << len)) & 0x7FFF;
                let mut entry = primary[(stream as usize) & ((1 << primary_bits) - 1)];
                let mut used = 0;
                if entry & E_SUBTABLE != 0 {
                    assert_eq!(entry & 0xFF, primary_bits);
                    used = primary_bits;
                    let index = (entry >> 16) as usize
                        + (((stream >> primary_bits) as usize) & ((1 << ((entry >> 8) & 0xF)) - 1));
                    entry = sub[index];
                    assert_eq!(entry & E_SUBTABLE, 0, "보조 표는 한 단계뿐이다");
                }
                assert_eq!(entry, make_entry(kind, symbol, len - used), "기호 {symbol}");
                assert_eq!(used + ((entry >> 8) & 0xF), len, "기호 {symbol}: 코드 길이");
            }
        }
    }

    #[test]
    fn fixed_tables_decode_every_symbol() {
        let mut lens = [8u8; 288];
        lens[144..256].fill(9);
        lens[256..280].fill(7);
        check_table(TableKind::LitLen, &lens, LIT_BITS);
        check_table(TableKind::Dist, &[5u8; 32], DIST_BITS);
    }

    #[test]
    fn tables_with_codes_of_every_length() {
        // 길이 1, 2, ..., 14, 15, 15: 빈 코드 없이 15비트까지 가는 가장 치우친 코드.
        let mut skewed: Vec<u8> = (1..=15).collect();
        skewed.push(15);
        check_table(TableKind::Dist, &skewed, DIST_BITS);
        check_table(TableKind::Precode, &[1, 2, 3, 4, 5, 6, 7, 7], PRE_BITS);
        // 리터럴·길이 표: 같은 치우친 길이들을 리터럴, 블록 끝, 길이 기호에 흩어 준다.
        let symbols = [
            0usize, 65, 255, 256, 257, 264, 265, 284, 285, 100, 101, 102, 103, 104, 105, 200,
        ];
        let mut lens = vec![0u8; 286];
        for (&symbol, &len) in symbols.iter().zip(skewed.iter()) {
            lens[symbol] = len;
        }
        check_table(TableKind::LitLen, &lens, LIT_BITS);
        // 모든 리터럴이 8비트인 평평한 코드.
        check_table(TableKind::LitLen, &[8u8; 256], LIT_BITS);
        // 1차 표(10비트)보다 긴 코드가 여러 보조 표에 나뉘어 들어가는 코드.
        // 합: 1/2 + 32/2048 + 64/4096 + 64/256 + 1/8 + 1/16 + 1/32 = 1
        let mut mixed = vec![1u8];
        mixed.extend(std::iter::repeat_n(11u8, 32));
        mixed.extend(std::iter::repeat_n(12u8, 64));
        mixed.extend(std::iter::repeat_n(8u8, 64));
        mixed.extend([3, 4, 5]);
        check_table(TableKind::LitLen, &mixed, LIT_BITS);
    }

    #[test]
    fn code_length_sets_are_judged_like_zlib() {
        let build = |kind: TableKind, lens: &[u8]| {
            let bits = match kind {
                TableKind::Precode => PRE_BITS,
                TableKind::LitLen => LIT_BITS,
                TableKind::Dist => DIST_BITS,
            };
            let mut primary = vec![0u32; 1 << bits];
            let mut sub = Vec::new();
            build_table(kind, lens, &mut primary, bits, &mut sub).map(|()| primary)
        };
        // 넘치는 집합.
        for kind in [TableKind::Precode, TableKind::LitLen, TableKind::Dist] {
            assert!(build(kind, &[1, 1, 1]).is_err());
            assert!(build(kind, &[1, 2, 2, 2]).is_err());
            assert!(build(kind, &[2, 2, 2, 2, 7]).is_err());
        }
        // 모자란 집합.
        for kind in [TableKind::Precode, TableKind::LitLen, TableKind::Dist] {
            assert!(build(kind, &[2]).is_err());
            assert!(build(kind, &[1, 2]).is_err());
            assert!(build(kind, &[2, 2, 2]).is_err());
            assert!(build(kind, &[0, 0, 3, 0]).is_err());
        }
        // 길이 1짜리 코드 하나: 리터럴·길이/거리 표에서는 받고, 코드 길이 코드에서는 받지 않는다.
        assert!(build(TableKind::Precode, &[0, 1, 0]).is_err());
        for kind in [TableKind::LitLen, TableKind::Dist] {
            let table = build(kind, &[0, 1, 0]).unwrap();
            // 코드 "0"은 기호 1, 코드 "1"은 정의되지 않은 코드(1비트).
            assert_eq!(table[0], make_entry(kind, 1, 1));
            assert_eq!(table[1], invalid_entry(1));
            assert!(table.iter().step_by(2).all(|&e| e == table[0]));
            assert!(
                table
                    .iter()
                    .skip(1)
                    .step_by(2)
                    .all(|&e| e == invalid_entry(1))
            );
        }
        // 코드가 하나도 없는 집합: 표는 만들어지고 모든 칸이 "1비트를 보고 판단"이다.
        assert!(
            build(TableKind::Dist, &[0, 0])
                .unwrap()
                .iter()
                .all(|&e| e == invalid_entry(1))
        );
        assert!(
            build(TableKind::LitLen, &[])
                .unwrap()
                .iter()
                .all(|&e| e == invalid_entry(1))
        );
        let precode = build(TableKind::Precode, &[0; 19]).unwrap();
        assert!(
            precode
                .iter()
                .all(|&e| e == make_entry(TableKind::Precode, 0, 1))
        );
        // 완전한 집합.
        for kind in [TableKind::Precode, TableKind::LitLen, TableKind::Dist] {
            assert!(build(kind, &[1, 1]).is_ok());
            assert!(build(kind, &[1, 2, 3, 3]).is_ok());
        }
    }

    #[test]
    fn unused_symbols_get_invalid_entries() {
        assert_eq!(make_entry(TableKind::LitLen, 285, 8) >> 16, 258);
        assert_eq!(make_entry(TableKind::LitLen, 286, 8), invalid_entry(8));
        assert_eq!(make_entry(TableKind::LitLen, 287, 8), invalid_entry(8));
        assert_eq!(make_entry(TableKind::Dist, 29, 5) >> 16, 24577);
        assert_eq!(make_entry(TableKind::Dist, 30, 5), invalid_entry(5));
        assert_eq!(make_entry(TableKind::Dist, 31, 5), invalid_entry(5));
        // 길이·거리 항목: 버릴 비트 수 = 코드 비트 수 + 덧붙은 비트 수.
        let entry = make_entry(TableKind::LitLen, 284, 7);
        assert_eq!(
            (entry >> 16, (entry >> 8) & 0xF, entry & 0xFF),
            (227, 7, 12)
        );
        let entry = make_entry(TableKind::Dist, 29, 5);
        assert_eq!(((entry >> 8) & 0xF, entry & 0xFF), (5, 18));
    }

    #[test]
    fn copy_match_handles_every_overlap() {
        for distance in 1..=40usize {
            for len in 0..=300usize {
                let mut out: Vec<u8> = (0..distance).map(|i| (i * 13 + 5) as u8).collect();
                let pos = out.len();
                out.resize(pos + len + 3, 0xEE);
                let mut expected = out.clone();
                for i in 0..len {
                    expected[pos + i] = expected[pos + i - distance];
                }
                copy_match(&mut out, pos, distance, len);
                assert_eq!(out, expected, "거리 {distance}, 길이 {len}");
            }
        }
    }

    #[test]
    fn bit_buffer_refill_and_position() {
        let input: Vec<u8> = (1..=40u8).collect();
        let mut inflater = Inflater::new(&input, 100).unwrap();
        inflater.need(3).unwrap();
        assert_eq!(inflater.take(3), 1);
        assert_eq!(inflater.byte_position(), 1);
        assert_eq!(inflater.take(5), 0);
        assert_eq!(inflater.byte_position(), 1);
        inflater.need(16).unwrap();
        assert_eq!(inflater.take(16), 0x0302);
        assert_eq!(inflater.byte_position(), 3);
        // 32비트까지 한 번에.
        inflater.need(32).unwrap();
        assert_eq!(inflater.take(32), 0x0706_0504);
        // 입력 끝: 남은 비트보다 많이 달라고 하면 모자람.
        let mut short = Inflater::new(&[0xFF], 100).unwrap();
        assert_eq!(short.need(8), Ok(()));
        assert_eq!(short.need(9), Err(CodecError::Truncated));
        assert_eq!(short.take(8), 0xFF);
        assert_eq!(short.need(1), Err(CodecError::Truncated));
    }
}
