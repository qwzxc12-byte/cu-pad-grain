//! 리틀 엔디안 클래식 TIFF 쓰기(시험·예시용).
//!
//! 압축 없는 스트립, 8·16비트 회색, 선택적으로 팔레트(ColorMap), 임의의 추가 태그(ASCII·BYTE·UNDEFINED,
//! 예: 34682 FEI_HELIOS)를 쓴다. 파일 배치는 머리말 → IFD → 항목 밖 값 → 화소 순서다.

use crate::error::TiffError;

/// 쓸 화소. 행 우선이며 길이는 폭×높이.
#[derive(Debug, Clone, Copy)]
pub enum PixelData<'a> {
    /// 8비트 회색.
    Gray8(&'a [u8]),
    /// 16비트 회색(리틀 엔디안으로 쓴다).
    Gray16(&'a [u16]),
}

impl PixelData<'_> {
    /// 표본당 비트 수.
    pub fn bits(&self) -> u16 {
        match self {
            PixelData::Gray8(_) => 8,
            PixelData::Gray16(_) => 16,
        }
    }

    fn len(&self) -> usize {
        match self {
            PixelData::Gray8(d) => d.len(),
            PixelData::Gray16(d) => d.len(),
        }
    }
}

/// 추가 태그의 값 형식.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ExtraKind {
    /// ASCII(형식 2). 끝에 NUL이 없으면 붙여서 쓴다.
    Ascii,
    /// BYTE(형식 1).
    Byte,
    /// UNDEFINED(형식 7).
    Undefined,
}

/// 추가 태그 하나.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExtraTag {
    /// 태그 번호.
    pub tag: u16,
    /// 값 형식.
    pub kind: ExtraKind,
    /// 값 바이트.
    pub data: Vec<u8>,
}

impl ExtraTag {
    /// ASCII 태그(UTF-8 바이트를 그대로 쓴다).
    pub fn ascii(tag: u16, text: &str) -> ExtraTag {
        ExtraTag {
            tag,
            kind: ExtraKind::Ascii,
            data: text.as_bytes().to_vec(),
        }
    }

    /// BYTE 태그.
    pub fn bytes(tag: u16, data: &[u8]) -> ExtraTag {
        ExtraTag {
            tag,
            kind: ExtraKind::Byte,
            data: data.to_vec(),
        }
    }

    /// UNDEFINED 태그.
    pub fn undefined(tag: u16, data: &[u8]) -> ExtraTag {
        ExtraTag {
            tag,
            kind: ExtraKind::Undefined,
            data: data.to_vec(),
        }
    }
}

/// 팔레트(ColorMap).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Palette {
    /// 회색 계단: 8비트는 항목 i가 i×257, 16비트는 항목 i가 i.
    GrayRamp,
    /// 직접 준 ColorMap. 길이는 3×2^비트이며 빨강 전부, 초록 전부, 파랑 전부 순서다.
    Custom(Vec<u16>),
}

/// 해상도 태그(XResolution, YResolution, ResolutionUnit).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Resolution {
    /// XResolution (분자, 분모).
    pub x: (u32, u32),
    /// YResolution (분자, 분모).
    pub y: (u32, u32),
    /// ResolutionUnit: 1(없음), 2(인치), 3(센티미터).
    pub unit: u16,
}

/// 쓰기 선택 사항.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct WriteOptions {
    /// RowsPerStrip. `None`이면 스트립 하나에 영상 전체를 담는다.
    pub rows_per_strip: Option<u32>,
    /// 팔레트. 있으면 PhotometricInterpretation=3으로 쓴다.
    pub palette: Option<Palette>,
    /// PhotometricInterpretation을 0(WhiteIsZero)으로 적는다(화소 값은 준 그대로 저장한다). 팔레트가 있으면 무시한다.
    pub white_is_zero: bool,
    /// 해상도 태그.
    pub resolution: Option<Resolution>,
    /// 추가 태그.
    pub extra_tags: Vec<ExtraTag>,
}

/// 쓰는 쪽이 스스로 적는 태그. 추가 태그로 겹쳐 줄 수 없다.
const OWN_TAGS: [u16; 13] = [
    256, 257, 258, 259, 262, 273, 277, 278, 279, 282, 283, 296, 320,
];

struct OutEntry {
    tag: u16,
    field_type: u16,
    count: u32,
    /// 값 바이트(리틀 엔디안). 4바이트 이하면 항목 안에, 넘으면 항목 밖에 쓴다.
    data: Vec<u8>,
}

fn short(tag: u16, value: u16) -> OutEntry {
    OutEntry {
        tag,
        field_type: 3,
        count: 1,
        data: value.to_le_bytes().to_vec(),
    }
}

fn long(tag: u16, value: u32) -> OutEntry {
    OutEntry {
        tag,
        field_type: 4,
        count: 1,
        data: value.to_le_bytes().to_vec(),
    }
}

fn rational(tag: u16, value: (u32, u32)) -> OutEntry {
    let mut data = value.0.to_le_bytes().to_vec();
    data.extend_from_slice(&value.1.to_le_bytes());
    OutEntry {
        tag,
        field_type: 5,
        count: 1,
        data,
    }
}

fn invalid(message: String) -> TiffError {
    TiffError::InvalidInput(message)
}

/// 회색 영상을 리틀 엔디안 클래식 TIFF 바이트로 만든다.
pub fn write_tiff(
    width: u32,
    height: u32,
    pixels: PixelData<'_>,
    options: &WriteOptions,
) -> Result<Vec<u8>, TiffError> {
    if width == 0 || height == 0 {
        return Err(invalid(format!(
            "폭과 높이는 1 이상이어야 합니다(폭 {width}, 높이 {height})."
        )));
    }
    let bits = pixels.bits();
    let bytes_per_sample = u64::from(bits / 8);
    let pixel_count = u64::from(width) * u64::from(height);
    if pixels.len() as u64 != pixel_count {
        return Err(invalid(format!(
            "화소 수가 맞지 않습니다(폭 {width} × 높이 {height} = {pixel_count}개가 필요한데 {}개).",
            pixels.len()
        )));
    }
    let rows_per_strip = match options.rows_per_strip {
        Some(0) => return Err(invalid("RowsPerStrip은 1 이상이어야 합니다.".to_string())),
        Some(r) => r.min(height),
        None => height,
    };
    let strip_count = height.div_ceil(rows_per_strip);
    let row_bytes = u64::from(width) * bytes_per_sample;

    // 팔레트
    let color_map: Option<Vec<u16>> = match &options.palette {
        None => None,
        Some(palette) => {
            let size = 1_usize << bits;
            let map = match palette {
                Palette::GrayRamp => {
                    let step: u32 = if bits == 8 { 257 } else { 1 };
                    let ramp: Vec<u16> = (0..size).map(|i| (i as u32 * step) as u16).collect();
                    [ramp.as_slice(), ramp.as_slice(), ramp.as_slice()].concat()
                }
                Palette::Custom(map) => {
                    if map.len() != size * 3 {
                        return Err(invalid(format!(
                            "ColorMap 길이가 맞지 않습니다({bits}비트에는 {}개가 필요한데 {}개).",
                            size * 3,
                            map.len()
                        )));
                    }
                    map.clone()
                }
            };
            Some(map)
        }
    };

    // 추가 태그 검사
    for (i, extra) in options.extra_tags.iter().enumerate() {
        if OWN_TAGS.contains(&extra.tag) {
            return Err(invalid(format!(
                "태그 {}은(는) 쓰는 쪽이 직접 적는 태그라 추가 태그로 줄 수 없습니다.",
                extra.tag
            )));
        }
        if options.extra_tags[..i]
            .iter()
            .any(|other| other.tag == extra.tag)
        {
            return Err(invalid(format!(
                "추가 태그 {}이(가) 두 번 들어 있습니다.",
                extra.tag
            )));
        }
    }

    // 항목 만들기(StripOffsets 값은 배치를 정한 뒤 채운다)
    let photometric: u16 = if color_map.is_some() {
        3
    } else if options.white_is_zero {
        0
    } else {
        1
    };
    let mut entries: Vec<OutEntry> = vec![
        long(256, width),
        long(257, height),
        short(258, bits),
        short(259, 1),
        short(262, photometric),
        OutEntry {
            tag: 273,
            field_type: 4,
            count: strip_count,
            data: vec![0; strip_count as usize * 4],
        },
        short(277, 1),
        long(278, rows_per_strip),
        OutEntry {
            tag: 279,
            field_type: 4,
            count: strip_count,
            data: Vec::new(),
        },
    ];
    if let Some(resolution) = options.resolution {
        entries.push(rational(282, resolution.x));
        entries.push(rational(283, resolution.y));
        entries.push(short(296, resolution.unit));
    }
    if let Some(map) = &color_map {
        entries.push(OutEntry {
            tag: 320,
            field_type: 3,
            count: map.len() as u32,
            data: map.iter().flat_map(|v| v.to_le_bytes()).collect(),
        });
    }
    for extra in &options.extra_tags {
        let mut data = extra.data.clone();
        let field_type = match extra.kind {
            ExtraKind::Ascii => {
                if data.last() != Some(&0) {
                    data.push(0);
                }
                2
            }
            ExtraKind::Byte => 1,
            ExtraKind::Undefined => 7,
        };
        let Ok(count) = u32::try_from(data.len()) else {
            return Err(invalid(format!(
                "추가 태그 {}의 값이 너무 큽니다.",
                extra.tag
            )));
        };
        entries.push(OutEntry {
            tag: extra.tag,
            field_type,
            count,
            data,
        });
    }
    entries.sort_by_key(|e| e.tag);

    // StripByteCounts
    let mut byte_counts: Vec<u8> = Vec::with_capacity(strip_count as usize * 4);
    for strip in 0..strip_count {
        let rows = rows_per_strip.min(height - strip * rows_per_strip);
        let Ok(len) = u32::try_from(u64::from(rows) * row_bytes) else {
            return Err(invalid("스트립 하나가 4GiB를 넘습니다.".to_string()));
        };
        byte_counts.extend_from_slice(&len.to_le_bytes());
    }
    if let Some(entry) = entries.iter_mut().find(|e| e.tag == 279) {
        entry.data = byte_counts;
    }

    // 배치: 머리말(8) + IFD(2 + 12n + 4) + 항목 밖 값(각각 짝수 위치) + 화소
    let ifd_size = 2 + 12 * entries.len() as u64 + 4;
    let mut cursor = 8 + ifd_size;
    let mut value_offsets: Vec<Option<u64>> = Vec::with_capacity(entries.len());
    for entry in &entries {
        if entry.data.len() <= 4 {
            value_offsets.push(None);
        } else {
            cursor += cursor % 2;
            value_offsets.push(Some(cursor));
            cursor += entry.data.len() as u64;
        }
    }
    cursor += cursor % 2;
    let pixel_start = cursor;
    let total = pixel_start + pixel_count * bytes_per_sample;
    if total > u64::from(u32::MAX) {
        return Err(invalid(format!(
            "파일이 4GiB를 넘어 클래식 TIFF로 쓸 수 없습니다(필요 {total}바이트)."
        )));
    }

    // StripOffsets 채우기
    let mut strip_offsets: Vec<u8> = Vec::with_capacity(strip_count as usize * 4);
    for strip in 0..strip_count {
        let offset = pixel_start + u64::from(strip) * u64::from(rows_per_strip) * row_bytes;
        strip_offsets.extend_from_slice(&(offset as u32).to_le_bytes());
    }
    if let Some(entry) = entries.iter_mut().find(|e| e.tag == 273) {
        entry.data = strip_offsets;
    }

    // 쓰기
    let mut out: Vec<u8> = Vec::new();
    out.try_reserve_exact(total as usize).map_err(|_| {
        TiffError::TooLarge(format!(
            "파일을 담을 메모리 {total}바이트를 잡지 못했습니다."
        ))
    })?;
    out.extend_from_slice(b"II");
    out.extend_from_slice(&42_u16.to_le_bytes());
    out.extend_from_slice(&8_u32.to_le_bytes());
    out.extend_from_slice(&(entries.len() as u16).to_le_bytes());
    for (entry, offset) in entries.iter().zip(&value_offsets) {
        out.extend_from_slice(&entry.tag.to_le_bytes());
        out.extend_from_slice(&entry.field_type.to_le_bytes());
        out.extend_from_slice(&entry.count.to_le_bytes());
        match offset {
            Some(offset) => out.extend_from_slice(&(*offset as u32).to_le_bytes()),
            None => {
                let mut slot = [0_u8; 4];
                slot[..entry.data.len()].copy_from_slice(&entry.data);
                out.extend_from_slice(&slot);
            }
        }
    }
    out.extend_from_slice(&0_u32.to_le_bytes());
    for (entry, offset) in entries.iter().zip(&value_offsets) {
        if let Some(offset) = offset {
            out.resize(*offset as usize, 0);
            out.extend_from_slice(&entry.data);
        }
    }
    out.resize(pixel_start as usize, 0);
    match pixels {
        PixelData::Gray8(data) => out.extend_from_slice(data),
        PixelData::Gray16(data) => {
            for v in data {
                out.extend_from_slice(&v.to_le_bytes());
            }
        }
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::decode::{PaletteScale, decode_page};
    use crate::parse::{ByteOrder, ChunkLayout, Value, parse};

    #[test]
    fn gray8_round_trip_with_extra_tags() {
        let pixels: Vec<u8> = (0..35).map(|i| (i * 7) as u8).collect();
        let options = WriteOptions {
            extra_tags: vec![
                ExtraTag::ascii(34682, "[Beam]\r\nBeam=IBeam\r\n"),
                ExtraTag::ascii(270, "FIB"),
                ExtraTag::bytes(700, b"<x/>"),
                ExtraTag::undefined(50000, &[1, 2, 3, 4, 5]),
            ],
            ..WriteOptions::default()
        };
        let bytes = write_tiff(7, 5, PixelData::Gray8(&pixels), &options).unwrap();
        let file = parse(&bytes).unwrap();
        assert!(file.warnings.is_empty(), "{:?}", file.warnings);
        assert_eq!(
            (file.byte_order, file.big_tiff, file.pages.len()),
            (ByteOrder::Little, false, 1)
        );
        let page = &file.pages[0];
        assert_eq!((page.width, page.height), (Some(7), Some(5)));
        assert_eq!(page.bits_per_sample, vec![8]);
        assert_eq!(page.layout, ChunkLayout::Strips { count: 1 });
        // 태그는 번호순이다.
        let tags: Vec<u16> = page.entries.iter().map(|e| e.tag).collect();
        let mut sorted = tags.clone();
        sorted.sort_unstable();
        assert_eq!(tags, sorted);
        // 4바이트 이하 값은 항목 안에 들어간다.
        let description = page.entry(270).unwrap();
        assert!(description.inline);
        assert_eq!(description.value, Value::Ascii(b"FIB\0".to_vec()));
        assert_eq!(
            page.entry(700).unwrap().value,
            Value::Bytes(b"<x/>".to_vec())
        );
        let fei = page.entry(34682).unwrap();
        assert!(!fei.inline);
        assert_eq!(fei.text().unwrap().text, "[Beam]\r\nBeam=IBeam\r\n");
        assert_eq!(
            page.entry(50000).unwrap().value,
            Value::Bytes(vec![1, 2, 3, 4, 5])
        );

        let raster = decode_page(&bytes, &file, 0).unwrap();
        assert_eq!(
            (raster.width, raster.height, raster.channels, raster.bits),
            (7, 5, 1, 8)
        );
        assert_eq!(
            raster.data,
            pixels.iter().map(|&v| u16::from(v)).collect::<Vec<_>>()
        );
    }

    #[test]
    fn gray16_multi_strip_round_trip() {
        let pixels: Vec<u16> = (0..77).map(|i| (i * 851) as u16).collect();
        let options = WriteOptions {
            rows_per_strip: Some(3),
            resolution: Some(Resolution {
                x: (2_967_359, 1),
                y: (2_967_359, 1),
                unit: 3,
            }),
            ..WriteOptions::default()
        };
        let bytes = write_tiff(7, 11, PixelData::Gray16(&pixels), &options).unwrap();
        let file = parse(&bytes).unwrap();
        let page = &file.pages[0];
        assert_eq!(page.layout, ChunkLayout::Strips { count: 4 });
        assert_eq!(page.rows_per_strip, Some(3));
        assert_eq!(page.x_resolution, Some(2_967_359.0));
        assert_eq!(page.resolution_unit, Some(3));
        // 마지막 스트립은 남은 2행만 담는다.
        assert_eq!(
            page.entry(279).unwrap().unsigned_values(),
            vec![42, 42, 42, 28]
        );
        let raster = decode_page(&bytes, &file, 0).unwrap();
        assert_eq!(
            (raster.bits, raster.data.as_slice()),
            (16, pixels.as_slice())
        );
    }

    #[test]
    fn gray_ramp_palette_is_recognized_as_exact_8bit_gray() {
        let pixels: Vec<u8> = (0..=255).collect();
        let options = WriteOptions {
            palette: Some(Palette::GrayRamp),
            ..WriteOptions::default()
        };
        let bytes = write_tiff(16, 16, PixelData::Gray8(&pixels), &options).unwrap();
        let file = parse(&bytes).unwrap();
        assert_eq!(file.pages[0].photometric, Some(3));
        assert_eq!(file.pages[0].color_map_is_gray, Some(true));
        assert_eq!(
            file.structure_line(),
            "TIFF(II) 1쪽 · 16x16 · 8비트 · 팔레트(회색) · 압축 없음 · 스트립 1개"
        );
        let raster = decode_page(&bytes, &file, 0).unwrap();
        assert!(raster.info.was_palette && raster.info.palette_is_gray);
        assert_eq!(raster.info.palette_scale, PaletteScale::Times257);
        // ColorMap을 적용한 값은 16비트(i×257)이고, 회색으로 바꾸면 8비트 값으로 정확히 돌아온다.
        assert_eq!((raster.channels, raster.bits), (1, 16));
        assert_eq!(raster.data[255], 65535);
        let gray = raster.to_gray();
        assert_eq!(gray.bits, 8);
        assert_eq!(
            gray.data,
            pixels.iter().map(|&v| u16::from(v)).collect::<Vec<_>>()
        );
    }

    #[test]
    fn invalid_requests_are_rejected() {
        let ok = [0_u8; 4];
        assert!(write_tiff(0, 2, PixelData::Gray8(&ok), &WriteOptions::default()).is_err());
        assert!(write_tiff(3, 2, PixelData::Gray8(&ok), &WriteOptions::default()).is_err());
        let own = WriteOptions {
            extra_tags: vec![ExtraTag::ascii(256, "x")],
            ..WriteOptions::default()
        };
        assert!(write_tiff(2, 2, PixelData::Gray8(&ok), &own).is_err());
        let twice = WriteOptions {
            extra_tags: vec![ExtraTag::ascii(270, "a"), ExtraTag::ascii(270, "b")],
            ..WriteOptions::default()
        };
        assert!(write_tiff(2, 2, PixelData::Gray8(&ok), &twice).is_err());
        let bad_map = WriteOptions {
            palette: Some(Palette::Custom(vec![0; 10])),
            ..WriteOptions::default()
        };
        assert!(write_tiff(2, 2, PixelData::Gray8(&ok), &bad_map).is_err());
        let zero_rows = WriteOptions {
            rows_per_strip: Some(0),
            ..WriteOptions::default()
        };
        assert!(write_tiff(2, 2, PixelData::Gray8(&ok), &zero_rows).is_err());
    }
}
