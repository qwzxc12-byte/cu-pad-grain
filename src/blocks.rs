//! 메타 블록을 훑는 작은 도우미: 블록 순서, 줄마다의 구역 이름, 같은 키의 줄 모두 찾기.
//!
//! 값의 해석(빔, 기울기, CASE, 픽셀 크기, 데이터 바)은 `pg_tiff::fei`가 맡는다. 여기서는 사용자가
//! 옮겨 적을 줄과 CD 후보 줄을 "있는 그대로" 찾기 위해 블록의 줄을 훑기만 한다.

use std::collections::BTreeSet;

use pg_tiff::fei::{MetaBlock, MetaKind, Source, TAG_FEI_HELIOS, TAG_FEI_SFEG};

/// 같은 키를 찾을 때 한 키에서 돌려주는 최대 줄 수.
pub const MAX_HITS_PER_KEY: usize = 50;

/// INI 블록을 볼 순서. 주 영상 쪽의 34682(FEI_HELIOS), 34680(FEI_SFEG)을 먼저 보고, 그다음 다른 INI
/// 블록을 파일 순서대로 본다(`pg_tiff::fei::read_fei`가 값을 찾는 순서와 같다).
pub fn ini_order(blocks: &[MetaBlock], main_page: usize) -> Vec<usize> {
    let mut order: Vec<usize> = blocks
        .iter()
        .enumerate()
        .filter(|(_, b)| b.kind == MetaKind::Ini)
        .map(|(i, _)| i)
        .collect();
    order.sort_by_key(|&i| {
        let block = &blocks[i];
        let rank = match block.tag {
            TAG_FEI_HELIOS => 0,
            TAG_FEI_SFEG => 1,
            _ => 2,
        };
        (block.page != main_page, rank, i)
    });
    order
}

/// 블록의 줄마다 그 줄이 속한 구역 이름을 돌려준다(첫 구역 줄보다 앞은 빈 문자열).
///
/// 구역 줄의 판단은 `pg_tiff`와 같다: 앞뒤 공백을 뗀 줄이 `[`로 시작하고 `]`가 있으면 구역 줄이다.
/// XML 블록은 구역이 없으므로 모두 빈 문자열이다.
pub fn line_sections(block: &MetaBlock) -> Vec<&str> {
    let mut out = Vec::with_capacity(block.lines.len());
    let mut current = "";
    for line in &block.lines {
        if block.kind != MetaKind::Xml
            && let Some(name) = section_name(line)
        {
            current = name;
        }
        out.push(current);
    }
    out
}

/// 줄이 구역 줄(`[이름]`)이면 이름을 돌려준다.
pub fn section_name(line: &str) -> Option<&str> {
    let trimmed = line.trim();
    let rest = trimmed.strip_prefix('[')?;
    let end = rest.rfind(']')?;
    Some(rest[..end].trim())
}

/// 같은 키의 줄 하나.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Hit {
    /// 블록 번호.
    pub block: usize,
    /// 구역 이름(파일에 적힌 그대로).
    pub section: String,
    /// 키(파일에 적힌 그대로).
    pub key: String,
    /// 값.
    pub value: String,
    /// 블록 안의 줄 번호(1부터).
    pub line: usize,
}

/// 값이 빈 줄에 붙이는 말. 줄 자체가 없는 "없음"과 구분한다.
pub const EMPTY_VALUE: &str = "(빈 값)";

/// 옮겨 적는 줄에 빈 값 표시를 붙인다: `value`가 비었으면 `[구역] 키= (빈 값)`, 아니면 그대로.
pub fn mark_empty(copy: String, value: &str) -> String {
    if value.trim().is_empty() {
        format!("{copy} {EMPTY_VALUE}")
    } else {
        copy
    }
}

impl Hit {
    /// 옮겨 적는 꼴: `[구역] 키=값`.
    pub fn copy_line(&self) -> String {
        format!("[{}] {}={}", self.section, self.key, self.value)
    }

    /// 화면·CLI에 보이는 옮겨 적는 꼴. 값이 비었으면 `[구역] 키= (빈 값)`.
    pub fn shown_copy(&self) -> String {
        mark_empty(self.copy_line(), &self.value)
    }

    /// `pg_tiff::fei::Source` 꼴의 출처.
    pub fn source(&self, blocks: &[MetaBlock]) -> Source {
        let block = blocks.get(self.block);
        Source {
            block: self.block,
            page: block.map_or(0, |b| b.page),
            tag: block.map_or(0, |b| b.tag),
            tag_name: block.map_or("", |b| b.tag_name),
            section: self.section.clone(),
            key: self.key.clone(),
            raw_line: block.map_or_else(String::new, |b| b.line(self.line).to_string()),
            line: self.line,
        }
    }
}

/// `order` 순서의 블록에서 키가 `key`인 줄을 모두 찾는다(대소문자 무시).
///
/// `section`이 `Some`이면 그 이름의 구역 안에서만, `None`이면 어느 구역이든 찾는다. 구역·키·값이 모두 같은
/// 줄이 여러 블록에 있으면(같은 장비 정보가 두 태그에 들어 있는 경우) 앞선 블록의 것 하나만 남긴다.
/// 한 키에서 [`MAX_HITS_PER_KEY`]줄까지 돌려준다.
pub fn find_all(
    blocks: &[MetaBlock],
    order: &[usize],
    section: Option<&str>,
    key: &str,
) -> Vec<Hit> {
    let mut hits = Vec::new();
    let mut seen: BTreeSet<(String, String, String)> = BTreeSet::new();
    for &index in order {
        let Some(block) = blocks.get(index) else {
            continue;
        };
        for sec in &block.sections {
            if let Some(wanted) = section
                && !same_name(&sec.name, wanted)
            {
                continue;
            }
            for entry in sec.entries.iter().filter(|e| same_name(&e.key, key)) {
                let identity = (
                    sec.name.to_ascii_lowercase(),
                    entry.key.to_ascii_lowercase(),
                    entry.value.clone(),
                );
                if !seen.insert(identity) {
                    continue;
                }
                hits.push(Hit {
                    block: index,
                    section: sec.name.clone(),
                    key: entry.key.clone(),
                    value: entry.value.clone(),
                    line: entry.line,
                });
                if hits.len() >= MAX_HITS_PER_KEY {
                    return hits;
                }
            }
        }
    }
    hits
}

/// 16진수로 저장된 줄(`UserTextUnicode`)을 풀어 쓴 글. CD 후보와 숫자 찾기가 원문 대신 이 글을 본다.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DecodedLine {
    /// 원래 줄의 블록 번호.
    pub block: usize,
    /// 원래 줄의 줄 번호(1부터).
    pub line: usize,
    /// 원래 줄의 구역 이름.
    pub section: String,
    /// 원래 줄의 키.
    pub key: String,
    /// 풀어 쓴 글(한 줄로 만든 것).
    pub text: String,
    /// 풀어 쓴 글이 같은 구역의 `UserText` 값과 같은지. 같으면 같은 글을 두 번 보이지 않는다.
    pub same_as_user_text: bool,
}

/// 풀어 쓴 글을 보일 때 키 뒤에 붙이는 말.
pub const DECODED_MARK: &str = "(풀어 쓴 글)";

impl DecodedLine {
    /// 풀어 쓴 글을 한 줄로 만든다. 제어 글자(줄바꿈 등)는 공백으로 바꾼다.
    pub fn new(
        block: usize,
        line: usize,
        section: &str,
        key: &str,
        decoded: &str,
        user_text: Option<&str>,
    ) -> DecodedLine {
        let text: String = decoded
            .chars()
            .map(|c| if c.is_control() { ' ' } else { c })
            .collect::<String>()
            .trim()
            .to_string();
        let same_as_user_text = user_text.is_some_and(|u| u.trim() == text);
        DecodedLine {
            block,
            line,
            section: section.to_string(),
            key: key.to_string(),
            text,
            same_as_user_text,
        }
    }

    /// 원문 줄 대신 보이는 줄: `UserTextUnicode(풀어 쓴 글)=…`.
    pub fn shown_line(&self) -> String {
        format!("{}{DECODED_MARK}={}", self.key, self.text)
    }

    /// 이 줄이 `block`의 `line`번째 줄을 대신하는지.
    pub fn replaces(&self, block: usize, line: usize) -> bool {
        self.block == block && self.line == line
    }
}

fn same_name(a: &str, b: &str) -> bool {
    a.trim().eq_ignore_ascii_case(b.trim())
}

#[cfg(test)]
mod tests {
    use super::*;
    use pg_tiff::text::decode_text;

    fn block(page: usize, tag: u16, text: &str) -> MetaBlock {
        MetaBlock::from_text(page, "1쪽", tag, decode_text(text.as_bytes()), false)
    }

    #[test]
    fn order_puts_main_page_helios_first() {
        let blocks = vec![
            block(1, TAG_FEI_HELIOS, "[A]\nx=1\n"),
            block(0, 270, "[A]\nx=2\n"),
            block(0, TAG_FEI_SFEG, "[A]\nx=3\n"),
            block(0, TAG_FEI_HELIOS, "[A]\nx=4\n"),
        ];
        assert_eq!(ini_order(&blocks, 0), vec![3, 2, 1, 0]);
    }

    #[test]
    fn sections_follow_lines() {
        let b = block(
            0,
            TAG_FEI_HELIOS,
            "a=0\r\n[Beam]\r\nBeam=IBeam\r\n [Stage] \r\nStageT=0\r\n",
        );
        assert_eq!(
            line_sections(&b),
            vec!["", "Beam", "Beam", "Stage", "Stage"]
        );
    }

    #[test]
    fn find_all_dedupes_identical_lines_across_blocks() {
        let text = "[Beam]\nScanRotation=0\n[IBeam]\nScanRotation=0\n";
        let blocks = vec![block(0, TAG_FEI_HELIOS, text), block(0, TAG_FEI_SFEG, text)];
        let order = ini_order(&blocks, 0);
        let hits = find_all(&blocks, &order, None, "scanrotation");
        assert_eq!(hits.len(), 2);
        assert_eq!(hits[0].copy_line(), "[Beam] ScanRotation=0");
        assert_eq!(hits[1].copy_line(), "[IBeam] ScanRotation=0");
        assert!(hits.iter().all(|h| h.block == 0));
        let only = find_all(&blocks, &order, Some("ibeam"), "ScanRotation");
        assert_eq!(only.len(), 1);
        assert_eq!(only[0].line, 4);
        let source = only[0].source(&blocks);
        assert_eq!(source.raw_line, "ScanRotation=0");
        assert_eq!(source.tag, TAG_FEI_HELIOS);
    }

    #[test]
    fn decoded_line_is_one_line_and_knows_duplicates() {
        let d = DecodedLine::new(
            0,
            5,
            "User",
            "UserTextUnicode",
            "a\r\nb CD=1",
            Some("lot A"),
        );
        assert_eq!(d.shown_line(), "UserTextUnicode(풀어 쓴 글)=a  b CD=1");
        assert!(!d.same_as_user_text);
        assert!(d.replaces(0, 5) && !d.replaces(0, 4));
        let same = DecodedLine::new(0, 5, "User", "UserTextUnicode", "lot A", Some(" lot A "));
        assert!(same.same_as_user_text);
    }
}
