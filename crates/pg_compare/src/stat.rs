//! 조건 요약 통계([`Stat`])와 기준 대비 차이([`Diff`]). pg_stats의 `mean_ci`·`welch_diff`를 감싼다.

use pg_base::{Obj, Value};
use pg_stats::{mean_ci, welch_diff};

use crate::error::CompareError;
use crate::format::{Unit, shown, shown_set, texts};

/// 신뢰구간.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Interval {
    /// 하한.
    pub lower: f64,
    /// 상한.
    pub upper: f64,
    /// 반폭(범위로 자르기 전 값. 보고서에는 추정 정밀도로 적는다).
    pub half_width: f64,
}

impl Interval {
    /// 구간이 0을 포함하는지(하한 <= 0 <= 상한).
    pub fn contains_zero(&self) -> bool {
        self.lower <= 0.0 && self.upper >= 0.0
    }
}

/// 조건 요약 통계의 상태.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StatStatus {
    /// 값이 하나도 없다(모두 제외되었거나 미산출).
    NoData,
    /// 값이 1개뿐이라 신뢰구간을 낼 수 없다.
    SingleImage,
    /// 신뢰구간이 있고 상대 정확도가 한계 안이다.
    Ok,
    /// 상대 정확도가 한계(10%)를 넘는다. die를 더 넣어야 한다.
    LowPrecision,
}

impl StatStatus {
    /// JSON에 쓰는 영문 코드.
    pub fn code(self) -> &'static str {
        match self {
            StatStatus::NoData => "no_data",
            StatStatus::SingleImage => "single_image",
            StatStatus::Ok => "ok",
            StatStatus::LowPrecision => "low_precision",
        }
    }
}

/// die마다 같은 무게를 준 조건 평균과 95% t 신뢰구간.
#[derive(Debug, Clone, PartialEq)]
pub struct Stat {
    /// 상태.
    pub status: StatStatus,
    /// 값의 수(die 수).
    pub n: usize,
    /// 평균. 값이 없으면 `None`.
    pub mean: Option<f64>,
    /// 표본 표준편차(분모 n-1). 값이 2개 미만이면 `None`.
    pub sd: Option<f64>,
    /// t 신뢰구간. 값이 2개 미만이면 `None`.
    pub ci: Option<Interval>,
    /// 상대 정확도 = 반폭 / |평균|. 신뢰구간이 없으면 `None`.
    pub rel_precision: Option<f64>,
    /// 상대 정확도가 한계를 넘어 die를 더 넣어야 하는지.
    pub needs_more_dies: bool,
}

impl Stat {
    /// 값들로 요약 통계를 낸다.
    pub(crate) fn compute(
        values: &[f64],
        conf: f64,
        limit: f64,
        context: &'static str,
    ) -> Result<Stat, CompareError> {
        let m = mean_ci(values, conf).map_err(CompareError::stats(context))?;
        let ci = m.ci.as_ref().map(|c| Interval {
            lower: c.lower,
            upper: c.upper,
            half_width: c.half_width,
        });
        let rel_precision = m.ci.as_ref().and_then(|c| c.rel_precision);
        let needs_more_dies = rel_precision.is_some_and(|r| r > limit);
        let status = match (m.mean, &ci) {
            (None, _) => StatStatus::NoData,
            (Some(_), None) => StatStatus::SingleImage,
            (Some(_), Some(_)) if needs_more_dies => StatStatus::LowPrecision,
            (Some(_), Some(_)) => StatStatus::Ok,
        };
        Ok(Stat {
            status,
            n: m.n,
            mean: m.mean,
            sd: m.ci.as_ref().map(|c| c.sd),
            ci,
            rel_precision,
            needs_more_dies,
        })
    }

    /// 평균·하한·상한의 표시 글자(같은 소수 자릿수). 평균이 없으면 `None`.
    pub fn texts(&self, unit: Unit) -> Option<(String, Option<(String, String)>)> {
        let mean = self.mean?;
        match &self.ci {
            Some(ci) => {
                let t = texts(unit, &[mean, ci.lower, ci.upper]);
                let mut it = t.into_iter();
                let m = it.next()?;
                let lo = it.next()?;
                let hi = it.next()?;
                Some((m, Some((lo, hi))))
            }
            None => Some((texts(unit, &[mean]).pop()?, None)),
        }
    }

    /// JSON으로 낸다. `unit`은 평균의 단위.
    pub fn to_json(&self, unit: Unit) -> Value {
        let mut o = Obj::new();
        o.set("status", self.status.code());
        o.set("n", self.n);
        if let Some(mean) = self.mean {
            let (lo, hi, hw) = match &self.ci {
                Some(c) => (c.lower, c.upper, c.half_width),
                None => (mean, mean, 0.0),
            };
            let sd = self.sd.unwrap_or(0.0);
            // 평균·하한·상한·표준편차·반폭을 같은 소수 자릿수로 쓴다.
            let set = shown_set(unit, &[mean, lo, hi, sd, hw]);
            let get = |i: usize| set.get(i).map(|s| s.to_json()).unwrap_or(Value::Null);
            o.set("mean", get(0));
            if self.ci.is_some() {
                o.set("sd", get(3));
                o.set(
                    "ci",
                    Obj::new()
                        .put("lower", get(1))
                        .put("upper", get(2))
                        .put("half_width", get(4))
                        .build(),
                );
            } else {
                o.set("sd", Value::Null);
                o.set("ci", Value::Null);
            }
        } else {
            o.set("mean", Value::Null);
            o.set("sd", Value::Null);
            o.set("ci", Value::Null);
        }
        o.set(
            "rel_precision",
            self.rel_precision
                .map(|r| shown(Unit::Percent, r).to_json())
                .unwrap_or(Value::Null),
        );
        o.set("needs_more_dies", self.needs_more_dies);
        o.build()
    }
}

/// 기준 조건 대비 차이(`비교 조건 - 기준`)와 Welch 신뢰구간.
#[derive(Debug, Clone, PartialEq)]
pub struct Diff {
    /// 기준 조건의 값의 수.
    pub n_ref: usize,
    /// 비교 조건의 값의 수.
    pub n_cond: usize,
    /// 기준 평균.
    pub mean_ref: Option<f64>,
    /// 비교 조건 평균.
    pub mean_cond: Option<f64>,
    /// 차이 = 비교 조건 평균 - 기준 평균. 어느 한쪽에 값이 없으면 `None`.
    pub diff: Option<f64>,
    /// 변화율 = 차이 / 기준 평균(참고 수치).
    pub rel_change: Option<f64>,
    /// 차이의 Welch 신뢰구간. 어느 한쪽의 값이 2개 미만이면 `None`.
    pub ci: Option<Interval>,
    /// 신뢰구간이 0을 포함하는지. 신뢰구간이 없으면 `None`.
    pub contains_zero: Option<bool>,
}

impl Diff {
    /// 두 조건의 die별 값으로 차이를 낸다.
    pub(crate) fn compute(
        reference: &[f64],
        condition: &[f64],
        conf: f64,
        context: &'static str,
    ) -> Result<Diff, CompareError> {
        let w = welch_diff(reference, condition, conf).map_err(CompareError::stats(context))?;
        let ci = w.ci.as_ref().map(|c| Interval {
            lower: c.lower,
            upper: c.upper,
            half_width: c.half_width,
        });
        Ok(Diff {
            n_ref: w.n_ref,
            n_cond: w.n_cond,
            mean_ref: w.mean_ref,
            mean_cond: w.mean_cond,
            diff: w.diff,
            rel_change: w.rel_change,
            contains_zero: ci.as_ref().map(Interval::contains_zero),
            ci,
        })
    }

    /// 차이·하한·상한의 표시 글자(같은 소수 자릿수). 차이가 없으면 `None`.
    pub fn texts(&self, unit: Unit) -> Option<(String, Option<(String, String)>)> {
        diff_texts(self.diff?, self.ci.as_ref(), unit)
    }

    /// JSON으로 낸다. `unit`은 차이의 단위.
    pub fn to_json(&self, unit: Unit) -> Value {
        Obj::new()
            .put("n_ref", self.n_ref)
            .put("n_cond", self.n_cond)
            .put("mean_ref", self.mean_ref.map(|v| shown(unit, v).to_json()))
            .put(
                "mean_cond",
                self.mean_cond.map(|v| shown(unit, v).to_json()),
            )
            .put("diff", diff_json(self.diff, self.ci.as_ref(), unit))
            .put(
                "rel_change",
                self.rel_change.map(|r| shown(Unit::Percent, r).to_json()),
            )
            .put("contains_zero", self.contains_zero)
            .build()
    }
}

/// 차이와 신뢰구간의 표시 글자 `(차이, 하한~상한)`. 자릿수는 보고서 표와 같이 차이·하한·상한·반폭을 한 묶음으로 정한다.
/// 차이가 없으면 `None`.
pub fn diff_display(
    diff: Option<f64>,
    ci: Option<&Interval>,
    unit: Unit,
) -> Option<(String, Option<(String, String)>)> {
    let d = diff?;
    match ci {
        Some(c) => {
            let mut it = texts(unit, &[d, c.lower, c.upper, c.half_width]).into_iter();
            Some((it.next()?, Some((it.next()?, it.next()?))))
        }
        None => Some((texts(unit, &[d]).pop()?, None)),
    }
}

/// 차이와 신뢰구간의 표시 글자.
pub(crate) fn diff_texts(
    diff: f64,
    ci: Option<&Interval>,
    unit: Unit,
) -> Option<(String, Option<(String, String)>)> {
    match ci {
        Some(c) => {
            let t = texts(unit, &[diff, c.lower, c.upper]);
            let mut it = t.into_iter();
            let d = it.next()?;
            let lo = it.next()?;
            let hi = it.next()?;
            Some((d, Some((lo, hi))))
        }
        None => Some((texts(unit, &[diff]).pop()?, None)),
    }
}

/// `{"value": 차이, "ci": {"lower", "upper", "half_width"}}` 꼴(같은 소수 자릿수).
pub(crate) fn diff_json(diff: Option<f64>, ci: Option<&Interval>, unit: Unit) -> Value {
    let Some(d) = diff else {
        return Value::Null;
    };
    match ci {
        Some(c) => {
            let set = shown_set(unit, &[d, c.lower, c.upper, c.half_width]);
            let get = |i: usize| set.get(i).map(|s| s.to_json()).unwrap_or(Value::Null);
            Obj::new()
                .put("estimate", get(0))
                .put(
                    "ci",
                    Obj::new()
                        .put("lower", get(1))
                        .put("upper", get(2))
                        .put("half_width", get(3))
                        .build(),
                )
                .build()
        }
        None => Obj::new()
            .put("estimate", shown(unit, d).to_json())
            .put("ci", Value::Null)
            .build(),
    }
}
