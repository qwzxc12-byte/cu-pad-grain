//! 시험 도우미: 장비 정보를 고친 합성 TIFF, 여러 쪽·RGB TIFF 조립기.
#![allow(dead_code)] // 시험 파일마다 쓰는 것이 다르다.

use pg_tiff::fei::TAG_FEI_HELIOS;
use pg_tiff::sample::{SampleCase, SampleSpec, sample_ini, sample_pixels};
use pg_tiff::write::{ExtraTag, Palette, PixelData, WriteOptions, write_tiff};

/// 시험용 작은 예시 구성(256x192, 데이터 바 있음, 8비트 회색 팔레트).
pub fn spec(case: SampleCase) -> SampleSpec {
    SampleSpec {
        case,
        width: 256,
        height: 192,
        ..SampleSpec::default()
    }
}

/// 예시 화소에 장비 정보 텍스트 `ini`(없으면 장비 정보 없음)를 붙여 TIFF를 만든다.
pub fn tiff_with(spec: &SampleSpec, ini: Option<&str>) -> Vec<u8> {
    let spec = spec.normalized();
    let image = sample_pixels(&spec);
    let options = WriteOptions {
        palette: spec.palette.then_some(Palette::GrayRamp),
        extra_tags: ini
            .map(|text| vec![ExtraTag::ascii(TAG_FEI_HELIOS, text)])
            .unwrap_or_default(),
        ..WriteOptions::default()
    };
    if spec.bits == 16 {
        write_tiff(
            spec.width,
            spec.height,
            PixelData::Gray16(&image.data),
            &options,
        )
        .unwrap()
    } else {
        let bytes: Vec<u8> = image.data.iter().map(|&v| v as u8).collect();
        write_tiff(spec.width, spec.height, PixelData::Gray8(&bytes), &options).unwrap()
    }
}

/// 예시 장비 정보를 `edit`으로 고쳐 TIFF를 만든다.
pub fn tiff_edited(spec: &SampleSpec, edit: impl Fn(String) -> String) -> Vec<u8> {
    let ini = edit(sample_ini(spec));
    tiff_with(spec, Some(&ini))
}

/// `key=old\r\n` 줄을 모두 `key=new\r\n`로 바꾼다. 바뀐 줄이 없으면 시험 실패.
pub fn set_value(ini: String, key: &str, old: &str, new: &str) -> String {
    let from = format!("\r\n{key}={old}\r\n");
    assert!(
        ini.contains(&from),
        "예시 장비 정보에 {key}={old} 줄이 없습니다"
    );
    ini.replace(&from, &format!("\r\n{key}={new}\r\n"))
}

/// `key=...` 줄을 모두 지운다.
pub fn remove_key(ini: String, key: &str) -> String {
    let prefix = format!("{key}=");
    ini.split("\r\n")
        .filter(|line| !line.starts_with(&prefix))
        .collect::<Vec<_>>()
        .join("\r\n")
}

/// `[section]` 구역 머리 바로 뒤에 `line`을 넣는다.
pub fn insert_after_section(ini: String, section: &str, line: &str) -> String {
    let head = format!("[{section}]\r\n");
    assert!(
        ini.contains(&head),
        "예시 장비 정보에 [{section}] 구역이 없습니다"
    );
    ini.replacen(&head, &format!("{head}{line}\r\n"), 1)
}

/// 52°를 라디안으로 적은 예시 원문.
pub const TILT_52_RAD: &str = "0.907571211037051";

/// 여러 쪽 시험 TIFF의 쪽 하나.
pub struct PageSpec {
    pub width: u32,
    pub height: u32,
    /// 1(회색) 또는 3(RGB).
    pub samples: u16,
    /// 행 우선 8비트 화소(채널 교차).
    pub data: Vec<u8>,
    /// NewSubfileType(1이면 축소판).
    pub subfile: u32,
    /// 붙일 ASCII 태그(태그 번호, 글자).
    pub ascii: Vec<(u16, String)>,
}

fn entry(out: &mut Vec<u8>, tag: u16, kind: u16, count: u32, value: [u8; 4]) {
    out.extend_from_slice(&tag.to_le_bytes());
    out.extend_from_slice(&kind.to_le_bytes());
    out.extend_from_slice(&count.to_le_bytes());
    out.extend_from_slice(&value);
}

fn short(v: u16) -> [u8; 4] {
    let b = v.to_le_bytes();
    [b[0], b[1], 0, 0]
}

/// 압축 없는 8비트 리틀 엔디안 여러 쪽 TIFF를 만든다(쪽마다 스트립 하나).
pub fn multi_page_tiff(pages: &[PageSpec]) -> Vec<u8> {
    let mut out: Vec<u8> = b"II*\0\0\0\0\0".to_vec();
    let mut next_pointer_at = 4_usize;
    for page in pages {
        // 화소
        if out.len() % 2 == 1 {
            out.push(0);
        }
        let strip_offset = out.len() as u32;
        out.extend_from_slice(&page.data);
        // 항목 밖 값: BitsPerSample(3개), ASCII 태그
        if out.len() % 2 == 1 {
            out.push(0);
        }
        let bits_offset = out.len() as u32;
        out.extend_from_slice(&[8, 0, 8, 0, 8, 0]);
        let mut ascii_offsets = Vec::new();
        for (_, text) in &page.ascii {
            if out.len() % 2 == 1 {
                out.push(0);
            }
            ascii_offsets.push(out.len() as u32);
            out.extend_from_slice(text.as_bytes());
            out.push(0);
        }
        if out.len() % 2 == 1 {
            out.push(0);
        }
        let ifd_offset = out.len() as u32;
        out[next_pointer_at..next_pointer_at + 4].copy_from_slice(&ifd_offset.to_le_bytes());

        let mut entries: Vec<(u16, u16, u32, [u8; 4])> = vec![
            (254, 4, 1, page.subfile.to_le_bytes()),
            (256, 4, 1, page.width.to_le_bytes()),
            (257, 4, 1, page.height.to_le_bytes()),
            if page.samples == 3 {
                (258, 3, 3, bits_offset.to_le_bytes())
            } else {
                (258, 3, 1, short(8))
            },
            (259, 3, 1, short(1)),
            (262, 3, 1, short(if page.samples == 3 { 2 } else { 1 })),
            (273, 4, 1, strip_offset.to_le_bytes()),
            (277, 3, 1, short(page.samples)),
            (278, 4, 1, page.height.to_le_bytes()),
            (279, 4, 1, (page.data.len() as u32).to_le_bytes()),
            (284, 3, 1, short(1)),
        ];
        for ((tag, text), offset) in page.ascii.iter().zip(&ascii_offsets) {
            entries.push((*tag, 2, text.len() as u32 + 1, offset.to_le_bytes()));
        }
        entries.sort_by_key(|e| e.0);
        out.extend_from_slice(&(entries.len() as u16).to_le_bytes());
        for (tag, kind, count, value) in entries {
            entry(&mut out, tag, kind, count, value);
        }
        next_pointer_at = out.len();
        out.extend_from_slice(&[0, 0, 0, 0]);
    }
    out
}

/// 결정적인 화소 패턴.
pub fn pattern(width: u32, height: u32, samples: u16, seed: u32) -> Vec<u8> {
    let n = width as usize * height as usize * samples as usize;
    let mut state = seed.wrapping_mul(2_654_435_761).wrapping_add(12345);
    (0..n)
        .map(|_| {
            state = state.wrapping_mul(1_103_515_245).wrapping_add(12345);
            (state >> 16) as u8
        })
        .collect()
}

/// 예시 구성의 CASE를 바꾼 사본.
pub fn with_case(spec: &SampleSpec, case: SampleCase) -> SampleSpec {
    SampleSpec { case, ..*spec }
}
