//! JSON 값: 만들기, 직렬화, 파싱.
//!
//! - [`Value`]는 JSON 값 하나다. 객체는 `Vec<(String, Value)>`로 담아서 넣은 순서가 그대로 나온다.
//!   같은 값을 직렬화하면 언제나 같은 글자가 나온다(결정적 출력).
//! - [`Value::parse`]는 RFC 8259 문법만 받아들인다. 주석, 마지막 쉼표, 작은따옴표, `NaN`,
//!   맨 앞의 BOM은 모두 오류다. 어떤 입력에도 panic하지 않고, 입력이 아무리 깊게 겹쳐 있어도
//!   스택을 더 쓰지 않는다.
//! - [`Value::to_json`]의 출력은 `<`, `>`, `&`, U+2028, U+2029를 `\u` 이스케이프로 내보내므로
//!   HTML의 `<script>` 안에 그대로 넣어도 안전하다.
//! - [`Obj`]는 순서를 지키는 객체 빌더다.
//!
//! # 숫자
//!
//! 숫자는 모두 `f64`로 담는다. 절댓값이 2^53 이상인 정수(예: 64비트 해시)는 `f64`에 빠짐없이
//! 담기지 않으니 문자열로 주고받는다. [`Value::as_i64`]와 [`Value::as_u64`]는 절댓값이 2^53보다
//! 작은 정수만 돌려준다.

use std::borrow::Cow;
use std::fmt::{self, Write as _};
use std::str::FromStr;

/// [`Value::parse`]가 받아들이는 배열·객체의 최대 중첩 깊이.
pub const MAX_DEPTH: usize = 128;

/// 2^53. 절댓값이 이보다 작은 정수는 `f64`에 빠짐없이 담긴다.
const EXACT_INT_LIMIT: f64 = 9_007_199_254_740_992.0;

/// JSON 값 하나.
///
/// 객체([`Value::Obj`])는 `(이름, 값)` 쌍을 넣은 순서대로 가진다.
#[derive(Debug, Clone, PartialEq, Default)]
pub enum Value {
    /// `null`
    #[default]
    Null,
    /// `true` 또는 `false`
    Bool(bool),
    /// 숫자. NaN과 무한대는 직렬화할 때 `null`이 된다.
    Num(f64),
    /// 문자열
    Str(String),
    /// 배열
    Arr(Vec<Value>),
    /// 객체. 넣은 순서를 지킨다.
    Obj(Vec<(String, Value)>),
}

impl Value {
    /// JSON 글자를 읽어 값을 만든다.
    ///
    /// RFC 8259를 엄격히 따른다.
    /// - 값 하나만 있어야 한다. 값 뒤에 공백이 아닌 글자가 남으면 오류다.
    /// - 배열·객체는 [`MAX_DEPTH`]단계까지만 겹칠 수 있다.
    /// - `\uXXXX`와 서로게이트 쌍을 풀고, 짝 없는 서로게이트는 거부한다.
    /// - 문자열 안의 이스케이프하지 않은 제어 문자(U+0000~U+001F)는 거부한다.
    /// - `012`, `1.`, `.5`, `+1`, `1e`, `NaN`, `Infinity` 같은 숫자는 거부한다.
    /// - `1e400`처럼 `f64` 범위를 넘는 숫자는 거부한다. 따라서 읽어 낸 숫자는 언제나 유한하다.
    /// - 객체에 같은 이름이 여러 번 나와도 받아들이고, 모든 쌍을 나온 순서대로 담는다.
    ///
    /// ```
    /// use pg_base::Value;
    ///
    /// let v = Value::parse(r#"{"pages": [1, 2], "name": "pad"}"#).unwrap();
    /// assert_eq!(v.get("pages").and_then(|p| p.at(1)).and_then(Value::as_i64), Some(2));
    ///
    /// let err = Value::parse("[1, 2,]").unwrap_err();
    /// assert_eq!(err.offset(), 6);
    /// ```
    pub fn parse(text: &str) -> Result<Value, JsonError> {
        Parser::new(text).parse_document()
    }

    /// 한 줄짜리 JSON 글자로 만든다(공백 없음).
    ///
    /// - 문자열의 `"`, `\`, 제어 문자(U+0000~U+001F, U+007F~U+009F)와 `<`, `>`, `&`,
    ///   U+2028, U+2029는 이스케이프한다. 그 밖의 글자(한글 포함)는 그대로 둔다.
    /// - NaN과 무한대는 `null`로 쓴다.
    /// - 절댓값이 2^53보다 작은 정수는 소수점 없이 쓴다(`52`). `-0.0`은 `0`으로 쓴다.
    /// - 나머지 숫자는 다시 읽으면 같은 `f64`가 되는 가장 짧은 표기로 쓴다.
    ///   절댓값이 1e17 이상이거나 1e-5 미만이면 지수 표기(`3.3691e-9`)를 쓴다.
    pub fn to_json(&self) -> String {
        let mut out = String::new();
        self.write_json(&mut out);
        out
    }

    /// 2칸 들여쓰기로 여러 줄에 걸쳐 쓴다. 줄 끝은 `\n`이고 맨 끝에는 줄 바꿈이 없다.
    ///
    /// 빈 배열과 빈 객체는 `[]`, `{}`로 쓴다. 이스케이프와 숫자 표기는 [`Value::to_json`]과 같다.
    pub fn to_json_pretty(&self) -> String {
        let mut out = String::new();
        self.write_json_pretty(&mut out);
        out
    }

    /// [`Value::to_json`]과 같은 글자를 `out` 뒤에 붙인다.
    pub fn write_json(&self, out: &mut String) {
        write_value(out, self, false, 0);
    }

    /// [`Value::to_json_pretty`]와 같은 글자를 `out` 뒤에 붙인다.
    pub fn write_json_pretty(&self, out: &mut String) {
        write_value(out, self, true, 0);
    }

    /// 객체에서 이름이 `key`인 값을 찾는다. 객체가 아니거나 그런 이름이 없으면 `None`.
    ///
    /// 같은 이름이 여러 번 있으면 **마지막** 것을 돌려준다
    /// (JavaScript의 `JSON.parse`, Python의 `json.loads`와 같은 규칙).
    pub fn get(&self, key: &str) -> Option<&Value> {
        match self {
            Value::Obj(pairs) => pairs.iter().rev().find(|(k, _)| k == key).map(|(_, v)| v),
            _ => None,
        }
    }

    /// 배열의 `index`번째(0부터) 값. 배열이 아니거나 범위를 벗어나면 `None`.
    pub fn at(&self, index: usize) -> Option<&Value> {
        match self {
            Value::Arr(items) => items.get(index),
            _ => None,
        }
    }

    /// 문자열이면 그 내용.
    pub fn as_str(&self) -> Option<&str> {
        match self {
            Value::Str(s) => Some(s),
            _ => None,
        }
    }

    /// 숫자면 그 값.
    pub fn as_f64(&self) -> Option<f64> {
        match self {
            Value::Num(n) => Some(*n),
            _ => None,
        }
    }

    /// 소수부가 없고 절댓값이 2^53보다 작은 숫자면 그 정수. 그 밖에는 `None`.
    pub fn as_i64(&self) -> Option<i64> {
        match self {
            // 이 범위의 정수값 f64는 i64로 빠짐없이 옮겨진다.
            Value::Num(n) if n.fract() == 0.0 && n.abs() < EXACT_INT_LIMIT => Some(*n as i64),
            _ => None,
        }
    }

    /// 소수부가 없고 0 이상 2^53 미만인 숫자면 그 정수. 그 밖에는 `None`.
    pub fn as_u64(&self) -> Option<u64> {
        match self {
            Value::Num(n) if n.fract() == 0.0 && *n >= 0.0 && *n < EXACT_INT_LIMIT => {
                Some(*n as u64)
            }
            _ => None,
        }
    }

    /// `true`/`false`면 그 값.
    pub fn as_bool(&self) -> Option<bool> {
        match self {
            Value::Bool(b) => Some(*b),
            _ => None,
        }
    }

    /// 배열이면 그 원소들.
    pub fn as_array(&self) -> Option<&[Value]> {
        match self {
            Value::Arr(items) => Some(items),
            _ => None,
        }
    }

    /// 객체면 `(이름, 값)` 쌍들(넣은 순서).
    pub fn as_object(&self) -> Option<&[(String, Value)]> {
        match self {
            Value::Obj(pairs) => Some(pairs),
            _ => None,
        }
    }

    /// `null`인지.
    pub fn is_null(&self) -> bool {
        matches!(self, Value::Null)
    }
}

/// [`Value::to_json`]과 같은 한 줄 표기로 쓴다.
impl fmt::Display for Value {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.to_json())
    }
}

/// `"...".parse::<Value>()`로도 읽을 수 있다. [`Value::parse`]와 같다.
impl FromStr for Value {
    type Err = JsonError;

    fn from_str(text: &str) -> Result<Self, Self::Err> {
        Value::parse(text)
    }
}

/// 글자를 JSON 문자열 표기(큰따옴표 포함)로 만든다. 이스케이프 규칙은 [`Value::to_json`]과 같다.
///
/// ```
/// assert_eq!(pg_base::json::quote("a<b\n"), r#""a\u003cb\n""#);
/// ```
pub fn quote(text: &str) -> String {
    let mut out = String::with_capacity(text.len() + 2);
    write_string(&mut out, text);
    out
}

// ---------------------------------------------------------------------------
// 값 만들기
// ---------------------------------------------------------------------------

impl From<&str> for Value {
    fn from(v: &str) -> Self {
        Value::Str(v.to_owned())
    }
}

impl From<String> for Value {
    fn from(v: String) -> Self {
        Value::Str(v)
    }
}

impl From<&String> for Value {
    fn from(v: &String) -> Self {
        Value::Str(v.clone())
    }
}

impl From<Cow<'_, str>> for Value {
    fn from(v: Cow<'_, str>) -> Self {
        Value::Str(v.into_owned())
    }
}

impl From<bool> for Value {
    fn from(v: bool) -> Self {
        Value::Bool(v)
    }
}

impl From<f64> for Value {
    fn from(v: f64) -> Self {
        Value::Num(v)
    }
}

/// `f32` 값을 그대로 `f64`로 넓힌다. 그래서 `0.1_f32`는 `0.10000000149011612`로 쓰인다.
/// 짧은 표기가 필요하면 먼저 반올림하거나 [`crate::text::format_sig`]로 글자를 만든다.
impl From<f32> for Value {
    fn from(v: f32) -> Self {
        Value::Num(f64::from(v))
    }
}

impl From<i8> for Value {
    fn from(v: i8) -> Self {
        Value::Num(f64::from(v))
    }
}

impl From<i16> for Value {
    fn from(v: i16) -> Self {
        Value::Num(f64::from(v))
    }
}

impl From<i32> for Value {
    fn from(v: i32) -> Self {
        Value::Num(f64::from(v))
    }
}

/// 절댓값이 2^53 이상이면 가장 가까운 `f64`로 반올림된다.
impl From<i64> for Value {
    fn from(v: i64) -> Self {
        Value::Num(v as f64)
    }
}

/// 절댓값이 2^53 이상이면 가장 가까운 `f64`로 반올림된다.
impl From<isize> for Value {
    fn from(v: isize) -> Self {
        Value::Num(v as f64)
    }
}

impl From<u8> for Value {
    fn from(v: u8) -> Self {
        Value::Num(f64::from(v))
    }
}

impl From<u16> for Value {
    fn from(v: u16) -> Self {
        Value::Num(f64::from(v))
    }
}

impl From<u32> for Value {
    fn from(v: u32) -> Self {
        Value::Num(f64::from(v))
    }
}

/// 2^53 이상이면 가장 가까운 `f64`로 반올림된다.
impl From<u64> for Value {
    fn from(v: u64) -> Self {
        Value::Num(v as f64)
    }
}

/// 2^53 이상이면 가장 가까운 `f64`로 반올림된다.
impl From<usize> for Value {
    fn from(v: usize) -> Self {
        Value::Num(v as f64)
    }
}

/// 원소를 하나씩 값으로 바꿔 배열을 만든다. `Vec<Value>`, `Vec<f64>`, `Vec<String>` 등에 쓴다.
impl<T: Into<Value>> From<Vec<T>> for Value {
    fn from(items: Vec<T>) -> Self {
        Value::Arr(items.into_iter().map(Into::into).collect())
    }
}

/// 조각의 원소를 복사해 배열을 만든다.
impl<T: Clone + Into<Value>> From<&[T]> for Value {
    fn from(items: &[T]) -> Self {
        Value::Arr(items.iter().cloned().map(Into::into).collect())
    }
}

/// `None`은 `null`이 된다. 키를 아예 빼려면 [`Obj::put_opt`]를 쓴다.
impl<T: Into<Value>> From<Option<T>> for Value {
    fn from(v: Option<T>) -> Self {
        v.map_or(Value::Null, Into::into)
    }
}

impl From<Obj> for Value {
    fn from(obj: Obj) -> Self {
        obj.build()
    }
}

/// 순서를 지키는 객체 빌더.
///
/// ```
/// use pg_base::Obj;
///
/// let cd: Option<f64> = None;
/// let v = Obj::new()
///     .put("file", "pad_01.tif")
///     .put("pixel_nm", 5.2)
///     .put("pages", vec![1, 2])
///     .put("note", None::<&str>) // null로 들어간다
///     .put_opt("cd_nm", cd)      // None이면 키를 넣지 않는다
///     .build();
/// assert_eq!(
///     v.to_json(),
///     r#"{"file":"pad_01.tif","pixel_nm":5.2,"pages":[1,2],"note":null}"#
/// );
/// ```
///
/// 같은 이름을 다시 넣으면 처음 넣은 자리에서 값만 바뀐다. 그래서 이 빌더로 만든 객체에는
/// 같은 이름이 두 번 나오지 않는다. 넣을 때마다 이미 있는 이름을 훑으므로 이름이 수천 개가 넘는
/// 객체는 `Value::Obj(Vec<(String, Value)>)`를 직접 만드는 편이 빠르다.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Obj {
    pairs: Vec<(String, Value)>,
}

impl Obj {
    /// 빈 객체에서 시작한다.
    pub fn new() -> Self {
        Self::default()
    }

    /// `key: value`를 넣고 자신을 돌려준다(이어 쓰기용).
    #[must_use]
    pub fn put(mut self, key: impl Into<String>, value: impl Into<Value>) -> Self {
        self.set(key, value);
        self
    }

    /// `value`가 `Some`일 때만 넣는다. `None`이면 아무것도 하지 않는다(이미 있는 값도 그대로 둔다).
    #[must_use]
    pub fn put_opt<V: Into<Value>>(mut self, key: impl Into<String>, value: Option<V>) -> Self {
        if let Some(v) = value {
            self.set(key, v);
        }
        self
    }

    /// [`Obj::put`]과 같지만 자신을 옮기지 않는다. 반복문이나 조건문 안에서 쓴다.
    pub fn set(&mut self, key: impl Into<String>, value: impl Into<Value>) -> &mut Self {
        let key = key.into();
        let value = value.into();
        match self.pairs.iter_mut().find(|(k, _)| *k == key) {
            Some(slot) => slot.1 = value,
            None => self.pairs.push((key, value)),
        }
        self
    }

    /// 들어 있는 쌍의 수.
    pub fn len(&self) -> usize {
        self.pairs.len()
    }

    /// 비어 있는지.
    pub fn is_empty(&self) -> bool {
        self.pairs.is_empty()
    }

    /// [`Value::Obj`]로 마무리한다.
    pub fn build(self) -> Value {
        Value::Obj(self.pairs)
    }
}

// ---------------------------------------------------------------------------
// 직렬화
// ---------------------------------------------------------------------------

/// 값을 쓴다. 깊이는 값의 중첩 깊이만큼만 들어간다(파서가 만든 값은 [`MAX_DEPTH`] 이하).
fn write_value(out: &mut String, value: &Value, pretty: bool, depth: usize) {
    match value {
        Value::Null => out.push_str("null"),
        Value::Bool(true) => out.push_str("true"),
        Value::Bool(false) => out.push_str("false"),
        Value::Num(n) => write_number(out, *n),
        Value::Str(s) => write_string(out, s),
        Value::Arr(items) => {
            if items.is_empty() {
                out.push_str("[]");
                return;
            }
            out.push('[');
            for (i, item) in items.iter().enumerate() {
                if i > 0 {
                    out.push(',');
                }
                if pretty {
                    write_newline(out, depth + 1);
                }
                write_value(out, item, pretty, depth + 1);
            }
            if pretty {
                write_newline(out, depth);
            }
            out.push(']');
        }
        Value::Obj(pairs) => {
            if pairs.is_empty() {
                out.push_str("{}");
                return;
            }
            out.push('{');
            for (i, (key, item)) in pairs.iter().enumerate() {
                if i > 0 {
                    out.push(',');
                }
                if pretty {
                    write_newline(out, depth + 1);
                }
                write_string(out, key);
                out.push(':');
                if pretty {
                    out.push(' ');
                }
                write_value(out, item, pretty, depth + 1);
            }
            if pretty {
                write_newline(out, depth);
            }
            out.push('}');
        }
    }
}

/// 줄을 바꾸고 `depth`단계만큼(단계마다 2칸) 들여 쓴다.
fn write_newline(out: &mut String, depth: usize) {
    out.push('\n');
    for _ in 0..depth {
        out.push_str("  ");
    }
}

/// 숫자를 JSON 숫자 문법에 맞게 쓴다.
fn write_number(out: &mut String, v: f64) {
    if !v.is_finite() {
        out.push_str("null");
        return;
    }
    let magnitude = v.abs();
    // String에 쓰는 write!는 실패하지 않는다.
    if v.fract() == 0.0 && magnitude < EXACT_INT_LIMIT {
        // 정수. i64로 빠짐없이 옮겨지고, -0.0은 0이 된다.
        let _ = write!(out, "{}", v as i64);
    } else if !(1e-5..1e17).contains(&magnitude) {
        // 지수 표기. `{:e}`는 가장 짧은 왕복 표기를 "1.5e-7" 꼴로 낸다.
        let _ = write!(out, "{v:e}");
    } else {
        // 소수 표기. `{}`는 가장 짧은 왕복 표기를 지수 없이 낸다.
        let _ = write!(out, "{v}");
    }
}

/// 문자열을 큰따옴표로 싸서 쓴다.
fn write_string(out: &mut String, text: &str) {
    out.push('"');
    // 이스케이프가 필요 없는 구간은 한꺼번에 붙인다.
    let mut run_start = 0;
    for (i, c) in text.char_indices() {
        let short = match c {
            '"' => Some("\\\""),
            '\\' => Some("\\\\"),
            '\n' => Some("\\n"),
            '\r' => Some("\\r"),
            '\t' => Some("\\t"),
            '\u{08}' => Some("\\b"),
            '\u{0C}' => Some("\\f"),
            _ => None,
        };
        let needs_unicode_escape =
            c.is_control() || matches!(c, '<' | '>' | '&' | '\u{2028}' | '\u{2029}');
        if short.is_none() && !needs_unicode_escape {
            continue;
        }
        out.push_str(text.get(run_start..i).unwrap_or_default());
        match short {
            Some(escape) => out.push_str(escape),
            // 여기 오는 글자는 모두 U+FFFF 이하라서 네 자리로 충분하다.
            None => {
                let _ = write!(out, "\\u{:04x}", u32::from(c));
            }
        }
        run_start = i + c.len_utf8();
    }
    out.push_str(text.get(run_start..).unwrap_or_default());
    out.push('"');
}

// ---------------------------------------------------------------------------
// 파싱
// ---------------------------------------------------------------------------

/// 파싱 오류의 종류.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum JsonErrorKind {
    /// 값·문자열·배열·객체가 끝나기 전에 입력이 끝났다(빈 입력 포함).
    UnexpectedEnd,
    /// 그 자리에 올 수 없는 글자가 있다.
    UnexpectedChar,
    /// 값이 끝난 뒤에 글자가 더 있다.
    TrailingCharacters,
    /// 배열·객체가 [`MAX_DEPTH`]단계보다 깊게 겹쳐 있다.
    TooDeep,
    /// 숫자 문법에 맞지 않는다(`012`, `1.`, `1e` 등).
    InvalidNumber,
    /// 숫자가 `f64` 범위를 넘는다(`1e400` 등).
    NumberOutOfRange,
    /// 문자열 안에 이스케이프하지 않은 제어 문자가 있다.
    ControlCharacter,
    /// 알 수 없는 이스케이프이거나 `\u` 뒤가 16진수 네 자리가 아니다.
    InvalidEscape,
    /// 짝이 맞지 않는 서로게이트(`\uD800`~`\uDFFF`).
    LoneSurrogate,
}

/// [`Value::parse`]의 오류. 위치와 한국어 설명을 가진다.
///
/// `Display`는 `JSON 형식 오류(3번째 줄 15번째 글자, 바이트 위치 57): 설명` 꼴로 쓴다.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct JsonError {
    kind: JsonErrorKind,
    offset: usize,
    line: usize,
    column: usize,
    message: String,
}

impl JsonError {
    /// 오류의 종류.
    pub fn kind(&self) -> JsonErrorKind {
        self.kind
    }

    /// 문제가 드러난 곳의 바이트 위치(입력의 처음이 0). 입력이 중간에 끝났으면 입력의 길이다.
    pub fn offset(&self) -> usize {
        self.offset
    }

    /// 문제가 드러난 줄(1부터). 줄은 `\n`으로 나눈다.
    pub fn line(&self) -> usize {
        self.line
    }

    /// 그 줄에서 몇 번째 글자인지(1부터, 바이트가 아니라 글자 수).
    pub fn column(&self) -> usize {
        self.column
    }

    /// 위치를 뺀 한국어 설명.
    pub fn message(&self) -> &str {
        &self.message
    }
}

impl fmt::Display for JsonError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "JSON 형식 오류({}번째 줄 {}번째 글자, 바이트 위치 {}): {}",
            self.line, self.column, self.offset, self.message
        )
    }
}

impl std::error::Error for JsonError {}

/// 아직 닫히지 않은 배열·객체 하나.
enum Frame {
    /// 지금까지 읽은 원소들.
    Arr(Vec<Value>),
    /// 지금까지 읽은 쌍들과, 값을 기다리는 이름.
    Obj(Vec<(String, Value)>, String),
}

struct Parser<'a> {
    text: &'a str,
    bytes: &'a [u8],
    pos: usize,
}

impl<'a> Parser<'a> {
    fn new(text: &'a str) -> Self {
        Parser {
            text,
            bytes: text.as_bytes(),
            pos: 0,
        }
    }

    fn peek(&self) -> Option<u8> {
        self.bytes.get(self.pos).copied()
    }

    /// JSON이 허용하는 공백(스페이스, 탭, 줄 바꿈, 캐리지 리턴)만 건너뛴다.
    fn skip_ws(&mut self) {
        while let Some(b' ' | b'\t' | b'\n' | b'\r') = self.peek() {
            self.pos += 1;
        }
    }

    fn skip_digits(&mut self) {
        while let Some(b'0'..=b'9') = self.peek() {
            self.pos += 1;
        }
    }

    fn has_digit(&self) -> bool {
        matches!(self.peek(), Some(b'0'..=b'9'))
    }

    fn error(&self, kind: JsonErrorKind, offset: usize, message: impl Into<String>) -> JsonError {
        let offset = offset.min(self.bytes.len());
        let head = self.bytes.get(..offset).unwrap_or(self.bytes);
        let line = 1 + head.iter().filter(|&&b| b == b'\n').count();
        let line_start = head.iter().rposition(|&b| b == b'\n').map_or(0, |p| p + 1);
        let column = 1 + self
            .text
            .get(line_start..offset)
            .map_or(offset - line_start, |s| s.chars().count());
        JsonError {
            kind,
            offset,
            line,
            column,
            message: message.into(),
        }
    }

    /// 입력이 중간에 끝났을 때의 오류. 위치는 입력의 끝이다.
    fn end_error(&self, message: &str) -> JsonError {
        self.error(JsonErrorKind::UnexpectedEnd, self.bytes.len(), message)
    }

    /// `offset`에 있는 글자를 오류 설명에 넣을 꼴로 만든다.
    fn describe(&self, offset: usize) -> String {
        match self.text.get(offset..).and_then(|rest| rest.chars().next()) {
            None => "입력의 끝".to_owned(),
            Some(c) if c.is_control() || c.is_whitespace() => format!("U+{:04X}", u32::from(c)),
            Some(c) => format!("'{c}'"),
        }
    }

    fn unexpected(&self, expectation: &str) -> JsonError {
        self.error(
            JsonErrorKind::UnexpectedChar,
            self.pos,
            format!("{expectation}: {}", self.describe(self.pos)),
        )
    }

    /// 문서 전체를 읽는다. 겹친 배열·객체는 `stack`에 쌓아 두므로 호출 스택은 깊어지지 않는다.
    fn parse_document(mut self) -> Result<Value, JsonError> {
        if self.text.starts_with('\u{FEFF}') {
            return Err(self.error(
                JsonErrorKind::UnexpectedChar,
                0,
                "맨 앞에 BOM(U+FEFF)이 있습니다. BOM을 떼고 다시 읽어야 합니다.",
            ));
        }
        let mut stack: Vec<Frame> = Vec::new();
        // 바로 앞에서 배열의 쉼표를 읽었는지. 오류 설명을 고르는 데만 쓴다.
        let mut after_comma = false;
        loop {
            // 1) 값 하나의 시작을 읽는다. 배열·객체가 열리면 그 안의 첫 값을 읽으러 돌아간다.
            self.skip_ws();
            let mut value = match self.peek() {
                None if stack.is_empty() => {
                    return Err(self.end_error("JSON 값이 없습니다(입력이 비어 있음)."));
                }
                None => return Err(self.end_error("값이 와야 할 자리에서 입력이 끝났습니다.")),
                Some(b'[') => {
                    self.check_depth(stack.len())?;
                    self.pos += 1;
                    self.skip_ws();
                    if self.peek() == Some(b']') {
                        self.pos += 1;
                        Value::Arr(Vec::new())
                    } else {
                        stack.push(Frame::Arr(Vec::new()));
                        after_comma = false;
                        continue;
                    }
                }
                Some(b'{') => {
                    self.check_depth(stack.len())?;
                    self.pos += 1;
                    self.skip_ws();
                    if self.peek() == Some(b'}') {
                        self.pos += 1;
                        Value::Obj(Vec::new())
                    } else {
                        let key = self.parse_key(false)?;
                        stack.push(Frame::Obj(Vec::new(), key));
                        after_comma = false;
                        continue;
                    }
                }
                Some(b'"') => Value::Str(self.parse_string()?),
                Some(b'-' | b'0'..=b'9') => Value::Num(self.parse_number()?),
                Some(b't') => {
                    self.parse_literal("true")?;
                    Value::Bool(true)
                }
                Some(b'f') => {
                    self.parse_literal("false")?;
                    Value::Bool(false)
                }
                Some(b'n') => {
                    self.parse_literal("null")?;
                    Value::Null
                }
                Some(b']') if after_comma => {
                    return Err(self.error(
                        JsonErrorKind::UnexpectedChar,
                        self.pos,
                        "쉼표 뒤에 값이 없습니다. 마지막 쉼표를 지워야 합니다.",
                    ));
                }
                Some(_) => return Err(self.unexpected("값이 와야 할 자리에 다른 글자가 있습니다")),
            };

            // 2) 끝난 값을 바깥 배열·객체에 넣는다. 그 배열·객체도 닫히면 한 단계 더 올라간다.
            loop {
                let Some(frame) = stack.pop() else {
                    self.skip_ws();
                    if self.pos < self.bytes.len() {
                        return Err(self.error(
                            JsonErrorKind::TrailingCharacters,
                            self.pos,
                            format!(
                                "JSON 값이 끝난 뒤에 글자가 더 있습니다: {}",
                                self.describe(self.pos)
                            ),
                        ));
                    }
                    return Ok(value);
                };
                match frame {
                    Frame::Arr(mut items) => {
                        items.push(value);
                        self.skip_ws();
                        match self.peek() {
                            Some(b',') => {
                                self.pos += 1;
                                stack.push(Frame::Arr(items));
                                after_comma = true;
                                break;
                            }
                            Some(b']') => {
                                self.pos += 1;
                                value = Value::Arr(items);
                            }
                            None => {
                                return Err(self.end_error(
                                    "배열이 닫히지 않은 채 입력이 끝났습니다. 닫는 대괄호(])가 필요합니다.",
                                ));
                            }
                            Some(_) => {
                                return Err(self.unexpected(
                                    "배열의 값 뒤에는 쉼표(,)나 닫는 대괄호(])가 와야 합니다",
                                ));
                            }
                        }
                    }
                    Frame::Obj(mut pairs, key) => {
                        pairs.push((key, value));
                        self.skip_ws();
                        match self.peek() {
                            Some(b',') => {
                                self.pos += 1;
                                self.skip_ws();
                                let key = self.parse_key(true)?;
                                stack.push(Frame::Obj(pairs, key));
                                after_comma = false;
                                break;
                            }
                            Some(b'}') => {
                                self.pos += 1;
                                value = Value::Obj(pairs);
                            }
                            None => {
                                return Err(self.end_error(
                                    "객체가 닫히지 않은 채 입력이 끝났습니다. 닫는 중괄호(})가 필요합니다.",
                                ));
                            }
                            Some(_) => {
                                return Err(self.unexpected(
                                    "객체의 값 뒤에는 쉼표(,)나 닫는 중괄호(})가 와야 합니다",
                                ));
                            }
                        }
                    }
                }
            }
        }
    }

    /// 지금 `depth`단계 안에 있을 때 배열·객체를 하나 더 열어도 되는지 본다.
    fn check_depth(&self, depth: usize) -> Result<(), JsonError> {
        if depth >= MAX_DEPTH {
            return Err(self.error(
                JsonErrorKind::TooDeep,
                self.pos,
                format!("배열·객체가 {MAX_DEPTH}단계보다 깊게 겹쳐 있습니다."),
            ));
        }
        Ok(())
    }

    /// 객체의 이름과 그 뒤의 쌍점까지 읽는다. 앞의 공백은 이미 건너뛴 상태여야 한다.
    fn parse_key(&mut self, after_comma: bool) -> Result<String, JsonError> {
        match self.peek() {
            Some(b'"') => {}
            None => {
                return Err(self.end_error(
                    "객체가 닫히지 않은 채 입력이 끝났습니다. 이름이나 닫는 중괄호(})가 필요합니다.",
                ));
            }
            Some(b'}') if after_comma => {
                return Err(self.error(
                    JsonErrorKind::UnexpectedChar,
                    self.pos,
                    "쉼표 뒤에 이름이 없습니다. 마지막 쉼표를 지워야 합니다.",
                ));
            }
            Some(_) => return Err(self.unexpected("객체의 이름은 큰따옴표(\")로 시작해야 합니다")),
        }
        let key = self.parse_string()?;
        self.skip_ws();
        match self.peek() {
            Some(b':') => {
                self.pos += 1;
                Ok(key)
            }
            None => {
                Err(self.end_error("이름 뒤에서 입력이 끝났습니다. 쌍점(:)과 값이 필요합니다."))
            }
            Some(_) => Err(self.unexpected("객체의 이름 뒤에는 쌍점(:)이 와야 합니다")),
        }
    }

    /// `true`, `false`, `null` 가운데 하나를 읽는다.
    fn parse_literal(&mut self, word: &'static str) -> Result<(), JsonError> {
        let rest = self.bytes.get(self.pos..).unwrap_or_default();
        if rest.starts_with(word.as_bytes()) {
            self.pos += word.len();
            return Ok(());
        }
        if word.as_bytes().starts_with(rest) {
            return Err(self.end_error("값이 끝나기 전에 입력이 끝났습니다."));
        }
        Err(self.error(
            JsonErrorKind::UnexpectedChar,
            self.pos,
            "알 수 없는 값입니다. 따옴표 없는 낱말은 true, false, null만 쓸 수 있습니다.",
        ))
    }

    /// 숫자를 읽는다. 문법은 `-? (0 | [1-9][0-9]*) (. [0-9]+)? ([eE] [+-]? [0-9]+)?` 뿐이다.
    fn parse_number(&mut self) -> Result<f64, JsonError> {
        let start = self.pos;
        let invalid = JsonErrorKind::InvalidNumber;
        if self.peek() == Some(b'-') {
            self.pos += 1;
        }
        match self.peek() {
            Some(b'0') => {
                self.pos += 1;
                if self.has_digit() {
                    return Err(self.error(
                        invalid,
                        self.pos,
                        "0으로 시작하는 숫자 뒤에는 숫자를 이어 쓸 수 없습니다(예: 012).",
                    ));
                }
            }
            Some(b'1'..=b'9') => self.skip_digits(),
            _ => {
                return Err(self.error(
                    invalid,
                    self.pos,
                    "빼기 부호(-) 뒤에는 숫자가 와야 합니다.",
                ));
            }
        }
        if self.peek() == Some(b'.') {
            self.pos += 1;
            if !self.has_digit() {
                return Err(self.error(
                    invalid,
                    self.pos,
                    "소수점 뒤에는 숫자가 하나 이상 와야 합니다.",
                ));
            }
            self.skip_digits();
        }
        if matches!(self.peek(), Some(b'e' | b'E')) {
            self.pos += 1;
            if matches!(self.peek(), Some(b'+' | b'-')) {
                self.pos += 1;
            }
            if !self.has_digit() {
                return Err(self.error(
                    invalid,
                    self.pos,
                    "지수 표시(e) 뒤에는 숫자가 하나 이상 와야 합니다.",
                ));
            }
            self.skip_digits();
        }
        // 위에서 문법을 확인했으므로 표준 라이브러리의 (올바르게 반올림하는) 변환에 맡긴다.
        let literal = self.text.get(start..self.pos).unwrap_or_default();
        match literal.parse::<f64>() {
            Ok(v) if v.is_finite() => Ok(v),
            Ok(_) => Err(self.error(
                JsonErrorKind::NumberOutOfRange,
                start,
                "숫자가 너무 커서 다룰 수 없습니다(절댓값 약 1.8e308까지).",
            )),
            Err(_) => Err(self.error(invalid, start, "숫자를 읽을 수 없습니다.")),
        }
    }

    /// 여는 큰따옴표에서 시작해 문자열 하나를 읽는다.
    fn parse_string(&mut self) -> Result<String, JsonError> {
        self.pos += 1; // 여는 따옴표
        let mut out = String::new();
        // 이스케이프가 없는 구간은 한꺼번에 붙인다. 구간의 양 끝은 언제나 ASCII 글자 옆이라
        // UTF-8 글자의 경계다.
        let mut run_start = self.pos;
        loop {
            match self.peek() {
                None => return Err(self.string_end_error()),
                Some(b'"') => {
                    out.push_str(self.text.get(run_start..self.pos).unwrap_or_default());
                    self.pos += 1;
                    return Ok(out);
                }
                Some(b'\\') => {
                    out.push_str(self.text.get(run_start..self.pos).unwrap_or_default());
                    self.parse_escape(&mut out)?;
                    run_start = self.pos;
                }
                Some(b) if b < 0x20 => {
                    return Err(self.error(
                        JsonErrorKind::ControlCharacter,
                        self.pos,
                        format!(
                            "문자열 안에 이스케이프하지 않은 제어 문자(U+{b:04X})가 있습니다. \
                             줄 바꿈은 \\n, 탭은 \\t처럼 써야 합니다."
                        ),
                    ));
                }
                Some(_) => self.pos += 1,
            }
        }
    }

    fn string_end_error(&self) -> JsonError {
        self.end_error("문자열이 닫히지 않은 채 입력이 끝났습니다. 닫는 큰따옴표(\")가 필요합니다.")
    }

    /// 역슬래시에서 시작해 이스케이프 하나를 읽어 `out`에 붙인다.
    fn parse_escape(&mut self, out: &mut String) -> Result<(), JsonError> {
        let start = self.pos; // 역슬래시의 위치
        self.pos += 1;
        let Some(code) = self.peek() else {
            return Err(self.string_end_error());
        };
        let ch = match code {
            b'"' => '"',
            b'\\' => '\\',
            b'/' => '/',
            b'b' => '\u{08}',
            b'f' => '\u{0C}',
            b'n' => '\n',
            b'r' => '\r',
            b't' => '\t',
            b'u' => {
                self.pos += 1;
                return self.parse_unicode_escape(start, out);
            }
            _ => {
                return Err(self.error(
                    JsonErrorKind::InvalidEscape,
                    start,
                    format!(
                        "알 수 없는 이스케이프입니다: 역슬래시(\\) 뒤의 {}. \
                         쓸 수 있는 것은 \\\" \\\\ \\/ \\b \\f \\n \\r \\t \\uXXXX입니다.",
                        self.describe(self.pos)
                    ),
                ));
            }
        };
        self.pos += 1;
        out.push(ch);
        Ok(())
    }

    /// `\u` 다음부터 읽는다. 높은 서로게이트면 뒤따르는 낮은 서로게이트까지 읽어 한 글자로 만든다.
    fn parse_unicode_escape(&mut self, start: usize, out: &mut String) -> Result<(), JsonError> {
        let first = self.parse_hex4()?;
        let code_point = match first {
            0xD800..=0xDBFF => {
                if self.bytes.get(self.pos..self.pos + 2) != Some(b"\\u".as_slice()) {
                    return Err(self.lone_surrogate(start, first));
                }
                self.pos += 2;
                let second = self.parse_hex4()?;
                if !(0xDC00..=0xDFFF).contains(&second) {
                    return Err(self.lone_surrogate(start, first));
                }
                0x10000 + ((first - 0xD800) << 10) + (second - 0xDC00)
            }
            0xDC00..=0xDFFF => return Err(self.lone_surrogate(start, first)),
            other => other,
        };
        match char::from_u32(code_point) {
            Some(c) => {
                out.push(c);
                Ok(())
            }
            None => Err(self.lone_surrogate(start, first)),
        }
    }

    fn lone_surrogate(&self, offset: usize, unit: u32) -> JsonError {
        self.error(
            JsonErrorKind::LoneSurrogate,
            offset,
            format!(
                "짝이 맞지 않는 서로게이트(\\u{unit:04X})입니다. \
                 \\uD800~\\uDBFF 바로 뒤에는 \\uDC00~\\uDFFF가 와야 합니다."
            ),
        )
    }

    /// 16진수 네 자리를 읽는다.
    fn parse_hex4(&mut self) -> Result<u32, JsonError> {
        let mut value = 0u32;
        for _ in 0..4 {
            let Some(b) = self.peek() else {
                return Err(self.string_end_error());
            };
            let digit = match b {
                b'0'..=b'9' => b - b'0',
                b'a'..=b'f' => b - b'a' + 10,
                b'A'..=b'F' => b - b'A' + 10,
                _ => {
                    return Err(self.error(
                        JsonErrorKind::InvalidEscape,
                        self.pos,
                        format!(
                            "\\u 뒤에는 16진수 네 자리가 와야 합니다: {}",
                            self.describe(self.pos)
                        ),
                    ));
                }
            };
            value = (value << 4) | u32::from(digit);
            self.pos += 1;
        }
        Ok(value)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn kind_and_offset(text: &str) -> (JsonErrorKind, usize) {
        match Value::parse(text) {
            Ok(v) => panic!("오류가 나야 하는데 읽혔다: {text:?} -> {v:?}"),
            Err(e) => (e.kind(), e.offset()),
        }
    }

    #[test]
    fn parses_basic_values() {
        assert_eq!(Value::parse("null"), Ok(Value::Null));
        assert_eq!(Value::parse(" true "), Ok(Value::Bool(true)));
        assert_eq!(Value::parse("\tfalse\r\n"), Ok(Value::Bool(false)));
        assert_eq!(Value::parse("0"), Ok(Value::Num(0.0)));
        assert_eq!(Value::parse("-12.5e1"), Ok(Value::Num(-125.0)));
        assert_eq!(
            Value::parse("\"한글 pad\""),
            Ok(Value::Str("한글 pad".into()))
        );
        assert_eq!(Value::parse("[]"), Ok(Value::Arr(vec![])));
        assert_eq!(Value::parse("{}"), Ok(Value::Obj(vec![])));
        assert_eq!(Value::parse("[ ]"), Ok(Value::Arr(vec![])));
        assert_eq!(Value::parse("{\n}"), Ok(Value::Obj(vec![])));
    }

    #[test]
    fn object_keeps_source_order() {
        let v = Value::parse(r#"{"z": 1, "a": [true, null], "m": {"k": "v"}}"#).unwrap();
        let names: Vec<&str> = v
            .as_object()
            .unwrap()
            .iter()
            .map(|(k, _)| k.as_str())
            .collect();
        assert_eq!(names, ["z", "a", "m"]);
        assert_eq!(v.get("a").unwrap().at(0), Some(&Value::Bool(true)));
        assert_eq!(v.get("m").unwrap().get("k").unwrap().as_str(), Some("v"));
        assert_eq!(v.get("없음"), None);
        assert_eq!(v.at(0), None);
    }

    #[test]
    fn duplicate_names_are_kept_and_get_returns_last() {
        let v = Value::parse(r#"{"a": 1, "b": 2, "a": 3}"#).unwrap();
        assert_eq!(v.as_object().unwrap().len(), 3);
        assert_eq!(v.get("a").and_then(Value::as_i64), Some(3));
        assert_eq!(v.to_json(), r#"{"a":1,"b":2,"a":3}"#);
    }

    #[test]
    fn decodes_escapes() {
        let v = Value::parse(r#""\"\\\/\b\f\n\r\t\u0041\uD55C\ud83d\ude00\u0000""#).unwrap();
        assert_eq!(v.as_str(), Some("\"\\/\u{08}\u{0C}\n\r\tA한\u{1F600}\u{0}"));
    }

    #[test]
    fn rejects_lone_surrogates() {
        use JsonErrorKind::LoneSurrogate;
        assert_eq!(kind_and_offset(r#""\uD800""#), (LoneSurrogate, 1));
        assert_eq!(kind_and_offset(r#""\uDC00""#), (LoneSurrogate, 1));
        assert_eq!(kind_and_offset(r#""a\uD83Dx""#), (LoneSurrogate, 2));
        assert_eq!(kind_and_offset(r#""\uD83D\u0041""#), (LoneSurrogate, 1));
        assert_eq!(kind_and_offset(r#""\uD83D\uD83D""#), (LoneSurrogate, 1));
        assert_eq!(kind_and_offset(r#""\uDE00\uD83D""#), (LoneSurrogate, 1));
        // 가장자리 값은 받아들인다.
        assert_eq!(
            Value::parse(r#""\uD800\uDC00\uDBFF\uDFFF""#)
                .unwrap()
                .as_str(),
            Some("\u{10000}\u{10FFFF}")
        );
        assert_eq!(
            Value::parse(r#""\uD7FF\uE000""#).unwrap().as_str(),
            Some("\u{D7FF}\u{E000}")
        );
    }

    #[test]
    fn rejects_bad_escapes() {
        use JsonErrorKind::{InvalidEscape, UnexpectedEnd};
        assert_eq!(kind_and_offset(r#""\x41""#), (InvalidEscape, 1));
        assert_eq!(kind_and_offset(r#""\'""#), (InvalidEscape, 1));
        assert_eq!(kind_and_offset(r#""ab\한""#), (InvalidEscape, 3));
        assert_eq!(kind_and_offset(r#""\u12G4""#), (InvalidEscape, 5));
        assert_eq!(kind_and_offset(r#""\u+123""#), (InvalidEscape, 3));
        assert_eq!(kind_and_offset(r#""\u12"#), (UnexpectedEnd, 5));
        assert_eq!(kind_and_offset(r#""\"#), (UnexpectedEnd, 2));
        assert_eq!(kind_and_offset(r#""\uD83D\uZZZZ""#), (InvalidEscape, 9));
    }

    #[test]
    fn rejects_raw_control_characters() {
        use JsonErrorKind::ControlCharacter;
        for code in 0u8..0x20 {
            let text = format!("\"a{}b\"", char::from(code));
            assert_eq!(
                kind_and_offset(&text),
                (ControlCharacter, 2),
                "U+{code:04X}"
            );
        }
        // DEL과 그 밖의 글자는 그대로 써도 된다.
        assert_eq!(
            Value::parse("\"\u{7F}\u{80}\u{2028}\"").unwrap().as_str(),
            Some("\u{7F}\u{80}\u{2028}")
        );
    }

    #[test]
    fn rejects_malformed_numbers() {
        use JsonErrorKind::{InvalidNumber, TrailingCharacters, UnexpectedChar};
        assert_eq!(kind_and_offset("-"), (InvalidNumber, 1));
        assert_eq!(kind_and_offset("-x"), (InvalidNumber, 1));
        assert_eq!(kind_and_offset("01"), (InvalidNumber, 1));
        assert_eq!(kind_and_offset("-012"), (InvalidNumber, 2));
        assert_eq!(kind_and_offset("1."), (InvalidNumber, 2));
        assert_eq!(kind_and_offset("1.e5"), (InvalidNumber, 2));
        assert_eq!(kind_and_offset("1e"), (InvalidNumber, 2));
        assert_eq!(kind_and_offset("1e+"), (InvalidNumber, 3));
        assert_eq!(kind_and_offset("1E-x"), (InvalidNumber, 3));
        assert_eq!(kind_and_offset("-Infinity"), (InvalidNumber, 1));
        assert_eq!(kind_and_offset("+1"), (UnexpectedChar, 0));
        assert_eq!(kind_and_offset(".5"), (UnexpectedChar, 0));
        assert_eq!(kind_and_offset("NaN"), (UnexpectedChar, 0));
        assert_eq!(kind_and_offset("Infinity"), (UnexpectedChar, 0));
        assert_eq!(kind_and_offset("0x10"), (TrailingCharacters, 1));
        assert_eq!(kind_and_offset("1.2.3"), (TrailingCharacters, 3));
        assert_eq!(kind_and_offset("1 2"), (TrailingCharacters, 2));
        assert_eq!(kind_and_offset("1e5e5"), (TrailingCharacters, 3));
        assert_eq!(kind_and_offset("1_000"), (TrailingCharacters, 1));
    }

    #[test]
    fn rejects_out_of_range_numbers_and_underflows_to_zero() {
        use JsonErrorKind::NumberOutOfRange;
        assert_eq!(kind_and_offset("1e309"), (NumberOutOfRange, 0));
        assert_eq!(kind_and_offset("[-1e999]"), (NumberOutOfRange, 1));
        assert_eq!(
            kind_and_offset("1e99999999999999999999999"),
            (NumberOutOfRange, 0)
        );
        assert_eq!(Value::parse("1e-999"), Ok(Value::Num(0.0)));
        assert_eq!(
            Value::parse("1e-99999999999999999999999"),
            Ok(Value::Num(0.0))
        );
        assert_eq!(
            Value::parse("0e99999999999999999999999"),
            Ok(Value::Num(0.0))
        );
        assert_eq!(
            Value::parse("1.7976931348623157e308"),
            Ok(Value::Num(f64::MAX))
        );
        assert_eq!(
            Value::parse("5e-324").unwrap().as_f64().map(f64::to_bits),
            Some(1)
        );
    }

    #[test]
    fn structural_errors_report_kind_and_offset() {
        use JsonErrorKind::{TrailingCharacters, UnexpectedChar, UnexpectedEnd};
        assert_eq!(kind_and_offset(""), (UnexpectedEnd, 0));
        assert_eq!(kind_and_offset("  \n "), (UnexpectedEnd, 4));
        assert_eq!(kind_and_offset("["), (UnexpectedEnd, 1));
        assert_eq!(kind_and_offset("[1"), (UnexpectedEnd, 2));
        assert_eq!(kind_and_offset("[1,"), (UnexpectedEnd, 3));
        assert_eq!(kind_and_offset("[1,]"), (UnexpectedChar, 3));
        assert_eq!(kind_and_offset("[,1]"), (UnexpectedChar, 1));
        assert_eq!(kind_and_offset("[1 2]"), (UnexpectedChar, 3));
        assert_eq!(kind_and_offset("[1}"), (UnexpectedChar, 2));
        assert_eq!(kind_and_offset("]"), (UnexpectedChar, 0));
        assert_eq!(kind_and_offset("{"), (UnexpectedEnd, 1));
        assert_eq!(kind_and_offset("{\"a\""), (UnexpectedEnd, 4));
        assert_eq!(kind_and_offset("{\"a\":"), (UnexpectedEnd, 5));
        assert_eq!(kind_and_offset("{\"a\":1"), (UnexpectedEnd, 6));
        assert_eq!(kind_and_offset("{\"a\":1,"), (UnexpectedEnd, 7));
        assert_eq!(kind_and_offset("{\"a\":1,}"), (UnexpectedChar, 7));
        assert_eq!(kind_and_offset("{\"a\":}"), (UnexpectedChar, 5));
        assert_eq!(kind_and_offset("{\"a\" 1}"), (UnexpectedChar, 5));
        assert_eq!(kind_and_offset("{a:1}"), (UnexpectedChar, 1));
        assert_eq!(kind_and_offset("{'a':1}"), (UnexpectedChar, 1));
        assert_eq!(kind_and_offset("{1:1}"), (UnexpectedChar, 1));
        assert_eq!(kind_and_offset("{\"a\":1]"), (UnexpectedChar, 6));
        assert_eq!(kind_and_offset("\"abc"), (UnexpectedEnd, 4));
        assert_eq!(kind_and_offset("tru"), (UnexpectedEnd, 3));
        assert_eq!(kind_and_offset("nul"), (UnexpectedEnd, 3));
        assert_eq!(kind_and_offset("True"), (UnexpectedChar, 0));
        assert_eq!(kind_and_offset("nulL"), (UnexpectedChar, 0));
        assert_eq!(kind_and_offset("truefalse"), (TrailingCharacters, 4));
        assert_eq!(kind_and_offset("null x"), (TrailingCharacters, 5));
        assert_eq!(kind_and_offset("[] []"), (TrailingCharacters, 3));
        assert_eq!(kind_and_offset("{} ,"), (TrailingCharacters, 3));
        assert_eq!(kind_and_offset("// 주석\n1"), (UnexpectedChar, 0));
        assert_eq!(kind_and_offset("[1, /* 주석 */ 2]"), (UnexpectedChar, 4));
        assert_eq!(kind_and_offset("'a'"), (UnexpectedChar, 0));
        // JSON이 허용하지 않는 공백(줄 바꿈 없는 공백, 세로 탭, 폼 피드)
        assert_eq!(kind_and_offset("\u{A0}1"), (UnexpectedChar, 0));
        assert_eq!(kind_and_offset("\u{0B}1"), (UnexpectedChar, 0));
        assert_eq!(kind_and_offset("1\u{0C}"), (TrailingCharacters, 1));
        assert_eq!(kind_and_offset("\u{FEFF}{}"), (UnexpectedChar, 0));
    }

    #[test]
    fn errors_carry_line_and_column() {
        let err = Value::parse("{\n  \"이름\": \"값\",\n  \"x\": tru\n}").unwrap_err();
        assert_eq!(err.kind(), JsonErrorKind::UnexpectedChar);
        assert_eq!((err.line(), err.column()), (3, 8));
        let shown = err.to_string();
        assert!(shown.contains("3번째 줄 8번째 글자"), "{shown}");
        assert!(shown.contains(err.message()), "{shown}");

        // 한글이 앞에 있어도 글자 수로 센다(바이트 수가 아니다).
        let err = Value::parse("[\"한글\", x]").unwrap_err();
        assert_eq!(err.offset(), 11);
        assert_eq!((err.line(), err.column()), (1, 8));
        assert!(err.message().contains("'x'"), "{}", err.message());

        let err = Value::parse("[1,\n\t]").unwrap_err();
        assert!(err.message().contains("쉼표"), "{}", err.message());
        assert_eq!((err.line(), err.column()), (2, 2));
    }

    #[test]
    fn nesting_depth_limit() {
        let ok = format!("{}{}", "[".repeat(MAX_DEPTH), "]".repeat(MAX_DEPTH));
        assert!(Value::parse(&ok).is_ok());
        let too_deep = format!("{}{}", "[".repeat(MAX_DEPTH + 1), "]".repeat(MAX_DEPTH + 1));
        assert_eq!(
            kind_and_offset(&too_deep),
            (JsonErrorKind::TooDeep, MAX_DEPTH)
        );

        // 객체와 배열을 섞어도 같은 상한이다.
        let mut mixed = String::new();
        for _ in 0..MAX_DEPTH / 2 {
            mixed.push_str("{\"k\":[");
        }
        let mut closing = String::new();
        for _ in 0..MAX_DEPTH / 2 {
            closing.push_str("]}");
        }
        assert!(Value::parse(&format!("{mixed}1{closing}")).is_ok());
        assert_eq!(
            Value::parse(&format!("{mixed}[1]{closing}"))
                .unwrap_err()
                .kind(),
            JsonErrorKind::TooDeep
        );
        assert_eq!(
            Value::parse(&format!("{mixed}{{}}{closing}"))
                .unwrap_err()
                .kind(),
            JsonErrorKind::TooDeep
        );
    }

    #[test]
    fn very_deep_input_does_not_overflow_the_stack() {
        for open in ["[", "{\"a\":", "[{\"a\":"] {
            let text = open.repeat(200_000);
            assert_eq!(
                Value::parse(&text).unwrap_err().kind(),
                JsonErrorKind::TooDeep
            );
        }
        // 닫는 괄호만 잔뜩 있어도 문제없다.
        assert!(Value::parse(&"]".repeat(200_000)).is_err());
    }

    #[test]
    fn number_notation() {
        let json = |v: f64| Value::Num(v).to_json();
        assert_eq!(json(0.0), "0");
        assert_eq!(json(-0.0), "0");
        assert_eq!(json(52.0), "52");
        assert_eq!(json(-3.0), "-3");
        assert_eq!(json(0.5), "0.5");
        assert_eq!(json(0.1 + 0.2), "0.30000000000000004");
        assert_eq!(json(9_007_199_254_740_991.0), "9007199254740991");
        assert_eq!(json(9_007_199_254_740_992.0), "9007199254740992");
        assert_eq!(json(1e16), "10000000000000000");
        assert_eq!(json(1e17), "1e17");
        assert_eq!(json(-1.5e300), "-1.5e300");
        assert_eq!(json(0.00001), "0.00001");
        assert_eq!(json(0.000009999), "9.999e-6");
        assert_eq!(json(3.3691e-9), "3.3691e-9");
        assert_eq!(json(5e-324), "5e-324");
        assert_eq!(json(f64::MAX), "1.7976931348623157e308");
        assert_eq!(json(f64::NAN), "null");
        assert_eq!(json(f64::INFINITY), "null");
        assert_eq!(json(f64::NEG_INFINITY), "null");
    }

    #[test]
    fn string_escaping() {
        let json = |s: &str| Value::from(s).to_json();
        assert_eq!(json("a\"b\\c"), r#""a\"b\\c""#);
        assert_eq!(json("\n\r\t\u{08}\u{0C}"), r#""\n\r\t\b\f""#);
        assert_eq!(
            json("\u{0}\u{1F}\u{7F}\u{85}"),
            r#""\u0000\u001f\u007f\u0085""#
        );
        assert_eq!(
            json("</script><!-- & -->"),
            r#""\u003c/script\u003e\u003c!-- \u0026 --\u003e""#
        );
        assert_eq!(json("\u{2028}\u{2029}"), r#""\u2028\u2029""#);
        // 한글과 BMP 밖 글자는 그대로 둔다.
        assert_eq!(json("폭 512 nm \u{1F600}"), "\"폭 512 nm \u{1F600}\"");
        assert_eq!(json("it's / ok"), "\"it's / ok\"");
        assert_eq!(quote("x<y"), r#""x\u003cy""#);
        // 객체의 이름도 같은 규칙으로 쓴다.
        let v = Value::Obj(vec![("a<b\n".to_owned(), Value::Null)]);
        assert_eq!(v.to_json(), r#"{"a\u003cb\n":null}"#);
    }

    #[test]
    fn pretty_printing() {
        let v = Obj::new()
            .put("이름", "pad")
            .put("빈 배열", Value::Arr(vec![]))
            .put("빈 객체", Obj::new())
            .put("목록", vec![1, 2])
            .put("안쪽", Obj::new().put("참", true).put("없음", Value::Null))
            .build();
        let expected = "{\n  \"이름\": \"pad\",\n  \"빈 배열\": [],\n  \"빈 객체\": {},\n  \"목록\": [\n    1,\n    2\n  ],\n  \"안쪽\": {\n    \"참\": true,\n    \"없음\": null\n  }\n}";
        assert_eq!(v.to_json_pretty(), expected);
        assert_eq!(Value::parse(expected), Ok(v.clone()));
        assert_eq!(Value::Num(1.5).to_json_pretty(), "1.5");
        assert_eq!(Value::Arr(vec![]).to_json_pretty(), "[]");

        let mut buffer = String::from("data = ");
        v.write_json(&mut buffer);
        assert!(buffer.starts_with("data = {\"이름\":\"pad\","), "{buffer}");
        assert_eq!(v.to_string(), v.to_json());
    }

    #[test]
    fn accessors() {
        assert_eq!(Value::Num(3.0).as_i64(), Some(3));
        assert_eq!(Value::Num(-3.0).as_i64(), Some(-3));
        assert_eq!(Value::Num(-0.0).as_i64(), Some(0));
        assert_eq!(Value::Num(3.5).as_i64(), None);
        assert_eq!(
            Value::Num(9_007_199_254_740_991.0).as_i64(),
            Some((1 << 53) - 1)
        );
        assert_eq!(
            Value::Num(-9_007_199_254_740_991.0).as_i64(),
            Some(1 - (1 << 53))
        );
        assert_eq!(Value::Num(9_007_199_254_740_992.0).as_i64(), None);
        assert_eq!(Value::Num(1e300).as_i64(), None);
        assert_eq!(Value::Num(f64::NAN).as_i64(), None);
        assert_eq!(Value::Num(f64::INFINITY).as_i64(), None);
        assert_eq!(Value::Str("3".into()).as_i64(), None);

        assert_eq!(Value::Num(3.0).as_u64(), Some(3));
        assert_eq!(Value::Num(-0.0).as_u64(), Some(0));
        assert_eq!(Value::Num(-1.0).as_u64(), None);
        assert_eq!(Value::Num(0.5).as_u64(), None);
        assert_eq!(
            Value::Num(9_007_199_254_740_991.0).as_u64(),
            Some((1 << 53) - 1)
        );
        assert_eq!(Value::Num(9_007_199_254_740_992.0).as_u64(), None);
        assert_eq!(Value::Num(f64::NEG_INFINITY).as_u64(), None);

        assert_eq!(Value::Num(2.5).as_f64(), Some(2.5));
        assert_eq!(Value::Bool(true).as_f64(), None);
        assert_eq!(Value::Bool(true).as_bool(), Some(true));
        assert_eq!(Value::Null.as_bool(), None);
        assert_eq!(Value::Str("가".into()).as_str(), Some("가"));
        assert_eq!(Value::Null.as_str(), None);
        assert!(Value::Null.is_null());
        assert!(!Value::Bool(false).is_null());
        assert_eq!(Value::Null.as_array(), None);
        assert_eq!(Value::Null.as_object(), None);
        assert_eq!(
            Value::Arr(vec![Value::Null]).as_array().map(<[Value]>::len),
            Some(1)
        );
        assert_eq!(Value::default(), Value::Null);
        assert_eq!(
            "[1]".parse::<Value>(),
            Ok(Value::Arr(vec![Value::Num(1.0)]))
        );
    }

    #[test]
    fn builds_values_from_many_types() {
        assert_eq!(Value::from("가"), Value::Str("가".into()));
        assert_eq!(Value::from(String::from("나")), Value::Str("나".into()));
        assert_eq!(Value::from(&String::from("다")), Value::Str("다".into()));
        assert_eq!(
            Value::from(String::from_utf8_lossy(b"ab")),
            Value::Str("ab".into())
        );
        assert_eq!(Value::from(true), Value::Bool(true));
        assert_eq!(Value::from(1.5_f64), Value::Num(1.5));
        assert_eq!(Value::from(0.25_f32), Value::Num(0.25));
        assert_eq!(Value::from(0.1_f32).to_json(), "0.10000000149011612");
        assert_eq!(Value::from(-7_i8), Value::Num(-7.0));
        assert_eq!(Value::from(-300_i16), Value::Num(-300.0));
        assert_eq!(Value::from(i32::MIN).to_json(), "-2147483648");
        assert_eq!(
            Value::from(-9_007_199_254_740_991_i64).to_json(),
            "-9007199254740991"
        );
        assert_eq!(Value::from(-5_isize), Value::Num(-5.0));
        assert_eq!(Value::from(255_u8), Value::Num(255.0));
        assert_eq!(Value::from(65_535_u16), Value::Num(65_535.0));
        assert_eq!(Value::from(u32::MAX).to_json(), "4294967295");
        assert_eq!(
            Value::from(9_007_199_254_740_991_u64).to_json(),
            "9007199254740991"
        );
        assert_eq!(Value::from(u64::MAX).to_json(), "1.8446744073709552e19");
        assert_eq!(Value::from(12_usize), Value::Num(12.0));
        assert_eq!(
            Value::from(vec![Value::Null, Value::Bool(true)]).to_json(),
            "[null,true]"
        );
        assert_eq!(Value::from(vec![1.5, 2.5]).to_json(), "[1.5,2.5]");
        assert_eq!(Value::from(vec![vec![1_u8], vec![]]).to_json(), "[[1],[]]");
        assert_eq!(Value::from(&["a", "b"][..]).to_json(), r#"["a","b"]"#);
        assert_eq!(Value::from(Some(3_u32)), Value::Num(3.0));
        assert_eq!(Value::from(None::<u32>), Value::Null);
        assert_eq!(Value::from(Some(Some("x"))), Value::Str("x".into()));
        assert_eq!(Value::from(vec![Some(1), None]).to_json(), "[1,null]");
    }

    #[test]
    fn object_builder() {
        let some: Option<f64> = Some(512.3);
        let none: Option<f64> = None;
        let v = Obj::new()
            .put("z", 1)
            .put("a", "글자")
            .put_opt("cd", some)
            .put_opt("없음", none)
            .put("null", none)
            .put(String::from("소유한 이름"), false)
            .build();
        assert_eq!(
            v.to_json(),
            r#"{"z":1,"a":"글자","cd":512.3,"null":null,"소유한 이름":false}"#
        );

        // 같은 이름을 다시 넣으면 자리는 그대로, 값만 바뀐다.
        let v = Obj::new().put("a", 1).put("b", 2).put("a", 3).build();
        assert_eq!(v.to_json(), r#"{"a":3,"b":2}"#);
        // put_opt의 None은 이미 있는 값을 건드리지 않는다.
        let v = Obj::new().put("a", 1).put_opt("a", None::<i32>).build();
        assert_eq!(v.to_json(), r#"{"a":1}"#);

        let mut obj = Obj::new();
        assert!(obj.is_empty());
        for (i, name) in ["x", "y", "x"].iter().enumerate() {
            obj.set(*name, i);
        }
        assert_eq!(obj.len(), 2);
        assert_eq!(Value::from(obj).to_json(), r#"{"x":2,"y":1}"#);
        assert_eq!(Obj::new().build(), Value::Obj(vec![]));
    }
}
