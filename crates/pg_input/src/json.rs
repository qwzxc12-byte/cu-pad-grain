//! 판단 결과·규칙·사용자 입력을 `pg_base`의 JSON으로 내보내고 읽는다(보고서·화면·설정 저장용).
//!
//! 키 이름은 영어 식별자, 화면에 보일 문장은 한국어 그대로다. 내보낸 것을 다시 읽으면 같은 값이 된다
//! (`Decision`, `Rules`, `Overrides`). 읽을 때 빠진 키는 기본값(`Rules`) 또는 `None`으로 보고, 형식이 틀린 값은
//! 오류로 돌려준다.

use pg_base::{Obj, Value};
use pg_tiff::fei::{BeamKind, CaseGuess, Source};

use crate::decide::{
    Case, CaseDecision, CaseStatus, CdReading, CdSource, CdUnit, Decision, DeviceAnswer,
    DeviceCorrection, NeededInput, Overrides, Rules, Scale, ScaleStatus, ScanRotation,
    VerticalCorrection,
};
use crate::error::InputError;
use crate::load::{DatabarCut, LoadedImage, PageSummary, PixelConversion};
use crate::meta::{MetaItem, MetaSummary};

fn bad(what: &str) -> InputError {
    InputError::InvalidOptions(format!(
        "JSON을 읽지 못했습니다: '{what}' 값의 형식이 맞지 않습니다."
    ))
}

fn missing(what: &str) -> InputError {
    InputError::InvalidOptions(format!("JSON을 읽지 못했습니다: '{what}' 값이 없습니다."))
}

/// 객체의 키. 없거나 null이면 `None`.
fn field<'a>(v: &'a Value, key: &str) -> Option<&'a Value> {
    v.get(key).filter(|x| !x.is_null())
}

fn req<'a>(v: &'a Value, key: &str) -> Result<&'a Value, InputError> {
    field(v, key).ok_or_else(|| missing(key))
}

fn f64_of(v: &Value, key: &str) -> Result<f64, InputError> {
    req(v, key)?.as_f64().ok_or_else(|| bad(key))
}

fn opt_f64(v: &Value, key: &str) -> Result<Option<f64>, InputError> {
    field(v, key)
        .map(|x| x.as_f64().ok_or_else(|| bad(key)))
        .transpose()
}

fn str_of<'a>(v: &'a Value, key: &str) -> Result<&'a str, InputError> {
    req(v, key)?.as_str().ok_or_else(|| bad(key))
}

fn opt_string(v: &Value, key: &str) -> Result<Option<String>, InputError> {
    field(v, key)
        .map(|x| x.as_str().map(str::to_string).ok_or_else(|| bad(key)))
        .transpose()
}

fn bool_of(v: &Value, key: &str) -> Result<bool, InputError> {
    req(v, key)?.as_bool().ok_or_else(|| bad(key))
}

fn usize_of(v: &Value, key: &str) -> Result<usize, InputError> {
    req(v, key)?
        .as_u64()
        .and_then(|n| usize::try_from(n).ok())
        .ok_or_else(|| bad(key))
}

fn strings(v: &Value, key: &str) -> Result<Vec<String>, InputError> {
    match field(v, key) {
        None => Ok(Vec::new()),
        Some(x) => x
            .as_array()
            .ok_or_else(|| bad(key))?
            .iter()
            .map(|s| s.as_str().map(str::to_string).ok_or_else(|| bad(key)))
            .collect(),
    }
}

fn enum_of<T>(v: &Value, key: &str, parse: fn(&str) -> Option<T>) -> Result<T, InputError> {
    parse(str_of(v, key)?).ok_or_else(|| bad(key))
}

fn opt_enum<T>(
    v: &Value,
    key: &str,
    parse: fn(&str) -> Option<T>,
) -> Result<Option<T>, InputError> {
    field(v, key)
        .map(|x| x.as_str().and_then(parse).ok_or_else(|| bad(key)))
        .transpose()
}

fn obj<'a>(v: &'a Value, what: &str) -> Result<&'a Value, InputError> {
    if v.as_object().is_some() {
        Ok(v)
    } else {
        Err(bad(what))
    }
}

// ---------------------------------------------------------------------------
// 출처·열거형
// ---------------------------------------------------------------------------

/// 출처를 JSON으로.
pub fn source_to_json(s: &Source) -> Value {
    Obj::new()
        .put("block", s.block)
        .put("page", s.page)
        .put("tag", s.tag)
        .put("tag_name", s.tag_name)
        .put("section", s.section.as_str())
        .put("key", s.key.as_str())
        .put("raw_line", s.raw_line.as_str())
        .put("line", s.line)
        .put("label", s.label())
        .build()
}

/// JSON에서 출처를 읽는다. 태그 이름은 태그 번호로 다시 찾는다.
pub fn source_from_json(v: &Value) -> Result<Source, InputError> {
    let v = obj(v, "source")?;
    let tag = req(v, "tag")?
        .as_u64()
        .and_then(|n| u16::try_from(n).ok())
        .ok_or_else(|| bad("tag"))?;
    Ok(Source {
        block: usize_of(v, "block")?,
        page: usize_of(v, "page")?,
        tag,
        tag_name: pg_tiff::tags::tag_name(tag),
        section: str_of(v, "section")?.to_string(),
        key: str_of(v, "key")?.to_string(),
        raw_line: str_of(v, "raw_line")?.to_string(),
        line: usize_of(v, "line")?,
    })
}

fn opt_source(v: &Value, key: &str) -> Result<Option<Source>, InputError> {
    field(v, key).map(source_from_json).transpose()
}

fn source_value(s: &Option<Source>) -> Value {
    s.as_ref().map_or(Value::Null, source_to_json)
}

/// `pg_tiff`의 CASE 추정 값의 이름.
pub fn guess_id(g: CaseGuess) -> &'static str {
    match g {
        CaseGuess::Case1 => "case1",
        CaseGuess::Case2 => "case2",
        CaseGuess::OtherTilt => "other_tilt",
        CaseGuess::NotIonBeam => "not_ion_beam",
        CaseGuess::Undetermined => "undetermined",
    }
}

fn guess_from_id(id: &str) -> Option<CaseGuess> {
    [
        CaseGuess::Case1,
        CaseGuess::Case2,
        CaseGuess::OtherTilt,
        CaseGuess::NotIonBeam,
        CaseGuess::Undetermined,
    ]
    .into_iter()
    .find(|g| guess_id(*g) == id)
}

/// 빔 종류의 이름.
pub fn beam_id(b: BeamKind) -> &'static str {
    match b {
        BeamKind::Ion => "ion",
        BeamKind::Electron => "electron",
        BeamKind::Unknown => "unknown",
    }
}

fn beam_from_id(id: &str) -> Option<BeamKind> {
    [BeamKind::Ion, BeamKind::Electron, BeamKind::Unknown]
        .into_iter()
        .find(|b| beam_id(*b) == id)
}

// ---------------------------------------------------------------------------
// 규칙·사용자 입력
// ---------------------------------------------------------------------------

impl Rules {
    /// JSON으로 내보낸다.
    pub fn to_json(&self) -> Value {
        let sources: Vec<Value> = self
            .cd_sources
            .iter()
            .map(|s| {
                Obj::new()
                    .put("section", s.section.clone())
                    .put("key", s.key.as_str())
                    .put("marker", s.marker.clone())
                    .put("unit", s.unit.id())
                    .build()
            })
            .collect();
        Obj::new()
            .put("fib_angle_deg", self.fib_angle_deg)
            .put("tilt_tolerance_deg", self.tilt_tolerance_deg)
            .put(
                "scan_rotation_tolerance_deg",
                self.scan_rotation_tolerance_deg,
            )
            .put("pixel_size_ratio", self.pixel_size_ratio)
            .put("pixel_aspect_tolerance", self.pixel_aspect_tolerance)
            .put("cd_sources", sources)
            .build()
    }

    /// JSON에서 읽는다. 빠진 키는 기본값이다. 값의 범위는 [`Rules::sanitized`]가 [`crate::decide`] 때 맞춘다.
    pub fn from_json(v: &Value) -> Result<Rules, InputError> {
        let v = obj(v, "rules")?;
        let d = Rules::default();
        let num = |key: &str, default: f64| opt_f64(v, key).map(|x| x.unwrap_or(default));
        let cd_sources = match field(v, "cd_sources") {
            None => Vec::new(),
            Some(list) => list
                .as_array()
                .ok_or_else(|| bad("cd_sources"))?
                .iter()
                .map(|s| {
                    let s = obj(s, "cd_sources")?;
                    Ok(CdSource {
                        section: opt_string(s, "section")?,
                        key: str_of(s, "key")?.to_string(),
                        marker: opt_string(s, "marker")?,
                        unit: opt_enum(s, "unit", CdUnit::from_id)?.unwrap_or(CdUnit::Auto),
                    })
                })
                .collect::<Result<Vec<_>, InputError>>()?,
        };
        Ok(Rules {
            fib_angle_deg: num("fib_angle_deg", d.fib_angle_deg)?,
            tilt_tolerance_deg: num("tilt_tolerance_deg", d.tilt_tolerance_deg)?,
            scan_rotation_tolerance_deg: num(
                "scan_rotation_tolerance_deg",
                d.scan_rotation_tolerance_deg,
            )?,
            pixel_size_ratio: num("pixel_size_ratio", d.pixel_size_ratio)?,
            pixel_aspect_tolerance: num("pixel_aspect_tolerance", d.pixel_aspect_tolerance)?,
            cd_sources,
        })
    }

    /// JSON 글자에서 읽는다.
    pub fn from_json_text(text: &str) -> Result<Rules, InputError> {
        let v = Value::parse(text)
            .map_err(|e| InputError::InvalidOptions(format!("설정 JSON을 읽지 못했습니다: {e}")))?;
        Rules::from_json(&v)
    }
}

impl Overrides {
    /// JSON으로 내보낸다.
    pub fn to_json(&self) -> Value {
        Obj::new()
            .put("case", self.case.map(Case::id))
            .put("fib_angle_deg", self.fib_angle_deg)
            .put(
                "device_corrected",
                self.device_corrected.map(DeviceAnswer::id),
            )
            .put("pixel_size_nm", self.pixel_size_nm)
            .build()
    }

    /// JSON에서 읽는다. 빠진 키는 "정하지 않음"이다.
    pub fn from_json(v: &Value) -> Result<Overrides, InputError> {
        let v = obj(v, "overrides")?;
        Ok(Overrides {
            fib_angle_deg: opt_f64(v, "fib_angle_deg")?,
            case: opt_enum(v, "case", Case::from_id)?,
            device_corrected: opt_enum(v, "device_corrected", DeviceAnswer::from_id)?,
            pixel_size_nm: opt_f64(v, "pixel_size_nm")?,
        })
    }
}

// ---------------------------------------------------------------------------
// 판단 결과
// ---------------------------------------------------------------------------

impl Decision {
    /// JSON으로 내보낸다. `status_line`과 `excluded`는 읽을 때 무시하는 표시용 값이다.
    pub fn to_json(&self) -> Value {
        let c = &self.case;
        let case = Obj::new()
            .put("status", c.status.id())
            .put("status_label", c.status.label())
            .put("case", c.case.map(Case::id))
            .put("case_label", c.case.map(Case::label))
            .put("auto", guess_id(c.auto))
            .put("beam", beam_id(c.beam))
            .put("beam_label", c.beam.label())
            .put("tilt_raw", c.tilt_raw.clone())
            .put("tilt_deg", c.tilt_deg)
            .put("tilt_source", source_value(&c.tilt_source))
            .put("override_rejected", c.override_rejected)
            .put("reasons", c.reasons.clone())
            .put("summary", c.summary.as_str())
            .build();
        let t = &self.vertical;
        let vertical = Obj::new()
            .put("view_angle_deg", t.view_angle_deg)
            .put("target", t.target)
            .put("device_factor", t.device_factor)
            .put("factor", t.factor)
            .put("device", t.device.id())
            .put("device_label", t.device.label())
            .put("device_angle_deg", t.device_angle_deg)
            .put("device_source", source_value(&t.device_source))
            .put("unverified", t.unverified)
            .put("provisional", t.provisional)
            .put("basis", t.basis.as_str())
            .build();
        let s = &self.scale;
        let scale = Obj::new()
            .put("status", s.status.id())
            .put("status_label", s.status.label())
            .put("recorded_w_nm", s.recorded_w_nm)
            .put("recorded_h_nm", s.recorded_h_nm)
            .put("base_nm", s.base_nm)
            .put("px_w_nm", s.px_w_nm)
            .put("px_h_nm", s.px_h_nm)
            .put("source", source_value(&s.source))
            .put("basis", s.basis.as_str())
            .put("notes", s.notes.clone())
            .build();
        let r = &self.scan_rotation;
        let rotation = Obj::new()
            .put("raw", r.raw.clone())
            .put("deg", r.deg)
            .put("source", source_value(&r.source))
            .put("off_axis", r.off_axis)
            .put("upside_down", r.upside_down)
            .put("warning", r.warning.clone())
            .build();
        let d = &self.cd;
        let cd = Obj::new()
            .put("value_nm", d.value_nm)
            .put("raw", d.raw.clone())
            .put("source", source_value(&d.source))
            .put("rule_index", d.rule_index)
            .put("unit", d.unit.map(CdUnit::id))
            .put("unit_guessed", d.unit_guessed)
            .put("note", d.note.as_str())
            .build();
        let needs: Vec<Value> = self
            .needs
            .iter()
            .map(|n| {
                Obj::new()
                    .put("id", n.id())
                    .put("question", n.question())
                    .build()
            })
            .collect();
        Obj::new()
            .put("status_line", self.status_line())
            .put("ready", self.ready)
            .put("excluded", self.excluded())
            .put("case", case)
            .put("vertical", vertical)
            .put("scale", scale)
            .put("scan_rotation", rotation)
            .put("cd", cd)
            .put("needs", needs)
            .put("warnings", self.warnings.clone())
            .build()
    }

    /// [`Decision::to_json`]으로 내보낸 것을 읽는다.
    pub fn from_json(v: &Value) -> Result<Decision, InputError> {
        let v = obj(v, "decision")?;
        let c = obj(req(v, "case")?, "case")?;
        let case = CaseDecision {
            status: enum_of(c, "status", CaseStatus::from_id)?,
            case: opt_enum(c, "case", Case::from_id)?,
            auto: enum_of(c, "auto", guess_from_id)?,
            beam: enum_of(c, "beam", beam_from_id)?,
            tilt_raw: opt_string(c, "tilt_raw")?,
            tilt_deg: opt_f64(c, "tilt_deg")?,
            tilt_source: opt_source(c, "tilt_source")?,
            override_rejected: bool_of(c, "override_rejected")?,
            reasons: strings(c, "reasons")?,
            summary: str_of(c, "summary")?.to_string(),
        };
        let t = obj(req(v, "vertical")?, "vertical")?;
        let vertical = VerticalCorrection {
            view_angle_deg: opt_f64(t, "view_angle_deg")?.or_else(|| case.case.map(|kind| {
                if kind == Case::Case1 { 90.0 } else { crate::CASE2_VIEW_DEG }
            })),
            target: f64_of(t, "target")?,
            device_factor: f64_of(t, "device_factor")?,
            factor: f64_of(t, "factor")?,
            device: enum_of(t, "device", DeviceCorrection::from_id)?,
            device_angle_deg: opt_f64(t, "device_angle_deg")?,
            device_source: opt_source(t, "device_source")?,
            unverified: bool_of(t, "unverified")?,
            provisional: bool_of(t, "provisional")?,
            basis: str_of(t, "basis")?.to_string(),
        };
        let s = obj(req(v, "scale")?, "scale")?;
        let scale = Scale {
            status: enum_of(s, "status", ScaleStatus::from_id)?,
            recorded_w_nm: opt_f64(s, "recorded_w_nm")?,
            recorded_h_nm: opt_f64(s, "recorded_h_nm")?,
            base_nm: opt_f64(s, "base_nm")?,
            px_w_nm: opt_f64(s, "px_w_nm")?,
            px_h_nm: opt_f64(s, "px_h_nm")?,
            source: opt_source(s, "source")?,
            basis: str_of(s, "basis")?.to_string(),
            notes: strings(s, "notes")?,
        };
        let r = obj(req(v, "scan_rotation")?, "scan_rotation")?;
        let scan_rotation = ScanRotation {
            raw: opt_string(r, "raw")?,
            deg: opt_f64(r, "deg")?,
            source: opt_source(r, "source")?,
            off_axis: bool_of(r, "off_axis")?,
            upside_down: bool_of(r, "upside_down")?,
            warning: opt_string(r, "warning")?,
        };
        let d = obj(req(v, "cd")?, "cd")?;
        let cd = CdReading {
            value_nm: opt_f64(d, "value_nm")?,
            raw: opt_string(d, "raw")?,
            source: opt_source(d, "source")?,
            rule_index: field(d, "rule_index")
                .map(|_| usize_of(d, "rule_index"))
                .transpose()?,
            unit: opt_enum(d, "unit", CdUnit::from_id)?,
            unit_guessed: bool_of(d, "unit_guessed")?,
            note: str_of(d, "note")?.to_string(),
        };
        let needs = match field(v, "needs") {
            None => Vec::new(),
            Some(list) => list
                .as_array()
                .ok_or_else(|| bad("needs"))?
                .iter()
                .map(|n| enum_of(n, "id", NeededInput::from_id))
                .collect::<Result<Vec<_>, InputError>>()?,
        };
        Ok(Decision {
            case,
            vertical,
            scale,
            scan_rotation,
            cd,
            needs,
            ready: bool_of(v, "ready")?,
            warnings: strings(v, "warnings")?,
        })
    }
}

// ---------------------------------------------------------------------------
// 읽어 낸 이미지(화소 제외)
// ---------------------------------------------------------------------------

impl MetaItem {
    /// JSON으로 내보낸다.
    pub fn to_json(&self) -> Value {
        Obj::new()
            .put("id", self.id)
            .put("label", self.label)
            .put("raw", self.raw.as_str())
            .put("value", self.value)
            .put("unit", self.unit)
            .put("text", self.text.as_str())
            .put("provisional", self.provisional)
            .put("source", source_to_json(&self.source))
            .build()
    }
}

impl MetaSummary {
    /// JSON으로 내보낸다: 항목 id를 키로 한 객체(없는 항목은 null).
    pub fn to_json(&self) -> Value {
        let slots: [(&str, &Option<MetaItem>); 13] = [
            ("date", &self.date),
            ("time", &self.time),
            ("model", &self.model),
            ("beam", &self.beam),
            ("voltage", &self.voltage),
            ("current", &self.current),
            ("stage_tilt", &self.stage_tilt),
            ("pixel_width", &self.pixel_width),
            ("pixel_height", &self.pixel_height),
            ("hfw", &self.hfw),
            ("scan_rotation", &self.scan_rotation),
            ("tilt_correction_on", &self.tilt_correction_on),
            ("tilt_correction_angle", &self.tilt_correction_angle),
        ];
        let mut o = Obj::new();
        for (key, item) in slots {
            o.set(key, item.as_ref().map_or(Value::Null, MetaItem::to_json));
        }
        o.build()
    }
}

impl PageSummary {
    /// JSON으로 내보낸다.
    pub fn to_json(&self) -> Value {
        Obj::new()
            .put("total_pages", self.total_pages)
            .put("thumbnail_pages", self.thumbnail_pages)
            .put("analyzed_page", self.analyzed_page)
            .put("first_page_only", self.first_page_only)
            .put("note", self.note.clone())
            .build()
    }
}

impl PixelConversion {
    /// JSON으로 내보낸다.
    pub fn to_json(&self) -> Value {
        Obj::new()
            .put("file_bits", self.file_bits)
            .put("was_rgb", self.was_rgb)
            .put("was_palette", self.was_palette)
            .put("white_is_zero", self.white_is_zero)
            .put("alpha_dropped", self.alpha_dropped)
            .put("converted_to_8bit", self.converted_to_8bit)
            .put("window_lo", self.window_lo)
            .put("window_hi", self.window_hi)
            .put("lo_percent", self.lo_percent)
            .put("hi_percent", self.hi_percent)
            .put("label", self.label.as_str())
            .put("notes", self.notes.clone())
            .build()
    }
}

impl DatabarCut {
    /// JSON으로 내보낸다.
    pub fn to_json(&self) -> Value {
        Obj::new()
            .put("rows", self.rows)
            .put("basis", self.basis.id())
            .put("basis_label", self.basis.label())
            .put("needs_check", self.needs_check)
            .put("meta_rows", self.meta_rows)
            .put("pixel_rows", self.pixel_rows)
            .put("pixel_confidence", self.pixel_confidence)
            .put("note", self.note.as_str())
            .build()
    }
}

impl LoadedImage {
    /// 화소를 뺀 정보를 JSON으로 내보낸다(화면 목록·보고서의 이미지별 표용).
    pub fn to_json(&self) -> Value {
        Obj::new()
            .put("name", self.name.as_str())
            .put("fingerprint", self.fingerprint.as_str())
            .put("file_size", self.file_size)
            .put("width", self.image.w)
            .put("height", self.image.h)
            .put("original_width", self.original_width)
            .put("original_height", self.original_height)
            .put("format", self.meta.format.id())
            .put("structure_line", self.meta.structure_line.as_str())
            .put("synthetic_sample", self.meta.synthetic_sample)
            .put("pages", self.pages.to_json())
            .put("pixels", self.pixels.to_json())
            .put("databar", self.databar.to_json())
            .put("meta", self.meta.summary.to_json())
            .put("warnings", self.warnings.clone())
            .build()
    }
}
