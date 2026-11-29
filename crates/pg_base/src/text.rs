//! 글자 처리: HTML·URL 이스케이프, 쿼리 문자열, 사람이 읽기 좋은 숫자 표기, 숫자 읽기·뽑기.

use std::fmt;

// ---------------------------------------------------------------------------
// HTML
// ---------------------------------------------------------------------------

/// HTML 본문이나 속성값에 넣을 수 있게 `&`, `<`, `>`, `"`, `'`를 문자 참조로 바꾼다.
///
/// ```
/// assert_eq!(pg_base::text::html_escape("<a href='x'>R&D</a>"),
///            "&lt;a href=&#39;x&#39;&gt;R&amp;D&lt;/a&gt;");
/// ```
pub fn html_escape(text: &str) -> String {
    let mut out = String::with_capacity(text.len() + text.len() / 8);
    for c in text.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&#39;"),
            _ => out.push(c),
        }
    }
    out
}

// ---------------------------------------------------------------------------
// 퍼센트 인코딩과 쿼리 문자열
// ---------------------------------------------------------------------------

/// [`percent_decode`]의 오류.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PercentDecodeError {
    /// `%` 뒤에 16진수 두 자리가 오지 않았다. `offset`은 그 `%`의 바이트 위치다.
    BadEscape {
        /// 문제가 된 `%`의 바이트 위치.
        offset: usize,
    },
    /// 풀어낸 바이트가 올바른 UTF-8이 아니다. `valid_up_to`는 풀어낸 결과에서 올바른 부분의 길이다.
    InvalidUtf8 {
        /// 풀어낸 바이트 가운데 앞에서부터 올바른 UTF-8인 길이.
        valid_up_to: usize,
    },
}

impl fmt::Display for PercentDecodeError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            PercentDecodeError::BadEscape { offset } => write!(
                f,
                "퍼센트 인코딩이 잘못되었습니다(바이트 위치 {offset}): % 뒤에는 16진수 두 자리가 와야 합니다."
            ),
            PercentDecodeError::InvalidUtf8 { valid_up_to } => write!(
                f,
                "퍼센트 인코딩을 풀면 올바른 UTF-8 글자가 되지 않습니다(풀어낸 {valid_up_to}바이트 뒤)."
            ),
        }
    }
}

impl std::error::Error for PercentDecodeError {}

/// RFC 3986의 unreserved 글자(영문자, 숫자, `-`, `.`, `_`, `~`)만 남기고 나머지는 UTF-8 바이트마다
/// `%XX`(대문자 16진수)로 바꾼다. 공백은 `%20`이 된다.
///
/// ```
/// assert_eq!(pg_base::text::percent_encode("pad 한.tif"), "pad%20%ED%95%9C.tif");
/// ```
pub fn percent_encode(text: &str) -> String {
    const HEX: &[u8; 16] = b"0123456789ABCDEF";
    let mut out = String::with_capacity(text.len());
    for &b in text.as_bytes() {
        if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'.' | b'_' | b'~') {
            out.push(char::from(b));
        } else {
            out.push('%');
            out.push(char::from(HEX[usize::from(b >> 4)]));
            out.push(char::from(HEX[usize::from(b & 0x0F)]));
        }
    }
    out
}

/// `%XX`를 바이트로 풀고 UTF-8 글자로 읽는다.
///
/// - `%` 뒤에 16진수 두 자리(대소문자 무관)가 없으면 오류다.
/// - 풀어낸 결과가 올바른 UTF-8이 아니면 오류다.
/// - `+`는 그대로 둔다(공백으로 바꾸지 않는다). 폼 데이터는 [`parse_query`]를 쓴다.
/// - `%00` 같은 제어 문자도 그대로 풀린다. 결과를 파일 경로로 쓸 때는 호출하는 쪽에서 검사한다.
///
/// ```
/// use pg_base::text::percent_decode;
/// assert_eq!(percent_decode("a%20b+%ed%95%9C").as_deref(), Ok("a b+한"));
/// assert!(percent_decode("100%").is_err());
/// ```
pub fn percent_decode(text: &str) -> Result<String, PercentDecodeError> {
    let bytes = text.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while let Some(&b) = bytes.get(i) {
        if b != b'%' {
            out.push(b);
            i += 1;
            continue;
        }
        let high = bytes.get(i + 1).copied().and_then(hex_digit);
        let low = bytes.get(i + 2).copied().and_then(hex_digit);
        match (high, low) {
            (Some(high), Some(low)) => {
                out.push((high << 4) | low);
                i += 3;
            }
            _ => return Err(PercentDecodeError::BadEscape { offset: i }),
        }
    }
    String::from_utf8(out).map_err(|e| PercentDecodeError::InvalidUtf8 {
        valid_up_to: e.utf8_error().valid_up_to(),
    })
}

fn hex_digit(b: u8) -> Option<u8> {
    match b {
        b'0'..=b'9' => Some(b - b'0'),
        b'a'..=b'f' => Some(b - b'a' + 10),
        b'A'..=b'F' => Some(b - b'A' + 10),
        _ => None,
    }
}

/// URL의 쿼리 문자열(`?` 뒤, `?`는 빼고 넘긴다)이나 폼 본문을 `(이름, 값)` 목록으로 푼다.
///
/// - 조각은 `&`로 나누고, 조각 안에서는 첫 `=`로 이름과 값을 나눈다. `=`가 없으면 값은 빈 문자열이다.
/// - `+`는 공백으로 바꾼 뒤 `%XX`를 푼다(`%2B`는 `+`가 된다).
/// - 빈 조각과, 퍼센트 인코딩이 잘못되었거나 UTF-8이 아닌 조각은 건너뛴다.
/// - 같은 이름이 여러 번 나와도 모두 나온 순서대로 담는다.
///
/// ```
/// let q = pg_base::text::parse_query("a=1&b=%ED%95%9C+%EA%B8%80&bad=%zz&flag");
/// assert_eq!(q, [("a".to_owned(), "1".to_owned()),
///                ("b".to_owned(), "한 글".to_owned()),
///                ("flag".to_owned(), String::new())]);
/// ```
pub fn parse_query(query: &str) -> Vec<(String, String)> {
    let mut pairs = Vec::new();
    for piece in query.split('&') {
        if piece.is_empty() {
            continue;
        }
        let (name, value) = piece.split_once('=').unwrap_or((piece, ""));
        if let (Ok(name), Ok(value)) = (form_decode(name), form_decode(value)) {
            pairs.push((name, value));
        }
    }
    pairs
}

fn form_decode(text: &str) -> Result<String, PercentDecodeError> {
    if text.contains('+') {
        percent_decode(&text.replace('+', " "))
    } else {
        percent_decode(text)
    }
}

// ---------------------------------------------------------------------------
// 숫자 표기
// ---------------------------------------------------------------------------

/// 값을 유효 숫자 `digits`자리로 반올림해 사람이 읽기 좋게 쓴다.
///
/// - 지수 표기는 (반올림한 값의) 절댓값이 1e-4 미만이거나 1e9 이상일 때만 쓴다(`3.3691e-9`).
/// - 끝의 0과 필요 없는 소수점은 뗀다(`52.0000001`을 6자리로 쓰면 `52`).
/// - NaN은 `NaN`, 무한대는 `inf`, `-inf`, 0과 -0은 `0`이다.
/// - `digits`는 1~17로 맞춘다(0은 1로, 17보다 크면 17로).
/// - 사람이 읽을 글자를 만드는 함수다. `f64`의 최댓값 바로 아래에서는 반올림한 글자가 `f64` 범위를
///   넘을 수 있다(`1.79e308`을 2자리로 쓰면 `1.8e308`).
/// - 정확히 가운데인 값은 짝수 쪽으로 반올림한다(`2.5`를 1자리로 쓰면 `2`). 다만 `0.15`처럼
///   2진수로 정확히 담기지 않는 값은 실제로 담긴 값(0.1499999…)을 기준으로 반올림한다.
///
/// ```
/// use pg_base::text::format_sig;
/// assert_eq!(format_sig(0.907571211037, 6), "0.907571");
/// assert_eq!(format_sig(3.3691e-9, 5), "3.3691e-9");
/// assert_eq!(format_sig(52.0000001, 6), "52");
/// assert_eq!(format_sig(1234567.0, 3), "1230000");
/// ```
pub fn format_sig(value: f64, digits: usize) -> String {
    if value.is_nan() {
        return "NaN".to_owned();
    }
    if value.is_infinite() {
        return if value > 0.0 { "inf" } else { "-inf" }.to_owned();
    }
    if value == 0.0 {
        return "0".to_owned();
    }
    let digits = digits.clamp(1, 17);
    // 표준 라이브러리가 정확한 값을 기준으로 반올림한 "d.ddde±x" 꼴을 만든다.
    let scientific = format!("{:.*e}", digits - 1, value.abs());
    let Some((mantissa, exponent)) = scientific.split_once('e') else {
        return scientific;
    };
    let Ok(exponent) = exponent.parse::<i32>() else {
        return scientific;
    };
    let mut significant: String = mantissa.chars().filter(char::is_ascii_digit).collect();
    while significant.len() > 1 && significant.ends_with('0') {
        significant.pop();
    }
    let (first, rest) = significant.split_at(significant.len().min(1));

    let mut out = String::with_capacity(significant.len() + 8);
    if value < 0.0 {
        out.push('-');
    }
    if !(-4..9).contains(&exponent) {
        // 지수 표기: 첫 자리 뒤에 소수점
        out.push_str(first);
        if !rest.is_empty() {
            out.push('.');
            out.push_str(rest);
        }
        out.push('e');
        out.push_str(&exponent.to_string());
    } else if exponent >= 0 {
        // 정수부가 exponent + 1자리
        let int_len = usize::try_from(exponent).unwrap_or(0) + 1;
        if significant.len() <= int_len {
            out.push_str(&significant);
            out.extend(std::iter::repeat_n('0', int_len - significant.len()));
        } else {
            let (int_part, frac_part) = significant.split_at(int_len);
            out.push_str(int_part);
            out.push('.');
            out.push_str(frac_part);
        }
    } else {
        // 0.000ddd 꼴
        out.push_str("0.");
        let zeros = usize::try_from(-exponent - 1).unwrap_or(0);
        out.extend(std::iter::repeat_n('0', zeros));
        out.push_str(&significant);
    }
    out
}

// ---------------------------------------------------------------------------
// 숫자 읽기
// ---------------------------------------------------------------------------

/// 글자 전체가 숫자 하나일 때 그 값을 돌려준다. 장비 정보의 `키=값`에서 값을 읽을 때 쓴다.
///
/// 앞뒤 공백을 떼고 `0.9075`, `9.07e-001`, `+3`, `-1.5E3`, `.5`, `5.`를 읽는다.
/// 숫자 뒤에 다른 글자가 붙으면(`30 kV`) `None`이다. `inf`, `nan`, 16진수, 빈 문자열,
/// 쉼표가 든 수(`1,234`)도 `None`이다. `1e999`처럼 `f64` 범위를 넘는 수도 `None`이다.
///
/// ```
/// use pg_base::text::parse_number_lenient;
/// assert_eq!(parse_number_lenient(" 9.07e-001 "), Some(0.907));
/// assert_eq!(parse_number_lenient("30 kV"), None);
/// ```
pub fn parse_number_lenient(text: &str) -> Option<f64> {
    let trimmed = text.trim();
    let b = trimmed.as_bytes();
    let mut i = usize::from(matches!(b.first(), Some(b'+' | b'-')));
    let int_end = skip_digits(b, i);
    let mut mantissa_digits = int_end - i;
    i = int_end;
    if b.get(i) == Some(&b'.') {
        let frac_end = skip_digits(b, i + 1);
        mantissa_digits += frac_end - (i + 1);
        i = frac_end;
    }
    if mantissa_digits == 0 {
        return None;
    }
    if matches!(b.get(i), Some(b'e' | b'E')) {
        let mut k = i + 1;
        if matches!(b.get(k), Some(b'+' | b'-')) {
            k += 1;
        }
        let exp_end = skip_digits(b, k);
        if exp_end == k {
            return None;
        }
        i = exp_end;
    }
    if i != b.len() {
        return None;
    }
    // 위에서 꼴을 확인했으므로 표준 라이브러리의 변환이 "inf"나 "nan"을 받을 일은 없다.
    trimmed.parse::<f64>().ok().filter(|v| v.is_finite())
}

/// `from`부터 이어지는 ASCII 숫자를 지난 위치를 돌려준다.
fn skip_digits(b: &[u8], from: usize) -> usize {
    let mut i = from;
    while b.get(i).is_some_and(u8::is_ascii_digit) {
        i += 1;
    }
    i
}

fn is_digit_at(b: &[u8], i: usize) -> bool {
    b.get(i).is_some_and(u8::is_ascii_digit)
}

/// [`extract_numbers`]가 찾은 숫자 하나.
#[derive(Debug, Clone, PartialEq)]
pub struct NumberToken {
    /// 숫자가 시작하는 바이트 위치.
    pub start: usize,
    /// 숫자가 끝난 바로 다음 바이트 위치. `line[start..end]`가 `text`다.
    pub end: usize,
    /// 원문에서 잘라 낸 글자 그대로(부호·지수 포함).
    pub text: String,
    /// 읽은 값. 언제나 유한하다.
    pub value: f64,
}

/// 한 줄의 글자에서 숫자를 모두 찾아 나온 순서대로 돌려준다.
///
/// 장비 정보의 줄에서 이름을 모르는 값(예: CD)을 찾을 때 쓴다. 부호, 소수, 지수 표기를 읽는다.
///
/// ```
/// use pg_base::text::extract_numbers;
/// let found = extract_numbers("CD: 512.3 nm (1024, 884) =5.123e-07");
/// let texts: Vec<&str> = found.iter().map(|t| t.text.as_str()).collect();
/// assert_eq!(texts, ["512.3", "1024", "884", "5.123e-07"]);
/// assert_eq!(found[3].value, 5.123e-7);
/// assert!(extract_numbers("StageTb2 T2 IMG_0012.tif").is_empty());
/// ```
///
/// 규칙:
/// 1. 숫자의 꼴은 `[부호] (숫자 [. 숫자] | . 숫자) [e [부호] 숫자]`다. 문장 끝의 점(`5.`)은 넣지 않는다.
/// 2. **식별자에 붙은 숫자는 뽑지 않는다.** 숫자 바로 앞이 영문자나 밑줄이면 그 숫자와, 이어지는
///    영문자·숫자·밑줄을 통째로 건너뛴다(`StageTb2`, `T2`, `IMG_0012.tif`, `v1.2.3`).
///    다만 `1024x884`처럼 숫자 사이에 낀 `x` 하나는 곱하기 표시로 보고 뒤의 숫자도 뽑는다.
/// 3. `+`, `-`는 그 앞이 줄의 처음, 공백, `=`, `:`, `(`, `,`, 따옴표 같은 글자일 때만 부호로 본다.
///    앞이 글자·숫자·밑줄이거나 `)`, `]`, `}`, `%`, `°`이면 이음표로 본다
///    (`2026-11-27`은 2026, 11, 27이고 `5-10`은 5, 10이다).
/// 4. 점이 둘 이상 이어진 숫자(`5.5.0.2917`, `27.11.2026`, `127.0.0.1`)는 소수가 아니라
///    점으로 나눈 정수 여러 개로 뽑는다.
/// 5. `0x1F` 같은 16진수는 통째로 건너뛴다.
/// 6. `1e999`처럼 `f64` 범위를 넘는 숫자는 뽑지 않는다.
///
/// 숫자 뒤에 글자가 붙은 것(`30kV`, `512.3nm`, `600i`)은 숫자만 뽑는다.
pub fn extract_numbers(line: &str) -> Vec<NumberToken> {
    let b = line.as_bytes();
    let mut tokens = Vec::new();
    let mut i = 0;
    while let Some(&c) = b.get(i) {
        let starts_here =
            c.is_ascii_digit() || (c == b'.' && is_digit_at(b, i + 1) && dot_may_start(b, i));
        if !starts_here {
            i += 1;
            continue;
        }
        let body = i;

        // 점으로 이어진 숫자 묶음을 끝까지 읽는다: 숫자* (. 숫자+)*
        let mut end = skip_digits(b, body);
        let mut dots = 0;
        while b.get(end) == Some(&b'.') && is_digit_at(b, end + 1) {
            dots += 1;
            end = skip_digits(b, end + 1);
        }
        let dotted_chain = dots >= 2;

        // 지수는 e 뒤에 (부호와) 숫자가 실제로 있을 때만 숫자의 일부다.
        if !dotted_chain && matches!(b.get(end), Some(b'e' | b'E')) {
            let mut k = end + 1;
            if matches!(b.get(k), Some(b'+' | b'-')) {
                k += 1;
            }
            if is_digit_at(b, k) {
                end = skip_digits(b, k);
            }
        }

        if attached_to_identifier(b, body) {
            i = skip_word(b, end);
            continue;
        }

        if dotted_chain {
            // 묶음마다 따로 뽑는다(부호는 붙이지 않는다).
            let mut group = body;
            while group < end {
                let group_end = skip_digits(b, group);
                if group_end > group {
                    push_token(&mut tokens, line, group, group_end);
                }
                group = group_end + 1; // 점을 건너뛴다
            }
            i = end;
            continue;
        }

        let is_hex_prefix = end == body + 1
            && c == b'0'
            && matches!(b.get(end), Some(b'x' | b'X'))
            && b.get(end + 1).is_some_and(u8::is_ascii_hexdigit);
        if is_hex_prefix {
            i = skip_word(b, end);
            continue;
        }

        let start = if sign_belongs(line, body) {
            body - 1
        } else {
            body
        };
        push_token(&mut tokens, line, start, end);
        i = end;
    }
    tokens
}

/// 점으로 시작하는 숫자(`.5`)를 여기서 시작해도 되는지. 앞이 글자·숫자·밑줄·점이면 안 된다
/// (`file.5`, `1e5.5`, `..5`의 점은 소수점이 아니다).
fn dot_may_start(b: &[u8], dot: usize) -> bool {
    match dot.checked_sub(1).and_then(|p| b.get(p)) {
        None => true,
        Some(&prev) => !(prev.is_ascii_alphanumeric() || prev == b'_' || prev == b'.'),
    }
}

/// 숫자 바로 앞이 영문자·밑줄이라 식별자의 일부로 봐야 하는지.
fn attached_to_identifier(b: &[u8], body: usize) -> bool {
    let Some(prev_at) = body.checked_sub(1) else {
        return false;
    };
    let Some(&prev) = b.get(prev_at) else {
        return false;
    };
    if !(prev.is_ascii_alphabetic() || prev == b'_') {
        return false;
    }
    // "1024x884": 숫자 사이에 낀 x 하나는 곱하기 표시로 본다.
    let between_digits = matches!(prev, b'x' | b'X')
        && prev_at
            .checked_sub(1)
            .is_some_and(|before| is_digit_at(b, before));
    !between_digits
}

/// `from`부터 이어지는 영문자·숫자·밑줄을 지난 위치를 돌려준다.
fn skip_word(b: &[u8], from: usize) -> usize {
    let mut i = from;
    while b
        .get(i)
        .is_some_and(|c| c.is_ascii_alphanumeric() || *c == b'_')
    {
        i += 1;
    }
    i
}

/// `body` 바로 앞의 `+`/`-`가 이 숫자의 부호인지.
fn sign_belongs(line: &str, body: usize) -> bool {
    let Some(sign_at) = body.checked_sub(1) else {
        return false;
    };
    if !matches!(line.as_bytes().get(sign_at), Some(b'+' | b'-')) {
        return false;
    }
    // 부호는 ASCII라서 그 위치는 글자의 경계다.
    match line
        .get(..sign_at)
        .and_then(|head| head.chars().next_back())
    {
        None => true,
        Some(before) => {
            !(before.is_alphanumeric() || matches!(before, '_' | ')' | ']' | '}' | '%' | '°'))
        }
    }
}

fn push_token(tokens: &mut Vec<NumberToken>, line: &str, start: usize, end: usize) {
    let Some(text) = line.get(start..end) else {
        return;
    };
    if let Ok(value) = text.parse::<f64>()
        && value.is_finite()
    {
        tokens.push(NumberToken {
            start,
            end,
            text: text.to_owned(),
            value,
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn html_escape_replaces_the_five_characters() {
        assert_eq!(html_escape(""), "");
        assert_eq!(html_escape("plain 한글"), "plain 한글");
        assert_eq!(html_escape("&<>\"'"), "&amp;&lt;&gt;&quot;&#39;");
        assert_eq!(html_escape("&amp;"), "&amp;amp;");
        assert_eq!(
            html_escape("<img src=x onerror='alert(1)'>"),
            "&lt;img src=x onerror=&#39;alert(1)&#39;&gt;"
        );
    }

    #[test]
    fn percent_encode_keeps_only_unreserved() {
        assert_eq!(percent_encode(""), "");
        assert_eq!(
            percent_encode("AZaz09-._~"),
            "AZaz09-._~",
            "unreserved는 그대로"
        );
        assert_eq!(percent_encode(" "), "%20");
        assert_eq!(
            percent_encode("a+b&c=d/e?f#g%"),
            "a%2Bb%26c%3Dd%2Fe%3Ff%23g%25"
        );
        assert_eq!(percent_encode("한"), "%ED%95%9C");
        assert_eq!(percent_encode("\u{1F600}"), "%F0%9F%98%80");
        assert_eq!(percent_encode("\0\n\u{7F}"), "%00%0A%7F");
        assert_eq!(
            percent_encode("!*'();:@$,[]"),
            "%21%2A%27%28%29%3B%3A%40%24%2C%5B%5D"
        );
    }

    #[test]
    fn percent_decode_round_trips_every_scalar_class() {
        let samples = [
            "",
            "plain",
            "a b+c",
            "한글 경로/파일 이름.tif",
            "\u{0}\u{7F}\u{80}\u{7FF}\u{800}\u{FFFF}\u{10000}\u{10FFFF}",
            "%25%2B",
        ];
        for s in samples {
            assert_eq!(percent_decode(&percent_encode(s)).as_deref(), Ok(s));
        }
    }

    #[test]
    fn percent_decode_rules() {
        assert_eq!(percent_decode("a%20b").as_deref(), Ok("a b"));
        assert_eq!(percent_decode("a+b").as_deref(), Ok("a+b"), "+는 그대로");
        assert_eq!(percent_decode("%ed%95%9c%ED%95%9C").as_deref(), Ok("한한"));
        assert_eq!(percent_decode("한%20글").as_deref(), Ok("한 글"));
        assert_eq!(percent_decode("%00").as_deref(), Ok("\0"));
        assert_eq!(
            percent_decode("%2525").as_deref(),
            Ok("%25"),
            "한 번만 푼다"
        );

        use PercentDecodeError::{BadEscape, InvalidUtf8};
        assert_eq!(percent_decode("%"), Err(BadEscape { offset: 0 }));
        assert_eq!(percent_decode("ab%2"), Err(BadEscape { offset: 2 }));
        assert_eq!(percent_decode("%zz"), Err(BadEscape { offset: 0 }));
        assert_eq!(percent_decode("%2x"), Err(BadEscape { offset: 0 }));
        assert_eq!(percent_decode("%+1"), Err(BadEscape { offset: 0 }));
        assert_eq!(percent_decode("a%%41"), Err(BadEscape { offset: 1 }));
        assert_eq!(percent_decode("%한"), Err(BadEscape { offset: 0 }));
        assert_eq!(percent_decode("%FF"), Err(InvalidUtf8 { valid_up_to: 0 }));
        assert_eq!(
            percent_decode("ab%ED%95"),
            Err(InvalidUtf8 { valid_up_to: 2 })
        );
        assert_eq!(
            percent_decode("%C0%AF"),
            Err(InvalidUtf8 { valid_up_to: 0 })
        );
        // 서로게이트를 UTF-8처럼 인코딩한 것(CESU-8)도 거부한다.
        assert_eq!(
            percent_decode("%ED%A0%80"),
            Err(InvalidUtf8 { valid_up_to: 0 })
        );
        // 끊긴 글자 뒤에 온전한 글자가 와도 이어 붙지 않는다.
        assert_eq!(
            percent_decode("%ED%95한"),
            Err(InvalidUtf8 { valid_up_to: 0 })
        );
        assert!(
            percent_decode("%")
                .unwrap_err()
                .to_string()
                .contains("16진수")
        );
        assert!(
            percent_decode("%FF")
                .unwrap_err()
                .to_string()
                .contains("UTF-8")
        );
    }

    fn pairs(list: &[(&str, &str)]) -> Vec<(String, String)> {
        list.iter()
            .map(|(k, v)| ((*k).to_owned(), (*v).to_owned()))
            .collect()
    }

    #[test]
    fn parse_query_rules() {
        assert_eq!(parse_query(""), pairs(&[]));
        assert_eq!(
            parse_query("a=1&b=%ED%95%9C"),
            pairs(&[("a", "1"), ("b", "한")])
        );
        assert_eq!(
            parse_query("a=1+2&b+c=d"),
            pairs(&[("a", "1 2"), ("b c", "d")])
        );
        assert_eq!(parse_query("a=1%2B2"), pairs(&[("a", "1+2")]));
        assert_eq!(parse_query("flag&x="), pairs(&[("flag", ""), ("x", "")]));
        assert_eq!(parse_query("a=b=c"), pairs(&[("a", "b=c")]));
        assert_eq!(parse_query("&&a=1&&"), pairs(&[("a", "1")]));
        assert_eq!(parse_query("=v"), pairs(&[("", "v")]));
        assert_eq!(
            parse_query("a=1&a=2&a=1"),
            pairs(&[("a", "1"), ("a", "2"), ("a", "1")])
        );
        // 잘못된 조각만 건너뛴다.
        assert_eq!(
            parse_query("a=%zz&b=2&%FF=3&c=%ED%95&d=4"),
            pairs(&[("b", "2"), ("d", "4")])
        );
        assert_eq!(parse_query("이름=값"), pairs(&[("이름", "값")]));
        // '?'는 떼고 넘겨야 한다. 넘기면 이름의 일부가 된다.
        assert_eq!(parse_query("?a=1"), pairs(&[("?a", "1")]));
        assert_eq!(parse_query("a=1;b=2"), pairs(&[("a", "1;b=2")]));
    }

    #[test]
    fn format_sig_examples_from_the_spec() {
        assert_eq!(format_sig(0.907571211037, 6), "0.907571");
        assert_eq!(format_sig(3.3691e-9, 5), "3.3691e-9");
        assert_eq!(format_sig(52.0000001, 6), "52");
        assert_eq!(format_sig(1234567.0, 3), "1230000");
    }

    #[test]
    fn format_sig_special_values() {
        assert_eq!(format_sig(f64::NAN, 6), "NaN");
        assert_eq!(format_sig(f64::INFINITY, 6), "inf");
        assert_eq!(format_sig(f64::NEG_INFINITY, 6), "-inf");
        assert_eq!(format_sig(0.0, 6), "0");
        assert_eq!(format_sig(-0.0, 6), "0");
        assert_eq!(format_sig(5e-324, 3), "4.94e-324");
        assert_eq!(format_sig(f64::MAX, 4), "1.798e308");
        assert_eq!(format_sig(f64::MIN, 17), "-1.7976931348623157e308");
    }

    #[test]
    fn format_sig_notation_thresholds() {
        // 1e-4 이상 1e9 미만은 소수 표기
        assert_eq!(format_sig(0.0001, 3), "0.0001");
        assert_eq!(format_sig(0.000123456, 3), "0.000123");
        assert_eq!(format_sig(0.00009999, 4), "9.999e-5");
        assert_eq!(format_sig(999_999_999.0, 9), "999999999");
        assert_eq!(format_sig(1e9, 3), "1e9");
        assert_eq!(format_sig(1.5e10, 3), "1.5e10");
        assert_eq!(format_sig(-2.5e-7, 3), "-2.5e-7");
        // 반올림한 값으로 표기를 고른다.
        assert_eq!(format_sig(999_999_999.9, 3), "1e9");
        assert_eq!(format_sig(0.000099999, 2), "0.0001");
        assert_eq!(format_sig(123_456_789.0, 3), "123000000");
    }

    #[test]
    fn format_sig_rounding_and_trimming() {
        assert_eq!(format_sig(1.0, 6), "1");
        assert_eq!(format_sig(-1.0, 1), "-1");
        assert_eq!(format_sig(100.0, 1), "100");
        assert_eq!(format_sig(1.5, 6), "1.5");
        assert_eq!(format_sig(9.9996, 4), "10");
        assert_eq!(format_sig(9.9994, 4), "9.999");
        assert_eq!(format_sig(0.99996, 4), "1");
        assert_eq!(format_sig(-0.012345, 2), "-0.012");
        assert_eq!(format_sig(52.0000001, 10), "52.0000001");
        assert_eq!(format_sig(5.2083e-9, 3), "5.21e-9");
        assert_eq!(format_sig(30000.0, 6), "30000");
        assert_eq!(format_sig(0.1 + 0.2, 17), "0.30000000000000004");
        assert_eq!(format_sig(0.1 + 0.2, 16), "0.3");
        // 정확히 가운데는 짝수 쪽으로
        assert_eq!(format_sig(2.5, 1), "2");
        assert_eq!(format_sig(3.5, 1), "4");
        assert_eq!(format_sig(0.125, 2), "0.12");
        assert_eq!(format_sig(0.375, 2), "0.38");
        // 자릿수는 1~17로 맞춘다.
        assert_eq!(format_sig(1234.5678, 0), "1000");
        assert_eq!(format_sig(0.1, 40), "0.10000000000000001");
        assert_eq!(format_sig(0.1, usize::MAX), "0.10000000000000001");
    }

    #[test]
    fn parse_number_lenient_accepts_plain_numbers() {
        assert_eq!(parse_number_lenient("0.9075"), Some(0.9075));
        assert_eq!(parse_number_lenient("9.07e-001"), Some(0.907));
        assert_eq!(parse_number_lenient("+3"), Some(3.0));
        assert_eq!(parse_number_lenient("-1.5E3"), Some(-1500.0));
        assert_eq!(parse_number_lenient(".5"), Some(0.5));
        assert_eq!(parse_number_lenient("5."), Some(5.0));
        assert_eq!(parse_number_lenient("-.5e1"), Some(-5.0));
        assert_eq!(parse_number_lenient("5.e2"), Some(500.0));
        assert_eq!(parse_number_lenient("  \t52\r\n"), Some(52.0));
        assert_eq!(parse_number_lenient("\u{3000}7\u{A0}"), Some(7.0));
        assert_eq!(parse_number_lenient("0012"), Some(12.0));
        assert_eq!(parse_number_lenient("1e+5"), Some(1e5));
        assert_eq!(parse_number_lenient("5.2083e-09"), Some(5.2083e-9));
        assert_eq!(parse_number_lenient("1e-999"), Some(0.0));
        assert_eq!(
            parse_number_lenient("-0").map(f64::to_bits),
            Some((-0.0_f64).to_bits())
        );
        assert_eq!(
            parse_number_lenient("123456789012345678901234567890"),
            Some(1.2345678901234568e29)
        );
    }

    #[test]
    fn parse_number_lenient_rejects_everything_else() {
        for bad in [
            "",
            " ",
            "30 kV",
            "30kV",
            "1 2",
            "inf",
            "-inf",
            "+Infinity",
            "nan",
            "NaN",
            "0x10",
            "0X1F",
            "1e",
            "1e+",
            "e5",
            ".",
            "+",
            "-",
            "+.",
            ".e5",
            "--1",
            "+-1",
            "1.2.3",
            "1,234",
            "1_000",
            "1e5.5",
            "1e5e5",
            "５",
            "1f",
            "1d",
            "1e999",
            "-1e999",
            "$5",
            "5%",
            "(5)",
            "1 e5",
            "1e 5",
            "1. 5",
            "- 5",
            "true",
            "一",
        ] {
            assert_eq!(parse_number_lenient(bad), None, "{bad:?}");
        }
    }

    fn texts(line: &str) -> Vec<String> {
        extract_numbers(line).into_iter().map(|t| t.text).collect()
    }

    fn values(line: &str) -> Vec<f64> {
        extract_numbers(line).into_iter().map(|t| t.value).collect()
    }

    #[test]
    fn extract_numbers_examples_from_the_spec() {
        assert_eq!(texts("=5.123e-07"), ["5.123e-07"]);
        assert_eq!(values("=5.123e-07"), [5.123e-7]);
        assert_eq!(texts("CD: 512.3 nm"), ["512.3"]);
        assert_eq!(texts("(1024, 884)"), ["1024", "884"]);
        assert!(texts("StageTb2").is_empty());
        assert!(texts("T2").is_empty());
        assert!(texts("IMG_0012.tif").is_empty());
    }

    #[test]
    fn extract_numbers_reports_positions() {
        let line = "폭 CD: 512.3 nm, 높이=-4e-7";
        let found = extract_numbers(line);
        assert_eq!(found.len(), 2);
        for token in &found {
            assert_eq!(&line[token.start..token.end], token.text);
        }
        assert_eq!(found[0].value, 512.3);
        assert_eq!(found[0].start, line.find("512.3").unwrap());
        assert_eq!(found[1].text, "-4e-7");
        assert_eq!(found[1].value, -4e-7);
        assert_eq!(found[1].end, line.len());
    }

    #[test]
    fn extract_numbers_from_device_metadata_lines() {
        assert_eq!(texts("PixelWidth=5.2083e-09"), ["5.2083e-09"]);
        assert_eq!(texts("StageTa=0.907571211037"), ["0.907571211037"]);
        assert_eq!(texts("StageTb2=0.5"), ["0.5"]);
        assert_eq!(texts("HV=30000"), ["30000"]);
        assert_eq!(texts("TiltCorrectionAngle=-0.663225"), ["-0.663225"]);
        assert_eq!(texts("Date=11/27/2026"), ["11", "27", "2026"]);
        assert_eq!(texts("Time=10:23:45 AM"), ["10", "23", "45"]);
        assert_eq!(texts("Scan=PIA 2.0"), ["2.0"]);
        assert_eq!(texts("SystemType=Helios NanoLab 600i"), ["600"]);
        assert!(texts("Dnumber=D9408").is_empty());
        assert_eq!(texts("CD1=512.3nm"), ["512.3"]);
        assert_eq!(texts("<Length unit=\"nm\">512.3</Length>"), ["512.3"]);
        assert_eq!(texts("<Tilt value=\"-0.5\"/>"), ["-0.5"]);
        assert_eq!(texts("HFW=5.12e-06;VFW=3.41E-06"), ["5.12e-06", "3.41E-06"]);
        assert_eq!(texts("Mag=10000x"), ["10000"]);
        assert_eq!(texts("Voltage: 30kV, 5eV"), ["30", "5"]);
    }

    #[test]
    fn extract_numbers_identifier_rule() {
        assert!(texts("abc123").is_empty());
        assert!(texts("_12").is_empty());
        assert!(texts("x1y2z3").is_empty());
        assert!(texts("T2.5").is_empty());
        assert!(texts("v1.2.3").is_empty());
        assert!(texts("T1x2").is_empty());
        assert!(texts("T100x200").is_empty());
        assert_eq!(texts("T2 5"), ["5"]);
        assert_eq!(texts("a1 b2 3"), ["3"]);
        // 한글 뒤의 숫자는 뽑는다(영문자·밑줄만 식별자로 본다).
        assert_eq!(texts("폭512nm"), ["512"]);
        // 숫자 사이에 낀 x는 곱하기 표시로 본다.
        assert_eq!(texts("1024x884"), ["1024", "884"]);
        assert_eq!(texts("3072X2048 px"), ["3072", "2048"]);
        assert_eq!(texts("2x3x4"), ["2", "3", "4"]);
        assert_eq!(texts("1024 x 884"), ["1024", "884"]);
        assert_eq!(texts("1024×884"), ["1024", "884"]);
        assert_eq!(texts("xx5"), Vec::<String>::new());
        assert_eq!(texts("x5"), Vec::<String>::new());
    }

    #[test]
    fn extract_numbers_sign_rule() {
        assert_eq!(texts("-5"), ["-5"]);
        assert_eq!(texts("+5"), ["+5"]);
        assert_eq!(values("+5"), [5.0]);
        assert_eq!(texts("x=-5.5"), ["-5.5"]);
        assert_eq!(texts("(-3, +4)"), ["-3", "+4"]);
        assert_eq!(texts("a: -.5"), ["-.5"]);
        assert_eq!(values("a: -.5"), [-0.5]);
        assert_eq!(texts("5 -3"), ["5", "-3"]);
        assert_eq!(texts("5--3"), ["5", "-3"]);
        // 이음표로 보는 경우
        assert_eq!(texts("2026-11-27"), ["2026", "11", "27"]);
        assert_eq!(texts("5-10 nm"), ["5", "10"]);
        assert_eq!(texts("5 - 10"), ["5", "10"]);
        assert_eq!(texts("Cu-64"), ["64"]);
        assert_eq!(texts("T-2"), ["2"]);
        assert_eq!(texts("pad_a-3"), ["3"]);
        assert_eq!(texts("f(x)-1"), ["1"]);
        assert_eq!(texts("[0]-1"), ["0", "1"]);
        assert_eq!(texts("50%-60%"), ["50", "60"]);
        assert_eq!(texts("52°-0°"), ["52", "0"]);
        assert_eq!(texts("값-5"), ["5"]);
        assert_eq!(texts("1e5-2"), ["1e5", "2"]);
        // 지수의 부호는 숫자의 일부다.
        assert_eq!(texts("1e-5"), ["1e-5"]);
        assert_eq!(texts("2E+3"), ["2E+3"]);
    }

    #[test]
    fn extract_numbers_decimal_and_exponent_shapes() {
        assert_eq!(texts(".5"), [".5"]);
        assert_eq!(values(".5"), [0.5]);
        assert_eq!(texts("5."), ["5"]);
        assert_eq!(texts("값은 5. 다음"), ["5"]);
        assert_eq!(texts("0012"), ["0012"]);
        assert_eq!(values("0012"), [12.0]);
        assert_eq!(texts("5e"), ["5"]);
        assert_eq!(texts("5e+"), ["5"]);
        assert_eq!(texts("5em"), ["5"]);
        assert_eq!(texts("1.5e3x"), ["1.5e3"]);
        assert_eq!(texts("file.5"), ["5"]);
        assert_eq!(texts("5..7"), ["5", "7"]);
        assert_eq!(texts("1e5.5"), ["1e5", "5"]);
        assert_eq!(texts("1,234,567"), ["1", "234", "567"]);
        assert_eq!(texts("3.0e-7m"), ["3.0e-7"]);
        assert_eq!(values("1e999 2"), [2.0]);
        assert_eq!(values("-1e999"), Vec::<f64>::new());
        assert_eq!(
            values("123456789012345678901234567890"),
            [1.2345678901234568e29]
        );
    }

    #[test]
    fn extract_numbers_dotted_chains_and_hex() {
        assert_eq!(texts("Software=5.5.0.2917"), ["5", "5", "0", "2917"]);
        assert_eq!(
            texts("27.11.2026 10:23:45"),
            ["27", "11", "2026", "10", "23", "45"]
        );
        assert_eq!(texts("127.0.0.1:8080"), ["127", "0", "0", "1", "8080"]);
        assert_eq!(texts("-1.2.3"), ["1", "2", "3"]);
        assert_eq!(texts("1.2.3e5"), ["1", "2", "3"]);
        assert_eq!(texts("10:23:45.123"), ["10", "23", "45.123"]);
        assert_eq!(texts("1.5."), ["1.5"]);
        let found = extract_numbers("a 5.5.0 b");
        assert_eq!(
            found.iter().map(|t| (t.start, t.end)).collect::<Vec<_>>(),
            [(2, 3), (4, 5), (6, 7)]
        );
        assert!(texts("0x1F").is_empty());
        assert!(texts("Flags=0X00ff").is_empty());
        assert!(texts("-0x10").is_empty());
        assert_eq!(texts("0x1F 7"), ["7"]);
        assert_eq!(texts("0xyz"), ["0"]);
        assert_eq!(texts("0 x 5"), ["0", "5"]);
        assert_eq!(texts("10x5"), ["10", "5"]);
    }

    #[test]
    fn extract_numbers_handles_odd_input_without_panicking() {
        assert!(extract_numbers("").is_empty());
        assert!(extract_numbers("....").is_empty());
        assert!(extract_numbers("+-+-").is_empty());
        assert!(extract_numbers("eEeE..--").is_empty());
        assert_eq!(texts("-"), Vec::<String>::new());
        assert_eq!(texts("9"), ["9"]);
        assert_eq!(texts("\u{1F600}5\u{1F600}"), ["5"]);
        assert_eq!(
            texts("−5"),
            ["5"],
            "유니코드 빼기 기호(U+2212)는 부호로 보지 않는다"
        );
        let long = "1".repeat(100_000);
        assert_eq!(
            extract_numbers(&long).len(),
            0,
            "f64 범위를 넘으면 뽑지 않는다"
        );
        let many = "1 ".repeat(50_000);
        assert_eq!(extract_numbers(&many).len(), 50_000);
    }
}
