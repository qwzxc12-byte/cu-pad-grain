//! 이름으로 CD 후보 줄 찾기.
//!
//! CD를 담는 항목 이름은 공개 자료에 없어서 아직 모른다(docs/SPEC.md). 그래서 키·구역·XML 요소 이름에
//! CD나 측정과 관련된 낱말이 든 줄을 모두 후보로 보여 주고, 사용자가 실제 TIFF에서 맞는 줄을 고르게 한다.
//! 이름이 비슷하지만 CD가 아닌 것으로 알려진 줄(작업 거리, 픽셀 크기, 화면 폭, CDEM 검출기 구역 등)은 뺀다.

use pg_tiff::fei::{MetaBlock, MetaKind};

use crate::blocks::{DecodedLine, section_name};

/// 후보를 돌려주는 최대 줄 수.
pub const MAX_CD_CANDIDATES: usize = 100;

/// 이름에 들어 있으면 후보로 보는 낱말(소문자, 부분 일치).
const NAME_PATTERNS: [&str; 11] = [
    "criticaldimension",
    "critical_dimension",
    "critical dimension",
    "dimension",
    "measure",
    "distance",
    "length",
    "width",
    "annotation",
    "ruler",
    "caliper",
];

/// 이름이 비슷하지만 CD가 아닌 것으로 알려진 키(소문자, 완전 일치).
const NOISE_KEYS: [&str; 9] = [
    "workingdistance",
    "eucwd",
    "wd",
    "pixelwidth",
    "pixelheight",
    "displaywidth",
    "displayheight",
    "magcanvasrealwidth",
    "screenmagcanvasrealwidth",
];

/// 줄째 빼는 구역(소문자, 완전 일치). CDEM은 검출기 이름이다.
const NOISE_SECTIONS: [&str; 1] = ["cdem"];

/// CD 후보 줄 하나.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CdCandidate {
    /// 블록 번호.
    pub block: usize,
    /// 블록 안의 줄 번호(1부터).
    pub line: usize,
    /// 그 줄의 구역 이름(없으면 빈 문자열).
    pub section: String,
    /// 걸린 이름(키, XML 요소 이름) 또는 빈 문자열(값에서 걸린 경우).
    pub name: String,
    /// 원문 줄.
    pub raw_line: String,
    /// 후보로 본 까닭(한국어). 예: "키 이름에 'cd'".
    pub reason: String,
}

/// 찾기 결과.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct CdSearch {
    /// 후보(앞에서 [`MAX_CD_CANDIDATES`]개까지).
    pub items: Vec<CdCandidate>,
    /// 찾은 후보의 전체 개수.
    pub total: usize,
}

impl CdSearch {
    /// 한도 때문에 일부만 담았는지.
    pub fn truncated(&self) -> bool {
        self.total > self.items.len()
    }
}

/// 모든 블록의 모든 줄에서 CD 후보를 찾는다.
///
/// `decoded`가 있으면 그 줄(16진수로 저장된 `UserTextUnicode`)은 원문 대신 풀어 쓴 글로 본다. 풀어 쓴 글이
/// `UserText`와 같으면 같은 글을 두 번 후보로 올리지 않도록 건너뛴다.
pub fn find_cd_candidates(blocks: &[MetaBlock], decoded: Option<&DecodedLine>) -> CdSearch {
    let mut out = CdSearch::default();
    for (index, block) in blocks.iter().enumerate() {
        // base64 한 줄(xT 14.5의 34680)은 글자가 우연히 맞을 뿐이라 보지 않는다. 같은 값은 34682 INI에 있다.
        if block.kind == MetaKind::Base64Xml {
            continue;
        }
        let mut section = "";
        for (i, raw) in block.lines.iter().enumerate() {
            let line = raw.trim();
            if line.is_empty() {
                continue;
            }
            if block.kind != MetaKind::Xml
                && let Some(name) = section_name(line)
            {
                section = name;
                continue;
            }
            let section_lower = section.to_ascii_lowercase();
            if NOISE_SECTIONS.contains(&section_lower.as_str()) {
                continue;
            }
            let (judged, raw_line) = match decoded.filter(|d| d.replaces(index, i + 1)) {
                Some(d) if d.same_as_user_text => continue,
                Some(d) => {
                    let shown = d.shown_line();
                    let judged = value_match(&d.text).map(|why| {
                        (
                            d.key.clone(),
                            format!("{why} ({} 16진수를 풀어 쓴 글)", d.key),
                        )
                    });
                    (judged, shown)
                }
                None => (judge_line(line, section), raw.clone()),
            };
            let Some((name, reason)) = judged else {
                continue;
            };
            out.total += 1;
            if out.items.len() < MAX_CD_CANDIDATES {
                out.items.push(CdCandidate {
                    block: index,
                    line: i + 1,
                    section: section.to_string(),
                    name,
                    raw_line,
                    reason,
                });
            }
        }
    }
    out
}

/// 줄 하나를 본다. 후보면 (걸린 이름, 까닭).
fn judge_line(line: &str, section: &str) -> Option<(String, String)> {
    if line.starts_with('<') {
        for name in xml_names(line) {
            if let Some(pattern) = name_match(&name) {
                return Some((name, format!("XML 이름에 '{pattern}'")));
            }
        }
        return value_match(line).map(|why| (String::new(), why));
    }
    let (key, value) = match line.split_once('=') {
        Some((k, v)) => (k.trim(), v),
        None => match line.split_once(':') {
            Some((k, v)) => (k.trim(), v),
            None => ("", line),
        },
    };
    if NOISE_KEYS.contains(&key.to_ascii_lowercase().as_str()) {
        return None;
    }
    if !key.is_empty()
        && let Some(pattern) = name_match(key)
    {
        return Some((key.to_string(), format!("키 이름에 '{pattern}'")));
    }
    if let Some(pattern) = name_match(section) {
        return Some((key.to_string(), format!("구역 이름에 '{pattern}'")));
    }
    value_match(value).map(|why| (key.to_string(), why))
}

/// 이름이 후보 낱말을 담고 있으면 그 낱말.
fn name_match(name: &str) -> Option<&'static str> {
    if name.is_empty() {
        return None;
    }
    if words(name).iter().any(|w| w == "cd") {
        return Some("cd");
    }
    let lower = name.to_ascii_lowercase();
    NAME_PATTERNS.into_iter().find(|p| lower.contains(p))
}

/// 값(또는 XML 줄 전체)에 'CD' 낱말이나 'critical dimension'이 있으면 그 까닭.
fn value_match(text: &str) -> Option<String> {
    if text.to_ascii_lowercase().contains("critical dimension") {
        return Some("값에 'critical dimension'".to_string());
    }
    if words(text).iter().any(|w| w == "cd") {
        return Some("값에 'CD' 낱말".to_string());
    }
    None
}

/// 글자를 낱말로 나눈다(소문자). 영문자·숫자가 아닌 글자에서 끊고, 낙타 표기(MeasuredCD → measured, cd;
/// CDWidth → cd, width)와 글자·숫자 경계(CD1 → cd, 1)에서도 끊는다. "CDEM"은 한 낱말 "cdem"이다.
pub fn words(text: &str) -> Vec<String> {
    let mut out = Vec::new();
    let chars: Vec<char> = text.chars().collect();
    let mut current = String::new();
    for (i, &c) in chars.iter().enumerate() {
        if !c.is_ascii_alphanumeric() {
            if !current.is_empty() {
                out.push(std::mem::take(&mut current));
            }
            continue;
        }
        if let Some(&prev) = i.checked_sub(1).and_then(|p| chars.get(p))
            && !current.is_empty()
        {
            let next = chars.get(i + 1).copied();
            let lower_to_upper = prev.is_ascii_lowercase() && c.is_ascii_uppercase();
            let acronym_end = prev.is_ascii_uppercase()
                && c.is_ascii_uppercase()
                && next.is_some_and(|n| n.is_ascii_lowercase());
            let letter_digit = prev.is_ascii_alphabetic() != c.is_ascii_alphabetic();
            if lower_to_upper || acronym_end || letter_digit {
                out.push(std::mem::take(&mut current));
            }
        }
        current.push(c.to_ascii_lowercase());
    }
    if !current.is_empty() {
        out.push(current);
    }
    out
}

/// XML 줄에서 요소 이름과 속성 이름을 뽑는다.
fn xml_names(line: &str) -> Vec<String> {
    let bytes = line.as_bytes();
    let is_name = |b: u8| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-' | b':' | b'.');
    let mut names = Vec::new();
    let mut i = 0;
    let mut in_tag = false;
    let mut in_quote: Option<u8> = None;
    while let Some(&b) = bytes.get(i) {
        if let Some(q) = in_quote {
            if b == q {
                in_quote = None;
            }
            i += 1;
            continue;
        }
        match b {
            b'<' => {
                in_tag = true;
                i += 1;
                while matches!(bytes.get(i), Some(b'/' | b'?' | b'!')) {
                    i += 1;
                }
                let start = i;
                while bytes.get(i).is_some_and(|&c| is_name(c)) {
                    i += 1;
                }
                if i > start {
                    names.push(line[start..i].to_string());
                }
                continue;
            }
            b'>' => in_tag = false,
            b'"' | b'\'' if in_tag => in_quote = Some(b),
            _ if in_tag && is_name(b) => {
                let start = i;
                while bytes.get(i).is_some_and(|&c| is_name(c)) {
                    i += 1;
                }
                let mut j = i;
                while bytes.get(j) == Some(&b' ') {
                    j += 1;
                }
                if bytes.get(j) == Some(&b'=') {
                    names.push(line[start..i].to_string());
                }
                continue;
            }
            _ => {}
        }
        i += 1;
    }
    names
}

#[cfg(test)]
mod tests {
    use super::*;
    use pg_tiff::fei::{TAG_FEI_HELIOS, TAG_FEI_TITAN};
    use pg_tiff::sample::{SampleSpec, sample_ini};
    use pg_tiff::text::decode_text;

    fn block(tag: u16, text: &str) -> MetaBlock {
        MetaBlock::from_text(0, "1쪽", tag, decode_text(text.as_bytes()), false)
    }

    #[test]
    fn words_split_camel_case_and_acronyms() {
        assert_eq!(words("MeasuredCD"), vec!["measured", "cd"]);
        assert_eq!(words("CDWidth"), vec!["cd", "width"]);
        assert_eq!(words("CD1"), vec!["cd", "1"]);
        assert_eq!(words("CDEM"), vec!["cdem"]);
        assert_eq!(
            words("SAMPLE synthetic CD=512.3nm"),
            vec!["sample", "synthetic", "cd", "512", "3", "nm"]
        );
        assert!(words("").is_empty());
    }

    #[test]
    fn sample_finds_only_the_user_text_and_skips_known_noise() {
        let blocks = vec![block(TAG_FEI_HELIOS, &sample_ini(&SampleSpec::default()))];
        let found = find_cd_candidates(&blocks, None);
        let lines: Vec<&str> = found.items.iter().map(|c| c.raw_line.as_str()).collect();
        assert_eq!(
            lines,
            vec!["UserText=SAMPLE synthetic CD=512.3nm"],
            "{found:#?}"
        );
        assert_eq!(found.items[0].section, "User");
        assert_eq!(found.items[0].reason, "값에 'CD' 낱말");
        assert!(!found.truncated());
    }

    #[test]
    fn names_with_cd_or_measurement_words_are_candidates() {
        let text = "[Measurement]\r\nValue=1\r\n[Annot]\r\nCD=5.123e-07\r\nMeasuredCD=512nm\r\nRulerLength=3\r\nWorkingDistance=0.004\r\nEucWD=0.004\r\nDisplayWidth=0.32\r\n[CDEM]\r\nContrast=50\r\nWidth=2\r\n[Detectors]\r\nName=CDEM\r\n";
        let found = find_cd_candidates(&[block(TAG_FEI_HELIOS, text)], None);
        let got: Vec<(&str, &str)> = found
            .items
            .iter()
            .map(|c| (c.raw_line.as_str(), c.reason.as_str()))
            .collect();
        assert_eq!(
            got,
            vec![
                ("Value=1", "구역 이름에 'measure'"),
                ("CD=5.123e-07", "키 이름에 'cd'"),
                ("MeasuredCD=512nm", "키 이름에 'cd'"),
                ("RulerLength=3", "키 이름에 'length'"),
            ]
        );
    }

    #[test]
    fn xml_element_and_attribute_names_are_checked() {
        let text = "<Root>\n<Annotation type=\"line\">\n<Item name=\"x\" CriticalDimension=\"5\"/>\n<Label>CD top</Label>\n<Other a=\"cd\"/>\n</Root>\n";
        let found = find_cd_candidates(&[block(TAG_FEI_TITAN, text)], None);
        let got: Vec<(usize, &str)> = found
            .items
            .iter()
            .map(|c| (c.line, c.reason.as_str()))
            .collect();
        assert_eq!(
            got,
            vec![
                (2, "XML 이름에 'annotation'"),
                (3, "XML 이름에 'criticaldimension'"),
                (4, "값에 'CD' 낱말"),
                (5, "값에 'CD' 낱말"),
            ]
        );
        assert_eq!(found.items[0].name, "Annotation");
    }

    #[test]
    fn candidates_are_capped() {
        let mut text = String::from("[Measure]\n");
        for i in 0..250 {
            text.push_str(&format!("k{i}=1\n"));
        }
        let found = find_cd_candidates(&[block(TAG_FEI_HELIOS, &text)], None);
        assert_eq!(found.items.len(), MAX_CD_CANDIDATES);
        assert_eq!(found.total, 250);
        assert!(found.truncated());
    }

    #[test]
    fn decoded_user_text_unicode_is_a_candidate() {
        // UserText에는 CD가 없고, 16진수 UserTextUnicode를 풀면 CD가 나온다.
        let text = "[User]\r\nUserText=lot A\r\nUserTextUnicode=4300440031000000\r\n";
        let blocks = vec![block(TAG_FEI_HELIOS, text)];
        let decoded = DecodedLine::new(
            0,
            3,
            "User",
            "UserTextUnicode",
            "SAMPLE synthetic CD=512.3nm",
            Some("lot A"),
        );
        assert!(find_cd_candidates(&blocks, None).items.is_empty());
        let found = find_cd_candidates(&blocks, Some(&decoded));
        assert_eq!(found.total, 1, "{found:#?}");
        let c = &found.items[0];
        assert_eq!(
            c.raw_line,
            "UserTextUnicode(풀어 쓴 글)=SAMPLE synthetic CD=512.3nm"
        );
        assert_eq!((c.block, c.line, c.section.as_str()), (0, 3, "User"));
        assert_eq!(c.name, "UserTextUnicode");
        assert!(c.reason.contains("풀어 쓴 글"), "{}", c.reason);
        // 풀어 쓴 글이 UserText와 같으면 두 번 올리지 않는다.
        let same = DecodedLine::new(0, 3, "User", "UserTextUnicode", "lot A", Some("lot A"));
        assert!(find_cd_candidates(&blocks, Some(&same)).items.is_empty());
    }
}
