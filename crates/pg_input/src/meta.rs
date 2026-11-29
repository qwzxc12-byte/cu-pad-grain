//! 장비 정보: 보고서 자동 채움용 요약과, 숫자 값을 가진 키 목록.
//!
//! 값을 읽는 규칙(항목 이름, 단위, 우선순위)은 모두 `pg_tiff::fei`가 정한다. 여기서는 그 결과를
//! 보고서·화면에 쓸 꼴로 옮기고 단위만 사람이 읽는 단위로 바꾼다(길이는 미터, 각도는 `pg_tiff`의
//! 잠정 단위 규칙 — 실제 TIFF로 확인 전).

use pg_base::text::format_sig;
use pg_tiff::fei::{AngleReading, Fact, FeiInfo, MetaBlock, MetaKind, Source};
use pg_tiff::fei::{TAG_FEI_HELIOS, TAG_FEI_SFEG, parse_number_prefix};

/// 장비 정보 요약의 값 하나와 그 출처.
#[derive(Debug, Clone, PartialEq)]
pub struct MetaItem {
    /// 기계가 읽는 이름(JSON 키). 예: "stage_tilt".
    pub id: &'static str,
    /// 화면에 보일 항목 이름. 예: "스테이지 기울기".
    pub label: &'static str,
    /// 장비 정보의 원문 값.
    pub raw: String,
    /// 해석한 값([`MetaItem::unit`] 단위). 숫자가 아니거나 해석할 수 없으면 `None`.
    pub value: Option<f64>,
    /// 해석한 값의 단위. 예: "kV", "nA", "°", "nm", "µm". 단위가 없으면 빈 문자열.
    pub unit: &'static str,
    /// 화면·보고서에 그대로 넣을 표시. 예: "0.907571211037051 → 라디안으로 읽어 52.00°".
    pub text: String,
    /// 출처(태그·구역·키·원문 줄).
    pub source: Source,
    /// 해석이 공개 자료 기준의 잠정 규칙에 기대는지(단위 해석 등).
    pub provisional: bool,
}

/// 보고서 자동 채움용 장비 정보 요약. 없는 값은 `None`이다.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct MetaSummary {
    /// 촬영 날짜(`[User] Date`, 원문 그대로).
    pub date: Option<MetaItem>,
    /// 촬영 시각(`[User] Time`, 원문 그대로).
    pub time: Option<MetaItem>,
    /// 장비 모델(`[System] SystemType`, 없으면 `[System] Type`).
    pub model: Option<MetaItem>,
    /// 빔 종류(`[Beam] Beam`).
    pub beam: Option<MetaItem>,
    /// 가속 전압(kV). 빔 구역의 `HV`, 없으면 `[Beam] HV`. 원문은 볼트.
    pub voltage: Option<MetaItem>,
    /// 빔 전류(nA). 빔 구역의 `BeamCurrent`. 원문은 암페어.
    pub current: Option<MetaItem>,
    /// 스테이지 기울기(°). CASE 추정에 쓴 값(`[Stage] StageT`, 없으면 빔 구역 `StageTa`).
    pub stage_tilt: Option<MetaItem>,
    /// 화소 폭(nm). `PixelWidth`(미터), 없으면 HFW ÷ 가로 화소 수.
    pub pixel_width: Option<MetaItem>,
    /// 화소 높이(nm). `PixelHeight`(미터).
    pub pixel_height: Option<MetaItem>,
    /// 가로 시야 HFW(µm). 빔 구역의 `HFW`, 없으면 `[Scan] HorFieldsize`. 원문은 미터.
    pub hfw: Option<MetaItem>,
    /// 스캔 회전(°). `[Beam] ScanRotation`, 없으면 빔 구역의 값.
    pub scan_rotation: Option<MetaItem>,
    /// 기울기 보정 켜짐(`TiltCorrectionIsOn`). 값은 1(켜짐)·0(꺼짐)·없음(읽을 수 없음).
    pub tilt_correction_on: Option<MetaItem>,
    /// 기울기 보정 각도(°, `TiltCorrectionAngle`).
    pub tilt_correction_angle: Option<MetaItem>,
}

impl MetaSummary {
    /// 화면·보고서에 보일 순서로 있는 값만 돌려준다.
    pub fn items(&self) -> Vec<&MetaItem> {
        [
            &self.date,
            &self.time,
            &self.model,
            &self.beam,
            &self.voltage,
            &self.current,
            &self.stage_tilt,
            &self.pixel_width,
            &self.pixel_height,
            &self.hfw,
            &self.scan_rotation,
            &self.tilt_correction_on,
            &self.tilt_correction_angle,
        ]
        .into_iter()
        .filter_map(Option::as_ref)
        .collect()
    }
}

fn item(
    id: &'static str,
    label: &'static str,
    fact: &Fact,
    value: Option<f64>,
    unit: &'static str,
    text: String,
    provisional: bool,
) -> MetaItem {
    MetaItem {
        id,
        label,
        raw: fact.raw.clone(),
        value,
        unit,
        text,
        source: fact.source.clone(),
        provisional,
    }
}

/// 원문을 그대로 보이는 항목.
fn plain(id: &'static str, label: &'static str, fact: &Fact) -> MetaItem {
    item(id, label, fact, None, "", fact.raw.clone(), false)
}

/// 숫자에 배수를 곱해 단위를 바꾼 항목. 숫자가 아니면 원문만 보인다.
fn scaled(
    id: &'static str,
    label: &'static str,
    fact: &Fact,
    factor: f64,
    unit: &'static str,
    raw_unit: &str,
) -> MetaItem {
    let value = fact.number.map(|n| n * factor).filter(|v| v.is_finite());
    let text = match value {
        Some(v) => format!("{} {unit} (원문 {} {raw_unit})", format_sig(v, 6), fact.raw),
        None => format!("{} (숫자로 읽을 수 없음)", fact.raw),
    };
    item(id, label, fact, value, unit, text, true)
}

/// 각도 항목. `stage`면 스테이지 기울기 규칙, 아니면 일반 각도 규칙(둘 다 `pg_tiff`의 잠정 규칙).
fn angle(id: &'static str, label: &'static str, fact: &Fact, stage: bool) -> MetaItem {
    let reading = if stage {
        AngleReading::stage_tilt_of(fact)
    } else {
        AngleReading::general_of(fact)
    };
    let (value, text) = match reading {
        Some(r) => (r.degrees, r.describe()),
        None => (None, format!("{} (숫자로 읽을 수 없음)", fact.raw)),
    };
    item(id, label, fact, value, "°", text, true)
}

/// 빔 구역으로 알려진 이름. 다른 빔의 구역에 있는 값은 이 영상의 값으로 쓰지 않는다.
const BEAM_SECTIONS: [&str; 2] = ["IBeam", "EBeam"];

fn same(a: &str, b: &str) -> bool {
    a.trim().eq_ignore_ascii_case(b.trim())
}

/// 같은 키가 여러 구역에 있을 때(예: `TiltCorrectionIsOn`) 이 영상에 해당하는 값을 고른다.
///
/// 1. 빔 구역(`[Beam] Beam`이 가리키는 구역, 예: `[IBeam]`)의 첫 값.
/// 2. 없으면 다른 빔의 구역(`[IBeam]`·`[EBeam]` 가운데 빔 구역이 아닌 것)이 아닌 곳의 첫 값.
/// 3. 그것도 없으면 `None`(다른 빔 구역의 값은 이 영상의 기록으로 보지 않는다).
///
/// 둘째 값은 고르지 않은 값 가운데 원문이 다른 것이 있는지다(여러 구역에 서로 다르게 기록됨).
pub(crate) fn pick_by_section<'a>(
    facts: &'a [Fact],
    beam_section: Option<&str>,
) -> (Option<&'a Fact>, bool) {
    let in_beam =
        beam_section.and_then(|name| facts.iter().find(|f| same(&f.source.section, name)));
    let other_beam = |section: &str| {
        BEAM_SECTIONS
            .iter()
            .any(|b| same(section, b) && !beam_section.is_some_and(|own| same(own, b)))
    };
    let chosen = in_beam.or_else(|| facts.iter().find(|f| !other_beam(&f.source.section)));
    let conflict = chosen.is_some_and(|c| facts.iter().any(|f| !same(&f.raw, &c.raw)));
    (chosen, conflict)
}

/// 기울기 보정 켜짐 항목.
fn flag(id: &'static str, label: &'static str, fact: &Fact) -> MetaItem {
    let (value, text) = match fact.as_bool() {
        Some(true) => (Some(1.0), format!("켜짐 (원문 {})", fact.raw)),
        Some(false) => (Some(0.0), format!("꺼짐 (원문 {})", fact.raw)),
        None => (None, format!("{} (켜짐·꺼짐으로 읽을 수 없음)", fact.raw)),
    };
    item(id, label, fact, value, "", text, false)
}

/// [`FeiInfo`]에서 보고서 자동 채움용 요약을 만든다.
pub fn summarize(fei: &FeiInfo) -> MetaSummary {
    let f = &fei.facts;
    let beam_section = f.beam_section.as_deref();
    let mut out = MetaSummary {
        date: f.user_date.as_ref().map(|x| plain("date", "촬영 날짜", x)),
        time: f.user_time.as_ref().map(|x| plain("time", "촬영 시각", x)),
        model: f
            .system_type
            .as_ref()
            .or(f.system_kind.as_ref())
            .map(|x| plain("model", "장비 모델", x)),
        beam: f.beam.as_ref().map(|x| {
            let text = format!("{} (원문 {})", f.beam_kind().label(), x.raw);
            item("beam", "빔 종류", x, None, "", text, false)
        }),
        voltage: f
            .beam_hv
            .as_ref()
            .or(f.hv.as_ref())
            .map(|x| scaled("voltage", "가속 전압", x, 1e-3, "kV", "V")),
        current: f
            .beam_current
            .as_ref()
            .map(|x| scaled("current", "빔 전류", x, 1e9, "nA", "A")),
        hfw: f
            .hfw
            .as_ref()
            .or(f.hor_fieldsize.as_ref())
            .map(|x| scaled("hfw", "가로 시야(HFW)", x, 1e6, "µm", "m")),
        ..MetaSummary::default()
    };

    // 스테이지 기울기: CASE 추정에 실제로 쓴 줄.
    if let Some(src) = &fei.case.tilt_source {
        let fact = [f.stage_t.as_ref(), f.beam_stage_ta.as_ref()]
            .into_iter()
            .flatten()
            .find(|x| x.source == *src);
        out.stage_tilt = fact.map(|x| angle("stage_tilt", "스테이지 기울기", x, true));
    }

    // 화소 크기: pg_tiff가 고른 값과 출처를 그대로 쓴다.
    let pixel_item = |id, label, nm: Option<f64>, src: &Option<Source>, from_hfw: bool| {
        let (nm, src) = (nm?, src.as_ref()?);
        let fact = [
            &f.pixel_width,
            &f.pixel_height,
            &f.scan_pixel_width,
            &f.scan_pixel_height,
            &f.hfw,
            &f.hor_fieldsize,
        ]
        .into_iter()
        .flatten()
        .find(|x| x.source == *src)?;
        let text = if from_hfw {
            format!(
                "{} nm/px (HFW {} m ÷ 가로 화소 수로 계산)",
                format_sig(nm, 6),
                fact.raw
            )
        } else {
            format!("{} nm/px (원문 {} m)", format_sig(nm, 6), fact.raw)
        };
        Some(item(id, label, fact, Some(nm), "nm", text, true))
    };
    out.pixel_width = pixel_item(
        "pixel_width",
        "화소 폭",
        fei.pixel.width_nm,
        &fei.pixel.width_source,
        fei.pixel.width_from_hfw,
    );
    out.pixel_height = pixel_item(
        "pixel_height",
        "화소 높이",
        fei.pixel.height_nm,
        &fei.pixel.height_source,
        false,
    );

    out.scan_rotation = f
        .scan_rotation
        .as_ref()
        .or(f.beam_scan_rotation.as_ref())
        .map(|x| angle("scan_rotation", "스캔 회전", x, false));

    let (on, _) = pick_by_section(&f.tilt_correction_is_on, beam_section);
    out.tilt_correction_on = on.map(|x| flag("tilt_correction_on", "기울기 보정", x));
    // 보정 각도는 켜짐 값과 같은 구역의 값을 먼저 쓴다.
    let angle_section = on.map(|x| x.source.section.as_str()).or(beam_section);
    let (corr_angle, _) = pick_by_section(&f.tilt_correction_angle, angle_section);
    out.tilt_correction_angle =
        corr_angle.map(|x| angle("tilt_correction_angle", "기울기 보정 각도", x, false));
    out
}

/// INI 블록을 값을 찾는 순서로 돌려준다: 주 영상 쪽을 먼저, 그 안에서 34682(FEI_HELIOS), 34680(FEI_SFEG),
/// 그 밖의 순서, 같으면 파일 순서. `pg_tiff::fei::extract_facts`가 값을 찾는 순서와 같다.
pub fn ini_block_order(blocks: &[MetaBlock], main_page: usize) -> Vec<usize> {
    let mut order: Vec<usize> = (0..blocks.len())
        .filter(|&i| blocks[i].kind == MetaKind::Ini)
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

/// 숫자 값을 가진 장비 정보 키 하나(화면에서 CD 항목을 고르는 데 쓴다).
#[derive(Debug, Clone, PartialEq)]
pub struct NumericKey {
    /// 출처(블록·태그·구역·키·원문 줄).
    pub source: Source,
    /// 값 원문.
    pub raw: String,
    /// 앞부분에서 읽은 숫자.
    pub number: f64,
    /// 숫자 뒤의 글자(단위 등).
    pub suffix: String,
}

/// [`numeric_keys`]의 결과.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct NumericKeys {
    /// 숫자 값을 가진 키. [`ini_block_order`] 순서, 블록 안에서는 파일에 적힌 순서다.
    pub keys: Vec<NumericKey>,
    /// 한도와 상관없이 센 전체 개수.
    pub total: usize,
}

impl NumericKeys {
    /// 한도 때문에 일부만 담았는지.
    pub fn truncated(&self) -> bool {
        self.total > self.keys.len()
    }
}

/// 장비 정보 전체에서 값이 숫자로 시작하는 키를 모은다. 많으면 앞의 `max`개만 담는다.
pub fn numeric_keys(blocks: &[MetaBlock], main_page: usize, max: usize) -> NumericKeys {
    let mut out = NumericKeys::default();
    for i in ini_block_order(blocks, main_page) {
        let block = &blocks[i];
        for section in &block.sections {
            for entry in &section.entries {
                let Some((number, suffix)) = parse_number_prefix(&entry.value) else {
                    continue;
                };
                // 지문·색 코드·GUID처럼 숫자로 시작하는 16진 글자는 숫자 값이 아니다(CD 항목 후보에서 뺀다).
                if looks_like_hex_token(&entry.value, suffix) {
                    continue;
                }
                out.total += 1;
                if out.keys.len() < max {
                    out.keys.push(NumericKey {
                        source: source_of(blocks, i, &section.name, &entry.key, entry.line),
                        raw: entry.value.clone(),
                        number,
                        suffix: suffix.to_string(),
                    });
                }
            }
        }
    }
    out
}

/// 값이 숫자가 아니라 16진 글자(지문 "3fa94c0b…", 색 코드 "00ff7f", "0x1F", GUID, 날짜 "2024-01-05")인지.
///
/// - 공백 없는 한 덩어리이고, 숫자 뒤 글자가 비어 있지 않을 때만 본다("5.2 nm", "1e-9"는 숫자).
/// - "0x"로 시작하면 16진이다.
/// - 숫자 뒤 글자가 모두 16진 숫자나 '-'이고 그 안에 십진 숫자가 하나라도 있으면 16진 글자로 본다
///   ("3a4f", "00ff7f"). "100dB", "52deg", "10kV"처럼 단위만 붙은 값은 숫자로 남는다.
fn looks_like_hex_token(raw: &str, suffix: &str) -> bool {
    let t = raw.trim();
    if suffix.is_empty() || t.chars().any(char::is_whitespace) {
        return false;
    }
    let body = t.strip_prefix(['+', '-']).unwrap_or(t);
    if let Some(rest) = body.strip_prefix("0x").or_else(|| body.strip_prefix("0X")) {
        return !rest.is_empty() && rest.bytes().all(|b| b.is_ascii_hexdigit());
    }
    suffix.bytes().all(|b| b.is_ascii_hexdigit() || b == b'-')
        && suffix.bytes().any(|b| b.is_ascii_digit())
}

/// 블록 `index`의 줄로 출처를 만든다.
pub(crate) fn source_of(
    blocks: &[MetaBlock],
    index: usize,
    section: &str,
    key: &str,
    line: usize,
) -> Source {
    let block = &blocks[index];
    Source {
        block: index,
        page: block.page,
        tag: block.tag,
        tag_name: block.tag_name,
        section: section.to_string(),
        key: key.to_string(),
        raw_line: block.line(line).to_string(),
        line,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn hex(raw: &str) -> bool {
        let (_, suffix) = parse_number_prefix(raw).unwrap();
        looks_like_hex_token(raw, suffix)
    }

    #[test]
    fn hex_like_values_are_not_numbers() {
        for raw in [
            "3fa94c0b2d",
            "00ff7f",
            "0x1F",
            "0Xab",
            "8e3b-4c2a-11ef",
            "2024-01-05",
            "1e5f3a",
        ] {
            assert!(hex(raw), "{raw}");
        }
        for raw in [
            "5.2", "5.2 nm", "2.5e-06", "100dB", "52deg", "10kV", "2500nm", "-3.1", "12:30:00", "0",
        ] {
            assert!(!hex(raw), "{raw}");
        }
    }
}
