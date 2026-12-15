//! 결과: pg_compare에 넣을 이미지별 결과와, 화면의 결과 표(조건별·이미지별).
//!
//! 기준은 ROI에서 고른 조건이다. 미지정 시 묶음마다 이름순 첫 조건을 쓴다.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

use pg_base::{Obj, Value};
use pg_compare::format::{Unit, astm_grain_number, astm_text, conf_label, shown, signed, texts};
use pg_compare::{
    BondDiff, BondLineSource, CompareOptions, CompareReport, DieMarks, DieResult, Diff, GroupKey,
    Intercepts, Interval, PairResult, Position, ReferenceState, Sentence, Stat, compare,
    diff_display,
};
use pg_input::{Case, CaseStatus, ScaleStatus};
use pg_measure::{VoidBlob, summarize_voids};
use pg_pipeline::{ImageAnalysis, PadPart};

use crate::error::{SessionError, SessionResult};
use crate::image::ImageEntry;
use crate::model::{Analysis, Stage, compare_case, specimen_label};
use crate::session::Session;

/// 값 하나: 있으면 `{"value","text","unit"}`, 없으면 null.
pub(crate) fn metric(unit: Unit, v: Option<f64>) -> Value {
    v.filter(|x| x.is_finite())
        .map_or(Value::Null, |x| shown(unit, x).to_json())
}

pub(crate) fn position_of(p: PadPart) -> Position {
    match p {
        PadPart::Single => Position::Single,
        PadPart::Upper => Position::Upper,
        PadPart::Lower => Position::Lower,
    }
}

/// 부위 이름(화면·보고서).
pub(crate) fn part_label(p: Position) -> &'static str {
    match p {
        Position::Single => "전체",
        Position::Upper => "위 pad",
        Position::Lower => "아래 pad",
    }
}

/// 이미지가 내는 부위: 접합선 위아래를 나눠 재면 위·아래 pad, 아니면(분석 1, 접합선 없는 분석 2) 전체.
pub(crate) fn positions_of(e: &ImageEntry) -> &'static [Position] {
    if e.measures_joint() {
        &[Position::Upper, Position::Lower]
    } else {
        &[Position::Single]
    }
}

/// 분석 2인데 접합선이 없어 결정 size만 잰 이미지에 붙이는 짧은 글(화면·보고서).
pub(crate) const BOND_MISSING_NOTE: &str = "접합선 없음 — 결정 size만";

/// CASE 2인데 장비가 높이를 보정했는지 알 수 없는 이미지에 붙이는 글(보정되지 않은 것으로 계산한다).
const UNVERIFIED_NOTE: &str = "장비 보정 여부 미확인";

/// 비교 묶음마다 들어 있는 조건 이름(조건 순서). 잰 결과가 있는 이미지만 센다(잰 결과가 없는 조건을 기준으로 삼으면
/// 화면에는 차이가 없고 보고서는 다음 조건을 기준으로 삼아 서로 어긋난다).
pub(crate) fn group_conditions(s: &Session, dies: &[DieResult]) -> BTreeMap<GroupKey, Vec<String>> {
    let mut sets: BTreeMap<GroupKey, BTreeSet<String>> = BTreeMap::new();
    for d in dies {
        sets.entry(GroupKey {
            case: d.case,
            position: d.position,
        })
        .or_default()
        .insert(d.condition.clone());
    }
    let order: Vec<String> = s.conditions.iter().map(|c| c.name.clone()).collect();
    sets.into_iter()
        .map(|(k, set)| {
            let list = order.iter().filter(|n| set.contains(*n)).cloned().collect();
            (k, list)
        })
        .collect()
}

/// 분석에 들어가는 이미지와 그 결과(지금 입력과 맞는 것만).
pub(crate) fn analyzed(s: &Session) -> Vec<(&ImageEntry, &Arc<ImageAnalysis>)> {
    s.sorted_images()
        .into_iter()
        .filter(|e| e.analyzable())
        .filter_map(|e| s.current_analysis(e).map(|a| (e, a)))
        .collect()
}

/// pg_compare 입력.
pub(crate) fn compare_inputs(s: &Session) -> (Vec<DieResult>, Vec<PairResult>, CompareOptions) {
    let mut dies = Vec::new();
    let mut pairs = Vec::new();
    for (e, a) in analyzed(s) {
        let (Some(case), Some(cond), Some((px_w, _))) = (
            e.case(),
            s.condition_name_of(e.condition.as_deref()),
            e.px(),
        ) else {
            continue;
        };
        let ccase = compare_case(case);
        let marks = DieMarks {
            pad_edited: e.roi_edited(),
            bond_line_manual: e.bond_edited(),
            case_by_user: e.decision.case.status == CaseStatus::Manual,
            pixel_by_user: e.decision.scale.status == ScaleStatus::Manual,
        };
        for p in &a.measurements.parts {
            let mut d =
                DieResult::new(e.id.clone(), cond.clone(), ccase, position_of(p.part), px_w);
            d.intercepts = Intercepts {
                combined_nm: p.mean_intercept_nm.value,
                horizontal_nm: p.mean_horizontal_nm.value,
                vertical_nm: p.mean_vertical_nm.value,
            };
            d.mean_ecd_nm = p.mean_ecd_nm.value;
            d.area_weighted_ecd_nm = p.area_weighted_ecd_nm.value;
            d.grain_count = p.uncut_grain_count as u64;
            d.intercept_count =
                p.intercepts.horizontal.weighted_count + p.intercepts.vertical.weighted_count;
            d.marks = marks;
            dies.push(d);
        }
        if let Some(b) = &a.measurements.bond {
            let m = &b.metrics;
            let mut pr = PairResult::new(e.id.clone(), cond.clone(), ccase);
            pr.bridge_length_nm = m.bridge_length_nm;
            pr.overlap_length_nm = m.overlap_length_nm;
            pr.depth_sum_nm = m.depth_sum_nm;
            pr.depth_count = m.depth_count as u64;
            pr.upper_ecd_sum_nm = m.upper_ecd_sum_nm;
            pr.upper_ecd_count = m.upper_ecd_count as u64;
            pr.lower_ecd_sum_nm = m.lower_ecd_sum_nm;
            pr.lower_ecd_count = m.lower_ecd_count as u64;
            pr.bond_line = e.bond_source().unwrap_or_default();
            pairs.push(pr);
        }
    }
    // 화면과 보고서, 수동 대조가 같은 기준과 같은 부호를 쓰도록 한 곳에서 정한다.
    let groups = group_conditions(s, &dies);
    let group_references: Vec<(GroupKey, String)> = groups
        .iter()
        .filter_map(|(k, conds)| s.reference_for(k.case, k.position, conds).map(|c| (*k, c)))
        .collect();
    let bond_references: Vec<(pg_compare::Case, String)> = groups
        .iter()
        .filter(|(k, _)| k.position == Position::Upper)
        .filter_map(|(k, conds)| s.reference_for(k.case, k.position, conds).map(|c| (k.case, c)))
        .collect();
    let opts = CompareOptions {
        condition_order: s.conditions.iter().map(|c| c.name.clone()).collect(),
        reference: None,
        group_references,
        bond_references,
        pixel_tolerance: s.rules.pixel_size_ratio,
        ..CompareOptions::default()
    };
    (dies, pairs, opts)
}

/// 비교를 계산한다.
pub(crate) fn compare_report(s: &Session) -> SessionResult<CompareReport> {
    let (dies, pairs, opts) = compare_inputs(s);
    compare(&dies, &pairs, &opts)
        .map_err(|e| SessionError::internal(format!("조건 비교를 계산하지 못했습니다: {e}")))
}

/// 차이 하나(화면): 부호를 붙인 글자, 구간 글자, 0 포함 여부. 값이 없으면 null. 글자는 보고서 표와 같은 자릿수다.
fn diff_value(diff: Option<f64>, ci: Option<&Interval>, zero: Option<bool>, unit: Unit) -> Value {
    let Some((text, range)) = diff_display(diff, ci, unit) else {
        return Value::Null;
    };
    Obj::new()
        .put("value", diff)
        .put("text", signed(&text))
        .put("unit", unit.symbol())
        .put("ci", range.map(|(lo, hi)| format!("{lo}~{hi}")))
        .put("contains_zero", zero)
        .build()
}

/// 차이를 내지 못했거나 조심해서 볼 이유(비교 문장 가운데 그런 것만).
fn diff_notes(list: &[Sentence], codes: &[&str]) -> Vec<String> {
    list.iter()
        .filter(|x| codes.contains(&x.code))
        .map(|x| x.text.clone())
        .collect()
}

/// 비교가 없는 줄의 사유. 기준 조건 줄이면 null.
fn no_comparison_reason(state: ReferenceState) -> &'static str {
    match state {
        ReferenceState::SingleCondition => "견줄 다른 조건이 없음",
        _ => "기준 조건에 값이 없어 차이를 내지 못함",
    }
}

fn mean_diff(d: &Diff) -> Value {
    diff_value(d.diff, d.ci.as_ref(), d.contains_zero, Unit::Nm)
}

fn bond_diff(d: &BondDiff, unit: Unit) -> Value {
    diff_value(d.diff, d.ci.as_ref(), d.contains_zero, unit)
}

/// 접합면 지표의 신뢰구간 글자(보고서 표와 같은 자릿수). 없으면 null.
fn bond_ci(st: &pg_compare::BondStat, unit: Unit) -> Value {
    match (st.estimate, &st.ci) {
        (Some(v), Some(c)) => {
            let t = texts(unit, &[v, c.lower, c.upper, c.half_width]);
            match t.as_slice() {
                [_, lo, hi, _] => Value::from(format!("{lo}~{hi}")),
                _ => Value::Null,
            }
        }
        _ => Value::Null,
    }
}

/// 접합선 검토: 확인하지 않은 이미지 수와 이름, 계산에 들어간 이미지 수.
fn line_review(s: &Session, bc: &pg_compare::BondCondition) -> Value {
    let images: Vec<Value> = bc
        .unreviewed_ids()
        .into_iter()
        .map(|id| {
            Obj::new()
                .put("ref", id)
                .put("file_name", s.images.get(id).map(|e| e.path.file.as_str()))
                .build()
        })
        .collect();
    Obj::new()
        .put("pending", images.len())
        .put("total", bc.line_counts.total())
        .put("images", Value::Arr(images))
        .build()
}

/// HTML·Excel처럼 평균과 신뢰구간의 표시 자릿수를 함께 정한다. 원값은 반올림하지 않는다.
fn length_summary(st: &Stat) -> (Value, Value) {
    let Some((text, range)) = st.texts(Unit::Nm) else {
        return (Value::Null, Value::Null);
    };
    let mean = Obj::new().put("value", st.mean).put("text", text).put("unit", "nm").build();
    let interval = range.map_or(Value::Null, |(lo, hi)| Value::from(format!("{lo}~{hi}")));
    (mean, interval)
}

#[test]
fn condition_length_rounds_with_its_interval_and_keeps_the_raw_number() {
    let stat = Stat {
        status: pg_compare::StatStatus::Ok,
        n: 3,
        mean: Some(99.67),
        sd: Some(0.805),
        ci: Some(Interval { lower: 97.67, upper: 101.67, half_width: 2.0 }),
        rel_precision: Some(2.0 / 99.67),
        needs_more_dies: false,
    };
    let (mean, range) = length_summary(&stat);
    assert_eq!(mean.get("value").and_then(Value::as_f64), Some(99.67));
    assert_eq!(mean.get("text").and_then(Value::as_str), Some("100"));
    assert_eq!(range.as_str(), Some("98~102"));
    assert_eq!(stat.to_json(Unit::Nm).get("mean"), Some(&mean));
}

fn astm_json(nm: Option<f64>) -> Value {
    match nm.and_then(astm_grain_number) {
        Some(g) => Obj::new()
            .put("value", g)
            .put("text", astm_text(Some(g)))
            .build(),
        None => Value::Null,
    }
}

/// 이미지의 (계면 void 수, 주변 pore 수)(분석 2, void를 찾았을 때). 둘 다 확정 void만 센다.
/// 계면 void는 접합선과의 틈이 자기 두께 이하인 덩어리(IVL에 드는 것), 주변 pore는 띠 안의 나머지다.
pub(crate) fn void_counts(
    e: &ImageEntry,
    b: &pg_pipeline::BondResult,
) -> (Option<usize>, Option<usize>) {
    if e.current_voids().is_none() {
        return (None, None);
    }
    let s = summarize_voids(&b.voids);
    (Some(s.count), Some(s.pore_count))
}

/// 넓이 값(nm²): `{"value","text","unit":"nm2"}`. 글자는 유효 숫자 3자리(정수 부분은 자르지 않음).
pub(crate) fn area_metric(v: Option<f64>) -> Value {
    v.filter(|x| x.is_finite()).map_or(Value::Null, |x| {
        Obj::new()
            .put("value", x)
            .put("text", shown(Unit::Ratio, x).text)
            .put("unit", "nm2")
            .build()
    })
}

/// void 하나(화면 표): 위치·폭·두께(nm), 넓이(nm²), 등급.
fn void_json(v: &VoidBlob) -> Value {
    Obj::new()
        .put("x_center_nm", metric(Unit::Nm, Some(v.x_center_nm)))
        .put("width_nm", metric(Unit::Nm, Some(v.width_nm)))
        .put("thickness_nm", metric(Unit::Nm, Some(v.thickness_nm)))
        .put("area_nm2", area_metric(Some(v.area_nm2)))
        .put("grade", v.grade.code())
        .put("interface", v.touches_interface())
        .build()
}

/// 여러 이미지의 IVL·void 크기를 모은 값(조건 줄).
#[derive(Default)]
struct VoidTotals {
    /// 확정 void가 놓인 접합선 길이 합(nm).
    void_nm: f64,
    /// 확정·의심 void가 놓인 접합선 길이 합(nm).
    any_nm: f64,
    /// IVL을 낸 이미지의 겹침 길이 합(nm).
    overlap_nm: f64,
    /// void를 보지 못한 열이나 IVL이 없는 이미지가 있는지.
    provisional: bool,
    /// 확정 계면 void 넓이 합(nm²).
    area_nm2: f64,
    /// 확정 계면 void 폭 합(nm)과 개수, 최댓값.
    width_sum_nm: f64,
    count: usize,
    max_width_nm: Option<f64>,
    /// 확정 주변 pore 수(접합선에서 떨어진 확정 void).
    pore_count: usize,
    /// void를 찾은 이미지가 하나라도 있는지.
    any_detected: bool,
}

impl VoidTotals {
    fn add(&mut self, e: &ImageEntry, b: &pg_pipeline::BondResult) {
        let m = &b.metrics;
        match m.ivl {
            Some(_) => {
                self.void_nm += m.void_length_nm;
                self.any_nm += m.any_void_length_nm;
                self.overlap_nm += m.overlap_length_nm;
                self.provisional |= m.ivl_provisional();
            }
            None => self.provisional = true,
        }
        if e.current_voids().is_some() {
            self.any_detected = true;
            let s = summarize_voids(&b.voids);
            self.area_nm2 += s.area_nm2;
            self.width_sum_nm += s.width_sum_nm;
            self.count += s.count;
            self.pore_count += s.pore_count;
            if let Some(w) = s.max_width_nm {
                self.max_width_nm = Some(self.max_width_nm.map_or(w, |m| m.max(w)));
            }
        }
    }

    fn ratio(&self, num: f64) -> Option<f64> {
        (self.overlap_nm > 0.0).then(|| num / self.overlap_nm)
    }

    /// 조건 줄의 `bond`에 IVL·void 크기 칸을 더한다.
    fn put(&self, o: Obj) -> Obj {
        let mean = (self.count > 0).then(|| self.width_sum_nm / self.count as f64);
        o.put("ivl", metric(Unit::Percent, self.ratio(self.void_nm)))
            .put(
                "ivl_with_suspected",
                metric(Unit::Percent, self.ratio(self.any_nm)),
            )
            .put("ivl_provisional", self.provisional)
            .put(
                "void_area_nm2",
                area_metric(self.any_detected.then_some(self.area_nm2)),
            )
            .put("void_mean_width_nm", metric(Unit::Nm, mean))
            .put("void_max_width_nm", metric(Unit::Nm, self.max_width_nm))
    }
}

fn image_result_json(s: &Session, e: &ImageEntry) -> Value {
    let a = if e.analyzable() {
        s.current_analysis(e)
    } else {
        None
    };
    let parts: Vec<Value> = a
        .map(|a| {
            a.measurements
                .parts
                .iter()
                .map(|p| {
                    let pos = position_of(p.part);
                    Obj::new()
                        .put("position", pos.code())
                        .put("label", part_label(pos))
                        .put("intercept", metric(Unit::Nm, p.mean_intercept_nm.value))
                        .put("astm", astm_json(p.mean_intercept_nm.value))
                        .put("ecd", metric(Unit::Nm, p.mean_ecd_nm.value))
                        .put("area_weighted_ecd", metric(Unit::Nm, p.area_weighted_ecd_nm.value))
                        .put("uncut_area_nm2", p.uncut_area_nm2)
                        .put("grain_count", p.uncut_grain_count)
                        .build()
                })
                .collect()
        })
        .unwrap_or_default();
    let bond = a.and_then(|a| a.measurements.bond.as_ref()).map(|b| {
        let mut t = VoidTotals::default();
        t.add(e, b);
        let (voids, pores) = void_counts(e, b);
        let o = Obj::new()
            .put("bif", metric(Unit::Percent, b.bif.value))
            .put("gpd", metric(Unit::Ratio, b.gpd.value))
            .put("void_count", voids)
            .put("pore_count", pores)
            .put("provisional", !b.provisional_reasons.is_empty());
        t.put(o)
            .put("voids", Value::Arr(b.voids.iter().map(void_json).collect()))
            .build()
    });
    // 접합선: 검출 출처, 지금 후보에 대한 확인, 그 선이 지표에 들어갔는지(보고서와 같은 이름).
    let line = e.bond_source().filter(|_| a.is_some()).map(|b| {
        Obj::new()
            .put("source", b.code())
            .put("label", b.label())
            .put("detection", b.detection_label())
            .put("review", b.review_label())
            .put("pending", b == BondLineSource::Candidate)
            .put("contributes", bond.is_some())
            .build()
    });
    let state = s.analysis_state_json(e);
    let process = a.and_then(|a| {
        e.cache.as_ref()?.previews_for(a)?;
        let stats = &a.segment_stats;
        let case = e.case()?;
        Some(Obj::new()
            .put("contrast_label", s.contrast_profile(case).label())
            .put("method_label", s.settings(case).edge_method.label())
            .put("seeds", stats.seeds)
            .put("unseeded_regions", stats.orphan_pieces)
            .put("before_merge", stats.seeds + stats.enclosed_pieces + stats.orphan_pieces)
            .put("final_regions", a.n_regions)
            .build())
    });
    let unchecked: Vec<&str> = e
        .flags
        .iter()
        .filter(|f| e.included() && e.flag_unresolved(f))
        .map(|f| f.code.label())
        .collect();
    Obj::new()
        .put("ref", e.id.as_str())
        .put("file_name", e.path.file.as_str())
        .put("review_count", s.review_notes(e).len())
        .put("die_id", s.die_ids.get(&e.id).map(String::as_str))
        .put("path", e.path.display())
        .put(
            "condition_name",
            s.condition_name_of(e.condition.as_deref()),
        )
        .put("case", e.case().map(|c| c.id()))
        .put("case_label", e.case().map(specimen_label))
        .put("correction", e.correction_json())
        .put("case_by_user", e.decision.case.status == CaseStatus::Manual)
        .put("analysis", e.analysis_kind.code())
        .put("included", e.included())
        .put("excluded", s.excluded_json(e))
        .put("state", state)
        .put("unchecked", unchecked)
        .put("process", process)
        .put("parts", Value::Arr(parts))
        .put("bond", bond)
        .put("cut_edges", e.cut_edges.len())
        .put(
            "scale_note",
            (e.analyzable() && e.decision.vertical.unverified).then_some(UNVERIFIED_NOTE),
        )
        .put("line", line)
        .put(
            "bond_source",
            e.bond_source().filter(|_| a.is_some()).map(|b| b.code()),
        )
        .put(
            "bond_note",
            (e.analyzable() && e.bond_missing()).then_some(BOND_MISSING_NOTE),
        )
        .build()
}

/// 조건 줄: (조건, CASE, 분석)마다 하나. 한 조건에 CASE 1과 CASE 2가 섞여 있으면 줄이 나뉘고, 장수·값·접합면 지표는
/// 그 줄의 이미지만 센다. CASE를 정하지 못한 이미지(늘 빠진 이미지다)는 조건의 마지막에 CASE 없는 줄로 따로 센다.
fn condition_rows(s: &Session, report: &CompareReport) -> Value {
    let cases = [Some(Case::Case1), Some(Case::Case2), None];
    let mut out = Vec::new();
    for c in &s.conditions {
        for case in cases {
            for kind in [Analysis::Joint, Analysis::Grain] {
                // CASE가 없으면 분석 종류도 정해지지 않았다(한 줄로 모은다).
                let imgs: Vec<&ImageEntry> = s
                    .images
                    .values()
                    .filter(|e| e.condition.as_deref() == Some(c.id.as_str()))
                    .filter(|e| e.case() == case)
                    .filter(|e| match case {
                        Some(_) => e.analysis_kind == kind,
                        None => kind == Analysis::Grain,
                    })
                    .collect();
                if !imgs.is_empty() {
                    out.push(condition_row(s, report, &c.name, case, kind, &imgs));
                }
            }
        }
    }
    Value::Arr(out)
}

/// 조건 줄 하나. `imgs`는 그 조건에서 CASE와 분석 종류가 같은 이미지 전부(뺀 이미지 포함)다.
fn condition_row(
    s: &Session,
    report: &CompareReport,
    name: &str,
    case: Option<Case>,
    kind: Analysis,
    imgs: &[&ImageEntry],
) -> Value {
    let used: Vec<&ImageEntry> = imgs.iter().copied().filter(|e| e.analyzable()).collect();
    let measured = used
        .iter()
        .filter(|e| s.current_analysis(e).is_some())
        .count();
    // 분석 2 조건에 접합선 없는 이미지가 있으면 '전체'(결정 size만) 줄도 낸다.
    let positions: Vec<Position> = [Position::Upper, Position::Lower, Position::Single]
        .into_iter()
        .filter(|p| used.iter().any(|e| positions_of(e).contains(p)))
        .collect();
    let ccase = case.map(compare_case);
    let parts: Vec<Value> = positions
        .iter()
        .filter_map(|pos| {
            let g = report
                .groups
                .iter()
                .find(|g| Some(g.key.case) == ccase && g.key.position == *pos)?;
            let cs = g.conditions.iter().find(|x| x.condition == name)?;
            // 이 부위가 나와야 하는 이미지 가운데 값이 없는 장수(분석 실패, 절편 없음).
            let expected = used
                .iter()
                .filter(|e| positions_of(e).contains(pos))
                .count();
            let cmp = g.comparisons.iter().find(|x| x.condition == name);
            let comparison = cmp.map(|x| {
                Obj::new()
                    .put("reference", x.reference.as_str())
                    .put("condition", x.condition.as_str())
                    .put("conf", conf_label(report.options.conf))
                    .put("n_ref", x.combined.n_ref)
                    .put("n", x.combined.n_cond)
                    .put("intercept", mean_diff(&x.combined))
                    .put("ecd", mean_diff(&x.ecd))
                    .put("ecd_n_ref", x.ecd.n_ref)
                    .put("ecd_n", x.ecd.n_cond)
                    .put("area_weighted_ecd", mean_diff(&x.area_weighted_ecd))
                    .put("area_weighted_ecd_n", x.area_weighted_ecd.n_cond)
                    .put("area_weighted_ecd_n_ref", x.area_weighted_ecd.n_ref)
                    .put(
                        "notes",
                        diff_notes(
                            &x.sentences,
                            &[
                                "diff_no_reference_data",
                                "diff_no_condition_data",
                                "diff_no_ci_single",
                                "diff_low_precision",
                            ],
                        ),
                    )
                    .build()
            });
            let (intercept, intercept_ci) = length_summary(&cs.combined);
            let (ecd, ecd_ci) = length_summary(&cs.ecd);
            let (weighted, weighted_ci) = length_summary(&cs.area_weighted_ecd);
            Some(
                Obj::new()
                    .put("position", pos.code())
                    .put("label", part_label(*pos))
                    .put("is_reference", cs.is_reference)
                    .put("comparison", comparison)
                    .put(
                        "no_comparison",
                        (cmp.is_none() && !cs.is_reference)
                            .then(|| no_comparison_reason(g.reference.state)),
                    )
                    .put("n", cs.combined.n)
                    .put("n_missing", expected.saturating_sub(cs.combined.n))
                    .put("intercept", intercept)
                    .put("intercept_ci", intercept_ci)
                    .put("astm", astm_json(cs.combined.mean))
                    .put("ecd", ecd)
                    .put("ecd_ci", ecd_ci)
                    .put("ecd_n", cs.ecd.n)
                    .put("area_weighted_ecd", weighted)
                    .put("area_weighted_ecd_ci", weighted_ci)
                    .put("area_weighted_ecd_n", cs.area_weighted_ecd.n)
                    .build(),
            )
        })
        .collect();
    let bond = if kind == Analysis::Joint {
        report
            .bond
            .iter()
            .find(|b| Some(b.case) == ccase)
            .and_then(|b| {
                let bc = b.conditions.iter().find(|x| x.condition == name)?;
                Some((b, bc))
            })
            .map(|(br, bc)| {
                // IVL은 BIF처럼 합의 비: 확정 void가 놓인 길이 합 / 겹침 길이 합(IVL을 낸 이미지만).
                let mut t = VoidTotals::default();
                for e in &used {
                    if let Some(b) = s
                        .current_analysis(e)
                        .and_then(|a| a.measurements.bond.as_ref())
                    {
                        t.add(e, b);
                    }
                }
                let lc = &bc.line_counts;
                let cmp = br.comparisons.iter().find(|x| x.condition == name);
                let comparison = cmp.map(|x| {
                    let rc = br.conditions.iter().find(|c| c.condition == x.reference);
                    Obj::new()
                        .put("reference", x.reference.as_str())
                        .put("condition", x.condition.as_str())
                        .put("conf", conf_label(report.options.conf))
                        .put("n_ref", rc.map(|c| c.bif.n_dies))
                        .put("n", bc.bif.n_dies)
                        .put("gpd_n_ref", rc.map(|c| c.gpd.n_dies))
                        .put("gpd_n", bc.gpd.n_dies)
                        .put("bif", bond_diff(&x.bif, Unit::PercentPoint))
                        .put("gpd", bond_diff(&x.gpd, Unit::Ratio))
                        .put("review", line_review(s, bc))
                        .put("review_ref", rc.map(|c| line_review(s, c)))
                        .put(
                            "notes",
                            diff_notes(
                                &x.sentences,
                                &[
                                    "bif_diff_no_ci",
                                    "bif_diff_unavailable",
                                    "gpd_diff_no_ci",
                                    "gpd_diff_unavailable",
                                ],
                            ),
                        )
                        .build()
                });
                let o = Obj::new()
                    .put("bif", metric(Unit::Percent, bc.bif.estimate))
                    .put("bif_ci", bond_ci(&bc.bif, Unit::Percent))
                    .put("gpd", metric(Unit::Ratio, bc.gpd.estimate))
                    .put("gpd_ci", bond_ci(&bc.gpd, Unit::Ratio))
                    .put("accuracy_note", pg_compare::NOT_VERIFIED)
                    .put("is_reference", bc.is_reference)
                    .put("comparison", comparison)
                    .put(
                        "no_comparison",
                        (cmp.is_none() && !bc.is_reference)
                            .then(|| no_comparison_reason(br.reference.state)),
                    )
                    .put("review", line_review(s, bc))
                    .put("n_dies", bc.bif.n_dies)
                    .put(
                        "line_counts",
                        Obj::new()
                            .put("auto", lc.auto)
                            .put("candidate", lc.candidate)
                            .put("confirmed", lc.confirmed)
                            .put("manual", lc.manual)
                            .build(),
                    )
                    .put("void_count", t.any_detected.then_some(t.count))
                    .put("pore_count", t.any_detected.then_some(t.pore_count));
                t.put(o).build()
            })
    } else {
        None
    };
    let by_user = imgs
        .iter()
        .filter(|e| e.decision.case.status == CaseStatus::Manual)
        .count();
    let unverified = used
        .iter()
        .filter(|e| e.decision.vertical.unverified)
        .count();
    let refs: Vec<&str> = imgs.iter().map(|e| e.id.as_str()).collect();
    Obj::new()
        .put("name", name)
        .put("case", case.map(|c| c.id()))
        .put("case_label", case.map_or("CASE 미정", specimen_label))
        .put("case_by_user", by_user)
        .put("analysis", case.map(|_| kind.code()))
        .put("analysis_label", case.map(|_| kind.label()))
        .put("n_images", used.len())
        .put("n_measured", measured)
        .put("n_excluded", imgs.len() - used.len())
        .put("n_unverified", unverified)
        .put("images", refs)
        .put("parts", Value::Arr(parts))
        .put("bond", bond)
        .build()
}

/// 결과 보기(3 결과 단계에서만). 분석이 끝나지 않았으면 `ready: false`와 진행만 준다.
pub(crate) fn results_view(s: &Session) -> SessionResult<Value> {
    if s.stage != Stage::Results {
        return Err(SessionError::wrong_stage(
            "결과는 '3 결과' 단계에서 볼 수 있습니다. 2단계에서 [분석 시작]을 눌러 주세요.",
        ));
    }
    let ready = s.is_idle();
    let mut o = Obj::new()
        .put("ready", ready)
        .put("result_version", s.result_version)
        .put("changes", s.change_summary())
        .put("edge_sensitivity", s.sensitivity_json())
        .put("title", s.report_title());
    if !ready {
        let (done, total, _) = s.progress_parts();
        o.set("done", done);
        o.set("total", total);
        return Ok(o.build());
    }
    let report = compare_report(s)?;
    let images: Vec<Value> = s
        .sorted_images()
        .iter()
        .map(|e| image_result_json(s, e))
        .collect();
    o.set("conditions", condition_rows(s, &report));
    o.set("images", Value::Arr(images));
    Ok(o.build())
}
