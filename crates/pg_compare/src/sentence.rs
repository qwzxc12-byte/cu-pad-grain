//! 결과 설명 문장 틀. 정해진 문장에 수치를 넣어 만든다(docs/SPEC.md "결정": 보고서의 결과 설명은 정해진
//! 문장 틀에 수치를 넣어 만든다).
//!
//! - 숫자는 모두 [`crate::format`]의 규칙으로 쓴다(화면·HTML·Excel과 같은 글자).
//! - 조건 이름 뒤에는 받침에 따라 바뀌는 조사(은/는, 이/가, 와/과)를 쓰지 않는다. 조건 이름은 사용자가
//!   정하므로 "조건 A의", "기준 A보다", "(A)"처럼 받침과 상관없는 꼴로만 쓴다.
//! - 문장마다 영문 `code`를 붙여 화면이 문장 종류를 알 수 있게 한다.
//!
//! | code | 뜻 |
//! |---|---|
//! | `mean_ci` | 조건 평균과 신뢰구간 |
//! | `single_image` | 이미지가 1장뿐이라 신뢰구간 없음 |
//! | `no_data` | 쓸 수 있는 값이 없음 |
//! | `low_precision` | 상대 정확도가 한계를 넘음: die를 더 넣으라 |
//! | `missing_values` | 미산출 이미지를 계산에서 뺌 |
//! | `excluded_images` | 비교에서 뺀 이미지 |
//! | `reference_global`, `reference_group_choice` | 묶음의 기준 조건 |
//! | `single_condition` | 조건이 하나뿐인 묶음 |
//! | `reference_needed` | 이 묶음의 기준을 따로 골라야 함 |
//! | `reference_choice_ignored` | 고른 기준이 묶음에 없어 쓰지 않음 |
//! | `diff`, `diff_same` | 기준 대비 차이 |
//! | `diff_ci`, `diff_ci_contains_zero` | 차이의 신뢰구간(0 포함이면 "차이가 있다고 보기 어렵다") |
//! | `diff_no_ci_single` | 1장짜리 조건이 있어 차이의 신뢰구간 없음 |
//! | `diff_no_reference_data`, `diff_no_condition_data` | 값이 없어 차이를 낼 수 없음 |
//! | `diff_low_precision` | 상대 정확도가 한계를 넘는 조건이 있음 |
//! | `bif`, `bif_no_ci`, `bif_unavailable` | 조건 BIF(정확도를 확인하지 않은 값) |
//! | `gpd`, `gpd_no_ci`, `gpd_not_computed` | 조건 GPD(정확도를 확인하지 않은 값, 미산출) |
//! | `bond_line_counts` | 접합선을 자동·확인·수동으로 정한 장수와 확인하지 않은 후보 장수 |
//! | `bif_diff`, `gpd_diff` 와 `_ci`, `_ci_contains_zero`, `_no_ci`, `_unavailable` | 접합면 지표의 기준 대비 차이 |
//! | `manual_pass`, `manual_fail`, `manual_undetermined` | 수동 비교 판정 |
//! | `manual_ratios`, `manual_common_bias`, `manual_scattered`, `manual_low_crossings`, `manual_condition_diff`, `manual_tuned_dies` | 수동 비교 설명 |

use pg_base::{Obj, Value};
use pg_stats::{MANUAL_MORE_IMAGES_MAX, MANUAL_MORE_IMAGES_MIN, ManualVerdict};

use crate::bond::{BondCondition, BondDiff, BondStat, BondStatus};
use crate::format::{
    Unit, abs_text, condition_label, conf_label, is_zero_text, signed, text, texts, with_unit,
};
use crate::manual::{MANUAL_LOW_CROSSINGS, ManualReport, ManualSide};
use crate::model::CompareOptions;
use crate::reference::{ReferenceInfo, ReferenceState};
use crate::stat::{Diff, Interval, Stat, StatStatus, diff_texts};

/// 접합면 지표 문장에 붙이는 말.
pub const NOT_VERIFIED: &str = "정확도를 확인하지 않은 값입니다.";

/// 설명 문장 하나.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Sentence {
    /// 문장 종류(영문, 모듈 설명의 표).
    pub code: &'static str,
    /// 한국어 문장.
    pub text: String,
}

fn s(code: &'static str, text: String) -> Sentence {
    Sentence { code, text }
}

/// 문장 목록을 `[{"code": "...", "text": "..."}]`로 낸다.
pub fn sentences_json(list: &[Sentence]) -> Value {
    Value::Arr(
        list.iter()
            .map(|x| {
                Obj::new()
                    .put("code", x.code)
                    .put("text", x.text.as_str())
                    .build()
            })
            .collect(),
    )
}

/// "4.1~20.6 nm" 꼴의 구간 글자.
fn range(lo: &str, hi: &str, unit: Unit) -> String {
    with_unit(&format!("{lo}~{hi}"), unit)
}

/// 조건 하나의 평균 절편 길이 문장.
pub(crate) fn condition_stat(
    condition: &str,
    stat: &Stat,
    n_missing: usize,
    n_excluded: usize,
    o: &CompareOptions,
) -> Vec<Sentence> {
    let conf = conf_label(o.conf);
    let condition = &condition_label(condition);
    let mut out = Vec::new();
    match (stat.status, stat.texts(Unit::Nm)) {
        (StatStatus::NoData, _) | (_, None) => out.push(s(
            "no_data",
            format!("{condition}에는 평균 절편 길이를 낸 이미지가 없습니다."),
        )),
        (StatStatus::SingleImage, Some((m, _))) => out.push(s(
            "single_image",
            format!(
                "{condition}의 평균 절편 길이는 {}입니다(이미지 1장). 이미지가 1장뿐이라 신뢰구간을 낼 수 없습니다.",
                with_unit(&m, Unit::Nm)
            ),
        )),
        (_, Some((m, ci))) => {
            let ci_text = match ci {
                Some((lo, hi)) => format!(" {conf} 신뢰구간은 {}입니다.", range(&lo, &hi, Unit::Nm)),
                None => String::new(),
            };
            out.push(s(
                "mean_ci",
                format!(
                    "{condition}의 평균 절편 길이는 {}입니다(die {}개).{ci_text}",
                    with_unit(&m, Unit::Nm),
                    stat.n
                ),
            ));
            if stat.needs_more_dies
                && let Some(p) = stat.rel_precision
            {
                out.push(s(
                    "low_precision",
                    format!(
                        "상대 정확도가 {}로 {}를 넘습니다. die를 더 넣어 주세요.",
                        with_unit(&text(Unit::Percent, p), Unit::Percent),
                        conf_label(o.rel_precision_limit)
                    ),
                ));
            }
        }
    }
    if n_missing > 0 {
        out.push(s(
            "missing_values",
            format!("평균 절편 길이를 내지 못한(미산출) 이미지 {n_missing}장은 계산에서 뺐습니다."),
        ));
    }
    if n_excluded > 0 {
        out.push(s(
            "excluded_images",
            format!("비교에서 뺀 이미지 {n_excluded}장은 계산에 넣지 않고 목록에만 남겼습니다."),
        ));
    }
    out
}

/// 묶음의 기준 조건 문장. `label`은 "CASE 1 위 pad" 같은 묶음 이름.
pub(crate) fn group_reference(label: &str, r: &ReferenceInfo) -> Vec<Sentence> {
    let mut out = Vec::new();
    match (r.state, r.condition.as_deref()) {
        (ReferenceState::Global, Some(c)) => out.push(s(
            "reference_global",
            format!("{label} 묶음의 기준 조건은 {c}입니다."),
        )),
        (ReferenceState::GroupChoice, Some(c)) => out.push(s(
            "reference_group_choice",
            format!("{label} 묶음의 기준 조건은 이 묶음에서 따로 고른 {c}입니다."),
        )),
        (ReferenceState::SingleCondition, _) => out.push(s(
            "single_condition",
            format!("{label} 묶음에는 조건이 하나뿐이라 그 조건의 값만 보입니다."),
        )),
        _ => match r.global.as_deref() {
            Some(g) => out.push(s(
                "reference_needed",
                format!(
                    "{label} 묶음에는 전체 기준 조건({g})이 없습니다. 이 묶음의 기준을 따로 골라 주세요."
                ),
            )),
            None => out.push(s(
                "reference_needed",
                format!("{label} 묶음의 기준 조건이 정해지지 않았습니다. 기준을 골라 주세요."),
            )),
        },
    }
    if let Some(x) = r.ignored_choice.as_deref() {
        out.push(s(
            "reference_choice_ignored",
            format!("이 묶음의 기준으로 고른 조건({x})이 이 묶음에 없어 쓰지 않았습니다."),
        ));
    }
    out
}

/// 크다/작다 문장의 꼬리.
fn bigger(diff_text: &str) -> &'static str {
    if diff_text.starts_with('-') {
        "작습니다"
    } else {
        "큽니다"
    }
}

/// 1장짜리 쪽을 가리키는 말("조건 B", "기준 A", "기준 A, 조건 B 모두").
fn single_side(cond: &str, reference: &str, ref_single: bool, cond_single: bool) -> String {
    let cond = condition_label(cond);
    match (ref_single, cond_single) {
        (true, true) => format!("기준 {reference}, {cond} 모두"),
        (true, false) => format!("기준 {reference}"),
        _ => cond,
    }
}

/// 기준 대비 평균 절편 길이 차이 문장.
pub(crate) fn diff(
    cond: &str,
    reference: &str,
    d: &Diff,
    rs: &Stat,
    cs: &Stat,
    o: &CompareOptions,
) -> Vec<Sentence> {
    let conf = conf_label(o.conf);
    let cond_l = condition_label(cond);
    let mut out = Vec::new();
    let Some((dt, ci)) = d.texts(Unit::Nm) else {
        if d.n_ref == 0 {
            out.push(s(
                "diff_no_reference_data",
                format!(
                    "기준 {reference}에 쓸 수 있는 평균 절편 길이가 없어 차이를 낼 수 없습니다."
                ),
            ));
        } else {
            out.push(s(
                "diff_no_condition_data",
                format!(
                    "{cond_l}에 쓸 수 있는 평균 절편 길이가 없어 기준 {reference} 대비 차이를 낼 수 없습니다."
                ),
            ));
        }
        return out;
    };
    let rel = d
        .rel_change
        .map(|r| {
            format!(
                "(변화율 {}, 참고 수치)",
                with_unit(&signed(&text(Unit::Percent, r)), Unit::Percent)
            )
        })
        .unwrap_or_default();
    if is_zero_text(&dt) {
        out.push(s(
            "diff_same",
            format!(
                "{cond_l}의 평균 절편 길이는 기준 {reference}의 값과 같습니다(차이 {}).",
                with_unit(abs_text(&dt), Unit::Nm)
            ),
        ));
    } else {
        out.push(s(
            "diff",
            format!(
                "{cond_l}의 평균 절편 길이는 기준 {reference}보다 {} {}{rel}.",
                with_unit(abs_text(&dt), Unit::Nm),
                bigger(&dt)
            ),
        ));
    }
    match (ci, d.contains_zero) {
        (Some((lo, hi)), Some(true)) => out.push(s(
            "diff_ci_contains_zero",
            format!(
                "차이의 {conf} 신뢰구간은 {}로 0을 포함하므로, 차이가 있다고 보기 어렵습니다.",
                range(&lo, &hi, Unit::Nm)
            ),
        )),
        (Some((lo, hi)), _) => out.push(s(
            "diff_ci",
            format!(
                "차이의 {conf} 신뢰구간은 {}입니다.",
                range(&lo, &hi, Unit::Nm)
            ),
        )),
        (None, _) => {
            let who = single_side(cond, reference, d.n_ref < 2, d.n_cond < 2);
            out.push(s(
                "diff_no_ci_single",
                format!("{who}의 이미지가 1장뿐이라 차이의 신뢰구간을 낼 수 없습니다."),
            ));
        }
    }
    if rs.needs_more_dies || cs.needs_more_dies {
        let who = single_side(cond, reference, rs.needs_more_dies, cs.needs_more_dies);
        out.push(s(
            "diff_low_precision",
            format!(
                "{who}의 상대 정확도가 {}를 넘어 차이를 정밀하게 잴 수 없습니다. die를 더 넣어 주세요.",
                conf_label(o.rel_precision_limit)
            ),
        ));
    }
    out
}

/// 조건값과 신뢰구간 글자(같은 소수 자릿수).
fn bond_texts(b: &BondStat, unit: Unit) -> Option<(String, Option<(String, String)>)> {
    let e = b.estimate?;
    match &b.ci {
        Some(c) => {
            let t = texts(unit, &[e, c.lower, c.upper]);
            let mut it = t.into_iter();
            Some((it.next()?, Some((it.next()?, it.next()?))))
        }
        None => Some((text(unit, e), None)),
    }
}

/// 조건 하나의 BIF·GPD 문장.
pub(crate) fn bond_condition(c: &BondCondition, o: &CompareOptions) -> Vec<Sentence> {
    let conf = conf_label(o.conf);
    let name = &condition_label(&c.condition);
    let mut out = Vec::new();
    let no_ci_reason = |b: &BondStat| -> &'static str {
        if b.status == BondStatus::LeaveOneOutUndefined {
            "die 하나를 빼면 값을 낼 수 없는 경우가 있어 신뢰구간을 내지 않았습니다."
        } else {
            "유효 die가 3개보다 적어 신뢰구간을 내지 않았습니다."
        }
    };
    // BIF
    match bond_texts(&c.bif, Unit::Percent) {
        Some((e, Some((lo, hi)))) => {
            let clip = if c.bif.clipped {
                " 구간의 끝은 0~100% 범위로 잘랐습니다."
            } else {
                ""
            };
            out.push(s(
                "bif",
                format!(
                    "{name}의 BIF는 {}입니다(die {}개). {conf} 신뢰구간은 {}입니다.{clip} {NOT_VERIFIED}",
                    with_unit(&e, Unit::Percent),
                    c.bif.n_dies,
                    range(&lo, &hi, Unit::Percent)
                ),
            ));
        }
        Some((e, None)) => out.push(s(
            "bif_no_ci",
            format!(
                "{name}의 BIF는 {}입니다(die {}개). {} {NOT_VERIFIED}",
                with_unit(&e, Unit::Percent),
                c.bif.n_dies,
                no_ci_reason(&c.bif)
            ),
        )),
        None => {
            let why = if c.bif.status == BondStatus::NoDies {
                "계산에 넣을 접합 쌍이 없어"
            } else {
                "위아래 Cu가 겹치는 구간이 없어"
            };
            out.push(s(
                "bif_unavailable",
                format!("{name}에는 {why} BIF를 낼 수 없습니다."),
            ));
        }
    }
    // GPD
    match bond_texts(&c.gpd, Unit::Ratio) {
        Some((g, Some((lo, hi)))) => out.push(s(
            "gpd",
            format!(
                "{name}의 GPD는 {g}입니다(die {}개, 걸친 grain {}개). {conf} 신뢰구간은 {lo}~{hi}입니다. {NOT_VERIFIED}",
                c.gpd.n_dies, c.straddle_grain_count
            ),
        )),
        Some((g, None)) => out.push(s(
            "gpd_no_ci",
            format!(
                "{name}의 GPD는 {g}입니다(die {}개, 걸친 grain {}개). {} {NOT_VERIFIED}",
                c.gpd.n_dies,
                c.straddle_grain_count,
                no_ci_reason(&c.gpd)
            ),
        )),
        None => {
            let why = match c.gpd.status {
                BondStatus::NoDies => "계산에 넣을 접합 쌍이 없어 GPD를 낼 수 없습니다.".to_string(),
                BondStatus::NoEcd => {
                    "위·아래 pad의 평균 ECD가 없어 GPD를 낼 수 없습니다.".to_string()
                }
                _ => format!(
                    "접합선에 걸친 grain이 없어 GPD를 내지 않았습니다(미산출, die {}개).",
                    c.gpd.n_dies
                ),
            };
            out.push(s("gpd_not_computed", format!("{name}에는 {why}")));
        }
    }
    let lc = c.line_counts;
    // 후보가 없으면 예전과 같은 문장이다.
    let candidate = match lc.candidate {
        0 => String::new(),
        n => format!(", 확인 안 한 후보 {n}장"),
    };
    let mut line = format!(
        "{name}의 접합선은 자동 {}장, 확인 {}장, 수동 {}장{candidate}으로 정했습니다.",
        lc.auto, lc.confirmed, lc.manual
    );
    if lc.manual > 0 {
        line.push_str(" 사용자가 맞춘 접합선('접합선 수동 지정')으로 계산한 값이 들어 있습니다.");
    }
    out.push(s("bond_line_counts", line));
    out
}

/// 접합면 지표 하나의 기준 대비 차이 문장.
#[allow(clippy::too_many_arguments)]
fn bond_diff_one(
    out: &mut Vec<Sentence>,
    codes: [&'static str; 5],
    metric: &str,
    cond: &str,
    reference: &str,
    d: &BondDiff,
    unit: Unit,
    conf: &str,
) {
    let [c_main, c_ci, c_zero, c_no_ci, c_none] = codes;
    let cond = &condition_label(cond);
    let Some((dt, ci)) = d.diff.and_then(|x| diff_texts(x, d.ci.as_ref(), unit)) else {
        out.push(s(
            c_none,
            format!("{cond} 또는 기준 {reference}의 {metric}가 없어 차이를 낼 수 없습니다."),
        ));
        return;
    };
    let main = if is_zero_text(&dt) {
        format!(
            "{cond}의 {metric}는 기준 {reference}의 값과 같습니다(차이 {}). {NOT_VERIFIED}",
            with_unit(abs_text(&dt), unit)
        )
    } else {
        format!(
            "{cond}의 {metric}는 기준 {reference}보다 {} {}. {NOT_VERIFIED}",
            with_unit(abs_text(&dt), unit),
            bigger(&dt)
        )
    };
    out.push(s(c_main, main));
    match (ci, d.contains_zero) {
        (Some((lo, hi)), Some(true)) => out.push(s(
            c_zero,
            format!(
                "차이의 {conf} 신뢰구간은 {}로 0을 포함하므로, 차이가 있다고 보기 어렵습니다.",
                range(&lo, &hi, unit)
            ),
        )),
        (Some((lo, hi)), _) => out.push(s(
            c_ci,
            format!("차이의 {conf} 신뢰구간은 {}입니다.", range(&lo, &hi, unit)),
        )),
        (None, _) => out.push(s(
            c_no_ci,
            "어느 한쪽 조건의 신뢰구간이 없어(유효 die 3개 미만 등) 차이의 신뢰구간을 내지 않았습니다."
                .to_string(),
        )),
    }
}

/// 기준 대비 BIF·GPD 차이 문장.
pub(crate) fn bond_diff(
    cond: &str,
    reference: &str,
    bif: &BondDiff,
    gpd: &BondDiff,
    o: &CompareOptions,
) -> Vec<Sentence> {
    let conf = conf_label(o.conf);
    let mut out = Vec::new();
    bond_diff_one(
        &mut out,
        [
            "bif_diff",
            "bif_diff_ci",
            "bif_diff_ci_contains_zero",
            "bif_diff_no_ci",
            "bif_diff_unavailable",
        ],
        "BIF",
        cond,
        reference,
        bif,
        Unit::PercentPoint,
        &conf,
    );
    bond_diff_one(
        &mut out,
        [
            "gpd_diff",
            "gpd_diff_ci",
            "gpd_diff_ci_contains_zero",
            "gpd_diff_no_ci",
            "gpd_diff_unavailable",
        ],
        "GPD",
        cond,
        reference,
        gpd,
        Unit::Ratio,
        &conf,
    );
    out
}

fn manual_side_sentences(out: &mut Vec<Sentence>, side: &ManualSide, cv_limit: f64) {
    let name = &condition_label(&side.condition);
    if side.scattered == Some(true)
        && let Some(cv) = side.cv
    {
        let more = if side.needs_more_images {
            format!(
                " 이미지를 {MANUAL_MORE_IMAGES_MIN}~{MANUAL_MORE_IMAGES_MAX}장으로 늘려 주세요."
            )
        } else {
            String::new()
        };
        out.push(s(
            "manual_scattered",
            format!(
                "{name}의 자동/수동 비가 이미지 사이에서 {} 흩어져 {}보다 큽니다.{more}",
                with_unit(&text(Unit::Percent, cv), Unit::Percent),
                conf_label(cv_limit)
            ),
        ));
    }
    if side.n_low_crossings > 0 {
        out.push(s(
            "manual_low_crossings",
            format!(
                "{name}에서 교차점이 {MANUAL_LOW_CROSSINGS}개 이하인 이미지가 {}장 있습니다. 교차점이 {MANUAL_LOW_CROSSINGS}개 넘게 나오도록 시험선을 잡아 주세요.",
                side.n_low_crossings
            ),
        ));
    }
}

fn ci_range(ci: Option<&Interval>, d: f64, unit: Unit) -> Option<(String, String, String)> {
    let (dt, r) = diff_texts(d, ci, unit)?;
    let (lo, hi) = r?;
    Some((dt, lo, hi))
}

/// 수동 비교 판정 문장.
pub(crate) fn manual(r: &ManualReport) -> Vec<Sentence> {
    let (a, b) = (
        &condition_label(&r.a.condition),
        &condition_label(&r.b.condition),
    );
    let conf = conf_label(r.criteria.conf);
    let limit = with_unit(
        &text(Unit::PercentPoint, r.criteria.diff_limit),
        Unit::PercentPoint,
    );
    let mut out = Vec::new();
    match (r.verdict, r.ratio_diff.and_then(|d| ci_range(r.ratio_ci.as_ref(), d, Unit::PercentPoint))) {
        (ManualVerdict::Pass, Some((d, lo, hi))) => out.push(s(
            "manual_pass",
            format!(
                "합격입니다. 두 조건의 자동/수동 평균 비 차이({a} - {b})는 {}이고, {conf} 신뢰구간 {}가 ±{limit} 안에 듭니다.",
                with_unit(&d, Unit::PercentPoint),
                range(&lo, &hi, Unit::PercentPoint)
            ),
        )),
        (ManualVerdict::Fail, Some((d, lo, hi))) => out.push(s(
            "manual_fail",
            format!(
                "불합격입니다. 두 조건의 자동/수동 평균 비 차이({a} - {b})는 {}이고, {conf} 신뢰구간 {}가 ±{limit}를 벗어납니다.",
                with_unit(&d, Unit::PercentPoint),
                range(&lo, &hi, Unit::PercentPoint)
            ),
        )),
        _ => out.push(s(
            "manual_undetermined",
            format!(
                "판정할 수 없습니다. 조건마다 이미지가 2장 이상 있어야 합니다({a} {}장, {b} {}장).",
                r.a.n, r.b.n
            ),
        )),
    }
    if let (Some(ma), Some(mb)) = (r.a.mean_ratio, r.b.mean_ratio) {
        // 표·화면·Excel과 같은 글자: 비마다 따로 유효 숫자 3자리(함께 보이는 값에 맞춘 자리 조정을 하지 않는다).
        let (ta, tb) = (text(Unit::Ratio, ma), text(Unit::Ratio, mb));
        out.push(s(
            "manual_ratios",
            format!("자동/수동 평균 비는 {a} {ta}, {b} {tb}입니다."),
        ));
    }
    if let Some(bias) = r.common_bias {
        let bt = text(Unit::Percent, bias);
        let tail = if is_zero_text(&bt) {
            "자동 값과 수동 값이 평균적으로 같습니다.".to_string()
        } else {
            format!(
                "자동 값이 수동 값보다 평균 {} {}.",
                with_unit(abs_text(&bt), Unit::Percent),
                bigger(&bt)
            )
        };
        out.push(s(
            "manual_common_bias",
            format!(
                "두 조건에 공통인 치우침은 {}입니다. {tail} 두 조건에 똑같이 나타나는 치우침은 합격 판정에서 허용합니다.",
                with_unit(&signed(&bt), Unit::Percent)
            ),
        ));
    }
    manual_side_sentences(&mut out, &r.a, r.criteria.cv_limit);
    manual_side_sentences(&mut out, &r.b, r.criteria.cv_limit);
    let est = |d: &Diff| {
        d.texts(Unit::Nm)
            .map(|(t, _)| with_unit(&signed(&t), Unit::Nm))
            .unwrap_or_else(|| "낼 수 없음".to_string())
    };
    out.push(s(
        "manual_condition_diff",
        format!(
            "조건 차이({a} - {b})는 수동으로 센 값으로 {}, 같은 시험선의 자동 값으로 {}입니다.",
            est(&r.manual_diff),
            est(&r.auto_diff)
        ),
    ));
    out.push(s(
        "manual_tuned_dies",
        "이 판정은 설정을 맞출 때 겹쳐 본 die로 했으므로 실제보다 좋게 나올 수 있습니다. 확정한 설정을 새로 찍은 die에 쓸 때의 정확도는 확인되지 않았습니다."
            .to_string(),
    ));
    out
}
