//! 수동 비교 판정: 같은 시험선에서 잰 자동·수동 평균 절편 길이로 정확도 합격을 판정한다.
//!
//! docs/SPEC.md "결정"의 '정확도 합격은 조건 사이의 차이를 제대로 보여 주는지로 판단한다':
//! 이미지마다 `자동 / 수동` 비를 내고, 두 조건의 평균 비 차이에 대한 90% 신뢰구간 전체가 ±0.10 안이면 합격이다.
//! 계산은 pg_stats의 `manual_compare_with`가 하고, 여기서는 이미지별 표, 교차점 수 표시, 조건 차이 추정,
//! 설명 문장을 더한다.

use std::collections::BTreeSet;

use pg_base::{Obj, Value};
use pg_stats::{ManualCriteria, ManualVerdict, intercept_ratios, manual_compare_with};

use crate::error::CompareError;
use crate::format::{Unit, shown};
use crate::model::{MAX_COUNT, MAX_ID_BYTES, MAX_ITEMS, MAX_NAME_BYTES};
use crate::sentence::{self, Sentence, sentences_json};
use crate::stat::{Diff, Interval, diff_json};

/// 교차점이 이 수 이하인 이미지를 표시한다(계획서: 이미지마다 교차점이 50개 넘게 나오도록 시험선을 잡는다).
pub const MANUAL_LOW_CROSSINGS: u64 = 50;

/// 수동 비교에 넣는 이미지 한 장.
#[derive(Debug, Clone, PartialEq)]
pub struct ManualImage {
    /// 이미지 id.
    pub image_id: String,
    /// 같은 시험선에서 프로그램이 낸 평균 절편 길이(nm).
    pub auto_nm: f64,
    /// 사용자가 눌러 센 평균 절편 길이(nm).
    pub manual_nm: f64,
    /// 사용자가 센 교차점 수.
    pub crossings: u64,
}

/// 수동 비교 이미지별 행.
#[derive(Debug, Clone, PartialEq)]
pub struct ManualRow {
    /// 이미지 id.
    pub image_id: String,
    /// 자동 평균 절편 길이(nm).
    pub auto_nm: f64,
    /// 수동 평균 절편 길이(nm).
    pub manual_nm: f64,
    /// 교차점 수.
    pub crossings: u64,
    /// 자동 / 수동 비.
    pub ratio: f64,
    /// 교차점이 50개 이하인지.
    pub low_crossings: bool,
}

/// 한 조건의 수동 비교 요약.
#[derive(Debug, Clone, PartialEq)]
pub struct ManualSide {
    /// 조건 이름.
    pub condition: String,
    /// 이미지별 행(이미지 id 순).
    pub images: Vec<ManualRow>,
    /// 이미지 수.
    pub n: usize,
    /// 평균 비.
    pub mean_ratio: Option<f64>,
    /// 비의 표본 표준편차.
    pub sd: Option<f64>,
    /// 비의 변동계수(0.04 = 4%).
    pub cv: Option<f64>,
    /// 변동계수가 4%보다 큰지. 이미지가 2장 미만이면 `None`.
    pub scattered: Option<bool>,
    /// 크게 흩어졌고 아직 8장보다 적어 이미지를 늘려야 하는지.
    pub needs_more_images: bool,
    /// 교차점이 50개 이하인 이미지 수.
    pub n_low_crossings: usize,
}

/// 수동 비교 판정 결과.
#[derive(Debug, Clone, PartialEq)]
pub struct ManualReport {
    /// 판정 문턱값.
    pub criteria: ManualCriteria,
    /// 조건 차이 추정의 신뢰수준.
    pub conf: f64,
    /// 조건 A.
    pub a: ManualSide,
    /// 조건 B.
    pub b: ManualSide,
    /// 평균 비의 차(A - B). 0.08 = 8%p.
    pub ratio_diff: Option<f64>,
    /// 평균 비 차이의 90% Welch 신뢰구간.
    pub ratio_ci: Option<Interval>,
    /// 합격 여부.
    pub verdict: ManualVerdict,
    /// 두 조건에 공통인 치우침 `(A 평균 비 + B 평균 비)/2 - 1`.
    pub common_bias: Option<f64>,
    /// 수동 평균 절편 길이로 추정한 조건 차이(A - B, nm). `Diff`의 기준(ref) 쪽이 B, 비교(cond) 쪽이 A다.
    pub manual_diff: Diff,
    /// 자동 평균 절편 길이로 추정한 조건 차이(A - B, nm).
    pub auto_diff: Diff,
    /// 설명 문장.
    pub sentences: Vec<Sentence>,
}

/// 합격 판정 결과의 영문 코드.
pub fn verdict_code(v: ManualVerdict) -> &'static str {
    match v {
        ManualVerdict::Pass => "pass",
        ManualVerdict::Fail => "fail",
        ManualVerdict::Undetermined => "undetermined",
    }
}

fn bad(item: &str, field: &'static str, reason: &'static str) -> CompareError {
    CompareError::InvalidInput {
        item: item.to_string(),
        field,
        reason,
    }
}

fn check_side(name: &str, images: &[ManualImage]) -> Result<(), CompareError> {
    if name.trim().is_empty() || name.len() > MAX_NAME_BYTES {
        return Err(bad(
            "수동 비교",
            "condition",
            "조건 이름이 비어 있거나 너무 깁니다.",
        ));
    }
    if images.len() > MAX_ITEMS {
        return Err(CompareError::TooMany {
            what: "수동 비교 이미지",
            count: images.len(),
            limit: MAX_ITEMS,
        });
    }
    let mut seen = BTreeSet::new();
    for im in images {
        let item = "수동 비교 이미지";
        if im.image_id.trim().is_empty() || im.image_id.len() > MAX_ID_BYTES {
            return Err(bad(
                item,
                "image_id",
                "이미지 id가 비어 있거나 너무 깁니다.",
            ));
        }
        for (field, v) in [("auto_nm", im.auto_nm), ("manual_nm", im.manual_nm)] {
            if !v.is_finite() {
                return Err(bad(item, field, "숫자가 아니거나 무한대입니다."));
            }
            if v <= 0.0 {
                return Err(bad(item, field, "0보다 커야 합니다."));
            }
        }
        if im.crossings > MAX_COUNT {
            return Err(bad(item, "crossings", "개수가 너무 큽니다."));
        }
        if !seen.insert(im.image_id.as_str()) {
            return Err(CompareError::Duplicate {
                kind: "수동 비교 이미지",
                id: im.image_id.clone(),
            });
        }
    }
    Ok(())
}

fn side_rows(images: &[ManualImage]) -> Result<Vec<ManualRow>, CompareError> {
    let mut sorted: Vec<&ManualImage> = images.iter().collect();
    sorted.sort_by(|x, y| x.image_id.cmp(&y.image_id));
    let auto: Vec<f64> = sorted.iter().map(|m| m.auto_nm).collect();
    let manual: Vec<f64> = sorted.iter().map(|m| m.manual_nm).collect();
    let ratios = intercept_ratios(&auto, &manual).map_err(CompareError::stats("자동/수동 비"))?;
    Ok(sorted
        .iter()
        .zip(ratios)
        .map(|(m, ratio)| ManualRow {
            image_id: m.image_id.clone(),
            auto_nm: m.auto_nm,
            manual_nm: m.manual_nm,
            crossings: m.crossings,
            ratio,
            low_crossings: m.crossings <= MANUAL_LOW_CROSSINGS,
        })
        .collect())
}

/// 수동 비교 판정(기본 문턱값 ±0.10·90%·4%, 조건 차이 추정은 95%).
///
/// - 받는 값: 조건 A의 이름과 이미지들, 조건 B의 이름과 이미지들. 이미지마다 같은 시험선의 자동·수동
///   평균 절편 길이와 교차점 수.
/// - 돌려주는 값: 이미지별 비, 조건별 평균 비·흩어짐, 평균 비 차(A - B)와 90% 신뢰구간, 합격 여부,
///   공통 치우침, 교차점이 50개 이하인 이미지 표시, 수동·자동으로 각각 추정한 조건 차이(A - B), 설명 문장.
/// - 오류: 이름이 비었거나 길이가 0 이하·NaN·무한대이거나 같은 조건 안에 같은 이미지 id가 두 번이면 오류.
///
/// 이미지를 넣은 순서와 상관없이 같은 결과가 나온다(이미지 id 순으로 정렬해 계산한다).
pub fn manual_check(
    cond_a: &str,
    a: &[ManualImage],
    cond_b: &str,
    b: &[ManualImage],
) -> Result<ManualReport, CompareError> {
    manual_check_with(
        cond_a,
        a,
        cond_b,
        b,
        ManualCriteria::default(),
        pg_stats::DEFAULT_CONF,
    )
}

/// 문턱값과 조건 차이 추정의 신뢰수준을 직접 주는 수동 비교 판정. 나머지는 [`manual_check`]와 같다.
pub fn manual_check_with(
    cond_a: &str,
    a: &[ManualImage],
    cond_b: &str,
    b: &[ManualImage],
    criteria: ManualCriteria,
    conf: f64,
) -> Result<ManualReport, CompareError> {
    if !(conf > 0.0 && conf < 1.0) {
        return Err(CompareError::InvalidOption {
            name: "conf",
            reason: "신뢰수준은 0과 1 사이여야 합니다(95%는 0.95).",
        });
    }
    check_side(cond_a, a)?;
    check_side(cond_b, b)?;
    let rows_a = side_rows(a)?;
    let rows_b = side_rows(b)?;
    let ra: Vec<f64> = rows_a.iter().map(|r| r.ratio).collect();
    let rb: Vec<f64> = rows_b.iter().map(|r| r.ratio).collect();
    let mc =
        manual_compare_with(&ra, &rb, criteria).map_err(CompareError::stats("수동 비교 판정"))?;
    let vals =
        |rows: &[ManualRow], f: fn(&ManualRow) -> f64| rows.iter().map(f).collect::<Vec<_>>();
    // Diff는 (비교 - 기준)이므로 기준을 B로 두면 A - B가 된다.
    let manual_diff = Diff::compute(
        &vals(&rows_b, |r| r.manual_nm),
        &vals(&rows_a, |r| r.manual_nm),
        conf,
        "수동 조건 차이",
    )?;
    let auto_diff = Diff::compute(
        &vals(&rows_b, |r| r.auto_nm),
        &vals(&rows_a, |r| r.auto_nm),
        conf,
        "자동 조건 차이",
    )?;
    let side = |name: &str, rows: Vec<ManualRow>, g: &pg_stats::ManualGroup| ManualSide {
        condition: name.to_string(),
        n_low_crossings: rows.iter().filter(|r| r.low_crossings).count(),
        images: rows,
        n: g.n,
        mean_ratio: g.mean_ratio,
        sd: g.sd,
        cv: g.cv,
        scattered: g.scattered,
        needs_more_images: g.needs_more_images(),
    };
    let mut report = ManualReport {
        criteria: mc.criteria,
        conf,
        a: side(cond_a, rows_a, &mc.a),
        b: side(cond_b, rows_b, &mc.b),
        ratio_diff: mc.diff,
        ratio_ci: mc.ci.as_ref().map(|c| Interval {
            lower: c.lower,
            upper: c.upper,
            half_width: c.half_width,
        }),
        verdict: mc.verdict,
        common_bias: mc.common_bias,
        manual_diff,
        auto_diff,
        sentences: Vec::new(),
    };
    report.sentences = sentence::manual(&report);
    Ok(report)
}

impl ManualRow {
    /// JSON으로 낸다.
    pub fn to_json(&self) -> Value {
        Obj::new()
            .put("image_id", self.image_id.as_str())
            .put("auto_nm", shown(Unit::Nm, self.auto_nm).to_json())
            .put("manual_nm", shown(Unit::Nm, self.manual_nm).to_json())
            .put("crossings", self.crossings)
            .put("ratio", shown(Unit::Ratio, self.ratio).to_json())
            .put("low_crossings", self.low_crossings)
            .build()
    }
}

impl ManualSide {
    /// JSON으로 낸다.
    pub fn to_json(&self) -> Value {
        Obj::new()
            .put("condition", self.condition.as_str())
            .put("n", self.n)
            .put(
                "mean_ratio",
                self.mean_ratio.map(|v| shown(Unit::Ratio, v).to_json()),
            )
            .put("sd", self.sd.map(|v| shown(Unit::Ratio, v).to_json()))
            .put("cv", self.cv.map(|v| shown(Unit::Percent, v).to_json()))
            .put("scattered", self.scattered)
            .put("needs_more_images", self.needs_more_images)
            .put("n_low_crossings", self.n_low_crossings)
            .put(
                "images",
                Value::Arr(self.images.iter().map(ManualRow::to_json).collect()),
            )
            .build()
    }
}

impl ManualReport {
    /// JSON으로 낸다.
    pub fn to_json(&self) -> Value {
        Obj::new()
            .put(
                "criteria",
                Obj::new()
                    .put(
                        "diff_limit",
                        shown(Unit::PercentPoint, self.criteria.diff_limit).to_json(),
                    )
                    .put("conf", self.criteria.conf)
                    .put(
                        "cv_limit",
                        shown(Unit::Percent, self.criteria.cv_limit).to_json(),
                    )
                    .put("low_crossings_max", MANUAL_LOW_CROSSINGS)
                    .build(),
            )
            .put("conf", self.conf)
            .put("a", self.a.to_json())
            .put("b", self.b.to_json())
            .put(
                "ratio_diff",
                diff_json(self.ratio_diff, self.ratio_ci.as_ref(), Unit::PercentPoint),
            )
            .put("verdict", verdict_code(self.verdict))
            .put(
                "common_bias",
                self.common_bias.map(|v| shown(Unit::Percent, v).to_json()),
            )
            .put("manual_diff_nm", self.manual_diff.to_json(Unit::Nm))
            .put("auto_diff_nm", self.auto_diff.to_json(Unit::Nm))
            .put("sentences", sentences_json(&self.sentences))
            .build()
    }
}
