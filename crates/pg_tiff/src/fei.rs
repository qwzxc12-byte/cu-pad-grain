//! FEI(Thermo Fisher) 장비 정보.
//!
//! - TIFF의 모든 쪽에서 텍스트 메타 블록을 모은다([`collect_blocks`]).
//! - INI 꼴 텍스트를 관대하게 읽어 구역·키·값과 줄 번호를 보존한다([`MetaBlock`]).
//! - 공개 자료로 알려진 FEI 배치에 따라 빔·기울기·축척 등을 뽑는다([`FeiFacts`]). 모든 값에 출처가 붙는다.
//! - 각도 단위와 CASE를 잠정 규칙으로 추정한다([`AngleReading`], [`estimate_case`]).
//!
//! 여기 적힌 항목 이름·단위·허용 오차는 공개 자료 기준의 **잠정**값이다. 회사 PC의 실제 TIFF로
//! 확인한 뒤 바로잡는다. 그래서 값을 버리지 않고 원문 줄과 줄 번호를 함께 돌려준다.
//!
//! 용어: CASE 1(정면 90° 관찰)은 이온빔·스테이지 기울기 52°, CASE 2(52° 비스듬히 관찰)는 이온빔·스테이지
//! 기울기 0°다. 스테이지 기울기와 관찰 각도를 헷갈리지 않는다.

use crate::parse::{IfdKind, Page, TiffFile};
use crate::text::{self, TextEncoding};

/// ImageDescription 태그.
pub const TAG_IMAGE_DESCRIPTION: u16 = 270;
/// XMP 태그.
pub const TAG_XMP: u16 = 700;
/// FEI SFEG 계열 장비 정보(INI). xT 14.5 이후 Hydra·PFIB 파일에서는 base64로 인코딩한 XML이 들어 있다.
pub const TAG_FEI_SFEG: u16 = 34680;
/// FEI Helios 계열 장비 정보(INI).
pub const TAG_FEI_HELIOS: u16 = 34682;
/// FEI Titan 계열 장비 정보(XML류).
pub const TAG_FEI_TITAN: u16 = 34683;

/// CASE 1의 스테이지 기울기(도).
pub const CASE1_STAGE_TILT_DEG: f64 = 52.0;
/// CASE 2의 스테이지 기울기(도).
pub const CASE2_STAGE_TILT_DEG: f64 = 0.0;
/// CASE 판정의 스테이지 기울기 허용 오차(도). 잠정값이며 실제 TIFF로 확인한 뒤 정한다.
pub const CASE_TILT_TOLERANCE_DEG: f64 = 2.0;
/// 스테이지 기울기 원문값의 절댓값이 이 값 이하면 라디안으로 본다(잠정 규칙). 1.1rad은 약 63°다.
pub const TILT_RADIAN_MAX_ABS: f64 = 1.1;
/// 스테이지 기울기 원문값의 절댓값이 이 값 이하면(그리고 [`TILT_RADIAN_MAX_ABS`] 초과면) 도로 본다(잠정 규칙).
pub const TILT_DEGREE_MAX_ABS: f64 = 90.0;
/// PixelWidth×ResolutionX와 HFW가 맞는다고 보는 상대 오차(1%).
pub const HFW_TOLERANCE: f64 = 0.01;
/// 블록 하나에서 줄·구역으로 나눠 읽는 최대 줄 수. 넘는 부분은 `text`에만 남는다.
pub const MAX_PARSED_LINES: usize = 100_000;

/// 메타 블록의 꼴.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MetaKind {
    /// `[구역]`과 `키=값` 줄로 된 INI.
    Ini,
    /// `<`로 시작하는 XML류.
    Xml,
    /// 그 밖의 텍스트.
    Text,
    /// base64로 인코딩한 XML 한 줄(`77u/PD94…` = UTF-8 BOM + `<?xml`, 또는 `PD94…` = `<?xml`).
    /// xT 14.5 이후 Hydra·PFIB 파일의 34680(FEI_SFEG)이 이 꼴이다. 풀어 쓴 글은 [`MetaBlock::decoded_xml`].
    Base64Xml,
}

impl MetaKind {
    /// 화면에 보일 이름.
    pub fn label(self) -> &'static str {
        match self {
            MetaKind::Ini => "INI",
            MetaKind::Xml => "XML",
            MetaKind::Text => "텍스트",
            MetaKind::Base64Xml => "base64 XML",
        }
    }
}

/// 글이 base64로 인코딩한 XML로 보이는지: 앞뒤 공백을 뗀 글이 `77u/PD94`(UTF-8 BOM + `<?xml`)나
/// `PD94`(`<?xml`)로 시작하고, base64 글자(`A-Z a-z 0-9 + / =`)와 공백만으로 되어 있다.
pub fn looks_like_base64_xml(text: &str) -> bool {
    let t = text.trim();
    (t.starts_with("77u/PD94") || t.starts_with("PD94"))
        && t.bytes().all(|b| {
            b.is_ascii_alphanumeric() || matches!(b, b'+' | b'/' | b'=') || b.is_ascii_whitespace()
        })
}

/// base64(표준 글자표)를 푼다. 공백은 건너뛴다. 끝이 잘려 4글자 묶음이 모자라도 풀 수 있는 바이트까지는
/// 푼다. base64가 아닌 글자가 있거나 `=` 뒤에 글자가 더 있으면 `None`. 결과 길이는 입력 길이의 3/4 이하다.
pub fn decode_base64(text: &str) -> Option<Vec<u8>> {
    fn value(b: u8) -> Option<u32> {
        match b {
            b'A'..=b'Z' => Some(u32::from(b - b'A')),
            b'a'..=b'z' => Some(u32::from(b - b'a') + 26),
            b'0'..=b'9' => Some(u32::from(b - b'0') + 52),
            b'+' => Some(62),
            b'/' => Some(63),
            _ => None,
        }
    }
    let mut out = Vec::with_capacity(text.len() / 4 * 3 + 3);
    let mut group = 0_u32;
    let mut filled = 0_u32;
    let mut padded = false;
    for b in text.bytes() {
        if b.is_ascii_whitespace() {
            continue;
        }
        if b == b'=' {
            padded = true;
            continue;
        }
        if padded {
            return None;
        }
        group = group << 6 | value(b)?;
        filled += 1;
        if filled == 4 {
            out.extend_from_slice(&[(group >> 16) as u8, (group >> 8) as u8, group as u8]);
            group = 0;
            filled = 0;
        }
    }
    match filled {
        2 => out.push((group >> 4) as u8),
        3 => out.extend_from_slice(&[(group >> 10) as u8, (group >> 2) as u8]),
        _ => {}
    }
    Some(out)
}

/// `키=값` 줄 하나.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IniEntry {
    /// 키(앞뒤 공백 제거).
    pub key: String,
    /// 값(앞뒤 공백 제거). 비어 있을 수 있다.
    pub value: String,
    /// 블록 안의 줄 번호(1부터).
    pub line: usize,
}

/// `[구역]` 하나와 그 안의 `키=값` 줄들.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IniSection {
    /// 구역 이름(대괄호 제외). 첫 구역 줄보다 앞에 나온 `키=값`은 이름이 빈 구역에 든다.
    pub name: String,
    /// 구역 줄의 줄 번호(1부터). 이름이 빈 첫 구역은 0.
    pub line: usize,
    /// `키=값` 줄들. 파일에 적힌 순서이며 같은 키가 여러 번 나와도 모두 둔다.
    pub entries: Vec<IniEntry>,
}

/// [`MetaBlock::find_key`]의 결과 한 건.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct KeyHit<'a> {
    /// 구역 이름.
    pub section: &'a str,
    /// 키(파일에 적힌 대소문자 그대로).
    pub key: &'a str,
    /// 값.
    pub value: &'a str,
    /// 블록 안의 줄 번호(1부터).
    pub line: usize,
}

/// 태그 하나에서 꺼낸 텍스트 메타데이터.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MetaBlock {
    /// 이 태그가 있는 최상위 쪽 번호(0부터).
    pub page: usize,
    /// 태그가 있는 곳의 이름. 예: "1쪽", "1쪽의 EXIF IFD".
    pub location: String,
    /// 태그 번호.
    pub tag: u16,
    /// 태그 이름.
    pub tag_name: &'static str,
    /// 블록의 꼴.
    pub kind: MetaKind,
    /// 텍스트를 읽은 인코딩.
    pub encoding: TextEncoding,
    /// 읽을 수 없어 U+FFFD로 바꾼 글자 수.
    pub replaced: usize,
    /// UTF-8 글 속의 잘못된 바이트를 Latin-1로 읽은 곳 수([`TextEncoding::Utf8Mixed`]일 때만 0보다 크다).
    pub latin1_spots: usize,
    /// 태그 값이 한도나 파일 끝에서 잘렸는지.
    pub truncated: bool,
    /// 텍스트 전체(줄바꿈 원문 그대로).
    pub text: String,
    /// 줄 단위 원문. `lines[n - 1]`이 n번째 줄이다. [`MAX_PARSED_LINES`]줄까지만 나눈다.
    pub lines: Vec<String>,
    /// 구역과 `키=값`. `lines`에서 읽은 것이다.
    pub sections: Vec<IniSection>,
    /// 줄 수가 한도를 넘어 `lines`·`sections`가 앞부분만 담고 있는지.
    pub lines_truncated: bool,
}

impl MetaBlock {
    /// 텍스트에서 블록을 만든다. 줄과 구역을 관대하게 읽는다.
    pub fn from_text(
        page: usize,
        location: &str,
        tag: u16,
        decoded: text::DecodedText,
        truncated: bool,
    ) -> MetaBlock {
        let all = split_lines(&decoded.text);
        let lines_truncated = all.len() > MAX_PARSED_LINES;
        let lines: Vec<String> = all
            .iter()
            .take(MAX_PARSED_LINES)
            .map(|s| (*s).to_string())
            .collect();
        let mut sections = parse_sections(&lines);
        let kind = detect_kind(&decoded.text, &sections);
        // base64 한 줄은 끝의 `=` 때문에 "구역 없는 키=값"으로 읽힐 수 있다. 장비 값이 아니므로 버린다.
        if kind == MetaKind::Base64Xml {
            sections.clear();
        }
        MetaBlock {
            page,
            location: location.to_string(),
            tag,
            tag_name: crate::tags::tag_name(tag),
            kind,
            encoding: decoded.encoding,
            replaced: decoded.replaced,
            latin1_spots: decoded.latin1_spots,
            truncated,
            text: decoded.text,
            lines,
            sections,
            lines_truncated,
        }
    }

    /// [`MetaKind::Base64Xml`] 블록의 base64를 풀어 쓴 글(XML). 다른 꼴이거나 풀지 못하면 `None`.
    ///
    /// 풀어 낸 바이트는 [`text::decode_text`]로 읽는다(UTF-8 BOM은 버린다). 원문(`text`)은 그대로 남는다.
    pub fn decoded_xml(&self) -> Option<String> {
        if self.kind != MetaKind::Base64Xml {
            return None;
        }
        let bytes = decode_base64(&self.text)?;
        let decoded = text::decode_text(&bytes);
        let xml = decoded.text.trim_end_matches('\0');
        (!xml.trim().is_empty()).then(|| xml.to_string())
    }

    /// 화면에 보일 인코딩 이름. 혼합 읽기면 Latin-1로 읽은 곳 수를 붙인다.
    pub fn encoding_label(&self) -> String {
        self.encoding.label_with_spots(self.latin1_spots)
    }

    /// n번째 줄의 원문(1부터). 없으면 빈 문자열.
    pub fn line(&self, number: usize) -> &str {
        number
            .checked_sub(1)
            .and_then(|i| self.lines.get(i))
            .map_or("", String::as_str)
    }

    /// 구역 이름으로 찾는다(대소문자 무시). 같은 이름이 여러 번 나오면 첫 번째.
    pub fn section(&self, name: &str) -> Option<&IniSection> {
        self.sections.iter().find(|s| same_name(&s.name, name))
    }

    /// `[section] key`의 첫 값(대소문자 무시).
    pub fn get(&self, section: &str, key: &str) -> Option<&IniEntry> {
        self.sections
            .iter()
            .filter(|s| same_name(&s.name, section))
            .flat_map(|s| s.entries.iter())
            .find(|e| same_name(&e.key, key))
    }

    /// `[section] key`의 모든 값(대소문자 무시). 파일에 적힌 순서다.
    pub fn get_all(&self, section: &str, key: &str) -> Vec<&IniEntry> {
        self.sections
            .iter()
            .filter(|s| same_name(&s.name, section))
            .flat_map(|s| s.entries.iter())
            .filter(|e| same_name(&e.key, key))
            .collect()
    }

    /// 구역과 상관없이 키가 같은 모든 줄(대소문자 무시): (구역, 값, 줄 번호). 파일에 적힌 순서다.
    pub fn find_key(&self, key: &str) -> Vec<KeyHit<'_>> {
        let mut hits = Vec::new();
        for section in &self.sections {
            for entry in &section.entries {
                if same_name(&entry.key, key) {
                    hits.push(KeyHit {
                        section: &section.name,
                        key: &entry.key,
                        value: &entry.value,
                        line: entry.line,
                    });
                }
            }
        }
        hits
    }
}

fn same_name(a: &str, b: &str) -> bool {
    a.trim().eq_ignore_ascii_case(b.trim())
}

/// `\r\n`, `\n`, `\r` 어느 것으로 끝나든 줄로 나눈다. 줄 끝 문자는 뺀다.
fn split_lines(text: &str) -> Vec<&str> {
    let bytes = text.as_bytes();
    let mut lines = Vec::new();
    let mut start = 0_usize;
    let mut i = 0_usize;
    while i < bytes.len() {
        match bytes[i] {
            b'\n' => {
                lines.push(&text[start..i]);
                start = i + 1;
            }
            b'\r' => {
                lines.push(&text[start..i]);
                if bytes.get(i + 1) == Some(&b'\n') {
                    i += 1;
                }
                start = i + 1;
            }
            _ => {}
        }
        i += 1;
    }
    if start < bytes.len() {
        lines.push(&text[start..]);
    }
    lines
}

/// 줄들에서 구역과 `키=값`을 읽는다. 어느 쪽도 아닌 줄은 건너뛴다(원문은 `lines`에 남아 있다).
fn parse_sections(lines: &[String]) -> Vec<IniSection> {
    let mut sections: Vec<IniSection> = Vec::new();
    for (i, raw) in lines.iter().enumerate() {
        let number = i + 1;
        let line = raw.trim();
        if line.is_empty() {
            continue;
        }
        if let Some(rest) = line.strip_prefix('[')
            && let Some(end) = rest.rfind(']')
        {
            sections.push(IniSection {
                name: rest[..end].trim().to_string(),
                line: number,
                entries: Vec::new(),
            });
            continue;
        }
        // XML 줄의 속성(a="b")을 키=값으로 읽지 않는다.
        if line.starts_with('<') {
            continue;
        }
        let Some((key, value)) = line.split_once('=') else {
            continue;
        };
        let key = key.trim();
        if key.is_empty() {
            continue;
        }
        if sections.is_empty() {
            sections.push(IniSection {
                name: String::new(),
                line: 0,
                entries: Vec::new(),
            });
        }
        if let Some(section) = sections.last_mut() {
            section.entries.push(IniEntry {
                key: key.to_string(),
                value: value.trim().to_string(),
                line: number,
            });
        }
    }
    sections
}

/// 블록의 꼴을 정한다. 태그 번호와 상관없이 내용으로 본다: `<`로 시작하면 XML, base64 XML이면 그것,
/// 이름 있는 구역 안에 `키=값`이 하나라도 있으면 INI, 그 밖은 텍스트다. (34680·34682라도 구역과 항목이
/// 없으면 INI로 보지 않는다. xT 14.5 Hydra·PFIB 파일의 34680은 base64 XML이다.)
fn detect_kind(text: &str, sections: &[IniSection]) -> MetaKind {
    if text.trim_start().starts_with('<') {
        return MetaKind::Xml;
    }
    if looks_like_base64_xml(text) {
        return MetaKind::Base64Xml;
    }
    if sections.iter().any(|s| s.line > 0 && !s.entries.is_empty()) {
        MetaKind::Ini
    } else {
        MetaKind::Text
    }
}

/// 모든 쪽(자식 IFD 포함)에서 텍스트 메타 블록을 모은다.
///
/// 대상: 34680·34682(INI), 34683(XML류), 270 ImageDescription, 700 XMP는 내용이 있으면 언제나,
/// 그 밖의 ASCII·BYTE·UNDEFINED 태그는 값이 "대부분 읽을 수 있는 텍스트"(8자 이상)일 때.
/// 순서는 쪽 순서, 그 안에서는 파일에 적힌 태그 순서다.
pub fn collect_blocks(file: &TiffFile) -> Vec<MetaBlock> {
    let mut blocks = Vec::new();
    for page in file.all_ifds() {
        collect_from_ifd(page, &mut blocks);
    }
    blocks
}

fn collect_from_ifd(page: &Page, blocks: &mut Vec<MetaBlock>) {
    for entry in &page.entries {
        if !matches!(entry.field_type, 1 | 2 | 7) {
            continue;
        }
        let Some(decoded) = entry.text() else {
            continue;
        };
        if decoded.text.trim().is_empty() {
            continue;
        }
        let named = matches!(
            entry.tag,
            TAG_IMAGE_DESCRIPTION | TAG_XMP | TAG_FEI_SFEG | TAG_FEI_HELIOS | TAG_FEI_TITAN
        );
        if !named && !text::looks_readable(&decoded) {
            continue;
        }
        blocks.push(MetaBlock::from_text(
            page.index,
            &page.label,
            entry.tag,
            decoded,
            entry.truncated,
        ));
    }
}

/// 값의 출처: 어느 태그의 어느 구역·키·줄에서 왔는지.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Source {
    /// [`collect_blocks`] 결과에서의 블록 번호.
    pub block: usize,
    /// 최상위 쪽 번호(0부터).
    pub page: usize,
    /// 태그 번호.
    pub tag: u16,
    /// 태그 이름.
    pub tag_name: &'static str,
    /// 구역 이름.
    pub section: String,
    /// 키.
    pub key: String,
    /// 원문 줄.
    pub raw_line: String,
    /// 블록 안의 줄 번호(1부터).
    pub line: usize,
}

impl Source {
    /// 옮겨 적기 좋은 출처 표시. 예: "FEI_HELIOS(34682) [Stage] StageT · 148번째 줄".
    pub fn label(&self) -> String {
        format!(
            "{}({}) [{}] {} · {}번째 줄",
            self.tag_name, self.tag, self.section, self.key, self.line
        )
    }
}

/// 장비 정보에서 읽은 값 하나와 그 출처.
#[derive(Debug, Clone, PartialEq)]
pub struct Fact {
    /// 값 원문(앞뒤 공백 제거).
    pub raw: String,
    /// 숫자로 읽힌 경우 그 값. 값 앞부분이 숫자이면 읽는다(예: "0.907571 rad" → 0.907571).
    pub number: Option<f64>,
    /// 숫자 뒤에 남은 글자(단위 등). 없으면 빈 문자열.
    pub suffix: String,
    /// 출처.
    pub source: Source,
}

impl Fact {
    /// yes/no/true/false/on/off/1/0(대소문자 무시)을 참·거짓으로 읽는다. 그 밖은 `None`.
    pub fn as_bool(&self) -> Option<bool> {
        match self.raw.trim().to_ascii_lowercase().as_str() {
            "yes" | "true" | "on" | "1" => Some(true),
            "no" | "false" | "off" | "0" => Some(false),
            _ => None,
        }
    }

    /// "[구역] 키=값" 꼴로 돌려준다(옮겨 적는 줄).
    pub fn copy_line(&self) -> String {
        format!("[{}] {}={}", self.source.section, self.source.key, self.raw)
    }
}

/// 값 앞부분의 숫자와 나머지 글자를 읽는다. 숫자로 시작하지 않으면 `None`.
pub fn parse_number_prefix(value: &str) -> Option<(f64, &str)> {
    let s = value.trim();
    let bytes = s.as_bytes();
    let mut i = 0_usize;
    if matches!(bytes.first(), Some(b'+' | b'-')) {
        i += 1;
    }
    let digits_start = i;
    while bytes.get(i).is_some_and(u8::is_ascii_digit) {
        i += 1;
    }
    let mut digits = i - digits_start;
    if bytes.get(i) == Some(&b'.') {
        i += 1;
        let fraction_start = i;
        while bytes.get(i).is_some_and(u8::is_ascii_digit) {
            i += 1;
        }
        digits += i - fraction_start;
    }
    if digits == 0 {
        return None;
    }
    // 지수: e 뒤에 숫자가 하나라도 있을 때만 지수로 읽는다.
    if matches!(bytes.get(i), Some(b'e' | b'E')) {
        let mut j = i + 1;
        if matches!(bytes.get(j), Some(b'+' | b'-')) {
            j += 1;
        }
        let exponent_start = j;
        while bytes.get(j).is_some_and(u8::is_ascii_digit) {
            j += 1;
        }
        if j > exponent_start {
            i = j;
        }
    }
    let number: f64 = s[..i].parse().ok()?;
    if !number.is_finite() {
        return None;
    }
    Some((number, s[i..].trim()))
}

/// 빔 종류.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BeamKind {
    /// 이온빔(`[Beam] Beam=IBeam`).
    Ion,
    /// 전자빔(`[Beam] Beam=EBeam`).
    Electron,
    /// 줄이 없거나 다른 값.
    Unknown,
}

impl BeamKind {
    /// 화면에 보일 이름.
    pub fn label(self) -> &'static str {
        match self {
            BeamKind::Ion => "이온빔",
            BeamKind::Electron => "전자빔",
            BeamKind::Unknown => "알 수 없음",
        }
    }
}

/// 장비 정보에서 뽑은 값들. 전부 없을 수 있고, 있는 값에는 모두 출처가 붙는다.
///
/// 항목 배치는 공개 자료로 알려진 FEI Helios 계열 INI를 따른다(잠정).
/// "빔 구역"은 `[Beam] Beam`의 값이 가리키는 구역(`[IBeam]`/`[EBeam]`), "스캔 구역"은 `[Beam] Scan`의
/// 값이 가리키는 구역(`[IScan]`/`[EScan]`)이다.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct FeiFacts {
    /// `[Beam] Beam`.
    pub beam: Option<Fact>,
    /// 빔 구역 이름(파일에 그 구역이 실제로 있을 때만).
    pub beam_section: Option<String>,
    /// `[Beam] Scan`.
    pub scan: Option<Fact>,
    /// 스캔 구역 이름(파일에 그 구역이 실제로 있을 때만).
    pub scan_section: Option<String>,

    /// `[Stage] StageT` — 스테이지 기울기 원문값.
    pub stage_t: Option<Fact>,
    /// `[Stage] StageTb`.
    pub stage_tb: Option<Fact>,
    /// `[빔 구역] StageTa`.
    pub beam_stage_ta: Option<Fact>,
    /// `[빔 구역] StageTb`.
    pub beam_stage_tb: Option<Fact>,
    /// `SpecTilt` — 어느 구역에 있든 모두.
    pub spec_tilt: Vec<Fact>,
    /// `PreTilt` — 어느 구역에 있든 모두.
    pub pre_tilt: Vec<Fact>,

    /// `TiltCorrectionIsOn` — 어느 구역에 있든 모두. 참·거짓은 [`Fact::as_bool`].
    pub tilt_correction_is_on: Vec<Fact>,
    /// `TiltCorrectionAngle` — 어느 구역에 있든 모두.
    pub tilt_correction_angle: Vec<Fact>,

    /// `[Beam] ScanRotation`.
    pub scan_rotation: Option<Fact>,
    /// `[빔 구역] ScanRotation`.
    pub beam_scan_rotation: Option<Fact>,

    /// `[Scan] PixelWidth`(미터).
    pub pixel_width: Option<Fact>,
    /// `[Scan] PixelHeight`(미터).
    pub pixel_height: Option<Fact>,
    /// `[스캔 구역] PixelWidth`(미터).
    pub scan_pixel_width: Option<Fact>,
    /// `[스캔 구역] PixelHeight`(미터).
    pub scan_pixel_height: Option<Fact>,
    /// `[빔 구역] HFW`(미터) — 가로 시야.
    pub hfw: Option<Fact>,
    /// `[빔 구역] VFW`(미터) — 세로 시야.
    pub vfw: Option<Fact>,
    /// `[Scan] HorFieldsize`(미터).
    pub hor_fieldsize: Option<Fact>,
    /// `[Scan] VerFieldsize`(미터).
    pub ver_fieldsize: Option<Fact>,
    /// `[Image] ResolutionX`(화소).
    pub resolution_x: Option<Fact>,
    /// `[Image] ResolutionY`(화소).
    pub resolution_y: Option<Fact>,

    /// `[PrivateFei] DatabarHeight`(화소).
    pub databar_height: Option<Fact>,
    /// `[PrivateFei] DataBarSelected`.
    pub databar_selected: Option<Fact>,
    /// `[PrivateFei] DataBarAvailable`.
    pub databar_available: Option<Fact>,
    /// `ResolutionY`가 TIFF 높이보다 작을 때 그 차이(화소). 데이터 바 높이일 가능성이 크다.
    pub databar_from_resolution: Option<u64>,

    /// `[PrivateFei] BitShift`.
    pub bit_shift: Option<Fact>,
    /// `[System] SystemType`.
    pub system_type: Option<Fact>,
    /// `[System] Type`.
    pub system_kind: Option<Fact>,
    /// `[System] Software`.
    pub software: Option<Fact>,
    /// `[System] BuildNr`.
    pub build_nr: Option<Fact>,
    /// `[System] Dnumber`.
    pub dnumber: Option<Fact>,
    /// `[User] Date`.
    pub user_date: Option<Fact>,
    /// `[User] Time`.
    pub user_time: Option<Fact>,
    /// `[User] User`.
    pub user_name: Option<Fact>,
    /// `[User] UserText`.
    pub user_text: Option<Fact>,
    /// `[User] UserTextUnicode`.
    pub user_text_unicode: Option<Fact>,
    /// `UserTextUnicode`가 UTF-16LE를 16진수로 적은 꼴이면 풀어낸 글자(잠정).
    pub user_text_unicode_decoded: Option<String>,
    /// `[빔 구역] HV`(볼트).
    pub beam_hv: Option<Fact>,
    /// `[빔 구역] BeamCurrent`(암페어).
    pub beam_current: Option<Fact>,
    /// `[Beam] HV`(볼트).
    pub hv: Option<Fact>,
    /// `[Beam] Spot`.
    pub spot: Option<Fact>,
    /// `[Detectors] Name`.
    pub detector_name: Option<Fact>,
    /// `[Detectors] Mode`.
    pub detector_mode: Option<Fact>,
}

/// 화면에 묶어 보일 값들.
#[derive(Debug, Clone, PartialEq)]
pub struct FactGroup<'a> {
    /// 묶음 제목.
    pub title: &'static str,
    /// 이 묶음에서 읽힌 값들.
    pub facts: Vec<&'a Fact>,
}

impl FeiFacts {
    /// `[Beam] Beam` 값으로 본 빔 종류.
    pub fn beam_kind(&self) -> BeamKind {
        match self
            .beam
            .as_ref()
            .map(|f| f.raw.trim().to_ascii_lowercase())
        {
            Some(v) if v == "ibeam" => BeamKind::Ion,
            Some(v) if v == "ebeam" => BeamKind::Electron,
            _ => BeamKind::Unknown,
        }
    }

    /// 읽힌 값이 하나도 없는지(장비 정보가 없는 TIFF).
    pub fn is_empty(&self) -> bool {
        self.groups().iter().all(|g| g.facts.is_empty())
    }

    /// 화면에 묶어 보일 순서로 값들을 돌려준다. 사용자가 옮겨 적을 줄은 [`Fact::copy_line`]으로 만든다.
    pub fn groups(&self) -> Vec<FactGroup<'_>> {
        fn some<'a>(items: &[&'a Option<Fact>]) -> Vec<&'a Fact> {
            items.iter().filter_map(|f| f.as_ref()).collect()
        }
        let mut tilt = some(&[
            &self.stage_t,
            &self.stage_tb,
            &self.beam_stage_ta,
            &self.beam_stage_tb,
        ]);
        tilt.extend(self.spec_tilt.iter());
        tilt.extend(self.pre_tilt.iter());
        let mut correction: Vec<&Fact> = self.tilt_correction_is_on.iter().collect();
        correction.extend(self.tilt_correction_angle.iter());
        vec![
            FactGroup {
                title: "빔 종류",
                facts: some(&[&self.beam, &self.scan]),
            },
            FactGroup {
                title: "스테이지 기울기",
                facts: tilt,
            },
            FactGroup {
                title: "기울기 보정",
                facts: correction,
            },
            FactGroup {
                title: "스캔 회전",
                facts: some(&[&self.scan_rotation, &self.beam_scan_rotation]),
            },
            FactGroup {
                title: "축척(픽셀 크기)",
                facts: some(&[
                    &self.pixel_width,
                    &self.pixel_height,
                    &self.scan_pixel_width,
                    &self.scan_pixel_height,
                    &self.hfw,
                    &self.vfw,
                    &self.hor_fieldsize,
                    &self.ver_fieldsize,
                    &self.resolution_x,
                    &self.resolution_y,
                ]),
            },
            FactGroup {
                title: "데이터 바",
                facts: some(&[
                    &self.databar_height,
                    &self.databar_selected,
                    &self.databar_available,
                ]),
            },
            FactGroup {
                title: "촬영 조건",
                facts: some(&[
                    &self.hv,
                    &self.beam_hv,
                    &self.beam_current,
                    &self.spot,
                    &self.detector_name,
                    &self.detector_mode,
                    &self.bit_shift,
                ]),
            },
            FactGroup {
                title: "장비와 사용자",
                facts: some(&[
                    &self.system_type,
                    &self.system_kind,
                    &self.software,
                    &self.build_nr,
                    &self.dnumber,
                    &self.user_date,
                    &self.user_time,
                    &self.user_name,
                    &self.user_text,
                    &self.user_text_unicode,
                ]),
            },
        ]
    }
}

/// 블록들에서 값을 찾는 도우미. FEI INI 블록을 우선순위대로 본다.
struct Finder<'a> {
    blocks: &'a [MetaBlock],
    order: Vec<usize>,
}

impl<'a> Finder<'a> {
    fn new(blocks: &'a [MetaBlock], main_page: usize) -> Finder<'a> {
        // 주 영상 쪽의 34682, 34680을 먼저 보고, 그다음 다른 INI 블록을 파일 순서대로 본다.
        let mut order: Vec<usize> = (0..blocks.len())
            .filter(|&i| blocks[i].kind == MetaKind::Ini)
            .collect();
        order.sort_by_key(|&i| {
            let block = &blocks[i];
            let tag_rank = match block.tag {
                TAG_FEI_HELIOS => 0,
                TAG_FEI_SFEG => 1,
                _ => 2,
            };
            (block.page != main_page, tag_rank, i)
        });
        Finder { blocks, order }
    }

    fn fact(&self, block_index: usize, section: &str, entry: &IniEntry) -> Fact {
        let block = &self.blocks[block_index];
        let (number, suffix) = match parse_number_prefix(&entry.value) {
            Some((n, rest)) => (Some(n), rest.to_string()),
            None => (None, String::new()),
        };
        Fact {
            raw: entry.value.clone(),
            number,
            suffix,
            source: Source {
                block: block_index,
                page: block.page,
                tag: block.tag,
                tag_name: block.tag_name,
                section: section.to_string(),
                key: entry.key.clone(),
                raw_line: block.line(entry.line).to_string(),
                line: entry.line,
            },
        }
    }

    /// `[section] key`의 첫 값. 앞선 블록에 없으면 다음 블록에서 찾는다.
    fn get(&self, section: &str, key: &str) -> Option<Fact> {
        for &i in &self.order {
            for candidate in self.blocks[i]
                .sections
                .iter()
                .filter(|s| same_name(&s.name, section))
            {
                if let Some(entry) = candidate.entries.iter().find(|e| same_name(&e.key, key)) {
                    return Some(self.fact(i, &candidate.name, entry));
                }
            }
        }
        None
    }

    /// 구역과 상관없이 키가 같은 모든 값.
    fn any(&self, key: &str) -> Vec<Fact> {
        let mut found = Vec::new();
        for &i in &self.order {
            for section in &self.blocks[i].sections {
                for entry in section.entries.iter().filter(|e| same_name(&e.key, key)) {
                    found.push(self.fact(i, &section.name, entry));
                }
            }
        }
        found
    }

    /// 이름이 같은 구역이 실제로 있으면 파일에 적힌 이름을 돌려준다.
    fn section_name(&self, name: &str) -> Option<String> {
        if name.trim().is_empty() {
            return None;
        }
        self.order
            .iter()
            .flat_map(|&i| self.blocks[i].sections.iter())
            .find(|s| same_name(&s.name, name))
            .map(|s| s.name.clone())
    }
}

/// 블록들에서 [`FeiFacts`]를 뽑는다. `image_height`는 주 영상의 TIFF 높이(데이터 바 차이 계산용).
pub fn extract_facts(
    blocks: &[MetaBlock],
    main_page: usize,
    image_height: Option<u64>,
) -> FeiFacts {
    let finder = Finder::new(blocks, main_page);
    let beam = finder.get("Beam", "Beam");
    let scan = finder.get("Beam", "Scan");
    let beam_section = beam.as_ref().and_then(|f| finder.section_name(&f.raw));
    let scan_section = scan.as_ref().and_then(|f| finder.section_name(&f.raw));
    let in_beam = |key: &str| beam_section.as_deref().and_then(|s| finder.get(s, key));
    let in_scan = |key: &str| scan_section.as_deref().and_then(|s| finder.get(s, key));

    let resolution_y = finder.get("Image", "ResolutionY");
    let databar_from_resolution = match (image_height, resolution_y.as_ref().and_then(|f| f.number))
    {
        (Some(height), Some(res)) if res >= 1.0 && res.fract() == 0.0 && (res as u64) < height => {
            Some(height - res as u64)
        }
        _ => None,
    };
    let user_text_unicode = finder.get("User", "UserTextUnicode");
    let user_text_unicode_decoded = user_text_unicode
        .as_ref()
        .and_then(|f| decode_hex_utf16le(&f.raw));

    FeiFacts {
        stage_t: finder.get("Stage", "StageT"),
        stage_tb: finder.get("Stage", "StageTb"),
        beam_stage_ta: in_beam("StageTa"),
        beam_stage_tb: in_beam("StageTb"),
        spec_tilt: finder.any("SpecTilt"),
        pre_tilt: finder.any("PreTilt"),
        tilt_correction_is_on: finder.any("TiltCorrectionIsOn"),
        tilt_correction_angle: finder.any("TiltCorrectionAngle"),
        scan_rotation: finder.get("Beam", "ScanRotation"),
        beam_scan_rotation: in_beam("ScanRotation"),
        pixel_width: finder.get("Scan", "PixelWidth"),
        pixel_height: finder.get("Scan", "PixelHeight"),
        scan_pixel_width: in_scan("PixelWidth"),
        scan_pixel_height: in_scan("PixelHeight"),
        hfw: in_beam("HFW"),
        vfw: in_beam("VFW"),
        hor_fieldsize: finder.get("Scan", "HorFieldsize"),
        ver_fieldsize: finder.get("Scan", "VerFieldsize"),
        resolution_x: finder.get("Image", "ResolutionX"),
        resolution_y,
        databar_height: finder.get("PrivateFei", "DatabarHeight"),
        databar_selected: finder.get("PrivateFei", "DataBarSelected"),
        databar_available: finder.get("PrivateFei", "DataBarAvailable"),
        databar_from_resolution,
        bit_shift: finder.get("PrivateFei", "BitShift"),
        system_type: finder.get("System", "SystemType"),
        system_kind: finder.get("System", "Type"),
        software: finder.get("System", "Software"),
        build_nr: finder.get("System", "BuildNr"),
        dnumber: finder.get("System", "Dnumber"),
        user_date: finder.get("User", "Date"),
        user_time: finder.get("User", "Time"),
        user_name: finder.get("User", "User"),
        user_text: finder.get("User", "UserText"),
        user_text_unicode,
        user_text_unicode_decoded,
        beam_hv: in_beam("HV"),
        beam_current: in_beam("BeamCurrent"),
        hv: finder.get("Beam", "HV"),
        spot: finder.get("Beam", "Spot"),
        detector_name: finder.get("Detectors", "Name"),
        detector_mode: finder.get("Detectors", "Mode"),
        beam,
        beam_section,
        scan,
        scan_section,
    }
}

/// UTF-16LE를 16진수로 적은 글(예: "41004200" → "AB")을 푼다. 그런 꼴이 아니면 `None`.
pub fn decode_hex_utf16le(value: &str) -> Option<String> {
    let s = value.trim();
    if s.len() < 4 || !s.len().is_multiple_of(4) || !s.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    let digit = |b: u8| -> u16 { char::from(b).to_digit(16).unwrap_or(0) as u16 };
    let units = s.as_bytes().as_chunks::<4>().0.iter().map(|c| {
        let low = digit(c[0]) << 4 | digit(c[1]);
        let high = digit(c[2]) << 4 | digit(c[3]);
        high << 8 | low
    });
    let text: String = char::decode_utf16(units)
        .map(|r| r.unwrap_or('\u{fffd}'))
        .collect();
    Some(text.trim_end_matches('\0').to_string())
}

/// 각도 단위 추정.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AngleUnit {
    /// 라디안으로 보는 것이 그럴듯하다.
    Radians,
    /// 도로 보는 것이 그럴듯하다.
    Degrees,
    /// 판단 보류.
    Undetermined,
}

impl AngleUnit {
    /// 화면에 보일 이름.
    pub fn label(self) -> &'static str {
        match self {
            AngleUnit::Radians => "라디안",
            AngleUnit::Degrees => "도",
            AngleUnit::Undetermined => "판단 보류",
        }
    }
}

/// 각도 원문값을 두 단위로 읽은 결과.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct AngleReading {
    /// 원문값.
    pub raw: f64,
    /// 라디안으로 읽었을 때의 도(°).
    pub degrees_if_radians: f64,
    /// 도로 읽었을 때의 도(°).
    pub degrees_if_degrees: f64,
    /// 그럴듯한 쪽.
    pub unit: AngleUnit,
    /// 그럴듯한 쪽으로 읽은 도(°). 판단 보류면 `None`.
    pub degrees: Option<f64>,
}

impl AngleReading {
    fn with_unit(raw: f64, unit: AngleUnit) -> AngleReading {
        let degrees_if_radians = raw.to_degrees();
        let degrees = match unit {
            AngleUnit::Radians => Some(degrees_if_radians),
            AngleUnit::Degrees => Some(raw),
            AngleUnit::Undetermined => None,
        };
        AngleReading {
            raw,
            degrees_if_radians,
            degrees_if_degrees: raw,
            unit,
            degrees,
        }
    }

    /// 스테이지 기울기 규칙(잠정): 절댓값이 1.1 이하면 라디안(0은 어느 쪽이든 0°), 1.1 초과 90 이하면 도,
    /// 그 밖은 판단 보류.
    pub fn stage_tilt(raw: f64) -> AngleReading {
        let magnitude = raw.abs();
        let unit = if !raw.is_finite() {
            AngleUnit::Undetermined
        } else if magnitude <= TILT_RADIAN_MAX_ABS {
            AngleUnit::Radians
        } else if magnitude <= TILT_DEGREE_MAX_ABS {
            AngleUnit::Degrees
        } else {
            AngleUnit::Undetermined
        };
        AngleReading::with_unit(raw, unit)
    }

    /// 일반 각도 규칙(잠정, 스캔 회전·보정 각도용): 절댓값이 2π 이하면 라디안, 2π 초과 360 이하면 도,
    /// 그 밖은 판단 보류.
    pub fn general(raw: f64) -> AngleReading {
        let magnitude = raw.abs();
        let unit = if !raw.is_finite() {
            AngleUnit::Undetermined
        } else if magnitude <= std::f64::consts::TAU + 1e-9 {
            AngleUnit::Radians
        } else if magnitude <= 360.0 {
            AngleUnit::Degrees
        } else {
            AngleUnit::Undetermined
        };
        AngleReading::with_unit(raw, unit)
    }

    /// 값에 붙은 단위 글자(rad, deg, °)가 있으면 그것을 따르고, 없으면 스테이지 기울기 규칙을 쓴다.
    pub fn stage_tilt_of(fact: &Fact) -> Option<AngleReading> {
        let raw = fact.number?;
        Some(unit_hint(&fact.suffix).map_or_else(
            || AngleReading::stage_tilt(raw),
            |u| AngleReading::with_unit(raw, u),
        ))
    }

    /// 값에 붙은 단위 글자가 있으면 그것을 따르고, 없으면 일반 각도 규칙을 쓴다.
    pub fn general_of(fact: &Fact) -> Option<AngleReading> {
        let raw = fact.number?;
        Some(unit_hint(&fact.suffix).map_or_else(
            || AngleReading::general(raw),
            |u| AngleReading::with_unit(raw, u),
        ))
    }

    /// 한 줄 설명. 예: "0.907571 → 라디안으로 읽어 52.00° (도로 읽으면 0.91°)".
    pub fn describe(&self) -> String {
        match self.unit {
            AngleUnit::Radians => format!(
                "{} → 라디안으로 읽어 {:.2}° (도로 읽으면 {:.2}°)",
                self.raw, self.degrees_if_radians, self.degrees_if_degrees
            ),
            AngleUnit::Degrees => format!(
                "{} → 도로 읽어 {:.2}° (라디안으로 읽으면 {:.2}°)",
                self.raw, self.degrees_if_degrees, self.degrees_if_radians
            ),
            AngleUnit::Undetermined => format!(
                "{} → 단위 판단 보류 (라디안이면 {:.2}°, 도이면 {:.2}°)",
                self.raw, self.degrees_if_radians, self.degrees_if_degrees
            ),
        }
    }
}

fn unit_hint(suffix: &str) -> Option<AngleUnit> {
    let s = suffix.trim().to_lowercase();
    if s.starts_with("rad") {
        Some(AngleUnit::Radians)
    } else if s.starts_with("deg") || s.starts_with('°') || s.starts_with('도') {
        Some(AngleUnit::Degrees)
    } else {
        None
    }
}

/// CASE 잠정 추정 결과.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CaseGuess {
    /// CASE 1(정면 90° 관찰): 이온빔, 스테이지 기울기 52°.
    Case1,
    /// CASE 2(52° 비스듬히 관찰): 이온빔, 스테이지 기울기 0°.
    Case2,
    /// 이온빔이지만 스테이지 기울기가 두 CASE와 다르다.
    OtherTilt,
    /// 전자빔으로 찍었다.
    NotIonBeam,
    /// 정보가 모자라 판단할 수 없다.
    Undetermined,
}

impl CaseGuess {
    /// 화면에 보일 이름.
    pub fn label(self) -> &'static str {
        match self {
            CaseGuess::Case1 => "CASE 1(정면 90° 관찰)",
            CaseGuess::Case2 => "CASE 2(52° 비스듬히 관찰)",
            CaseGuess::OtherTilt => "두 CASE와 다름",
            CaseGuess::NotIonBeam => "이온빔 아님",
            CaseGuess::Undetermined => "판단 불가",
        }
    }
}

/// CASE 잠정 추정과 그 근거.
#[derive(Debug, Clone, PartialEq)]
pub struct CaseEstimate {
    /// 추정.
    pub guess: CaseGuess,
    /// 빔 종류.
    pub beam: BeamKind,
    /// 판단에 쓴 스테이지 기울기 읽기.
    pub stage_tilt: Option<AngleReading>,
    /// 판단에 쓴 스테이지 기울기의 출처.
    pub tilt_source: Option<Source>,
    /// 근거 문장(한국어). 화면에 그대로 보일 수 있다.
    pub reasons: Vec<String>,
}

/// 빔 종류와 스테이지 기울기로 CASE를 잠정 추정한다.
///
/// 이온빔이고 스테이지 기울기가 52°±2°면 CASE 1, 0°±2°면 CASE 2, 이온빔인데 그 밖의 기울기면 "두 CASE와 다름",
/// 전자빔이면 "이온빔 아님", 정보가 모자라면 "판단 불가"다. 기울기는 `[Stage] StageT`를 쓰고, 없으면 빔 구역의
/// `StageTa`를 쓴다(잠정).
pub fn estimate_case(facts: &FeiFacts) -> CaseEstimate {
    let beam = facts.beam_kind();
    let mut reasons: Vec<String> = Vec::new();

    match (&facts.beam, beam) {
        (Some(f), BeamKind::Ion) => reasons.push(format!("빔: {} → 이온빔.", f.copy_line())),
        (Some(f), BeamKind::Electron) => reasons.push(format!("빔: {} → 전자빔.", f.copy_line())),
        (Some(f), BeamKind::Unknown) => reasons.push(format!(
            "빔: {} → IBeam(이온빔)도 EBeam(전자빔)도 아닌 값이라 빔 종류를 알 수 없습니다.",
            f.copy_line()
        )),
        (None, _) => {
            reasons.push("빔: [Beam] Beam 줄이 없어 빔 종류를 알 수 없습니다.".to_string());
        }
    }

    // 스테이지 기울기: [Stage] StageT가 먼저, 없으면 빔 구역의 StageTa(잠정).
    let (tilt_fact, from_beam_section) = match (&facts.stage_t, &facts.beam_stage_ta) {
        (Some(f), _) if f.number.is_some() => (Some(f), false),
        (_, Some(f)) if f.number.is_some() => (Some(f), true),
        (Some(f), _) => (Some(f), false),
        (None, Some(f)) => (Some(f), true),
        (None, None) => (None, false),
    };
    let stage_tilt = tilt_fact.and_then(AngleReading::stage_tilt_of);
    match (tilt_fact, &stage_tilt) {
        (Some(f), Some(reading)) => {
            reasons.push(format!(
                "스테이지 기울기: {} = {}.",
                f.copy_line(),
                reading.describe()
            ));
            if from_beam_section {
                reasons
                    .push("[Stage] StageT가 없어 빔 구역의 StageTa를 썼습니다(잠정).".to_string());
            }
        }
        (Some(f), None) => reasons.push(format!(
            "스테이지 기울기: {} → 숫자로 읽을 수 없습니다.",
            f.copy_line()
        )),
        (None, _) => {
            reasons.push(
                "스테이지 기울기: [Stage] StageT도 빔 구역의 StageTa도 없습니다.".to_string(),
            );
        }
    }
    // 두 기록이 모두 있고 서로 다르면 알린다(어느 쪽이 맞는지는 실제 TIFF로 확인해야 한다).
    if let (Some(a), Some(b)) = (
        facts
            .stage_t
            .as_ref()
            .and_then(AngleReading::stage_tilt_of)
            .and_then(|r| r.degrees),
        facts
            .beam_stage_ta
            .as_ref()
            .and_then(AngleReading::stage_tilt_of)
            .and_then(|r| r.degrees),
    ) && (a - b).abs() > CASE_TILT_TOLERANCE_DEG
    {
        reasons.push(format!(
            "주의: [Stage] StageT({a:.2}°)와 빔 구역의 StageTa({b:.2}°)가 다릅니다. 두 줄을 모두 옮겨 적어 주세요."
        ));
    }

    let guess = match beam {
        BeamKind::Electron => {
            reasons.push(
                "전자빔으로 찍은 영상입니다. 두 CASE는 모두 이온빔이므로 해당하지 않습니다."
                    .to_string(),
            );
            CaseGuess::NotIonBeam
        }
        BeamKind::Unknown => {
            reasons.push("빔 종류를 알 수 없어 CASE를 판단할 수 없습니다.".to_string());
            CaseGuess::Undetermined
        }
        BeamKind::Ion => match stage_tilt.and_then(|r| r.degrees) {
            None => {
                reasons.push(match stage_tilt {
                    Some(_) => format!(
                        "스테이지 기울기의 단위를 정할 수 없어 CASE를 판단할 수 없습니다(절댓값 {TILT_RADIAN_MAX_ABS} 이하는 라디안, {TILT_DEGREE_MAX_ABS} 이하는 도로 봅니다)."
                    ),
                    None => "스테이지 기울기 값이 없어 CASE를 판단할 수 없습니다.".to_string(),
                });
                CaseGuess::Undetermined
            }
            Some(degrees) => {
                let tolerance = CASE_TILT_TOLERANCE_DEG;
                if (degrees - CASE1_STAGE_TILT_DEG).abs() <= tolerance {
                    reasons.push(format!(
                        "이온빔이고 스테이지 기울기 {degrees:.2}°가 {CASE1_STAGE_TILT_DEG}° ± {tolerance}° 안이므로 CASE 1(정면 90° 관찰)로 추정합니다(잠정)."
                    ));
                    CaseGuess::Case1
                } else if (degrees - CASE2_STAGE_TILT_DEG).abs() <= tolerance {
                    reasons.push(format!(
                        "이온빔이고 스테이지 기울기 {degrees:.2}°가 {CASE2_STAGE_TILT_DEG}° ± {tolerance}° 안이므로 CASE 2(52° 비스듬히 관찰)로 추정합니다(잠정)."
                    ));
                    CaseGuess::Case2
                } else {
                    reasons.push(format!(
                        "이온빔이지만 스테이지 기울기 {degrees:.2}°가 {CASE1_STAGE_TILT_DEG}° ± {tolerance}°도 {CASE2_STAGE_TILT_DEG}° ± {tolerance}°도 아니어서 두 CASE와 다릅니다."
                    ));
                    CaseGuess::OtherTilt
                }
            }
        },
    };

    CaseEstimate {
        guess,
        beam,
        stage_tilt,
        tilt_source: tilt_fact.map(|f| f.source.clone()),
        reasons,
    }
}

/// PixelWidth×ResolutionX와 HFW를 견준 결과.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct HfwCheck {
    /// 픽셀 폭(미터).
    pub pixel_width_m: f64,
    /// 가로 화소 수.
    pub resolution_x: f64,
    /// 가로 화소 수를 TIFF 폭에서 가져왔는지(`[Image] ResolutionX`가 없을 때).
    pub resolution_from_tiff: bool,
    /// 픽셀 폭 × 가로 화소 수(미터).
    pub product_m: f64,
    /// HFW(미터).
    pub hfw_m: f64,
    /// 상대 차이 |곱 − HFW| / HFW.
    pub relative_difference: f64,
    /// 1% 안에서 맞는지.
    pub consistent: bool,
}

/// 픽셀 크기 읽기 결과.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct PixelSize {
    /// 픽셀 폭(nm/px).
    pub width_nm: Option<f64>,
    /// 픽셀 높이(nm/px).
    pub height_nm: Option<f64>,
    /// 픽셀 폭의 출처. HFW에서 계산했으면 HFW의 출처다.
    pub width_source: Option<Source>,
    /// 픽셀 높이의 출처.
    pub height_source: Option<Source>,
    /// 픽셀 폭을 PixelWidth가 아니라 HFW ÷ 가로 화소 수로 계산했는지.
    pub width_from_hfw: bool,
    /// PixelWidth×ResolutionX와 HFW의 일치 검사. 필요한 값이 모자라면 `None`.
    pub hfw_check: Option<HfwCheck>,
    /// 알려 둘 사항(한국어).
    pub notes: Vec<String>,
}

/// 픽셀 크기를 미터로 읽어 nm/px로 돌려준다(공개 자료 기준 길이 단위는 미터 — 잠정).
///
/// `[Scan] PixelWidth`·`PixelHeight`를 먼저 쓰고, 없으면 스캔 구역의 같은 키를 쓴다.
/// 둘 다 없고 HFW와 가로 화소 수가 있으면 HFW ÷ 가로 화소 수로 폭을 계산하고 그 사실을 적는다.
pub fn read_pixel_size(facts: &FeiFacts, image_width: Option<u64>) -> PixelSize {
    let mut out = PixelSize::default();
    // 유한한 양수이고, nm로 바꿔도(×1e9) 유한한 값만 쓴다. 터무니없는 값이 무한대로 번지지 않게 한다.
    let positive = |f: &Option<Fact>| {
        f.as_ref()
            .and_then(|f| f.number)
            .filter(|n| n.is_finite() && *n > 0.0 && (*n * 1e9).is_finite())
    };

    let width_fact = [&facts.pixel_width, &facts.scan_pixel_width]
        .into_iter()
        .find(|f| positive(f).is_some());
    let height_fact = [&facts.pixel_height, &facts.scan_pixel_height]
        .into_iter()
        .find(|f| positive(f).is_some());
    let width_m = width_fact.and_then(positive);
    let height_m = height_fact.and_then(positive);
    out.width_nm = width_m.map(|m| m * 1e9);
    out.height_nm = height_m.map(|m| m * 1e9);
    out.width_source = width_fact
        .and_then(|f| f.as_ref())
        .map(|f| f.source.clone());
    out.height_source = height_fact
        .and_then(|f| f.as_ref())
        .map(|f| f.source.clone());

    // 두 곳의 값이 다르면 알린다.
    for (name, a, b) in [
        ("PixelWidth", &facts.pixel_width, &facts.scan_pixel_width),
        ("PixelHeight", &facts.pixel_height, &facts.scan_pixel_height),
    ] {
        if let (Some(x), Some(y)) = (positive(a), positive(b))
            && (x - y).abs() > x.abs().max(y.abs()) * 1e-3
        {
            out.notes.push(format!(
                "[Scan] {name}({x:e} m)와 스캔 구역의 {name}({y:e} m)가 다릅니다. [Scan]의 값을 썼습니다."
            ));
        }
    }

    let (resolution_x, resolution_from_tiff) = match positive(&facts.resolution_x) {
        Some(r) => (Some(r), false),
        None => (image_width.filter(|&w| w > 0).map(|w| w as f64), true),
    };
    let hfw = positive(&facts.hfw).or_else(|| positive(&facts.hor_fieldsize));
    if let (Some(pixel_width_m), Some(resolution_x), Some(hfw_m)) = (width_m, resolution_x, hfw) {
        let product_m = pixel_width_m * resolution_x;
        let relative_difference = (product_m - hfw_m).abs() / hfw_m;
        let consistent = relative_difference <= HFW_TOLERANCE;
        if !consistent {
            out.notes.push(format!(
                "PixelWidth × 가로 화소 수({product_m:e} m)와 HFW({hfw_m:e} m)가 {:.1}% 다릅니다. 축척을 확인해 주세요.",
                relative_difference * 100.0
            ));
        }
        out.hfw_check = Some(HfwCheck {
            pixel_width_m,
            resolution_x,
            resolution_from_tiff,
            product_m,
            hfw_m,
            relative_difference,
            consistent,
        });
    } else if let (None, Some(resolution_x), Some(hfw_m)) = (width_m, resolution_x, hfw) {
        let nm = hfw_m / resolution_x * 1e9;
        // 나눈 값이 0으로 꺼지거나 넘치면 쓰지 않는다.
        if nm.is_finite() && nm > 0.0 {
            out.width_nm = Some(nm);
            out.width_from_hfw = true;
            // HFW 값이 실제로 온 줄(빔 구역 HFW가 양수가 아니면 [Scan] HorFieldsize)을 출처로 적는다.
            let hfw_fact = if positive(&facts.hfw).is_some() {
                facts.hfw.as_ref()
            } else {
                facts.hor_fieldsize.as_ref()
            };
            out.width_source = hfw_fact.map(|f| f.source.clone());
            out.notes.push(
                "PixelWidth가 없어 HFW ÷ 가로 화소 수로 픽셀 폭을 계산했습니다(잠정).".to_string(),
            );
        }
    }

    for (name, nm) in [("폭", out.width_nm), ("높이", out.height_nm)] {
        if let Some(nm) = nm
            && !(0.001..=1.0e6).contains(&nm)
        {
            out.notes.push(format!(
                "픽셀 {name} {nm:e} nm는 현미경 영상으로 보기 어려운 값입니다. 단위가 미터가 아닐 수 있습니다."
            ));
        }
    }
    if out.width_nm.is_none() && out.height_nm.is_none() {
        out.notes.push(
            "픽셀 크기(PixelWidth, PixelHeight)를 찾지 못했습니다. nm/px를 직접 입력해야 합니다."
                .to_string(),
        );
    }
    out
}

/// 장비 정보로 본 데이터 바 높이.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct MetaDatabar {
    /// `[PrivateFei] DatabarHeight`의 값(화소).
    pub from_key: Option<u64>,
    /// TIFF 높이 − `[Image] ResolutionY`(화소). ResolutionY가 높이보다 작을 때만.
    pub from_resolution: Option<u64>,
    /// 두 값으로 정한 데이터 바 높이(화소). 데이터 바가 없다고 보면 `Some(0)`, 알 수 없으면 `None`.
    pub height: Option<u64>,
    /// 설명(한국어).
    pub note: String,
}

/// 장비 정보에서 데이터 바 높이를 읽는다(잠정). 화소로 본 추정은 [`crate::databar::estimate_databar`]다.
pub fn metadata_databar(facts: &FeiFacts) -> MetaDatabar {
    let from_key = facts
        .databar_height
        .as_ref()
        .and_then(|f| f.number)
        .filter(|n| *n >= 0.0 && n.fract() == 0.0 && *n < 1.0e9)
        .map(|n| n as u64);
    let from_resolution = facts.databar_from_resolution;
    let (height, note) = match (from_key, from_resolution) {
        (Some(k), Some(r)) if k == r => (
            Some(k),
            format!("DatabarHeight {k}행과 TIFF 높이 − ResolutionY {r}행이 같습니다."),
        ),
        (Some(k), Some(r)) if k > 0 => (
            Some(k),
            format!(
                "DatabarHeight는 {k}행인데 TIFF 높이 − ResolutionY는 {r}행입니다. DatabarHeight를 썼습니다. 두 줄을 확인해 주세요."
            ),
        ),
        (Some(k), None) if k > 0 => (
            Some(k),
            format!("DatabarHeight {k}행(ResolutionY로는 확인하지 못함)."),
        ),
        (_, Some(r)) => (
            Some(r),
            format!("TIFF 높이가 ResolutionY보다 {r}행 큽니다. 이 차이를 데이터 바 높이로 봅니다."),
        ),
        (Some(_), None) => (
            Some(0),
            "DatabarHeight가 0입니다. 데이터 바가 없는 것으로 봅니다.".to_string(),
        ),
        (None, None) => (
            None,
            "장비 정보에 데이터 바 높이 단서가 없습니다.".to_string(),
        ),
    };
    MetaDatabar {
        from_key,
        from_resolution,
        height,
        note,
    }
}

/// 장비 정보 읽기를 한 번에 한 결과.
#[derive(Debug, Clone, PartialEq)]
pub struct FeiInfo {
    /// 모은 메타 블록.
    pub blocks: Vec<MetaBlock>,
    /// 뽑은 값들.
    pub facts: FeiFacts,
    /// CASE 잠정 추정.
    pub case: CaseEstimate,
    /// 픽셀 크기.
    pub pixel: PixelSize,
    /// 장비 정보로 본 데이터 바.
    pub databar: MetaDatabar,
    /// 알려 둘 사항(한국어).
    pub warnings: Vec<String>,
}

/// FEI 장비 정보 태그(34680·34682) 하나의 상태.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FeiTagState {
    /// INI 장비 정보(이름 있는 구역과 `키=값`)가 들어 있다.
    Ini,
    /// base64로 인코딩한 XML이 들어 있다(xT 14.5 이후 Hydra·PFIB의 34680).
    Base64Xml,
    /// 태그는 있지만 값이 비어 있다(count 1의 빈 글 — Auto Slice&View 슬라이스 영상에서 흔하다).
    Empty,
    /// 그 밖의 내용(구역 없는 글, 읽을 수 없는 값 등).
    Other,
}

/// 최상위 쪽에 있는 FEI 장비 정보 태그 하나.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FeiTagStatus {
    /// 최상위 쪽 번호(0부터).
    pub page: usize,
    /// 쪽 이름. 예: "1쪽".
    pub location: String,
    /// 태그 번호(34680 또는 34682).
    pub tag: u16,
    /// 태그 값 개수.
    pub count: u64,
    /// 상태.
    pub state: FeiTagState,
}

/// 최상위 쪽(축소판 포함)의 34680·34682 태그마다 상태를 돌려준다. 쪽 순서, 그 안에서는 파일에 적힌 순서다.
/// `blocks`는 같은 파일의 [`collect_blocks`] 결과다.
pub fn fei_tag_states(file: &TiffFile, blocks: &[MetaBlock]) -> Vec<FeiTagStatus> {
    let mut out = Vec::new();
    for page in file.all_ifds() {
        if page.kind != IfdKind::Main {
            continue;
        }
        for entry in page
            .entries
            .iter()
            .filter(|e| matches!(e.tag, TAG_FEI_SFEG | TAG_FEI_HELIOS))
        {
            let block = blocks
                .iter()
                .find(|b| b.page == page.index && b.location == page.label && b.tag == entry.tag);
            let state = match block {
                Some(b) => match b.kind {
                    MetaKind::Ini => FeiTagState::Ini,
                    MetaKind::Base64Xml => FeiTagState::Base64Xml,
                    MetaKind::Xml | MetaKind::Text => FeiTagState::Other,
                },
                // 블록이 없으면 글이 비었거나(빈 태그) 글로 읽을 수 없는 값이다.
                None => {
                    let empty = matches!(entry.field_type, 1 | 2 | 7)
                        && entry.text().is_some_and(|t| {
                            t.text
                                .trim_matches(|c: char| c == '\0' || c.is_whitespace())
                                .is_empty()
                        });
                    if empty {
                        FeiTagState::Empty
                    } else {
                        FeiTagState::Other
                    }
                }
            };
            out.push(FeiTagStatus {
                page: page.index,
                location: page.label.clone(),
                tag: entry.tag,
                count: entry.count,
                state,
            });
        }
    }
    out
}

/// TIFF 구조에서 장비 정보를 모두 읽는다: 블록 모으기 → 값 뽑기 → CASE·픽셀 크기·데이터 바.
pub fn read_fei(file: &TiffFile) -> FeiInfo {
    let blocks = collect_blocks(file);
    let main = file.main();
    let facts = extract_facts(&blocks, file.main_page, main.and_then(|p| p.height));
    let case = estimate_case(&facts);
    let pixel = read_pixel_size(&facts, main.and_then(|p| p.width));
    let databar = metadata_databar(&facts);

    let mut warnings = Vec::new();
    let tags = fei_tag_states(file, &blocks);
    // FEI 장비 정보가 "있다"는 것은 34680·34682 가운데 실제 INI 블록이 있다는 뜻이다.
    let has_fei_tag = tags.iter().any(|t| t.state == FeiTagState::Ini);
    if tags.is_empty() {
        warnings.push(
            "FEI 장비 정보 태그(34682 FEI_HELIOS, 34680 FEI_SFEG)가 없습니다. 다른 프로그램으로 다시 저장한 파일이면 장비 정보가 사라졌을 수 있습니다."
                .to_string(),
        );
    } else if !has_fei_tag {
        let named = |state: FeiTagState| -> Vec<String> {
            tags.iter()
                .filter(|t| t.state == state)
                .map(|t| format!("{} {}({})", t.location, t.tag, crate::tags::tag_name(t.tag)))
                .collect()
        };
        let empty = named(FeiTagState::Empty);
        let base64 = named(FeiTagState::Base64Xml);
        let other = named(FeiTagState::Other);
        if !empty.is_empty() {
            warnings.push(format!(
                "FEI 장비 정보 태그가 비어 있습니다({}; Slice&View 슬라이스 영상 등). 이 파일만으로는 빔·기울기·픽셀 크기를 알 수 없습니다. 같은 세션의 다른 영상 값을 쓰거나 nm/px를 직접 넣으세요.",
                empty.join(", ")
            ));
        }
        if !base64.is_empty() {
            warnings.push(format!(
                "FEI 장비 정보 태그 {}에는 INI가 아니라 base64로 인코딩한 XML이 들어 있습니다. 풀어 쓴 XML은 장비 정보 전체 텍스트에서 볼 수 있지만, INI 장비 정보(34682 FEI_HELIOS)가 없어 값을 자동으로 읽지 못했습니다.",
                base64.join(", ")
            ));
        }
        if !other.is_empty() {
            warnings.push(format!(
                "FEI 장비 정보 태그({})는 있지만 INI 꼴([구역]과 키=값)이 아니어서 알려진 항목을 하나도 읽지 못했습니다. 태그 원문을 확인해 주세요.",
                other.join(", ")
            ));
        }
    } else if facts.is_empty() {
        warnings.push(
            "FEI 장비 정보 태그는 있지만 알려진 항목을 하나도 읽지 못했습니다. 태그 원문을 확인해 주세요.".to_string(),
        );
    }
    for block in &blocks {
        if block.truncated {
            warnings.push(format!(
                "{} 태그 {}({})의 텍스트가 한도나 파일 끝에서 잘렸습니다.",
                block.location, block.tag, block.tag_name
            ));
        }
        if block.lines_truncated {
            warnings.push(format!(
                "{} 태그 {}({})는 줄이 너무 많아 앞의 {MAX_PARSED_LINES}줄만 나눠 읽었습니다.",
                block.location, block.tag, block.tag_name
            ));
        }
        let total = block.text.chars().count();
        let spots = block.replaced.saturating_add(block.latin1_spots);
        if block.replaced > 0 && block.replaced.saturating_mul(10) > total {
            warnings.push(format!(
                "{} 태그 {}({})에서 읽을 수 없는 글자가 {}개 나왔습니다({} 중). 텍스트가 아닐 수 있습니다.",
                block.location, block.tag, block.tag_name, block.replaced, total
            ));
        } else if spots > 0 {
            // 글자 몇 개만 깨진 경우. 옮겨 적을 숫자 줄(ASCII)은 혼합 읽기·바꾸기의 영향을 받지 않는다.
            warnings.push(format!(
                "{} 태그 {}({}): 장비 정보에 읽을 수 없는 글자가 {spots}곳 있습니다. 한글 등이 깨져 보일 수 있습니다. 숫자 줄에는 영향이 없습니다.",
                block.location, block.tag, block.tag_name
            ));
        }
    }

    FeiInfo {
        blocks,
        facts,
        case,
        pixel,
        databar,
        warnings,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn block(tag: u16, text: &str) -> MetaBlock {
        MetaBlock::from_text(0, "1쪽", tag, text::decode_text(text.as_bytes()), false)
    }

    #[test]
    fn split_lines_handles_all_line_endings() {
        assert_eq!(split_lines("a\r\nb\nc\rd"), vec!["a", "b", "c", "d"]);
        assert_eq!(split_lines("a\r\n\r\nb\n"), vec!["a", "", "b"]);
        assert!(split_lines("").is_empty());
        assert_eq!(split_lines("한글\r\n줄"), vec!["한글", "줄"]);
    }

    #[test]
    fn ini_keeps_order_duplicates_other_lines_and_line_numbers() {
        let text = "free text before\r\nTop=1\r\n[Beam]\r\nHV=30000\r\nBeam = IBeam \r\nnot a pair\r\n[ Stage ]\r\nStageT=0.9\r\nStageT=0.1\r\n[Beam]\r\nHV=5000\r\nEmpty=\r\n=novalue\r\n";
        let b = block(TAG_FEI_HELIOS, text);
        assert_eq!(b.kind, MetaKind::Ini);
        assert_eq!(b.lines.len(), 13);
        assert_eq!(b.line(1), "free text before");
        assert_eq!(b.line(6), "not a pair");
        assert_eq!(b.line(0), "");
        assert_eq!(b.line(99), "");
        let names: Vec<&str> = b.sections.iter().map(|s| s.name.as_str()).collect();
        assert_eq!(names, vec!["", "Beam", "Stage", "Beam"]);
        assert_eq!(b.sections[0].line, 0);
        assert_eq!(b.sections[1].line, 3);

        // 대소문자를 가리지 않고, 값의 앞뒤 공백은 뺀다.
        let beam = b.get("beam", "BEAM").unwrap();
        assert_eq!((beam.value.as_str(), beam.line), ("IBeam", 5));
        // 같은 구역·키가 여러 번 나오면 순서대로 모두 남는다.
        let hv: Vec<(&str, usize)> = b
            .get_all("Beam", "HV")
            .iter()
            .map(|e| (e.value.as_str(), e.line))
            .collect();
        assert_eq!(hv, vec![("30000", 4), ("5000", 11)]);
        let tilt: Vec<(&str, &str, usize)> = b
            .find_key("staget")
            .iter()
            .map(|h| (h.section, h.value, h.line))
            .collect();
        assert_eq!(tilt, vec![("Stage", "0.9", 8), ("Stage", "0.1", 9)]);
        assert_eq!(b.get("Beam", "Empty").unwrap().value, "");
        assert!(b.get("Beam", "").is_none());
        assert_eq!(b.get("", "Top").unwrap().value, "1");
        assert!(b.get("Stage", "HV").is_none());
    }

    #[test]
    fn value_with_equal_sign_keeps_everything_after_the_first_one() {
        let b = block(
            TAG_FEI_HELIOS,
            "[User]\r\nUserText=SAMPLE synthetic CD=512.3nm\r\n",
        );
        assert_eq!(
            b.get("User", "UserText").unwrap().value,
            "SAMPLE synthetic CD=512.3nm"
        );
    }

    #[test]
    fn kind_detection() {
        assert_eq!(
            block(TAG_XMP, "<?xpacket begin?><x:xmpmeta a=\"1\"/>").kind,
            MetaKind::Xml
        );
        assert_eq!(
            block(TAG_FEI_TITAN, "  <Metadata><a>1</a></Metadata>").kind,
            MetaKind::Xml
        );
        assert_eq!(
            block(TAG_IMAGE_DESCRIPTION, "ImageJ=1.53\nimages=3\n").kind,
            MetaKind::Text
        );
        assert_eq!(
            block(TAG_IMAGE_DESCRIPTION, "[Beam]\nBeam=EBeam\n").kind,
            MetaKind::Ini
        );
        // 34680·34682라도 이름 있는 구역과 항목이 없으면 INI가 아니다.
        assert_eq!(
            block(TAG_FEI_SFEG, "no structure at all").kind,
            MetaKind::Text
        );
        assert_eq!(block(TAG_FEI_HELIOS, "a=1\nb=2\n").kind, MetaKind::Text);
        assert_eq!(block(TAG_FEI_HELIOS, "[Empty]\n").kind, MetaKind::Text);
        assert_eq!(
            block(TAG_FEI_HELIOS, "[Beam]\nBeam=IBeam\n").kind,
            MetaKind::Ini
        );
        // XML 속성은 키=값으로 읽지 않는다.
        assert!(
            block(TAG_XMP, "<a b=\"1\">\n<c d=\"2\"/>")
                .sections
                .is_empty()
        );
    }

    /// 시험용 base64 인코더(표준 글자표, `=` 채움).
    fn encode_base64(data: &[u8]) -> String {
        const TABLE: &[u8; 64] =
            b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
        let mut out = String::new();
        for chunk in data.chunks(3) {
            let b = [
                chunk[0],
                chunk.get(1).copied().unwrap_or(0),
                chunk.get(2).copied().unwrap_or(0),
            ];
            let n = u32::from(b[0]) << 16 | u32::from(b[1]) << 8 | u32::from(b[2]);
            for i in 0..4 {
                if i <= chunk.len() {
                    out.push(char::from(TABLE[(n >> (18 - 6 * i) & 63) as usize]));
                } else {
                    out.push('=');
                }
            }
        }
        out
    }

    #[test]
    fn base64_round_trip_and_lenient_end() {
        for data in [
            &b""[..],
            b"a",
            b"ab",
            b"abc",
            b"abcd",
            b"\xEF\xBB\xBF<?xml?>",
        ] {
            assert_eq!(decode_base64(&encode_base64(data)).unwrap(), data);
        }
        assert_eq!(encode_base64(b"\xEF\xBB\xBF<?xml"), "77u/PD94bWw=");
        assert_eq!(decode_base64(" 77u/\r\nPD94 ").unwrap(), b"\xEF\xBB\xBF<?x");
        // 끝이 잘려도 풀 수 있는 데까지 푼다.
        assert_eq!(decode_base64("PD94bW").unwrap(), b"<?xm");
        assert_eq!(decode_base64("PD94b").unwrap(), b"<?x");
        // base64가 아닌 글자, = 뒤의 글자.
        assert!(decode_base64("PD9*").is_none());
        assert!(decode_base64("PD==PD94").is_none());
        assert!(decode_base64("한글").is_none());
    }

    #[test]
    fn base64_xml_blocks_are_recognized_and_decoded() {
        let xml = "<?xml version=\"1.0\" encoding=\"utf-8\"?>\r\n<Metadata><Stage><Tilt>0.274032</Tilt></Stage></Metadata>";
        let mut bom = vec![0xEF, 0xBB, 0xBF];
        bom.extend_from_slice(xml.as_bytes());
        for (bytes, prefix) in [(bom, "77u/PD94"), (xml.as_bytes().to_vec(), "PD94")] {
            let encoded = encode_base64(&bytes);
            assert!(encoded.starts_with(prefix), "{encoded}");
            assert!(looks_like_base64_xml(&encoded));
            let b = block(TAG_FEI_SFEG, &encoded);
            assert_eq!(b.kind, MetaKind::Base64Xml);
            assert_eq!(b.kind.label(), "base64 XML");
            // 끝의 = 때문에 "구역 없는 항목"으로 읽히지 않는다.
            assert!(b.sections.is_empty(), "{:?}", b.sections);
            assert_eq!(b.text, encoded, "원문은 그대로 남는다");
            assert_eq!(b.decoded_xml().as_deref(), Some(xml));
        }
        // 잘린 base64도 base64 XML로 보고, 풀 수 있는 데까지 보인다.
        let cut = &encode_base64(xml.as_bytes())[..30];
        let b = block(TAG_FEI_SFEG, cut);
        assert_eq!(b.kind, MetaKind::Base64Xml);
        assert!(b.decoded_xml().unwrap().starts_with("<?xml version"));
        // base64 글자가 아닌 것이 섞이면 base64 XML이 아니다.
        assert!(!looks_like_base64_xml("PD94 hello, world"));
        assert!(!looks_like_base64_xml("QUJD"));
        assert_eq!(block(TAG_FEI_SFEG, "PD94 [x]").kind, MetaKind::Text);
        // INI·XML 블록에는 풀어 쓴 글이 없다.
        assert_eq!(
            block(TAG_FEI_HELIOS, "[Beam]\nBeam=IBeam\n").decoded_xml(),
            None
        );
    }

    #[test]
    fn number_prefix_parsing() {
        assert_eq!(
            parse_number_prefix("0.907571211037051"),
            Some((0.907571211037051, ""))
        );
        assert_eq!(parse_number_prefix(" 3.37e-09 "), Some((3.37e-9, "")));
        assert_eq!(parse_number_prefix("6.7447e-009"), Some((6.7447e-9, "")));
        assert_eq!(parse_number_prefix("0.907571 rad"), Some((0.907571, "rad")));
        assert_eq!(parse_number_prefix("-52°"), Some((-52.0, "°")));
        assert_eq!(parse_number_prefix("+.5"), Some((0.5, "")));
        assert_eq!(parse_number_prefix("30000"), Some((30000.0, "")));
        assert_eq!(parse_number_prefix("5e"), Some((5.0, "e")));
        assert_eq!(parse_number_prefix("12 nm x 3"), Some((12.0, "nm x 3")));
        assert_eq!(parse_number_prefix(""), None);
        assert_eq!(parse_number_prefix("IBeam"), None);
        assert_eq!(parse_number_prefix("-"), None);
        assert_eq!(parse_number_prefix("."), None);
        assert_eq!(parse_number_prefix("1e999"), None);
    }

    #[test]
    fn stage_tilt_rule() {
        let r = AngleReading::stage_tilt(0.907571211037051);
        assert_eq!(r.unit, AngleUnit::Radians);
        assert!((r.degrees.unwrap() - 52.0).abs() < 1e-9);
        assert!((r.degrees_if_degrees - 0.907571211037051).abs() < 1e-15);

        let zero = AngleReading::stage_tilt(0.0);
        assert_eq!(zero.degrees, Some(0.0));

        // 경계: 1.1 이하는 라디안, 1.1 초과 90 이하는 도.
        assert_eq!(AngleReading::stage_tilt(1.1).unit, AngleUnit::Radians);
        assert_eq!(AngleReading::stage_tilt(-1.1).unit, AngleUnit::Radians);
        assert_eq!(AngleReading::stage_tilt(1.1000001).unit, AngleUnit::Degrees);
        let deg = AngleReading::stage_tilt(52.0);
        assert_eq!((deg.unit, deg.degrees), (AngleUnit::Degrees, Some(52.0)));
        assert_eq!(AngleReading::stage_tilt(90.0).unit, AngleUnit::Degrees);
        assert_eq!(AngleReading::stage_tilt(-52.0).degrees, Some(-52.0));
        let far = AngleReading::stage_tilt(90.5);
        assert_eq!((far.unit, far.degrees), (AngleUnit::Undetermined, None));
        assert_eq!(
            AngleReading::stage_tilt(f64::NAN).unit,
            AngleUnit::Undetermined
        );
        assert!(far.describe().contains("판단 보류"));
        assert!(r.describe().contains("52.00°"));
    }

    #[test]
    fn general_angle_rule() {
        assert_eq!(
            AngleReading::general(std::f64::consts::PI).unit,
            AngleUnit::Radians
        );
        assert_eq!(
            AngleReading::general(std::f64::consts::TAU).unit,
            AngleUnit::Radians
        );
        let d = AngleReading::general(180.0);
        assert_eq!((d.unit, d.degrees), (AngleUnit::Degrees, Some(180.0)));
        assert_eq!(AngleReading::general(400.0).unit, AngleUnit::Undetermined);
    }

    fn facts_from(text: &str, height: Option<u64>) -> FeiFacts {
        let blocks = vec![block(TAG_FEI_HELIOS, text)];
        extract_facts(&blocks, 0, height)
    }

    #[test]
    fn unit_suffix_overrides_the_magnitude_rule() {
        let f = facts_from("[Beam]\nBeam=IBeam\n[Stage]\nStageT=0.5 deg\n", None);
        let reading = AngleReading::stage_tilt_of(f.stage_t.as_ref().unwrap()).unwrap();
        assert_eq!(
            (reading.unit, reading.degrees),
            (AngleUnit::Degrees, Some(0.5))
        );
        assert_eq!(estimate_case(&f).guess, CaseGuess::Case2);
        let f = facts_from("[Beam]\nBeam=IBeam\n[Stage]\nStageT=0.907571 rad\n", None);
        assert_eq!(estimate_case(&f).guess, CaseGuess::Case1);
    }

    #[test]
    fn facts_follow_the_beam_and_scan_section_names() {
        let text = "[Beam]\nHV=30000\nSpot=\nScanRotation=0\nBeam=IBeam\nScan=IScan\n\
                    [IBeam]\nHV=30000\nHFW=1.035264e-05\nVFW=6.90176e-06\nBeamCurrent=4e-11\nScanRotation=0.1\nStageTa=0.9075\nStageTb=0\nTiltCorrectionIsOn=no\nTiltCorrectionAngle=0\n\
                    [EBeam]\nHV=5000\nStageTa=0.1\nTiltCorrectionIsOn=yes\nPreTilt=0.2\n\
                    [Scan]\nPixelWidth=3.37e-09\nPixelHeight=3.37e-09\nHorFieldsize=1.035264e-05\nVerFieldsize=6.90176e-06\n\
                    [IScan]\nPixelWidth=3.37e-09\nPixelHeight=3.37e-09\n\
                    [Stage]\nStageT=0.907571211037051\nStageTb=0\nSpecTilt=0\n\
                    [Image]\nResolutionX=3072\nResolutionY=2048\n\
                    [PrivateFei]\nBitShift=0\nDataBarSelected=HV HFW\nDataBarAvailable=HV HFW WD\nDatabarHeight=140\n\
                    [System]\nType=DualBeam\nSystemType=Helios 5\nSoftware=1.2.3\nBuildNr=42\nDnumber=D1\n\
                    [User]\nDate=11/27/2026\nTime=10:15:30 AM\nUser=sample\nUserText=hello CD=512.3nm\nUserTextUnicode=680065006C006C006F00\n\
                    [Detectors]\nNumber=1\nName=CDEM\nMode=SE\n";
        let f = facts_from(text, Some(2188));
        assert_eq!(f.beam_kind(), BeamKind::Ion);
        assert_eq!(f.beam_section.as_deref(), Some("IBeam"));
        assert_eq!(f.scan_section.as_deref(), Some("IScan"));
        // 빔 구역의 값은 [IBeam]에서 온다([EBeam]이 아니라).
        assert_eq!(f.beam_hv.as_ref().unwrap().number, Some(30000.0));
        assert_eq!(f.beam_stage_ta.as_ref().unwrap().source.section, "IBeam");
        assert_eq!(f.beam_stage_ta.as_ref().unwrap().number, Some(0.9075));
        assert_eq!(f.beam_scan_rotation.as_ref().unwrap().number, Some(0.1));
        assert_eq!(f.scan_rotation.as_ref().unwrap().number, Some(0.0));
        assert_eq!(f.hfw.as_ref().unwrap().number, Some(1.035264e-05));
        assert_eq!(f.stage_t.as_ref().unwrap().number, Some(0.907571211037051));
        assert_eq!(f.spec_tilt.len(), 1);
        assert_eq!(f.pre_tilt.len(), 1);
        assert_eq!(f.pre_tilt[0].source.section, "EBeam");
        // 기울기 보정은 어느 구역에 있든 모두 모은다.
        let on: Vec<(String, Option<bool>)> = f
            .tilt_correction_is_on
            .iter()
            .map(|x| (x.source.section.clone(), x.as_bool()))
            .collect();
        assert_eq!(
            on,
            vec![
                ("IBeam".to_string(), Some(false)),
                ("EBeam".to_string(), Some(true))
            ]
        );
        assert_eq!(f.tilt_correction_angle.len(), 1);
        assert_eq!(f.databar_height.as_ref().unwrap().number, Some(140.0));
        assert_eq!(f.databar_from_resolution, Some(140));
        assert_eq!(f.spot.as_ref().unwrap().raw, "");
        assert_eq!(f.spot.as_ref().unwrap().number, None);
        assert_eq!(f.detector_name.as_ref().unwrap().raw, "CDEM");
        assert_eq!(f.user_text.as_ref().unwrap().raw, "hello CD=512.3nm");
        assert_eq!(f.user_text_unicode_decoded.as_deref(), Some("hello"));
        assert_eq!(f.system_type.as_ref().unwrap().raw, "Helios 5");

        // 출처: 태그, 구역, 키, 원문 줄, 줄 번호.
        let s = &f.stage_t.as_ref().unwrap().source;
        assert_eq!(
            (s.tag, s.tag_name, s.section.as_str(), s.key.as_str()),
            (34682, "FEI_HELIOS", "Stage", "StageT")
        );
        assert_eq!(s.raw_line, "StageT=0.907571211037051");
        assert_eq!(s.line, 31);
        assert_eq!(s.label(), "FEI_HELIOS(34682) [Stage] StageT · 31번째 줄");
        assert_eq!(
            f.stage_t.as_ref().unwrap().copy_line(),
            "[Stage] StageT=0.907571211037051"
        );

        let case = estimate_case(&f);
        assert_eq!(case.guess, CaseGuess::Case1);
        assert_eq!(case.beam, BeamKind::Ion);
        assert!(case.reasons.iter().any(|r| r.contains("CASE 1")));

        let pixel = read_pixel_size(&f, Some(3072));
        assert!((pixel.width_nm.unwrap() - 3.37).abs() < 1e-12);
        assert!((pixel.height_nm.unwrap() - 3.37).abs() < 1e-12);
        let check = pixel.hfw_check.unwrap();
        assert!(check.consistent);
        assert!(!check.resolution_from_tiff);
        assert!(check.relative_difference < 1e-9);
        assert!(pixel.notes.is_empty());

        let bar = metadata_databar(&f);
        assert_eq!(
            (bar.from_key, bar.from_resolution, bar.height),
            (Some(140), Some(140), Some(140))
        );

        let groups = f.groups();
        assert_eq!(groups[0].title, "빔 종류");
        assert_eq!(groups[0].facts.len(), 2);
        assert!(!f.is_empty());
    }

    #[test]
    fn case_rules() {
        let case = |text: &str| estimate_case(&facts_from(text, None)).guess;
        // CASE 2: 이온빔, 스테이지 0°.
        assert_eq!(
            case("[Beam]\nBeam=IBeam\n[Stage]\nStageT=0\n"),
            CaseGuess::Case2
        );
        // 허용 오차 2° 경계(라디안): 50°는 CASE 1, 49.9°는 다름, 2°는 CASE 2, 2.1°는 다름.
        let rad = |deg: f64| deg.to_radians();
        assert_eq!(
            case(&format!(
                "[Beam]\nBeam=IBeam\n[Stage]\nStageT={}\n",
                rad(50.01)
            )),
            CaseGuess::Case1
        );
        assert_eq!(
            case(&format!(
                "[Beam]\nBeam=IBeam\n[Stage]\nStageT={}\n",
                rad(53.99)
            )),
            CaseGuess::Case1
        );
        assert_eq!(
            case(&format!(
                "[Beam]\nBeam=IBeam\n[Stage]\nStageT={}\n",
                rad(49.9)
            )),
            CaseGuess::OtherTilt
        );
        assert_eq!(
            case(&format!(
                "[Beam]\nBeam=IBeam\n[Stage]\nStageT={}\n",
                rad(1.99)
            )),
            CaseGuess::Case2
        );
        assert_eq!(
            case(&format!(
                "[Beam]\nBeam=IBeam\n[Stage]\nStageT={}\n",
                rad(2.1)
            )),
            CaseGuess::OtherTilt
        );
        assert_eq!(
            case(&format!(
                "[Beam]\nBeam=IBeam\n[Stage]\nStageT={}\n",
                rad(-1.0)
            )),
            CaseGuess::Case2
        );
        // 도로 적힌 값(1.1 초과)도 읽는다.
        assert_eq!(
            case("[Beam]\nBeam=IBeam\n[Stage]\nStageT=52\n"),
            CaseGuess::Case1
        );
        assert_eq!(
            case("[Beam]\nBeam=IBeam\n[Stage]\nStageT=45\n"),
            CaseGuess::OtherTilt
        );
        // 전자빔은 기울기와 상관없이 "이온빔 아님".
        assert_eq!(
            case("[Beam]\nBeam=EBeam\n[Stage]\nStageT=0.907571211037051\n"),
            CaseGuess::NotIonBeam
        );
        assert_eq!(case("[Beam]\nBeam=ebeam\n"), CaseGuess::NotIonBeam);
        // 정보가 모자라면 판단 불가.
        assert_eq!(case("[Beam]\nBeam=IBeam\n"), CaseGuess::Undetermined);
        assert_eq!(case("[Stage]\nStageT=0\n"), CaseGuess::Undetermined);
        assert_eq!(
            case("[Beam]\nBeam=NavCam\n[Stage]\nStageT=0\n"),
            CaseGuess::Undetermined
        );
        assert_eq!(
            case("[Beam]\nBeam=IBeam\n[Stage]\nStageT=120\n"),
            CaseGuess::Undetermined
        );
        assert_eq!(
            case("[Beam]\nBeam=IBeam\n[Stage]\nStageT=abc\n"),
            CaseGuess::Undetermined
        );
        assert_eq!(case(""), CaseGuess::Undetermined);
    }

    #[test]
    fn case_falls_back_to_beam_section_tilt_and_reports_disagreement() {
        let f = facts_from(
            "[Beam]\nBeam=IBeam\n[IBeam]\nStageTa=0.907571211037051\n",
            None,
        );
        let case = estimate_case(&f);
        assert_eq!(case.guess, CaseGuess::Case1);
        assert_eq!(case.tilt_source.as_ref().unwrap().key, "StageTa");
        assert!(
            case.reasons
                .iter()
                .any(|r| r.contains("StageTa를 썼습니다"))
        );

        let f = facts_from(
            "[Beam]\nBeam=IBeam\n[IBeam]\nStageTa=0\n[Stage]\nStageT=0.907571211037051\n",
            None,
        );
        let case = estimate_case(&f);
        assert_eq!(case.guess, CaseGuess::Case1);
        assert!(case.reasons.iter().any(|r| r.starts_with("주의")));
    }

    #[test]
    fn pixel_size_fallbacks_and_mismatch() {
        // [Scan]에 없으면 스캔 구역에서.
        let f = facts_from(
            "[Beam]\nBeam=IBeam\nScan=IScan\n[IScan]\nPixelWidth=1e-08\nPixelHeight=2e-08\n",
            None,
        );
        let p = read_pixel_size(&f, None);
        assert!((p.width_nm.unwrap() - 10.0).abs() < 1e-9);
        assert!((p.height_nm.unwrap() - 20.0).abs() < 1e-9);
        assert_eq!(p.width_source.as_ref().unwrap().section, "IScan");
        assert!(p.hfw_check.is_none());

        // HFW와 2% 다르면 맞지 않는다고 알린다. 가로 화소 수는 TIFF 폭에서 가져온다.
        let f = facts_from(
            "[Beam]\nBeam=IBeam\n[IBeam]\nHFW=1.02e-05\n[Scan]\nPixelWidth=1e-08\n",
            None,
        );
        let p = read_pixel_size(&f, Some(1000));
        let check = p.hfw_check.unwrap();
        assert!(!check.consistent);
        assert!(check.resolution_from_tiff);
        assert!((check.relative_difference - 0.0196078431372549).abs() < 1e-9);
        assert!(p.notes.iter().any(|n| n.contains("HFW")));

        // 0.9% 차이는 맞는 것으로 본다.
        let f = facts_from(
            "[Beam]\nBeam=IBeam\n[IBeam]\nHFW=1.009e-05\n[Scan]\nPixelWidth=1e-08\n[Image]\nResolutionX=1000\n",
            None,
        );
        assert!(read_pixel_size(&f, None).hfw_check.unwrap().consistent);

        // PixelWidth가 없으면 HFW ÷ 가로 화소 수.
        let f = facts_from(
            "[Beam]\nBeam=IBeam\n[IBeam]\nHFW=1e-05\n[Image]\nResolutionX=1000\n",
            None,
        );
        let p = read_pixel_size(&f, None);
        assert!(p.width_from_hfw);
        assert!((p.width_nm.unwrap() - 10.0).abs() < 1e-9);
        assert_eq!(p.width_source.as_ref().unwrap().key, "HFW");

        // 아무것도 없으면 직접 입력 안내.
        let p = read_pixel_size(&facts_from("[Beam]\nBeam=IBeam\n", None), Some(100));
        assert!(p.width_nm.is_none() && p.height_nm.is_none());
        assert!(p.notes.iter().any(|n| n.contains("직접 입력")));

        // 0이나 음수는 값으로 치지 않는다.
        let p = read_pixel_size(
            &facts_from("[Scan]\nPixelWidth=0\nPixelHeight=-1\n", None),
            None,
        );
        assert!(p.width_nm.is_none() && p.height_nm.is_none());
    }

    #[test]
    fn databar_from_metadata() {
        let bar = |text: &str, h: Option<u64>| metadata_databar(&facts_from(text, h));
        let both = bar(
            "[Image]\nResolutionY=2048\n[PrivateFei]\nDatabarHeight=140\n",
            Some(2188),
        );
        assert_eq!(both.height, Some(140));
        let only_resolution = bar("[Image]\nResolutionY=2048\n", Some(2188));
        assert_eq!(
            (only_resolution.from_key, only_resolution.height),
            (None, Some(140))
        );
        let disagree = bar(
            "[Image]\nResolutionY=2048\n[PrivateFei]\nDatabarHeight=79\n",
            Some(2188),
        );
        assert_eq!(disagree.height, Some(79));
        assert!(disagree.note.contains("확인"));
        let none = bar(
            "[Image]\nResolutionY=2188\n[PrivateFei]\nDatabarHeight=0\n",
            Some(2188),
        );
        assert_eq!((none.from_resolution, none.height), (None, Some(0)));
        let zero_key_but_gap = bar(
            "[Image]\nResolutionY=2048\n[PrivateFei]\nDatabarHeight=0\n",
            Some(2188),
        );
        assert_eq!(zero_key_but_gap.height, Some(140));
        assert_eq!(bar("", Some(2188)).height, None);
        // ResolutionY가 높이보다 크거나 정수가 아니면 차이를 내지 않는다.
        assert_eq!(
            bar("[Image]\nResolutionY=4096\n", Some(2188)).from_resolution,
            None
        );
        assert_eq!(
            bar("[Image]\nResolutionY=20.5\n", Some(2188)).from_resolution,
            None
        );
    }

    #[test]
    fn hex_utf16_user_text() {
        assert_eq!(decode_hex_utf16le("41004200"), Some("AB".to_string()));
        assert_eq!(decode_hex_utf16le("70C874AC"), Some("조건".to_string()));
        assert_eq!(decode_hex_utf16le("70c874ac"), Some("조건".to_string()));
        assert_eq!(
            decode_hex_utf16le("4100420000000000"),
            Some("AB".to_string())
        );
        assert_eq!(decode_hex_utf16le(""), None);
        assert_eq!(decode_hex_utf16le("410"), None);
        assert_eq!(decode_hex_utf16le("hello world!"), None);
    }

    #[test]
    fn main_page_blocks_take_priority_over_other_pages() {
        let mut first = block(TAG_FEI_HELIOS, "[Beam]\nBeam=EBeam\n");
        first.page = 0;
        let mut second = block(TAG_FEI_HELIOS, "[Beam]\nBeam=IBeam\n[Stage]\nStageT=0\n");
        second.page = 1;
        let blocks = vec![first, second];
        let f = extract_facts(&blocks, 1, None);
        assert_eq!(f.beam_kind(), BeamKind::Ion);
        assert_eq!(f.beam.as_ref().unwrap().source.block, 1);
        let f = extract_facts(&blocks, 0, None);
        assert_eq!(f.beam_kind(), BeamKind::Electron);
        // 주 영상 블록에 없는 값은 다른 블록에서 찾는다.
        assert_eq!(f.stage_t.as_ref().unwrap().source.block, 1);
    }
}
