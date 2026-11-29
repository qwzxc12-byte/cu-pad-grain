//! 사용자가 회사 PC에서 손으로 옮겨 적을 줄 목록.
//!
//! 계획서(docs/SPEC.md "실제 TIFF의 장비 정보는 구현 첫 단계의 확인 프로그램으로 받는다")가 요구한 줄은
//! "필수", 확인에 도움이 되는 줄은 "권장"이다. 필수 줄이 TIFF에 없으면 "없음"으로 목록에 남겨서
//! 없다는 사실도 옮겨 적게 한다. 권장 줄은 있을 때만 넣는다.
//!
//! 맨 앞은 계획서가 맨 먼저 꼽은 CD 자리다. 이름으로 찾은 CD 후보가 하나면 그 줄, 여럿이면 후보 모두,
//! 없으면 "아직 찾지 못함" 자리를 필수로 넣는다.

use pg_tiff::fei::{MetaBlock, Source};

use crate::blocks::{Hit, find_all};
use crate::cdfind::{CdCandidate, CdSearch};

/// CD 후보가 없을 때 CD 자리에 붙이는 안내.
pub const CD_NOT_FOUND_NOTE: &str =
    "아직 찾지 못함(화면의 CD 찾기에서 값을 넣어 찾고, 못 찾으면 \"찾지 못함\"이라고 적기)";

/// 옮겨 적을 줄 하나.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TranscribeLine {
    /// 한국어 꼬리표. 예: "스테이지 기울기".
    pub label: &'static str,
    /// 계획서가 요구한 줄인지(필수). 아니면 권장.
    pub required: bool,
    /// 찾은 줄. 예: "[Stage] StageT". 구역을 모르면 "[빔 구역] StageTa"처럼 적는다.
    pub wanted: String,
    /// 찾은 줄의 출처와 원문. 없으면 `None`("없음").
    pub found: Option<Source>,
    /// 옮겨 적는 꼴 `[구역] 키=값`. 없으면 `None`.
    pub copy: Option<String>,
    /// 덧붙이는 안내. 없는 줄이면 "없음" 대신 이 글을 보인다.
    pub note: Option<String>,
    /// CD 자리인지.
    pub cd: bool,
}

impl TranscribeLine {
    /// "필수" 또는 "권장".
    pub fn requirement(&self) -> &'static str {
        if self.required { "필수" } else { "권장" }
    }

    /// 줄 종류: "cd" 또는 "line".
    pub fn kind(&self) -> &'static str {
        if self.cd { "cd" } else { "line" }
    }
}

/// CD 후보를 옮겨 적는 꼴로 쓴다. 구역 줄·XML 줄은 그대로, 그 밖은 `[구역] 줄`.
pub fn cd_copy(c: &CdCandidate) -> String {
    let t = c.raw_line.trim();
    if t.starts_with('[') || t.starts_with('<') || c.section.is_empty() {
        t.to_string()
    } else {
        format!("[{}] {t}", c.section)
    }
}

fn cd_source(c: &CdCandidate, blocks: &[MetaBlock]) -> Source {
    let block = blocks.get(c.block);
    Source {
        block: c.block,
        page: block.map_or(0, |b| b.page),
        tag: block.map_or(0, |b| b.tag),
        tag_name: block.map_or("", |b| b.tag_name),
        section: c.section.clone(),
        key: c.name.clone(),
        raw_line: c.raw_line.clone(),
        line: c.line,
    }
}

/// CD 자리 줄. 후보가 없으면 "아직 찾지 못함" 한 줄, 하나면 그 줄, 여럿이면 후보 모두(필수).
pub fn cd_lines(cd: &CdSearch, blocks: &[MetaBlock]) -> Vec<TranscribeLine> {
    if cd.items.is_empty() {
        return vec![TranscribeLine {
            label: "CD",
            required: true,
            wanted: "CD".to_string(),
            found: None,
            copy: None,
            note: Some(CD_NOT_FOUND_NOTE.to_string()),
            cd: true,
        }];
    }
    let many = cd.total > 1;
    cd.items
        .iter()
        .map(|c| {
            let wanted = match (c.section.is_empty(), c.name.is_empty()) {
                (false, false) => format!("[{}] {}", c.section, c.name),
                (true, false) => c.name.clone(),
                _ => "CD 후보".to_string(),
            };
            TranscribeLine {
                label: if many { "CD 후보" } else { "CD" },
                required: true,
                wanted,
                found: Some(cd_source(c, blocks)),
                copy: Some(cd_copy(c)),
                note: many.then(|| format!("CD 후보 {}개 — 맞는 줄을 골라 적기", cd.total)),
                cd: true,
            }
        })
        .collect()
}

/// 찾을 줄의 구역.
#[derive(Clone, Copy)]
enum Where {
    /// 이름이 정해진 구역.
    Named(&'static str),
    /// `[Beam] Beam`이 가리키는 빔 구역(`[IBeam]`/`[EBeam]`). 모르면 어느 구역이든 찾는다.
    BeamSection,
    /// 어느 구역이든 모두.
    Any,
}

struct Want {
    label: &'static str,
    required: bool,
    place: Where,
    key: &'static str,
}

const fn want(label: &'static str, required: bool, place: Where, key: &'static str) -> Want {
    Want {
        label,
        required,
        place,
        key,
    }
}

/// 찾을 줄 목록(이 순서로 보인다).
const WANTED: [Want; 21] = [
    want("빔 종류", true, Where::Named("Beam"), "Beam"),
    want("스테이지 기울기", true, Where::Named("Stage"), "StageT"),
    want(
        "스테이지 기울기(빔 구역)",
        true,
        Where::BeamSection,
        "StageTa",
    ),
    want(
        "스테이지 기울기(빔 구역)",
        true,
        Where::BeamSection,
        "StageTb",
    ),
    want(
        "기울기 보정 켜짐 여부",
        true,
        Where::Any,
        "TiltCorrectionIsOn",
    ),
    want("기울기 보정 각도", true, Where::Any, "TiltCorrectionAngle"),
    want("스캔 회전", true, Where::Any, "ScanRotation"),
    want("픽셀 폭", true, Where::Any, "PixelWidth"),
    want("픽셀 높이", true, Where::Any, "PixelHeight"),
    want("가로 화소 수", false, Where::Named("Image"), "ResolutionX"),
    want("세로 화소 수", false, Where::Named("Image"), "ResolutionY"),
    want(
        "데이터 바 높이",
        false,
        Where::Named("PrivateFei"),
        "DatabarHeight",
    ),
    want("가로 시야(HFW)", false, Where::BeamSection, "HFW"),
    want("장비 모델", false, Where::Named("System"), "SystemType"),
    want("장비 소프트웨어", false, Where::Named("System"), "Software"),
    want("촬영 날짜", false, Where::Named("User"), "Date"),
    want("촬영 시각", false, Where::Named("User"), "Time"),
    want("가속 전압", false, Where::BeamSection, "HV"),
    want("빔 전류", false, Where::BeamSection, "BeamCurrent"),
    want(
        "시료대 기울기(SpecTilt)",
        false,
        Where::Named("Stage"),
        "SpecTilt",
    ),
    want("PreTilt", false, Where::Any, "PreTilt"),
];

/// 빔 구역에서 찾지 못하면 다른 구역에서도 찾는 키.
const BEAM_FALLBACK_KEYS: [&str; 2] = ["StageTa", "StageTb"];

fn found_line(
    label: &'static str,
    required: bool,
    hit: &Hit,
    blocks: &[MetaBlock],
) -> TranscribeLine {
    TranscribeLine {
        label,
        required,
        wanted: format!("[{}] {}", hit.section, hit.key),
        // 값이 빈 줄은 "(빈 값)"을 붙인다. 빈 값이라는 사실 자체가 정보다(줄이 없는 "없음"과 다르다).
        copy: Some(hit.shown_copy()),
        found: Some(hit.source(blocks)),
        note: None,
        cd: false,
    }
}

/// 옮겨 적을 줄 목록을 만든다. 맨 앞은 CD 자리([`cd_lines`])다.
///
/// `order`는 블록을 볼 순서([`crate::blocks::ini_order`]), `beam_section`은 `[Beam] Beam`이 가리키는
/// 구역 이름(파일에 실제로 있을 때만)이다. 빔 구역에 없는 `StageTa`·`StageTb`는 다른 구역에서도 찾아,
/// 있으면 "빔 구역 밖" 줄로 함께 넣는다(있는 값을 "없음"으로 적어 오지 않게).
pub fn build(
    blocks: &[MetaBlock],
    order: &[usize],
    beam_section: Option<&str>,
    cd: &CdSearch,
) -> Vec<TranscribeLine> {
    let mut lines = cd_lines(cd, blocks);
    for w in &WANTED {
        let (section, shown_section) = match w.place {
            Where::Named(name) => (Some(name), Some(name.to_string())),
            Where::BeamSection => match beam_section {
                Some(name) => (Some(name), Some(name.to_string())),
                None => (None, Some("빔 구역".to_string())),
            },
            Where::Any => (None, None),
        };
        let hits: Vec<Hit> = find_all(blocks, order, section, w.key);
        if hits.is_empty() {
            if w.required {
                let wanted = match &shown_section {
                    Some(s) => format!("[{s}] {}", w.key),
                    None => w.key.to_string(),
                };
                // 빔 구역을 알 때만 다른 구역을 더 찾는다(모르면 이미 모든 구역을 찾았다).
                let elsewhere: Vec<Hit> = match (w.place, section) {
                    (Where::BeamSection, Some(_)) if BEAM_FALLBACK_KEYS.contains(&w.key) => {
                        find_all(blocks, order, None, w.key)
                    }
                    _ => Vec::new(),
                };
                let note = if elsewhere.is_empty() {
                    None
                } else {
                    let mut places: Vec<String> = Vec::new();
                    for h in &elsewhere {
                        let place = format!("[{}]", h.section);
                        if !places.contains(&place) {
                            places.push(place);
                        }
                    }
                    Some(format!(
                        "빔 구역([{}])에는 없음 · 다른 구역에서 찾음: {}",
                        section.unwrap_or(""),
                        places.join(", ")
                    ))
                };
                lines.push(TranscribeLine {
                    label: w.label,
                    required: true,
                    wanted,
                    found: None,
                    copy: None,
                    note,
                    cd: false,
                });
                for hit in &elsewhere {
                    lines.push(found_line("스테이지 기울기(빔 구역 밖)", true, hit, blocks));
                }
            }
            continue;
        }
        for hit in &hits {
            lines.push(found_line(w.label, w.required, hit, blocks));
        }
    }
    lines
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::blocks::ini_order;
    use crate::cdfind::find_cd_candidates;
    use pg_tiff::fei::TAG_FEI_HELIOS;
    use pg_tiff::sample::{SampleCase, SampleSpec, sample_ini};
    use pg_tiff::text::decode_text;

    fn blocks_of(text: &str) -> Vec<MetaBlock> {
        vec![MetaBlock::from_text(
            0,
            "1쪽",
            TAG_FEI_HELIOS,
            decode_text(text.as_bytes()),
            false,
        )]
    }

    fn build_with_cd(blocks: &[MetaBlock], beam: Option<&str>) -> Vec<TranscribeLine> {
        let order = ini_order(blocks, 0);
        let cd = find_cd_candidates(blocks, None);
        build(blocks, &order, beam, &cd)
    }

    #[test]
    fn case1_sample_lists_every_required_line() {
        let ini = sample_ini(&SampleSpec::default());
        let blocks = blocks_of(&ini);
        let lines = build_with_cd(&blocks, Some("IBeam"));
        // 맨 앞은 CD 자리이고 UserText 줄을 가리킨다.
        let first = &lines[0];
        assert!(
            first.cd && first.required && first.label == "CD",
            "{first:#?}"
        );
        assert_eq!(
            first.copy.as_deref(),
            Some("[User] UserText=SAMPLE synthetic CD=512.3nm")
        );
        assert_eq!(first.wanted, "[User] UserText");
        let source = first.found.as_ref().unwrap();
        assert_eq!(source.raw_line, "UserText=SAMPLE synthetic CD=512.3nm");
        assert_eq!(blocks[0].line(source.line), source.raw_line);
        assert!(first.note.is_none());
        assert_eq!(lines.iter().filter(|l| l.cd).count(), 1);
        let required: Vec<&TranscribeLine> = lines.iter().filter(|l| l.required).collect();
        assert!(required.iter().all(|l| l.found.is_some()), "{required:#?}");
        let copies: Vec<&str> = lines.iter().filter_map(|l| l.copy.as_deref()).collect();
        for expected in [
            "[Beam] Beam=IBeam",
            "[Stage] StageT=0.907571211037051",
            "[IBeam] StageTa=0.907571211037051",
            "[IBeam] StageTb=0",
            "[IBeam] TiltCorrectionIsOn=no",
            "[IBeam] TiltCorrectionAngle=0",
            "[Beam] ScanRotation=0",
            "[IBeam] ScanRotation=0",
            "[Scan] PixelWidth=3.37e-09",
            "[IScan] PixelWidth=3.37e-09",
            "[Scan] PixelHeight=3.37e-09",
            "[Image] ResolutionY=2048",
            "[PrivateFei] DatabarHeight=140",
            "[IBeam] HFW=1.035264e-05",
            "[System] SystemType=Helios 5 (synthetic sample)",
            "[User] Date=11/27/2026",
            "[IBeam] BeamCurrent=4e-11",
            "[Stage] SpecTilt=0",
        ] {
            assert!(copies.contains(&expected), "{expected} 없음: {copies:#?}");
        }
        // 필수 줄이 권장 줄보다 앞에 온다.
        let first_optional = lines.iter().position(|l| !l.required).unwrap();
        assert!(lines[first_optional..].iter().all(|l| !l.required));
        // 출처에 줄 번호와 원문이 붙는다.
        let stage = lines.iter().find(|l| l.wanted == "[Stage] StageT").unwrap();
        let source = stage.found.as_ref().unwrap();
        assert_eq!(source.raw_line, "StageT=0.907571211037051");
        assert_eq!(blocks[0].line(source.line), source.raw_line);
        // 권장 줄 가운데 없는 PreTilt는 목록에 넣지 않는다.
        assert!(!lines.iter().any(|l| l.label == "PreTilt"));
    }

    #[test]
    fn missing_required_lines_stay_as_none() {
        let ini = sample_ini(&SampleSpec {
            case: SampleCase::Case2,
            ..SampleSpec::default()
        });
        let blocks = blocks_of(&ini);
        let lines = build_with_cd(&blocks, Some("IBeam"));
        for key in ["TiltCorrectionIsOn", "TiltCorrectionAngle"] {
            let line = lines
                .iter()
                .find(|l| l.wanted == key)
                .unwrap_or_else(|| panic!("{key} 줄이 목록에 없다: {lines:#?}"));
            assert!(line.required);
            assert!(line.found.is_none() && line.copy.is_none());
        }
    }

    #[test]
    fn empty_metadata_gives_only_missing_required_lines() {
        let lines = build(&[], &[], None, &CdSearch::default());
        assert_eq!(lines.len(), 10);
        assert!(lines.iter().all(|l| l.required && l.found.is_none()));
        // CD 후보가 없어도 CD 자리는 필수로 맨 앞에 남는다.
        assert!(lines[0].cd);
        assert_eq!(lines[0].wanted, "CD");
        assert_eq!(lines[0].note.as_deref(), Some(CD_NOT_FOUND_NOTE));
        assert_eq!(lines[1].wanted, "[Beam] Beam");
        assert_eq!(lines[3].wanted, "[빔 구역] StageTa");
        assert_eq!(lines[7].wanted, "ScanRotation");
        assert!(lines[1..].iter().all(|l| l.note.is_none() && !l.cd));
    }

    #[test]
    fn two_cd_candidates_are_both_listed() {
        let text =
            "[User]\r\nUserText=CD 1\r\n[Annot]\r\nMeasuredCD=512nm\r\n[Beam]\r\nBeam=IBeam\r\n";
        let blocks = blocks_of(text);
        let lines = build_with_cd(&blocks, None);
        let cd: Vec<&TranscribeLine> = lines.iter().filter(|l| l.cd).collect();
        assert_eq!(cd.len(), 2, "{lines:#?}");
        assert_eq!(cd[0].copy.as_deref(), Some("[User] UserText=CD 1"));
        assert_eq!(cd[1].copy.as_deref(), Some("[Annot] MeasuredCD=512nm"));
        assert!(cd.iter().all(|l| l.required
            && l.label == "CD 후보"
            && l.note.as_deref() == Some("CD 후보 2개 — 맞는 줄을 골라 적기")));
        // CD 줄이 맨 앞에 모여 있다.
        assert!(lines[0].cd && lines[1].cd && !lines[2].cd);
    }

    #[test]
    fn stage_ta_outside_the_beam_section_is_shown() {
        let text = "[Beam]\r\nBeam=IBeam\r\n[IBeam]\r\nHV=30000\r\n[Stage]\r\nStageT=0.9075712110\r\nStageTa=0.9075712110\r\nStageTb=0\r\n";
        let blocks = blocks_of(text);
        let lines = build_with_cd(&blocks, Some("IBeam"));
        let copies: Vec<&str> = lines.iter().filter_map(|l| l.copy.as_deref()).collect();
        assert!(
            copies.contains(&"[Stage] StageTa=0.9075712110"),
            "{lines:#?}"
        );
        assert!(copies.contains(&"[Stage] StageTb=0"), "{lines:#?}");
        let outside = lines
            .iter()
            .find(|l| l.copy.as_deref() == Some("[Stage] StageTa=0.9075712110"))
            .unwrap();
        assert!(outside.required);
        assert_eq!(outside.label, "스테이지 기울기(빔 구역 밖)");
        for key in ["StageTa", "StageTb"] {
            let missing = lines
                .iter()
                .find(|l| l.wanted == format!("[IBeam] {key}"))
                .unwrap();
            assert!(missing.found.is_none());
            assert_eq!(
                missing.note.as_deref(),
                Some("빔 구역([IBeam])에는 없음 · 다른 구역에서 찾음: [Stage]")
            );
        }
        // 어디에도 없는 줄은 안내 없이 "없음"으로 남는다.
        let none = build_with_cd(
            &blocks_of("[Beam]\r\nBeam=IBeam\r\n[IBeam]\r\nHV=1\r\n"),
            Some("IBeam"),
        );
        let ta = none.iter().find(|l| l.wanted == "[IBeam] StageTa").unwrap();
        assert!(ta.found.is_none() && ta.note.is_none());
    }
}
