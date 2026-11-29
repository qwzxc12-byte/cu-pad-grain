//! TIFF·BigTIFF 구조 읽기: 머리말, IFD 연결, 항목(태그)과 값, 쪽(Page) 모델.
//!
//! 화소는 여기서 읽지 않는다([`crate::decode`]). 입력은 파일 전체 바이트이며, 어떤 바이트열에도
//! panic하지 않고 입력 길이에 비례하는 수준의 메모리만 쓴다.
//!
//! 실패 규칙: 머리말이 틀렸거나 첫 IFD를 읽을 수 없을 때만 `Err`다. 태그 하나가 잘못됐으면 그 항목의
//! `problem`과 [`TiffFile::warnings`]에 한국어로 남기고 계속 읽는다. 뒤쪽 IFD가 깨졌으면 앞에서 읽은
//! 쪽까지 돌려주고 경고한다.

use std::collections::BTreeSet;

use crate::error::TiffError;
use crate::tags;
use crate::text::{self, DecodedText};

/// 따라가는 IFD(쪽과 자식 IFD를 합쳐)의 최대 개수.
pub const MAX_IFDS: usize = 1024;
/// IFD 하나의 최대 항목 수.
pub const MAX_ENTRIES_PER_IFD: u64 = 8192;
/// 숫자 배열 태그 하나에서 읽는 최대 값 개수.
pub const MAX_NUMBERS_PER_TAG: u64 = 65_536;
/// 바이트·텍스트 태그 하나에서 읽는 최대 길이(16MiB).
pub const MAX_BYTES_PER_TAG: u64 = 16 * 1024 * 1024;
/// 파일 하나에서 읽는 바이트·텍스트 값의 합계 한도(64MiB).
pub const MAX_BYTES_PER_FILE: u64 = 64 * 1024 * 1024;
/// 자식 IFD(SubIFD, EXIF 등)를 따라 내려가는 최대 깊이.
pub const MAX_CHILD_DEPTH: usize = 3;
/// 태그 하나가 가리키는 자식 IFD 가운데 읽는 최대 개수.
pub const MAX_CHILDREN_PER_TAG: usize = 32;
/// 기록하는 경고 문장의 최대 개수. 넘으면 생략한 건수만 적는다.
pub const MAX_WARNINGS: usize = 200;
/// 그 가운데 항목(태그) 하나에 대한 경고가 차지할 수 있는 최대 개수.
///
/// 나머지 자리는 IFD 연결·쪽 선택 같은 구조 경고 몫이다. 깨진 태그가 수천 개인 파일에서도 "뒤쪽 IFD를
/// 읽지 못했다" 같은 경고가 밀려나지 않게 하려는 것이다. 항목의 문제는 경고에서 빠져도 [`Entry::problem`]에 남는다.
pub const MAX_ENTRY_WARNINGS: usize = 150;

/// 구조 읽기의 한도. [`Limits::default`]가 위 상수들이다. 시험에서 작은 값으로 바꿔 쓸 수 있다.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Limits {
    /// 따라가는 IFD의 최대 개수.
    pub max_ifds: usize,
    /// IFD 하나의 최대 항목 수.
    pub max_entries_per_ifd: u64,
    /// 숫자 배열 태그 하나에서 읽는 최대 값 개수.
    pub max_numbers_per_tag: u64,
    /// 바이트·텍스트 태그 하나에서 읽는 최대 길이.
    pub max_bytes_per_tag: u64,
    /// 파일 하나에서 읽는 바이트·텍스트 값의 합계 한도.
    pub max_bytes_per_file: u64,
}

impl Default for Limits {
    fn default() -> Self {
        Limits {
            max_ifds: MAX_IFDS,
            max_entries_per_ifd: MAX_ENTRIES_PER_IFD,
            max_numbers_per_tag: MAX_NUMBERS_PER_TAG,
            max_bytes_per_tag: MAX_BYTES_PER_TAG,
            max_bytes_per_file: MAX_BYTES_PER_FILE,
        }
    }
}

/// 바이트 순서.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ByteOrder {
    /// 리틀 엔디안("II").
    Little,
    /// 빅 엔디안("MM").
    Big,
}

impl ByteOrder {
    /// 머리말의 두 글자("II" 또는 "MM").
    pub fn mark(self) -> &'static str {
        match self {
            ByteOrder::Little => "II",
            ByteOrder::Big => "MM",
        }
    }
}

/// IFD가 어디에 달려 있는지.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum IfdKind {
    /// 머리말에서 이어지는 최상위 쪽.
    Main,
    /// SubIFDs(태그 330)가 가리키는 자식.
    SubIfd,
    /// ExifIFD(태그 34665)가 가리키는 자식.
    Exif,
    /// GPSInfoIFD(태그 34853)가 가리키는 자식.
    Gps,
    /// InteroperabilityIFD(태그 40965)가 가리키는 자식.
    Interop,
}

/// 항목의 해석값.
#[derive(Debug, Clone, PartialEq)]
pub enum Value {
    /// 값을 읽지 못했다(형식을 모르거나, 위치가 파일 밖이거나, 한도를 넘었다).
    Unreadable,
    /// BYTE, UNDEFINED의 원문 바이트.
    Bytes(Vec<u8>),
    /// ASCII의 원문 바이트(NUL 포함). 글자로 읽으려면 [`Entry::text`]를 쓴다.
    Ascii(Vec<u8>),
    /// SHORT, LONG, IFD, LONG8, IFD8.
    Unsigned(Vec<u64>),
    /// SBYTE, SSHORT, SLONG, SLONG8.
    Signed(Vec<i64>),
    /// RATIONAL (분자, 분모).
    Rational(Vec<(u32, u32)>),
    /// SRATIONAL (분자, 분모).
    SRational(Vec<(i32, i32)>),
    /// FLOAT, DOUBLE.
    Float(Vec<f64>),
}

impl Value {
    /// 읽어 낸 값의 개수(바이트·글자는 바이트 수).
    pub fn len(&self) -> usize {
        match self {
            Value::Unreadable => 0,
            Value::Bytes(v) | Value::Ascii(v) => v.len(),
            Value::Unsigned(v) => v.len(),
            Value::Signed(v) => v.len(),
            Value::Rational(v) => v.len(),
            Value::SRational(v) => v.len(),
            Value::Float(v) => v.len(),
        }
    }

    /// 읽어 낸 값이 없는지.
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }
}

/// IFD 항목 하나(태그 하나).
#[derive(Debug, Clone, PartialEq)]
pub struct Entry {
    /// 태그 번호.
    pub tag: u16,
    /// 태그 이름. 모르는 태그는 "알 수 없음".
    pub name: &'static str,
    /// 값 형식 번호(1=BYTE … 18=IFD8).
    pub field_type: u16,
    /// 값 형식 이름. 모르는 형식은 "알 수 없음".
    pub type_name: &'static str,
    /// 파일에 적힌 값 개수.
    pub count: u64,
    /// 값 바이트가 놓인 파일 위치. 값이 항목 안에 들어 있으면 그 칸의 위치다.
    pub value_offset: u64,
    /// 값이 항목 안(4바이트, BigTIFF는 8바이트 칸)에 들어 있는지.
    pub inline: bool,
    /// 해석값. 큰 배열은 한도까지만 들어 있다.
    pub value: Value,
    /// 한도 때문에, 또는 파일이 모자라 값의 일부만(또는 전혀) 읽지 못했는지.
    pub truncated: bool,
    /// 이 항목을 읽으며 생긴 문제(한국어). 없으면 `None`.
    pub problem: Option<String>,
}

impl Entry {
    /// 첫 값을 부호 없는 정수로. SHORT·LONG·LONG8과, 관대하게 BYTE·음이 아닌 부호 있는 값도 받는다.
    pub fn first_u64(&self) -> Option<u64> {
        match &self.value {
            Value::Unsigned(v) => v.first().copied(),
            Value::Signed(v) => v.first().and_then(|&x| u64::try_from(x).ok()),
            Value::Bytes(v) if self.field_type == 1 => v.first().map(|&b| u64::from(b)),
            _ => None,
        }
    }

    /// 읽어 낸 값 전부를 부호 없는 정수로(한도까지만 들어 있다).
    pub fn unsigned_values(&self) -> Vec<u64> {
        match &self.value {
            Value::Unsigned(v) => v.clone(),
            Value::Signed(v) => v.iter().filter_map(|&x| u64::try_from(x).ok()).collect(),
            Value::Bytes(v) if self.field_type == 1 => v.iter().map(|&b| u64::from(b)).collect(),
            _ => Vec::new(),
        }
    }

    /// 첫 값을 실수로(RATIONAL은 분자/분모. 분모가 0이면 `None`).
    pub fn first_f64(&self) -> Option<f64> {
        match &self.value {
            Value::Rational(v) => v
                .first()
                .filter(|r| r.1 != 0)
                .map(|r| f64::from(r.0) / f64::from(r.1)),
            Value::SRational(v) => v
                .first()
                .filter(|r| r.1 != 0)
                .map(|r| f64::from(r.0) / f64::from(r.1)),
            Value::Float(v) => v.first().copied(),
            Value::Unsigned(v) => v.first().map(|&x| x as f64),
            Value::Signed(v) => v.first().map(|&x| x as f64),
            _ => None,
        }
    }

    /// 값의 원문 바이트(ASCII, BYTE, UNDEFINED만).
    pub fn bytes(&self) -> Option<&[u8]> {
        match &self.value {
            Value::Bytes(v) | Value::Ascii(v) => Some(v),
            _ => None,
        }
    }

    /// 값을 텍스트로 읽는다(ASCII, BYTE, UNDEFINED만). 읽은 인코딩과 바꾼 글자 수가 함께 온다.
    pub fn text(&self) -> Option<DecodedText> {
        self.bytes().map(text::decode_text)
    }

    /// 화면에 보일 짧은 값 요약. `max_chars`글자를 넘으면 "…"로 줄인다.
    pub fn value_preview(&self, max_chars: usize) -> String {
        let full = match &self.value {
            Value::Unreadable => "(읽지 못함)".to_string(),
            Value::Ascii(bytes) => one_line(&text::decode_text(bytes).text),
            Value::Bytes(bytes) => {
                let decoded = text::decode_text(bytes);
                if text::looks_readable(&decoded) {
                    one_line(&decoded.text)
                } else {
                    let shown: Vec<String> =
                        bytes.iter().take(16).map(|b| format!("{b:02X}")).collect();
                    let more = if bytes.len() > 16 { " …" } else { "" };
                    format!("바이트 {}개: {}{more}", self.count, shown.join(" "))
                }
            }
            Value::Unsigned(v) => join_numbers(v.iter().map(u64::to_string), self.count),
            Value::Signed(v) => join_numbers(v.iter().map(i64::to_string), self.count),
            Value::Rational(v) => join_numbers(
                v.iter().map(|r| ratio_text(f64::from(r.0), f64::from(r.1))),
                self.count,
            ),
            Value::SRational(v) => join_numbers(
                v.iter().map(|r| ratio_text(f64::from(r.0), f64::from(r.1))),
                self.count,
            ),
            Value::Float(v) => join_numbers(v.iter().map(f64::to_string), self.count),
        };
        clip_chars(&full, max_chars)
    }
}

fn one_line(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut last_break = false;
    for c in text.chars() {
        if c == '\r' || c == '\n' {
            if !last_break {
                out.push_str(" ⏎ ");
            }
            last_break = true;
        } else {
            out.push(c);
            last_break = false;
        }
    }
    out
}

fn ratio_text(numerator: f64, denominator: f64) -> String {
    if denominator == 0.0 {
        format!("{numerator}/0")
    } else {
        format!("{numerator}/{denominator} (={})", numerator / denominator)
    }
}

/// 숫자 요약: 앞에서 12개까지만 잇고, 더 있으면 전체 개수를 적는다.
fn join_numbers(items: impl Iterator<Item = String>, count: u64) -> String {
    const SHOWN: usize = 12;
    let shown: Vec<String> = items.take(SHOWN).collect();
    let mut out = shown.join(", ");
    if count > shown.len() as u64 {
        out.push_str(&format!(" … (전체 {count}개)"));
    }
    out
}

fn clip_chars(text: &str, max_chars: usize) -> String {
    if text.chars().count() <= max_chars {
        return text.to_string();
    }
    let mut out: String = text.chars().take(max_chars).collect();
    out.push('…');
    out
}

/// 스트립·타일 배치.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ChunkLayout {
    /// 화소 위치 태그(StripOffsets, TileOffsets)가 없다.
    None,
    /// 스트립. `count`는 StripOffsets에 적힌 개수.
    Strips {
        /// StripOffsets의 개수.
        count: u64,
    },
    /// 타일. `count`는 TileOffsets에 적힌 개수.
    Tiles {
        /// 타일 폭(화소).
        tile_width: u64,
        /// 타일 높이(화소).
        tile_length: u64,
        /// TileOffsets의 개수.
        count: u64,
    },
}

/// IFD 하나와 거기서 읽은 영상 정보. 최상위 쪽과 자식 IFD에 같은 형식을 쓴다.
#[derive(Debug, Clone, PartialEq)]
pub struct Page {
    /// 최상위 쪽 번호(0부터). 자식 IFD는 자기가 속한 최상위 쪽의 번호다.
    pub index: usize,
    /// 어디에 달린 IFD인지.
    pub kind: IfdKind,
    /// 화면·경고에 쓰는 이름. 예: "1쪽", "1쪽의 EXIF IFD".
    pub label: String,
    /// 이 IFD의 파일 위치.
    pub offset: u64,
    /// 다음 IFD 위치(없으면 0).
    pub next_offset: u64,
    /// 모든 항목. 파일에 적힌 순서다.
    pub entries: Vec<Entry>,
    /// 자식 IFD(SubIFD, EXIF, GPS, Interoperability).
    pub children: Vec<Page>,

    /// ImageWidth(256).
    pub width: Option<u64>,
    /// ImageLength(257).
    pub height: Option<u64>,
    /// BitsPerSample(258) 전부. 태그가 없으면 빈 벡터(TIFF 기본값은 1비트).
    pub bits_per_sample: Vec<u16>,
    /// SamplesPerPixel(277). 없으면 1.
    pub samples_per_pixel: u16,
    /// SampleFormat(339) 전부. 없으면 빈 벡터(기본값은 부호 없는 정수 1).
    pub sample_format: Vec<u16>,
    /// Compression(259). 없으면 1(압축 없음).
    pub compression: u16,
    /// PhotometricInterpretation(262).
    pub photometric: Option<u16>,
    /// PlanarConfiguration(284). 없으면 1.
    pub planar_config: u16,
    /// Predictor(317). 없으면 1.
    pub predictor: u16,
    /// RowsPerStrip(278). 없으면 `None`(스트립 하나가 영상 전체).
    pub rows_per_strip: Option<u64>,
    /// 스트립·타일 배치.
    pub layout: ChunkLayout,
    /// FillOrder(266). 없으면 1.
    pub fill_order: u16,
    /// Orientation(274). 없으면 1.
    pub orientation: u16,
    /// ExtraSamples(338) 전부.
    pub extra_samples: Vec<u16>,
    /// NewSubfileType(254).
    pub new_subfile_type: Option<u64>,
    /// SubfileType(255).
    pub subfile_type: Option<u64>,
    /// 축소판인지(NewSubfileType 비트 0 또는 SubfileType 2).
    pub is_thumbnail: bool,
    /// XResolution(282).
    pub x_resolution: Option<f64>,
    /// YResolution(283).
    pub y_resolution: Option<f64>,
    /// ResolutionUnit(296). 없으면 `None`(TIFF 기본값은 2=인치).
    pub resolution_unit: Option<u16>,
    /// ColorMap(320)이 있는지.
    pub has_color_map: bool,
    /// ColorMap의 모든 항목이 r=g=b(회색)인지. ColorMap이 없거나 읽을 수 없으면 `None`.
    pub color_map_is_gray: Option<bool>,
}

impl Page {
    fn empty(index: usize, kind: IfdKind, label: String, offset: u64) -> Page {
        Page {
            index,
            kind,
            label,
            offset,
            next_offset: 0,
            entries: Vec::new(),
            children: Vec::new(),
            width: None,
            height: None,
            bits_per_sample: Vec::new(),
            samples_per_pixel: 1,
            sample_format: Vec::new(),
            compression: 1,
            photometric: None,
            planar_config: 1,
            predictor: 1,
            rows_per_strip: None,
            layout: ChunkLayout::None,
            fill_order: 1,
            orientation: 1,
            extra_samples: Vec::new(),
            new_subfile_type: None,
            subfile_type: None,
            is_thumbnail: false,
            x_resolution: None,
            y_resolution: None,
            resolution_unit: None,
            has_color_map: false,
            color_map_is_gray: None,
        }
    }

    /// 태그 번호로 항목을 찾는다(같은 태그가 여러 번 나오면 첫 번째).
    pub fn entry(&self, tag: u16) -> Option<&Entry> {
        self.entries.iter().find(|e| e.tag == tag)
    }

    /// 폭과 높이가 모두 적혀 있는지(영상이 있는 IFD인지).
    pub fn has_image(&self) -> bool {
        self.width.is_some() && self.height.is_some()
    }

    /// 화소 수(폭×높이). 폭이나 높이가 없거나 곱이 넘치면 `None`.
    pub fn pixel_count(&self) -> Option<u64> {
        self.width?.checked_mul(self.height?)
    }

    /// 압축 방식의 사람이 읽을 이름.
    pub fn compression_name(&self) -> String {
        tags::compression_name(self.compression)
    }

    /// 색 구성의 사람이 읽을 이름. 태그가 없으면 "색 구성 미기록".
    pub fn photometric_name(&self) -> String {
        match self.photometric {
            Some(code) => tags::photometric_name(code),
            None => "색 구성 미기록".to_string(),
        }
    }

    /// 옮겨 적기 좋은 한 줄 요약. 예: "3072x2188 · 8비트 · 팔레트(회색) · 압축 없음 · 스트립 1개".
    pub fn summary(&self) -> String {
        let size = match (self.width, self.height) {
            (Some(w), Some(h)) => format!("{w}x{h}"),
            _ => "크기 미기록".to_string(),
        };
        let bits = match self.bits_per_sample.as_slice() {
            [] => "비트 수 미기록".to_string(),
            [first, rest @ ..] if rest.iter().all(|b| b == first) => {
                if self.samples_per_pixel > 1 {
                    format!("{first}비트x{}", self.samples_per_pixel)
                } else {
                    format!("{first}비트")
                }
            }
            all => {
                let parts: Vec<String> = all.iter().take(8).map(u16::to_string).collect();
                format!("{}비트", parts.join("/"))
            }
        };
        let color = match self.photometric {
            None => "색 구성 미기록".to_string(),
            Some(0) => "회색(WhiteIsZero)".to_string(),
            Some(1) => "회색".to_string(),
            Some(2) => "RGB".to_string(),
            Some(3) => match self.color_map_is_gray {
                Some(true) => "팔레트(회색)".to_string(),
                Some(false) => "팔레트(색)".to_string(),
                None => "팔레트".to_string(),
            },
            Some(code) => tags::photometric_name(code),
        };
        let chunks = match self.layout {
            ChunkLayout::None => "화소 위치 미기록".to_string(),
            ChunkLayout::Strips { count } => format!("스트립 {count}개"),
            ChunkLayout::Tiles {
                tile_width,
                tile_length,
                count,
            } => format!("타일 {count}개({tile_width}x{tile_length})"),
        };
        let mut line = format!(
            "{size} · {bits} · {color} · {} · {chunks}",
            self.compression_name()
        );
        if self.is_thumbnail {
            line.push_str(" · 축소판");
        }
        line
    }
}

/// 읽어 낸 TIFF 구조.
#[derive(Debug, Clone, PartialEq)]
pub struct TiffFile {
    /// 바이트 순서.
    pub byte_order: ByteOrder,
    /// BigTIFF(버전 43)인지.
    pub big_tiff: bool,
    /// 입력 길이(바이트).
    pub file_len: u64,
    /// 최상위 쪽. 파일에 연결된 순서다.
    pub pages: Vec<Page>,
    /// 분석할 주 영상의 쪽 번호. [`TiffFile::main_page_index`]와 같다.
    pub main_page: usize,
    /// 읽으며 남긴 경고(한국어).
    pub warnings: Vec<String>,
}

impl TiffFile {
    /// "TIFF" 또는 "BigTIFF".
    pub fn format_name(&self) -> &'static str {
        if self.big_tiff { "BigTIFF" } else { "TIFF" }
    }

    /// 분석할 주 영상: 축소판이 아닌 첫 최상위 쪽.
    ///
    /// 폭과 높이가 있는 쪽 가운데서 고른다. 전부 축소판이면 화소 수가 가장 큰 쪽을 고르고,
    /// 영상이 있는 쪽이 하나도 없으면 0을 돌려준다(두 경우 모두 `warnings`에 적혀 있다).
    pub fn main_page_index(&self) -> usize {
        self.main_page
    }

    /// 주 영상의 쪽.
    pub fn main(&self) -> Option<&Page> {
        self.pages.get(self.main_page)
    }

    /// 옮겨 적기 좋은 한 줄 요약.
    /// 예: "TIFF(II) 1쪽 · 3072x2188 · 8비트 · 팔레트(회색) · 압축 없음 · 스트립 1개".
    pub fn structure_line(&self) -> String {
        let mut line = format!(
            "{}({}) {}쪽",
            self.format_name(),
            self.byte_order.mark(),
            self.pages.len()
        );
        if self.pages.len() > 1 {
            line.push_str(&format!("(주 영상 {}쪽째)", self.main_page + 1));
        }
        if let Some(page) = self.main() {
            line.push_str(" · ");
            line.push_str(&page.summary());
        }
        line
    }

    /// 최상위 쪽과 그 자식 IFD를 모두 깊이 우선 순서로 돌려준다.
    pub fn all_ifds(&self) -> Vec<&Page> {
        fn walk<'a>(page: &'a Page, out: &mut Vec<&'a Page>) {
            out.push(page);
            for child in &page.children {
                walk(child, out);
            }
        }
        let mut out = Vec::new();
        for page in &self.pages {
            walk(page, &mut out);
        }
        out
    }
}

/// 파일 바이트를 엔디안에 맞춰 읽는 도우미. 범위를 벗어나면 `None`.
#[derive(Clone, Copy)]
pub(crate) struct Reader<'a> {
    pub bytes: &'a [u8],
    pub little: bool,
}

impl<'a> Reader<'a> {
    /// 파일 길이(바이트).
    pub fn size(&self) -> u64 {
        self.bytes.len() as u64
    }

    pub fn slice(&self, offset: u64, len: u64) -> Option<&'a [u8]> {
        let end = offset.checked_add(len)?;
        let start = usize::try_from(offset).ok()?;
        let end = usize::try_from(end).ok()?;
        self.bytes.get(start..end)
    }

    pub fn u16(&self, offset: u64) -> Option<u16> {
        let b: [u8; 2] = self.slice(offset, 2)?.try_into().ok()?;
        Some(u16_from(b, self.little))
    }

    pub fn u32(&self, offset: u64) -> Option<u32> {
        let b: [u8; 4] = self.slice(offset, 4)?.try_into().ok()?;
        Some(u32_from(b, self.little))
    }

    pub fn u64(&self, offset: u64) -> Option<u64> {
        let b: [u8; 8] = self.slice(offset, 8)?.try_into().ok()?;
        Some(u64_from(b, self.little))
    }
}

fn u16_from(b: [u8; 2], little: bool) -> u16 {
    if little {
        u16::from_le_bytes(b)
    } else {
        u16::from_be_bytes(b)
    }
}

fn u32_from(b: [u8; 4], little: bool) -> u32 {
    if little {
        u32::from_le_bytes(b)
    } else {
        u32::from_be_bytes(b)
    }
}

fn u64_from(b: [u8; 8], little: bool) -> u64 {
    if little {
        u64::from_le_bytes(b)
    } else {
        u64::from_be_bytes(b)
    }
}

/// 8바이트를 앞 4바이트와 뒤 4바이트로 나눈다(RATIONAL의 분자와 분모).
fn halves(b: [u8; 8]) -> ([u8; 4], [u8; 4]) {
    ([b[0], b[1], b[2], b[3]], [b[4], b[5], b[6], b[7]])
}

/// 부호 없는 정수 배열 태그(StripOffsets, ColorMap 등)를 파일에서 바로 읽는 창.
///
/// 구조 읽기는 큰 배열을 한도까지만 담아 두므로, 화소 디코드처럼 배열 전체가 필요한 곳에서는
/// 이 창으로 할당 없이 원소를 하나씩 읽는다.
#[derive(Clone, Copy)]
pub(crate) struct UArray<'a> {
    reader: Reader<'a>,
    offset: u64,
    size: u64,
    /// 원소 개수.
    pub count: u64,
}

impl<'a> UArray<'a> {
    /// 항목이 정수 배열이고 값 전체가 파일 안에 있을 때만 만든다. 아니면 한국어 사유.
    pub fn from_entry(reader: Reader<'a>, entry: &Entry) -> Result<UArray<'a>, String> {
        let size = match entry.field_type {
            1 => 1,
            3 => 2,
            4 | 13 => 4,
            16 | 18 => 8,
            other => {
                return Err(format!(
                    "태그 {}({})의 값 형식이 정수 배열이 아닙니다(형식 {} {}).",
                    entry.tag,
                    entry.name,
                    other,
                    tags::type_name(other)
                ));
            }
        };
        let total = entry.count.checked_mul(size);
        let in_file = total
            .and_then(|t| entry.value_offset.checked_add(t))
            .is_some_and(|end| end <= reader.size());
        if !in_file {
            return Err(format!(
                "태그 {}({})의 값이 파일 범위를 벗어납니다(위치 {}, 개수 {}, 파일 길이 {}바이트).",
                entry.tag,
                entry.name,
                entry.value_offset,
                entry.count,
                reader.size()
            ));
        }
        Ok(UArray {
            reader,
            offset: entry.value_offset,
            size,
            count: entry.count,
        })
    }

    /// `index`번째 원소. 범위를 벗어나면 `None`.
    pub fn get(&self, index: u64) -> Option<u64> {
        if index >= self.count {
            return None;
        }
        let pos = self.offset.checked_add(index.checked_mul(self.size)?)?;
        match self.size {
            1 => self.reader.slice(pos, 1).map(|b| u64::from(b[0])),
            2 => self.reader.u16(pos).map(u64::from),
            4 => self.reader.u32(pos).map(u64::from),
            _ => self.reader.u64(pos),
        }
    }
}

/// 파일 전체 바이트에서 TIFF 구조를 읽는다. 한도는 [`Limits::default`].
pub fn parse(bytes: &[u8]) -> Result<TiffFile, TiffError> {
    parse_with_limits(bytes, &Limits::default())
}

/// 한도를 지정해 TIFF 구조를 읽는다.
pub fn parse_with_limits(bytes: &[u8], limits: &Limits) -> Result<TiffFile, TiffError> {
    let header = read_header(bytes)?;
    let reader = Reader {
        bytes,
        little: header.order == ByteOrder::Little,
    };
    let file_len = reader.size();
    let mut ctx = Ctx {
        reader,
        big: header.big,
        limits: *limits,
        warnings: Vec::new(),
        entry_warnings: 0,
        dropped_warnings: 0,
        seen: BTreeSet::new(),
        ifd_count: 0,
        // 정상 파일에서는 IFD끼리, 값끼리 겹치지 않는다. 겹치게 만든 파일이 입력 길이를 훨씬 넘는
        // 메모리를 쓰게 하지 못하도록 합계에 파일 길이에 비례하는 한도를 둔다.
        entry_budget: file_len,
        value_budget: file_len.saturating_mul(4),
        text_budget: limits.max_bytes_per_file,
    };

    if header.first_ifd == 0 {
        return Err(TiffError::Structure(
            "첫 IFD 위치가 0입니다. 이 파일에는 영상 디렉터리가 없습니다.".to_string(),
        ));
    }

    let mut pages: Vec<Page> = Vec::new();
    let mut offset = header.first_ifd;
    while offset != 0 {
        let number = pages.len() + 1;
        if ctx.ifd_count >= ctx.limits.max_ifds {
            ctx.warn(format!(
                "IFD가 한도 {}개를 넘어 {}쪽까지만 읽었습니다.",
                ctx.limits.max_ifds,
                pages.len()
            ));
            break;
        }
        if ctx.seen.contains(&offset) {
            ctx.warn(format!(
                "IFD 연결이 순환합니다: {number}번째 IFD 위치 {offset}은(는) 이미 읽은 곳입니다. {}쪽까지만 읽었습니다.",
                pages.len()
            ));
            break;
        }
        match ctx.read_ifd(offset, pages.len(), IfdKind::Main, format!("{number}쪽"), 0) {
            Ok(page) => {
                offset = page.next_offset;
                pages.push(page);
            }
            Err(why) => {
                if pages.is_empty() {
                    return Err(TiffError::Structure(format!(
                        "첫 IFD를 읽을 수 없습니다: {why}"
                    )));
                }
                ctx.warn(format!(
                    "{number}번째 IFD를 읽을 수 없어 앞의 {}쪽까지만 읽었습니다: {why}",
                    pages.len()
                ));
                break;
            }
        }
    }

    let main_page = choose_main_page(&pages, &mut ctx);
    let mut warnings = ctx.warnings;
    if ctx.dropped_warnings > 0 {
        warnings.push(format!(
            "그 밖의 경고 {}건은 생략했습니다.",
            ctx.dropped_warnings
        ));
    }
    Ok(TiffFile {
        byte_order: header.order,
        big_tiff: header.big,
        file_len,
        pages,
        main_page,
        warnings,
    })
}

struct Header {
    order: ByteOrder,
    big: bool,
    first_ifd: u64,
}

fn read_header(bytes: &[u8]) -> Result<Header, TiffError> {
    if bytes.is_empty() {
        return Err(TiffError::NotTiff("빈 파일입니다(0바이트).".to_string()));
    }
    let order = match bytes.get(..2) {
        Some(b"II") => ByteOrder::Little,
        Some(b"MM") => ByteOrder::Big,
        _ => return Err(TiffError::NotTiff(not_tiff_message(bytes))),
    };
    if bytes.len() < 8 {
        return Err(TiffError::NotTiff(format!(
            "파일이 너무 짧습니다({}바이트). TIFF 머리말은 8바이트입니다.",
            bytes.len()
        )));
    }
    let reader = Reader {
        bytes,
        little: order == ByteOrder::Little,
    };
    let version = reader.u16(2).unwrap_or(0);
    match version {
        42 => Ok(Header {
            order,
            big: false,
            first_ifd: u64::from(reader.u32(4).unwrap_or(0)),
        }),
        43 => {
            let (Some(offset_size), Some(reserved), Some(first_ifd)) =
                (reader.u16(4), reader.u16(6), reader.u64(8))
            else {
                return Err(TiffError::NotTiff(format!(
                    "BigTIFF 머리말이 잘렸습니다(파일 {}바이트, 머리말 16바이트).",
                    bytes.len()
                )));
            };
            if offset_size != 8 || reserved != 0 {
                return Err(TiffError::NotTiff(format!(
                    "BigTIFF 머리말이 올바르지 않습니다(위치 크기 {offset_size}, 예약 값 {reserved}. 8과 0이어야 합니다)."
                )));
            }
            Ok(Header {
                order,
                big: true,
                first_ifd,
            })
        }
        other => Err(TiffError::NotTiff(format!(
            "TIFF 버전 번호가 42(TIFF)나 43(BigTIFF)이 아닙니다(읽은 값 {other})."
        ))),
    }
}

/// TIFF가 아닌 파일에 대한 안내. 흔한 다른 형식이면 그 이름을 알려 준다.
fn not_tiff_message(bytes: &[u8]) -> String {
    let known: &[(&[u8], &str)] = &[
        (b"\x89PNG", "PNG 영상"),
        (b"\xFF\xD8\xFF", "JPEG 영상"),
        (b"BM", "BMP 영상"),
        (b"GIF8", "GIF 영상"),
        (b"%PDF", "PDF 문서"),
        (b"PK\x03\x04", "ZIP 압축 파일(또는 Office 문서)"),
        (b"<?xml", "XML 문서"),
        (b"<", "XML/HTML 문서"),
    ];
    for (signature, name) in known {
        if bytes.starts_with(signature) {
            return format!(
                "TIFF 파일이 아닙니다. 내용이 {name}입니다(확장자만 .tif일 수 있습니다). 장비에서 저장한 원본 TIFF를 넣어 주세요."
            );
        }
    }
    let head: Vec<String> = bytes.iter().take(4).map(|b| format!("{b:02X}")).collect();
    format!(
        "TIFF 파일이 아닙니다. 파일이 'II'나 'MM'으로 시작하지 않습니다(첫 바이트: {}).",
        head.join(" ")
    )
}

struct Ctx<'a> {
    reader: Reader<'a>,
    big: bool,
    limits: Limits,
    warnings: Vec<String>,
    /// `warnings` 가운데 항목(태그) 경고의 수.
    entry_warnings: usize,
    dropped_warnings: usize,
    /// 이미 읽은 IFD 위치(순환·중복 감지). 순서가 결과에 영향을 주지 않는 용도다.
    seen: BTreeSet<u64>,
    ifd_count: usize,
    /// 남은 IFD 항목 바이트 합계 한도.
    entry_budget: u64,
    /// 남은 "항목 밖 값" 바이트 합계 한도.
    value_budget: u64,
    /// 남은 바이트·텍스트 값 합계 한도.
    text_budget: u64,
}

impl Ctx<'_> {
    /// 구조 경고(IFD 연결, 쪽 선택 등)를 남긴다. 항목 경고와 따로 센다.
    fn warn(&mut self, message: String) {
        let structural = self.warnings.len() - self.entry_warnings;
        if structural < MAX_WARNINGS - MAX_ENTRY_WARNINGS {
            self.warnings.push(message);
        } else {
            self.dropped_warnings += 1;
        }
    }

    /// 항목(태그) 하나에 대한 경고를 남긴다.
    fn warn_entry(&mut self, message: String) {
        if self.entry_warnings < MAX_ENTRY_WARNINGS {
            self.warnings.push(message);
            self.entry_warnings += 1;
        } else {
            self.dropped_warnings += 1;
        }
    }

    /// IFD 하나를 읽는다. 읽을 수 없으면 한국어 사유를 돌려준다.
    fn read_ifd(
        &mut self,
        offset: u64,
        index: usize,
        kind: IfdKind,
        label: String,
        depth: usize,
    ) -> Result<Page, String> {
        let reader = self.reader;
        let file_len = reader.size();
        self.seen.insert(offset);
        self.ifd_count += 1;

        let (count, table_start, entry_size) = if self.big {
            (reader.u64(offset), offset.checked_add(8), 20_u64)
        } else {
            (
                reader.u16(offset).map(u64::from),
                offset.checked_add(2),
                12_u64,
            )
        };
        let (Some(count), Some(table_start)) = (count, table_start) else {
            return Err(format!(
                "IFD 위치 {offset}이(가) 파일 범위를 벗어납니다(파일 길이 {file_len}바이트)."
            ));
        };
        if count > self.limits.max_entries_per_ifd {
            return Err(format!(
                "IFD(위치 {offset})의 항목 수 {count}개가 한도 {}개를 넘습니다.",
                self.limits.max_entries_per_ifd
            ));
        }
        let fits = file_len.saturating_sub(table_start) / entry_size;
        let readable = count.min(fits);
        if readable == 0 && count > 0 {
            return Err(format!(
                "IFD(위치 {offset})의 항목 {count}개가 파일 끝을 넘어갑니다(파일 길이 {file_len}바이트)."
            ));
        }
        let table_bytes = readable * entry_size;
        if table_bytes > self.entry_budget {
            return Err(format!(
                "IFD 항목의 합계가 파일 크기를 넘습니다(IFD가 서로 겹쳐 있음). 위치 {offset}의 IFD는 읽지 않았습니다."
            ));
        }
        self.entry_budget -= table_bytes;

        let mut page = Page::empty(index, kind, label, offset);
        if count == 0 {
            self.warn(format!("{}: 항목이 하나도 없는 IFD입니다.", page.label));
        }
        if readable < count {
            self.warn(format!(
                "{}: IFD가 파일 끝에서 잘려 항목 {count}개 중 {readable}개만 읽었습니다.",
                page.label
            ));
        }
        page.entries.reserve_exact(readable as usize);
        for i in 0..readable {
            let pos = table_start + i * entry_size;
            let entry = self.read_entry(pos, &page.label);
            page.entries.push(entry);
        }
        if readable == count {
            let next_pos = table_start + count * entry_size;
            let next = if self.big {
                reader.u64(next_pos)
            } else {
                reader.u32(next_pos).map(u64::from)
            };
            match next {
                Some(next) => page.next_offset = next,
                None => self.warn(format!(
                    "{}: 다음 IFD 위치를 읽을 수 없습니다(파일이 IFD 바로 뒤에서 끝남). 여기서 멈춥니다.",
                    page.label
                )),
            }
        }

        self.build_model(&mut page);
        self.read_children(&mut page, depth);
        Ok(page)
    }

    /// 항목 하나를 읽는다. 문제가 있어도 항목은 돌려주고, `problem`과 경고에 사유를 남긴다.
    fn read_entry(&mut self, pos: u64, page_label: &str) -> Entry {
        let reader = self.reader;
        let file_len = reader.size();
        let tag = reader.u16(pos).unwrap_or(0);
        let field_type = reader.u16(pos + 2).unwrap_or(0);
        let (count, slot_pos, slot_len) = if self.big {
            (reader.u64(pos + 4).unwrap_or(0), pos + 12, 8_u64)
        } else {
            (u64::from(reader.u32(pos + 4).unwrap_or(0)), pos + 8, 4_u64)
        };
        let mut entry = Entry {
            tag,
            name: tags::tag_name(tag),
            field_type,
            type_name: tags::type_name(field_type),
            count,
            value_offset: slot_pos,
            inline: true,
            value: Value::Unreadable,
            truncated: false,
            problem: None,
        };

        let Some(size) = tags::type_size(field_type) else {
            self.entry_problem(
                &mut entry,
                page_label,
                format!("알 수 없는 값 형식({field_type})이라 값을 읽지 않았습니다."),
            );
            return entry;
        };
        let Some(total) = count.checked_mul(size) else {
            entry.truncated = true;
            self.entry_problem(
                &mut entry,
                page_label,
                format!("값 개수({count})가 터무니없이 큽니다."),
            );
            return entry;
        };
        if total > slot_len {
            entry.inline = false;
            entry.value_offset = if self.big {
                reader.u64(slot_pos).unwrap_or(0)
            } else {
                u64::from(reader.u32(slot_pos).unwrap_or(0))
            };
        }

        // 파일 안에 실제로 있는 만큼만 읽는다.
        let available = if entry.value_offset >= file_len {
            0
        } else {
            total.min(file_len - entry.value_offset)
        };
        let mut problem: Option<String> = None;
        if available < total {
            entry.truncated = true;
            problem = Some(format!(
                "값이 파일 범위를 벗어납니다(위치 {}, 필요 {total}바이트, 파일 길이 {file_len}바이트). 파일 안에 있는 {available}바이트만 읽었습니다.",
                entry.value_offset
            ));
        }

        let byte_like = matches!(field_type, 1 | 2 | 7);
        let mut want = available / size * size;
        if byte_like {
            if want > self.limits.max_bytes_per_tag {
                want = self.limits.max_bytes_per_tag;
                entry.truncated = true;
                problem.get_or_insert_with(|| {
                    format!(
                        "값이 {total}바이트로 태그당 한도 {}바이트를 넘어 앞부분만 읽었습니다.",
                        self.limits.max_bytes_per_tag
                    )
                });
            }
            if want > self.text_budget {
                want = self.text_budget;
                entry.truncated = true;
                problem.get_or_insert_with(|| {
                    format!(
                        "바이트·텍스트 값의 합계가 파일당 한도 {}바이트를 넘어 이 값은 {want}바이트만 읽었습니다.",
                        self.limits.max_bytes_per_file
                    )
                });
            }
        } else {
            let max = self.limits.max_numbers_per_tag.saturating_mul(size);
            if want > max {
                want = max;
                entry.truncated = true;
                problem.get_or_insert_with(|| {
                    format!(
                        "값이 {count}개로 한도 {}개를 넘어 앞부분만 읽었습니다.",
                        self.limits.max_numbers_per_tag
                    )
                });
            }
        }
        if !entry.inline {
            if want > self.value_budget {
                want = self.value_budget / size * size;
                entry.truncated = true;
                problem.get_or_insert_with(|| {
                    "태그 값의 합계가 파일 크기에 견줘 지나치게 커서(값이 서로 겹쳐 있음) 일부만 읽었습니다.".to_string()
                });
            }
            self.value_budget -= want;
        }
        if byte_like {
            self.text_budget -= want;
        }

        let data = reader.slice(entry.value_offset, want).unwrap_or(&[]);
        entry.value = decode_values(data, field_type, reader.little);
        if let Some(message) = problem {
            self.entry_problem(&mut entry, page_label, message);
        }
        entry
    }

    fn entry_problem(&mut self, entry: &mut Entry, page_label: &str, message: String) {
        self.warn_entry(format!(
            "{page_label} 태그 {}({}): {message}",
            entry.tag, entry.name
        ));
        entry.problem = Some(message);
    }

    /// 항목들에서 영상 정보를 뽑아 쪽 모델을 채운다.
    fn build_model(&mut self, page: &mut Page) {
        // 같은 태그가 두 번 나오면 첫 번째를 쓰고 알린다(태그는 번호순이므로 이웃만 보면 대부분 잡힌다).
        let mut duplicate: Option<u16> = None;
        for pair in page.entries.windows(2) {
            if pair[0].tag == pair[1].tag && duplicate.is_none() {
                duplicate = Some(pair[0].tag);
            }
        }
        if let Some(tag) = duplicate {
            self.warn(format!(
                "{}: 태그 {tag}({})이(가) 두 번 이상 나옵니다. 첫 번째 값을 씁니다.",
                page.label,
                tags::tag_name(tag)
            ));
        }

        let first = |tag: u16| page.entry(tag).and_then(Entry::first_u64);
        let first_u16 = |tag: u16| first(tag).map(|v| u16::try_from(v).unwrap_or(u16::MAX));
        let list_u16 = |tag: u16| -> Vec<u16> {
            page.entry(tag)
                .map(|e| {
                    e.unsigned_values()
                        .iter()
                        .map(|&v| u16::try_from(v).unwrap_or(u16::MAX))
                        .collect()
                })
                .unwrap_or_default()
        };

        let new_subfile_type = first(254);
        let subfile_type = first(255);
        let width = first(256);
        let height = first(257);
        let bits_per_sample = list_u16(258);
        let compression = first_u16(259).unwrap_or(1);
        let photometric = first_u16(262);
        let fill_order = first_u16(266).unwrap_or(1);
        let orientation = first_u16(274).unwrap_or(1);
        let samples_per_pixel = first_u16(277).unwrap_or(1);
        let rows_per_strip = first(278);
        let planar_config = first_u16(284).unwrap_or(1);
        let predictor = first_u16(317).unwrap_or(1);
        let extra_samples = list_u16(338);
        let sample_format = list_u16(339);
        let x_resolution = page.entry(282).and_then(Entry::first_f64);
        let y_resolution = page.entry(283).and_then(Entry::first_f64);
        let resolution_unit = first_u16(296);
        let has_color_map = page.entry(320).is_some();
        let layout = if let Some(offsets) = page.entry(324) {
            ChunkLayout::Tiles {
                tile_width: first(322).unwrap_or(0),
                tile_length: first(323).unwrap_or(0),
                count: offsets.count,
            }
        } else if let Some(offsets) = page.entry(273) {
            ChunkLayout::Strips {
                count: offsets.count,
            }
        } else {
            ChunkLayout::None
        };
        let color_map_is_gray = page.entry(320).and_then(|e| self.color_map_is_gray(e));

        page.new_subfile_type = new_subfile_type;
        page.subfile_type = subfile_type;
        page.is_thumbnail = new_subfile_type.is_some_and(|v| v & 1 != 0) || subfile_type == Some(2);
        page.width = width;
        page.height = height;
        page.bits_per_sample = bits_per_sample;
        page.compression = compression;
        page.photometric = photometric;
        page.fill_order = fill_order;
        page.orientation = orientation;
        page.samples_per_pixel = samples_per_pixel;
        page.rows_per_strip = rows_per_strip;
        page.planar_config = planar_config;
        page.predictor = predictor;
        page.extra_samples = extra_samples;
        page.sample_format = sample_format;
        page.x_resolution = x_resolution;
        page.y_resolution = y_resolution;
        page.resolution_unit = resolution_unit;
        page.has_color_map = has_color_map;
        page.color_map_is_gray = color_map_is_gray;
        page.layout = layout;
    }

    /// ColorMap의 모든 항목이 r=g=b인지 파일에서 바로 본다(큰 배열을 따로 담지 않는다).
    fn color_map_is_gray(&mut self, entry: &Entry) -> Option<bool> {
        let array = UArray::from_entry(self.reader, entry).ok()?;
        if entry.field_type != 3 || array.count == 0 || !array.count.is_multiple_of(3) {
            return None;
        }
        // 겹치게 만든 파일이 같은 ColorMap을 수없이 다시 읽게 하지 못하도록 값 한도에서 뺀다.
        let cost = array.count * 2;
        if cost > self.value_budget {
            return None;
        }
        self.value_budget -= cost;
        let n = array.count / 3;
        for i in 0..n {
            let r = array.get(i)?;
            if array.get(n + i)? != r || array.get(2 * n + i)? != r {
                return Some(false);
            }
        }
        Some(true)
    }

    /// SubIFD·EXIF·GPS·Interoperability IFD를 자식으로 읽는다.
    fn read_children(&mut self, page: &mut Page, depth: usize) {
        const POINTERS: [(u16, IfdKind, &str); 4] = [
            (330, IfdKind::SubIfd, "SubIFD"),
            (34665, IfdKind::Exif, "EXIF IFD"),
            (34853, IfdKind::Gps, "GPS IFD"),
            (40965, IfdKind::Interop, "Interoperability IFD"),
        ];
        let mut targets: Vec<(u64, IfdKind, String)> = Vec::new();
        for (tag, kind, name) in POINTERS {
            let Some(entry) = page.entry(tag) else {
                continue;
            };
            // 자식 IFD 위치는 정수 형식(LONG, IFD, LONG8, IFD8)이어야 한다.
            let offsets = match &entry.value {
                Value::Unsigned(v) => v.clone(),
                _ => Vec::new(),
            };
            if offsets.len() > MAX_CHILDREN_PER_TAG {
                self.warn(format!(
                    "{}: {name}가 {}개라 앞의 {MAX_CHILDREN_PER_TAG}개만 읽었습니다.",
                    page.label,
                    offsets.len()
                ));
            }
            let many = offsets.len() > 1;
            for (i, &child) in offsets.iter().take(MAX_CHILDREN_PER_TAG).enumerate() {
                let label = if many {
                    format!("{}의 {name} {}", page.label, i + 1)
                } else {
                    format!("{}의 {name}", page.label)
                };
                targets.push((child, kind, label));
            }
        }
        for (child, kind, label) in targets {
            if child == 0 {
                continue;
            }
            if depth >= MAX_CHILD_DEPTH {
                self.warn(format!(
                    "{label}: 자식 IFD 깊이 한도 {MAX_CHILD_DEPTH}단계를 넘어 읽지 않았습니다."
                ));
                continue;
            }
            if self.ifd_count >= self.limits.max_ifds {
                self.warn(format!(
                    "{label}: IFD 한도 {}개에 이르러 읽지 않았습니다.",
                    self.limits.max_ifds
                ));
                continue;
            }
            if self.seen.contains(&child) {
                self.warn(format!(
                    "{label}: 위치 {child}은(는) 이미 읽은 IFD입니다(순환 또는 중복). 다시 읽지 않았습니다."
                ));
                continue;
            }
            match self.read_ifd(child, page.index, kind, label.clone(), depth + 1) {
                Ok(child_page) => page.children.push(child_page),
                Err(why) => self.warn(format!("{label}을(를) 읽을 수 없습니다: {why}")),
            }
        }
    }
}

/// 값 바이트를 형식에 맞춰 해석한다. `data`는 이미 한도와 파일 범위로 잘라 둔 것이다.
fn decode_values(data: &[u8], field_type: u16, little: bool) -> Value {
    // 값 하나의 크기에 맞춘 묶음. 남는 꼬리 바이트는 버린다.
    let pairs = data.as_chunks::<2>().0;
    let quads = data.as_chunks::<4>().0;
    let octets = data.as_chunks::<8>().0;
    match field_type {
        1 | 7 => Value::Bytes(data.to_vec()),
        2 => Value::Ascii(data.to_vec()),
        3 => Value::Unsigned(
            pairs
                .iter()
                .map(|&b| u64::from(u16_from(b, little)))
                .collect(),
        ),
        4 | 13 => Value::Unsigned(
            quads
                .iter()
                .map(|&b| u64::from(u32_from(b, little)))
                .collect(),
        ),
        16 | 18 => Value::Unsigned(octets.iter().map(|&b| u64_from(b, little)).collect()),
        6 => Value::Signed(data.iter().map(|&b| i64::from(b as i8)).collect()),
        8 => Value::Signed(
            pairs
                .iter()
                .map(|&b| i64::from(u16_from(b, little) as i16))
                .collect(),
        ),
        9 => Value::Signed(
            quads
                .iter()
                .map(|&b| i64::from(u32_from(b, little) as i32))
                .collect(),
        ),
        17 => Value::Signed(octets.iter().map(|&b| u64_from(b, little) as i64).collect()),
        5 => Value::Rational(
            octets
                .iter()
                .map(|&b| {
                    let (numerator, denominator) = halves(b);
                    (u32_from(numerator, little), u32_from(denominator, little))
                })
                .collect(),
        ),
        10 => Value::SRational(
            octets
                .iter()
                .map(|&b| {
                    let (numerator, denominator) = halves(b);
                    (
                        u32_from(numerator, little) as i32,
                        u32_from(denominator, little) as i32,
                    )
                })
                .collect(),
        ),
        11 => Value::Float(
            quads
                .iter()
                .map(|&b| f64::from(f32::from_bits(u32_from(b, little))))
                .collect(),
        ),
        12 => Value::Float(
            octets
                .iter()
                .map(|&b| f64::from_bits(u64_from(b, little)))
                .collect(),
        ),
        _ => Value::Unreadable,
    }
}

/// 주 영상을 고른다: 축소판이 아닌 첫 영상 쪽. 전부 축소판이면 가장 큰 쪽.
fn choose_main_page(pages: &[Page], ctx: &mut Ctx<'_>) -> usize {
    if let Some(i) = pages.iter().position(|p| p.has_image() && !p.is_thumbnail) {
        return i;
    }
    let mut best: Option<(usize, u64)> = None;
    for (i, page) in pages.iter().enumerate() {
        if !page.has_image() {
            continue;
        }
        let pixels = page.pixel_count().unwrap_or(u64::MAX);
        // 화소 수가 같으면 앞쪽을 유지한다.
        if best.is_none_or(|(_, most)| pixels > most) {
            best = Some((i, pixels));
        }
    }
    match best {
        Some((i, _)) => {
            ctx.warn(format!(
                "모든 쪽이 축소판으로 표시돼 있습니다. 화소 수가 가장 큰 {}쪽을 주 영상으로 골랐습니다.",
                i + 1
            ));
            i
        }
        None => {
            ctx.warn(
                "폭과 높이(ImageWidth, ImageLength)가 적힌 쪽이 없습니다. 영상을 읽을 수 없습니다."
                    .to_string(),
            );
            0
        }
    }
}
