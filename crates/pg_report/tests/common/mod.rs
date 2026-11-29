//! 시험 도우미: xlsx 되읽기(ZIP + inflate + 간단한 XML), HTML 짝 검사와 표 숫자 뽑기.
#![allow(dead_code)]

use std::collections::BTreeMap;

// ---------------------------------------------------------------------------
// XML 글자
// ---------------------------------------------------------------------------

pub fn unescape(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut rest = s;
    while let Some(i) = rest.find('&') {
        out.push_str(&rest[..i]);
        let after = &rest[i..];
        let Some(j) = after.find(';') else {
            out.push_str(after);
            return out;
        };
        let ent = &after[1..j];
        let ch = match ent {
            "amp" => Some('&'),
            "lt" => Some('<'),
            "gt" => Some('>'),
            "quot" => Some('"'),
            "apos" => Some('\''),
            _ if ent.starts_with("#x") => u32::from_str_radix(&ent[2..], 16)
                .ok()
                .and_then(char::from_u32),
            _ if ent.starts_with('#') => ent[1..].parse::<u32>().ok().and_then(char::from_u32),
            _ => None,
        };
        match ch {
            Some(c) => out.push(c),
            None => out.push_str(&after[..=j]),
        }
        rest = &after[j + 1..];
    }
    out.push_str(rest);
    out
}

/// `name="..."` 속성값.
pub fn attr(tag: &str, name: &str) -> Option<String> {
    let pat = format!(" {name}=\"");
    let i = tag.find(&pat)? + pat.len();
    let j = tag[i..].find('"')? + i;
    Some(unescape(&tag[i..j]))
}

// ---------------------------------------------------------------------------
// xlsx
// ---------------------------------------------------------------------------

fn u16le(b: &[u8], i: usize) -> usize {
    usize::from(u16::from_le_bytes([b[i], b[i + 1]]))
}

fn u32le(b: &[u8], i: usize) -> usize {
    u32::from_le_bytes([b[i], b[i + 1], b[i + 2], b[i + 3]]) as usize
}

/// ZIP 항목 이름 → 풀어낸 바이트.
pub fn unzip(bytes: &[u8]) -> BTreeMap<String, Vec<u8>> {
    let mut eocd = None;
    for i in (0..bytes.len().saturating_sub(21)).rev() {
        if bytes[i..i + 4] == [0x50, 0x4b, 0x05, 0x06] {
            eocd = Some(i);
            break;
        }
    }
    let e = eocd.expect("ZIP 끝 기록이 없습니다");
    let count = u16le(bytes, e + 10);
    let mut p = u32le(bytes, e + 16);
    let mut out = BTreeMap::new();
    for _ in 0..count {
        assert_eq!(&bytes[p..p + 4], &[0x50, 0x4b, 0x01, 0x02]);
        let method = u16le(bytes, p + 10);
        let csize = u32le(bytes, p + 20);
        let usize_ = u32le(bytes, p + 24);
        let nlen = u16le(bytes, p + 28);
        let xlen = u16le(bytes, p + 30);
        let clen = u16le(bytes, p + 32);
        let off = u32le(bytes, p + 42);
        let name = String::from_utf8(bytes[p + 46..p + 46 + nlen].to_vec()).unwrap();
        p += 46 + nlen + xlen + clen;
        let lnlen = u16le(bytes, off + 26);
        let lxlen = u16le(bytes, off + 28);
        let start = off + 30 + lnlen + lxlen;
        let data = &bytes[start..start + csize];
        let raw = match method {
            0 => data.to_vec(),
            8 => pg_codec::inflate::inflate_raw(data, usize_ + 16).expect("inflate"),
            m => panic!("모르는 압축 방식 {m}"),
        };
        assert_eq!(raw.len(), usize_, "{name} 길이");
        out.insert(name, raw);
    }
    out
}

#[derive(Debug, Clone, PartialEq)]
pub enum XVal {
    Num(f64),
    Str(String),
    Bool(bool),
}

#[derive(Debug, Clone)]
pub struct XCell {
    pub value: XVal,
    /// 표시 형식 글자(예: "0.00", "0.0%", "General").
    pub format: String,
}

pub struct Book {
    /// 시트 이름 → (행, 열) → 칸. 행·열은 0부터.
    pub sheets: BTreeMap<String, BTreeMap<(u32, u32), XCell>>,
    pub files: BTreeMap<String, Vec<u8>>,
}

fn col_index(r: &str) -> (u32, u32) {
    let mut col = 0u32;
    let mut row = 0u32;
    for ch in r.chars() {
        if ch.is_ascii_alphabetic() {
            col = col * 26 + (ch.to_ascii_uppercase() as u32 - 'A' as u32 + 1);
        } else if let Some(d) = ch.to_digit(10) {
            row = row * 10 + d;
        }
    }
    (row - 1, col - 1)
}

/// `<tag ...>` 또는 `<tag .../>` 조각을 차례로 돌려준다(이름이 정확히 같은 것만).
fn elements<'a>(xml: &'a str, name: &str) -> Vec<(&'a str, Option<&'a str>)> {
    let open = format!("<{name}");
    let close = format!("</{name}>");
    let mut out = Vec::new();
    let mut i = 0;
    while let Some(k) = xml[i..].find(&open) {
        let s = i + k;
        let after = xml.as_bytes().get(s + open.len()).copied().unwrap_or(b' ');
        if !(after == b' ' || after == b'>' || after == b'/') {
            i = s + open.len();
            continue;
        }
        let gt = xml[s..].find('>').unwrap() + s;
        let tag = &xml[s..=gt];
        if tag.ends_with("/>") {
            out.push((tag, None));
            i = gt + 1;
        } else {
            let end = xml[gt..].find(&close).unwrap() + gt;
            out.push((tag, Some(&xml[gt + 1..end])));
            i = end + close.len();
        }
    }
    out
}

fn texts_in(xml: &str) -> String {
    elements(xml, "t")
        .into_iter()
        .map(|(_, inner)| unescape(inner.unwrap_or("")))
        .collect()
}

pub fn read_xlsx(bytes: &[u8]) -> Book {
    let files = unzip(bytes);
    let s = |n: &str| String::from_utf8(files.get(n).cloned().unwrap_or_default()).unwrap();
    let shared: Vec<String> = elements(&s("xl/sharedStrings.xml"), "si")
        .into_iter()
        .map(|(_, inner)| texts_in(inner.unwrap_or("")))
        .collect();
    // 표시 형식.
    let styles = s("xl/styles.xml");
    let mut fmts: BTreeMap<u32, String> = [
        (0, "General"),
        (1, "0"),
        (2, "0.00"),
        (3, "#,##0"),
        (4, "#,##0.00"),
        (9, "0%"),
        (10, "0.00%"),
    ]
    .into_iter()
    .map(|(k, v)| (k, v.to_string()))
    .collect();
    for (tag, _) in elements(&styles, "numFmt") {
        let id: u32 = attr(tag, "numFmtId").unwrap().parse().unwrap();
        fmts.insert(id, attr(tag, "formatCode").unwrap());
    }
    let xfs_block = styles
        .split("<cellXfs")
        .nth(1)
        .and_then(|x| x.split("</cellXfs>").next())
        .unwrap_or("");
    let xfs: Vec<String> = elements(xfs_block, "xf")
        .into_iter()
        .map(|(tag, _)| {
            let id: u32 = attr(tag, "numFmtId")
                .and_then(|v| v.parse().ok())
                .unwrap_or(0);
            fmts.get(&id).cloned().unwrap_or_else(|| format!("#{id}"))
        })
        .collect();
    // 시트 이름 → 파일.
    let wb = s("xl/workbook.xml");
    let rels = s("xl/_rels/workbook.xml.rels");
    let mut rel_target: BTreeMap<String, String> = BTreeMap::new();
    for (tag, _) in elements(&rels, "Relationship") {
        rel_target.insert(attr(tag, "Id").unwrap(), attr(tag, "Target").unwrap());
    }
    let mut sheets = BTreeMap::new();
    for (tag, _) in elements(&wb, "sheet") {
        let name = attr(tag, "name").unwrap();
        let rid = attr(tag, "r:id").unwrap();
        let target = rel_target.get(&rid).unwrap();
        let path = if let Some(t) = target.strip_prefix('/') {
            t.to_string()
        } else {
            format!("xl/{target}")
        };
        let xml = s(&path);
        let mut cells = BTreeMap::new();
        for (ctag, inner) in elements(&xml, "c") {
            let r = attr(ctag, "r").unwrap();
            let t = attr(ctag, "t").unwrap_or_default();
            let style: usize = attr(ctag, "s").and_then(|v| v.parse().ok()).unwrap_or(0);
            let Some(inner) = inner else { continue };
            let v = elements(inner, "v")
                .first()
                .and_then(|(_, x)| x.map(unescape));
            let value = match t.as_str() {
                "s" => {
                    let i: usize = v.unwrap().parse().unwrap();
                    XVal::Str(shared[i].clone())
                }
                "inlineStr" => XVal::Str(texts_in(inner)),
                "str" => XVal::Str(v.unwrap_or_default()),
                "b" => XVal::Bool(v.as_deref() == Some("1")),
                _ => match v {
                    Some(v) => XVal::Num(v.parse().unwrap()),
                    None => continue,
                },
            };
            cells.insert(
                col_index(&r),
                XCell {
                    value,
                    format: xfs.get(style).cloned().unwrap_or_else(|| "General".into()),
                },
            );
        }
        sheets.insert(name, cells);
    }
    Book { sheets, files }
}

impl Book {
    pub fn sheet(&self, name: &str) -> &BTreeMap<(u32, u32), XCell> {
        self.sheets.get(name).unwrap_or_else(|| {
            panic!(
                "시트 '{name}'가 없습니다: {:?}",
                self.sheets.keys().collect::<Vec<_>>()
            )
        })
    }

    /// 머리 행(0행)의 이름 → 열 번호.
    pub fn header(&self, name: &str) -> BTreeMap<String, u32> {
        self.sheet(name)
            .iter()
            .filter(|((r, _), _)| *r == 0)
            .filter_map(|((_, c), cell)| match &cell.value {
                XVal::Str(s) => Some((s.clone(), *c)),
                _ => None,
            })
            .collect()
    }

    /// 자료 행 수(머리 행 제외).
    pub fn rows(&self, name: &str) -> u32 {
        self.sheet(name).keys().map(|(r, _)| *r).max().unwrap_or(0)
    }

    pub fn get(&self, sheet: &str, row: u32, col: u32) -> Option<&XCell> {
        self.sheet(sheet).get(&(row, col))
    }

    pub fn text(&self, sheet: &str, row: u32, col: u32) -> String {
        match self.get(sheet, row, col).map(|c| &c.value) {
            Some(XVal::Str(s)) => s.clone(),
            Some(XVal::Num(v)) => format!("{v}"),
            Some(XVal::Bool(b)) => format!("{b}"),
            None => String::new(),
        }
    }

    pub fn num(&self, sheet: &str, row: u32, col: u32) -> Option<f64> {
        match self.get(sheet, row, col).map(|c| &c.value) {
            Some(XVal::Num(v)) => Some(*v),
            _ => None,
        }
    }
}

/// 표시 형식 글자의 소수 자릿수("0.00" → 2, "0.0%" → 1, "0" → 0).
pub fn format_decimals(code: &str) -> Option<usize> {
    if code == "General" {
        return None;
    }
    match code.find('.') {
        Some(i) => Some(code[i + 1..].chars().take_while(|c| *c == '0').count()),
        None => Some(0),
    }
}

// ---------------------------------------------------------------------------
// HTML
// ---------------------------------------------------------------------------

const VOID: &[&str] = &[
    "area", "base", "br", "col", "embed", "hr", "img", "input", "link", "meta", "source", "track",
    "wbr",
];

/// 태그 짝, 따옴표 속성, `&` 이스케이프를 검사한다. 문제가 있으면 설명을 돌려준다.
pub fn check_well_formed(html: &str) -> Result<usize, String> {
    let b = html.as_bytes();
    let mut stack: Vec<String> = Vec::new();
    let mut i = 0usize;
    let mut tags = 0usize;
    while i < b.len() {
        match b[i] {
            b'<' => {
                if html[i..].starts_with("<!--") {
                    let e = html[i..].find("-->").ok_or("주석이 닫히지 않았습니다")?;
                    i += e + 3;
                    continue;
                }
                if html[i..].starts_with("<!") {
                    let e = html[i..].find('>').ok_or("선언이 닫히지 않았습니다")?;
                    i += e + 1;
                    continue;
                }
                let e = html[i..].find('>').ok_or("태그가 닫히지 않았습니다")? + i;
                let tag = &html[i + 1..e];
                if tag.contains('<') {
                    return Err(format!(
                        "태그 안에 '<'가 있습니다: {}",
                        &html[i..e.min(i + 80)]
                    ));
                }
                tags += 1;
                if let Some(name) = tag.strip_prefix('/') {
                    let name = name.trim().to_ascii_lowercase();
                    match stack.pop() {
                        Some(top) if top == name => {}
                        other => {
                            return Err(format!(
                                "닫는 태그 </{name}>가 여는 태그 {other:?}와 맞지 않습니다(위치 {i})"
                            ));
                        }
                    }
                } else {
                    let name: String = tag
                        .chars()
                        .take_while(|c| !c.is_whitespace() && *c != '/' && *c != '>')
                        .collect::<String>()
                        .to_ascii_lowercase();
                    if name.is_empty() {
                        return Err(format!("이름 없는 태그(위치 {i})"));
                    }
                    check_attrs(tag)
                        .map_err(|m| format!("{m}: <{}>", &tag[..tag.len().min(120)]))?;
                    let self_close = tag.ends_with('/');
                    if !self_close && !VOID.contains(&name.as_str()) {
                        if name == "style" || name == "script" {
                            let close = format!("</{name}>");
                            let end =
                                html[e..].find(&close).ok_or("style이 닫히지 않았습니다")? + e;
                            i = end + close.len();
                            continue;
                        }
                        stack.push(name);
                    }
                }
                i = e + 1;
            }
            b'&' => {
                check_entity(&html[i..]).map_err(|m| format!("{m}(위치 {i})"))?;
                i += 1;
            }
            b'>' => return Err(format!("본문에 '>'가 그대로 있습니다(위치 {i})")),
            _ => i += 1,
        }
    }
    if !stack.is_empty() {
        return Err(format!("닫히지 않은 태그: {stack:?}"));
    }
    Ok(tags)
}

fn check_entity(s: &str) -> Result<(), String> {
    let end = s.find(';').ok_or("'&' 뒤에 ';'가 없습니다")?;
    let ent = &s[1..end];
    let ok = (!ent.is_empty() && ent.len() <= 8 && ent.chars().all(|c| c.is_ascii_alphabetic()))
        || (ent.starts_with('#') && ent.len() > 1 && ent[1..].chars().all(|c| c.is_ascii_digit()));
    if ok {
        Ok(())
    } else {
        Err(format!("이스케이프하지 않은 '&': {}", &s[..end.min(20)]))
    }
}

fn check_attrs(tag: &str) -> Result<(), String> {
    // 이름 다음부터: name="value" 또는 name 만.
    let mut rest = tag
        .split_once(char::is_whitespace)
        .map(|x| x.1)
        .unwrap_or("");
    loop {
        rest = rest.trim_start();
        if rest.is_empty() || rest == "/" {
            return Ok(());
        }
        let name_end = rest
            .find(|c: char| c == '=' || c.is_whitespace() || c == '/')
            .unwrap_or(rest.len());
        let name = &rest[..name_end];
        if name.is_empty() {
            return Err("속성 이름이 비었습니다".into());
        }
        rest = &rest[name_end..];
        if let Some(r) = rest.strip_prefix('=') {
            let r = r
                .strip_prefix('"')
                .ok_or_else(|| format!("속성 {name} 값에 큰따옴표가 없습니다"))?;
            let close = r.find('"').ok_or("속성값이 닫히지 않았습니다")?;
            let value = &r[..close];
            if value.contains('<') {
                return Err(format!("속성 {name} 값에 '<'가 있습니다"));
            }
            let mut j = 0;
            while let Some(k) = value[j..].find('&') {
                check_entity(&value[j + k..])?;
                j += k + 1;
            }
            rest = &r[close + 1..];
        }
    }
}

/// 모든 src·href 속성값.
pub fn links(html: &str) -> Vec<String> {
    let mut out = Vec::new();
    for key in [" src=\"", " href=\""] {
        let mut i = 0;
        while let Some(k) = html[i..].find(key) {
            let s = i + k + key.len();
            let e = html[s..].find('"').unwrap() + s;
            out.push(html[s..e].to_string());
            i = e;
        }
    }
    out
}

/// 표의 행 하나: 행 속성과 `data-f` 칸 값.
#[derive(Debug, Clone)]
pub struct Row {
    pub attrs: BTreeMap<String, String>,
    pub fields: BTreeMap<String, String>,
}

/// `<table class="{class}">` 안의 `data-case`가 있는 행들.
pub fn table_rows(html: &str, class: &str) -> Vec<Row> {
    let mut out = Vec::new();
    let open = format!("<table class=\"{class}\">");
    let mut i = 0;
    while let Some(k) = html[i..].find(&open) {
        let s = i + k;
        let e = html[s..].find("</table>").unwrap() + s;
        let table = &html[s..e];
        let mut j = 0;
        while let Some(t) = table[j..].find("<tr data-case=") {
            let rs = j + t;
            let re = table[rs..].find("</tr>").unwrap() + rs;
            let tr = &table[rs..re];
            let gt = tr.find('>').unwrap();
            let head = &tr[..=gt];
            let mut attrs = BTreeMap::new();
            for a in ["data-case", "data-pos", "data-cond"] {
                if let Some(v) = attr(head, a) {
                    attrs.insert(a.to_string(), v);
                }
            }
            let mut fields = BTreeMap::new();
            let mut p = 0;
            while let Some(f) = tr[p..].find(" data-f=\"") {
                let fs = p + f + 9;
                let fe = tr[fs..].find('"').unwrap() + fs;
                let name = tr[fs..fe].to_string();
                let vs = tr[fe..].find('>').unwrap() + fe + 1;
                let ve = tr[vs..].find('<').unwrap() + vs;
                fields.insert(name, unescape(&tr[vs..ve]));
                p = ve;
            }
            out.push(Row { attrs, fields });
            j = re;
        }
        i = e;
    }
    out
}
