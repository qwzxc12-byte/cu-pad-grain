//! XML 조각 쓰기: 이스케이프, 칸 이름, 숫자 표기.

use std::fmt::Write as _;

use crate::Range;

/// XML 1.0에 쓸 수 없는 글자인지(탭·줄바꿈·CR을 뺀 C0 제어 문자, U+FFFE, U+FFFF).
///
/// Rust `char`에는 짝 없는 대리 코드가 없으므로 따로 보지 않는다.
pub(crate) fn is_forbidden_char(c: char) -> bool {
    matches!(c, '\u{0}'..='\u{8}' | '\u{B}' | '\u{C}' | '\u{E}'..='\u{1F}' | '\u{FFFE}' | '\u{FFFF}')
}

/// 오류 문장에 넣을 수 있게 제어 문자를 `\u{..}` 꼴로 바꾼다.
pub(crate) fn printable(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        if is_forbidden_char(c) || c == '\r' || c == '\n' || c == '\t' {
            let _ = write!(out, "\\u{{{:X}}}", u32::from(c));
        } else {
            out.push(c);
        }
    }
    out
}

/// 0부터 세는 열 번호를 열 이름(A, B, ..., Z, AA, ...)으로 붙인다.
pub(crate) fn push_col_name(out: &mut String, col: u32) {
    let mut buf = [0u8; 8];
    let mut n = u64::from(col) + 1;
    let mut i = buf.len();
    while n > 0 && i > 0 {
        let rem = (n - 1) % 26;
        i -= 1;
        buf[i] = b'A' + rem as u8;
        n = (n - 1) / 26;
    }
    for &b in &buf[i..] {
        out.push(char::from(b));
    }
}

/// 칸 이름(예: `B3`)을 붙인다.
pub(crate) fn push_cell_ref(out: &mut String, row: u32, col: u32) {
    push_col_name(out, col);
    let _ = write!(out, "{}", u64::from(row) + 1);
}

/// 범위 이름(예: `A1:C4`)을 만든다.
pub(crate) fn range_ref(r: &Range) -> String {
    let mut s = String::new();
    push_cell_ref(&mut s, r.r0, r.c0);
    s.push(':');
    push_cell_ref(&mut s, r.r1, r.c1);
    s
}

/// 절대 참조 범위 이름(예: `$A$1:$C$4`)을 붙인다.
pub(crate) fn push_abs_range(out: &mut String, r: &Range) {
    out.push('$');
    push_col_name(out, r.c0);
    let _ = write!(out, "${}:$", u64::from(r.r0) + 1);
    push_col_name(out, r.c1);
    let _ = write!(out, "${}", u64::from(r.r1) + 1);
}

/// 앞이나 뒤에 공백이 있어 `xml:space="preserve"`가 필요한지.
pub(crate) fn needs_preserve(s: &str) -> bool {
    let ws = |c: char| matches!(c, ' ' | '\t' | '\n' | '\r');
    s.starts_with(ws) || s.ends_with(ws)
}

/// `s`가 `i` 바이트 자리에서 `_xHHHH_` 꼴로 시작하는지.
fn is_escape_pattern_at(bytes: &[u8], i: usize) -> bool {
    match bytes.get(i..i + 7) {
        Some(w) => {
            w[0] == b'_'
                && w[1] == b'x'
                && w[2..6].iter().all(u8::is_ascii_hexdigit)
                && w[6] == b'_'
        }
        None => false,
    }
}

/// 칸 문자열(SpreadsheetML `<t>`의 내용)을 이스케이프해 붙인다.
///
/// - `&`, `<`, `>`는 문자 참조로.
/// - XML에 쓸 수 없는 제어 문자와 CR, U+FFFE·U+FFFF는 Excel 방식 `_xHHHH_`로.
/// - 원래 문자열 안의 `_xHHHH_` 꼴은 앞의 `_`를 `_x005F_`로 적어 Excel이 풀지 않게 한다.
pub(crate) fn push_cell_text(out: &mut String, s: &str) {
    let bytes = s.as_bytes();
    // 빠른 길: 손볼 글자가 없으면 그대로 붙인다. U+FFFE·U+FFFF는 UTF-8로 EF BF BE·EF BF BF다.
    let special = bytes.iter().any(|&b| {
        (b < 0x20 && b != b'\t' && b != b'\n') || matches!(b, b'&' | b'<' | b'>' | b'_' | 0xEF)
    });
    if !special {
        out.push_str(s);
        return;
    }
    for (i, c) in s.char_indices() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '_' if is_escape_pattern_at(bytes, i) => out.push_str("_x005F_"),
            c if is_forbidden_char(c) || c == '\r' => {
                let _ = write!(out, "_x{:04X}_", u32::from(c));
            }
            c => out.push(c),
        }
    }
}

/// 속성값을 이스케이프해 붙인다. 호출자가 제어 문자를 미리 걸러 둔 값에 쓴다
/// (혹시 남아 있으면 지운다).
pub(crate) fn push_attr(out: &mut String, s: &str) {
    for c in s.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            c if is_forbidden_char(c) => {}
            c => out.push(c),
        }
    }
}

/// 일반 XML 본문(문서 속성 등)을 이스케이프해 붙인다. 쓸 수 없는 제어 문자는 지우고 CR은 문자 참조로 적는다.
pub(crate) fn push_plain_text(out: &mut String, s: &str) {
    for c in s.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '\r' => out.push_str("&#13;"),
            c if is_forbidden_char(c) => {}
            c => out.push(c),
        }
    }
}

/// 유한한 `f64`를 왕복 가능한 가장 짧은 십진 표기로 붙인다.
///
/// 1e-5 이상 1e16 미만은 지수 없이(`0.1`, `123456`), 그 밖은 지수 꼴(`1E300`, `1.5E-7`)로 적는다.
/// -0은 `0`으로 적는다. NaN·무한대는 호출 전에 걸러져 있어야 한다(들어오면 `0`을 적는다).
pub(crate) fn push_number(out: &mut String, v: f64) {
    if v == 0.0 || !v.is_finite() {
        out.push('0');
        return;
    }
    let a = v.abs();
    if (1e-5..1e16).contains(&a) {
        let _ = write!(out, "{v}");
    } else {
        let _ = write!(out, "{v:E}");
    }
}

/// 글자 수로 받은 열 폭을 파일에 적을 폭으로 바꾼다.
///
/// ECMA-376 18.3.1.13의 식: 폭 = trunc((글자 수 × 숫자 폭 + 5픽셀 여백) / 숫자 폭 × 256) / 256.
/// 숫자 폭은 11pt 기본 글꼴의 7픽셀로 본다. 그래서 `chars`개의 숫자가 여백과 함께 들어간다.
pub(crate) fn excel_width(chars: f64) -> f64 {
    ((chars * 7.0 + 5.0) / 7.0 * 256.0).trunc() / 256.0
}

/// `YYYY-MM-DDTHH:MM:SSZ` 꼴이고 각 칸이 범위 안인지.
pub(crate) fn is_w3cdtf_utc(s: &str) -> bool {
    let b = s.as_bytes();
    if b.len() != 20 {
        return false;
    }
    let digits_at = |range: std::ops::Range<usize>| -> Option<u32> {
        let part = b.get(range)?;
        if !part.iter().all(u8::is_ascii_digit) {
            return None;
        }
        Some(
            part.iter()
                .fold(0u32, |acc, &d| acc * 10 + u32::from(d - b'0')),
        )
    };
    let seps = b[4] == b'-'
        && b[7] == b'-'
        && b[10] == b'T'
        && b[13] == b':'
        && b[16] == b':'
        && b[19] == b'Z';
    if !seps {
        return false;
    }
    match (
        digits_at(0..4),
        digits_at(5..7),
        digits_at(8..10),
        digits_at(11..13),
        digits_at(14..16),
        digits_at(17..19),
    ) {
        (Some(y), Some(mo), Some(d), Some(h), Some(mi), Some(se)) => {
            let leap = (y % 4 == 0 && y % 100 != 0) || y % 400 == 0;
            let days = match mo {
                1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
                4 | 6 | 9 | 11 => 30,
                2 if leap => 29,
                2 => 28,
                _ => 0,
            };
            y >= 1900 && d >= 1 && d <= days && h < 24 && mi < 60 && se < 60
        }
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cell_text(s: &str) -> String {
        let mut out = String::new();
        push_cell_text(&mut out, s);
        out
    }

    fn number(v: f64) -> String {
        let mut out = String::new();
        push_number(&mut out, v);
        out
    }

    #[test]
    fn col_names() {
        let names: Vec<String> = [0, 1, 25, 26, 27, 51, 52, 701, 702, 16_383]
            .iter()
            .map(|&c| crate::col_name(c))
            .collect();
        assert_eq!(
            names,
            ["A", "B", "Z", "AA", "AB", "AZ", "BA", "ZZ", "AAA", "XFD"]
        );
        // 한계 밖 번호도 panic 없이 이름을 만든다(오류 문장에 쓰인다).
        assert_eq!(crate::col_name(u32::MAX), "MWLQKWV");
        assert_eq!(crate::cell_name(1_048_575, 16_383), "XFD1048576");
    }

    #[test]
    fn cell_text_escapes() {
        assert_eq!(cell_text("평범한 글"), "평범한 글");
        assert_eq!(cell_text("<a & b>"), "&lt;a &amp; b&gt;");
        assert_eq!(cell_text("\"'"), "\"'");
        assert_eq!(cell_text("a\u{1}b\u{1F}"), "a_x0001_b_x001F_");
        assert_eq!(cell_text("줄\r\n바꿈\t탭"), "줄_x000D_\n바꿈\t탭");
        assert_eq!(
            cell_text("\u{FFFE}\u{FFFF}\u{FFFD}"),
            "_xFFFE__xFFFF_\u{FFFD}"
        );
        assert_eq!(cell_text("_x0041_"), "_x005F_x0041_");
        assert_eq!(cell_text("_x00G1_ _x12_ a_b"), "_x00G1_ _x12_ a_b");
        assert_eq!(cell_text("__x0001__"), "__x005F_x0001__");
        assert_eq!(cell_text("😀 ]]>"), "😀 ]]&gt;");
    }

    #[test]
    fn numbers_round_trip() {
        assert_eq!(number(0.0), "0");
        assert_eq!(number(-0.0), "0");
        assert_eq!(number(0.1), "0.1");
        assert_eq!(number(1.0), "1");
        assert_eq!(number(-2.5), "-2.5");
        assert_eq!(number(123456789.0), "123456789");
        assert_eq!(number(1e300), "1E300");
        assert_eq!(number(1.5e-7), "1.5E-7");
        assert_eq!(number(1e16), "1E16");
        assert_eq!(number(9_007_199_254_740_992.0), "9007199254740992");
        let samples = [
            1.0 / 3.0,
            f64::MAX,
            f64::MIN_POSITIVE,
            -f64::MAX,
            1e-5,
            9.999_999_999_999_998e15,
            0.000_012_345,
            std::f64::consts::PI,
            5e-324,
        ];
        for v in samples {
            let s = number(v);
            assert_eq!(
                s.parse::<f64>().unwrap().to_bits(),
                v.to_bits(),
                "{v} -> {s}"
            );
        }
    }

    #[test]
    fn width_formula() {
        assert_eq!(excel_width(10.0), 2742.0 / 256.0);
        assert_eq!(excel_width(0.0), 182.0 / 256.0);
    }

    #[test]
    fn w3cdtf() {
        assert!(is_w3cdtf_utc("2026-11-27T09:30:00Z"));
        assert!(is_w3cdtf_utc("2024-02-29T23:59:59Z"));
        assert!(!is_w3cdtf_utc("2023-02-29T00:00:00Z"));
        assert!(!is_w3cdtf_utc("2026-13-01T00:00:00Z"));
        assert!(!is_w3cdtf_utc("2026-11-27 09:30:00Z"));
        assert!(!is_w3cdtf_utc("2026-11-27T09:30:00+09:00"));
        assert!(!is_w3cdtf_utc("２026-11-27T09:30:00Z"));
        assert!(!is_w3cdtf_utc(""));
    }
}
