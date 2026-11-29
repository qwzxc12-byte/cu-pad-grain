//! Python으로 계산한 기준값과 비교하는 시험.
//!
//! 기준값은 `crates/pg_base/tools/make_reference.py`가 만든 `tests/reference_data/mod.rs`에 있다.
//! - SplitMix64와 Xoshiro256**는 Vigna의 공개 기준 구현을 Python으로 옮겨 계산한 값이다.
//! - JSON 숫자 표기는 Python `json.loads`로 다시 읽어 같은 값임을 확인한 글자다.

mod reference_data;

use pg_base::json::{JsonErrorKind, Obj, Value};
use pg_base::rng::{SplitMix64, Xoshiro256StarStar};
use pg_base::text::{format_sig, parse_number_lenient};
use reference_data as data;

#[test]
fn splitmix64_matches_the_reference_implementation() {
    assert_eq!(data::SPLITMIX64.len(), 6);
    for case in data::SPLITMIX64 {
        let mut rng = SplitMix64::new(case.seed);
        for (i, &expected) in case.outputs.iter().enumerate() {
            assert_eq!(rng.next_u64(), expected, "시드 {:#x}의 {i}번째", case.seed);
        }
    }
    // 널리 알려진 값: 시드 1234567의 처음 다섯 개(10진수)
    let mut rng = SplitMix64::new(1_234_567);
    let known = [
        6_457_827_717_110_365_317_u64,
        3_203_168_211_198_807_973,
        9_817_491_932_198_370_423,
        4_593_380_528_125_082_431,
        16_408_922_859_458_223_821,
    ];
    for expected in known {
        assert_eq!(rng.next_u64(), expected);
    }
}

#[test]
fn xoshiro_matches_the_reference_implementation_from_an_explicit_state() {
    let mut rng = Xoshiro256StarStar::from_state([1, 2, 3, 4]);
    for (i, &expected) in data::XOSHIRO_FROM_STATE_1234.iter().enumerate() {
        assert_eq!(rng.next_u64(), expected, "{i}번째");
    }
    // 기준 구현의 시험에 쓰이는 값(10진수)의 앞부분
    assert_eq!(
        data::XOSHIRO_FROM_STATE_1234[..4],
        [11_520, 0, 1_509_978_240, 1_215_971_899_390_074_240]
    );
}

#[test]
fn xoshiro_seeding_expands_the_seed_with_splitmix64() {
    assert_eq!(data::XOSHIRO_SEEDED.len(), 6);
    for case in data::XOSHIRO_SEEDED {
        let mut rng = Xoshiro256StarStar::new(case.seed);
        assert_eq!(rng.state(), case.state, "시드 {:#x}의 처음 상태", case.seed);
        let mut mixer = SplitMix64::new(case.seed);
        for word in case.state {
            assert_eq!(mixer.next_u64(), word);
        }
        for (i, &expected) in case.outputs.iter().enumerate() {
            assert_eq!(rng.next_u64(), expected, "시드 {:#x}의 {i}번째", case.seed);
        }
    }
}

#[test]
fn xoshiro_stays_in_step_over_a_long_run() {
    let mut rng = Xoshiro256StarStar::new(42);
    for _ in 0..100_000 {
        rng.next_u64();
    }
    for expected in data::XOSHIRO_SEED_42_AFTER_100000 {
        assert_eq!(rng.next_u64(), expected);
    }
}

#[test]
fn next_f64_uses_the_top_53_bits() {
    for (seed, expected) in data::NEXT_F64_BITS {
        let mut rng = Xoshiro256StarStar::new(*seed);
        let mut raw = Xoshiro256StarStar::new(*seed);
        for &bits in expected {
            let value = rng.next_f64();
            assert_eq!(value.to_bits(), bits, "시드 {seed}");
            // 정의대로: 위쪽 53비트 / 2^53
            let top = raw.next_u64() >> 11;
            assert_eq!(value, top as f64 / 9_007_199_254_740_992.0);
        }
    }
}

#[test]
fn range_u32_matches_the_reference() {
    for case in data::RANGE_U32 {
        let mut rng = Xoshiro256StarStar::new(case.seed);
        for (i, &expected) in case.drawn.iter().enumerate() {
            let got = rng.range_u32(case.lo, case.hi);
            assert_eq!(
                got, expected,
                "시드 {} [{}, {})의 {i}번째",
                case.seed, case.lo, case.hi
            );
            assert!((case.lo..case.hi).contains(&got));
        }
        // 버린 난수의 개수까지 같아야 상태가 같다.
        assert_eq!(rng.state(), case.state_after, "시드 {}", case.seed);
    }
}

#[test]
fn range_u64_matches_the_reference() {
    for case in data::RANGE_U64 {
        let mut rng = Xoshiro256StarStar::new(case.seed);
        for (i, &expected) in case.drawn.iter().enumerate() {
            let got = rng.range_u64(case.lo, case.hi);
            assert_eq!(
                got, expected,
                "시드 {} [{}, {})의 {i}번째",
                case.seed, case.lo, case.hi
            );
        }
        assert_eq!(rng.state(), case.state_after, "시드 {}", case.seed);
    }
}

#[test]
fn normal_is_bit_identical_to_the_reference() {
    for (seed, expected) in data::NORMAL_BITS {
        let mut rng = Xoshiro256StarStar::new(*seed);
        for (i, &bits) in expected.iter().enumerate() {
            let got = rng.normal();
            assert_eq!(
                got.to_bits(),
                bits,
                "시드 {seed}의 {i}번째: {got:e} != {:e}",
                f64::from_bits(bits)
            );
        }
    }
}

#[test]
fn normal_running_sums_are_bit_identical_to_the_reference() {
    let (seed, count, sum_bits, sum_sq_bits) = data::NORMAL_SUM;
    let mut rng = Xoshiro256StarStar::new(seed);
    let (mut sum, mut sum_sq) = (0.0_f64, 0.0_f64);
    for _ in 0..count {
        let z = rng.normal();
        sum += z;
        sum_sq += z * z;
    }
    assert_eq!(sum.to_bits(), sum_bits, "합 {sum:e}");
    assert_eq!(sum_sq.to_bits(), sum_sq_bits, "제곱합 {sum_sq:e}");
}

#[test]
fn shuffle_matches_the_reference() {
    for case in data::SHUFFLE {
        let mut rng = Xoshiro256StarStar::new(case.seed);
        let mut items: Vec<u32> = (0..case.shuffled.len() as u32).collect();
        rng.shuffle(&mut items);
        assert_eq!(items, case.shuffled, "시드 {}", case.seed);
        assert_eq!(rng.state(), case.state_after, "시드 {}", case.seed);
    }
}

#[test]
fn mixed_calls_use_the_same_amount_of_randomness_as_the_reference() {
    let expected = &data::SCENARIO;
    let mut rng = Xoshiro256StarStar::new(expected.seed);
    assert_eq!(rng.next_u64(), expected.first);
    assert_eq!(rng.next_f64().to_bits(), expected.unit_bits);
    for &value in &expected.small {
        assert_eq!(rng.range_u32(0, 3_000_000_000), value);
    }
    assert_eq!(rng.normal().to_bits(), expected.gauss_bits);
    let mut deck: Vec<u32> = (0..10).collect();
    rng.shuffle(&mut deck);
    assert_eq!(deck, expected.deck);
    for &value in &expected.wide {
        assert_eq!(rng.range_u64(0, 3 << 62), value);
    }
    assert_eq!(rng.state(), expected.state_after);
}

#[test]
fn json_numbers_are_written_the_way_python_reads_them_back() {
    assert!(data::JSON_NUMBERS.len() >= 200);
    for &(bits, text) in data::JSON_NUMBERS {
        let value = f64::from_bits(bits);
        assert_eq!(Value::Num(value).to_json(), text, "비트 {bits:#018x}");
        assert_eq!(Value::Num(value).to_json_pretty(), text);
        // 우리 파서로 다시 읽어도 같은 값이어야 한다.
        let back = Value::parse(text).unwrap().as_f64().unwrap();
        if value == 0.0 {
            assert_eq!(back, 0.0);
            assert_eq!(text, "0");
        } else {
            assert_eq!(back.to_bits(), bits, "{text}");
        }
    }
}

#[test]
fn numbers_are_read_the_way_python_reads_them() {
    assert!(data::NUMBER_PARSE.len() >= 200);
    let mut out_of_range = 0;
    for &(text, bits) in data::NUMBER_PARSE {
        // 글자가 1000자를 넘는 것도 있어서 실패 설명에는 앞부분만 넣는다.
        let shown: String = text.chars().take(40).collect();
        let in_array = format!("[{text}]");
        if bits == f64::INFINITY.to_bits() {
            out_of_range += 1;
            let error = Value::parse(text).unwrap_err();
            assert_eq!(error.kind(), JsonErrorKind::NumberOutOfRange, "{shown}");
            assert_eq!(error.offset(), 0, "{shown}");
            assert_eq!(Value::parse(&in_array).unwrap_err().offset(), 1, "{shown}");
            assert_eq!(parse_number_lenient(text), None, "{shown}");
        } else {
            let got = Value::parse(text).unwrap().as_f64().unwrap();
            assert_eq!(got.to_bits(), bits, "{shown}");
            let nested = Value::parse(&in_array).unwrap();
            assert_eq!(
                nested.at(0).and_then(Value::as_f64).map(f64::to_bits),
                Some(bits)
            );
            assert_eq!(
                parse_number_lenient(text).map(f64::to_bits),
                Some(bits),
                "{shown}"
            );
        }
    }
    assert!(out_of_range >= 8, "{out_of_range}");
}

#[test]
fn format_sig_matches_python_rounding() {
    assert!(data::FORMAT_SIG.len() >= 250);
    for &(bits, digits, text) in data::FORMAT_SIG {
        let value = f64::from_bits(bits);
        assert_eq!(format_sig(value, digits), text, "{value:e}, {digits}자리");
    }
}

/// `tools/make_reference.py`의 `sample`과 같은 값.
fn sample() -> Value {
    Obj::new()
        .put("name", "pad")
        .put("pages", vec![1, 2, 3])
        .put("empty_list", Value::Arr(Vec::new()))
        .put("empty_obj", Obj::new())
        .put(
            "nested",
            Obj::new()
                .put("ok", true)
                .put("none", Value::Null)
                .put("text", "한글 텍스트")
                .put(
                    "deep",
                    Value::Arr(vec![
                        Value::Arr(Vec::new()),
                        Value::Arr(vec![Value::Obj(Vec::new())]),
                        Value::Arr(vec![Value::from(vec![1, -2])]),
                    ]),
                ),
        )
        .put("count", 0)
        .build()
}

#[test]
fn pretty_and_compact_output_match_python_json_dumps() {
    let value = sample();
    assert_eq!(value.to_json_pretty(), data::PRETTY_SAMPLE);
    assert_eq!(value.to_json(), data::COMPACT_SAMPLE);
    assert_eq!(Value::parse(data::PRETTY_SAMPLE).as_ref(), Ok(&value));
    assert_eq!(Value::parse(data::COMPACT_SAMPLE).as_ref(), Ok(&value));
}

fn hex_to_bytes(hex: &str) -> Vec<u8> {
    hex.as_bytes()
        .chunks(2)
        .map(|pair| u8::from_str_radix(std::str::from_utf8(pair).unwrap(), 16).unwrap())
        .collect()
}

#[test]
fn documents_escaped_by_python_parse_to_the_same_value() {
    let tricky: String = data::TRICKY_CODE_POINTS
        .iter()
        .map(|&c| char::from_u32(c).unwrap())
        .collect();
    assert!(data::ESCAPED_ASCII.is_ascii());
    let from_ascii = Value::parse(data::ESCAPED_ASCII).unwrap();
    let utf8 = String::from_utf8(hex_to_bytes(data::ESCAPED_UTF8_HEX)).unwrap();
    let from_utf8 = Value::parse(&utf8).unwrap();
    assert_eq!(from_ascii, from_utf8);

    let expected = Obj::new()
        .put("글자", tricky.as_str())
        .put(
            "목록",
            Value::Arr(vec![
                Value::from(tricky.as_str()),
                Value::Obj(vec![(tricky.clone(), Value::Null)]),
            ]),
        )
        .put("수", vec![0.0, -1.0, 1.5, 1e-7, 1e21])
        .build();
    assert_eq!(from_ascii, expected);

    // 우리가 쓴 글자를 다시 읽어도 같고, 위험한 글자는 하나도 그대로 나가지 않는다.
    let ours = expected.to_json();
    assert_eq!(Value::parse(&ours).as_ref(), Ok(&expected));
    for forbidden in ['<', '>', '&', '\u{2028}', '\u{2029}', '\u{7F}', '\n', '\0'] {
        assert!(!ours.contains(forbidden), "U+{:04X}", u32::from(forbidden));
    }
}
