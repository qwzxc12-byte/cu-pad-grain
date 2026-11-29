//! 시험용 작은 PNG 읽기(회색·색인, 8비트 이하, 비월 없음)와 ZIP 읽기(보고서 Excel 확인).

#![allow(dead_code)]

/// 읽은 PNG: 화소마다 값(회색 값 또는 색인 번호).
pub struct Png {
    pub w: usize,
    pub h: usize,
    pub px: Vec<u8>,
}

fn be32(b: &[u8]) -> u32 {
    u32::from_be_bytes([b[0], b[1], b[2], b[3]])
}

/// 회색(0)·색인(3) PNG를 읽는다. 그 밖의 꼴은 `None`.
pub fn decode(bytes: &[u8]) -> Option<Png> {
    if bytes.len() < 8 || &bytes[..8] != b"\x89PNG\r\n\x1a\n" {
        return None;
    }
    let (mut w, mut h, mut depth, mut ctype) = (0usize, 0usize, 0u8, 0u8);
    let mut idat = Vec::new();
    let mut i = 8;
    while i + 8 <= bytes.len() {
        let len = be32(&bytes[i..]) as usize;
        let kind = &bytes[i + 4..i + 8];
        let data = bytes.get(i + 8..i + 8 + len)?;
        match kind {
            b"IHDR" => {
                w = be32(data) as usize;
                h = be32(&data[4..]) as usize;
                depth = data[8];
                ctype = data[9];
                if data[12] != 0 {
                    return None;
                }
            }
            b"IDAT" => idat.extend_from_slice(data),
            b"IEND" => break,
            _ => {}
        }
        i += 12 + len;
    }
    if !(ctype == 0 || ctype == 3) || depth > 8 || w == 0 || h == 0 {
        return None;
    }
    let row = (w * depth as usize).div_ceil(8);
    let raw = pg_codec::inflate::zlib_decompress(&idat, (row + 1) * h).ok()?;
    let bpp = 1usize;
    let mut out = vec![0u8; row * h];
    for y in 0..h {
        let f = raw[y * (row + 1)];
        let src = &raw[y * (row + 1) + 1..(y + 1) * (row + 1)];
        for x in 0..row {
            let a = if x >= bpp { out[y * row + x - bpp] } else { 0 };
            let b = if y > 0 { out[(y - 1) * row + x] } else { 0 };
            let c = if y > 0 && x >= bpp {
                out[(y - 1) * row + x - bpp]
            } else {
                0
            };
            let p = match f {
                0 => 0,
                1 => a,
                2 => b,
                3 => ((a as u16 + b as u16) / 2) as u8,
                4 => {
                    let pa = (b as i16 - c as i16).abs();
                    let pb = (a as i16 - c as i16).abs();
                    let pc = (a as i16 + b as i16 - 2 * c as i16).abs();
                    if pa <= pb && pa <= pc {
                        a
                    } else if pb <= pc {
                        b
                    } else {
                        c
                    }
                }
                _ => return None,
            };
            out[y * row + x] = src[x].wrapping_add(p);
        }
    }
    let mut px = vec![0u8; w * h];
    let per = 8 / depth as usize;
    for y in 0..h {
        for x in 0..w {
            let byte = out[y * row + x / per];
            let shift = 8 - depth as usize * (x % per + 1);
            px[y * w + x] = (byte >> shift) & ((1u16 << depth) - 1) as u8;
        }
    }
    Some(Png { w, h, px })
}

/// ZIP 안의 파일 하나를 꺼낸다(중앙 디렉터리를 읽는다. 압축 없음·deflate만).
pub fn zip_entry(zip: &[u8], name: &str) -> Option<Vec<u8>> {
    let le16 = |b: &[u8]| u16::from_le_bytes([b[0], b[1]]) as usize;
    let le32 = |b: &[u8]| u32::from_le_bytes([b[0], b[1], b[2], b[3]]) as usize;
    let eocd = (0..zip.len().saturating_sub(21))
        .rev()
        .find(|&i| zip[i..].starts_with(b"PK\x05\x06"))?;
    let count = le16(&zip[eocd + 10..]);
    let mut p = le32(&zip[eocd + 16..]);
    for _ in 0..count {
        let c = zip.get(p..p + 46)?;
        let method = le16(&c[10..]);
        let csize = le32(&c[20..]);
        let usize_ = le32(&c[24..]);
        let nlen = le16(&c[28..]);
        let elen = le16(&c[30..]);
        let clen = le16(&c[32..]);
        let local = le32(&c[42..]);
        let fname = std::str::from_utf8(zip.get(p + 46..p + 46 + nlen)?).ok()?;
        if fname == name {
            let l = zip.get(local..local + 30)?;
            let start = local + 30 + le16(&l[26..]) + le16(&l[28..]);
            let data = zip.get(start..start + csize)?;
            return match method {
                0 => Some(data.to_vec()),
                8 => pg_codec::inflate::inflate_raw(data, usize_.max(1)).ok(),
                _ => None,
            };
        }
        p += 46 + nlen + elen + clen;
    }
    None
}
