//! 접합면 지표(CASE별, 접합 쌍만): BIF와 GPD의 조건값, die 단위 잭나이프 신뢰구간, 기준 대비 차이.
//!
//! docs/SPEC.md "접합면 지표":
//! - BIF 조건값 = 다리 길이의 합 / 겹침 길이의 합(0~1).
//! - GPD 조건값 = 조건 내 걸친 grain의 평균 깊이 / max(조건 내 위 pad 평균 ECD, 아래 pad 평균 ECD).
//!   걸친 grain이 전혀 없으면 미산출.
//! - 신뢰구간은 die를 관측 단위로 둔 잭나이프다. GPD는 분자(깊이)와 분모(위·아래 평균 ECD)를 die 하나씩
//!   빼고 함께 다시 계산하므로 두 쪽의 die 간 변동이 함께 들어간다. 유효 die가 3개 미만이면 내지 않는다.
//! - BIF의 차이는 %p, GPD의 차이는 무차원 수치다. 두 지표는 정확도를 확인하지 않은 값이다.

use std::collections::BTreeMap;

use pg_base::{Obj, Value};
use pg_stats::{
    Bounds, JACKKNIFE_MIN_UNITS, JackknifeEstimate, jackknife_diff, jackknife_sums, ratio_jackknife,
};

use crate::error::CompareError;
use crate::format::{Unit, shown, shown_set};
use crate::model::{BondLineSource, Case, CompareOptions, PairResult};
use crate::reference::ReferenceInfo;
use crate::sentence::{self, Sentence, sentences_json};
use crate::stat::{Interval, diff_json};

/// 접합면 지표 조건값의 상태.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BondStatus {
    /// 계산에 들어간 접합 쌍이 없다(모두 제외).
    NoDies,
    /// BIF: 겹침 구간이 있는 die가 없다.
    NoOverlap,
    /// GPD: 걸친 grain이 하나도 없어 미산출.
    NoStraddlers,
    /// GPD: 위·아래 pad 평균 ECD가 모두 없어 정규화할 수 없다.
    NoEcd,
    /// 조건값은 있지만 유효 die가 3개 미만이라 신뢰구간을 내지 않았다.
    FewDies,
    /// die 하나를 빼면 값을 낼 수 없는 경우가 있어 신뢰구간을 내지 않았다.
    LeaveOneOutUndefined,
    /// 조건값과 신뢰구간이 있다.
    Ok,
}

impl BondStatus {
    /// JSON에 쓰는 영문 코드.
    pub fn code(self) -> &'static str {
        match self {
            BondStatus::NoDies => "no_dies",
            BondStatus::NoOverlap => "no_overlap",
            BondStatus::NoStraddlers => "no_straddlers",
            BondStatus::NoEcd => "no_ecd",
            BondStatus::FewDies => "few_dies",
            BondStatus::LeaveOneOutUndefined => "leave_one_out_undefined",
            BondStatus::Ok => "ok",
        }
    }
}

/// 접합면 지표 하나(BIF 또는 GPD)의 조건값.
#[derive(Debug, Clone, PartialEq)]
pub struct BondStat {
    /// 상태.
    pub status: BondStatus,
    /// 유효 die 수(BIF는 겹침 구간이 있는 die, GPD는 계산에 들어간 모든 접합 쌍).
    pub n_dies: usize,
    /// 조건값. 낼 수 없으면 `None`.
    pub estimate: Option<f64>,
    /// 조건값이나 신뢰구간을 범위(BIF 0~1, GPD 0 이상)로 잘랐는지.
    pub clipped: bool,
    /// 잭나이프 표준오차.
    pub se: Option<f64>,
    /// 잭나이프 신뢰구간.
    pub ci: Option<Interval>,
    /// pg_stats의 잭나이프 결과(차이 계산에 쓴다).
    jack: JackknifeEstimate,
}

impl BondStat {
    fn from_jack(
        jack: JackknifeEstimate,
        n_dies: usize,
        empty_status: BondStatus,
        upper: Option<f64>,
    ) -> BondStat {
        let mut clipped = jack.ci.as_ref().is_some_and(|c| c.clipped);
        let estimate = jack.estimate.map(|e| {
            let lo = e.max(0.0);
            let v = match upper {
                Some(u) => lo.min(u),
                None => lo,
            };
            if v != e {
                clipped = true;
            }
            v
        });
        let ci = jack.ci.as_ref().map(|c| Interval {
            lower: c.lower,
            upper: c.upper,
            half_width: c.half_width,
        });
        let status = if estimate.is_none() {
            empty_status
        } else if ci.is_some() {
            BondStatus::Ok
        } else if jack.loo_undefined > 0 {
            BondStatus::LeaveOneOutUndefined
        } else if jack.n < JACKKNIFE_MIN_UNITS {
            BondStatus::FewDies
        } else {
            // 표준오차를 낼 수 없는 드문 경우(예: die 하나를 뺀 값이 없음)도 신뢰구간 없음으로 둔다.
            BondStatus::LeaveOneOutUndefined
        };
        BondStat {
            status,
            n_dies,
            estimate,
            clipped,
            se: jack.ci.as_ref().map(|c| c.se),
            ci,
            jack,
        }
    }

    /// JSON으로 낸다. `unit`은 조건값의 단위(BIF는 %, GPD는 비).
    pub fn to_json(&self, unit: Unit) -> Value {
        let mut o = Obj::new();
        o.set("status", self.status.code());
        o.set("n_dies", self.n_dies);
        match (self.estimate, &self.ci) {
            (Some(e), Some(c)) => {
                let set = shown_set(unit, &[e, c.lower, c.upper, c.half_width]);
                let get = |i: usize| set.get(i).map(|s| s.to_json()).unwrap_or(Value::Null);
                o.set("estimate", get(0));
                o.set(
                    "ci",
                    Obj::new()
                        .put("lower", get(1))
                        .put("upper", get(2))
                        .put("half_width", get(3))
                        .build(),
                );
            }
            (Some(e), None) => {
                o.set("estimate", shown(unit, e).to_json());
                o.set("ci", Value::Null);
            }
            _ => {
                o.set("estimate", Value::Null);
                o.set("ci", Value::Null);
            }
        }
        o.set("se", self.se);
        o.set("clipped", self.clipped);
        o.set("accuracy_verified", false);
        o.build()
    }
}

/// 접합 쌍 한 장의 행.
#[derive(Debug, Clone, PartialEq)]
pub struct PairRow {
    /// 이미지 id.
    pub image_id: String,
    /// 계산에 들어갔는지.
    pub included: bool,
    /// 제외 사유.
    pub exclusion: Option<String>,
    /// 다리 길이 합(nm).
    pub bridge_length_nm: f64,
    /// 겹침 길이(nm).
    pub overlap_length_nm: f64,
    /// 이 die의 BIF(다리 / 겹침). 겹침이 0이면 `None`.
    pub bif: Option<f64>,
    /// 걸친 grain 수.
    pub depth_count: u64,
    /// 걸친 grain의 평균 깊이(nm). 걸친 grain이 없으면 `None`.
    pub mean_depth_nm: Option<f64>,
    /// 위 pad 평균 ECD(nm).
    pub upper_mean_ecd_nm: Option<f64>,
    /// 아래 pad 평균 ECD(nm).
    pub lower_mean_ecd_nm: Option<f64>,
    /// 접합선을 정한 방법.
    pub bond_line: BondLineSource,
}

/// 접합선을 정한 방법별 장수.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct LineCounts {
    /// 자동.
    pub auto: usize,
    /// 확인(자동 후보를 수락).
    pub confirmed: usize,
    /// 수동 지정.
    pub manual: usize,
    /// 확인하지 않은 자동 후보.
    pub candidate: usize,
}

/// 한 CASE 안 한 조건의 접합면 지표.
#[derive(Debug, Clone, PartialEq)]
pub struct BondCondition {
    /// 조건 이름.
    pub condition: String,
    /// 기준 조건인지.
    pub is_reference: bool,
    /// 접합 쌍 이미지 수(제외 포함).
    pub n_images: usize,
    /// 제외한 이미지 수.
    pub n_excluded: usize,
    /// 계산에 들어간 이미지의 접합선 방법별 장수.
    pub line_counts: LineCounts,
    /// BIF(0~1).
    pub bif: BondStat,
    /// GPD(무차원, 1을 넘을 수 있다).
    pub gpd: BondStat,
    /// 걸친 grain이 하나 이상 있는 die 수(GPD 분자에 기여한 die 수).
    pub n_dies_straddling: usize,
    /// 걸친 grain 수 합.
    pub straddle_grain_count: u64,
    /// 조건 내 걸친 grain의 평균 깊이(nm).
    pub mean_depth_nm: Option<f64>,
    /// 조건 내 위 pad 평균 ECD(nm).
    pub upper_mean_ecd_nm: Option<f64>,
    /// 조건 내 아래 pad 평균 ECD(nm).
    pub lower_mean_ecd_nm: Option<f64>,
    /// 이미지별 행(이미지 id 순).
    pub images: Vec<PairRow>,
    /// 설명 문장.
    pub sentences: Vec<Sentence>,
}

/// 두 조건의 접합면 지표 차이(`비교 조건 - 기준`).
#[derive(Debug, Clone, PartialEq)]
pub struct BondDiff {
    /// 차이. 어느 한쪽에 조건값이 없으면 `None`.
    pub diff: Option<f64>,
    /// 차이의 95% 신뢰구간(두 잭나이프 표준오차를 Welch 방식으로 합침). 어느 한쪽에 신뢰구간이 없으면 `None`.
    pub ci: Option<Interval>,
    /// 신뢰구간이 0을 포함하는지.
    pub contains_zero: Option<bool>,
}

impl LineCounts {
    /// 접합선 장수의 합(계산에 들어간 이미지 수).
    pub fn total(&self) -> usize {
        self.auto + self.confirmed + self.manual + self.candidate
    }
}

impl BondCondition {
    /// 계산에 들어갔지만 접합선을 확인하지 않은 이미지 id.
    pub fn unreviewed_ids(&self) -> Vec<&str> {
        self.images
            .iter()
            .filter(|r| r.included && r.bond_line == BondLineSource::Candidate)
            .map(|r| r.image_id.as_str())
            .collect()
    }
}

impl BondDiff {
    fn compute(
        r: &BondStat,
        c: &BondStat,
        conf: f64,
        bounds: Option<Bounds>,
        context: &'static str,
    ) -> Result<BondDiff, CompareError> {
        let d =
            jackknife_diff(&r.jack, &c.jack, conf, bounds).map_err(CompareError::stats(context))?;
        // 조건값을 잘랐으면 자른 값끼리의 차이를 쓴다.
        let diff = match (r.estimate, c.estimate, d.diff) {
            (Some(a), Some(b), Some(_)) => Some(b - a),
            _ => None,
        };
        let ci = d.ci.as_ref().map(|x| Interval {
            lower: x.lower,
            upper: x.upper,
            half_width: x.half_width,
        });
        Ok(BondDiff {
            diff,
            contains_zero: ci.as_ref().map(Interval::contains_zero),
            ci,
        })
    }

    /// JSON으로 낸다.
    pub fn to_json(&self, unit: Unit) -> Value {
        Obj::new()
            .put("diff", diff_json(self.diff, self.ci.as_ref(), unit))
            .put("contains_zero", self.contains_zero)
            .put("accuracy_verified", false)
            .build()
    }
}

/// 기준 조건 대비 접합면 지표 차이.
#[derive(Debug, Clone, PartialEq)]
pub struct BondComparison {
    /// 비교 조건.
    pub condition: String,
    /// 기준 조건.
    pub reference: String,
    /// BIF 차이(비율의 차이. 0.08 = 8%p).
    pub bif: BondDiff,
    /// GPD 차이(무차원).
    pub gpd: BondDiff,
    /// 설명 문장.
    pub sentences: Vec<Sentence>,
}

/// 한 CASE의 접합면 지표.
#[derive(Debug, Clone, PartialEq)]
pub struct BondReport {
    /// CASE.
    pub case: Case,
    /// 기준 조건.
    pub reference: ReferenceInfo,
    /// 조건별 지표(조건 순서대로).
    pub conditions: Vec<BondCondition>,
    /// 기준 대비 차이.
    pub comparisons: Vec<BondComparison>,
    /// 설명 문장(기준 조건 상태, 정확도 안내).
    pub sentences: Vec<Sentence>,
}

fn mean_of(sum: f64, count: u64) -> Option<f64> {
    (count > 0).then(|| sum / count as f64)
}

fn pair_row(p: &PairResult) -> PairRow {
    PairRow {
        image_id: p.image_id.clone(),
        included: p.is_included(),
        exclusion: p.exclusion.clone(),
        bridge_length_nm: p.bridge_length_nm,
        overlap_length_nm: p.overlap_length_nm,
        bif: (p.overlap_length_nm > 0.0).then(|| p.bridge_length_nm / p.overlap_length_nm),
        depth_count: p.depth_count,
        mean_depth_nm: mean_of(p.depth_sum_nm, p.depth_count),
        upper_mean_ecd_nm: mean_of(p.upper_ecd_sum_nm, p.upper_ecd_count),
        lower_mean_ecd_nm: mean_of(p.lower_ecd_sum_nm, p.lower_ecd_count),
        bond_line: p.bond_line,
    }
}

/// GPD = (깊이 합 / 걸친 수) / max(위 ECD 합 / 위 수, 아래 ECD 합 / 아래 수).
fn gpd_of(s: &[f64; 6]) -> Option<f64> {
    if s[1] <= 0.0 {
        return None;
    }
    let depth = s[0] / s[1];
    let up = (s[3] > 0.0).then(|| s[2] / s[3]);
    let lo = (s[5] > 0.0).then(|| s[4] / s[5]);
    let d_max = match (up, lo) {
        (Some(a), Some(b)) => a.max(b),
        (Some(a), None) => a,
        (None, Some(b)) => b,
        (None, None) => return None,
    };
    if d_max > 0.0 {
        Some(depth / d_max).filter(|g| g.is_finite())
    } else {
        None
    }
}

fn condition_bond(
    name: &str,
    list: &[&PairResult],
    o: &CompareOptions,
) -> Result<BondCondition, CompareError> {
    let inc: Vec<&PairResult> = list.iter().copied().filter(|p| p.is_included()).collect();
    let mut line_counts = LineCounts::default();
    for p in &inc {
        match p.bond_line {
            BondLineSource::Auto => line_counts.auto += 1,
            BondLineSource::Confirmed => line_counts.confirmed += 1,
            BondLineSource::Manual => line_counts.manual += 1,
            BondLineSource::Candidate => line_counts.candidate += 1,
        }
    }
    let pairs: Vec<(f64, f64)> = inc
        .iter()
        .map(|p| (p.bridge_length_nm, p.overlap_length_nm))
        .collect();
    let bif_jack =
        ratio_jackknife(&pairs, o.conf, Some(Bounds::UNIT)).map_err(CompareError::stats("BIF"))?;
    let n_bif = bif_jack.n;
    let bif_empty = if inc.is_empty() {
        BondStatus::NoDies
    } else {
        BondStatus::NoOverlap
    };
    let bif = BondStat::from_jack(bif_jack, n_bif, bif_empty, Some(1.0));

    let units: Vec<[f64; 6]> = inc
        .iter()
        .map(|p| {
            [
                p.depth_sum_nm,
                p.depth_count as f64,
                p.upper_ecd_sum_nm,
                p.upper_ecd_count as f64,
                p.lower_ecd_sum_nm,
                p.lower_ecd_count as f64,
            ]
        })
        .collect();
    let gpd_jack = jackknife_sums(&units, o.conf, Some(Bounds::NON_NEGATIVE), gpd_of)
        .map_err(CompareError::stats("GPD"))?;
    let straddle_grain_count: u64 = inc
        .iter()
        .fold(0_u64, |a, p| a.saturating_add(p.depth_count));
    let up_count: u64 = inc
        .iter()
        .fold(0_u64, |a, p| a.saturating_add(p.upper_ecd_count));
    let lo_count: u64 = inc
        .iter()
        .fold(0_u64, |a, p| a.saturating_add(p.lower_ecd_count));
    let gpd_empty = if inc.is_empty() {
        BondStatus::NoDies
    } else if straddle_grain_count == 0 {
        BondStatus::NoStraddlers
    } else {
        BondStatus::NoEcd
    };
    let gpd = BondStat::from_jack(gpd_jack, inc.len(), gpd_empty, None);
    let sum = |f: fn(&PairResult) -> f64| inc.iter().map(|p| f(p)).sum::<f64>();
    let mean_depth_nm = mean_of(sum(|p| p.depth_sum_nm), straddle_grain_count);
    let upper_mean_ecd_nm = mean_of(sum(|p| p.upper_ecd_sum_nm), up_count);
    let lower_mean_ecd_nm = mean_of(sum(|p| p.lower_ecd_sum_nm), lo_count);
    let n_dies_straddling = inc.iter().filter(|p| p.depth_count > 0).count();
    let mut c = BondCondition {
        condition: name.to_string(),
        is_reference: false,
        n_images: list.len(),
        n_excluded: list.len() - inc.len(),
        line_counts,
        bif,
        gpd,
        n_dies_straddling,
        straddle_grain_count,
        mean_depth_nm,
        upper_mean_ecd_nm,
        lower_mean_ecd_nm,
        images: list.iter().map(|p| pair_row(p)).collect(),
        sentences: Vec::new(),
    };
    c.sentences = sentence::bond_condition(&c, o);
    Ok(c)
}

/// 접합 쌍 결과를 CASE별로 모아 접합면 지표를 낸다.
pub(crate) fn build_bond(
    pairs: &[PairResult],
    conditions: &[String],
    o: &CompareOptions,
) -> Result<Vec<BondReport>, CompareError> {
    let rank: BTreeMap<&str, usize> = conditions
        .iter()
        .enumerate()
        .map(|(i, c)| (c.as_str(), i))
        .collect();
    let mut by_case: BTreeMap<Case, BTreeMap<usize, Vec<&PairResult>>> = BTreeMap::new();
    for p in pairs {
        let r = rank
            .get(p.condition.as_str())
            .copied()
            .unwrap_or(usize::MAX);
        by_case
            .entry(p.case)
            .or_default()
            .entry(r)
            .or_default()
            .push(p);
    }
    let mut out = Vec::with_capacity(by_case.len());
    for (case, conds) in by_case {
        let mut list_out = Vec::with_capacity(conds.len());
        for (_, mut list) in conds {
            list.sort_by(|a, b| a.image_id.cmp(&b.image_id));
            let Some(first) = list.first() else {
                continue;
            };
            let name = first.condition.clone();
            list_out.push(condition_bond(&name, &list, o)?);
        }
        let names: Vec<String> = list_out.iter().map(|c| c.condition.clone()).collect();
        let reference =
            ReferenceInfo::resolve(&names, o.bond_reference(case), o.reference.as_deref());
        for c in &mut list_out {
            c.is_reference = reference.condition.as_deref() == Some(c.condition.as_str());
        }
        let mut comparisons = Vec::new();
        if let Some(rn) = reference.condition.clone()
            && let Some(r) = list_out.iter().find(|c| c.condition == rn)
        {
            for c in list_out.iter().filter(|c| !c.is_reference) {
                let bif =
                    BondDiff::compute(&r.bif, &c.bif, o.conf, Some(Bounds::UNIT_DIFF), "BIF 차이")?;
                let gpd = BondDiff::compute(&r.gpd, &c.gpd, o.conf, None, "GPD 차이")?;
                let sentences = sentence::bond_diff(&c.condition, &r.condition, &bif, &gpd, o);
                comparisons.push(BondComparison {
                    condition: c.condition.clone(),
                    reference: r.condition.clone(),
                    bif,
                    gpd,
                    sentences,
                });
            }
        }
        let label = format!("{} 접합 쌍", case.label());
        let sentences = sentence::group_reference(&label, &reference);
        out.push(BondReport {
            case,
            reference,
            conditions: list_out,
            comparisons,
            sentences,
        });
    }
    Ok(out)
}

// ---------------------------------------------------------------------------
// JSON
// ---------------------------------------------------------------------------

fn opt_shown(unit: Unit, v: Option<f64>) -> Value {
    v.map(|x| shown(unit, x).to_json()).unwrap_or(Value::Null)
}

impl PairRow {
    /// JSON으로 낸다.
    pub fn to_json(&self) -> Value {
        Obj::new()
            .put("image_id", self.image_id.as_str())
            .put("included", self.included)
            .put("exclusion", self.exclusion.as_deref())
            .put(
                "bridge_length_nm",
                shown(Unit::Nm, self.bridge_length_nm).to_json(),
            )
            .put(
                "overlap_length_nm",
                shown(Unit::Nm, self.overlap_length_nm).to_json(),
            )
            .put("bif", opt_shown(Unit::Percent, self.bif))
            .put("depth_count", self.depth_count)
            .put("mean_depth_nm", opt_shown(Unit::Nm, self.mean_depth_nm))
            .put(
                "upper_mean_ecd_nm",
                opt_shown(Unit::Nm, self.upper_mean_ecd_nm),
            )
            .put(
                "lower_mean_ecd_nm",
                opt_shown(Unit::Nm, self.lower_mean_ecd_nm),
            )
            .put("bond_line", self.bond_line.code())
            .build()
    }
}

impl BondCondition {
    /// JSON으로 낸다.
    pub fn to_json(&self) -> Value {
        Obj::new()
            .put("condition", self.condition.as_str())
            .put("is_reference", self.is_reference)
            .put("n_images", self.n_images)
            .put("n_excluded", self.n_excluded)
            .put(
                "bond_line_counts",
                Obj::new()
                    .put("auto", self.line_counts.auto)
                    .put("confirmed", self.line_counts.confirmed)
                    .put("manual", self.line_counts.manual)
                    .put("candidate", self.line_counts.candidate)
                    .build(),
            )
            .put("bif", self.bif.to_json(Unit::Percent))
            .put("gpd", self.gpd.to_json(Unit::Ratio))
            .put("n_dies_straddling", self.n_dies_straddling)
            .put("straddle_grain_count", self.straddle_grain_count)
            .put("mean_depth_nm", opt_shown(Unit::Nm, self.mean_depth_nm))
            .put(
                "upper_mean_ecd_nm",
                opt_shown(Unit::Nm, self.upper_mean_ecd_nm),
            )
            .put(
                "lower_mean_ecd_nm",
                opt_shown(Unit::Nm, self.lower_mean_ecd_nm),
            )
            .put(
                "images",
                Value::Arr(self.images.iter().map(PairRow::to_json).collect()),
            )
            .put("sentences", sentences_json(&self.sentences))
            .build()
    }
}

impl BondComparison {
    /// JSON으로 낸다.
    pub fn to_json(&self) -> Value {
        Obj::new()
            .put("condition", self.condition.as_str())
            .put("reference", self.reference.as_str())
            .put("bif", self.bif.to_json(Unit::PercentPoint))
            .put("gpd", self.gpd.to_json(Unit::Ratio))
            .put("sentences", sentences_json(&self.sentences))
            .build()
    }
}

impl BondReport {
    /// JSON으로 낸다.
    pub fn to_json(&self) -> Value {
        Obj::new()
            .put("case", self.case.code())
            .put("reference", self.reference.to_json())
            .put(
                "conditions",
                Value::Arr(self.conditions.iter().map(BondCondition::to_json).collect()),
            )
            .put(
                "comparisons",
                Value::Arr(
                    self.comparisons
                        .iter()
                        .map(BondComparison::to_json)
                        .collect(),
                ),
            )
            .put("sentences", sentences_json(&self.sentences))
            .build()
    }
}
