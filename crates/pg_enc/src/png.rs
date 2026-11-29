//! PNG 쓰기.
//!
//! 쓸 수 있는 형식
//! - 8비트 회색, 회색+알파, RGB, RGBA
//! - 16비트 회색
//! - 색인(팔레트 최대 256색, 투명도 `tRNS`). 팔레트 색 수에 따라 1/2/4/8비트 깊이를 고른다.
//!   경계 마스크처럼 색이 몇 개뿐인 큰 영상이 아주 작아진다.
//!
//! 넣는 청크는 `IHDR`, (`PLTE`, `tRNS`), `IDAT`, `IEND`뿐이다. 파일 이름이나 만든 시각, 화소 크기가 새지 않도록
//! `tEXt`·`tIME`·`pHYs` 같은 부가 청크는 쓰지 않는다. 인터레이스도 쓰지 않는다.
//!
//! 화소 자료는 위에서 아래로, 왼쪽에서 오른쪽으로 놓인 것으로 본다(행 우선).

use crate::EncError;
use crate::deflate::{Level, zlib_compress};
use pg_codec::checksum::{crc32, crc32_update};

/// 행 필터 고르는 방법.
///
/// 색인 영상([`encode_indexed`])은 이 값과 상관없이 늘 필터 없이 쓴다.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum PngFilter {
    /// 모든 행을 필터 없이(종류 0) 쓴다.
    None,
    /// 모든 행을 Sub(왼쪽 화소와의 차)로 쓴다.
    Sub,
    /// 모든 행을 Up(위 화소와의 차)으로 쓴다.
    Up,
    /// 모든 행을 Average(왼쪽과 위의 평균과의 차)로 쓴다.
    Average,
    /// 모든 행을 Paeth로 쓴다.
    Paeth,
    /// 행마다 다섯 필터를 모두 해 보고, 결과 바이트를 부호 있는 값으로 본 절댓값 합이 가장 작은 것을 고른다.
    /// 합이 같으면 번호가 작은 필터를 고른다. 사진류 영상에 알맞다.
    #[default]
    Adaptive,
}

/// PNG를 쓸 때의 선택 사항.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub struct PngOptions {
    /// 압축 수준. 기본은 [`Level::Default`]. 화면에 바로 보낼 영상은 [`Level::Fast`]가 알맞다.
    pub level: Level,
    /// 행 필터 고르는 방법. 기본은 [`PngFilter::Adaptive`].
    pub filter: PngFilter,
}

/// PNG가 허용하는 가로·세로의 최댓값(2^31 - 1).
const MAX_DIMENSION: u32 = 0x7FFF_FFFF;
/// IDAT 청크 하나에 담는 최대 바이트 수. 압축된 자료가 이보다 길면 여러 IDAT로 나눈다.
const IDAT_CHUNK: usize = 64 * 1024;
const SIGNATURE: [u8; 8] = [0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A];

/// 8비트 회색 영상을 PNG로 쓴다.
///
/// - `data`: 화소마다 1바이트, 길이는 `w * h`.
/// - 오류: 가로나 세로가 0이거나 2^31-1을 넘으면 [`EncError::BadSize`], 길이가 맞지 않으면 [`EncError::BadLength`].
pub fn encode_gray8(w: u32, h: u32, data: &[u8], opt: &PngOptions) -> Result<Vec<u8>, EncError> {
    encode_bytes(w, h, data, 1, 0, opt)
}

/// 8비트 회색+알파 영상을 PNG로 쓴다.
///
/// - `data`: 화소마다 (회색, 알파) 2바이트, 길이는 `w * h * 2`. 알파는 미리 곱하지 않은 값이다.
/// - 오류는 [`encode_gray8`]과 같다.
pub fn encode_gray_alpha8(
    w: u32,
    h: u32,
    data: &[u8],
    opt: &PngOptions,
) -> Result<Vec<u8>, EncError> {
    encode_bytes(w, h, data, 2, 4, opt)
}

/// 8비트 RGB 영상을 PNG로 쓴다.
///
/// - `data`: 화소마다 (R, G, B) 3바이트, 길이는 `w * h * 3`.
/// - 오류는 [`encode_gray8`]과 같다.
pub fn encode_rgb8(w: u32, h: u32, data: &[u8], opt: &PngOptions) -> Result<Vec<u8>, EncError> {
    encode_bytes(w, h, data, 3, 2, opt)
}

/// 8비트 RGBA 영상을 PNG로 쓴다.
///
/// - `data`: 화소마다 (R, G, B, A) 4바이트, 길이는 `w * h * 4`. 알파는 미리 곱하지 않은 값이다.
/// - 오류는 [`encode_gray8`]과 같다.
pub fn encode_rgba8(w: u32, h: u32, data: &[u8], opt: &PngOptions) -> Result<Vec<u8>, EncError> {
    encode_bytes(w, h, data, 4, 6, opt)
}

/// 16비트 회색 영상을 PNG로 쓴다.
///
/// - `data`: 화소마다 `u16` 하나, 길이는 `w * h`. 파일에는 PNG 규격대로 큰 자리부터(big-endian) 적는다.
/// - 오류는 [`encode_gray8`]과 같다.
pub fn encode_gray16(w: u32, h: u32, data: &[u16], opt: &PngOptions) -> Result<Vec<u8>, EncError> {
    let shape = Shape::new(w, h, 1, 16, data.len())?;
    let width = shape.width;
    let filtered = filter_rows(&shape, 2, opt.filter, |y, row| {
        let src = &data[y * width..(y + 1) * width];
        for (dst, &v) in row.as_chunks_mut::<2>().0.iter_mut().zip(src) {
            *dst = v.to_be_bytes();
        }
    });
    Ok(assemble(w, h, 16, 0, None, &filtered, opt.level))
}

/// 색인(팔레트) 영상을 PNG로 쓴다. 행 필터는 쓰지 않는다.
///
/// - `indices`: 화소마다 팔레트 번호 1바이트, 길이는 `w * h`. 모든 값이 `palette.len()`보다 작아야 한다.
/// - `palette`: 색 1~256개, 색마다 (R, G, B).
/// - `alpha`: 팔레트 앞쪽 색들의 불투명도(0 = 완전 투명, 255 = 불투명). 길이는 0 이상 `palette.len()` 이하이며,
///   적지 않은 뒤쪽 색은 불투명이다. 끝에 붙은 255는 파일에 적지 않고, 모두 불투명이면 `tRNS` 청크를 넣지 않는다.
/// - 비트 깊이: 팔레트가 2색 이하면 1비트, 4색 이하면 2비트, 16색 이하면 4비트, 그보다 많으면 8비트.
/// - 오류: 크기·길이 오류는 [`encode_gray8`]과 같고, 팔레트가 비었거나 256색을 넘거나 `alpha`가 팔레트보다 길거나
///   팔레트에 없는 번호가 있으면 [`EncError::BadParam`].
pub fn encode_indexed(
    w: u32,
    h: u32,
    indices: &[u8],
    palette: &[[u8; 3]],
    alpha: &[u8],
    opt: &PngOptions,
) -> Result<Vec<u8>, EncError> {
    if palette.is_empty() || palette.len() > 256 {
        return Err(EncError::BadParam(format!(
            "팔레트는 1~256색이어야 합니다(받은 색 수: {}).",
            palette.len()
        )));
    }
    if alpha.len() > palette.len() {
        return Err(EncError::BadParam(format!(
            "투명도 값이 팔레트 색보다 많습니다(투명도 {}개, 팔레트 {}색).",
            alpha.len(),
            palette.len()
        )));
    }
    let depth: u8 = match palette.len() {
        0..=2 => 1,
        3..=4 => 2,
        5..=16 => 4,
        _ => 8,
    };
    let shape = Shape::new(w, h, 1, u64::from(depth), indices.len())?;
    let largest = indices.iter().copied().max().unwrap_or(0);
    if usize::from(largest) >= palette.len() {
        return Err(EncError::BadParam(format!(
            "팔레트에 없는 색 번호가 있습니다(번호 {largest}, 팔레트 {}색).",
            palette.len()
        )));
    }

    let width = shape.width;
    let bits = usize::from(depth);
    let per_byte = 8 / bits;
    let filtered = filter_rows(&shape, 1, PngFilter::None, |y, row| {
        let src = &indices[y * width..(y + 1) * width];
        if bits == 8 {
            row.copy_from_slice(src);
        } else {
            // 왼쪽 화소가 바이트의 높은 자리에 온다.
            for (dst, group) in row.iter_mut().zip(src.chunks(per_byte)) {
                let mut packed = 0u8;
                for (k, &v) in group.iter().enumerate() {
                    packed |= v << (8 - bits * (k + 1));
                }
                *dst = packed;
            }
        }
    });

    let mut plte = Vec::with_capacity(palette.len() * 3);
    for rgb in palette {
        plte.extend_from_slice(rgb);
    }
    let visible = alpha.iter().rposition(|&a| a != 255).map_or(0, |i| i + 1);
    let extra = Palette {
        plte: &plte,
        trns: &alpha[..visible],
    };
    Ok(assemble(w, h, depth, 3, Some(&extra), &filtered, opt.level))
}

/// 채널마다 8비트인 영상(회색, 회색+알파, RGB, RGBA)의 공통 처리.
fn encode_bytes(
    w: u32,
    h: u32,
    data: &[u8],
    channels: usize,
    color_type: u8,
    opt: &PngOptions,
) -> Result<Vec<u8>, EncError> {
    let shape = Shape::new(w, h, channels as u64, 8, data.len())?;
    let row_bytes = shape.row_bytes;
    let filtered = filter_rows(&shape, channels, opt.filter, |y, row| {
        row.copy_from_slice(&data[y * row_bytes..(y + 1) * row_bytes]);
    });
    Ok(assemble(w, h, 8, color_type, None, &filtered, opt.level))
}

/// 검사를 마친 영상 크기.
struct Shape {
    width: usize,
    height: usize,
    /// 필터 종류 바이트를 뺀 한 행의 바이트 수.
    row_bytes: usize,
}

impl Shape {
    /// 크기와 자료 길이를 검사한다.
    ///
    /// `channels`는 화소당 요소 수, `bits`는 요소당 비트 수, `actual`은 받은 요소 수다.
    fn new(w: u32, h: u32, channels: u64, bits: u64, actual: usize) -> Result<Shape, EncError> {
        if w == 0 || h == 0 {
            return Err(EncError::BadSize(format!(
                "영상의 가로와 세로는 1 이상이어야 합니다(받은 크기: {w}x{h})."
            )));
        }
        if w > MAX_DIMENSION || h > MAX_DIMENSION {
            return Err(EncError::BadSize(format!(
                "PNG는 가로·세로가 2147483647 화소를 넘을 수 없습니다(받은 크기: {w}x{h})."
            )));
        }
        let too_big = || {
            EncError::BadSize(format!(
                "영상이 너무 커서 PNG로 쓸 수 없습니다(받은 크기: {w}x{h})."
            ))
        };
        let per_row = u64::from(w).checked_mul(channels).ok_or_else(too_big)?;
        let expected = per_row.checked_mul(u64::from(h)).ok_or_else(too_big)?;
        if expected != actual as u64 {
            return Err(EncError::BadLength {
                expected,
                actual: actual as u64,
            });
        }
        let row_bits = per_row.checked_mul(bits).ok_or_else(too_big)?;
        let row_bytes = usize::try_from(row_bits.div_ceil(8)).map_err(|_| too_big())?;
        let width = usize::try_from(w).map_err(|_| too_big())?;
        let height = usize::try_from(h).map_err(|_| too_big())?;
        // 필터를 거친 자료 전체((행 바이트 + 1) × 세로)가 주소 범위 안에 들어와야 한다.
        row_bytes
            .checked_add(1)
            .and_then(|stride| stride.checked_mul(height))
            .ok_or_else(too_big)?;
        Ok(Shape {
            width,
            height,
            row_bytes,
        })
    }
}

/// 색인 영상에 붙는 팔레트 청크 내용.
struct Palette<'a> {
    plte: &'a [u8],
    trns: &'a [u8],
}

/// 행마다 필터를 적용해 "필터 종류 1바이트 + 행 바이트"를 이어 붙인 자료를 만든다.
///
/// - `bpp`: 필터가 "왼쪽 화소"로 볼 거리(화소당 바이트 수, 1 이상).
/// - `fill(y, row)`: `y`번째 행의 필터 전 바이트를 `row`에 채운다.
fn filter_rows(
    shape: &Shape,
    bpp: usize,
    filter: PngFilter,
    mut fill: impl FnMut(usize, &mut [u8]),
) -> Vec<u8> {
    let n = shape.row_bytes;
    let stride = n + 1;
    let mut out = vec![0u8; stride * shape.height];
    let mut cur = vec![0u8; n];
    let mut prev = vec![0u8; n];
    // Adaptive에서 필터 결과를 견줘 볼 임시 행 넷(Sub, Up, Average, Paeth).
    let mut trial = if filter == PngFilter::Adaptive {
        vec![0u8; n * 4]
    } else {
        Vec::new()
    };

    for (y, line) in out.chunks_exact_mut(stride).enumerate() {
        fill(y, &mut cur);
        let Some((kind, body)) = line.split_first_mut() else {
            continue;
        };
        match filter {
            PngFilter::None => {
                *kind = 0;
                body.copy_from_slice(&cur);
            }
            PngFilter::Sub => {
                *kind = 1;
                filter_sub(&cur, bpp, body);
            }
            PngFilter::Up => {
                *kind = 2;
                filter_up(&cur, &prev, body);
            }
            PngFilter::Average => {
                *kind = 3;
                filter_average(&cur, &prev, bpp, body);
            }
            PngFilter::Paeth => {
                *kind = 4;
                filter_paeth(&cur, &prev, bpp, body);
            }
            PngFilter::Adaptive => {
                let (sub, rest) = trial.split_at_mut(n);
                let (up, rest) = rest.split_at_mut(n);
                let (average, paeth) = rest.split_at_mut(n);
                filter_sub(&cur, bpp, sub);
                filter_up(&cur, &prev, up);
                filter_average(&cur, &prev, bpp, average);
                filter_paeth(&cur, &prev, bpp, paeth);
                let candidates: [&[u8]; 5] = [&cur, sub, up, average, paeth];
                let mut best = 0usize;
                let mut best_sum = u64::MAX;
                for (i, row) in candidates.iter().enumerate() {
                    let sum = abs_sum(row);
                    if sum < best_sum {
                        best_sum = sum;
                        best = i;
                    }
                }
                *kind = best as u8;
                body.copy_from_slice(candidates[best]);
            }
        }
        std::mem::swap(&mut cur, &mut prev);
    }
    out
}

/// 바이트를 부호 있는 값(-128~127)으로 본 절댓값의 합.
fn abs_sum(row: &[u8]) -> u64 {
    row.chunks(1 << 16)
        .map(|part| {
            let sum: u32 = part
                .iter()
                .map(|&b| u32::from((b as i8).unsigned_abs()))
                .sum();
            u64::from(sum)
        })
        .sum()
}

fn filter_sub(cur: &[u8], bpp: usize, out: &mut [u8]) {
    let head = bpp.min(cur.len());
    out[..head].copy_from_slice(&cur[..head]);
    let left = &cur[..cur.len() - head];
    for ((o, &c), &a) in out[head..].iter_mut().zip(&cur[head..]).zip(left) {
        *o = c.wrapping_sub(a);
    }
}

fn filter_up(cur: &[u8], prev: &[u8], out: &mut [u8]) {
    for ((o, &c), &b) in out.iter_mut().zip(cur).zip(prev) {
        *o = c.wrapping_sub(b);
    }
}

fn filter_average(cur: &[u8], prev: &[u8], bpp: usize, out: &mut [u8]) {
    let head = bpp.min(cur.len());
    for ((o, &c), &b) in out[..head].iter_mut().zip(&cur[..head]).zip(&prev[..head]) {
        *o = c.wrapping_sub(b >> 1);
    }
    let left = &cur[..cur.len() - head];
    for (((o, &c), &b), &a) in out[head..]
        .iter_mut()
        .zip(&cur[head..])
        .zip(&prev[head..])
        .zip(left)
    {
        let mean = (u16::from(a) + u16::from(b)) >> 1;
        *o = c.wrapping_sub(mean as u8);
    }
}

fn filter_paeth(cur: &[u8], prev: &[u8], bpp: usize, out: &mut [u8]) {
    let head = bpp.min(cur.len());
    // 왼쪽과 왼쪽 위가 없으면(0으로 본다) 예측값은 위 화소다.
    for ((o, &c), &b) in out[..head].iter_mut().zip(&cur[..head]).zip(&prev[..head]) {
        *o = c.wrapping_sub(b);
    }
    let left = &cur[..cur.len() - head];
    let up_left = &prev[..prev.len() - head];
    for ((((o, &c), &b), &a), &ul) in out[head..]
        .iter_mut()
        .zip(&cur[head..])
        .zip(&prev[head..])
        .zip(left)
        .zip(up_left)
    {
        *o = c.wrapping_sub(paeth(a, b, ul));
    }
}

/// Paeth 예측값. `a`는 왼쪽, `b`는 위, `c`는 왼쪽 위 화소다.
#[inline(always)]
fn paeth(a: u8, b: u8, c: u8) -> u8 {
    let (ia, ib, ic) = (i16::from(a), i16::from(b), i16::from(c));
    let p = ia + ib - ic;
    let pa = (p - ia).abs();
    let pb = (p - ib).abs();
    let pc = (p - ic).abs();
    if pa <= pb && pa <= pc {
        a
    } else if pb <= pc {
        b
    } else {
        c
    }
}

/// 청크 하나(길이, 이름, 내용, CRC-32)를 덧붙인다. `data`는 2^31바이트 미만이어야 한다.
fn push_chunk(out: &mut Vec<u8>, kind: &[u8; 4], data: &[u8]) {
    out.extend_from_slice(&(data.len() as u32).to_be_bytes());
    out.extend_from_slice(kind);
    out.extend_from_slice(data);
    let crc = crc32_update(crc32(kind), data);
    out.extend_from_slice(&crc.to_be_bytes());
}

/// 필터를 거친 자료를 압축하고 청크들을 이어 PNG 파일을 만든다.
fn assemble(
    w: u32,
    h: u32,
    depth: u8,
    color_type: u8,
    palette: Option<&Palette<'_>>,
    filtered: &[u8],
    level: Level,
) -> Vec<u8> {
    let compressed = zlib_compress(filtered, level);
    let idat_count = compressed.len().div_ceil(IDAT_CHUNK).max(1);
    let mut out = Vec::with_capacity(compressed.len() + idat_count * 12 + 1024);
    out.extend_from_slice(&SIGNATURE);

    let mut ihdr = [0u8; 13];
    ihdr[..4].copy_from_slice(&w.to_be_bytes());
    ihdr[4..8].copy_from_slice(&h.to_be_bytes());
    ihdr[8] = depth;
    ihdr[9] = color_type;
    // 압축 방식 0(deflate), 필터 방식 0(행마다 다섯 필터), 인터레이스 0(없음)은 0으로 남긴다.
    push_chunk(&mut out, b"IHDR", &ihdr);

    if let Some(p) = palette {
        push_chunk(&mut out, b"PLTE", p.plte);
        if !p.trns.is_empty() {
            push_chunk(&mut out, b"tRNS", p.trns);
        }
    }
    for part in compressed.chunks(IDAT_CHUNK) {
        push_chunk(&mut out, b"IDAT", part);
    }
    push_chunk(&mut out, b"IEND", &[]);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn paeth_matches_the_specification() {
        // 규격의 정의를 그대로 옮긴 느린 구현과 모든 조합에서 같아야 한다.
        for a in (0..=255u8).step_by(5) {
            for b in (0..=255u8).step_by(3) {
                for c in (0..=255u8).step_by(7) {
                    let p = i32::from(a) + i32::from(b) - i32::from(c);
                    let pa = (p - i32::from(a)).abs();
                    let pb = (p - i32::from(b)).abs();
                    let pc = (p - i32::from(c)).abs();
                    let want = if pa <= pb && pa <= pc {
                        a
                    } else if pb <= pc {
                        b
                    } else {
                        c
                    };
                    assert_eq!(paeth(a, b, c), want);
                }
            }
        }
    }

    #[test]
    fn filters_on_a_known_row() {
        let prev = [10u8, 20, 30, 40];
        let cur = [12u8, 25, 20, 250];
        let mut out = [0u8; 4];
        filter_sub(&cur, 1, &mut out);
        assert_eq!(out, [12, 13, 251, 230]);
        filter_up(&cur, &prev, &mut out);
        assert_eq!(out, [2, 5, 246, 210]);
        filter_average(&cur, &prev, 1, &mut out);
        // 예측값: 10/2=5, (12+20)/2=16, (25+30)/2=27, (20+40)/2=30
        assert_eq!(out, [7, 9, 249, 220]);
        filter_paeth(&cur, &prev, 1, &mut out);
        // 예측값: 위 10, paeth(12,20,10)=20, paeth(25,30,20)=30, paeth(20,40,30)=30
        assert_eq!(out, [2, 5, 246, 220]);
        // 화소가 2바이트이면 왼쪽은 두 칸 앞이다.
        filter_sub(&cur, 2, &mut out);
        assert_eq!(out, [12, 25, 8, 225]);
    }

    #[test]
    fn filters_handle_rows_shorter_than_a_pixel() {
        let cur = [9u8];
        let prev = [4u8];
        let mut out = [0u8; 1];
        filter_sub(&cur, 4, &mut out);
        assert_eq!(out, [9]);
        filter_average(&cur, &prev, 4, &mut out);
        assert_eq!(out, [7]);
        filter_paeth(&cur, &prev, 4, &mut out);
        assert_eq!(out, [5]);
    }

    #[test]
    fn abs_sum_treats_bytes_as_signed() {
        assert_eq!(
            abs_sum(&[0, 1, 255, 128, 127, 129]),
            1 + 1 + 128 + 127 + 127
        );
        assert_eq!(abs_sum(&[]), 0);
    }

    #[test]
    fn shape_rejects_bad_sizes() {
        assert!(matches!(
            Shape::new(0, 5, 1, 8, 0),
            Err(EncError::BadSize(_))
        ));
        assert!(matches!(
            Shape::new(5, 0, 1, 8, 0),
            Err(EncError::BadSize(_))
        ));
        assert!(matches!(
            Shape::new(0x8000_0000, 1, 1, 8, 0x8000_0000),
            Err(EncError::BadSize(_))
        ));
        assert_eq!(
            Shape::new(3, 2, 4, 8, 23).err(),
            Some(EncError::BadLength {
                expected: 24,
                actual: 23
            })
        );
        // 화소 수 계산이 넘치는 크기도 오류로 끝난다.
        assert!(Shape::new(MAX_DIMENSION, MAX_DIMENSION, 4, 8, 16).is_err());
        let s = Shape::new(10, 3, 1, 1, 30).expect("1비트 10화소 3행");
        assert_eq!((s.width, s.height, s.row_bytes), (10, 3, 2));
        let s = Shape::new(5, 2, 1, 16, 10).expect("16비트 5화소 2행");
        assert_eq!(s.row_bytes, 10);
    }
}
