//! 시험용 특수 TIFF 만들기(16비트, 여러 쪽). 시험과 `examples/make_test_set.rs`가 함께 쓴다.
//!
//! 바탕은 pg_session의 합성 TIFF(pg_synth + pg_tiff)이고, 여기서는 그 화소와 장비 정보 원문을 꺼내 다른 꼴로 다시 쓴다.

#![allow(dead_code)]

use pg_tiff::fei::{TAG_FEI_HELIOS, collect_blocks};
use pg_tiff::write::{ExtraTag, PixelData, WriteOptions, write_tiff};

/// 합성 TIFF에서 화소(8비트)와 장비 정보 원문(없으면 `None`)을 꺼낸다.
pub fn pixels_and_ini(bytes: &[u8]) -> Result<(u32, u32, Vec<u8>, Option<String>), String> {
    let file = pg_tiff::parse(bytes).map_err(|e| e.to_string())?;
    let raster = pg_tiff::decode_page(bytes, &file, 0).map_err(|e| e.to_string())?;
    let gray = raster.to_u8_percentile(0.0, 100.0).image;
    let ini = collect_blocks(&file)
        .into_iter()
        .find(|b| b.tag == TAG_FEI_HELIOS)
        .map(|b| b.text);
    let w = u32::try_from(gray.width).map_err(|_| "폭이 너무 큽니다")?;
    let h = u32::try_from(gray.height).map_err(|_| "높이가 너무 큽니다")?;
    Ok((w, h, gray.data, ini))
}

/// 8비트 합성 TIFF를 같은 장비 정보의 16비트 TIFF로 바꾼다(아래 8비트에는 결정적인 잡음).
pub fn to_16bit(bytes: &[u8]) -> Result<Vec<u8>, String> {
    let (w, h, gray, ini) = pixels_and_ini(bytes)?;
    let mut state: u32 = 0x1234_5678;
    let data16: Vec<u16> = gray
        .iter()
        .map(|&v| {
            state = state.wrapping_mul(1_103_515_245).wrapping_add(12345);
            (u16::from(v) << 8) | ((state >> 16) as u16 & 0xFF)
        })
        .collect();
    let options = WriteOptions {
        extra_tags: ini
            .map(|t| vec![ExtraTag::ascii(TAG_FEI_HELIOS, &t)])
            .unwrap_or_default(),
        ..WriteOptions::default()
    };
    write_tiff(w, h, PixelData::Gray16(&data16), &options).map_err(|e| e.to_string())
}

/// 두 합성 TIFF를 이어 2쪽 TIFF를 만든다(1쪽은 `first`의 화소와 장비 정보, 2쪽은 `second`의 화소).
pub fn two_pages(first: &[u8], second: &[u8]) -> Result<Vec<u8>, String> {
    let (w1, h1, g1, ini1) = pixels_and_ini(first)?;
    let (w2, h2, g2, _) = pixels_and_ini(second)?;
    multi_page_tiff(&[
        Page {
            width: w1,
            height: h1,
            data: g1,
            ascii: ini1.map(|t| vec![(TAG_FEI_HELIOS, t)]).unwrap_or_default(),
        },
        Page {
            width: w2,
            height: h2,
            data: g2,
            ascii: Vec::new(),
        },
    ])
}

/// 여러 쪽 TIFF의 쪽 하나(8비트 회색, 스트립 하나, 압축 없음).
pub struct Page {
    pub width: u32,
    pub height: u32,
    pub data: Vec<u8>,
    pub ascii: Vec<(u16, String)>,
}

fn u32_of(n: usize) -> Result<u32, String> {
    u32::try_from(n).map_err(|_| "파일이 4 GiB를 넘습니다".to_string())
}

/// 리틀 엔디안 여러 쪽 TIFF를 만든다.
pub fn multi_page_tiff(pages: &[Page]) -> Result<Vec<u8>, String> {
    let mut out: Vec<u8> = b"II*\0\0\0\0\0".to_vec();
    let mut next_at = 4usize;
    for page in pages {
        if out.len() % 2 == 1 {
            out.push(0);
        }
        let strip = u32_of(out.len())?;
        out.extend_from_slice(&page.data);
        let mut ascii_at = Vec::new();
        for (_, text) in &page.ascii {
            if out.len() % 2 == 1 {
                out.push(0);
            }
            ascii_at.push(u32_of(out.len())?);
            out.extend_from_slice(text.as_bytes());
            out.push(0);
        }
        if out.len() % 2 == 1 {
            out.push(0);
        }
        let ifd = u32_of(out.len())?;
        out[next_at..next_at + 4].copy_from_slice(&ifd.to_le_bytes());
        let short = |v: u16| {
            let b = v.to_le_bytes();
            [b[0], b[1], 0, 0]
        };
        let mut entries: Vec<(u16, u16, u32, [u8; 4])> = vec![
            (254, 4, 1, 0u32.to_le_bytes()),
            (256, 4, 1, page.width.to_le_bytes()),
            (257, 4, 1, page.height.to_le_bytes()),
            (258, 3, 1, short(8)),
            (259, 3, 1, short(1)),
            (262, 3, 1, short(1)),
            (273, 4, 1, strip.to_le_bytes()),
            (277, 3, 1, short(1)),
            (278, 4, 1, page.height.to_le_bytes()),
            (279, 4, 1, u32_of(page.data.len())?.to_le_bytes()),
            (284, 3, 1, short(1)),
        ];
        for ((tag, text), at) in page.ascii.iter().zip(&ascii_at) {
            entries.push((*tag, 2, u32_of(text.len() + 1)?, at.to_le_bytes()));
        }
        entries.sort_by_key(|e| e.0);
        let n = u16::try_from(entries.len()).map_err(|_| "태그가 너무 많습니다")?;
        out.extend_from_slice(&n.to_le_bytes());
        for (tag, kind, count, value) in entries {
            out.extend_from_slice(&tag.to_le_bytes());
            out.extend_from_slice(&kind.to_le_bytes());
            out.extend_from_slice(&count.to_le_bytes());
            out.extend_from_slice(&value);
        }
        next_at = out.len();
        out.extend_from_slice(&[0, 0, 0, 0]);
    }
    Ok(out)
}
