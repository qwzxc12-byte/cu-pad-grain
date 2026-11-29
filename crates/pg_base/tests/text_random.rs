//! 고정 시드로 만든 임의의 입력으로 `text`와 `encode`의 약속을 확인한다.
//!
//! 어떤 입력에도 panic하지 않아야 하고, 돌려준 값은 문서에 적은 규칙을 지켜야 한다.

use pg_base::encode::{base64_decode, base64_encode, hex_lower};
use pg_base::rng::Xoshiro256StarStar;
use pg_base::text::{
    extract_numbers, format_sig, html_escape, parse_number_lenient, parse_query, percent_decode,
    percent_encode,
};

fn pick<T: Copy>(rng: &mut Xoshiro256StarStar, items: &[T]) -> T {
    items[rng.range_u64(0, items.len() as u64) as usize]
}

/// 조각을 이어 붙인 글자.
fn soup(rng: &mut Xoshiro256StarStar, pieces: &[&str], max_pieces: u32) -> String {
    let count = rng.range_u32(0, max_pieces + 1);
    (0..count).map(|_| pick(rng, pieces)).collect()
}

/// 아무 유니코드 글자로 된 글자.
fn random_unicode(rng: &mut Xoshiro256StarStar, max_len: u32) -> String {
    let len = rng.range_u32(0, max_len + 1);
    (0..len)
        .map(|_| match rng.range_u32(0, 6) {
            0 | 1 => char::from_u32(rng.range_u32(0, 0x80)).unwrap_or(' '),
            2 => pick(
                rng,
                &['%', '+', '&', '=', '<', '>', '"', '\'', ' ', '?', '#', '/'],
            ),
            3 => char::from_u32(rng.range_u32(0xAC00, 0xD7A4)).unwrap_or('가'),
            _ => loop {
                if let Some(c) = char::from_u32(rng.range_u32(0, 0x11_0000)) {
                    break c;
                }
            },
        })
        .collect()
}

fn random_finite(rng: &mut Xoshiro256StarStar) -> f64 {
    loop {
        let value = match rng.range_u32(0, 4) {
            0 => f64::from_bits(rng.next_u64()),
            1 => f64::from(rng.range_u32(0, 2_000_001)) / 1000.0 - 1000.0,
            2 => rng.normal() * pick(rng, &[1e-9, 1e-4, 1.0, 1e3, 1e9, 1e15]),
            _ => f64::from(rng.range_u32(0, 100_000)),
        };
        if value.is_finite() {
            return value;
        }
    }
}

/// `[부호] (숫자 [. 숫자] | . 숫자) [e [부호] 숫자]` 꼴인지.
fn has_number_shape(text: &str) -> bool {
    let b = text.as_bytes();
    let mut i = usize::from(matches!(b.first(), Some(b'+' | b'-')));
    let digits = |from: usize| {
        let mut end = from;
        while b.get(end).is_some_and(u8::is_ascii_digit) {
            end += 1;
        }
        end
    };
    let int_end = digits(i);
    let int_len = int_end - i;
    i = int_end;
    if b.get(i) == Some(&b'.') {
        let frac_end = digits(i + 1);
        if frac_end == i + 1 {
            return false; // 끝의 점은 숫자에 넣지 않는다
        }
        i = frac_end;
    } else if int_len == 0 {
        return false;
    }
    if matches!(b.get(i), Some(b'e' | b'E')) {
        let mut k = i + 1;
        if matches!(b.get(k), Some(b'+' | b'-')) {
            k += 1;
        }
        let exp_end = digits(k);
        if exp_end == k {
            return false;
        }
        i = exp_end;
    }
    i == b.len()
}

const LINE_PIECES: &[&str] = &[
    "0",
    "1",
    "2",
    "5",
    "9",
    "12",
    "007",
    "512.3",
    ".",
    "..",
    "-",
    "+",
    "e",
    "E",
    "x",
    "X",
    "_",
    "a",
    "T",
    "StageT",
    " ",
    "  ",
    "=",
    ":",
    ",",
    "(",
    ")",
    "[",
    "]",
    "한",
    "°",
    "%",
    "0x",
    "1e",
    ".5",
    "nm",
    "\t",
    "/",
    "\u{2212}",
    "\"",
    "<",
    ">",
    "e-7",
    "E+3",
    "1e999",
    "\u{1F600}",
    "\u{A0}",
];

#[test]
fn extract_numbers_keeps_its_promises_on_random_lines() {
    let mut rng = Xoshiro256StarStar::new(1001);
    let mut total_tokens = 0;
    for _ in 0..60_000 {
        let line = soup(&mut rng, LINE_PIECES, 14);
        let tokens = extract_numbers(&line);
        let bytes = line.as_bytes();
        let mut previous_end = 0;
        for token in &tokens {
            // 위치: 겹치지 않고 순서대로, 글자 경계에 있다.
            assert!(token.start >= previous_end, "{line:?}");
            assert!(
                token.start < token.end && token.end <= line.len(),
                "{line:?}"
            );
            assert_eq!(
                line.get(token.start..token.end),
                Some(token.text.as_str()),
                "{line:?}"
            );
            previous_end = token.end;
            // 값: 유한하고, 글자를 읽은 값과 같다.
            assert!(token.value.is_finite());
            assert!(has_number_shape(&token.text), "{line:?}: {:?}", token.text);
            assert_eq!(
                parse_number_lenient(&token.text).map(f64::to_bits),
                Some(token.value.to_bits()),
                "{line:?}: {:?}",
                token.text
            );
            // 식별자에 붙은 숫자는 뽑지 않는다(숫자 사이의 x 하나만 예외).
            let body = token.start + usize::from(token.text.starts_with(['+', '-']));
            if let Some(&before) = body.checked_sub(1).and_then(|p| bytes.get(p))
                && (before.is_ascii_alphabetic() || before == b'_')
            {
                assert!(matches!(before, b'x' | b'X'), "{line:?}: {:?}", token.text);
                let two_before = body.checked_sub(2).and_then(|p| bytes.get(p));
                assert!(two_before.is_some_and(u8::is_ascii_digit), "{line:?}");
            }
            // 숫자 바로 앞뒤에 숫자가 이어지지 않는다(숫자를 중간에서 자르지 않는다).
            assert!(
                !bytes.get(token.end).is_some_and(u8::is_ascii_digit),
                "{line:?}"
            );
            let before_body = body.checked_sub(1).and_then(|p| bytes.get(p));
            assert!(!before_body.is_some_and(u8::is_ascii_digit), "{line:?}");
        }
        total_tokens += tokens.len();
        if !line.bytes().any(|b| b.is_ascii_digit()) {
            assert!(tokens.is_empty(), "{line:?}");
        }
        assert_eq!(extract_numbers(&line), tokens, "같은 입력이면 같은 결과");
    }
    assert!(total_tokens > 50_000, "{total_tokens}");
}

#[test]
fn a_written_number_is_extracted_whole() {
    let mut rng = Xoshiro256StarStar::new(1002);
    for _ in 0..30_000 {
        let value = random_finite(&mut rng);
        for text in [
            format!("{value}"),
            format!("{value:e}"),
            format!("{value:E}"),
        ] {
            if text.len() > 40 {
                continue; // 300자리 정수 같은 긴 표기는 다른 시험에서 본다
            }
            assert_eq!(
                parse_number_lenient(&text).map(f64::to_bits),
                Some(value.to_bits()),
                "{text}"
            );
            let padded = format!("  {text}\t");
            assert_eq!(
                parse_number_lenient(&padded).map(f64::to_bits),
                Some(value.to_bits())
            );
            assert_eq!(parse_number_lenient(&format!("{text} nm")), None);
            assert_eq!(parse_number_lenient(&format!("x{text}")), None);

            for (line, offset) in [
                (text.clone(), 0),
                (format!("Key={text}"), 4),
                (format!("값: {text} nm"), "값: ".len()),
                (format!("({text}, 7)"), 1),
                (format!("<v a=\"{text}\"/>"), 6),
            ] {
                let tokens = extract_numbers(&line);
                let first = tokens.first().unwrap_or_else(|| panic!("{line:?}"));
                assert_eq!(first.text, text, "{line:?}");
                assert_eq!(first.start, offset, "{line:?}");
                assert_eq!(first.value.to_bits(), value.to_bits(), "{line:?}");
            }
        }
    }
}

#[test]
fn parse_number_lenient_never_panics_and_only_returns_finite_values() {
    let mut rng = Xoshiro256StarStar::new(1003);
    let pieces: &[&str] = &[
        "0", "1", "3", "5", "7", "9", "12", "00", "42", ".", "-", "+", "e", "E", " ", "\t", "inf",
        "nan", "x", "0x", ",", "_", "\u{A0}", "\u{3000}", "한", "e5", "E-7", "1e999", "infinity",
        "\0",
    ];
    let mut accepted = 0;
    for _ in 0..80_000 {
        let text = soup(&mut rng, pieces, 8);
        if let Some(value) = parse_number_lenient(&text) {
            accepted += 1;
            assert!(value.is_finite(), "{text:?}");
            let trimmed = text.trim();
            assert!(
                trimmed
                    .bytes()
                    .all(|b| b.is_ascii_digit() || b"+-.eE".contains(&b))
            );
            assert!(trimmed.bytes().any(|b| b.is_ascii_digit()));
            assert_eq!(
                trimmed.parse::<f64>().ok().map(f64::to_bits),
                Some(value.to_bits())
            );
        }
        for unicode in [
            random_unicode(&mut rng, 8),
            format!("1{}", random_unicode(&mut rng, 3)),
        ] {
            if let Some(value) = parse_number_lenient(&unicode) {
                assert!(value.is_finite(), "{unicode:?}");
            }
        }
    }
    assert!(accepted > 2_000, "{accepted}");
}

#[test]
fn format_sig_output_reads_back_within_the_requested_precision() {
    let mut rng = Xoshiro256StarStar::new(1004);
    for _ in 0..60_000 {
        let value = random_finite(&mut rng);
        let digits = rng.range_u32(1, 18) as usize;
        let text = format_sig(value, digits);
        let Some(back) = parse_number_lenient(&text) else {
            // f64의 최댓값 바로 아래에서는 반올림한 글자(예: 1.8e308)가 f64 범위를 넘을 수 있다.
            assert!(value.abs() > 1.7e308, "{value:e} -> {text:?}");
            continue;
        };

        // 꼴: 지수는 소문자 e, '+' 없음, 끝의 0과 점 없음
        assert!(!text.contains(['+', 'E', ' ']), "{text}");
        let mantissa = text.split('e').next().unwrap_or_default();
        assert!(!mantissa.ends_with('.'), "{text}");
        if mantissa.contains('.') {
            assert!(!mantissa.ends_with('0'), "{text}");
        }
        let significant = mantissa
            .trim_start_matches(['-', '0', '.'])
            .replace('.', "");
        let significant = significant.trim_end_matches('0');
        assert!(
            significant.len() <= digits,
            "{value:e}, {digits}자리 -> {text}"
        );

        // 지수 표기는 (반올림한 값이) 1e-4 미만이거나 1e9 이상일 때만
        let magnitude = back.abs();
        let wants_exponent = magnitude != 0.0 && !(1e-4..1e9).contains(&magnitude);
        assert_eq!(text.contains('e'), wants_exponent, "{value:e} -> {text}");

        // 값: 요청한 자릿수의 반 단위 안에 있다. 17자리면 원래 값 그대로다.
        if value == 0.0 {
            assert_eq!(text, "0");
        } else if digits == 17 {
            assert_eq!(back.to_bits(), value.to_bits(), "{text}");
        } else {
            let relative = ((back - value) / value).abs();
            let half_unit = 0.5 * 10f64.powi(1 - digits as i32);
            // 뒤의 2.3e-16은 글자를 f64로 다시 읽을 때 생기는 반올림 몫이다.
            assert!(
                relative <= half_unit * 1.000001 + 2.3e-16,
                "{value:e}, {digits}자리 -> {text}"
            );
            assert_eq!(back.is_sign_negative(), value.is_sign_negative());
        }
        // 이미 반올림한 값을 다시 써도 같은 글자다. (16자리는 1e23처럼 f64에 정확히 담기지 않는
        // 10의 거듭제곱 바로 옆에서 예외가 있을 수 있어 뺀다.)
        if digits != 16 {
            assert_eq!(format_sig(back, digits), text, "{value:e}, {digits}자리");
        }
    }
}

#[test]
fn html_escape_leaves_no_markup_and_can_be_undone() {
    let mut rng = Xoshiro256StarStar::new(1005);
    for _ in 0..30_000 {
        let text = random_unicode(&mut rng, 20);
        let escaped = html_escape(&text);
        assert!(!escaped.contains(['<', '>', '"', '\'']), "{escaped:?}");
        // '&'는 다섯 가지 문자 참조의 시작으로만 남는다.
        let mut rest = escaped.as_str();
        while let Some(at) = rest.find('&') {
            let tail = &rest[at..];
            let entity = ["&amp;", "&lt;", "&gt;", "&quot;", "&#39;"]
                .into_iter()
                .find(|e| tail.starts_with(e));
            let entity = entity.unwrap_or_else(|| panic!("{escaped:?}"));
            rest = &tail[entity.len()..];
        }
        let restored = escaped
            .replace("&lt;", "<")
            .replace("&gt;", ">")
            .replace("&quot;", "\"")
            .replace("&#39;", "'")
            .replace("&amp;", "&");
        assert_eq!(restored, text);
    }
}

#[test]
fn percent_encoding_round_trips_and_decoding_never_panics() {
    let mut rng = Xoshiro256StarStar::new(1006);
    for _ in 0..30_000 {
        let text = random_unicode(&mut rng, 20);
        let encoded = percent_encode(&text);
        assert!(
            encoded
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"-._~%".contains(&b)),
            "{encoded:?}"
        );
        assert_eq!(percent_decode(&encoded).as_deref(), Ok(text.as_str()));
        // 소문자 16진수로 써도 같은 글자로 풀린다.
        assert_eq!(
            percent_decode(&encoded.to_ascii_lowercase()).ok(),
            Some(text.to_ascii_lowercase())
        );

        // 아무 글자나: 풀리면 유효한 글자열이고, '%'가 없으면 그대로다.
        let pieces: &[&str] = &[
            "%", "%4", "%41", "%ED", "%95", "%9C", "%zz", "+", "a", "한", "%00",
        ];
        let wild = soup(&mut rng, pieces, 8);
        match percent_decode(&wild) {
            Ok(decoded) => assert!(decoded.len() <= wild.len(), "{wild:?}"),
            Err(error) => assert!(!error.to_string().is_empty()),
        }
        if !text.contains('%') {
            assert_eq!(percent_decode(&text).as_deref(), Ok(text.as_str()));
        }
    }
}

#[test]
fn parse_query_returns_what_was_encoded() {
    let mut rng = Xoshiro256StarStar::new(1007);
    for _ in 0..20_000 {
        let count = rng.range_u32(0, 6);
        let pairs: Vec<(String, String)> = (0..count)
            .map(|_| (random_unicode(&mut rng, 6), random_unicode(&mut rng, 10)))
            .collect();
        let query: Vec<String> = pairs
            .iter()
            .map(|(k, v)| format!("{}={}", percent_encode(k), percent_encode(v)))
            .collect();
        let query = query.join("&");
        assert_eq!(parse_query(&query), pairs, "{query:?}");
        // 폼처럼 공백을 '+'로 써도 같다.
        assert_eq!(parse_query(&query.replace("%20", "+")), pairs, "{query:?}");
        // 빈 조각이 끼어도 같다.
        assert_eq!(parse_query(&format!("&{query}&&")), pairs, "{query:?}");

        // 아무 글자나: panic 없이 조각 수 이하의 쌍이 나온다.
        let pieces: &[&str] = &[
            "&",
            "=",
            "%",
            "%41",
            "%ED%95%9C",
            "%FF",
            "+",
            "a",
            "b",
            "한",
            ";",
            "?",
        ];
        let wild = soup(&mut rng, pieces, 12);
        let parsed = parse_query(&wild);
        assert!(parsed.len() <= wild.split('&').count(), "{wild:?}");
    }
}

#[test]
fn base64_and_hex_round_trip_random_bytes() {
    let mut rng = Xoshiro256StarStar::new(1008);
    for _ in 0..20_000 {
        let len = rng.range_u32(0, 50) as usize;
        let bytes: Vec<u8> = (0..len).map(|_| (rng.next_u64() >> 56) as u8).collect();
        let encoded = base64_encode(&bytes);
        assert_eq!(encoded.len(), len.div_ceil(3) * 4);
        assert!(
            encoded
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"+/=".contains(&b))
        );
        assert_eq!(base64_decode(&encoded).as_deref(), Ok(bytes.as_slice()));

        let hex = hex_lower(&bytes);
        assert_eq!(hex.len(), len * 2);
        let back: Vec<u8> = hex
            .as_bytes()
            .chunks(2)
            .map(|pair| u8::from_str_radix(std::str::from_utf8(pair).unwrap(), 16).unwrap())
            .collect();
        assert_eq!(back, bytes);

        // 아무 글자나: 받아들였다면 다시 인코딩했을 때 같은 글자여야 한다.
        let pieces: &[&str] = &[
            "A", "Q", "g", "w", "+", "/", "=", "Zg", "9", "-", "_", " ", "\n", "한",
        ];
        let wild = soup(&mut rng, pieces, 12);
        if let Ok(decoded) = base64_decode(&wild) {
            assert_eq!(base64_encode(&decoded), wild);
        }
        // 한 글자만 바꿔도 다른 바이트가 되거나 거부된다.
        if !encoded.is_empty() {
            let at = rng.range_u64(0, encoded.len() as u64) as usize;
            let mut changed = encoded.clone().into_bytes();
            changed[at] = if changed[at] == b'A' { b'B' } else { b'A' };
            let changed = String::from_utf8(changed).unwrap();
            assert_ne!(
                base64_decode(&changed).ok().as_deref(),
                Some(bytes.as_slice())
            );
        }
    }
}
