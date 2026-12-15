//! grain size 비교 묶음: (CASE, pad 위치)별로 조건 요약과 기준 대비 차이를 낸다.
//!
//! docs/SPEC.md "결정": 조건 비교는 같은 CASE끼리, 단독 pad는 단독 pad끼리, 위 pad는 위 pad끼리 한다.
//! 이미지 한 장을 독립된 die 하나로 보고 die마다 같은 무게를 준다.

use std::collections::BTreeMap;

use pg_base::{Obj, Value};

use crate::error::CompareError;
use crate::format::{Unit, shown};
use crate::model::{CompareOptions, DieMarks, DieResult, GroupKey, Intercepts};
use crate::reference::ReferenceInfo;
use crate::sentence::{self, Sentence, sentences_json};
use crate::stat::{Diff, Stat};

/// 이미지 한 장의 행(이미지별 표).
#[derive(Debug, Clone, PartialEq)]
pub struct ImageRow {
    /// 이미지 id.
    pub image_id: String,
    /// 계산에 들어갔는지(제외되지 않았는지).
    pub included: bool,
    /// 제외 사유.
    pub exclusion: Option<String>,
    /// 평균 절편 길이(nm).
    pub intercepts: Intercepts,
    /// 세로 대 가로 비(세로 / 가로). 둘 중 하나라도 없으면 `None`.
    pub aspect: Option<f64>,
    /// 평균 ECD(nm).
    pub mean_ecd_nm: Option<f64>,
    /// 사진 하나에서 계산한 면적 가중 ECD(nm).
    pub area_weighted_ecd_nm: Option<f64>,
    /// grain 수.
    pub grain_count: u64,
    /// 절편 수.
    pub intercept_count: f64,
    /// 픽셀 크기(nm/px).
    pub pixel_size_nm: f64,
    /// 묶음 중앙값 대비 상대 차이 `픽셀 크기 / 중앙값 - 1`. 중앙값이 없으면 `None`.
    pub pixel_vs_group: Option<f64>,
    /// 묶음 중앙값과 허용 비율 이상 다른지(계산에 들어간 이미지만 표시한다).
    pub pixel_flag_group: bool,
    /// 합격 설정 픽셀 크기 대비 상대 차이. 합격 설정이 없으면 `None`.
    pub pixel_vs_accepted: Option<f64>,
    /// 합격 설정 픽셀 크기와 허용 비율 이상 다른지(계산에 들어간 이미지만 표시한다).
    pub pixel_flag_accepted: bool,
    /// 수동 수정 등의 표시.
    pub marks: DieMarks,
}

/// 묶음 안 한 조건의 요약.
#[derive(Debug, Clone, PartialEq)]
pub struct ConditionSummary {
    /// 조건 이름.
    pub condition: String,
    /// 이 묶음의 기준 조건인지.
    pub is_reference: bool,
    /// 이미지 수(제외 포함).
    pub n_images: usize,
    /// 제외한 이미지 수.
    pub n_excluded: usize,
    /// 계산에 들어갔지만 합친 평균 절편 길이를 내지 못한(미산출) 이미지 수.
    pub n_missing: usize,
    /// 계산에 들어간 이미지 가운데 수동 수정('pad 영역 수동 수정', '접합선 수동 지정') 이미지 수.
    pub n_manual_edit: usize,
    /// 묶음 픽셀 크기 중앙값과 허용 비율 이상 다른 이미지 수.
    pub n_pixel_vs_group: usize,
    /// 합격 설정 픽셀 크기와 허용 비율 이상 다른 이미지 수.
    pub n_pixel_vs_accepted: usize,
    /// 합친 평균 절편 길이(주 결과).
    pub combined: Stat,
    /// 가로 평균 절편 길이.
    pub horizontal: Stat,
    /// 세로 평균 절편 길이.
    pub vertical: Stat,
    /// 세로 대 가로 비(die별 비의 평균).
    pub aspect: Stat,
    /// 평균 ECD(die 평균의 평균).
    pub ecd: Stat,
    /// 각 Die의 면적 가중 ECD를 같은 비중으로 평균한다.
    pub area_weighted_ecd: Stat,
    /// 계산에 들어간 이미지의 grain 수 합.
    pub grain_count: u64,
    /// 계산에 들어간 이미지의 절편 수 합.
    pub intercept_count: f64,
    /// 이미지별 행(이미지 id 순).
    pub images: Vec<ImageRow>,
    /// 설명 문장.
    pub sentences: Vec<Sentence>,
}

/// 기준 조건 대비 차이.
#[derive(Debug, Clone, PartialEq)]
pub struct Comparison {
    /// 비교 조건.
    pub condition: String,
    /// 기준 조건.
    pub reference: String,
    /// 합친 평균 절편 길이의 차이(nm).
    pub combined: Diff,
    /// 가로 평균 절편 길이의 차이(nm).
    pub horizontal: Diff,
    /// 세로 평균 절편 길이의 차이(nm).
    pub vertical: Diff,
    /// 평균 ECD의 차이(nm).
    pub ecd: Diff,
    /// 면적 가중 ECD의 조건 간 차이(nm).
    pub area_weighted_ecd: Diff,
    /// 설명 문장(합친 평균 절편 길이 기준).
    pub sentences: Vec<Sentence>,
}

/// 비교 묶음 하나(CASE와 pad 위치가 같은 결과).
#[derive(Debug, Clone, PartialEq)]
pub struct GroupReport {
    /// 묶음 열쇠.
    pub key: GroupKey,
    /// 기준 조건.
    pub reference: ReferenceInfo,
    /// 계산에 들어간 이미지의 픽셀 크기 중앙값(nm/px).
    pub pixel_median_nm: Option<f64>,
    /// 그 CASE의 합격 설정 픽셀 크기(nm/px).
    pub accepted_pixel_nm: Option<f64>,
    /// 조건별 요약(조건 순서대로).
    pub conditions: Vec<ConditionSummary>,
    /// 기준 대비 차이(기준을 뺀 조건 순서대로). 기준이 없으면 비어 있다.
    pub comparisons: Vec<Comparison>,
    /// 묶음 설명 문장(기준 조건 상태).
    pub sentences: Vec<Sentence>,
}

impl ConditionSummary {
    /// 계산에 들어간 이미지에서 `f`로 고른 값(없는 값은 뺀다).
    fn values(&self, f: impl Fn(&ImageRow) -> Option<f64>) -> Vec<f64> {
        self.images
            .iter()
            .filter(|r| r.included)
            .filter_map(f)
            .collect()
    }
}

fn rel_dev(p: f64, base: Option<f64>) -> Option<f64> {
    let b = base?;
    let r = p / b - 1.0;
    r.is_finite().then_some(r)
}

fn build_row(d: &DieResult, median: Option<f64>, accepted: Option<f64>, tol: f64) -> ImageRow {
    let aspect = match (d.intercepts.vertical_nm, d.intercepts.horizontal_nm) {
        (Some(v), Some(h)) => Some(v / h).filter(|r| r.is_finite() && *r > 0.0),
        _ => None,
    };
    let vs_group = rel_dev(d.pixel_size_nm, median);
    let vs_acc = rel_dev(d.pixel_size_nm, accepted);
    let included = d.is_included();
    ImageRow {
        image_id: d.image_id.clone(),
        included,
        exclusion: d.exclusion.clone(),
        intercepts: d.intercepts,
        aspect,
        mean_ecd_nm: d.mean_ecd_nm,
        area_weighted_ecd_nm: d.area_weighted_ecd_nm,
        grain_count: d.grain_count,
        intercept_count: d.intercept_count,
        pixel_size_nm: d.pixel_size_nm,
        pixel_vs_group: vs_group,
        pixel_flag_group: included && vs_group.is_some_and(|r| r.abs() >= tol),
        pixel_vs_accepted: vs_acc,
        pixel_flag_accepted: included && vs_acc.is_some_and(|r| r.abs() >= tol),
        marks: d.marks,
    }
}

fn summarize(
    condition: &str,
    rows: Vec<ImageRow>,
    o: &CompareOptions,
) -> Result<ConditionSummary, CompareError> {
    let inc = || rows.iter().filter(|r| r.included);
    let pick = |f: &dyn Fn(&ImageRow) -> Option<f64>| -> Vec<f64> { inc().filter_map(f).collect() };
    let (conf, lim) = (o.conf, o.rel_precision_limit);
    let combined = Stat::compute(
        &pick(&|r| r.intercepts.combined_nm),
        conf,
        lim,
        "조건 평균 절편 길이",
    )?;
    let horizontal = Stat::compute(
        &pick(&|r| r.intercepts.horizontal_nm),
        conf,
        lim,
        "가로 평균 절편 길이",
    )?;
    let vertical = Stat::compute(
        &pick(&|r| r.intercepts.vertical_nm),
        conf,
        lim,
        "세로 평균 절편 길이",
    )?;
    let aspect = Stat::compute(&pick(&|r| r.aspect), conf, lim, "세로 대 가로 비")?;
    let ecd = Stat::compute(&pick(&|r| r.mean_ecd_nm), conf, lim, "평균 ECD")?;
    let area_weighted_ecd = Stat::compute(
        &pick(&|r| r.area_weighted_ecd_nm), conf, lim, "면적 가중 ECD",
    )?;
    let mut grain_count: u64 = 0;
    let mut intercept_count = 0.0_f64;
    for r in inc() {
        grain_count = grain_count.saturating_add(r.grain_count);
        intercept_count += r.intercept_count;
    }
    let n_missing = inc().filter(|r| r.intercepts.combined_nm.is_none()).count();
    let n_excluded = rows.iter().filter(|r| !r.included).count();
    let sentences = sentence::condition_stat(condition, &combined, n_missing, n_excluded, o);
    Ok(ConditionSummary {
        condition: condition.to_string(),
        is_reference: false,
        n_images: rows.len(),
        n_excluded,
        n_missing,
        n_manual_edit: inc().filter(|r| r.marks.is_manual_edit()).count(),
        n_pixel_vs_group: rows.iter().filter(|r| r.pixel_flag_group).count(),
        n_pixel_vs_accepted: rows.iter().filter(|r| r.pixel_flag_accepted).count(),
        combined,
        horizontal,
        vertical,
        aspect,
        ecd,
        area_weighted_ecd,
        grain_count,
        intercept_count,
        images: rows,
        sentences,
    })
}

/// 이미지별 결과를 비교 묶음으로 모은다. `conditions`는 정해 둔 전체 조건 순서다.
pub(crate) fn build_groups(
    dies: &[DieResult],
    conditions: &[String],
    o: &CompareOptions,
) -> Result<Vec<GroupReport>, CompareError> {
    let rank: BTreeMap<&str, usize> = conditions
        .iter()
        .enumerate()
        .map(|(i, c)| (c.as_str(), i))
        .collect();
    let mut by_group: BTreeMap<GroupKey, BTreeMap<usize, Vec<&DieResult>>> = BTreeMap::new();
    for d in dies {
        let key = GroupKey {
            case: d.case,
            position: d.position,
        };
        let r = rank
            .get(d.condition.as_str())
            .copied()
            .unwrap_or(usize::MAX);
        by_group
            .entry(key)
            .or_default()
            .entry(r)
            .or_default()
            .push(d);
    }
    let mut out = Vec::with_capacity(by_group.len());
    for (key, conds) in by_group {
        let included_px: Vec<f64> = conds
            .values()
            .flatten()
            .filter(|d| d.is_included())
            .map(|d| d.pixel_size_nm)
            .collect();
        let median =
            pg_stats::median(&included_px).map_err(CompareError::stats("픽셀 크기 중앙값"))?;
        let accepted = o.accepted_pixel(key.case);
        let mut summaries = Vec::with_capacity(conds.len());
        for (_, mut list) in conds {
            list.sort_by(|a, b| a.image_id.cmp(&b.image_id));
            let Some(first) = list.first() else {
                continue;
            };
            let name = first.condition.clone();
            let rows = list
                .iter()
                .map(|d| build_row(d, median, accepted, o.pixel_tolerance))
                .collect();
            summaries.push(summarize(&name, rows, o)?);
        }
        let names: Vec<String> = summaries.iter().map(|s| s.condition.clone()).collect();
        let reference =
            ReferenceInfo::resolve(&names, o.group_reference(key), o.reference.as_deref());
        for s in &mut summaries {
            s.is_reference = reference.condition.as_deref() == Some(s.condition.as_str());
        }
        let mut comparisons = Vec::new();
        if let Some(ref_name) = reference.condition.clone()
            && let Some(ref_sum) = summaries.iter().find(|s| s.condition == ref_name)
        {
            for s in summaries.iter().filter(|s| !s.is_reference) {
                comparisons.push(compare_one(ref_sum, s, o)?);
            }
        }
        let sentences = sentence::group_reference(&key.label(), &reference);
        out.push(GroupReport {
            key,
            reference,
            pixel_median_nm: median,
            accepted_pixel_nm: accepted,
            conditions: summaries,
            comparisons,
            sentences,
        });
    }
    Ok(out)
}

fn compare_one(
    r: &ConditionSummary,
    c: &ConditionSummary,
    o: &CompareOptions,
) -> Result<Comparison, CompareError> {
    let d = |f: fn(&ImageRow) -> Option<f64>, ctx: &'static str| {
        Diff::compute(&r.values(f), &c.values(f), o.conf, ctx)
    };
    let combined = d(|x| x.intercepts.combined_nm, "평균 절편 길이 차이")?;
    let horizontal = d(|x| x.intercepts.horizontal_nm, "가로 평균 절편 길이 차이")?;
    let vertical = d(|x| x.intercepts.vertical_nm, "세로 평균 절편 길이 차이")?;
    let ecd = d(|x| x.mean_ecd_nm, "평균 ECD 차이")?;
    let area_weighted_ecd = d(|x| x.area_weighted_ecd_nm, "면적 가중 ECD 차이")?;
    let sentences = sentence::diff(
        &c.condition,
        &r.condition,
        &combined,
        &r.combined,
        &c.combined,
        o,
    );
    Ok(Comparison {
        condition: c.condition.clone(),
        reference: r.condition.clone(),
        combined,
        horizontal,
        vertical,
        ecd,
        area_weighted_ecd,
        sentences,
    })
}

// ---------------------------------------------------------------------------
// JSON
// ---------------------------------------------------------------------------

fn opt_nm(v: Option<f64>) -> Value {
    v.map(|x| shown(Unit::Nm, x).to_json())
        .unwrap_or(Value::Null)
}

fn marks_json(m: &DieMarks) -> Value {
    Obj::new()
        .put("pad_edited", m.pad_edited)
        .put("bond_line_manual", m.bond_line_manual)
        .put("case_by_user", m.case_by_user)
        .put("pixel_by_user", m.pixel_by_user)
        .build()
}

impl ImageRow {
    /// JSON으로 낸다.
    pub fn to_json(&self) -> Value {
        Obj::new()
            .put("image_id", self.image_id.as_str())
            .put("included", self.included)
            .put("exclusion", self.exclusion.as_deref())
            .put("combined_nm", opt_nm(self.intercepts.combined_nm))
            .put("horizontal_nm", opt_nm(self.intercepts.horizontal_nm))
            .put("vertical_nm", opt_nm(self.intercepts.vertical_nm))
            .put(
                "aspect",
                self.aspect
                    .map(|a| shown(Unit::Ratio, a).to_json())
                    .unwrap_or(Value::Null),
            )
            .put("mean_ecd_nm", opt_nm(self.mean_ecd_nm))
            .put("area_weighted_ecd_nm", opt_nm(self.area_weighted_ecd_nm))
            .put("grain_count", self.grain_count)
            .put("intercept_count", self.intercept_count)
            .put(
                "pixel_size_nm",
                shown(Unit::Nm, self.pixel_size_nm).to_json(),
            )
            .put(
                "pixel_vs_group",
                self.pixel_vs_group
                    .map(|r| shown(Unit::Percent, r).to_json())
                    .unwrap_or(Value::Null),
            )
            .put("pixel_flag_group", self.pixel_flag_group)
            .put(
                "pixel_vs_accepted",
                self.pixel_vs_accepted
                    .map(|r| shown(Unit::Percent, r).to_json())
                    .unwrap_or(Value::Null),
            )
            .put("pixel_flag_accepted", self.pixel_flag_accepted)
            .put("marks", marks_json(&self.marks))
            .build()
    }
}

impl ConditionSummary {
    /// JSON으로 낸다.
    pub fn to_json(&self) -> Value {
        Obj::new()
            .put("condition", self.condition.as_str())
            .put("is_reference", self.is_reference)
            .put("n_images", self.n_images)
            .put("n_excluded", self.n_excluded)
            .put("n_missing", self.n_missing)
            .put("n_manual_edit", self.n_manual_edit)
            .put("n_pixel_vs_group", self.n_pixel_vs_group)
            .put("n_pixel_vs_accepted", self.n_pixel_vs_accepted)
            .put("combined_nm", self.combined.to_json(Unit::Nm))
            .put("horizontal_nm", self.horizontal.to_json(Unit::Nm))
            .put("vertical_nm", self.vertical.to_json(Unit::Nm))
            .put("aspect", self.aspect.to_json(Unit::Ratio))
            .put("ecd_nm", self.ecd.to_json(Unit::Nm))
            .put("area_weighted_ecd_nm", self.area_weighted_ecd.to_json(Unit::Nm))
            .put("grain_count", self.grain_count)
            .put("intercept_count", self.intercept_count)
            .put(
                "images",
                Value::Arr(self.images.iter().map(ImageRow::to_json).collect()),
            )
            .put("sentences", sentences_json(&self.sentences))
            .build()
    }
}

impl Comparison {
    /// JSON으로 낸다.
    pub fn to_json(&self) -> Value {
        Obj::new()
            .put("condition", self.condition.as_str())
            .put("reference", self.reference.as_str())
            .put("combined_nm", self.combined.to_json(Unit::Nm))
            .put("horizontal_nm", self.horizontal.to_json(Unit::Nm))
            .put("vertical_nm", self.vertical.to_json(Unit::Nm))
            .put("ecd_nm", self.ecd.to_json(Unit::Nm))
            .put("area_weighted_ecd_nm", self.area_weighted_ecd.to_json(Unit::Nm))
            .put("sentences", sentences_json(&self.sentences))
            .build()
    }
}

impl GroupReport {
    /// JSON으로 낸다.
    pub fn to_json(&self) -> Value {
        Obj::new()
            .put("case", self.key.case.code())
            .put("position", self.key.position.code())
            .put("label", self.key.label())
            .put("reference", self.reference.to_json())
            .put("pixel_median_nm", opt_nm(self.pixel_median_nm))
            .put("accepted_pixel_nm", opt_nm(self.accepted_pixel_nm))
            .put(
                "conditions",
                Value::Arr(
                    self.conditions
                        .iter()
                        .map(ConditionSummary::to_json)
                        .collect(),
                ),
            )
            .put(
                "comparisons",
                Value::Arr(self.comparisons.iter().map(Comparison::to_json).collect()),
            )
            .put("sentences", sentences_json(&self.sentences))
            .build()
    }
}
