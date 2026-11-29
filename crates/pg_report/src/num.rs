//! 숫자 표시: pg_compare의 표시 규칙으로 HTML 글자와 Excel 표시 형식을 함께 정한다.
//!
//! 함께 보이는 값(평균·하한·상한·반폭, 차이·하한·상한·반폭)은 한 묶음으로 자릿수를 정한다. HTML은 그 글자를,
//! Excel은 원값과 같은 자릿수의 표시 형식을 쓴다. 그래서 Excel 원값을 같은 규칙으로 반올림하면 HTML 글자가 된다.

use pg_compare::format::{self, Unit};
use pg_compare::{Diff, Stat};
use pg_xlsx::NumFmt;

/// 한 묶음의 표시 글자와 Excel 표시 형식.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Set {
    /// 원값.
    pub values: Vec<f64>,
    /// 표시 글자(단위 없음).
    pub texts: Vec<String>,
    /// Excel 표시 형식.
    pub fmt: NumFmt,
}

impl Set {
    pub(crate) fn text(&self, i: usize) -> String {
        self.texts
            .get(i)
            .cloned()
            .unwrap_or_else(|| "-".to_string())
    }
}

/// 값 묶음의 표시.
pub(crate) fn set(unit: Unit, values: &[f64]) -> Set {
    let texts = format::texts(unit, values);
    let fmt = numfmt(unit, values);
    Set {
        values: values.to_vec(),
        texts,
        fmt,
    }
}

/// 값 묶음에 맞는 Excel 표시 형식.
pub(crate) fn numfmt(unit: Unit, values: &[f64]) -> NumFmt {
    match unit {
        Unit::Nm | Unit::Ratio => {
            let d = format::decimals_for(values).min(12);
            NumFmt::Fixed(u8::try_from(d).unwrap_or(12))
        }
        Unit::Percent => NumFmt::Percent(1),
        // 비율 차이는 Excel에서도 "2.6%p"처럼 보이게 한다(화면·HTML과 같은 글자).
        Unit::PercentPoint => NumFmt::PercentPoint(1),
        Unit::Count => NumFmt::Fixed(0),
    }
}

/// 한 값의 표시.
pub(crate) fn one(unit: Unit, v: f64) -> Set {
    set(unit, &[v])
}

/// 조건 요약 통계의 묶음: `[평균, 하한, 상한, 반폭]`(신뢰구간이 없으면 `[평균]`). 평균이 없으면 `None`.
pub(crate) fn stat_set(stat: &Stat, unit: Unit) -> Option<Set> {
    let mean = stat.mean?;
    Some(match &stat.ci {
        Some(ci) => set(unit, &[mean, ci.lower, ci.upper, ci.half_width]),
        None => set(unit, &[mean]),
    })
}

/// 기준 대비 차이의 묶음: `[차이, 하한, 상한, 반폭]`(신뢰구간이 없으면 `[차이]`). 차이가 없으면 `None`.
pub(crate) fn diff_set(d: &Diff, unit: Unit) -> Option<Set> {
    let v = d.diff?;
    Some(match &d.ci {
        Some(ci) => set(unit, &[v, ci.lower, ci.upper, ci.half_width]),
        None => set(unit, &[v]),
    })
}

/// 추정값과 신뢰구간(접합면 지표)의 묶음.
pub(crate) fn est_set(
    estimate: Option<f64>,
    ci: Option<&pg_compare::Interval>,
    unit: Unit,
) -> Option<Set> {
    let v = estimate?;
    Some(match ci {
        Some(ci) => set(unit, &[v, ci.lower, ci.upper, ci.half_width]),
        None => set(unit, &[v]),
    })
}

/// 단위를 붙인 글자.
pub(crate) fn with_unit(text: &str, unit: Unit) -> String {
    format::with_unit(text, unit)
}

/// 짧은 숫자 글자(장비 값 표시용, 유효 숫자 4자리, 끝의 0 제거).
pub(crate) fn short(v: f64) -> String {
    if !v.is_finite() {
        return "-".to_string();
    }
    let s = pg_base::text::format_sig(v, 4);
    if s == "-0" { "0".to_string() } else { s }
}

/// 빔 전압 표시(kV).
pub(crate) fn voltage_text(v: Option<f64>) -> String {
    match v {
        Some(v) if v.is_finite() => format!("{} kV", short(v / 1000.0)),
        _ => "-".to_string(),
    }
}

/// 빔 전류 표시(pA 또는 nA).
pub(crate) fn current_text(a: Option<f64>) -> String {
    match a {
        Some(a) if a.is_finite() => {
            let pa = a * 1e12;
            if pa.abs() >= 1000.0 {
                format!("{} nA", short(pa / 1000.0))
            } else {
                format!("{} pA", short(pa))
            }
        }
        _ => "-".to_string(),
    }
}

/// 각도 표시(도).
pub(crate) fn degree_text(d: Option<f64>) -> String {
    match d {
        Some(d) if d.is_finite() => format!("{}°", short(d)),
        _ => "-".to_string(),
    }
}
