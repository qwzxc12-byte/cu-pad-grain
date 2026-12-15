//! 보고서 자료: pg_report의 `ReportInput::from_json`이 읽는 꼴(`schema_version` 1, pg_report `json` 모듈 설명)로
//! 모은다. 이 crate는 pg_report에 기대지 않는다. 3 결과 단계에서 분석이 끝난 뒤에만 만든다.

use std::collections::BTreeMap;

use pg_base::encode::base64_encode;
use pg_base::{Obj, Value};
use pg_compare::CompareOptions;
use pg_input::{Case, CaseStatus, DeviceCorrection, ScaleStatus};
use pg_measure::EndKind;
use pg_pipeline::{ImageAnalysis, PartResult};

use crate::clock::Timestamp;
use crate::error::{SessionError, SessionResult};
use crate::image::ImageEntry;
use crate::model::{ExclusionReason, Stage};
use crate::render::{factor_for, shrink_any};
use crate::results::{BOND_MISSING_NOTE, compare_inputs, void_counts};
use crate::session::Session;

/// 보고서 자료의 스키마 버전(pg_report와 같은 값).
pub const REPORT_SCHEMA_VERSION: u32 = 1;

/// 보고서 시각에 쓸 수 있는 지역 시각 오프셋 범위(분, UTC보다 앞선 분): UTC−12:00 ~ UTC+14:00.
pub const TZ_OFFSET_RANGE_MIN: (i32, i32) = (-720, 840);

/// 보고서에 쓰는 시각 표기.
///
/// - `tz`가 없으면(또는 범위 밖이면) `2026-11-27 01:15 UTC`.
/// - `tz`가 있으면 그 지역 시각: `2026-11-27 10:15 (UTC+09:00)`(한국은 540).
pub(crate) fn when(t: Timestamp, tz: Option<i32>) -> String {
    let tz = tz.filter(|m| (TZ_OFFSET_RANGE_MIN.0..=TZ_OFFSET_RANGE_MIN.1).contains(m));
    let shifted = match tz {
        Some(m) => Timestamp {
            unix_ms: t.unix_ms.saturating_add(i64::from(m) * 60_000),
        },
        None => t,
    };
    let s = shifted.utc_text();
    // "YYYY-MM-DDTHH:MM:SSZ" → "YYYY-MM-DD HH:MM"
    let (Some(d), Some(hm)) = (s.get(..10), s.get(11..16)) else {
        return s;
    };
    match tz {
        None => format!("{d} {hm} UTC"),
        Some(m) => {
            let sign = if m < 0 { '-' } else { '+' };
            let a = m.unsigned_abs();
            format!("{d} {hm} (UTC{sign}{:02}:{:02})", a / 60, a % 60)
        }
    }
}

fn setup_json(o: &CompareOptions) -> Value {
    Obj::new()
        .put("condition_order", o.condition_order.clone())
        .put("reference", o.reference.clone())
        .put(
            "group_references",
            Value::Arr(
                o.group_references
                    .iter()
                    .map(|(k, c)| {
                        Obj::new()
                            .put("case", k.case.code())
                            .put("position", k.position.code())
                            .put("condition", c.as_str())
                            .build()
                    })
                    .collect(),
            ),
        )
        .put(
            "bond_references",
            Value::Arr(
                o.bond_references
                    .iter()
                    .map(|(k, c)| {
                        Obj::new()
                            .put("case", k.code())
                            .put("condition", c.as_str())
                            .build()
                    })
                    .collect(),
            ),
        )
        .put("pixel_tolerance", o.pixel_tolerance)
        .build()
}

fn pts(poly: &pg_img::geom::Polygon) -> Value {
    Value::Arr(
        poly.pts
            .iter()
            .map(|p| Value::Arr(vec![p.x.into(), p.y.into()]))
            .collect(),
    )
}

fn line_pts(line: Option<pg_img::geom::LineY>, w: usize) -> Value {
    match line {
        None => Value::Null,
        Some(l) => {
            let wf = w as f64;
            Value::Arr(vec![
                Value::Arr(vec![0.0.into(), l.y_at(0.0).into()]),
                Value::Arr(vec![wf.into(), l.y_at(wf).into()]),
            ])
        }
    }
}

fn part_json(p: &PartResult, px_w: f64, px_h: f64) -> Value {
    let (mut gl, mut ga, mut ge, mut gc) = (Vec::new(), Vec::new(), Vec::new(), Vec::new());
    for g in &p.grains {
        gl.push(Value::from(g.label));
        ga.push(Value::from(g.area_nm2));
        ge.push(Value::from(g.ecd_nm));
        gc.push(Value::Bool(g.cut));
    }
    let (mut dir, mut line, mut len, mut wt) = (Vec::new(), Vec::new(), Vec::new(), Vec::new());
    let mut counters = [0u32; 2];
    for rec in &p.intercepts.lines {
        let (code, slot, px) = match rec.line.dir {
            pg_measure::Dir::Horizontal => ("h", 0usize, px_w),
            pg_measure::Dir::Vertical => ("v", 1usize, px_h),
        };
        let n = counters[slot];
        counters[slot] = n.saturating_add(1);
        for run in &rec.runs {
            let last = run.boundaries.len();
            for (i, piece) in run.pieces().iter().enumerate() {
                let mut weight = 1.0;
                if i == 0 && run.start_kind == EndKind::Cut {
                    weight -= 0.5;
                }
                if i == last && run.end_kind == EndKind::Cut {
                    weight -= 0.5;
                }
                dir.push(Value::from(code));
                line.push(Value::from(n));
                len.push(Value::from((piece.end - piece.start) as f64 * px));
                wt.push(Value::from(weight));
            }
        }
    }
    let position = match p.part {
        pg_pipeline::PadPart::Single => "single",
        pg_pipeline::PadPart::Upper => "upper",
        pg_pipeline::PadPart::Lower => "lower",
    };
    Obj::new()
        .put("position", position)
        .put("combined_nm", p.mean_intercept_nm.value)
        .put("horizontal_nm", p.mean_horizontal_nm.value)
        .put("vertical_nm", p.mean_vertical_nm.value)
        .put("h_intercepts", p.intercepts.horizontal.weighted_count)
        .put("v_intercepts", p.intercepts.vertical.weighted_count)
        .put("h_length_nm", p.intercepts.horizontal.total_length_nm)
        .put("v_length_nm", p.intercepts.vertical.total_length_nm)
        .put("mean_ecd_nm", p.mean_ecd_nm.value)
        .put("area_weighted_ecd_nm", p.area_weighted_ecd_nm.value)
        .put("grain_count", p.uncut_grain_count)
        .put(
            "grains",
            Obj::new()
                .put("label", Value::Arr(gl))
                .put("area_nm2", Value::Arr(ga))
                .put("ecd_nm", Value::Arr(ge))
                .put("cut", Value::Arr(gc))
                .build(),
        )
        .put(
            "intercepts",
            Obj::new()
                .put("direction", Value::Arr(dir))
                .put("line", Value::Arr(line))
                .put("length_nm", Value::Arr(len))
                .put("weight", Value::Arr(wt))
                .build(),
        )
        .build()
}

fn figure_json(e: &ImageEntry, a: Option<&ImageAnalysis>, max_side: usize) -> SessionResult<Value> {
    let factor = factor_for(e.gray.w, e.gray.h, max_side);
    let small = pg_img::ops::resize_box(&e.gray, factor)
        .map_err(|err| SessionError::internal(format!("그림을 줄이지 못했습니다: {err}")))?;
    let mut o = Obj::new()
        .put("width", small.w)
        .put("height", small.h)
        .put("scale", factor)
        .put("gray_b64", base64_encode(&small.data));
    if let Some(a) = a {
        let m = shrink_any(&a.boundary_mask(), factor);
        if m.data.len() == small.data.len() {
            let mut runs: Vec<Value> = Vec::new();
            let mut cur = 0u8;
            let mut n = 0u64;
            for &v in &m.data {
                let v = u8::from(v != 0);
                if v == cur {
                    n += 1;
                } else {
                    runs.push(Value::from(n));
                    cur = v;
                    n = 1;
                }
            }
            runs.push(Value::from(n));
            o.set("boundary_runs", Value::Arr(runs));
        }
    }
    Ok(o.build())
}

/// 확인 기록(부록에 적는다): 접합선 없이 결정 size만 잰 것, 처리한 항목과 확인하지 않은 항목, 손으로 고친 것.
fn review_note(e: &ImageEntry, bond_missing: bool) -> String {
    let mut out: Vec<String> = Vec::new();
    if bond_missing {
        out.push(BOND_MISSING_NOTE.to_string());
    }
    if e.void_slot().is_some() && e.current_voids().is_none() {
        out.push("void 미산출 · 접합 부위를 판독하지 못함".to_string());
    }
    for f in &e.flags {
        if e.flag_unresolved(f) {
            out.push(format!("{}: 확인 안 함", f.code.label()));
        } else {
            out.push(format!("{}: 맞음으로 확인", f.code.label()));
        }
    }
    if !e.roi_changes.is_empty() {
        out.push(format!("ROI 설정: {}", e.roi_changes.join(", ")));
    }
    for r in &e.edits {
        if !out.iter().any(|x| x == r.what) {
            out.push(r.what.to_string());
        }
    }
    out.join(" · ")
}

fn image_json(
    s: &Session,
    e: &ImageEntry,
    dup_of: Option<&str>,
    max_side: usize,
    tz: Option<i32>,
) -> SessionResult<Value> {
    let d = &e.decision;
    let sm = &e.loaded.meta.summary;
    let analysis = if e.analyzable() {
        s.current_analysis(e)
    } else {
        None
    };
    // 분석하지 않은 이미지: 세로 보정 전 장비 정보 값을 적는다(없으면 0 → '-').
    let unanalyzed = analysis.is_none();
    // 분석 2인데 접합선이 없어 결정 size만 잰 이미지는 보고서에서 분석 1(전체)로 적는다.
    let bond_missing = e.bond_missing() && !unanalyzed;
    let measured_kind = if bond_missing {
        crate::model::Analysis::Grain
    } else {
        e.analysis_kind
    };
    let pair = e.joint() && !bond_missing;
    let (px_w, px_h) = e.px().unwrap_or_else(|| {
        let base = d.scale.base_nm;
        (
            d.scale.recorded_w_nm.or(base).unwrap_or(0.0),
            d.scale.recorded_h_nm.or(base).unwrap_or(0.0),
        )
    });
    let tilt = match d.vertical.device {
        _ if d.vertical.unverified => Obj::new().put("kind", "unknown").build(),
        DeviceCorrection::UserYes => Obj::new().put("kind", "applied_by_user").build(),
        DeviceCorrection::MetaOn => Obj::new()
            .put("kind", "applied")
            .put("angle_deg", d.vertical.device_angle_deg.unwrap_or(0.0))
            .build(),
        DeviceCorrection::Undecided => Obj::new().put("kind", "unknown").build(),
        _ => Obj::new().put("kind", "not_applied").build(),
    };
    let pixel_source = if d.scale.status == ScaleStatus::Manual {
        Obj::new()
            .put("kind", "user")
            .put(
                "note",
                if e.pixel_own {
                    "픽셀 크기를 사용자가 이 이미지에 따로 넣음(장비 정보에 없음)"
                } else {
                    "픽셀 크기를 사용자가 넣음(장비 정보에 없음)"
                },
            )
            .build()
    } else {
        // 장비 정보 원문과 단위 해석(잠정)을 함께 적는다(CLAUDE.md '측정 CASE 용어').
        let note = match &d.scale.source {
            Some(src) => format!(
                "원문 {} ([{}]), 길이 단위는 미터로 읽음 — 잠정",
                src.raw_line.trim(),
                src.section
            ),
            None => d.scale.basis.clone(),
        };
        Obj::new().put("kind", "metadata").put("note", note).build()
    };
    let tilt_raw = match (&d.case.tilt_source, &d.case.tilt_raw) {
        (Some(src), _) => Some(format!(
            "원문 {} ([{}]), 각도 단위는 라디안으로 읽음 — 잠정",
            src.raw_line.trim(),
            src.section
        )),
        (None, Some(raw)) => Some(format!("원문 {raw}, 각도 단위는 라디안으로 읽음 — 잠정")),
        _ => None,
    };
    let acquired = match (&sm.date, &sm.time) {
        (Some(a), Some(b)) => Some(format!("{} {}", a.raw, b.raw)),
        (Some(a), None) => Some(a.raw.clone()),
        (None, Some(b)) => Some(b.raw.clone()),
        _ => None,
    };
    let capture = Obj::new()
        .put("acquired_at", acquired)
        .put("instrument", sm.model.as_ref().map(|m| m.raw.clone()))
        .put("beam", sm.beam.as_ref().map(|m| m.text.clone()))
        .put(
            "voltage_v",
            sm.voltage.as_ref().and_then(|m| m.value).map(|kv| kv * 1e3),
        )
        .put(
            "current_a",
            sm.current
                .as_ref()
                .and_then(|m| m.value)
                .map(|na| na * 1e-9),
        )
        .put("stage_tilt_deg", d.case.tilt_deg)
        .put("stage_tilt_raw", tilt_raw)
        .put("scan_rotation_deg", d.scan_rotation.deg)
        .build();
    let px = &e.loaded.pixels;
    let source = Obj::new()
        .put("format", e.loaded.meta.format.label())
        .put("width", e.loaded.original_width)
        .put("height", e.loaded.original_height)
        .put("bits", px.file_bits)
        .put(
            "converted_window",
            px.converted_to_8bit
                .then(|| Value::Arr(vec![px.lo_percent.into(), px.hi_percent.into()])),
        )
        .put("pages", e.loaded.pages.total_pages)
        .put("databar_px", e.loaded.databar.rows)
        .put("duplicate_of", dup_of)
        .build();
    let exclusion = if let Some(x) = &e.exclusion {
        Obj::new()
            .put(
                "kind",
                match x.reason {
                    ExclusionReason::ByUser => "user",
                    ExclusionReason::MultipleStructures => "unsupported",
                },
            )
            .put("reason_code", x.reason.code())
            .put("reason", x.reason.label())
            .put("note", "")
            .put("at", when(x.at, tz))
            .put("after_confirm", false)
            .build()
    } else if e.device_excluded() {
        Obj::new()
            .put("kind", "unsupported")
            .put("reason_code", "device_mismatch")
            .put("reason", "이온빔 영상이 아니라 제외")
            .put("note", d.case.summary.as_str())
            .put("at", when(e.uploaded_at, tz))
            .put("after_confirm", false)
            .build()
    } else {
        Value::Null
    };
    let parts: Vec<Value> = analysis
        .map(|a| {
            a.measurements
                .parts
                .iter()
                .map(|p| part_json(p, px_w, px_h))
                .collect()
        })
        .unwrap_or_default();
    let bond = analysis
        .and_then(|a| a.measurements.bond.as_ref())
        .map(|b| {
            let m = &b.metrics;
            let (voids, pores) = void_counts(e, b);
            Obj::new()
                .put("bridge_length_nm", m.bridge_length_nm)
                .put("overlap_length_nm", m.overlap_length_nm)
                .put("depth_sum_nm", m.depth_sum_nm)
                .put("depth_count", m.depth_count)
                .put("upper_ecd_sum_nm", m.upper_ecd_sum_nm)
                .put("upper_ecd_count", m.upper_ecd_count)
                .put("lower_ecd_sum_nm", m.lower_ecd_sum_nm)
                .put("lower_ecd_count", m.lower_ecd_count)
                .put("min_bridge_nm", b.min_bridge_nm)
                .put("void_count", voids)
                .put("pore_count", pores)
                .put("void_coverage", m.void_coverage)
                // IVL 재료: void를 본 결과가 없으면 null(0 %가 아니라 미산출).
                .put("void_length_nm", m.ivl.map(|_| m.void_length_nm))
                .put(
                    "void_length_with_suspected_nm",
                    m.ivl.map(|_| m.any_void_length_nm),
                )
                .put(
                    "voids",
                    Value::Arr(
                        b.voids
                            .iter()
                            .map(|v| {
                                Obj::new()
                                    .put("grade", v.grade.code())
                                    .put("x_center_nm", v.x_center_nm)
                                    .put("width_nm", v.width_nm)
                                    .put("thickness_nm", v.thickness_nm)
                                    .put("area_nm2", v.area_nm2)
                                    .put("interface", v.touches_interface())
                                    .build()
                            })
                            .collect(),
                    ),
                )
                .build()
        });
    let figure = if max_side == 0 {
        Value::Null
    } else {
        figure_json(e, analysis.map(|a| a.as_ref()), max_side)?
    };
    let folder = e.path.dirs.join("/");
    Ok(Obj::new()
        .put("id", e.id.as_str())
        .put("file_name", e.path.file.as_str())
        .put("folder", folder)
        .put(
            "condition",
            s.condition_name_of(e.condition.as_deref())
                .unwrap_or_else(|| "(조건 없음)".to_string()),
        )
        .put("case", e.case().map(|c| c.id()))
        .put(
            "case_source",
            if d.case.status == CaseStatus::Manual {
                "user"
            } else {
                "auto"
            },
        )
        .put("analysis", measured_kind.code())
        .put("tilt_correction", tilt)
        .put("tilt_source", d.vertical.device.label())
        .put("tilt_basis", d.vertical.basis.as_str())
        .put("view_angle_deg", d.vertical.view_angle_deg)
        .put("view_angle_source", match e.case() {
            Some(pg_input::Case::Case1) => "정면",
            Some(pg_input::Case::Case2) if e.overrides.fib_angle_deg.is_some() => "사진별",
            Some(pg_input::Case::Case2) => "공통",
            None => "",
        })
        .put("vertical_target", d.vertical.view_angle_deg.map(|_| d.vertical.target))
        .put("vertical_device", d.vertical.view_angle_deg.map(|_| d.vertical.device_factor))
        .put("pixel_base_nm", d.scale.base_nm)
        .put("pixel_recorded_w_nm", d.scale.recorded_w_nm)
        .put("pixel_recorded_h_nm", d.scale.recorded_h_nm)
        .put("vertical_scale", d.vertical.factor)
        .put("pixel_w_nm", px_w)
        .put("pixel_h_nm", px_h)
        .put("pixel_source", pixel_source)
        .put("capture", capture)
        .put("source", source)
        .put("analysis_width", e.gray.w)
        .put("analysis_height", e.gray.h)
        .put("pad_kind", if pair { "pair" } else { "single" })
        .put("pad_kind_by_user", false)
        .put("review_note", {
            let mut note = review_note(e, bond_missing);
            for row in s.review_notes(e) {
                note.push_str(" · ");
                note.push_str(&row);
            }
            if let Some(die) = s.die_ids.get(&e.id) {
                note.push_str(&format!(" · Die ID {die}"));
            }
            note
        })
        .put("pad_edited", e.roi_edited())
        .put("region_source", e.region_source().code())
        .put("outline_auto", pts(&e.cu_roi.outline))
        .put("outline_used", pts(e.outline()))
        .put("cut_edges", e.cut_edges.clone())
        .put(
            "bond_line",
            match e.bond_source() {
                _ if unanalyzed => None,
                other => other.map(|b| b.code()),
            },
        )
        .put(
            "bond_line_auto",
            line_pts(
                if e.joint() {
                    e.auto_bond().map(|c| c.line)
                } else {
                    None
                },
                e.gray.w,
            ),
        )
        .put("bond_line_used", line_pts(e.bond_line(), e.gray.w))
        .put("exclusion", exclusion)
        .put("parts", Value::Arr(parts))
        .put("bond", bond)
        .put("figure", figure)
        .build())
}

/// 보고서 자료(pg_report `ReportInput` JSON). `max_side`는 그림의 긴 변(0이면 그림을 넣지 않는다).
/// `tz`는 기록 시각을 쓸 지역 시각 오프셋(분, UTC보다 앞선 분). `None`이면 UTC로 쓴다([`when`]).
pub(crate) fn report_input(s: &Session, max_side: usize, tz: Option<i32>) -> SessionResult<Value> {
    if s.stage != Stage::Results {
        return Err(SessionError::wrong_stage(
            "보고서는 분석을 마친 뒤 저장할 수 있습니다. 2단계에서 [분석 시작]을 눌러 주세요.",
        ));
    }
    if !s.is_idle() {
        return Err(SessionError::not_ready(
            "분석이 아직 끝나지 않았습니다. 진행 표시가 끝난 뒤 저장해 주세요.",
        ));
    }
    let (_, _, opts) = compare_inputs(s);
    // 같은 내용 파일: 지문이 같은 이미지 가운데 id가 가장 앞선 것을 가리킨다(표시 이름으로 넘긴다).
    let mut first: BTreeMap<&str, &ImageEntry> = BTreeMap::new();
    for e in s.images.values() {
        first.entry(e.fingerprint.as_str()).or_insert(e);
    }
    let mut images = Vec::new();
    for e in s.images.values() {
        let dup = first
            .get(e.fingerprint.as_str())
            .filter(|f| f.id != e.id)
            .map(|f| f.path.display());
        images.push(image_json(s, e, dup.as_deref(), max_side, tz)?);
    }
    let cases: std::collections::BTreeSet<Case> =
        s.images.values().filter_map(|e| e.case()).collect();
    let case_settings: Vec<Value> = cases
        .into_iter()
        .map(|c| {
            let settings = s.settings(c);
            let profile = s.contrast_profile(c);
            let pair = settings.edge_method == pg_pipeline::EdgeMethod::R3DsPair;
            let label = if pair {
                format!("{} · {}", settings.edge_method.label(), crate::ContrastProfile::Standard.label())
            } else if profile != crate::ContrastProfile::Standard {
                format!("{} · {} 민감도 {}", profile.label(), settings.edge_method.label(), settings.edge_sensitivity)
            } else {
                format!("{} 민감도 {}", settings.edge_method.label(), settings.edge_sensitivity)
            };
            let mut label = label;
            if let Some(model) = s.checkpoints.get(&c) {
                label.push_str(&format!(" · {} (SHA-256 {})", model.name, model.sha256));
            }
            if !pair && s.weak_profile.contains(&c) { label.push_str(" · 약경계 실험 설정"); }
            Obj::new()
                .put("case", c.id())
                .put("settings", settings.to_json())
                .put("version_label", label)
                .put("accepted", Value::Null)
                .build()
        })
        .collect();
    let now = when(s.now(), tz);
    Ok(Obj::new()
        .put("schema_version", REPORT_SCHEMA_VERSION)
        .put(
            "header",
            Obj::new()
                .put("title", s.report_title())
                .put("author", "")
                .put("memo", [
                    format!("결과 기록 {}", s.result_version),
                    s.change_summary(),
                    s.review_summary().0,
                ].into_iter().filter(|text| !text.is_empty()).collect::<Vec<_>>().join("\n"))
                .put("created_at", now.as_str())
                .put("program_version", s.program_version.as_str())
                .build(),
        )
        .put("result_version", s.result_version)
        .put("confirmed_at", now.as_str())
        .put("compare", setup_json(&opts))
        .put("case_settings", Value::Arr(case_settings))
        .put("images", Value::Arr(images))
        .build())
}
