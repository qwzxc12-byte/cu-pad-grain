//! 고정 시드로 만든 임의의 JSON으로 하는 시험.
//!
//! - 임의 값 3,000개: 직렬화 → 파싱 → 같은 값(한 줄 표기와 예쁘게 쓴 표기 모두)
//! - 직렬화 결과 전체의 체크섬: 플랫폼이나 컴파일러가 달라도 같은 글자가 나와야 한다
//! - 망가뜨린 문서와 아무 글자나 이은 입력: panic 없이 `Ok`나 `Err`가 나와야 한다

use pg_base::json::{JsonErrorKind, MAX_DEPTH, Value};
use pg_base::rng::Xoshiro256StarStar;

/// 정확한 10의 거듭제곱(`powi`는 플랫폼에 따라 마지막 자리가 다를 수 있어 쓰지 않는다).
const POWERS_OF_TEN: [f64; 13] = [
    1e0, 1e1, 1e2, 1e3, 1e4, 1e5, 1e6, 1e7, 1e8, 1e9, 1e10, 1e11, 1e12,
];

/// 이스케이프가 필요하거나 다루기 까다로운 글자들.
const SPECIAL_CHARS: [char; 24] = [
    '"',
    '\\',
    '/',
    '<',
    '>',
    '&',
    '\'',
    '\n',
    '\r',
    '\t',
    '\u{08}',
    '\u{0C}',
    '\0',
    '\u{1F}',
    '\u{7F}',
    '\u{85}',
    '\u{9F}',
    '\u{A0}',
    '\u{2028}',
    '\u{2029}',
    '\u{FEFF}',
    '\u{FFFF}',
    '\u{10000}',
    '\u{10FFFF}',
];

/// 표기가 갈리는 경계에 있는 수들.
const EDGE_NUMBERS: [f64; 16] = [
    0.0,
    -0.0,
    1.0,
    -1.0,
    1e-5,
    1e17,
    9_007_199_254_740_991.0,
    9_007_199_254_740_992.0,
    9_007_199_254_740_994.0,
    f64::MAX,
    f64::MIN,
    f64::MIN_POSITIVE,
    5e-324,
    -5e-324,
    1e16,
    0.1,
];

fn pick<T: Copy>(rng: &mut Xoshiro256StarStar, items: &[T]) -> T {
    items[rng.range_u64(0, items.len() as u64) as usize]
}

fn random_char(rng: &mut Xoshiro256StarStar) -> char {
    match rng.range_u32(0, 10) {
        0..=3 => char::from_u32(rng.range_u32(0x20, 0x7F)).unwrap_or(' '),
        4 | 5 => pick(rng, &SPECIAL_CHARS),
        6 | 7 => char::from_u32(rng.range_u32(0xAC00, 0xD7A4)).unwrap_or('가'),
        8 => char::from_u32(rng.range_u32(0, 0x20)).unwrap_or(' '),
        // 아무 유니코드 글자(서로게이트 자리는 다시 뽑는다)
        _ => loop {
            if let Some(c) = char::from_u32(rng.range_u32(0, 0x11_0000)) {
                break c;
            }
        },
    }
}

fn random_string(rng: &mut Xoshiro256StarStar, max_len: u32) -> String {
    let len = rng.range_u32(0, max_len + 1);
    (0..len).map(|_| random_char(rng)).collect()
}

fn random_number(rng: &mut Xoshiro256StarStar) -> f64 {
    match rng.range_u32(0, 9) {
        0 => f64::from(rng.range_u32(0, 2001)) - 1000.0,
        1 => (rng.next_u64() >> rng.range_u32(0, 64)) as f64,
        2 => -((rng.next_u64() >> rng.range_u32(0, 64)) as f64),
        3 => loop {
            let v = f64::from_bits(rng.next_u64());
            if v.is_finite() {
                break v;
            }
        },
        4 => {
            // 사람이 쓸 법한 소수: 소수점 아래 0~6자리
            let scale = pick(rng, &POWERS_OF_TEN);
            let decimals = POWERS_OF_TEN[rng.range_u32(0, 7) as usize];
            ((rng.next_f64() * 2.0 - 1.0) * scale * decimals).round() / decimals
        }
        5 => {
            // 표기가 바뀌는 경계 바로 근처
            let edge = pick(rng, &[1e-5, 1e17, 9_007_199_254_740_992.0]);
            edge * (1.0 + (rng.next_f64() - 0.5) * 1e-12)
        }
        6 => pick(rng, &EDGE_NUMBERS),
        7 => rng.normal() * 1e-7,
        _ => rng.next_f64(),
    }
}

fn random_value(rng: &mut Xoshiro256StarStar, depth: u32) -> Value {
    // 깊어지면 배열·객체를 더 만들지 않는다.
    let kinds = if depth >= 5 { 6 } else { 9 };
    match rng.range_u32(0, kinds) {
        0 => Value::Null,
        1 => Value::Bool(rng.next_u64() & 1 == 1),
        2 | 3 => Value::Num(random_number(rng)),
        4 | 5 => Value::Str(random_string(rng, 12)),
        6 | 7 => random_array(rng, depth),
        _ => random_object(rng, depth),
    }
}

fn random_array(rng: &mut Xoshiro256StarStar, depth: u32) -> Value {
    let len = rng.range_u32(0, 6);
    Value::Arr((0..len).map(|_| random_value(rng, depth + 1)).collect())
}

fn random_object(rng: &mut Xoshiro256StarStar, depth: u32) -> Value {
    let len = rng.range_u32(0, 6);
    Value::Obj(
        (0..len)
            .map(|_| (random_string(rng, 6), random_value(rng, depth + 1)))
            .collect(),
    )
}

/// 문서 하나. 절반은 맨 바깥이 배열이나 객체다.
fn random_document(rng: &mut Xoshiro256StarStar) -> Value {
    match rng.range_u32(0, 4) {
        0 => random_array(rng, 0),
        1 => random_object(rng, 0),
        _ => random_value(rng, 0),
    }
}

fn count_nodes(value: &Value) -> usize {
    match value {
        Value::Arr(items) => 1 + items.iter().map(count_nodes).sum::<usize>(),
        Value::Obj(pairs) => 1 + pairs.iter().map(|(_, v)| count_nodes(v)).sum::<usize>(),
        _ => 1,
    }
}

fn depth_of(value: &Value) -> usize {
    match value {
        Value::Arr(items) => 1 + items.iter().map(depth_of).max().unwrap_or(0),
        Value::Obj(pairs) => 1 + pairs.iter().map(|(_, v)| depth_of(v)).max().unwrap_or(0),
        _ => 0,
    }
}

const FNV_OFFSET: u64 = 0xCBF2_9CE4_8422_2325;
const FNV_PRIME: u64 = 0x0000_0100_0000_01B3;

/// FNV-1a 64비트 체크섬을 이어서 계산한다.
fn fnv1a(mut hash: u64, bytes: &[u8]) -> u64 {
    for &b in bytes {
        hash ^= u64::from(b);
        hash = hash.wrapping_mul(FNV_PRIME);
    }
    hash
}

/// 한 줄 표기는 HTML의 `<script>` 안에 넣어도 안전하고 줄이 바뀌지 않아야 한다.
fn assert_html_safe_single_line(json: &str) {
    for c in json.chars() {
        assert!(
            !c.is_control(),
            "제어 문자 U+{:04X}가 그대로 나왔다",
            u32::from(c)
        );
        assert!(
            !matches!(c, '<' | '>' | '&' | '\u{2028}' | '\u{2029}'),
            "U+{:04X}가 그대로 나왔다",
            u32::from(c)
        );
    }
}

/// 예쁘게 쓴 표기는 2칸씩 들여 쓰고 줄 끝에 공백을 남기지 않는다.
fn assert_pretty_layout(pretty: &str) {
    assert!(!pretty.ends_with('\n'));
    for line in pretty.split('\n') {
        assert!(!line.is_empty());
        assert!(!line.chars().any(|c| c.is_control()), "{line:?}");
        let indent = line.len() - line.trim_start_matches(' ').len();
        // 문자열 값이 공백으로 시작할 수는 없다(따옴표로 시작한다). 그래서 앞의 공백은 모두 들여쓰기다.
        assert_eq!(indent % 2, 0, "{line:?}");
        let last = line.chars().next_back();
        assert!(
            matches!(
                last,
                Some('{' | '[' | '}' | ']' | ',' | '"' | 'e' | 'l' | '0'..='9')
            ),
            "{line:?}"
        );
    }
}

/// 3,000개 문서의 한 줄 표기와 예쁘게 쓴 표기를 차례로 넣어 계산한 FNV-1a 값.
/// 이 값이 달라지면 같은 값에서 다른 글자가 나온 것이다(숫자 표기나 난수가 달라졌다).
const EXPECTED_CHECKSUM: u64 = 0x1EC3_A80E_3FF4_6AF5;

#[test]
fn random_values_survive_a_round_trip() {
    let mut rng = Xoshiro256StarStar::new(0x00C0_FFEE_2026_1127);
    let mut nodes = 0;
    let mut deepest = 0;
    let mut checksum = FNV_OFFSET;
    for index in 0..3000 {
        let value = random_document(&mut rng);
        nodes += count_nodes(&value);
        deepest = deepest.max(depth_of(&value));

        let compact = value.to_json();
        assert!(
            Value::parse(&compact).as_ref() == Ok(&value),
            "{index}번째 값이 한 줄 표기 왕복에서 달라졌다: {compact}"
        );
        assert_html_safe_single_line(&compact);

        let pretty = value.to_json_pretty();
        assert!(
            Value::parse(&pretty).as_ref() == Ok(&value),
            "{index}번째 값이 예쁘게 쓴 표기 왕복에서 달라졌다: {pretty}"
        );
        assert_pretty_layout(&pretty);

        // 다시 직렬화해도 글자가 그대로다.
        assert_eq!(
            Value::parse(&pretty).map(|v| v.to_json()),
            Ok(compact.clone())
        );

        checksum = fnv1a(checksum, compact.as_bytes());
        checksum = fnv1a(checksum, pretty.as_bytes());
    }
    assert!(nodes > 20_000, "값이 너무 적게 만들어졌다: {nodes}");
    assert!(deepest >= 5, "{deepest}");
    assert_eq!(
        checksum, EXPECTED_CHECKSUM,
        "직렬화한 글자가 달라졌다(체크섬 {checksum:#018X})"
    );
}

#[test]
fn every_finite_number_round_trips_exactly() {
    let mut rng = Xoshiro256StarStar::new(53);
    for _ in 0..200_000 {
        let value = f64::from_bits(rng.next_u64());
        if !value.is_finite() {
            assert_eq!(Value::Num(value).to_json(), "null");
            continue;
        }
        let text = Value::Num(value).to_json();
        let back = Value::parse(&text).unwrap().as_f64().unwrap();
        assert_eq!(back.to_bits(), value.to_bits(), "{text}");
        // 표준 라이브러리로 읽어도 같은 값이다.
        assert_eq!(text.parse::<f64>().map(f64::to_bits), Ok(value.to_bits()));
        // 지수 표기는 1e17 이상이거나 1e-5 미만일 때만 쓴다.
        let magnitude = value.abs();
        let wants_exponent = magnitude != 0.0 && !(1e-5..1e17).contains(&magnitude);
        assert_eq!(text.contains('e'), wants_exponent, "{text}");
    }
}

/// 문서에 끼워 넣을 조각들.
const PIECES: &[&str] = &[
    "{",
    "}",
    "[",
    "]",
    ",",
    ":",
    "\"",
    "\\",
    "\\u",
    "D800",
    "DC00",
    "0041",
    "-",
    "+",
    ".",
    "e",
    "E",
    "0",
    "1",
    "9",
    "null",
    "true",
    "false",
    "nul",
    "tru",
    " ",
    "\n",
    "\t",
    "\r",
    "\0",
    "한",
    "\u{1F600}",
    "/",
    "*",
    "'",
    "\u{FEFF}",
    "\u{A0}",
    "Infinity",
    "NaN",
    "0x",
    "\\\"",
    "\\n",
    "\\x",
    "//",
    "/*",
    "#",
];

/// 글자 경계 가운데 하나를 고른다(끝 포함).
fn random_boundary(rng: &mut Xoshiro256StarStar, text: &str) -> usize {
    let boundaries: Vec<usize> = text
        .char_indices()
        .map(|(i, _)| i)
        .chain(std::iter::once(text.len()))
        .collect();
    pick(rng, &boundaries)
}

/// 문서를 한 군데 망가뜨린다.
fn damage(rng: &mut Xoshiro256StarStar, text: &mut String) {
    let at = random_boundary(rng, text);
    let next = text[at..].chars().next().map_or(at, |c| at + c.len_utf8());
    match rng.range_u32(0, 6) {
        0 => text.insert_str(at, pick(rng, PIECES)),
        1 => text.replace_range(at..next, ""),
        2 => text.replace_range(at..next, pick(rng, PIECES)),
        3 => text.truncate(at),
        4 => {
            let from = random_boundary(rng, text);
            let (a, b) = (from.min(at), from.max(at));
            let copy = text[a..b].to_owned();
            text.insert_str(b, &copy);
        }
        _ => {
            // 이웃한 두 글자를 맞바꾼다.
            let after = text[next..]
                .chars()
                .next()
                .map_or(next, |c| next + c.len_utf8());
            let swapped = format!("{}{}", &text[next..after], &text[at..next]);
            text.replace_range(at..after, &swapped);
        }
    }
}

/// 어떤 입력이든 파싱 결과가 지켜야 하는 것들을 확인한다. 읽혔으면 `true`.
fn check_parse_outcome(text: &str) -> bool {
    match Value::parse(text) {
        Ok(value) => {
            assert!(depth_of(&value) <= MAX_DEPTH);
            let again = value.to_json();
            assert!(
                Value::parse(&again).as_ref() == Ok(&value),
                "{text:?} -> {again:?}"
            );
            true
        }
        Err(error) => {
            assert!(error.offset() <= text.len(), "{text:?}: {error}");
            assert!(text.is_char_boundary(error.offset()), "{text:?}: {error}");
            assert!(error.line() >= 1 && error.column() >= 1);
            assert!(!error.message().is_empty());
            assert!(error.to_string().contains(error.message()));
            if error.kind() == JsonErrorKind::UnexpectedEnd {
                assert_eq!(error.offset(), text.len(), "{text:?}: {error}");
            }
            false
        }
    }
}

#[test]
fn damaged_documents_never_panic() {
    let mut rng = Xoshiro256StarStar::new(404);
    let (mut accepted, mut rejected) = (0, 0);
    for _ in 0..20_000 {
        let mut text = random_document(&mut rng).to_json();
        for _ in 0..rng.range_u32(1, 4) {
            damage(&mut rng, &mut text);
        }
        if check_parse_outcome(&text) {
            accepted += 1;
        } else {
            rejected += 1;
        }
    }
    // 두 경우가 모두 충분히 나와야 시험이 뜻이 있다.
    assert!(accepted > 500, "읽힌 것 {accepted}");
    assert!(rejected > 5000, "거부된 것 {rejected}");
}

#[test]
fn arbitrary_token_soup_never_panics() {
    let mut rng = Xoshiro256StarStar::new(405);
    let (mut accepted, mut rejected) = (0, 0);
    for _ in 0..40_000 {
        let pieces = rng.range_u32(0, 12);
        let text: String = (0..pieces).map(|_| pick(&mut rng, PIECES)).collect();
        if check_parse_outcome(&text) {
            accepted += 1;
        } else {
            rejected += 1;
        }
    }
    assert!(accepted > 100, "읽힌 것 {accepted}");
    assert!(rejected > 20_000, "거부된 것 {rejected}");
}

#[test]
fn arbitrary_unicode_text_never_panics() {
    let mut rng = Xoshiro256StarStar::new(406);
    for _ in 0..20_000 {
        let text = random_string(&mut rng, 30);
        check_parse_outcome(&text);
        // 따옴표로 싸면 대부분 문자열 하나로 읽히거나(이스케이프 문제 없으면) 오류가 난다.
        check_parse_outcome(&format!("\"{text}\""));
        check_parse_outcome(&format!("[{text}]"));
    }
}
