//! 숫자 표시 규칙. 화면·HTML·Excel·문장이 모두 이 함수를 쓴다.
//!
//! # 규칙
//! | 종류([`Unit`]) | 표시 | 예 |
//! |---|---|---|
//! | 길이 nm, 비(세로/가로, GPD, 자동/수동 비) | 유효 숫자 3자리. 다만 정수 부분은 자르지 않는다 | 412.37 → "412", 41.237 → "41.2", 1234.5 → "1235" |
//! | 비율 %, 차이 %p | 백분율로 소수 1자리 | 0.1234 → "12.3" |
//! | 개수 | 정수 | 5 → "5" |
//!
//! - 함께 보이는 값(평균과 신뢰구간 하한·상한, 차이와 그 신뢰구간)은 **가장 큰 절댓값**으로 소수 자릿수를
//!   한 번 정해 모두 같은 자릿수로 쓴다(예: 차이 12.34, 구간 4.123~20.56 → "12.3", "4.1", "20.6").
//! - 반올림은 값을 "다시 읽으면 같은 f64가 되는 가장 짧은 십진 표기"로 바꾼 뒤 그 표기에서 사사오입한다
//!   (pg_stats의 `round_sig`와 같은 기준). 그래서 2.675를 소수 2자리로 쓰면 "2.68"이고, 0.0005를 %로
//!   소수 1자리로 쓰면 "0.1"이다. 문자열 연산만 쓰므로 어느 PC에서나 같은 글자가 나온다.
//! - 반올림해서 0이 되는 음수는 "-0.0"이 아니라 "0.0"으로 쓴다.
//! - 글자에는 단위를 붙이지 않는다. 단위는 [`Unit::symbol`]로 따로 붙인다.
//! - Excel처럼 반올림하지 않은 값이 필요한 곳을 위해 [`Shown`]은 원값과 표시 글자를 함께 가진다.
//!   %·%p의 원값은 비율 그대로다(0.123 = 12.3%).

use pg_base::{Obj, Value};

/// nm·비의 유효 숫자 자릿수.
pub const SIG_DIGITS: i32 = 3;
/// %·%p의 소수 자릿수.
pub const PERCENT_DECIMALS: u32 = 1;
/// 소수 자릿수의 상한. 이보다 작은 자리는 쓰지 않는다.
pub const MAX_DECIMALS: u32 = 12;

/// 표시할 값의 종류.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Unit {
    /// 길이(nm). 유효 숫자 3자리.
    Nm,
    /// 비율. 원값은 0~1 비율이고 글자는 백분율 소수 1자리.
    Percent,
    /// 두 비율의 차이. 원값은 비율의 차이(0.08)이고 글자는 %p 소수 1자리("8.0").
    PercentPoint,
    /// 단위 없는 비(세로/가로 비, GPD, 자동/수동 비). 유효 숫자 3자리.
    Ratio,
    /// 개수. 정수.
    Count,
}

impl Unit {
    /// 글자 뒤에 붙일 단위 기호("nm", "%", "%p", 없으면 빈 문자열).
    pub fn symbol(self) -> &'static str {
        match self {
            Unit::Nm => "nm",
            Unit::Percent => "%",
            Unit::PercentPoint => "%p",
            Unit::Ratio | Unit::Count => "",
        }
    }

    /// JSON에 쓰는 영문 코드.
    pub fn code(self) -> &'static str {
        match self {
            Unit::Nm => "nm",
            Unit::Percent => "percent",
            Unit::PercentPoint => "percent_point",
            Unit::Ratio => "ratio",
            Unit::Count => "count",
        }
    }
}

/// 원값과 표시 글자.
#[derive(Debug, Clone, PartialEq)]
pub struct Shown {
    /// 반올림하지 않은 원값(%·%p는 비율 그대로).
    pub value: f64,
    /// 표시 글자(단위 없음).
    pub text: String,
    /// 값의 종류.
    pub unit: Unit,
}

impl Shown {
    /// `{"value": 원값, "text": "표시", "unit": "nm"}`.
    pub fn to_json(&self) -> Value {
        Obj::new()
            .put("value", self.value)
            .put("text", self.text.as_str())
            .put("unit", self.unit.code())
            .build()
    }

    /// 단위를 붙인 글자(예: "412 nm", "12.3%", "8.0%p", "1.05").
    pub fn with_unit(&self) -> String {
        with_unit(&self.text, self.unit)
    }
}

/// 글자에 단위를 붙인다. nm는 한 칸 띄우고 %·%p는 붙여 쓴다.
pub fn with_unit(text: &str, unit: Unit) -> String {
    match unit {
        Unit::Nm => format!("{text} nm"),
        Unit::Percent | Unit::PercentPoint => format!("{text}{}", unit.symbol()),
        Unit::Ratio | Unit::Count => text.to_string(),
    }
}

/// ASTM E112 grain size 번호 G를 평균 절편 길이(nm)에서 낸다: `G = −6.643856·log10(ℓ[mm]) − 3.288`.
/// 길이가 0 이하이거나 수가 아니면 `None`. (이 프로그램의 절편은 쌍정 경계도 세므로 표준 값과 다를 수 있다.)
pub fn astm_grain_number(mean_intercept_nm: f64) -> Option<f64> {
    if !(mean_intercept_nm.is_finite() && mean_intercept_nm > 0.0) {
        return None;
    }
    let mm = mean_intercept_nm * 1e-6;
    let g = -6.643856 * mm.log10() - 3.288;
    g.is_finite().then_some(g)
}

/// ASTM 번호 글자(소수 1자리, 모듈 설명의 반올림 규칙). 없으면 "-".
pub fn astm_text(g: Option<f64>) -> String {
    match g {
        Some(v) if v.is_finite() => fixed_shifted(v, 1, 0),
        _ => "-".to_string(),
    }
}

/// 유한한 0이 아닌 값의 가장 짧은 십진 표기: (음수인지, 숫자들, 지수). 값 = d₁.d₂d₃… × 10^지수.
fn shortest(x: f64) -> Option<(bool, Vec<u8>, i32)> {
    if !x.is_finite() || x == 0.0 {
        return None;
    }
    let text = format!("{:e}", x.abs());
    let (mantissa, exp) = text.split_once('e')?;
    let exp: i32 = exp.parse().ok()?;
    let digits: Vec<u8> = mantissa
        .bytes()
        .filter(u8::is_ascii_digit)
        .map(|b| b - b'0')
        .collect();
    if digits.is_empty() {
        return None;
    }
    Some((x < 0.0, digits, exp))
}

/// 값들을 함께 보일 때 쓸 소수 자릿수: 가장 큰 절댓값이 유효 숫자 3자리가 되는 자릿수(0 이상).
pub fn decimals_for(values: &[f64]) -> u32 {
    let max = values
        .iter()
        .filter(|v| v.is_finite())
        .fold(0.0_f64, |m, v| m.max(v.abs()));
    match shortest(max) {
        Some((_, _, exp)) => {
            let d = (SIG_DIGITS - 1).saturating_sub(exp);
            d.clamp(0, MAX_DECIMALS as i32) as u32
        }
        None => 0,
    }
}

/// `x × 10^shift`를 소수 `decimals`자리로 쓴다(모듈 설명의 반올림 규칙). 유한하지 않으면 "-".
pub fn fixed_shifted(x: f64, decimals: u32, shift: i32) -> String {
    let decimals = decimals.min(MAX_DECIMALS);
    if !x.is_finite() {
        return "-".to_string();
    }
    let dec = decimals as usize;
    let units: Vec<u8> = match shortest(x) {
        None => vec![0],
        Some((_, digits, exp)) => {
            let exp = i64::from(exp) + i64::from(shift);
            // 남길 숫자 수: 자리값이 10^-decimals 이상인 숫자의 수.
            let keep = exp + i64::from(decimals) + 1;
            if keep < 0 {
                vec![0]
            } else if keep == 0 {
                if digits.first().is_some_and(|&d| d >= 5) {
                    vec![1]
                } else {
                    vec![0]
                }
            } else {
                // keep은 지수(±330 안팎)와 소수 자릿수(12 이하)로 정해지므로 작다.
                let keep = usize::try_from(keep).unwrap_or(0).min(400);
                let mut u: Vec<u8> = (0..keep)
                    .map(|i| digits.get(i).copied().unwrap_or(0))
                    .collect();
                if digits.get(keep).is_some_and(|&d| d >= 5) {
                    let mut carry = true;
                    for d in u.iter_mut().rev() {
                        if *d == 9 {
                            *d = 0;
                        } else {
                            *d += 1;
                            carry = false;
                            break;
                        }
                    }
                    if carry {
                        u.insert(0, 1);
                    }
                }
                u
            }
        }
    };
    let nonzero = units.iter().any(|&d| d != 0);
    let negative = x < 0.0 && nonzero;
    // 앞의 0을 떼되 정수 부분 한 자리는 남긴다.
    let mut s: String = units.iter().map(|&d| char::from(b'0' + d.min(9))).collect();
    let min_len = dec + 1;
    if s.len() < min_len {
        s = format!("{}{s}", "0".repeat(min_len - s.len()));
    }
    let lead = s.len() - min_len;
    let trimmed_lead = s.bytes().take(lead).take_while(|&b| b == b'0').count();
    let s = s.get(trimmed_lead..).unwrap_or("0").to_string();
    let body = if dec > 0 {
        let split = s.len() - dec;
        format!(
            "{}.{}",
            s.get(..split).unwrap_or("0"),
            s.get(split..).unwrap_or("")
        )
    } else {
        s
    };
    if negative { format!("-{body}") } else { body }
}

/// `x`를 소수 `decimals`자리로 쓴다.
pub fn fixed(x: f64, decimals: u32) -> String {
    fixed_shifted(x, decimals, 0)
}

/// 한 값의 표시 글자.
pub fn text(unit: Unit, x: f64) -> String {
    texts(unit, &[x]).pop().unwrap_or_else(|| "-".to_string())
}

/// 함께 보이는 값들의 표시 글자(nm·비는 가장 큰 절댓값으로 정한 같은 소수 자릿수).
pub fn texts(unit: Unit, values: &[f64]) -> Vec<String> {
    match unit {
        Unit::Nm | Unit::Ratio => {
            let d = decimals_for(values);
            values.iter().map(|&v| fixed(v, d)).collect()
        }
        Unit::Percent | Unit::PercentPoint => values
            .iter()
            .map(|&v| fixed_shifted(v, PERCENT_DECIMALS, 2))
            .collect(),
        Unit::Count => values.iter().map(|&v| fixed(v, 0)).collect(),
    }
}

/// 한 값의 원값과 표시 글자.
pub fn shown(unit: Unit, x: f64) -> Shown {
    Shown {
        value: x,
        text: text(unit, x),
        unit,
    }
}

/// 함께 보이는 값들의 원값과 표시 글자.
pub fn shown_set(unit: Unit, values: &[f64]) -> Vec<Shown> {
    texts(unit, values)
        .into_iter()
        .zip(values)
        .map(|(text, &value)| Shown { value, text, unit })
        .collect()
}

/// 신뢰수준·한계 같은 설정 비율을 "95%"처럼 쓴다(0.95 → "95%", 0.1 → "10%", 0.975 → "97.5%").
pub fn conf_label(conf: f64) -> String {
    let s = fixed_shifted(conf, PERCENT_DECIMALS, 2);
    let s = s.strip_suffix(".0").unwrap_or(&s).to_string();
    format!("{s}%")
}

/// 표시 글자가 0인지("0", "0.0", "0.00" 등).
pub fn is_zero_text(text: &str) -> bool {
    let t = text.strip_prefix('-').unwrap_or(text);
    !t.is_empty() && t.bytes().all(|b| b == b'0' || b == b'.')
}

/// 표시 글자의 부호를 뗀다("-3.2" → "3.2").
pub fn abs_text(text: &str) -> &str {
    text.strip_prefix('-').unwrap_or(text)
}

/// 부호를 붙인 글자: 0이 아닌 양수 글자 앞에 "+"를 붙인다(변화율 표시용).
pub fn signed(text: &str) -> String {
    if text.starts_with('-') || is_zero_text(text) {
        text.to_string()
    } else {
        format!("+{text}")
    }
}

/// 문장에서 조건을 가리키는 말. 이름에 이미 "조건"이 들어 있으면(폴더 이름 "조건 A 큰 grain", "예시 조건 A" 등)
/// 그대로 쓰고, 아니면 앞에 "조건 "을 붙인다("A" → "조건 A"). "조건 조건 A"처럼 겹치지 않게 한다.
pub fn condition_label(name: &str) -> String {
    if name.contains("조건") {
        name.to_string()
    } else {
        format!("조건 {name}")
    }
}

/// 숫자 표시 규칙을 JSON으로 설명한다(보고서의 "표시 규칙" 칸에 쓴다).
pub fn rules_json() -> Value {
    Obj::new()
        .put(
            "nm",
            "유효 숫자 3자리(정수 부분은 자르지 않음). 함께 보이는 값은 가장 큰 값으로 정한 같은 소수 자릿수",
        )
        .put("ratio", "유효 숫자 3자리(nm와 같은 규칙)")
        .put("percent", "백분율 소수 1자리")
        .put("percent_point", "%p 소수 1자리")
        .put("count", "정수")
        .put(
            "rounding",
            "가장 짧은 십진 표기에서 사사오입. Excel에는 반올림하지 않은 value를 함께 준다",
        )
        .build()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn condition_label_does_not_repeat_prefix() {
        assert_eq!(condition_label("A"), "조건 A");
        assert_eq!(condition_label("조건 A 큰 grain"), "조건 A 큰 grain");
        assert_eq!(condition_label("조건S"), "조건S");
        assert_eq!(condition_label("예시 조건 A"), "예시 조건 A");
        assert_eq!(condition_label("전류 +10%"), "조건 전류 +10%");
    }

    #[test]
    fn nm_three_significant_digits_keeps_integer_part() {
        assert_eq!(text(Unit::Nm, 412.37), "412");
        assert_eq!(text(Unit::Nm, 41.237), "41.2");
        assert_eq!(text(Unit::Nm, 4.1237), "4.12");
        assert_eq!(text(Unit::Nm, 0.041237), "0.0412");
        assert_eq!(text(Unit::Nm, 1234.5), "1235");
        assert_eq!(text(Unit::Nm, 12.0), "12.0");
        assert_eq!(text(Unit::Nm, 0.0), "0");
        assert_eq!(text(Unit::Nm, 999.6), "1000");
        assert_eq!(text(Unit::Nm, 9.996), "10.00");
        assert_eq!(text(Unit::Nm, -87.654), "-87.7");
    }

    #[test]
    fn decimal_half_up_on_shortest_repr() {
        assert_eq!(fixed(2.675, 2), "2.68");
        assert_eq!(fixed(2.665, 2), "2.67");
        assert_eq!(fixed(0.5, 0), "1");
        assert_eq!(fixed(0.49, 0), "0");
        assert_eq!(fixed(0.05, 1), "0.1");
        assert_eq!(fixed(0.04, 1), "0.0");
        assert_eq!(fixed(0.004, 1), "0.0");
        assert_eq!(fixed(-0.04, 1), "0.0");
        assert_eq!(fixed(-0.05, 1), "-0.1");
        assert_eq!(fixed(99.95, 1), "100.0");
        assert_eq!(fixed(1e20, 0), "100000000000000000000");
        assert_eq!(fixed(f64::NAN, 1), "-");
    }

    #[test]
    fn shared_decimals_follow_largest_value() {
        assert_eq!(
            texts(Unit::Nm, &[12.34, 4.123, 20.56]),
            ["12.3", "4.1", "20.6"]
        );
        assert_eq!(
            texts(Unit::Nm, &[0.5, -3.2, 4.2]),
            ["0.50", "-3.20", "4.20"]
        );
        assert_eq!(
            texts(Unit::Nm, &[412.3, 398.04, 426.6]),
            ["412", "398", "427"]
        );
        assert_eq!(
            texts(Unit::Ratio, &[0.123, 0.051, 0.195]),
            ["0.123", "0.051", "0.195"]
        );
    }

    #[test]
    fn percent_and_points() {
        assert_eq!(text(Unit::Percent, 0.1234), "12.3");
        assert_eq!(text(Unit::Percent, 0.12345), "12.3");
        assert_eq!(text(Unit::Percent, 0.00049), "0.0");
        assert_eq!(text(Unit::Percent, 0.0005), "0.1");
        assert_eq!(text(Unit::Percent, 1.0), "100.0");
        assert_eq!(text(Unit::PercentPoint, -0.08), "-8.0");
        assert_eq!(text(Unit::PercentPoint, 0.255), "25.5");
        assert_eq!(text(Unit::Count, 5.0), "5");
        assert_eq!(conf_label(0.95), "95%");
        assert_eq!(conf_label(0.9), "90%");
        assert_eq!(conf_label(0.975), "97.5%");
        assert_eq!(signed("3.0"), "+3.0");
        assert_eq!(signed("-3.0"), "-3.0");
        assert_eq!(signed("0.0"), "0.0");
        assert_eq!(conf_label(0.1), "10%");
        assert!(is_zero_text("0.00") && is_zero_text("0") && !is_zero_text("0.01"));
        assert_eq!(abs_text("-3.2"), "3.2");
    }

    #[test]
    fn shown_keeps_raw_value() {
        let s = shown(Unit::Percent, 0.123_456);
        assert_eq!(s.value, 0.123_456);
        assert_eq!(s.text, "12.3");
        assert_eq!(s.with_unit(), "12.3%");
        assert_eq!(shown(Unit::Nm, 412.0).with_unit(), "412 nm");
        assert_eq!(
            s.to_json().to_json(),
            r#"{"value":0.123456,"text":"12.3","unit":"percent"}"#
        );
    }
}
