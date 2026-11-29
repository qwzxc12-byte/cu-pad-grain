//! 숫자 찾기: 장비 정보 텍스트의 모든 줄과 숫자형 태그 값에서 사용자가 아는 값(예: 장비 화면에 보인 CD)을
//! 찾는다. 항목 이름을 모르는 값의 자리를 찾기 위한 기능이다.
//!
//! 줄마다 숫자 토큰을 뽑아(`pg_base::text::extract_numbers`) 토큰이 미터·밀리미터·마이크로미터·나노미터로
//! 저장됐다고 볼 때, 그리고 픽셀 크기를 알면 픽셀 수로 저장됐다고 볼 때 각각 입력값과의 상대 오차를 본다.
//! 토큰 하나에서는 오차가 가장 작은 해석 하나만 남긴다. 결과는 상대 오차 오름차순(같으면 나온 순서)이다.

use pg_base::json::{Obj, Value};
use pg_base::text::{extract_numbers, format_sig};

use crate::blocks::{DECODED_MARK, line_sections};
use crate::report::Report;

/// 결과의 최대 개수.
pub const MAX_MATCHES: usize = 200;
/// 기본 허용 오차(%).
pub const DEFAULT_TOLERANCE_PERCENT: f64 = 0.5;
/// 허용 오차의 상한(%).
pub const MAX_TOLERANCE_PERCENT: f64 = 100.0;

/// 입력값의 단위.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Unit {
    /// 나노미터.
    Nm,
    /// 마이크로미터.
    Um,
    /// 픽셀 수.
    Px,
    /// 단위 없이 숫자 그대로.
    Raw,
}

impl Unit {
    /// 요청에 쓰는 이름.
    pub fn code(self) -> &'static str {
        match self {
            Unit::Nm => "nm",
            Unit::Um => "um",
            Unit::Px => "px",
            Unit::Raw => "raw",
        }
    }

    /// 요청의 이름에서 읽는다.
    pub fn from_code(code: &str) -> Option<Unit> {
        match code.trim().to_ascii_lowercase().as_str() {
            "nm" => Some(Unit::Nm),
            "um" | "µm" | "μm" => Some(Unit::Um),
            "px" => Some(Unit::Px),
            "raw" => Some(Unit::Raw),
            _ => None,
        }
    }

    fn shown(self) -> &'static str {
        match self {
            Unit::Nm => "nm",
            Unit::Um => "µm",
            Unit::Px => "px",
            Unit::Raw => "",
        }
    }
}

/// 찾기 요청.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Query {
    /// 찾는 값.
    pub value: f64,
    /// 단위.
    pub unit: Unit,
    /// 허용 상대 오차(%).
    pub tolerance_percent: f64,
}

/// 요청 JSON `{ id, value, unit, tolerance_percent }`을 읽는다. 잘못되면 한국어 설명을 돌려준다.
pub fn parse_request(body: &[u8]) -> Result<(u64, Query), String> {
    let text = std::str::from_utf8(body)
        .map_err(|_| "요청 본문이 UTF-8 글자가 아닙니다. JSON으로 보내 주세요.".to_string())?;
    let v = Value::parse(text.trim_start_matches('\u{feff}'))
        .map_err(|e| format!("요청 본문을 JSON으로 읽을 수 없습니다: {e}"))?;
    let id = v.get("id").and_then(Value::as_u64).ok_or(
        "id(파일 번호, 0 이상의 정수)가 없습니다. 파일을 먼저 올린 뒤 그 번호로 찾아 주세요.",
    )?;
    let value = v
        .get("value")
        .and_then(Value::as_f64)
        .ok_or("value(찾을 숫자)가 없습니다. 예: {\"id\":1,\"value\":512.3,\"unit\":\"nm\"}")?;
    let unit = match v.get("unit") {
        None | Some(Value::Null) => Unit::Nm,
        Some(u) => u
            .as_str()
            .and_then(Unit::from_code)
            .ok_or("unit은 \"nm\", \"um\", \"px\", \"raw\" 가운데 하나여야 합니다.")?,
    };
    let tolerance_percent = match v.get("tolerance_percent") {
        None | Some(Value::Null) => DEFAULT_TOLERANCE_PERCENT,
        Some(t) => t
            .as_f64()
            .ok_or("tolerance_percent(허용 오차 %)는 숫자여야 합니다. 예: 0.5")?,
    };
    let query = Query {
        value,
        unit,
        tolerance_percent,
    };
    validate(&query)?;
    Ok((id, query))
}

/// 찾을 수 없는 요청을 거른다.
pub fn validate(query: &Query) -> Result<(), String> {
    if !query.value.is_finite() || query.value == 0.0 {
        return Err(
            "찾을 값은 0이 아닌 유한한 숫자여야 합니다(0은 상대 오차를 잴 수 없습니다)."
                .to_string(),
        );
    }
    if !query.tolerance_percent.is_finite()
        || query.tolerance_percent < 0.0
        || query.tolerance_percent > MAX_TOLERANCE_PERCENT
    {
        return Err(format!(
            "허용 오차는 0~{MAX_TOLERANCE_PERCENT}% 사이의 숫자로 적어 주세요(기본 {DEFAULT_TOLERANCE_PERCENT}%)."
        ));
    }
    Ok(())
}

/// 맞은 값이 온 곳.
#[derive(Debug, Clone, PartialEq)]
pub enum MatchSource {
    /// 장비 정보 텍스트의 줄.
    Meta {
        /// 블록 번호.
        block: usize,
        /// 줄 번호(1부터).
        line: usize,
        /// 구역 이름.
        section: String,
        /// 16진수 원문 대신 풀어 쓴 글에서 찾았는지(`UserTextUnicode`).
        decoded: bool,
    },
    /// 숫자형 태그 값.
    Tag {
        /// 쪽 번호(0부터).
        page: usize,
        /// 태그가 있는 곳의 이름.
        location: String,
        /// 태그 번호.
        tag: u16,
        /// 태그 이름.
        name: &'static str,
        /// 값 순번(0부터).
        index: usize,
    },
}

/// 맞은 값 하나.
#[derive(Debug, Clone, PartialEq)]
pub struct Match {
    /// 출처.
    pub source: MatchSource,
    /// 원문 줄(태그는 "태그 이름 = 값들" 꼴).
    pub raw_line: String,
    /// 맞은 토큰 글자.
    pub token: String,
    /// 토큰 값.
    pub token_value: f64,
    /// 어떤 해석으로 맞았는지. 예: "미터로 저장된 값으로 읽으면 512.3 nm".
    pub interpretation: String,
    /// 그 해석으로 읽은 값(입력 단위).
    pub interpreted_value: f64,
    /// 상대 오차 |해석값 − 입력값| / |입력값|.
    pub relative_error: f64,
}

/// 찾기 결과.
#[derive(Debug, Clone, PartialEq)]
pub struct SearchResult {
    /// 요청.
    pub query: Query,
    /// 픽셀 수 해석에 쓴 픽셀 크기(nm/px). 모르면 `None`.
    pub pixel_nm: Option<f64>,
    /// 맞은 값(앞에서 [`MAX_MATCHES`]개).
    pub matches: Vec<Match>,
    /// 맞은 값의 전체 개수.
    pub total: usize,
}

/// 길이 단위: (이름, 1 단위 = 몇 nm).
const LENGTH_UNITS: [(&str, f64); 4] = [
    ("미터", 1e9),
    ("밀리미터", 1e6),
    ("마이크로미터", 1e3),
    ("나노미터", 1.0),
];

/// 토큰 하나를 입력 단위로 읽는 모든 방법: (설명, 값).
fn interpretations(token: f64, unit: Unit, pixel_nm: Option<f64>) -> Vec<(String, f64)> {
    let mut out = Vec::new();
    let sig = |v: f64| format_sig(v, 6);
    match unit {
        Unit::Raw => out.push((format!("숫자 그대로 {}", sig(token)), token)),
        Unit::Nm | Unit::Um => {
            let per = if unit == Unit::Um { 1e3 } else { 1.0 };
            for (name, nm) in LENGTH_UNITS {
                let v = token * nm / per;
                out.push((
                    format!("{name}로 저장된 값으로 읽으면 {} {}", sig(v), unit.shown()),
                    v,
                ));
            }
            if let Some(p) = pixel_nm {
                let v = token * p / per;
                out.push((
                    format!(
                        "픽셀 수로 저장된 값으로 읽으면(픽셀 크기 {} nm) {} {}",
                        sig(p),
                        sig(v),
                        unit.shown()
                    ),
                    v,
                ));
            }
        }
        Unit::Px => {
            out.push((format!("픽셀 수 그대로 {} px", sig(token)), token));
            if let Some(p) = pixel_nm {
                for (name, nm) in LENGTH_UNITS {
                    let v = token * nm / p;
                    out.push((
                        format!(
                            "{name}로 저장된 값을 픽셀 크기 {} nm로 나누면 {} px",
                            sig(p),
                            sig(v)
                        ),
                        v,
                    ));
                }
            }
        }
    }
    out
}

/// 토큰 하나에서 허용 오차 안의 가장 좋은 해석.
fn best_match(token: f64, query: &Query, pixel_nm: Option<f64>) -> Option<(String, f64, f64)> {
    let target = query.value;
    let limit = query.tolerance_percent / 100.0;
    let mut best: Option<(String, f64, f64)> = None;
    for (why, v) in interpretations(token, query.unit, pixel_nm) {
        let rel = (v - target).abs() / target.abs();
        // 10진 표기를 2진수로 바꿀 때의 아주 작은 오차는 봐준다.
        if !rel.is_finite() || rel > limit + 1e-12 {
            continue;
        }
        if best.as_ref().is_none_or(|b| rel < b.2) {
            best = Some((why, v, rel));
        }
    }
    best
}

/// 보고에 담긴 장비 정보 줄과 숫자형 태그에서 값을 찾는다.
pub fn search(report: &Report, query: &Query) -> SearchResult {
    let pixel_nm = report
        .facts
        .pixel
        .width_nm
        .filter(|p| p.is_finite() && *p > 0.0);
    let mut matches = Vec::new();
    for (index, block) in report.blocks.iter().enumerate() {
        // base64 한 줄(xT 14.5의 34680)의 숫자는 인코딩 글자가 우연히 맞은 것이라 보지 않는다.
        if block.kind == pg_tiff::fei::MetaKind::Base64Xml {
            continue;
        }
        let sections = line_sections(block);
        for (i, original) in block.lines.iter().enumerate() {
            // 16진수 UserTextUnicode 줄은 풀어 쓴 글에서 찾는다(16진수 숫자열이 우연히 맞는 일을 막는다).
            // 풀어 쓴 글이 UserText와 같으면 같은 결과를 두 번 내지 않도록 건너뛴다.
            let (line, decoded) = match report
                .decoded_line
                .as_ref()
                .filter(|d| d.replaces(index, i + 1))
            {
                Some(d) if d.same_as_user_text => continue,
                Some(d) => (d.shown_line(), true),
                None => (original.clone(), false),
            };
            for token in extract_numbers(&line) {
                if let Some((why, v, rel)) = best_match(token.value, query, pixel_nm) {
                    matches.push(Match {
                        source: MatchSource::Meta {
                            block: index,
                            line: i + 1,
                            section: sections.get(i).copied().unwrap_or("").to_string(),
                            decoded,
                        },
                        raw_line: line.clone(),
                        token: token.text,
                        token_value: token.value,
                        interpretation: why,
                        interpreted_value: v,
                        relative_error: rel,
                    });
                }
            }
        }
    }
    for tag in &report.numeric_tags {
        let shown: Vec<String> = tag.values.iter().map(|v| format_sig(*v, 10)).collect();
        let raw_line = format!("{}({}) = {}", tag.name, tag.tag, shown.join(", "));
        for (i, &value) in tag.values.iter().enumerate() {
            if let Some((why, v, rel)) = best_match(value, query, pixel_nm) {
                matches.push(Match {
                    source: MatchSource::Tag {
                        page: tag.page,
                        location: tag.location.clone(),
                        tag: tag.tag,
                        name: tag.name,
                        index: i,
                    },
                    raw_line: raw_line.clone(),
                    token: shown.get(i).cloned().unwrap_or_default(),
                    token_value: value,
                    interpretation: why,
                    interpreted_value: v,
                    relative_error: rel,
                });
            }
        }
    }
    // 안정 정렬: 상대 오차가 같으면 나온 순서를 지킨다.
    matches.sort_by(|a, b| a.relative_error.total_cmp(&b.relative_error));
    let total = matches.len();
    matches.truncate(MAX_MATCHES);
    SearchResult {
        query: *query,
        pixel_nm,
        matches,
        total,
    }
}

impl SearchResult {
    /// 응답 JSON.
    pub fn to_json(&self, id: u64, report: &Report) -> Value {
        let matches: Vec<Value> = self
            .matches
            .iter()
            .map(|m| {
                let source = match &m.source {
                    MatchSource::Meta {
                        block,
                        line,
                        section,
                        decoded,
                    } => {
                        let b = report.blocks.get(*block);
                        let tag = b.map_or(0, |b| b.tag);
                        let tag_name = b.map_or("", |b| b.tag_name);
                        let mark = if *decoded {
                            format!(" {DECODED_MARK}")
                        } else {
                            String::new()
                        };
                        Obj::new()
                            .put("kind", "meta")
                            .put("block", *block)
                            .put("page", b.map_or(0, |b| b.page))
                            .put("location", b.map_or("", |b| b.location.as_str()))
                            .put("tag", tag)
                            .put("tag_name", tag_name)
                            .put("section", section.as_str())
                            .put("line", *line)
                            .put("decoded", *decoded)
                            .put(
                                "label",
                                format!("{tag_name}({tag}) [{section}] · {line}번째 줄{mark}"),
                            )
                            .build()
                    }
                    MatchSource::Tag {
                        page,
                        location,
                        tag,
                        name,
                        index,
                    } => Obj::new()
                        .put("kind", "tag")
                        .put("page", *page)
                        .put("location", location.as_str())
                        .put("tag", *tag)
                        .put("tag_name", *name)
                        .put("index", *index)
                        .put(
                            "label",
                            format!("{location} 태그 {name}({tag}) {}번째 값", index + 1),
                        )
                        .build(),
                };
                Obj::new()
                    .put("source", source)
                    .put("raw_line", m.raw_line.as_str())
                    .put("token", m.token.as_str())
                    .put("token_value", m.token_value)
                    .put("interpretation", m.interpretation.as_str())
                    .put("interpreted_value", m.interpreted_value)
                    .put("relative_error", m.relative_error)
                    .build()
            })
            .collect();
        Obj::new()
            .put("id", id)
            .put("value", self.query.value)
            .put("unit", self.query.unit.code())
            .put("tolerance_percent", self.query.tolerance_percent)
            .put_opt("pixel_nm", self.pixel_nm)
            .put("total", self.total)
            .put("truncated", self.total > self.matches.len())
            .put("matches", matches)
            .build()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::report::inspect;
    use pg_tiff::sample::{SampleSpec, sample_fei_tiff};

    fn sample_report() -> Report {
        let spec = SampleSpec {
            width: 512,
            height: 365,
            ..SampleSpec::default()
        };
        inspect("s.tif", &sample_fei_tiff(&spec), true).unwrap()
    }

    fn q(value: f64, unit: Unit, tolerance_percent: f64) -> Query {
        Query {
            value,
            unit,
            tolerance_percent,
        }
    }

    #[test]
    fn finds_user_text_cd_in_nanometres() {
        let r = sample_report();
        let found = search(&r, &q(512.3, Unit::Nm, 0.5));
        let first = &found.matches[0];
        assert_eq!(first.raw_line, "UserText=SAMPLE synthetic CD=512.3nm");
        assert_eq!(first.token, "512.3");
        assert_eq!(first.relative_error, 0.0);
        assert_eq!(
            first.interpretation,
            "나노미터로 저장된 값으로 읽으면 512.3 nm"
        );
        assert!(matches!(&first.source, MatchSource::Meta { section, .. } if section == "User"));
        // µm로 물어도 같은 줄을 찾는다.
        let um = search(&r, &q(0.5123, Unit::Um, 0.5));
        assert!(um.matches.iter().any(|m| m.raw_line.contains("CD=512.3nm")));
    }

    #[test]
    fn metre_values_are_read_in_every_length_unit() {
        let r = sample_report();
        // PixelWidth=3.37e-09 m = 3.37 nm.
        let found = search(&r, &q(3.37, Unit::Nm, 0.5));
        let pw = found
            .matches
            .iter()
            .find(|m| m.raw_line == "PixelWidth=3.37e-09")
            .expect("PixelWidth 줄");
        assert_eq!(pw.interpretation, "미터로 저장된 값으로 읽으면 3.37 nm");
        assert!(pw.relative_error < 1e-12);
        // HFW 1.72544e-06 m = 1.72544 µm(512 px × 3.37 nm).
        let hfw = search(&r, &q(1.72544, Unit::Um, 0.01));
        assert!(hfw.matches.iter().any(|m| m.raw_line.starts_with("HFW=")));
        // 결과는 상대 오차 오름차순이다.
        assert!(
            found
                .matches
                .windows(2)
                .all(|w| w[0].relative_error <= w[1].relative_error)
        );
    }

    #[test]
    fn pixel_unit_uses_pixel_size() {
        let r = sample_report();
        // ResolutionX=512는 픽셀 수 그대로 맞는다.
        let found = search(&r, &q(512.0, Unit::Px, 0.0));
        assert!(
            found
                .matches
                .iter()
                .any(|m| m.raw_line == "ResolutionX=512" && m.relative_error == 0.0)
        );
        // 512.3 nm ÷ 3.37 nm = 152.02 px: CD 줄이 나노미터 해석으로 맞는다.
        let px = search(&r, &q(152.0, Unit::Px, 0.5));
        let cd = px
            .matches
            .iter()
            .find(|m| m.raw_line.contains("CD=512.3nm"))
            .expect("CD 줄");
        assert!(
            cd.interpretation
                .starts_with("나노미터로 저장된 값을 픽셀 크기 3.37 nm로 나누면")
        );
        // nm로 물으면 픽셀 수 해석도 쓴다: 512 px × 3.37 nm = 1725.44 nm.
        let nm = search(&r, &q(1725.44, Unit::Nm, 0.01));
        assert!(
            nm.matches
                .iter()
                .any(|m| m.raw_line == "ResolutionX=512"
                    && m.interpretation.starts_with("픽셀 수로"))
        );
        // 숫자형 태그도 본다.
        assert!(
            found
                .matches
                .iter()
                .any(|m| matches!(m.source, MatchSource::Tag { tag: 256, .. }))
        );
    }

    #[test]
    fn tolerance_limits_matches() {
        let r = sample_report();
        assert!(
            search(&r, &q(514.0, Unit::Nm, 0.5))
                .matches
                .iter()
                .any(|m| m.raw_line.contains("CD=512.3nm"))
        );
        assert!(
            !search(&r, &q(516.0, Unit::Nm, 0.5))
                .matches
                .iter()
                .any(|m| m.raw_line.contains("CD=512.3nm"))
        );
        let raw = search(&r, &q(30000.0, Unit::Raw, 0.0));
        assert!(
            raw.matches
                .iter()
                .all(|m| m.interpretation.starts_with("숫자 그대로"))
        );
        assert!(raw.matches.iter().any(|m| m.raw_line == "HV=30000"));
    }

    #[test]
    fn requests_are_validated() {
        let (id, query) =
            parse_request(br#"{"id":3,"value":512.3,"unit":"nm","tolerance_percent":0.5}"#)
                .unwrap();
        assert_eq!(id, 3);
        assert_eq!(query, q(512.3, Unit::Nm, 0.5));
        let (_, defaults) = parse_request(br#"{"id":1,"value":2}"#).unwrap();
        assert_eq!(defaults, q(2.0, Unit::Nm, DEFAULT_TOLERANCE_PERCENT));
        for bad in [
            &br#"{"id":1,"value":0,"unit":"nm"}"#[..],
            br#"{"id":1,"value":-0.0}"#,
            br#"{"id":1,"value":"x"}"#,
            br#"{"id":1}"#,
            br#"{"value":1}"#,
            br#"{"id":1,"value":1,"unit":"mm"}"#,
            br#"{"id":1,"value":1,"tolerance_percent":-1}"#,
            br#"{"id":1,"value":1,"tolerance_percent":101}"#,
            br#"not json"#,
            &[0xff, 0xfe][..],
        ] {
            let err = parse_request(bad).unwrap_err();
            assert!(!err.is_empty());
        }
        assert!(validate(&q(f64::INFINITY, Unit::Raw, 0.5)).is_err());
        assert!(validate(&q(f64::NAN, Unit::Raw, 0.5)).is_err());
    }

    #[test]
    fn decoded_user_text_unicode_is_searched_instead_of_hex() {
        use crate::report::test_util::{tiff_with_ini, unicode_only_cd_ini};
        let r = inspect("m3.tif", &tiff_with_ini(&unicode_only_cd_ini()), false).unwrap();
        let found = search(&r, &q(512.3, Unit::Nm, 1.0));
        assert_eq!(found.total, 1, "{:#?}", found.matches);
        let m = &found.matches[0];
        assert_eq!(
            m.raw_line,
            "UserTextUnicode(풀어 쓴 글)=SAMPLE synthetic CD=512.3nm"
        );
        assert!(
            matches!(&m.source, MatchSource::Meta { decoded: true, section, .. } if section == "User")
        );
        let json = found.to_json(1, &r);
        let label = json
            .get("matches")
            .and_then(|a| a.at(0))
            .and_then(|m| m.get("source"))
            .and_then(|s| s.get("label"))
            .and_then(Value::as_str)
            .unwrap()
            .to_string();
        assert!(label.ends_with("(풀어 쓴 글)"), "{label}");
        // 16진수 원문 줄의 숫자열은 찾지 않는다.
        let d = r.decoded_line.as_ref().unwrap();
        let hex_line = r.blocks[d.block].line(d.line);
        assert!(hex_line.starts_with("UserTextUnicode="));
        let token = extract_numbers(hex_line)
            .into_iter()
            .find(|t| t.value != 0.0)
            .expect("16진수 줄의 숫자 조각");
        let hex = search(&r, &q(token.value, Unit::Raw, 0.0));
        assert!(
            !hex.matches
                .iter()
                .any(|m| m.raw_line.starts_with("UserTextUnicode=")),
            "{:#?}",
            hex.matches
        );
        // 예시(UserText와 UserTextUnicode가 같은 글)에서는 같은 줄이 한 번만 나온다.
        let sample = sample_report();
        let cd = search(&sample, &q(512.3, Unit::Nm, 0.5));
        assert_eq!(
            cd.matches
                .iter()
                .filter(|m| m.raw_line.contains("512.3"))
                .count(),
            1
        );
    }

    #[test]
    fn results_are_capped_and_json_is_complete() {
        let r = sample_report();
        let found = search(&r, &q(1.0, Unit::Raw, 100.0));
        assert!(found.total >= found.matches.len());
        assert!(found.matches.len() <= MAX_MATCHES);
        let json = search(&r, &q(512.3, Unit::Nm, 0.5)).to_json(7, &r);
        assert_eq!(json.get("id").and_then(Value::as_u64), Some(7));
        let first = json.get("matches").and_then(|m| m.at(0)).unwrap();
        assert_eq!(
            first
                .get("source")
                .and_then(|s| s.get("kind"))
                .and_then(Value::as_str),
            Some("meta")
        );
        assert_eq!(
            first.get("relative_error").and_then(Value::as_f64),
            Some(0.0)
        );
    }
}
