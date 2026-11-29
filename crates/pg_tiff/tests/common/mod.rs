//! 통합 시험이 함께 쓰는 도우미: fixture 읽기, manifest 읽기, 시험용 TIFF 조립기.
#![allow(dead_code)] // 시험 파일마다 쓰는 것이 다르다.

use std::collections::BTreeMap;
use std::path::PathBuf;

/// `tests/fixtures` 폴더.
pub fn fixture_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests")
        .join("fixtures")
}

/// fixture 파일의 바이트.
pub fn read_fixture(name: &str) -> Vec<u8> {
    let path = fixture_dir().join(name);
    std::fs::read(&path)
        .unwrap_or_else(|e| panic!("fixture {} 를 읽을 수 없습니다: {e}", path.display()))
}

/// 기대 화소(.bin): 리틀 엔디안 u16.
pub fn read_expected(name: &str) -> Vec<u16> {
    let bytes = read_fixture(name);
    assert_eq!(bytes.len() % 2, 0, "{name}: 길이가 홀수");
    bytes
        .as_chunks::<2>()
        .0
        .iter()
        .map(|&b| u16::from_le_bytes(b))
        .collect()
}

/// manifest의 한 줄.
#[derive(Debug, Clone)]
pub struct Case {
    fields: BTreeMap<String, String>,
}

impl Case {
    /// 값이 있으면 돌려준다.
    pub fn opt(&self, key: &str) -> Option<&str> {
        self.fields.get(key).map(String::as_str)
    }

    /// 값을 돌려준다. 없으면 시험 실패.
    pub fn get(&self, key: &str) -> &str {
        self.opt(key)
            .unwrap_or_else(|| panic!("manifest {} 줄에 {key} 가 없습니다", self.file()))
    }

    /// 값을 정수로 돌려준다.
    pub fn num(&self, key: &str) -> u64 {
        self.get(key)
            .parse()
            .unwrap_or_else(|_| panic!("manifest {} 줄의 {key} 가 정수가 아닙니다", self.file()))
    }

    /// 값이 "1"인지.
    pub fn flag(&self, key: &str) -> bool {
        self.opt(key) == Some("1")
    }

    /// 파일 이름.
    pub fn file(&self) -> &str {
        self.fields.get("file").map_or("?", String::as_str)
    }

    /// 지원하지 않는 구성의 fixture인지(오류 문장만 본다).
    pub fn is_error_case(&self) -> bool {
        self.fields.contains_key("error")
    }
}

/// manifest.txt를 읽는다.
pub fn manifest() -> Vec<Case> {
    let text = String::from_utf8(read_fixture("manifest.txt")).expect("manifest.txt는 UTF-8");
    let mut cases = Vec::new();
    for line in text.lines() {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let mut fields = BTreeMap::new();
        for part in line.split('|') {
            let (key, value) = part
                .split_once('=')
                .unwrap_or_else(|| panic!("manifest 줄을 읽을 수 없습니다: {line}"));
            fields.insert(key.to_string(), value.to_string());
        }
        cases.push(Case { fields });
    }
    assert!(
        cases.len() >= 60,
        "manifest가 너무 짧습니다({}줄)",
        cases.len()
    );
    cases
}

/// 항목의 값.
#[derive(Debug, Clone)]
pub enum Payload {
    /// 크기에 따라 항목 안이나 밖에 알아서 둔다.
    Auto(Vec<u8>),
    /// 항목의 값 칸에 이 바이트를 그대로 넣는다(틀린 위치를 일부러 적을 때).
    Slot(Vec<u8>),
}

/// 조립할 항목 하나. 검사를 하지 않으므로 틀린 형식·개수도 넣을 수 있다.
#[derive(Debug, Clone)]
pub struct RawEntry {
    pub tag: u16,
    pub field_type: u16,
    pub count: u64,
    pub payload: Payload,
}

/// 시험용 TIFF 조립기. 클래식·BigTIFF, 리틀·빅 엔디안을 만든다.
pub struct TiffBuilder {
    pub little: bool,
    pub big: bool,
    body: Vec<u8>,
    /// 다음 IFD 위치를 적을 자리.
    link_at: usize,
}

impl TiffBuilder {
    pub fn new(little: bool, big: bool) -> TiffBuilder {
        let mut body = Vec::new();
        body.extend_from_slice(if little { b"II" } else { b"MM" });
        let mut builder = TiffBuilder {
            little,
            big,
            body: Vec::new(),
            link_at: 0,
        };
        if big {
            body.extend(builder.u16s(&[43, 8, 0]));
            builder.link_at = body.len();
            body.extend(builder.u64s(&[0]));
        } else {
            body.extend(builder.u16s(&[42]));
            builder.link_at = body.len();
            body.extend(builder.u32s(&[0]));
        }
        builder.body = body;
        builder
    }

    /// 클래식 리틀 엔디안.
    pub fn classic() -> TiffBuilder {
        TiffBuilder::new(true, false)
    }

    pub fn u16s(&self, values: &[u16]) -> Vec<u8> {
        values
            .iter()
            .flat_map(|v| {
                if self.little {
                    v.to_le_bytes()
                } else {
                    v.to_be_bytes()
                }
            })
            .collect()
    }

    pub fn u32s(&self, values: &[u32]) -> Vec<u8> {
        values
            .iter()
            .flat_map(|v| {
                if self.little {
                    v.to_le_bytes()
                } else {
                    v.to_be_bytes()
                }
            })
            .collect()
    }

    pub fn u64s(&self, values: &[u64]) -> Vec<u8> {
        values
            .iter()
            .flat_map(|v| {
                if self.little {
                    v.to_le_bytes()
                } else {
                    v.to_be_bytes()
                }
            })
            .collect()
    }

    pub fn short(&self, tag: u16, values: &[u16]) -> RawEntry {
        RawEntry {
            tag,
            field_type: 3,
            count: values.len() as u64,
            payload: Payload::Auto(self.u16s(values)),
        }
    }

    pub fn long(&self, tag: u16, values: &[u32]) -> RawEntry {
        RawEntry {
            tag,
            field_type: 4,
            count: values.len() as u64,
            payload: Payload::Auto(self.u32s(values)),
        }
    }

    pub fn long8(&self, tag: u16, values: &[u64]) -> RawEntry {
        RawEntry {
            tag,
            field_type: 16,
            count: values.len() as u64,
            payload: Payload::Auto(self.u64s(values)),
        }
    }

    /// 형식·개수·값 바이트를 그대로 넣는다(개수와 바이트 수가 맞는지 보지 않는다).
    pub fn raw(&self, tag: u16, field_type: u16, count: u64, data: Vec<u8>) -> RawEntry {
        RawEntry {
            tag,
            field_type,
            count,
            payload: Payload::Auto(data),
        }
    }

    /// 바이트 값(형식 1 BYTE, 2 ASCII, 7 UNDEFINED 등)을 그대로 넣는다.
    pub fn bytes(&self, tag: u16, field_type: u16, data: &[u8]) -> RawEntry {
        RawEntry {
            tag,
            field_type,
            count: data.len() as u64,
            payload: Payload::Auto(data.to_vec()),
        }
    }

    pub fn ascii(&self, tag: u16, text: &str) -> RawEntry {
        let mut data = text.as_bytes().to_vec();
        data.push(0);
        self.bytes(tag, 2, &data)
    }

    /// 값 칸에 위치를 직접 적는 항목(위치가 맞는지는 보지 않는다).
    pub fn at_offset(&self, tag: u16, field_type: u16, count: u64, offset: u64) -> RawEntry {
        let slot = if self.big {
            self.u64s(&[offset])
        } else {
            self.u32s(&[offset as u32])
        };
        RawEntry {
            tag,
            field_type,
            count,
            payload: Payload::Slot(slot),
        }
    }

    /// 지금까지의 길이(다음에 붙일 데이터의 위치).
    pub fn position(&self) -> u64 {
        self.body.len() as u64
    }

    /// 데이터를 붙이고 그 위치를 돌려준다.
    pub fn blob(&mut self, data: &[u8]) -> u64 {
        let at = self.body.len() as u64;
        self.body.extend_from_slice(data);
        at
    }

    /// IFD를 붙이고 앞의 IFD(또는 머리말)에서 잇는다. IFD 위치를 돌려준다.
    pub fn ifd(&mut self, entries: &[RawEntry]) -> u64 {
        let (at, next_slot) = self.write_ifd(entries);
        // 앞에서 이 IFD로 잇는다.
        let link = if self.big {
            self.u64s(&[at])
        } else {
            self.u32s(&[at as u32])
        };
        self.body[self.link_at..self.link_at + link.len()].copy_from_slice(&link);
        self.link_at = next_slot;
        at
    }

    /// 어디에서도 잇지 않은 IFD를 붙인다(SubIFD·EXIF처럼 태그가 가리키는 자식용). IFD 위치를 돌려준다.
    pub fn child_ifd(&mut self, entries: &[RawEntry]) -> u64 {
        self.write_ifd(entries).0
    }

    /// IFD를 붙이고 (IFD 위치, "다음 IFD 위치" 칸의 위치)를 돌려준다.
    fn write_ifd(&mut self, entries: &[RawEntry]) -> (u64, usize) {
        let slot_len = if self.big { 8 } else { 4 };
        // 항목 밖 값을 먼저 붙인다.
        let mut slots: Vec<Vec<u8>> = Vec::new();
        for entry in entries {
            let slot = match &entry.payload {
                Payload::Slot(bytes) => bytes.clone(),
                Payload::Auto(data) if data.len() <= slot_len => data.clone(),
                Payload::Auto(data) => {
                    if self.body.len() % 2 == 1 {
                        self.body.push(0);
                    }
                    let at = self.blob(data);
                    if self.big {
                        self.u64s(&[at])
                    } else {
                        self.u32s(&[at as u32])
                    }
                }
            };
            let mut padded = slot;
            padded.resize(slot_len, 0);
            slots.push(padded);
        }
        if self.body.len() % 2 == 1 {
            self.body.push(0);
        }
        let at = self.body.len() as u64;
        let count = entries.len() as u64;
        let head = if self.big {
            self.u64s(&[count])
        } else {
            self.u16s(&[count as u16])
        };
        self.body.extend(head);
        for (entry, slot) in entries.iter().zip(&slots) {
            let tag = self.u16s(&[entry.tag, entry.field_type]);
            self.body.extend(tag);
            let count = if self.big {
                self.u64s(&[entry.count])
            } else {
                self.u32s(&[entry.count as u32])
            };
            self.body.extend(count);
            self.body.extend_from_slice(slot);
        }
        let next_slot = self.body.len();
        let next = if self.big {
            self.u64s(&[0])
        } else {
            self.u32s(&[0])
        };
        self.body.extend(next);
        (at, next_slot)
    }

    /// 마지막 IFD의 "다음 IFD 위치"를 직접 적는다(순환 등을 만들 때).
    pub fn set_next(&mut self, offset: u64) {
        let link = if self.big {
            self.u64s(&[offset])
        } else {
            self.u32s(&[offset as u32])
        };
        self.body[self.link_at..self.link_at + link.len()].copy_from_slice(&link);
    }

    pub fn finish(self) -> Vec<u8> {
        self.body
    }
}

/// 8비트 회색, 압축 없는 스트립 하나짜리 영상의 기본 항목들.
pub fn gray8_entries(
    b: &TiffBuilder,
    width: u32,
    height: u32,
    strip_offset: u32,
    strip_len: u32,
) -> Vec<RawEntry> {
    vec![
        b.long(256, &[width]),
        b.long(257, &[height]),
        b.short(258, &[8]),
        b.short(259, &[1]),
        b.short(262, &[1]),
        b.long(273, &[strip_offset]),
        b.short(277, &[1]),
        b.long(278, &[height]),
        b.long(279, &[strip_len]),
    ]
}

/// 항목 목록에서 태그 하나를 바꾼다(없으면 번호순 자리에 넣는다).
pub fn replace(entries: &mut Vec<RawEntry>, entry: RawEntry) {
    if let Some(slot) = entries.iter_mut().find(|e| e.tag == entry.tag) {
        *slot = entry;
    } else {
        let at = entries
            .iter()
            .position(|e| e.tag > entry.tag)
            .unwrap_or(entries.len());
        entries.insert(at, entry);
    }
}

/// 항목 목록에서 태그 하나를 뺀다.
pub fn remove(entries: &mut Vec<RawEntry>, tag: u16) {
    entries.retain(|e| e.tag != tag);
}
