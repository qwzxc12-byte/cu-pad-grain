//! PNG 디코더(ISO/IEC 15948). 결과는 회색 한 채널([`GrayImage`])이다.
//!
//! 지원 범위
//! - 색 형식 0(회색), 2(RGB), 3(팔레트), 4(회색+알파), 6(RGB+알파)
//! - 비트 깊이 1·2·4·8·16(PNG 규격이 허용하는 조합만)
//! - 필터 0~4(없음·Sub·Up·Average·Paeth), Adam7 인터레이스
//! - 압축은 zlib(이 crate의 [`crate::inflate::zlib_decompress`])
//!
//! 회색으로 바꾸는 규칙
//! - 회색 1·2·4비트: 0~255로 늘린다(값 × 255, 85, 17). 8비트는 그대로, 16비트는 16비트 그대로 둔다.
//! - RGB(+알파): [`crate::decoded::luma_bt601`]. 8비트면 8비트, 16비트면 16비트 결과다.
//! - 팔레트: 항목의 RGB를 같은 식으로 회색으로. 팔레트 밖 번호는 0(검은색)으로 두고 알린다.
//! - 알파와 투명도(tRNS)는 쓰지 않는다(회색 값만 쓴다). gAMA·iCCP 같은 색 보정 조각도 쓰지 않는다.
//!
//! 안전
//! - 어떤 바이트열에도 panic하지 않는다. 필수 조각(IHDR·PLTE·IDAT·IEND)의 CRC가 틀리면 손상으로 본다.
//! - 머리의 크기는 [`ImageLimits`]로 거르고, 풀어야 할 화소 바이트가 압축 데이터 길이 × 1032(DEFLATE의
//!   최대 압축비) + 1024를 넘으면 화소를 풀기 전에 거절한다. 그래서 쓰는 메모리는 입력 길이에 비례한다.

use crate::CodecError;
use crate::checksum::crc32;
use crate::decoded::{
    ColorInfo, GrayImage, ImageError, ImageHeader, ImageLimits, SourceColor, luma_bt601, zeroed,
};
use crate::inflate::zlib_decompress;

/// PNG 서명(첫 8바이트).
pub const SIGNATURE: [u8; 8] = [0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A];

/// DEFLATE의 최대 압축비(이론상 약 1032:1).
const MAX_DEFLATE_RATIO: u64 = 1032;

/// Adam7 단계: (x0, y0, dx, dy).
const ADAM7: [(usize, usize, usize, usize); 7] = [
    (0, 0, 8, 8),
    (4, 0, 8, 8),
    (0, 4, 4, 8),
    (2, 0, 4, 4),
    (0, 2, 2, 4),
    (1, 0, 2, 2),
    (0, 1, 1, 2),
];

/// 바이트열이 PNG 서명으로 시작하는지.
pub fn is_png(bytes: &[u8]) -> bool {
    bytes.starts_with(&SIGNATURE)
}

/// IHDR 내용.
#[derive(Debug, Clone, Copy)]
struct Ihdr {
    width: u32,
    height: u32,
    depth: u8,
    color_type: u8,
    interlaced: bool,
}

impl Ihdr {
    fn channels(&self) -> usize {
        match self.color_type {
            2 => 3,
            4 => 2,
            6 => 4,
            _ => 1,
        }
    }

    fn color(&self) -> SourceColor {
        match self.color_type {
            2 => SourceColor::Rgb,
            3 => SourceColor::Palette,
            4 => SourceColor::GrayAlpha,
            6 => SourceColor::Rgba,
            _ => SourceColor::Gray,
        }
    }

    fn detail(&self) -> String {
        format!(
            "{}비트 {} · {}",
            self.depth,
            self.color().label(),
            if self.interlaced {
                "Adam7 인터레이스"
            } else {
                "인터레이스 없음"
            }
        )
    }

    /// 한 행의 화소 바이트 수(필터 바이트 제외).
    fn row_bytes(&self, w: usize) -> Option<usize> {
        let bits = w
            .checked_mul(self.channels())?
            .checked_mul(usize::from(self.depth))?;
        Some(bits.div_ceil(8))
    }

    /// 필터 바이트를 포함한 풀린 화소 바이트 수.
    fn raw_len(&self) -> Option<u64> {
        let (w, h) = (self.width as usize, self.height as usize);
        let mut total: u64 = 0;
        for (pw, ph) in passes(w, h, self.interlaced) {
            if pw == 0 || ph == 0 {
                continue;
            }
            let row = self.row_bytes(pw)? as u64 + 1;
            total = total.checked_add(row.checked_mul(ph as u64)?)?;
        }
        Some(total)
    }
}

/// 단계별 (폭, 높이). 인터레이스가 없으면 단계 하나다.
fn passes(w: usize, h: usize, interlaced: bool) -> Vec<(usize, usize)> {
    if !interlaced {
        return vec![(w, h)];
    }
    ADAM7
        .iter()
        .map(|&(x0, y0, dx, dy)| {
            let pw = if w > x0 { (w - x0).div_ceil(dx) } else { 0 };
            let ph = if h > y0 { (h - y0).div_ceil(dy) } else { 0 };
            (pw, ph)
        })
        .collect()
}

fn be32(b: &[u8]) -> u32 {
    u32::from_be_bytes([b[0], b[1], b[2], b[3]])
}

fn chunk_name(kind: &[u8]) -> String {
    kind.iter().map(|&c| char::from(c)).collect()
}

/// 조각을 차례로 읽은 결과.
struct Parsed {
    ihdr: Ihdr,
    palette: Option<Vec<[u8; 3]>>,
    idat: Vec<u8>,
    has_trns: bool,
    notes: Vec<String>,
}

fn parse_ihdr(data: &[u8]) -> Result<Ihdr, ImageError> {
    if data.len() != 13 {
        return Err(ImageError::Corrupt(format!(
            "PNG 머리 조각(IHDR)의 길이가 {}바이트입니다(13바이트여야 함).",
            data.len()
        )));
    }
    let width = be32(&data[0..4]);
    let height = be32(&data[4..8]);
    let depth = data[8];
    let color_type = data[9];
    let ok = match color_type {
        0 => matches!(depth, 1 | 2 | 4 | 8 | 16),
        3 => matches!(depth, 1 | 2 | 4 | 8),
        2 | 4 | 6 => matches!(depth, 8 | 16),
        _ => {
            return Err(ImageError::Corrupt(format!(
                "PNG 색 형식 {color_type}은 규격에 없습니다(0, 2, 3, 4, 6만 있음)."
            )));
        }
    };
    if !ok {
        return Err(ImageError::Corrupt(format!(
            "PNG 색 형식 {color_type}에는 비트 깊이 {depth}를 쓸 수 없습니다."
        )));
    }
    if data[10] != 0 {
        return Err(ImageError::Unsupported(format!(
            "PNG 압축 방식 {}은 지원하지 않습니다(0만 있음).",
            data[10]
        )));
    }
    if data[11] != 0 {
        return Err(ImageError::Unsupported(format!(
            "PNG 필터 방식 {}은 지원하지 않습니다(0만 있음).",
            data[11]
        )));
    }
    let interlaced = match data[12] {
        0 => false,
        1 => true,
        x => {
            return Err(ImageError::Corrupt(format!(
                "PNG 인터레이스 방식 {x}은 규격에 없습니다(0, 1만 있음)."
            )));
        }
    };
    if width > 0x7FFF_FFFF || height > 0x7FFF_FFFF {
        return Err(ImageError::Corrupt(format!(
            "PNG 머리에 적힌 크기({width}x{height})가 규격의 한도(2³¹−1)를 넘습니다."
        )));
    }
    Ok(Ihdr {
        width,
        height,
        depth,
        color_type,
        interlaced,
    })
}

/// 조각을 읽는다. `header_only`면 IHDR만 읽고 멈춘다.
fn parse(bytes: &[u8], header_only: bool) -> Result<Parsed, ImageError> {
    if !is_png(bytes) {
        return Err(ImageError::Corrupt(
            "PNG 서명(첫 8바이트)이 맞지 않습니다.".to_string(),
        ));
    }
    let mut pos = SIGNATURE.len();
    let mut ihdr: Option<Ihdr> = None;
    let mut palette: Option<Vec<[u8; 3]>> = None;
    let mut idat: Vec<u8> = Vec::new();
    let mut has_trns = false;
    let mut notes: Vec<String> = Vec::new();
    let mut seen_iend = false;
    let mut idat_done = false;
    loop {
        if pos == bytes.len() {
            break;
        }
        let Some(head) = bytes.get(pos..pos + 8) else {
            return Err(ImageError::Truncated(
                "PNG 파일이 조각 머리 중간에 끝났습니다(잘린 파일).".to_string(),
            ));
        };
        let len = be32(&head[0..4]);
        let kind = [head[4], head[5], head[6], head[7]];
        if !kind.iter().all(u8::is_ascii_alphabetic) {
            return Err(ImageError::Corrupt(format!(
                "PNG 조각 이름이 올바르지 않습니다({}번째 바이트).",
                pos + 4
            )));
        }
        let name = chunk_name(&kind);
        if len > 0x7FFF_FFFF {
            return Err(ImageError::Corrupt(format!(
                "PNG 조각 '{name}'의 길이({len})가 규격의 한도를 넘습니다."
            )));
        }
        let data_start = pos + 8;
        let Some(data_end) = data_start.checked_add(len as usize) else {
            return Err(ImageError::Corrupt(format!(
                "PNG 조각 '{name}'의 길이 계산이 넘칩니다."
            )));
        };
        let Some(crc_bytes) = data_end
            .checked_add(4)
            .and_then(|end| bytes.get(data_end..end))
        else {
            return Err(ImageError::Truncated(format!(
                "PNG 조각 '{name}'이 파일 끝을 넘습니다(잘린 파일)."
            )));
        };
        let critical = kind[0] & 0x20 == 0;
        let stored = be32(crc_bytes);
        let actual = crc32(&bytes[pos + 4..data_end]);
        if stored != actual && critical {
            return Err(ImageError::Corrupt(format!(
                "PNG 조각 '{name}'의 CRC가 맞지 않습니다(파일이 손상됨)."
            )));
        }
        let data = &bytes[data_start..data_end];
        pos = data_end + 4;
        if ihdr.is_none() && &kind != b"IHDR" {
            return Err(ImageError::Corrupt(format!(
                "PNG의 첫 조각이 IHDR가 아니라 '{name}'입니다."
            )));
        }
        match &kind {
            b"IHDR" => {
                if ihdr.is_some() {
                    return Err(ImageError::Corrupt(
                        "PNG에 머리 조각(IHDR)이 두 번 있습니다.".to_string(),
                    ));
                }
                ihdr = Some(parse_ihdr(data)?);
                if header_only {
                    break;
                }
            }
            b"PLTE" => {
                if data.is_empty() || !data.len().is_multiple_of(3) || data.len() > 256 * 3 {
                    return Err(ImageError::Corrupt(format!(
                        "PNG 팔레트(PLTE) 길이 {}바이트가 올바르지 않습니다(3의 배수, 768 이하).",
                        data.len()
                    )));
                }
                palette = Some(data.as_chunks::<3>().0.to_vec());
            }
            b"IDAT" => {
                if idat_done {
                    return Err(ImageError::Corrupt(
                        "PNG 화소 데이터 조각(IDAT)이 이어져 있지 않습니다.".to_string(),
                    ));
                }
                idat.try_reserve(data.len()).map_err(|_| {
                    ImageError::TooLarge(
                        "PNG 화소 데이터를 담을 메모리를 확보하지 못했습니다.".to_string(),
                    )
                })?;
                idat.extend_from_slice(data);
            }
            b"IEND" => {
                seen_iend = true;
                break;
            }
            b"tRNS" => has_trns = true,
            _ if critical => {
                return Err(ImageError::Unsupported(format!(
                    "PNG에 이 프로그램이 모르는 필수 조각 '{name}'이 있습니다."
                )));
            }
            _ => {}
        }
        if !idat.is_empty() && &kind != b"IDAT" {
            idat_done = true;
        }
    }
    let Some(ihdr) = ihdr else {
        return Err(ImageError::Truncated(
            "PNG 머리 조각(IHDR)이 없습니다.".to_string(),
        ));
    };
    if !header_only {
        if idat.is_empty() {
            return Err(ImageError::Truncated(
                "PNG에 화소 데이터 조각(IDAT)이 없습니다(잘린 파일).".to_string(),
            ));
        }
        if !seen_iend {
            notes.push("PNG 끝 조각(IEND)이 없습니다. 화소 데이터는 모두 읽었습니다.".to_string());
        }
        if ihdr.color_type == 3 && palette.is_none() {
            return Err(ImageError::Corrupt(
                "팔레트 PNG인데 팔레트 조각(PLTE)이 없습니다.".to_string(),
            ));
        }
    }
    Ok(Parsed {
        ihdr,
        palette,
        idat,
        has_trns,
        notes,
    })
}

/// 머리(IHDR)만 읽는다. 크기 한도는 보지 않는다.
pub fn read_info(bytes: &[u8]) -> Result<ImageHeader, ImageError> {
    let p = parse(bytes, true)?;
    let h = p.ihdr;
    Ok(ImageHeader {
        width: h.width,
        height: h.height,
        color: h.color(),
        file_bits: h.depth,
        detail: h.detail(),
    })
}

/// 한 행의 필터를 되돌린다. `prev`는 바로 위 행(첫 행이면 `None`).
fn unfilter_row(
    ftype: u8,
    line: &mut [u8],
    prev: Option<&[u8]>,
    bpp: usize,
) -> Result<(), ImageError> {
    match ftype {
        0 => {}
        1 => {
            for i in bpp..line.len() {
                line[i] = line[i].wrapping_add(line[i - bpp]);
            }
        }
        2 => {
            if let Some(p) = prev {
                for (x, &u) in line.iter_mut().zip(p) {
                    *x = x.wrapping_add(u);
                }
            }
        }
        3 => {
            for i in 0..line.len() {
                let a = if i >= bpp {
                    u16::from(line[i - bpp])
                } else {
                    0
                };
                let b = prev.map_or(0, |p| u16::from(p[i]));
                line[i] = line[i].wrapping_add(((a + b) / 2) as u8);
            }
        }
        4 => {
            for i in 0..line.len() {
                let a = if i >= bpp {
                    i16::from(line[i - bpp])
                } else {
                    0
                };
                let b = prev.map_or(0, |p| i16::from(p[i]));
                let c = if i >= bpp {
                    prev.map_or(0, |p| i16::from(p[i - bpp]))
                } else {
                    0
                };
                let pp = a + b - c;
                let (pa, pb, pc) = ((pp - a).abs(), (pp - b).abs(), (pp - c).abs());
                let pred = if pa <= pb && pa <= pc {
                    a
                } else if pb <= pc {
                    b
                } else {
                    c
                };
                line[i] = line[i].wrapping_add(pred as u8);
            }
        }
        x => {
            return Err(ImageError::Corrupt(format!(
                "PNG 행 필터 종류 {x}은 규격에 없습니다(0~4만 있음)."
            )));
        }
    }
    Ok(())
}

/// 행 하나에서 `i`번째 표본 값을 꺼낸다.
fn sample(line: &[u8], i: usize, depth: u8) -> u16 {
    match depth {
        16 => u16::from_be_bytes([line[2 * i], line[2 * i + 1]]),
        8 => u16::from(line[i]),
        d => {
            let d = usize::from(d);
            let bit = i * d;
            let byte = line[bit / 8];
            let shift = 8 - d - (bit % 8);
            u16::from((byte >> shift) & ((1u8 << d) - 1))
        }
    }
}

/// PNG를 회색 한 채널로 디코드한다.
pub fn decode(bytes: &[u8], limits: &ImageLimits) -> Result<GrayImage, ImageError> {
    let p = parse(bytes, false)?;
    let h = p.ihdr;
    limits.check(h.width, h.height, "PNG")?;
    let (w, ht) = (h.width as usize, h.height as usize);
    let raw_len = h
        .raw_len()
        .ok_or_else(|| ImageError::TooLarge("PNG 화소 바이트 수 계산이 넘칩니다.".to_string()))?;
    let ceiling = (p.idat.len() as u64)
        .saturating_mul(MAX_DEFLATE_RATIO)
        .saturating_add(1024);
    if raw_len > ceiling {
        return Err(ImageError::Truncated(format!(
            "PNG 화소 데이터({}바이트)가 머리에 적힌 크기({}x{})에 비해 너무 적습니다. 잘렸거나 손상된 PNG입니다.",
            p.idat.len(),
            h.width,
            h.height
        )));
    }
    let raw_len = usize::try_from(raw_len)
        .map_err(|_| ImageError::TooLarge("PNG 화소 바이트 수가 너무 큽니다.".to_string()))?;
    let mut raw = zlib_decompress(&p.idat, raw_len).map_err(|e| match e {
        CodecError::Truncated => ImageError::Truncated(
            "PNG 화소 데이터(IDAT)가 중간에 끝났습니다(잘린 파일).".to_string(),
        ),
        CodecError::Corrupt(why) => ImageError::Corrupt(format!(
            "PNG 화소 데이터(IDAT)의 압축이 손상되었습니다: {why}"
        )),
    })?;
    drop(p.idat);
    if raw.len() < raw_len {
        return Err(ImageError::Truncated(format!(
            "PNG 화소 데이터가 모자랍니다({}바이트 중 {}바이트만 풀림). 잘렸거나 손상된 PNG입니다.",
            raw_len,
            raw.len()
        )));
    }

    let channels = h.channels();
    let depth = h.depth;
    let bpp = (channels * usize::from(depth)).div_ceil(8).max(1);
    let out_bits: u8 = if depth == 16 { 16 } else { 8 };
    let mut data: Vec<u16> = zeroed(w * ht, "PNG 화소")?;
    let palette = p.palette.as_deref().unwrap_or(&[]);
    let palette_lut: Vec<u16> = palette
        .iter()
        .map(|c| luma_bt601(u16::from(c[0]), u16::from(c[1]), u16::from(c[2])))
        .collect();
    let gray_scale: u16 = match depth {
        1 => 255,
        2 => 85,
        4 => 17,
        _ => 1,
    };
    let mut rgb_is_gray = true;
    let mut bad_index = false;
    let mut offset = 0usize;
    let pass_list = passes(w, ht, h.interlaced);
    for (k, &(pw, ph)) in pass_list.iter().enumerate() {
        if pw == 0 || ph == 0 {
            continue;
        }
        let (x0, y0, dx, dy) = if h.interlaced { ADAM7[k] } else { (0, 0, 1, 1) };
        // raw_len 계산이 넘치지 않았으므로 아래 곱셈도 넘치지 않는다.
        let row = h.row_bytes(pw).unwrap_or(0);
        let stride = row + 1;
        let block = &mut raw[offset..offset + stride * ph];
        offset += stride * ph;
        for y in 0..ph {
            let (before, cur) = block.split_at_mut(y * stride);
            let prev = if y == 0 {
                None
            } else {
                Some(&before[(y - 1) * stride + 1..y * stride])
            };
            let (ftype, line) = cur[..stride].split_at_mut(1);
            unfilter_row(ftype[0], line, prev, bpp)?;
            let line: &[u8] = line;
            let oy = y0 + y * dy;
            let base = oy * w;
            for x in 0..pw {
                let ox = x0 + x * dx;
                let s = x * channels;
                let v = match h.color_type {
                    0 => sample(line, s, depth) * gray_scale,
                    4 => sample(line, s, depth),
                    3 => {
                        let idx = usize::from(sample(line, s, depth));
                        match palette_lut.get(idx) {
                            Some(&v) => v,
                            None => {
                                bad_index = true;
                                0
                            }
                        }
                    }
                    _ => {
                        let r = sample(line, s, depth);
                        let g = sample(line, s + 1, depth);
                        let b = sample(line, s + 2, depth);
                        if r != g || g != b {
                            rgb_is_gray = false;
                        }
                        luma_bt601(r, g, b)
                    }
                };
                data[base + ox] = v;
            }
        }
    }

    let color = h.color();
    let mut notes = p.notes;
    if p.has_trns {
        notes.push("PNG 투명도 정보(tRNS)는 쓰지 않고 회색 값만 씁니다.".to_string());
    }
    if bad_index {
        notes.push("PNG 팔레트에 없는 번호를 쓴 화소가 있어 0(검은색)으로 두었습니다.".to_string());
    }
    let palette_is_gray = h.color_type == 3 && palette.iter().all(|c| c[0] == c[1] && c[1] == c[2]);
    Ok(GrayImage {
        width: w,
        height: ht,
        bits: out_bits,
        data,
        info: ColorInfo {
            color,
            file_bits: depth,
            rgb_is_gray: color.is_color() && rgb_is_gray,
            palette_is_gray,
            alpha_dropped: color.has_alpha(),
            notes,
        },
        detail: h.detail(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 시험용 PNG를 만든다: 무압축 DEFLATE(저장 블록)로 감싼 zlib.
    fn png_with(ihdr: [u8; 13], raw: &[u8], extra: &[(&[u8; 4], Vec<u8>)]) -> Vec<u8> {
        fn chunk(out: &mut Vec<u8>, kind: &[u8; 4], data: &[u8]) {
            out.extend_from_slice(&(data.len() as u32).to_be_bytes());
            let mut c = kind.to_vec();
            c.extend_from_slice(data);
            out.extend_from_slice(&c);
            out.extend_from_slice(&crc32(&c).to_be_bytes());
        }
        let mut z = vec![0x78, 0x01];
        let mut rest = raw;
        loop {
            let n = rest.len().min(65535);
            let last = n == rest.len();
            z.push(u8::from(last));
            z.extend_from_slice(&(n as u16).to_le_bytes());
            z.extend_from_slice(&(!(n as u16)).to_le_bytes());
            z.extend_from_slice(&rest[..n]);
            rest = &rest[n..];
            if last {
                break;
            }
        }
        z.extend_from_slice(&crate::checksum::adler32(raw).to_be_bytes());
        let mut out = SIGNATURE.to_vec();
        chunk(&mut out, b"IHDR", &ihdr);
        for (k, d) in extra {
            chunk(&mut out, k, d);
        }
        chunk(&mut out, b"IDAT", &z);
        chunk(&mut out, b"IEND", &[]);
        out
    }

    fn ihdr(w: u32, h: u32, depth: u8, ct: u8, il: u8) -> [u8; 13] {
        let mut a = [0u8; 13];
        a[0..4].copy_from_slice(&w.to_be_bytes());
        a[4..8].copy_from_slice(&h.to_be_bytes());
        a[8] = depth;
        a[9] = ct;
        a[12] = il;
        a
    }

    #[test]
    fn gray8_all_filters() {
        // 3x5, 행마다 다른 필터. 원래 값은 v = 10*y + x.
        let (w, h) = (3usize, 5usize);
        let orig: Vec<u8> = (0..h)
            .flat_map(|y| (0..w).map(move |x| (10 * y + x) as u8))
            .collect();
        let mut raw = Vec::new();
        for y in 0..h {
            let f = y as u8; // 0..4
            raw.push(f);
            for x in 0..w {
                let v = orig[y * w + x];
                let a = if x > 0 { orig[y * w + x - 1] } else { 0 };
                let b = if y > 0 { orig[(y - 1) * w + x] } else { 0 };
                let c = if x > 0 && y > 0 {
                    orig[(y - 1) * w + x - 1]
                } else {
                    0
                };
                let pred = match f {
                    0 => 0,
                    1 => a,
                    2 => b,
                    3 => ((u16::from(a) + u16::from(b)) / 2) as u8,
                    _ => {
                        let (a, b, c) = (i16::from(a), i16::from(b), i16::from(c));
                        let p = a + b - c;
                        let (pa, pb, pc) = ((p - a).abs(), (p - b).abs(), (p - c).abs());
                        (if pa <= pb && pa <= pc {
                            a
                        } else if pb <= pc {
                            b
                        } else {
                            c
                        }) as u8
                    }
                };
                raw.push(v.wrapping_sub(pred));
            }
        }
        let png = png_with(ihdr(3, 5, 8, 0, 0), &raw, &[]);
        let img = decode(&png, &ImageLimits::default()).unwrap();
        assert_eq!((img.width, img.height, img.bits), (3, 5, 8));
        let got: Vec<u8> = img.data.iter().map(|&v| v as u8).collect();
        assert_eq!(got, orig);
        let info = read_info(&png).unwrap();
        assert_eq!((info.width, info.height, info.file_bits), (3, 5, 8));
        assert_eq!(info.detail, "8비트 회색 · 인터레이스 없음");
    }

    #[test]
    fn low_bit_gray_is_stretched() {
        // 1비트 10화소: 1010110011 → 255,0,255,0,255,255,0,0,255,255
        let raw = [0u8, 0b1010_1100, 0b1100_0000];
        let png = png_with(ihdr(10, 1, 1, 0, 0), &raw, &[]);
        let img = decode(&png, &ImageLimits::default()).unwrap();
        assert_eq!(img.data, vec![255, 0, 255, 0, 255, 255, 0, 0, 255, 255]);
        assert_eq!(img.info.file_bits, 1);
    }

    #[test]
    fn palette_and_trns() {
        let plte = vec![0, 0, 0, 255, 255, 255, 255, 0, 0];
        let raw = [0u8, 0b0001_1011]; // 2비트: 0,1,2,3(3은 팔레트 밖)
        let png = png_with(
            ihdr(4, 1, 2, 3, 0),
            &raw,
            &[(b"PLTE", plte), (b"tRNS", vec![0])],
        );
        let img = decode(&png, &ImageLimits::default()).unwrap();
        assert_eq!(img.data, vec![0, 255, 76, 0]);
        assert!(!img.info.palette_is_gray);
        assert_eq!(img.info.notes.len(), 2, "{:?}", img.info.notes);
    }

    #[test]
    fn broken_inputs_are_errors() {
        let raw = [0u8, 1, 2, 3];
        let good = png_with(ihdr(3, 1, 8, 0, 0), &raw, &[]);
        assert!(decode(&good, &ImageLimits::default()).is_ok());
        // 잘린 파일: 어느 길이에서도 panic하지 않고 오류다.
        for n in 0..good.len() - 12 {
            assert!(decode(&good[..n], &ImageLimits::default()).is_err(), "{n}");
        }
        // CRC가 틀린 IHDR.
        let mut bad = good.clone();
        bad[20] ^= 1;
        assert!(matches!(
            decode(&bad, &ImageLimits::default()),
            Err(ImageError::Corrupt(_))
        ));
        // 규격에 없는 조합.
        let png = png_with(ihdr(3, 1, 4, 2, 0), &raw, &[]);
        assert!(decode(&png, &ImageLimits::default()).is_err());
        // 거대한 머리: 화소를 풀기 전에 거절한다.
        let png = png_with(ihdr(20_000, 20_000, 16, 6, 0), &raw, &[]);
        assert!(matches!(
            decode(&png, &ImageLimits::default()),
            Err(ImageError::Truncated(_))
        ));
        let png = png_with(ihdr(20_001, 1, 8, 0, 0), &raw, &[]);
        assert!(matches!(
            decode(&png, &ImageLimits::default()),
            Err(ImageError::TooLarge(_))
        ));
        // 필터 종류 5.
        let png = png_with(ihdr(3, 1, 8, 0, 0), &[5, 1, 2, 3], &[]);
        assert!(matches!(
            decode(&png, &ImageLimits::default()),
            Err(ImageError::Corrupt(_))
        ));
    }
}
