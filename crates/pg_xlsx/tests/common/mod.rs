//! 시험용 되읽기: 작은 ZIP 읽기(pg_codec inflate), 작은 XML 읽기, xlsx 모형.
//!
//! 시험 코드라서 형식이 틀리면 바로 panic한다(그것이 곧 시험 실패다).

#![allow(dead_code)]

use std::collections::BTreeMap;

use pg_codec::checksum::crc32;
use pg_codec::inflate::inflate_raw;

fn u16_at(b: &[u8], i: usize) -> usize {
    usize::from(u16::from_le_bytes([b[i], b[i + 1]]))
}

fn u32_at(b: &[u8], i: usize) -> usize {
    u32::from_le_bytes([b[i], b[i + 1], b[i + 2], b[i + 3]]) as usize
}

/// ZIP을 풀어 (이름, 내용)을 중앙 디렉터리 순서대로 돌려준다. CRC와 크기, 지역 머리말도 확인한다.
pub fn read_zip(b: &[u8]) -> Vec<(String, Vec<u8>)> {
    assert!(b.len() >= 22, "ZIP이 너무 짧다");
    let end = b.len() - 22;
    assert_eq!(
        u32_at(b, end),
        0x0605_4B50,
        "끝 기록이 없다(주석 없는 ZIP이어야 한다)"
    );
    let count = u16_at(b, end + 10);
    let cd_size = u32_at(b, end + 12);
    let cd_off = u32_at(b, end + 16);
    assert_eq!(cd_off + cd_size, end, "중앙 디렉터리 위치가 맞지 않다");
    let mut out = Vec::new();
    let mut p = cd_off;
    for _ in 0..count {
        assert_eq!(u32_at(b, p), 0x0201_4B50);
        let flags = u16_at(b, p + 8);
        assert_eq!(
            flags & !(1 << 11),
            0,
            "UTF-8 비트 말고 다른 플래그가 켜져 있다"
        );
        let method = u16_at(b, p + 10);
        let crc = u32_at(b, p + 16);
        let csize = u32_at(b, p + 20);
        let usize_ = u32_at(b, p + 24);
        let nlen = u16_at(b, p + 28);
        let elen = u16_at(b, p + 30);
        let clen = u16_at(b, p + 32);
        let local = u32_at(b, p + 42);
        let name = String::from_utf8(b[p + 46..p + 46 + nlen].to_vec()).unwrap();
        p += 46 + nlen + elen + clen;

        assert_eq!(u32_at(b, local), 0x0403_4B50);
        let lnlen = u16_at(b, local + 26);
        let lelen = u16_at(b, local + 28);
        assert_eq!(&b[local + 30..local + 30 + lnlen], name.as_bytes());
        let start = local + 30 + lnlen + lelen;
        let raw = &b[start..start + csize];
        let data = match method {
            0 => raw.to_vec(),
            8 => inflate_raw(raw, usize_).unwrap(),
            m => panic!("모르는 압축 방식 {m}"),
        };
        assert_eq!(data.len(), usize_, "{name}: 풀린 크기가 다르다");
        assert_eq!(crc32(&data) as usize, crc, "{name}: CRC가 다르다");
        out.push((name, data));
    }
    assert_eq!(p, end);
    out
}

// ---------------------------------------------------------------------------
// XML
// ---------------------------------------------------------------------------

#[derive(Debug, Clone)]
pub enum Node {
    El(El),
    Text(String),
}

#[derive(Debug, Clone)]
pub struct El {
    pub name: String,
    pub attrs: Vec<(String, String)>,
    pub children: Vec<Node>,
}

impl El {
    pub fn attr(&self, k: &str) -> Option<&str> {
        self.attrs
            .iter()
            .find(|(a, _)| a == k)
            .map(|(_, v)| v.as_str())
    }

    pub fn kids(&self, name: &str) -> Vec<&El> {
        self.children
            .iter()
            .filter_map(|n| match n {
                Node::El(e) if e.name == name => Some(e),
                _ => None,
            })
            .collect()
    }

    pub fn kid(&self, name: &str) -> Option<&El> {
        self.kids(name).into_iter().next()
    }

    pub fn all_kids(&self) -> Vec<&El> {
        self.children
            .iter()
            .filter_map(|n| match n {
                Node::El(e) => Some(e),
                _ => None,
            })
            .collect()
    }

    pub fn text(&self) -> String {
        let mut s = String::new();
        for n in &self.children {
            match n {
                Node::Text(t) => s.push_str(t),
                Node::El(e) => s.push_str(&e.text()),
            }
        }
        s
    }

    /// 이 요소 아래(자신 포함)에서 이름이 같은 요소를 모두 찾는다.
    pub fn find_all<'a>(&'a self, name: &str, out: &mut Vec<&'a El>) {
        if self.name == name {
            out.push(self);
        }
        for n in &self.children {
            if let Node::El(e) = n {
                e.find_all(name, out);
            }
        }
    }
}

fn unescape(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut rest = s;
    while let Some(i) = rest.find('&') {
        out.push_str(&rest[..i]);
        let j = rest[i..].find(';').expect("끝나지 않은 문자 참조") + i;
        let ent = &rest[i + 1..j];
        let c = match ent {
            "amp" => '&',
            "lt" => '<',
            "gt" => '>',
            "quot" => '"',
            "apos" => '\'',
            _ if ent.starts_with("#x") => {
                char::from_u32(u32::from_str_radix(&ent[2..], 16).unwrap()).unwrap()
            }
            _ if ent.starts_with('#') => char::from_u32(ent[1..].parse().unwrap()).unwrap(),
            _ => panic!("모르는 문자 참조 &{ent};"),
        };
        out.push(c);
        rest = &rest[j + 1..];
    }
    assert!(!rest.contains('<'), "본문에 이스케이프되지 않은 < 가 있다");
    out.push_str(rest);
    out
}

/// XML 1.0에 쓸 수 없는 글자.
fn forbidden(c: char) -> bool {
    matches!(c, '\u{0}'..='\u{8}' | '\u{B}' | '\u{C}' | '\u{E}'..='\u{1F}' | '\u{FFFE}' | '\u{FFFF}')
}

/// 작은 XML 읽기: 선언, 요소, 속성, 본문, 문자 참조. 주석·CDATA·DTD는 받지 않는다(우리가 쓰지 않으므로).
/// 짝이 맞지 않는 태그, 쓸 수 없는 글자, 날 `&`는 panic한다.
pub fn parse_xml(bytes: &[u8]) -> El {
    let s = std::str::from_utf8(bytes).expect("XML이 UTF-8이 아니다");
    assert!(!s.chars().any(forbidden), "XML에 쓸 수 없는 글자가 있다");
    let s = s
        .strip_prefix("<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\n")
        .expect("XML 선언이 없다");
    let mut stack: Vec<El> = vec![El {
        name: String::new(),
        attrs: vec![],
        children: vec![],
    }];
    let mut rest = s;
    while !rest.is_empty() {
        if let Some(r) = rest.strip_prefix('<') {
            let close = r.find('>').expect("닫히지 않은 태그");
            let tag = &r[..close];
            rest = &r[close + 1..];
            assert!(
                !tag.starts_with('!') && !tag.starts_with('?'),
                "주석·CDATA·PI는 없어야 한다"
            );
            if let Some(name) = tag.strip_prefix('/') {
                let el = stack.pop().unwrap();
                assert_eq!(el.name, name, "태그 짝이 맞지 않다");
                stack.last_mut().unwrap().children.push(Node::El(el));
                continue;
            }
            let (tag, self_close) = match tag.strip_suffix('/') {
                Some(t) => (t, true),
                None => (tag, false),
            };
            let mut parts = tag.splitn(2, char::is_whitespace);
            let name = parts.next().unwrap().to_string();
            let mut attrs = Vec::new();
            let mut a = parts.next().unwrap_or("").trim();
            while !a.is_empty() {
                let eq = a.find('=').expect("속성에 = 가 없다");
                let key = a[..eq].trim().to_string();
                let after = &a[eq + 1..];
                assert!(
                    after.starts_with('"'),
                    "속성값이 큰따옴표로 감싸여 있지 않다"
                );
                let endq = after[1..].find('"').unwrap() + 1;
                let val = unescape(&after[1..endq]);
                assert!(
                    !attrs.iter().any(|(k, _)| *k == key),
                    "속성 {key}가 두 번 있다"
                );
                attrs.push((key, val));
                a = after[endq + 1..].trim_start();
            }
            let el = El {
                name,
                attrs,
                children: vec![],
            };
            if self_close {
                stack.last_mut().unwrap().children.push(Node::El(el));
            } else {
                stack.push(el);
            }
        } else {
            let end = rest.find('<').unwrap_or(rest.len());
            let text = unescape(&rest[..end]);
            assert!(
                stack.len() > 1 || text.trim().is_empty(),
                "뿌리 밖에 본문이 있다"
            );
            stack.last_mut().unwrap().children.push(Node::Text(text));
            rest = &rest[end..];
        }
    }
    assert_eq!(stack.len(), 1, "닫히지 않은 요소가 있다");
    let root = stack.pop().unwrap();
    let mut els = root.all_kids();
    assert_eq!(els.len(), 1, "뿌리 요소가 하나여야 한다");
    els.remove(0).clone()
}

/// Excel처럼 `_xHHHH_`를 푼다.
pub fn excel_unescape(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = String::new();
    let mut i = 0;
    let mut last = 0;
    while i < b.len() {
        if b[i] == b'_'
            && i + 7 <= b.len()
            && b[i + 1] == b'x'
            && b[i + 2..i + 6].iter().all(u8::is_ascii_hexdigit)
            && b[i + 6] == b'_'
        {
            out.push_str(&s[last..i]);
            let code = u32::from_str_radix(&s[i + 2..i + 6], 16).unwrap();
            out.push(char::from_u32(code).unwrap());
            i += 7;
            last = i;
        } else {
            i += 1;
        }
    }
    out.push_str(&s[last..]);
    out
}

// ---------------------------------------------------------------------------
// xlsx 모형
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, PartialEq)]
pub enum Val {
    Empty,
    Text(String),
    Num(f64),
    Bool(bool),
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct XfInfo {
    pub num_fmt: String,
    pub bold: bool,
    pub fill: Option<String>,
    pub bottom_border: Option<String>,
    pub wrap: bool,
    pub horizontal: Option<String>,
}

#[derive(Debug, Clone)]
pub struct ReadSheet {
    pub name: String,
    pub cells: BTreeMap<(u32, u32), (Val, XfInfo)>,
    /// 열 번호(0부터) -> 파일에 적힌 폭
    pub widths: BTreeMap<u32, f64>,
    pub freeze: Option<(u32, String)>,
    pub merges: Vec<String>,
    pub autofilter: Option<String>,
    pub dimension: String,
    pub xml: El,
}

#[derive(Debug, Clone)]
pub struct ReadBook {
    pub parts: Vec<(String, Vec<u8>)>,
    pub sheets: Vec<ReadSheet>,
    pub defined_names: Vec<(String, String, String)>,
    pub title: Option<String>,
    pub creator: Option<String>,
    pub created: Option<String>,
}

impl ReadBook {
    pub fn part(&self, name: &str) -> Option<&[u8]> {
        self.parts
            .iter()
            .find(|(n, _)| n == name)
            .map(|(_, d)| d.as_slice())
    }

    pub fn sheet(&self, name: &str) -> &ReadSheet {
        self.sheets.iter().find(|s| s.name == name).unwrap()
    }
}

/// `B3` -> (2, 1)
pub fn parse_ref(r: &str) -> (u32, u32) {
    let split = r.find(|c: char| c.is_ascii_digit()).unwrap();
    let mut col = 0u32;
    for c in r[..split].bytes() {
        assert!(c.is_ascii_uppercase());
        col = col * 26 + u32::from(c - b'A' + 1);
    }
    let row: u32 = r[split..].parse().unwrap();
    (row - 1, col - 1)
}

fn builtin_fmt(id: u32) -> &'static str {
    match id {
        0 => "General",
        1 => "0",
        2 => "0.00",
        3 => "#,##0",
        9 => "0%",
        10 => "0.00%",
        _ => panic!("시험에서 다루지 않는 내장 형식 {id}"),
    }
}

/// xlsx 바이트를 되읽는다. 구성·관계·형식 종류를 확인하며 읽는다.
pub fn read_book(bytes: &[u8]) -> ReadBook {
    let parts = read_zip(bytes);
    assert_eq!(
        parts[0].0, "[Content_Types].xml",
        "[Content_Types].xml이 맨 앞이어야 한다"
    );
    let get = |n: &str| -> El {
        let d = &parts
            .iter()
            .find(|(p, _)| p == n)
            .unwrap_or_else(|| panic!("{n} 없음"))
            .1;
        parse_xml(d)
    };

    // 형식 종류: 모든 부품이 Default나 Override로 덮여야 한다.
    let ct = get("[Content_Types].xml");
    let overrides: Vec<String> = ct
        .kids("Override")
        .iter()
        .map(|e| e.attr("PartName").unwrap().to_string())
        .collect();
    for (name, _) in &parts {
        let covered = name == "[Content_Types].xml"
            || name.ends_with(".rels")
            || overrides.contains(&format!("/{name}"));
        assert!(covered, "{name}의 형식 종류가 없다");
    }
    for o in &overrides {
        assert!(
            parts.iter().any(|(n, _)| format!("/{n}") == *o),
            "{o} 부품이 없다"
        );
    }

    let rels = get("_rels/.rels");
    for r in rels.kids("Relationship") {
        let t = r.attr("Target").unwrap();
        assert!(parts.iter().any(|(n, _)| n == t), "{t} 부품이 없다");
    }

    let wb = get("xl/workbook.xml");
    let wrels = get("xl/_rels/workbook.xml.rels");
    let target_of = |id: &str| -> String {
        let r = wrels
            .kids("Relationship")
            .into_iter()
            .find(|r| r.attr("Id") == Some(id))
            .unwrap();
        format!("xl/{}", r.attr("Target").unwrap())
    };
    for r in wrels.kids("Relationship") {
        let t = format!("xl/{}", r.attr("Target").unwrap());
        assert!(parts.iter().any(|(n, _)| *n == t), "{t} 부품이 없다");
    }

    // 공유 문자열
    let strings: Vec<String> = match parts.iter().find(|(n, _)| n == "xl/sharedStrings.xml") {
        Some((_, d)) => {
            let sst = parse_xml(d);
            let list: Vec<String> = sst
                .kids("si")
                .iter()
                .map(|si| {
                    let t = si.kid("t").unwrap();
                    let raw = t.text();
                    let ws = |c: char| matches!(c, ' ' | '\t' | '\n' | '\r');
                    if raw.starts_with(ws) || raw.ends_with(ws) {
                        assert_eq!(
                            t.attr("xml:space"),
                            Some("preserve"),
                            "공백 보존 표시가 없다: {raw:?}"
                        );
                    }
                    excel_unescape(&raw)
                })
                .collect();
            assert_eq!(
                sst.attr("uniqueCount").unwrap().parse::<usize>().unwrap(),
                list.len()
            );
            list
        }
        None => Vec::new(),
    };

    // 꾸밈
    let st = get("xl/styles.xml");
    let mut fmts: BTreeMap<u32, String> = BTreeMap::new();
    if let Some(nf) = st.kid("numFmts") {
        for f in nf.kids("numFmt") {
            fmts.insert(
                f.attr("numFmtId").unwrap().parse().unwrap(),
                f.attr("formatCode").unwrap().to_string(),
            );
        }
    }
    let fonts = st.kid("fonts").unwrap().kids("font");
    let fills = st.kid("fills").unwrap().kids("fill");
    let borders = st.kid("borders").unwrap().kids("border");
    let xfs: Vec<XfInfo> = st
        .kid("cellXfs")
        .unwrap()
        .kids("xf")
        .iter()
        .map(|xf| {
            let id: u32 = xf.attr("numFmtId").unwrap().parse().unwrap();
            let num_fmt = fmts
                .get(&id)
                .cloned()
                .unwrap_or_else(|| builtin_fmt(id).to_string());
            let font = fonts[xf.attr("fontId").unwrap().parse::<usize>().unwrap()];
            let fill = fills[xf.attr("fillId").unwrap().parse::<usize>().unwrap()];
            let border = borders[xf.attr("borderId").unwrap().parse::<usize>().unwrap()];
            let pf = fill.kid("patternFill").unwrap();
            let fill = if pf.attr("patternType") == Some("solid") {
                Some(pf.kid("fgColor").unwrap().attr("rgb").unwrap().to_string())
            } else {
                None
            };
            let al = xf.kid("alignment");
            XfInfo {
                num_fmt,
                bold: font.kid("b").is_some(),
                fill,
                bottom_border: border
                    .kid("bottom")
                    .and_then(|b| b.attr("style"))
                    .map(str::to_string),
                wrap: al.and_then(|a| a.attr("wrapText")) == Some("1"),
                horizontal: al.and_then(|a| a.attr("horizontal")).map(str::to_string),
            }
        })
        .collect();

    let mut sheets = Vec::new();
    for sh in wb.kid("sheets").unwrap().kids("sheet") {
        let name = sh.attr("name").unwrap().to_string();
        let path = target_of(sh.attr("r:id").unwrap());
        let x = get(&path);
        let mut cells = BTreeMap::new();
        let mut last_row: Option<u32> = None;
        for row in x.kid("sheetData").unwrap().kids("row") {
            let rn: u32 = row.attr("r").unwrap().parse().unwrap();
            assert!(last_row.is_none_or(|l| l < rn), "행 순서가 어긋났다");
            last_row = Some(rn);
            let mut last_col: Option<u32> = None;
            for c in row.kids("c") {
                let (r, col) = parse_ref(c.attr("r").unwrap());
                assert_eq!(r + 1, rn, "칸이 다른 행에 들어 있다");
                assert!(last_col.is_none_or(|l| l < col), "열 순서가 어긋났다");
                last_col = Some(col);
                assert!(c.kid("f").is_none(), "수식이 있다");
                assert!(c.kid("is").is_none(), "inlineStr은 쓰지 않는다");
                let s: usize = c.attr("s").map_or(0, |v| v.parse().unwrap());
                let v = c.kid("v").map(El::text);
                let val = match (c.attr("t"), v) {
                    (_, None) => Val::Empty,
                    (Some("s"), Some(v)) => Val::Text(strings[v.parse::<usize>().unwrap()].clone()),
                    (Some("b"), Some(v)) => Val::Bool(v == "1"),
                    (None, Some(v)) => Val::Num(v.parse().unwrap()),
                    (t, _) => panic!("모르는 칸 종류 {t:?}"),
                };
                cells.insert((r, col), (val, xfs[s].clone()));
            }
        }
        let mut widths = BTreeMap::new();
        if let Some(cols) = x.kid("cols") {
            for c in cols.kids("col") {
                let min: u32 = c.attr("min").unwrap().parse().unwrap();
                let max: u32 = c.attr("max").unwrap().parse().unwrap();
                for col in min..=max {
                    widths.insert(col - 1, c.attr("width").unwrap().parse().unwrap());
                }
            }
        }
        let view = x.kid("sheetViews").unwrap().kid("sheetView").unwrap();
        let freeze = view.kid("pane").map(|p| {
            assert_eq!(p.attr("state"), Some("frozen"));
            (
                p.attr("ySplit").unwrap().parse().unwrap(),
                p.attr("topLeftCell").unwrap().to_string(),
            )
        });
        let merges = x
            .kid("mergeCells")
            .map(|m| {
                let list: Vec<String> = m
                    .kids("mergeCell")
                    .iter()
                    .map(|c| c.attr("ref").unwrap().to_string())
                    .collect();
                assert_eq!(
                    m.attr("count").unwrap().parse::<usize>().unwrap(),
                    list.len()
                );
                list
            })
            .unwrap_or_default();
        let autofilter = x
            .kid("autoFilter")
            .map(|a| a.attr("ref").unwrap().to_string());
        let dimension = x.kid("dimension").unwrap().attr("ref").unwrap().to_string();
        sheets.push(ReadSheet {
            name,
            cells,
            widths,
            freeze,
            merges,
            autofilter,
            dimension,
            xml: x,
        });
    }

    let defined_names = wb
        .kid("definedNames")
        .map(|d| {
            d.kids("definedName")
                .iter()
                .map(|n| {
                    (
                        n.attr("name").unwrap().to_string(),
                        n.attr("localSheetId").unwrap().to_string(),
                        n.text(),
                    )
                })
                .collect()
        })
        .unwrap_or_default();

    let core = get("docProps/core.xml");
    let title = core.kid("dc:title").map(El::text);
    let creator = core.kid("dc:creator").map(El::text);
    let created = core.kid("dcterms:created").map(El::text);

    ReadBook {
        parts,
        sheets,
        defined_names,
        title,
        creator,
        created,
    }
}
