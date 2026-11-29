//! 검사와 알림: 픽셀 크기 차이, 다른 CASE 섞임, 1장짜리 조건, 수동 수정·제외 장수.
//!
//! docs/SPEC.md "결정"의 '합격 때와 픽셀 크기가 다른 이미지는 경고하고 원본 픽셀 그대로 분석한다':
//! 픽셀 크기가 같은 비교 묶음의 중앙값이나 합격 설정의 픽셀 크기와 정한 비율(기본 5%) 이상 다르면 표시한다.
//! 합격 설정이 없는 CASE는 묶음 안에서만 비교한다. 표시는 계산에 들어간 이미지에만 한다.

use std::collections::{BTreeMap, BTreeSet};

use pg_base::{Obj, Value};

use crate::bond::{BondReport, BondStatus};
use crate::format::{Unit, condition_label, conf_label, shown, text, with_unit};
use crate::group::GroupReport;
use crate::model::{BondLineSource, Case, CompareOptions, DieResult, PairResult, Position};
use crate::reference::{ReferenceInfo, ReferenceState};
use crate::stat::StatStatus;

/// 알림의 무게.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Level {
    /// 확인이 필요한 경고.
    Warning,
    /// 참고 안내.
    Info,
}

impl Level {
    /// JSON에 쓰는 영문 코드.
    pub fn code(self) -> &'static str {
        match self {
            Level::Warning => "warning",
            Level::Info => "info",
        }
    }
}

/// 화면 위쪽에 모아 보이는 알림 하나.
#[derive(Debug, Clone, PartialEq)]
pub struct Notice {
    /// 알림 종류(영문). `mixed_cases`, `no_accepted_pixel`, `reference_needed`,
    /// `reference_choice_ignored`, `single_image`, `no_data`, `low_precision`, `missing_values`,
    /// `pixel_vs_group`, `pixel_vs_accepted`, `bond_reference_needed`, `bond_line_manual`,
    /// `gpd_not_computed`, `manual_edits`, `excluded_images`.
    pub code: &'static str,
    /// 무게.
    pub level: Level,
    /// 관련 CASE.
    pub case: Option<Case>,
    /// 관련 pad 위치.
    pub position: Option<Position>,
    /// 관련 조건.
    pub condition: Option<String>,
    /// 관련 이미지 id(이미지 id 순).
    pub image_ids: Vec<String>,
    /// 한국어 안내 문장.
    pub message: String,
}

/// 픽셀 크기가 기준과 다른 이미지 하나.
#[derive(Debug, Clone, PartialEq)]
pub struct PixelFlag {
    /// CASE.
    pub case: Case,
    /// pad 위치.
    pub position: Position,
    /// 조건.
    pub condition: String,
    /// 이미지 id.
    pub image_id: String,
    /// 이미지의 픽셀 크기(nm/px).
    pub pixel_size_nm: f64,
    /// 견준 픽셀 크기(묶음 중앙값 또는 합격 설정, nm/px).
    pub base_nm: f64,
    /// 상대 차이 `픽셀 크기 / 견준 값 - 1`.
    pub rel_diff: f64,
}

/// (CASE, 조건)별 장수. 같은 이미지(위·아래 pad와 접합 쌍)는 한 장으로 센다.
#[derive(Debug, Clone, PartialEq)]
pub struct ConditionCounts {
    /// CASE.
    pub case: Case,
    /// 조건.
    pub condition: String,
    /// 이미지 수(제외 포함).
    pub n_images: usize,
    /// 제외한 이미지 수.
    pub n_excluded: usize,
    /// 계산에 들어간 이미지 가운데 수동 수정('pad 영역 수동 수정' 또는 '접합선 수동 지정') 이미지 수.
    pub n_manual_edit: usize,
    /// 묶음 중앙값과 픽셀 크기가 다른 이미지 수.
    pub n_pixel_vs_group: usize,
    /// 합격 설정과 픽셀 크기가 다른 이미지 수.
    pub n_pixel_vs_accepted: usize,
}

/// 검사 결과.
#[derive(Debug, Clone, PartialEq)]
pub struct Checks {
    /// CASE별 이미지 수(이미지 id 기준).
    pub case_counts: Vec<(Case, usize)>,
    /// 다른 CASE의 이미지가 섞여 올라왔는지.
    pub mixed_cases: bool,
    /// 픽셀 크기 허용 비율.
    pub pixel_tolerance: f64,
    /// 묶음 중앙값과 다른 이미지.
    pub pixel_vs_group: Vec<PixelFlag>,
    /// 합격 설정과 다른 이미지.
    pub pixel_vs_accepted: Vec<PixelFlag>,
    /// (CASE, 조건)별 장수.
    pub condition_counts: Vec<ConditionCounts>,
}

fn notice(
    code: &'static str,
    level: Level,
    case: Option<Case>,
    position: Option<Position>,
    condition: Option<&str>,
    image_ids: Vec<String>,
    message: String,
) -> Notice {
    Notice {
        code,
        level,
        case,
        position,
        condition: condition.map(str::to_string),
        image_ids,
        message,
    }
}

fn reference_notices(
    out: &mut Vec<Notice>,
    code: &'static str,
    label: &str,
    case: Case,
    position: Option<Position>,
    r: &ReferenceInfo,
) {
    if r.state == ReferenceState::NeedsChoice {
        let msg = match r.global.as_deref() {
            Some(g) => format!(
                "{label} 묶음에는 전체 기준 조건({g})이 없습니다. 이 묶음의 기준을 따로 골라 주세요."
            ),
            None => format!("{label} 묶음의 기준 조건을 골라 주세요."),
        };
        out.push(notice(
            code,
            Level::Warning,
            Some(case),
            position,
            None,
            Vec::new(),
            msg,
        ));
    }
    if let Some(x) = r.ignored_choice.as_deref() {
        out.push(notice(
            "reference_choice_ignored",
            Level::Warning,
            Some(case),
            position,
            Some(x),
            Vec::new(),
            format!("{label} 묶음의 기준으로 고른 조건({x})이 이 묶음에 없어 쓰지 않았습니다."),
        ));
    }
}

/// 검사와 알림을 만든다.
pub(crate) fn build_checks(
    dies: &[DieResult],
    pairs: &[PairResult],
    groups: &[GroupReport],
    bond: &[BondReport],
    conditions: &[String],
    o: &CompareOptions,
) -> (Checks, Vec<Notice>) {
    let mut notices = Vec::new();
    let tol_label = conf_label(o.pixel_tolerance);

    // CASE별 이미지 수.
    let mut per_case: BTreeMap<Case, BTreeSet<&str>> = BTreeMap::new();
    for d in dies {
        per_case.entry(d.case).or_default().insert(&d.image_id);
    }
    for p in pairs {
        per_case.entry(p.case).or_default().insert(&p.image_id);
    }
    let case_counts: Vec<(Case, usize)> = per_case.iter().map(|(c, s)| (*c, s.len())).collect();
    let mixed_cases = case_counts.len() > 1;
    if mixed_cases {
        let parts: Vec<String> = case_counts
            .iter()
            .map(|(c, n)| format!("{} {n}장", c.label()))
            .collect();
        notices.push(notice(
            "mixed_cases",
            Level::Warning,
            None,
            None,
            None,
            Vec::new(),
            format!(
                "서로 다른 CASE의 이미지가 섞여 올라왔습니다({}). 조건 비교는 CASE별로 따로 하고, 다른 CASE끼리는 비교하지 않습니다.",
                parts.join(", ")
            ),
        ));
    }
    for &(case, _) in &case_counts {
        if o.accepted_pixel(case).is_none() && groups.iter().any(|g| g.key.case == case) {
            notices.push(notice(
                "no_accepted_pixel",
                Level::Info,
                Some(case),
                None,
                None,
                Vec::new(),
                format!(
                    "{}에는 합격 설정의 픽셀 크기가 없어 같은 비교 묶음 안에서만 픽셀 크기를 비교했습니다.",
                    case.label()
                ),
            ));
        }
    }

    // 묶음별 검사.
    let mut pixel_vs_group = Vec::new();
    let mut pixel_vs_accepted = Vec::new();
    let mut flagged_group: BTreeSet<(Case, &str)> = BTreeSet::new();
    let mut flagged_acc: BTreeSet<(Case, &str)> = BTreeSet::new();
    for g in groups {
        let (case, pos) = (g.key.case, g.key.position);
        let label = g.key.label();
        reference_notices(
            &mut notices,
            "reference_needed",
            &label,
            case,
            Some(pos),
            &g.reference,
        );
        for c in &g.conditions {
            let cond = Some(c.condition.as_str());
            let ids = |f: &dyn Fn(&crate::group::ImageRow) -> bool| -> Vec<String> {
                c.images
                    .iter()
                    .filter(|r| f(r))
                    .map(|r| r.image_id.clone())
                    .collect()
            };
            match c.combined.status {
                StatStatus::SingleImage => notices.push(notice(
                    "single_image",
                    Level::Info,
                    Some(case),
                    Some(pos),
                    cond,
                    ids(&|r| r.included && r.intercepts.combined_nm.is_some()),
                    format!(
                        "{label} 묶음의 {}에는 이미지가 1장뿐이라 신뢰구간을 낼 수 없습니다. 개별 측정값을 보여 줍니다.",
                        condition_label(&c.condition)
                    ),
                )),
                StatStatus::NoData => notices.push(notice(
                    "no_data",
                    Level::Warning,
                    Some(case),
                    Some(pos),
                    cond,
                    Vec::new(),
                    format!(
                        "{label} 묶음의 {}에는 평균 절편 길이를 낸 이미지가 없습니다.",
                        condition_label(&c.condition)
                    ),
                )),
                StatStatus::LowPrecision => {
                    let p = c
                        .combined
                        .rel_precision
                        .map(|p| with_unit(&text(Unit::Percent, p), Unit::Percent))
                        .unwrap_or_default();
                    notices.push(notice(
                        "low_precision",
                        Level::Warning,
                        Some(case),
                        Some(pos),
                        cond,
                        Vec::new(),
                        format!(
                            "{label} 묶음에서 {}의 상대 정확도가 {p}로 {}를 넘습니다. die를 더 찍어 넣어 주세요.",
                            condition_label(&c.condition),
                            conf_label(o.rel_precision_limit)
                        ),
                    ));
                }
                StatStatus::Ok => {}
            }
            if c.n_missing > 0 {
                notices.push(notice(
                    "missing_values",
                    Level::Info,
                    Some(case),
                    Some(pos),
                    cond,
                    ids(&|r| r.included && r.intercepts.combined_nm.is_none()),
                    format!(
                        "{label} 묶음의 {}에서 평균 절편 길이를 내지 못한(미산출) 이미지 {}장은 계산에서 뺐습니다.",
                        condition_label(&c.condition), c.n_missing
                    ),
                ));
            }
            let base = |b: Option<f64>| b.map(|v| with_unit(&text(Unit::Nm, v), Unit::Nm));
            for r in &c.images {
                if r.pixel_flag_group
                    && let (Some(b), Some(d)) = (g.pixel_median_nm, r.pixel_vs_group)
                {
                    flagged_group.insert((case, &r.image_id));
                    pixel_vs_group.push(PixelFlag {
                        case,
                        position: pos,
                        condition: c.condition.clone(),
                        image_id: r.image_id.clone(),
                        pixel_size_nm: r.pixel_size_nm,
                        base_nm: b,
                        rel_diff: d,
                    });
                }
                if r.pixel_flag_accepted
                    && let (Some(b), Some(d)) = (g.accepted_pixel_nm, r.pixel_vs_accepted)
                {
                    flagged_acc.insert((case, &r.image_id));
                    pixel_vs_accepted.push(PixelFlag {
                        case,
                        position: pos,
                        condition: c.condition.clone(),
                        image_id: r.image_id.clone(),
                        pixel_size_nm: r.pixel_size_nm,
                        base_nm: b,
                        rel_diff: d,
                    });
                }
            }
            if c.n_pixel_vs_group > 0 {
                notices.push(notice(
                    "pixel_vs_group",
                    Level::Warning,
                    Some(case),
                    Some(pos),
                    cond,
                    ids(&|r| r.pixel_flag_group),
                    format!(
                        "{label} 묶음의 {}에서 픽셀 크기가 묶음 중앙값({})과 {tol_label} 이상 다른 이미지가 {}장 있습니다. 원본 픽셀 그대로 분석했습니다. 그대로 쓰거나 '배율 다름' 사유로 비교에서 뺄 수 있습니다.",
                        condition_label(&c.condition),
                        base(g.pixel_median_nm).unwrap_or_default(),
                        c.n_pixel_vs_group
                    ),
                ));
            }
            if c.n_pixel_vs_accepted > 0 {
                notices.push(notice(
                    "pixel_vs_accepted",
                    Level::Warning,
                    Some(case),
                    Some(pos),
                    cond,
                    ids(&|r| r.pixel_flag_accepted),
                    format!(
                        "{label} 묶음의 {}에서 픽셀 크기가 합격 설정({})과 {tol_label} 이상 다른 이미지가 {}장 있습니다. 합격 설정이 이 배율에서는 맞지 않을 수 있습니다.",
                        condition_label(&c.condition),
                        base(g.accepted_pixel_nm).unwrap_or_default(),
                        c.n_pixel_vs_accepted
                    ),
                ));
            }
        }
    }

    // 접합면 지표.
    for b in bond {
        let label = format!("{} 접합 쌍", b.case.label());
        reference_notices(
            &mut notices,
            "bond_reference_needed",
            &label,
            b.case,
            None,
            &b.reference,
        );
        for c in &b.conditions {
            if c.line_counts.candidate > 0 {
                notices.push(notice(
                    "bond_line_unreviewed",
                    Level::Warning,
                    Some(b.case),
                    None,
                    Some(&c.condition),
                    c.unreviewed_ids().iter().map(|id| id.to_string()).collect(),
                    format!(
                        "{label}의 {}에서 접합선을 확인하지 않은 이미지가 {}/{}장 있습니다. BIF·GPD는 그 후보 선으로 계산했습니다.",
                        condition_label(&c.condition),
                        c.line_counts.candidate,
                        c.line_counts.total()
                    ),
                ));
            }
            if c.line_counts.manual > 0 {
                let ids: Vec<String> = c
                    .images
                    .iter()
                    .filter(|r| r.included && r.bond_line == BondLineSource::Manual)
                    .map(|r| r.image_id.clone())
                    .collect();
                let candidate = match c.line_counts.candidate {
                    0 => String::new(),
                    n => format!(", 확인 안 한 후보 {n}장"),
                };
                notices.push(notice(
                    "bond_line_manual",
                    Level::Info,
                    Some(b.case),
                    None,
                    Some(&c.condition),
                    ids,
                    format!(
                        "{label}의 {}에서 접합선을 수동으로 지정한 이미지가 {}장 있습니다(자동 {}장, 확인 {}장{candidate}). BIF·GPD는 그 선으로 계산했습니다.",
                        condition_label(&c.condition), c.line_counts.manual, c.line_counts.auto, c.line_counts.confirmed
                    ),
                ));
            }
            if c.gpd.estimate.is_none() && c.gpd.status != BondStatus::NoDies {
                notices.push(notice(
                    "gpd_not_computed",
                    Level::Info,
                    Some(b.case),
                    None,
                    Some(&c.condition),
                    Vec::new(),
                    format!(
                        "{label}의 {}에서는 GPD를 낼 수 없어 미산출로 표시합니다.",
                        condition_label(&c.condition)
                    ),
                ));
            }
        }
    }

    // (CASE, 조건)별 장수.
    let rank: BTreeMap<&str, usize> = conditions
        .iter()
        .enumerate()
        .map(|(i, c)| (c.as_str(), i))
        .collect();
    #[derive(Default)]
    struct Acc<'a> {
        all: BTreeSet<&'a str>,
        excluded: BTreeSet<&'a str>,
        edited: BTreeSet<&'a str>,
    }
    let mut acc: BTreeMap<(Case, usize), (&str, Acc)> = BTreeMap::new();
    for d in dies {
        let r = rank
            .get(d.condition.as_str())
            .copied()
            .unwrap_or(usize::MAX);
        let e = &mut acc
            .entry((d.case, r))
            .or_insert_with(|| (d.condition.as_str(), Acc::default()))
            .1;
        e.all.insert(&d.image_id);
        if !d.is_included() {
            e.excluded.insert(&d.image_id);
        }
        if d.is_included() && d.marks.is_manual_edit() {
            e.edited.insert(&d.image_id);
        }
    }
    for p in pairs {
        let r = rank
            .get(p.condition.as_str())
            .copied()
            .unwrap_or(usize::MAX);
        let e = &mut acc
            .entry((p.case, r))
            .or_insert_with(|| (p.condition.as_str(), Acc::default()))
            .1;
        e.all.insert(&p.image_id);
        if !p.is_included() {
            e.excluded.insert(&p.image_id);
        }
        if p.is_included() && p.bond_line == BondLineSource::Manual {
            e.edited.insert(&p.image_id);
        }
    }
    let mut condition_counts = Vec::with_capacity(acc.len());
    for ((case, _), (name, a)) in &acc {
        let count_flagged = |set: &BTreeSet<(Case, &str)>| {
            a.all
                .iter()
                .filter(|id| set.contains(&(*case, **id)))
                .count()
        };
        let cc = ConditionCounts {
            case: *case,
            condition: name.to_string(),
            n_images: a.all.len(),
            n_excluded: a.excluded.len(),
            n_manual_edit: a.edited.len(),
            n_pixel_vs_group: count_flagged(&flagged_group),
            n_pixel_vs_accepted: count_flagged(&flagged_acc),
        };
        if cc.n_manual_edit > 0 {
            notices.push(notice(
                "manual_edits",
                Level::Info,
                Some(*case),
                None,
                Some(name),
                a.edited.iter().map(|s| s.to_string()).collect(),
                format!(
                    "{}의 {}에서 pad 영역이나 접합선을 수동으로 고친 이미지는 {}장입니다(전체 {}장).",
                    case.label(),
                    condition_label(name),
                    cc.n_manual_edit,
                    cc.n_images
                ),
            ));
        }
        if cc.n_excluded > 0 {
            notices.push(notice(
                "excluded_images",
                Level::Info,
                Some(*case),
                None,
                Some(name),
                a.excluded.iter().map(|s| s.to_string()).collect(),
                format!(
                    "{}의 {}에서 비교에서 뺀 이미지는 {}장입니다(전체 {}장). 뺀 이미지는 목록에 사유와 함께 남습니다.",
                    case.label(),
                    condition_label(name),
                    cc.n_excluded,
                    cc.n_images
                ),
            ));
        }
        condition_counts.push(cc);
    }
    (
        Checks {
            case_counts,
            mixed_cases,
            pixel_tolerance: o.pixel_tolerance,
            pixel_vs_group,
            pixel_vs_accepted,
            condition_counts,
        },
        notices,
    )
}

// ---------------------------------------------------------------------------
// JSON
// ---------------------------------------------------------------------------

impl Notice {
    /// JSON으로 낸다.
    pub fn to_json(&self) -> Value {
        Obj::new()
            .put("code", self.code)
            .put("level", self.level.code())
            .put("case", self.case.map(Case::code))
            .put("position", self.position.map(Position::code))
            .put("condition", self.condition.as_deref())
            .put(
                "image_ids",
                Value::Arr(
                    self.image_ids
                        .iter()
                        .map(|s| Value::from(s.as_str()))
                        .collect(),
                ),
            )
            .put("message", self.message.as_str())
            .build()
    }
}

impl PixelFlag {
    /// JSON으로 낸다.
    pub fn to_json(&self) -> Value {
        Obj::new()
            .put("case", self.case.code())
            .put("position", self.position.code())
            .put("condition", self.condition.as_str())
            .put("image_id", self.image_id.as_str())
            .put(
                "pixel_size_nm",
                shown(Unit::Nm, self.pixel_size_nm).to_json(),
            )
            .put("base_nm", shown(Unit::Nm, self.base_nm).to_json())
            .put("rel_diff", shown(Unit::Percent, self.rel_diff).to_json())
            .build()
    }
}

impl ConditionCounts {
    /// JSON으로 낸다.
    pub fn to_json(&self) -> Value {
        Obj::new()
            .put("case", self.case.code())
            .put("condition", self.condition.as_str())
            .put("n_images", self.n_images)
            .put("n_excluded", self.n_excluded)
            .put("n_manual_edit", self.n_manual_edit)
            .put("n_pixel_vs_group", self.n_pixel_vs_group)
            .put("n_pixel_vs_accepted", self.n_pixel_vs_accepted)
            .build()
    }
}

impl Checks {
    /// JSON으로 낸다.
    pub fn to_json(&self) -> Value {
        Obj::new()
            .put(
                "case_counts",
                Value::Arr(
                    self.case_counts
                        .iter()
                        .map(|(c, n)| Obj::new().put("case", c.code()).put("n_images", *n).build())
                        .collect(),
                ),
            )
            .put("mixed_cases", self.mixed_cases)
            .put(
                "pixel_tolerance",
                shown(Unit::Percent, self.pixel_tolerance).to_json(),
            )
            .put(
                "pixel_vs_group",
                Value::Arr(self.pixel_vs_group.iter().map(PixelFlag::to_json).collect()),
            )
            .put(
                "pixel_vs_accepted",
                Value::Arr(
                    self.pixel_vs_accepted
                        .iter()
                        .map(PixelFlag::to_json)
                        .collect(),
                ),
            )
            .put(
                "condition_counts",
                Value::Arr(
                    self.condition_counts
                        .iter()
                        .map(ConditionCounts::to_json)
                        .collect(),
                ),
            )
            .build()
    }
}
