//! 표시용 반올림: 유효 숫자 n자리.
//!
//! # 규칙
//! 1. 값을 "다시 읽으면 같은 f64가 되는 가장 짧은 십진 표기"로 바꾼다(Rust의 `{:e}` 서식.
//!    예: `0.1 + 0.2`는 3.0000000000000004e-1, `2.675`는 2.675e0).
//! 2. 그 십진 표기에서 유효 숫자 n자리 바로 다음 자리가 5 이상이면 올리고 4 이하면 버린다
//!    (사사오입. 정확히 절반이면 0에서 먼 쪽으로 간다).
//! 3. 반올림한 십진수에 가장 가까운 f64를 돌려준다.
//!
//! 이진 표현에 숨은 꼬리(2.675는 실제로 2.67499999…)가 아니라 화면에 보이는 십진 표기를 기준으로
//! 하므로 2.675를 3자리로 줄이면 2.68이다. 문자열 변환만 쓰므로 어느 PC에서나 같은 값이 나온다.

use crate::error::StatsError;

/// 받는 가장 큰 유효 숫자 자릿수. f64는 십진 17자리면 값이 하나로 정해지므로 그보다 많이는 받지 않는다.
pub const MAX_SIG_DIGITS: u32 = 17;

/// 지수가 이보다 크면 [`format_sig`]가 지수 표기를 쓴다(10^21 이상).
const PLAIN_MAX_EXP: i32 = 20;
/// 지수가 이보다 작으면 [`format_sig`]가 지수 표기를 쓴다(10^-7 미만).
const PLAIN_MIN_EXP: i32 = -7;

/// 십진 분해: 값 = ±d₁.d₂d₃… × 10^exp.
struct Decimal {
    negative: bool,
    /// 유효 숫자(맨 앞은 0이 아니다).
    digits: Vec<u8>,
    exp: i32,
}

/// 0이 아닌 유한한 값을 가장 짧은 십진 표기로 분해한다.
fn decompose(x: f64) -> Option<Decimal> {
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
    Some(Decimal {
        negative: x < 0.0,
        digits,
        exp,
    })
}

/// 유효 숫자를 `n`자리로 맞춘다. 길면 사사오입하고 짧으면 0으로 채운다.
fn round_digits(d: &mut Decimal, n: usize) {
    if d.digits.len() <= n {
        d.digits.resize(n, 0);
        return;
    }
    let round_up = d.digits.get(n).is_some_and(|&next| next >= 5);
    d.digits.truncate(n);
    if !round_up {
        return;
    }
    for digit in d.digits.iter_mut().rev() {
        if *digit == 9 {
            *digit = 0;
        } else {
            *digit += 1;
            return;
        }
    }
    // 9.99… → 10.0…: 맨 앞에 1을 넣고 자릿수를 유지한다.
    d.digits.insert(0, 1);
    d.digits.truncate(n);
    d.exp += 1;
}

/// 숫자열을 문자로 바꾼다.
fn digit_chars(digits: &[u8]) -> String {
    digits
        .iter()
        .map(|&d| char::from(b'0' + d.min(9)))
        .collect()
}

/// 분해한 십진수에 가장 가까운 f64.
fn to_f64(d: &Decimal) -> f64 {
    let sign = if d.negative { "-" } else { "" };
    let (head, tail) = d.digits.split_at(1.min(d.digits.len()));
    format!(
        "{sign}{}.{}e{}",
        digit_chars(head),
        digit_chars(tail),
        d.exp
    )
    .parse::<f64>()
    .unwrap_or(f64::NAN)
}

fn check_args(x: f64, digits: u32) -> Result<(), StatsError> {
    if !x.is_finite() {
        return Err(StatsError::InvalidParam {
            name: "x",
            value: x,
            expected: "유한한 수여야 합니다.",
        });
    }
    if digits == 0 || digits > MAX_SIG_DIGITS {
        return Err(StatsError::InvalidParam {
            name: "digits",
            value: f64::from(digits),
            expected: "유효 숫자 자릿수는 1 이상 17 이하여야 합니다.",
        });
    }
    Ok(())
}

/// 유효 숫자 `digits`자리로 반올림한다(모듈 설명의 규칙: 가장 짧은 십진 표기에서 사사오입).
///
/// - 받는 값: 유한한 `x`와 자릿수 `digits`(1 이상 [`MAX_SIG_DIGITS`] 이하).
/// - 돌려주는 값: 반올림한 값(예: `round_sig(123456.0, 2)`는 120000, `round_sig(2.675, 3)`는 2.68).
///   0은 0으로 돌려주고, 이미 `digits`자리 이하로 표현되는 값은 그대로 돌려준다(17자리면 늘 그대로).
/// - 오류: `x`가 유한하지 않거나 `digits`가 범위 밖이면 `InvalidParam`, 올림한 결과가 f64를 넘으면
///   `Overflow`.
pub fn round_sig(x: f64, digits: u32) -> Result<f64, StatsError> {
    check_args(x, digits)?;
    if x == 0.0 {
        return Ok(0.0);
    }
    let n = digits as usize;
    let Some(mut d) = decompose(x) else {
        return Ok(x);
    };
    if d.digits.len() <= n {
        return Ok(x);
    }
    round_digits(&mut d, n);
    let r = to_f64(&d);
    if r.is_finite() {
        Ok(r)
    } else {
        Err(StatsError::Overflow {
            what: "유효 숫자 반올림",
        })
    }
}

/// 유효 숫자 `digits`자리로 반올림해 글자로 만든다.
///
/// - 받는 값: 유한한 `x`와 자릿수 `digits`(1 이상 [`MAX_SIG_DIGITS`] 이하).
/// - 돌려주는 값: 반올림 규칙은 [`round_sig`]와 같고, 유효 숫자가 드러나도록 뒤의 0을 남긴다
///   (예: `format_sig(1.5, 3)`은 "1.50", `format_sig(123456.0, 2)`는 "120000",
///   `format_sig(0.0012345, 3)`은 "0.00123"). 0은 "0"이다. 크기가 10^21 이상이거나 10^-7 미만이면
///   "1.23e21"처럼 지수 표기를 쓴다. 음수는 맨 앞에 `-`를 붙인다.
/// - 오류: `x`가 유한하지 않거나 `digits`가 범위 밖이면 `InvalidParam`.
pub fn format_sig(x: f64, digits: u32) -> Result<String, StatsError> {
    check_args(x, digits)?;
    if x == 0.0 {
        return Ok("0".to_string());
    }
    let n = digits as usize;
    let Some(mut d) = decompose(x) else {
        return Ok(format!("{x}"));
    };
    round_digits(&mut d, n);
    let sign = if d.negative { "-" } else { "" };
    let all = digit_chars(&d.digits);
    let body = if d.exp > PLAIN_MAX_EXP || d.exp < PLAIN_MIN_EXP {
        let (head, tail) = all.split_at(1.min(all.len()));
        if tail.is_empty() {
            format!("{head}e{}", d.exp)
        } else {
            format!("{head}.{tail}e{}", d.exp)
        }
    } else if d.exp >= 0 {
        let int_len = d.exp as usize + 1;
        if int_len >= all.len() {
            format!("{all}{}", "0".repeat(int_len - all.len()))
        } else {
            let (head, tail) = all.split_at(int_len);
            format!("{head}.{tail}")
        }
    } else {
        format!("0.{}{all}", "0".repeat((-d.exp - 1) as usize))
    };
    Ok(format!("{sign}{body}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rounds_to_significant_digits() {
        assert_eq!(round_sig(123_456.0, 2).unwrap(), 120_000.0);
        assert_eq!(round_sig(123_456.0, 1).unwrap(), 100_000.0);
        assert_eq!(round_sig(155_000.0, 2).unwrap(), 160_000.0);
        assert_eq!(round_sig(0.001_234_5, 3).unwrap(), 0.001_23);
        assert_eq!(round_sig(0.001_235_5, 3).unwrap(), 0.001_24);
        assert_eq!(round_sig(-87.654, 3).unwrap(), -87.7);
        assert_eq!(round_sig(1.5, 5).unwrap(), 1.5);
        assert_eq!(round_sig(412.37, 4).unwrap(), 412.4);
    }

    #[test]
    fn ties_round_away_from_zero_on_the_shortest_decimal() {
        // 2.675는 이진수로 2.67499999…지만 보이는 십진 표기 기준으로 올린다.
        assert_eq!(round_sig(2.675, 3).unwrap(), 2.68);
        assert_eq!(round_sig(2.665, 3).unwrap(), 2.67);
        assert_eq!(round_sig(-2.675, 3).unwrap(), -2.68);
        assert_eq!(round_sig(0.5, 1).unwrap(), 0.5);
        assert_eq!(round_sig(25.0, 1).unwrap(), 30.0);
        assert_eq!(round_sig(35.0, 1).unwrap(), 40.0);
        assert_eq!(round_sig(-25.0, 1).unwrap(), -30.0);
        assert_eq!(round_sig(1.45, 2).unwrap(), 1.5);
    }

    #[test]
    fn removes_binary_noise() {
        assert_eq!(round_sig(0.1 + 0.2, 3).unwrap(), 0.3);
        assert_eq!(round_sig(0.1 + 0.2, 16).unwrap(), 0.3);
        assert_eq!(round_sig(0.1 + 0.2, 17).unwrap(), 0.1 + 0.2);
        assert_eq!(round_sig(1.0 - 0.9, 5).unwrap(), 0.1);
        assert_eq!(round_sig(100.0 * 1.1, 10).unwrap(), 110.0);
    }

    #[test]
    fn carries_into_the_next_decade() {
        assert_eq!(round_sig(9.996, 3).unwrap(), 10.0);
        assert_eq!(round_sig(0.9995, 3).unwrap(), 1.0);
        assert_eq!(round_sig(99.95, 3).unwrap(), 100.0);
        assert_eq!(round_sig(-999.9, 2).unwrap(), -1000.0);
        assert_eq!(round_sig(9.5e-5, 1).unwrap(), 1e-4);
    }

    #[test]
    fn special_values() {
        assert_eq!(round_sig(0.0, 3).unwrap(), 0.0);
        assert!(round_sig(-0.0, 3).unwrap().is_sign_positive());
        assert_eq!(round_sig(5e-324, 1).unwrap(), 5e-324);
        assert_eq!(round_sig(1.234e-310, 2).unwrap(), 1.2e-310);
        assert_eq!(round_sig(1.234e300, 2).unwrap(), 1.2e300);
        assert_eq!(round_sig(f64::MAX, 17).unwrap(), f64::MAX);
        assert_eq!(round_sig(1.2e308, 1).unwrap(), 1e308);
        // 올림한 값이 f64를 넘는다.
        assert!(matches!(
            round_sig(f64::MAX, 2),
            Err(StatsError::Overflow { .. })
        ));
        for bad in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY] {
            assert!(matches!(
                round_sig(bad, 3),
                Err(StatsError::InvalidParam { name: "x", .. })
            ));
            assert!(format_sig(bad, 3).is_err());
        }
        assert!(matches!(
            round_sig(1.0, 0),
            Err(StatsError::InvalidParam { name: "digits", .. })
        ));
        assert!(format_sig(1.0, 0).is_err());
        // 자릿수가 너무 크면 큰 글자열을 만들지 않고 바로 오류를 낸다.
        for too_many in [MAX_SIG_DIGITS + 1, 1_000, u32::MAX] {
            assert!(matches!(
                round_sig(1.5, too_many),
                Err(StatsError::InvalidParam { name: "digits", .. })
            ));
            assert!(matches!(
                format_sig(1.5, too_many),
                Err(StatsError::InvalidParam { name: "digits", .. })
            ));
        }
        assert_eq!(
            format_sig(1.5, MAX_SIG_DIGITS).unwrap(),
            "1.5000000000000000"
        );
    }

    #[test]
    fn rounding_is_idempotent_and_close() {
        let values = [
            std::f64::consts::PI,
            2.718_281_828e5,
            6.022e23,
            1.602e-19,
            123.456_789,
            0.000_987_654_321,
        ];
        for &v in &values {
            for digits in 1..=15 {
                let r = round_sig(v, digits).unwrap();
                assert_eq!(round_sig(r, digits).unwrap(), r, "v={v} digits={digits}");
                // 반올림 오차는 마지막 자리의 절반 이하다.
                let bound = 0.5 * 10f64.powi(1 - digits as i32) * 1.000_001;
                assert!(((r - v) / v).abs() <= bound, "v={v} digits={digits} r={r}");
            }
        }
    }

    #[test]
    fn formats_with_trailing_zeros() {
        assert_eq!(format_sig(1.5, 3).unwrap(), "1.50");
        assert_eq!(format_sig(123_456.0, 2).unwrap(), "120000");
        assert_eq!(format_sig(123_456.0, 6).unwrap(), "123456");
        assert_eq!(format_sig(123_456.0, 8).unwrap(), "123456.00");
        assert_eq!(format_sig(0.001_234_5, 3).unwrap(), "0.00123");
        assert_eq!(format_sig(12.0, 3).unwrap(), "12.0");
        assert_eq!(format_sig(12.0, 2).unwrap(), "12");
        assert_eq!(format_sig(12.0, 1).unwrap(), "10");
        assert_eq!(format_sig(-0.05, 2).unwrap(), "-0.050");
        assert_eq!(format_sig(9.996, 3).unwrap(), "10.0");
        assert_eq!(format_sig(0.9995, 3).unwrap(), "1.00");
        assert_eq!(format_sig(2.675, 3).unwrap(), "2.68");
        assert_eq!(format_sig(0.0, 4).unwrap(), "0");
        assert_eq!(format_sig(-0.0, 4).unwrap(), "0");
        assert_eq!(format_sig(4.0, 1).unwrap(), "4");
        assert_eq!(format_sig(412.37, 4).unwrap(), "412.4");
    }

    #[test]
    fn formats_extreme_magnitudes_in_scientific_notation() {
        assert_eq!(format_sig(1.234e21, 3).unwrap(), "1.23e21");
        assert_eq!(format_sig(1.234e20, 3).unwrap(), "123000000000000000000");
        assert_eq!(format_sig(1.234e-7, 3).unwrap(), "0.000000123");
        assert_eq!(format_sig(1.234e-8, 3).unwrap(), "1.23e-8");
        assert_eq!(format_sig(-5e-324, 1).unwrap(), "-5e-324");
        assert_eq!(format_sig(f64::MAX, 2).unwrap(), "1.8e308");
        assert_eq!(format_sig(9.99e20, 2).unwrap(), "1.0e21");
    }

    #[test]
    fn formatted_text_parses_back_to_the_rounded_value() {
        for &v in &[
            123.456_f64,
            -0.000_987_6,
            5.5e10,
            7.0,
            99.95,
            1.0e-5,
            2.5e15,
        ] {
            for digits in 1..=10 {
                let text = format_sig(v, digits).unwrap();
                let parsed: f64 = text.parse().unwrap();
                assert_eq!(
                    parsed,
                    round_sig(v, digits).unwrap(),
                    "v={v} digits={digits} text={text}"
                );
            }
        }
    }
}
