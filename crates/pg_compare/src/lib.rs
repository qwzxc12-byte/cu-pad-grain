//! 조건 비교: 이미지별 결과를 조건·비교 묶음으로 모아 신뢰구간, 기준 대비 차이, 접합면 지표, 경고, 설명 문장을 만든다.
//!
//! 외부 crate 없이 표준 라이브러리와 이 작업 공간의 `pg_base`(JSON)·`pg_stats`(통계)만 쓴다. 영상 crate에는
//! 기대지 않는다. 분석 흐름이 이미지마다 낸 수치를 [`DieResult`](pad 하나)와 [`PairResult`](접합 쌍의 접합면
//! 지표 재료)로 받는다.
//!
//! # 계산 규칙(docs/SPEC.md "결정", "접합면 지표")
//! - **비교 묶음**은 CASE와 pad 위치(단독, 위, 아래)가 같은 결과의 모임이다. 다른 CASE끼리는 비교하지 않는다.
//! - **관측 단위는 die(이미지 한 장)**다. 조건 평균은 die마다 같은 무게를 준 평균이고, 95% t 신뢰구간,
//!   상대 정확도(반폭/평균)를 낸다. 상대 정확도가 10%를 넘으면 die를 더 넣으라고 알린다. 이미지가 1장이면
//!   신뢰구간을 내지 않는다.
//! - **기준 대비 차이**는 `조건 평균 - 기준 평균`(nm)과 95% Welch 신뢰구간이다. 변화율(%)은 참고 수치다.
//! - **기준 조건**: 전체 기준이 묶음에 없으면 그 묶음의 기준을 따로 골라야 한다([`ReferenceState`]).
//! - **제외한 이미지**는 계산에서 빠지고 목록에는 사유와 함께 남는다. 미산출 값(`None`)도 계산에서 빠진다.
//! - **접합면 지표**(CASE별, 접합 쌍만): BIF = 다리 길이 합 / 겹침 길이 합, GPD = 평균 깊이 / max(위·아래
//!   평균 ECD). 둘 다 die 단위 잭나이프 신뢰구간(유효 die 3개 미만이면 없음). 정확도를 확인하지 않은 값이다.
//! - **결정적 결과**: 같은 입력이면 이미지를 넣은 순서와 상관없이 비트까지 같은 값이 나온다. 조건 안의
//!   이미지는 이미지 id 순으로 정렬해 계산하고, 묶음은 `BTreeMap`으로 모은다. 조건의 순서만 호출자가 준
//!   [`CompareOptions::condition_order`]를 따른다(없으면 이름순).
//! - **잘못된 입력**(NaN·무한대, 0 이하 길이, 빈 이름, 겹친 id, 너무 많은 항목)에는 panic하지 않고
//!   [`CompareError`]를 돌려준다.
//!
//! # 쓰는 법
//! ```
//! use pg_compare::{Case, CompareOptions, DieResult, Position, compare};
//!
//! let mut dies = Vec::new();
//! for (cond, values) in [("A", [400.0, 410.0, 395.0]), ("B", [440.0, 452.0, 447.0])] {
//!     for (i, v) in values.iter().enumerate() {
//!         let mut d = DieResult::new(format!("{cond}_{i}"), cond, Case::One, Position::Single, 5.0);
//!         d.intercepts.combined_nm = Some(*v);
//!         dies.push(d);
//!     }
//! }
//! let options = CompareOptions { reference: Some("A".into()), ..CompareOptions::default() };
//! let report = compare(&dies, &[], &options).unwrap();
//! let cmp = &report.groups[0].comparisons[0];
//! assert_eq!(cmp.condition, "B");
//! assert!(cmp.combined.diff.unwrap() > 0.0);
//! assert!(cmp.sentences[0].text.starts_with("조건 B의 평균 절편 길이는 기준 A보다"));
//! let json = report.to_json().to_json();
//! assert!(json.contains("\"comparisons\""));
//! ```
//!
//! # 숫자 표시
//! 화면·HTML·Excel·문장은 [`format`]의 같은 함수를 쓴다. JSON의 수치는 `{"value": 원값, "text": "표시",
//! "unit": "nm"}` 꼴로 원값과 표시 글자를 함께 낸다.

mod bond;
mod checks;
mod error;
pub mod format;
mod group;
mod manual;
mod model;
mod reference;
mod sentence;
mod stat;

use std::collections::BTreeSet;

use pg_base::{Obj, Value};

pub use crate::bond::{
    BondComparison, BondCondition, BondDiff, BondReport, BondStat, BondStatus, LineCounts, PairRow,
};
pub use crate::checks::{Checks, ConditionCounts, Level, Notice, PixelFlag};
pub use crate::error::CompareError;
pub use crate::group::{Comparison, ConditionSummary, GroupReport, ImageRow};
pub use crate::manual::{
    MANUAL_LOW_CROSSINGS, ManualImage, ManualReport, ManualRow, ManualSide, manual_check,
    manual_check_with, verdict_code,
};
pub use crate::model::{
    BondLineSource, Case, CompareOptions, DieMarks, DieResult, GroupKey, Intercepts, MAX_COUNT,
    MAX_ID_BYTES, MAX_ITEMS, MAX_NAME_BYTES, MAX_REASON_BYTES, PairResult, Position,
};
pub use crate::reference::{ReferenceInfo, ReferenceState};
pub use crate::sentence::{NOT_VERIFIED, Sentence, sentences_json};
pub use crate::stat::{Diff, Interval, Stat, StatStatus, diff_display};
pub use pg_stats::{MANUAL_START_IMAGES, ManualCriteria, ManualVerdict};

/// 조건 비교 전체 결과.
#[derive(Debug, Clone, PartialEq)]
pub struct CompareReport {
    /// 쓴 비교 설정.
    pub options: CompareOptions,
    /// 전체 조건 순서(호출자가 준 순서, 나머지는 이름순).
    pub conditions: Vec<String>,
    /// grain size 비교 묶음(CASE 1 → CASE 2, 단독 → 위 → 아래 순).
    pub groups: Vec<GroupReport>,
    /// 접합면 지표(CASE 순, 접합 쌍이 있는 CASE만).
    pub bond: Vec<BondReport>,
    /// 검사 결과.
    pub checks: Checks,
    /// 알림(경고·안내).
    pub notices: Vec<Notice>,
}

/// 전체 조건 순서: `given`에 있는 조건을 그 순서로(겹치면 처음 것만), 나머지는 이름순.
fn ordered_conditions(dies: &[DieResult], pairs: &[PairResult], given: &[String]) -> Vec<String> {
    let present: BTreeSet<&str> = dies
        .iter()
        .map(|d| d.condition.as_str())
        .chain(pairs.iter().map(|p| p.condition.as_str()))
        .collect();
    let mut out = Vec::with_capacity(present.len());
    let mut seen: BTreeSet<&str> = BTreeSet::new();
    for c in given {
        if present.contains(c.as_str()) && seen.insert(c.as_str()) {
            out.push(c.clone());
        }
    }
    for c in &present {
        if !seen.contains(c) {
            out.push((*c).to_string());
        }
    }
    out
}

/// 이미지별 결과와 접합 쌍 결과로 조건 비교를 한다.
///
/// - 받는 값: pad별 결과 `dies`(접합 쌍은 위·아래 두 개), 접합면 지표 재료 `pairs`, 비교 설정 `options`.
/// - 돌려주는 값: 비교 묶음별 조건 요약·기준 대비 차이, CASE별 접합면 지표, 검사 결과, 알림, 설명 문장.
/// - 오류: 입력 값이 잘못됐으면(NaN·무한대, 0 이하 길이·픽셀 크기, 빈 이름, 같은 이미지·pad 위치가 두 번,
///   같은 이미지가 다른 조건·CASE로 들어옴, 항목이 [`MAX_ITEMS`]개를 넘음) [`CompareError`].
pub fn compare(
    dies: &[DieResult],
    pairs: &[PairResult],
    options: &CompareOptions,
) -> Result<CompareReport, CompareError> {
    model::validate_options(options)?;
    model::validate_dies(dies)?;
    model::validate_pairs(pairs)?;
    model::validate_consistency(dies, pairs)?;
    let conditions = ordered_conditions(dies, pairs, &options.condition_order);
    let groups = group::build_groups(dies, &conditions, options)?;
    let bond = bond::build_bond(pairs, &conditions, options)?;
    let (checks, notices) = checks::build_checks(dies, pairs, &groups, &bond, &conditions, options);
    Ok(CompareReport {
        options: options.clone(),
        conditions,
        groups,
        bond,
        checks,
        notices,
    })
}

impl CompareReport {
    /// 전체 결과를 JSON으로 낸다(화면과 보고서가 쓴다). 키 이름은 영문, 문장은 한국어다.
    ///
    /// 맨 위 키: `options`, `format_rules`, `conditions`, `groups`, `bond`, `checks`, `notices`.
    pub fn to_json(&self) -> Value {
        let o = &self.options;
        let pairs_json = |v: Vec<Value>| Value::Arr(v);
        let options = Obj::new()
            .put("conf", o.conf)
            .put("rel_precision_limit", o.rel_precision_limit)
            .put("pixel_tolerance", o.pixel_tolerance)
            .put("reference", o.reference.as_deref())
            .put(
                "group_references",
                pairs_json(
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
                pairs_json(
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
            .put(
                "accepted_pixel_nm",
                pairs_json(
                    o.accepted_pixel_nm
                        .iter()
                        .map(|(k, v)| {
                            Obj::new()
                                .put("case", k.code())
                                .put("pixel_nm", format::shown(format::Unit::Nm, *v).to_json())
                                .build()
                        })
                        .collect(),
                ),
            )
            .build();
        Obj::new()
            .put("options", options)
            .put("format_rules", format::rules_json())
            .put(
                "conditions",
                Value::Arr(
                    self.conditions
                        .iter()
                        .map(|c| Value::from(c.as_str()))
                        .collect(),
                ),
            )
            .put(
                "groups",
                Value::Arr(self.groups.iter().map(GroupReport::to_json).collect()),
            )
            .put(
                "bond",
                Value::Arr(self.bond.iter().map(BondReport::to_json).collect()),
            )
            .put("checks", self.checks.to_json())
            .put(
                "notices",
                Value::Arr(self.notices.iter().map(Notice::to_json).collect()),
            )
            .build()
    }
}
