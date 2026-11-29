//! CLI 텍스트 보고. v0.1의 묶음 형식을 잇되, 맨 위에 "TIFF 구조" 한 줄과 "잠정 해석"을, 그다음에 묶음
//! (빔 종류, 스테이지 기울기, 픽셀 크기, 기울기 보정, 스캔 회전, CD 후보, 데이터 바)을, 맨 아래에
//! "옮겨 적을 줄"을 둔다. `--raw`면 태그 표와 장비 정보 전체 텍스트를 끝에 덧붙인다.

use std::fmt::Write as _;

use pg_base::text::format_sig;
use pg_tiff::fei::{FeiTagState, MetaKind, Source};

use crate::blocks::mark_empty;
use crate::report::{FactItem, Report, group};

/// "옮겨 적을 줄" 머리의 우선순위 안내(화면과 같은 글).
pub const PRIORITY_NOTE: &str = "  필수 줄은 꼭 적습니다. 권장 줄은 시간이 되면 적습니다. 숫자는 자릿수를 줄이지 말고 그대로 적어 주세요.";

/// "옮겨 적을 줄" 머리의 빈 값·기울기 안내(화면과 같은 뜻).
pub const EMPTY_AND_TILT_NOTE: &str = "  \"(빈 값)\"인 줄은 줄은 있고 값이 비어 있다는 뜻입니다(\"없음\"과 다릅니다). 빈 값이라고 적어 주세요. [Stage] StageT와 빔 구역([IBeam] 등)의 StageTa를 둘 다 적고, 데이터 바가 있으면 거기 찍힌 tilt 글자(예: tilt 52 °)도 함께 적어 주세요.";

/// 보고 하나를 텍스트로 만든다.
pub fn render_text(r: &Report, raw: bool) -> String {
    let mut out = String::new();
    let synthetic = if r.file.synthetic {
        " · 합성 예시"
    } else {
        ""
    };
    let _ = writeln!(
        out,
        "==== {} ({}바이트){synthetic} ====",
        r.file.name, r.file.size
    );
    let _ = writeln!(out, "TIFF 구조: {}", r.tiff.structure_line);
    let _ = writeln!(out, "장비 정보 블록: {}", block_summary(r));
    out.push('\n');
    provisional(&mut out, r);

    for title in [
        group::BEAM,
        group::TILT,
        group::PIXEL,
        group::CORRECTION,
        group::ROTATION,
    ] {
        let _ = writeln!(out, "[{title}]");
        let items: Vec<&FactItem> = r.facts.items.iter().filter(|i| i.group == title).collect();
        if items.is_empty() {
            out.push_str("  후보 없음\n");
        }
        for item in items {
            item_line(&mut out, item);
        }
    }

    out.push_str("[CD 후보]\n");
    if r.cd.items.is_empty() {
        out.push_str("  후보 없음 (장비 정보 전체 텍스트에서 CD 값을 직접 찾아 주세요. --raw로 볼 수 있습니다)\n");
    }
    for c in &r.cd.items {
        let block = r.blocks.get(c.block);
        let _ = writeln!(
            out,
            "  [{}] {}   ({})  ← {}({}) {}번째 줄",
            c.section,
            c.raw_line.trim(),
            c.reason,
            block.map_or("", |b| b.tag_name),
            block.map_or(0, |b| b.tag),
            c.line
        );
    }
    if r.cd.truncated() {
        let _ = writeln!(
            out,
            "  … 후보 {}줄 가운데 앞의 {}줄만 보였습니다.",
            r.cd.total,
            r.cd.items.len()
        );
    }

    out.push_str("[데이터 바]\n");
    let _ = writeln!(out, "  장비 정보: {}", r.databar.meta.note);
    match &r.databar.pixel {
        Some(p) => {
            let _ = writeln!(
                out,
                "  화소 추정: {}행부터 아래 {}행 (확신 {:.2}) {}",
                p.top_row, p.height, p.confidence, p.note
            );
        }
        None => out.push_str("  화소 추정: 데이터 바 같은 띠를 찾지 못했습니다.\n"),
    }
    let _ = writeln!(out, "  판단: {}", r.databar.summary);
    for item in r.facts.items.iter().filter(|i| i.group == group::DATABAR) {
        item_line(&mut out, item);
    }

    let others: Vec<&FactItem> = r
        .facts
        .items
        .iter()
        .filter(|i| {
            [
                group::RESOLUTION,
                group::SYSTEM,
                group::DATE,
                group::CONDITION,
                group::USER,
            ]
            .contains(&i.group)
        })
        .collect();
    if !others.is_empty() {
        out.push_str("[그 밖의 장비 정보]\n");
        for item in others {
            item_line(&mut out, item);
        }
    }

    if !r.warnings.is_empty() {
        out.push_str("\n[경고]\n");
        for w in &r.warnings {
            let _ = writeln!(out, "  · {w}");
        }
    }

    out.push_str(
        "\n[옮겨 적을 줄] 구역 이름까지 줄 그대로 옮겨 적어 주세요. \"없음\"인 줄도 없다고 적어 주세요.\n",
    );
    out.push_str(PRIORITY_NOTE);
    out.push('\n');
    out.push_str(EMPTY_AND_TILT_NOTE);
    out.push('\n');
    for t in &r.transcribe {
        match (&t.copy, &t.found) {
            (Some(copy), Some(source)) => {
                let note = t
                    .note
                    .as_deref()
                    .map(|n| format!("  ← {n}"))
                    .unwrap_or_default();
                let _ = writeln!(
                    out,
                    "  {}  {:<16} {copy}   ({}){note}",
                    t.requirement(),
                    t.label,
                    short_source(source)
                );
            }
            _ => {
                let why = t
                    .note
                    .as_deref()
                    .unwrap_or("없음 (이 TIFF에 이 줄이 없습니다)");
                let _ = writeln!(
                    out,
                    "  {}  {:<16} {} → {why}",
                    t.requirement(),
                    t.label,
                    t.wanted
                );
            }
        }
    }

    if raw {
        raw_sections(&mut out, r);
    }
    out
}

/// 텍스트 블록과 빈 FEI 태그를 한 줄로. 예: "1쪽 34680(FEI_SFEG) base64 XML · 1쪽 34682(FEI_HELIOS) INI 194줄".
fn block_summary(r: &Report) -> String {
    let mut parts: Vec<String> = r
        .blocks
        .iter()
        .map(|b| {
            let what = match b.kind {
                MetaKind::Base64Xml => match b.decoded_xml() {
                    Some(xml) => format!(
                        "base64 XML(풀면 {}글자, --raw로 볼 수 있음)",
                        xml.chars().count()
                    ),
                    None => "base64 XML(풀지 못함, 원문은 --raw)".to_string(),
                },
                _ => format!("{} {}줄", b.kind.label(), b.lines.len()),
            };
            format!("{} {}({}) {what}", b.location, b.tag, b.tag_name)
        })
        .collect();
    for t in r.fei_tags.iter().filter(|t| t.state == FeiTagState::Empty) {
        parts.push(format!(
            "{} {}({}) 빈 태그(값 {}개)",
            t.location,
            t.tag,
            pg_tiff::tags::tag_name(t.tag),
            t.count
        ));
    }
    if parts.is_empty() {
        "없음".to_string()
    } else {
        parts.join(" · ")
    }
}

fn short_source(source: &Source) -> String {
    format!("{}({}) {}번째 줄", source.tag_name, source.tag, source.line)
}

fn item_line(out: &mut String, item: &FactItem) {
    let note = item
        .note
        .as_deref()
        .map(|n| format!("  → {n}"))
        .unwrap_or_default();
    let _ = writeln!(
        out,
        "  {}{note}   ← {}",
        mark_empty(item.fact.copy_line(), &item.fact.raw),
        short_source(&item.fact.source)
    );
}

/// 잠정 해석 머리의 단위 설명(화면과 같은 글).
pub const UNIT_NOTE: &str = "각도는 라디안(공개된 실제 전자빔 TIFF로 확인, 이온빔은 잠정), 길이는 미터(공개된 실제 TIFF로 확인)로 봅니다. 원문 값을 함께 보이니 원문 그대로 적어 주세요.";

fn provisional(out: &mut String, r: &Report) {
    let f = &r.facts;
    let _ = writeln!(
        out,
        "[잠정 해석] 실제 회사 TIFF로 확인하기 전의 추정입니다. {UNIT_NOTE}"
    );
    let sections = match (&f.beam_section, &f.scan_section) {
        (Some(b), Some(s)) => format!(" (빔 구역 [{b}], 스캔 구역 [{s}])"),
        (Some(b), None) => format!(" (빔 구역 [{b}])"),
        _ => String::new(),
    };
    let _ = writeln!(out, "  빔 종류: {}{sections}", f.beam.label());
    let _ = writeln!(out, "  CASE: {}", f.case.guess.label());
    for reason in &f.case.reasons {
        let _ = writeln!(out, "    · {reason}");
    }
    match (&f.case.stage_tilt, &f.case.tilt_source) {
        (Some(a), Some(s)) => {
            let _ = writeln!(out, "  스테이지 기울기: {}   ← {}", a.describe(), s.label());
        }
        _ => out.push_str("  스테이지 기울기: 읽지 못함\n"),
    }
    let p = &f.pixel;
    let nm = |v: Option<f64>| {
        v.map_or_else(
            || "없음".to_string(),
            |x| format!("{} nm/px", format_sig(x, 6)),
        )
    };
    let _ = writeln!(
        out,
        "  픽셀 크기: 폭 {}, 높이 {}{}",
        nm(p.width_nm),
        nm(p.height_nm),
        if p.width_from_hfw {
            " (폭은 HFW ÷ 가로 화소 수로 계산)"
        } else {
            ""
        }
    );
    if let Some(h) = &p.hfw_check {
        let _ = writeln!(
            out,
            "    HFW 대조: PixelWidth × 가로 화소 수 {} = {} m, HFW {} m, 차이 {:.3}% ({})",
            format_sig(h.resolution_x, 6),
            format_sig(h.product_m, 7),
            format_sig(h.hfw_m, 7),
            h.relative_difference * 100.0,
            if h.consistent { "맞음" } else { "다름" }
        );
    }
    for note in &p.notes {
        let _ = writeln!(out, "    · {note}");
    }
    match (&r.decode.ok, &r.decode.error) {
        (Some(d), _) => {
            let mut kind = Vec::new();
            if d.palette {
                kind.push(if d.palette_gray {
                    "팔레트(회색)"
                } else {
                    "팔레트(색)"
                });
            }
            if d.rgb {
                kind.push(if d.rgb_gray { "RGB(회색)" } else { "RGB" });
            }
            if d.white_is_zero {
                kind.push("WhiteIsZero 반전");
            }
            let kind = if kind.is_empty() {
                String::new()
            } else {
                format!(" · {}", kind.join(" · "))
            };
            let window = if d.windowed {
                format!("0.1~99.9% 창 [{}, {}]로 8비트화", d.window_lo, d.window_hi)
            } else {
                "8비트 그대로".to_string()
            };
            let head = if d.truncated_rows > 0 {
                format!("일부만 읽음({}행은 검게 채움)", d.truncated_rows)
            } else {
                "성공".to_string()
            };
            let _ = writeln!(
                out,
                "  화소 디코드: {head} · {}x{} · 파일 {}비트{kind} · 최솟값 {} · 최댓값 {} · {window}",
                d.width, d.height, d.file_bits, d.min, d.max
            );
            if d.truncated_rows > 0 {
                for note in &d.notes {
                    let _ = writeln!(out, "    · {note}");
                }
            }
        }
        (None, Some((kind, why))) => {
            let _ = writeln!(out, "  화소 디코드: 실패({kind}) {why}");
        }
        (None, None) => out.push_str("  화소 디코드: 하지 않음\n"),
    }
    let _ = writeln!(out, "  데이터 바: {}", r.databar.summary);
    out.push('\n');
}

fn raw_sections(out: &mut String, r: &Report) {
    let page = r
        .tiff
        .pages
        .get(r.tiff.main_page)
        .map_or("", |p| p.label.as_str());
    let _ = writeln!(out, "\n[태그 표] {page} (분석 대상 쪽)");
    for t in &r.tags {
        let problem = t
            .problem
            .as_deref()
            .map(|p| format!("  [문제: {p}]"))
            .unwrap_or_default();
        let _ = writeln!(
            out,
            "  {:>5} {} {} x{} = {}{problem}",
            t.tag, t.name, t.type_name, t.count, t.preview
        );
    }
    out.push_str("\n[장비 정보 전체 텍스트]\n");
    if r.blocks.is_empty() {
        out.push_str("  텍스트 태그가 없습니다.\n");
    }
    for (i, b) in r.blocks.iter().enumerate() {
        let _ = writeln!(
            out,
            "--- 블록 {}: {} 태그 {}({}) · {} · {} · {}줄 ---",
            i + 1,
            b.location,
            b.tag,
            b.tag_name,
            b.kind.label(),
            b.encoding_label(),
            b.lines.len()
        );
        for (n, line) in b.lines.iter().enumerate() {
            let _ = writeln!(out, "{:>6} | {line}", n + 1);
        }
        if b.lines_truncated {
            out.push_str("  … 줄이 너무 많아 여기까지만 나눠 읽었습니다.\n");
        }
        if b.kind == MetaKind::Base64Xml {
            match b.decoded_xml() {
                Some(xml) => {
                    let broken = break_xml_tags(&xml);
                    let lines: Vec<&str> = broken.lines().collect();
                    let _ = writeln!(
                        out,
                        "--- 블록 {}을 base64에서 풀어 쓴 XML · {}줄(읽기 좋게 태그마다 줄을 나눔) ---",
                        i + 1,
                        lines.len()
                    );
                    for (n, line) in lines.iter().enumerate() {
                        let _ = writeln!(out, "{:>6} | {line}", n + 1);
                    }
                }
                None => {
                    let _ = writeln!(
                        out,
                        "  (블록 {}은 base64 XML로 보이지만 풀지 못했습니다. 위 원문을 그대로 두세요.)",
                        i + 1
                    );
                }
            }
        }
    }
}

/// 한 줄로 붙은 XML을 읽기 좋게 나눈다: `>` 바로 뒤에 `<`가 오면 그 사이에서 줄을 바꾼다. 글자는 바꾸지 않는다.
/// 화면(`app.js`)도 같은 규칙으로 나눈다.
pub fn break_xml_tags(xml: &str) -> String {
    let mut out = String::with_capacity(xml.len() + xml.len() / 16);
    let mut previous = '\0';
    for c in xml.chars() {
        if previous == '>' && c == '<' {
            out.push('\n');
        }
        out.push(c);
        previous = c;
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::report::inspect;
    use pg_tiff::sample::{SampleCase, SampleSpec, sample_fei_tiff};

    fn text_of(case: SampleCase, raw: bool) -> String {
        let spec = SampleSpec {
            case,
            width: 640,
            height: 456,
            ..SampleSpec::default()
        };
        let r = inspect("예시 파일.tif", &sample_fei_tiff(&spec), true).unwrap();
        render_text(&r, raw)
    }

    #[test]
    fn sections_come_in_the_documented_order() {
        let text = text_of(SampleCase::Case1, false);
        let order = [
            "TIFF 구조: TIFF(II) 1쪽 · 640x456",
            "[잠정 해석]",
            "[빔 종류]",
            "[스테이지 기울기]",
            "[픽셀 크기]",
            "[기울기 보정]",
            "[스캔 회전]",
            "[CD 후보]",
            "[데이터 바]",
            "[옮겨 적을 줄]",
        ];
        let mut at = 0;
        for heading in order {
            let found = text[at..]
                .find(heading)
                .unwrap_or_else(|| panic!("{heading} 없음 또는 순서 틀림:\n{text}"));
            at += found + heading.len();
        }
        assert!(text.starts_with("==== 예시 파일.tif ("));
        assert!(text.contains("  CASE: CASE 1(정면 90° 관찰)"));
        assert!(text.contains("라디안으로 읽어 52.00°"));
        assert!(text.contains("  [Stage] StageT=0.907571211037051  → "));
        assert!(text.contains("필수  빔 종류"));
        assert!(text.contains("[Beam] Beam=IBeam   (FEI_HELIOS(34682) "));
        assert!(text.contains("UserText=SAMPLE synthetic CD=512.3nm"));
        assert!(text.contains("픽셀 크기: 폭 3.37 nm/px, 높이 3.37 nm/px"));
        assert!(!text.contains("[장비 정보 전체 텍스트]"));
    }

    #[test]
    fn missing_lines_and_raw_text() {
        let text = text_of(SampleCase::Case2, true);
        assert!(text.contains("  CASE: CASE 2(52° 비스듬히 관찰)"));
        assert!(text.contains("TiltCorrectionIsOn → 없음"));
        assert!(text.contains("[기울기 보정]\n  후보 없음\n"));
        assert!(text.contains("[장비 정보 전체 텍스트]"));
        assert!(text.contains("--- 블록 1: 1쪽 태그 34682(FEI_HELIOS) · INI"));
        assert!(text.contains("     1 | [User]"));
        assert!(text.contains("[태그 표] 1쪽"));
        assert!(text.contains("34682 FEI_HELIOS ASCII"));
    }

    #[test]
    fn transcribe_list_starts_with_cd_and_explains_priority() {
        let text = text_of(SampleCase::Case1, false);
        let at = text.find("[옮겨 적을 줄]").unwrap();
        let list = &text[at..];
        assert!(list.contains(PRIORITY_NOTE.trim()), "{list}");
        assert!(list.contains(EMPTY_AND_TILT_NOTE.trim()), "{list}");
        assert!(list.contains("tilt 52 °") && list.contains("StageTa"));
        // 머리 세 줄 다음 첫 줄이 CD 줄이다.
        let first = list.lines().nth(3).unwrap();
        assert!(
            first.starts_with("  필수  CD ")
                && first.contains("[User] UserText=SAMPLE synthetic CD=512.3nm"),
            "{first}"
        );
    }

    #[test]
    fn empty_values_and_base64_xml_are_shown() {
        use crate::report::test_util::hydra_like_tiff;
        let r = inspect("hydra.tif", &hydra_like_tiff(), false).unwrap();
        let text = render_text(&r, false);
        // 빈 값은 '(빈 값)'으로, 옮겨 적을 줄에도 그대로.
        assert!(
            text.contains("[IBeam] TiltCorrectionIsOn= (빈 값)   (FEI_HELIOS(34682)"),
            "{text}"
        );
        assert!(text.contains("[IBeam] TiltCorrectionAngle= (빈 값)"));
        assert!(!text.contains("TiltCorrectionIsOn → 없음"), "{text}");
        assert!(text.contains("빈 값: 줄은 있지만 = 뒤가 비어 있습니다"));
        // 장비 정보 블록 줄에 base64 XML이 보인다.
        assert!(
            text.contains("장비 정보 블록: 1쪽 34680(FEI_SFEG) base64 XML(풀면 "),
            "{text}"
        );
        assert!(text.contains("1쪽 34682(FEI_HELIOS) INI 13줄"), "{text}");
        assert!(text.contains(UNIT_NOTE));
        assert!(r.warnings.is_empty(), "{:?}", r.warnings);
        // --raw: 원문 base64와 풀어 쓴 XML이 모두 나온다.
        let raw = render_text(&r, true);
        assert!(
            raw.contains("--- 블록 1: 1쪽 태그 34680(FEI_SFEG) · base64 XML"),
            "{raw}"
        );
        assert!(raw.contains("     1 | 77u/PD94"), "{raw}");
        assert!(
            raw.contains(
                "--- 블록 1을 base64에서 풀어 쓴 XML · 4줄(읽기 좋게 태그마다 줄을 나눔) ---"
            ),
            "{raw}"
        );
        assert_eq!(
            break_xml_tags("<?xml?><a><b>1</b></a>"),
            "<?xml?>\n<a>\n<b>1</b>\n</a>"
        );
        assert_eq!(break_xml_tags("a > < b"), "a > < b");
        assert!(raw.contains("     3 |   <Tilt>0.274032</Tilt>"), "{raw}");
    }

    #[test]
    fn empty_fei_tag_is_explained() {
        let bytes = crate::report::test_util::empty_fei_tag_tiff();
        let r = inspect("slice.tif", &bytes, false).unwrap();
        let text = render_text(&r, false);
        assert!(
            text.contains("장비 정보 블록: 1쪽 34682(FEI_HELIOS) 빈 태그(값 1개)"),
            "{text}"
        );
        assert!(
            text.contains("FEI 장비 정보 태그가 비어 있습니다(1쪽 34682(FEI_HELIOS); Slice&View"),
            "{text}"
        );
        assert!(!text.contains("알려진 항목을 하나도"), "{text}");
    }

    #[test]
    fn notes_replace_the_plain_missing_word() {
        use crate::report::test_util::{stage_ta_outside_beam_ini, tiff_with_ini};
        let r = inspect(
            "m2.tif",
            &tiff_with_ini(&stage_ta_outside_beam_ini()),
            false,
        )
        .unwrap();
        let text = render_text(&r, false);
        assert!(
            text.contains(
                "[IBeam] StageTa → 빔 구역([IBeam])에는 없음 · 다른 구역에서 찾음: [Stage]"
            ),
            "{text}"
        );
        assert!(text.contains("[Stage] StageTa=0.9075712110"));
        let plain = pg_tiff::write::write_tiff(
            8,
            8,
            pg_tiff::write::PixelData::Gray8(&[0; 64]),
            &pg_tiff::write::WriteOptions::default(),
        )
        .unwrap();
        let none = render_text(&inspect("plain.tif", &plain, false).unwrap(), false);
        assert!(
            none.contains(&format!("CD → {}", crate::transcribe::CD_NOT_FOUND_NOTE)),
            "{none}"
        );
    }
}
