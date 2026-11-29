//! API.md의 예시 JSON을 실제 응답과 꼴로 대조한다.
//!
//! 예시 블록은 ```` ```json example=이름 ```` 로 시작한다. 규칙:
//! - 객체: 예시의 키는 실제에 모두 있어야 한다. 예시 객체에 `"…"` 키가 없으면 실제의 키도 모두 예시에 있어야 한다
//!   (`"…"`가 있으면 일부만 적은 객체다).
//! - 값의 종류가 같아야 한다. 예시가 `null`이면 무엇이든 되고, 실제가 `null`이면 예시가 무엇이든 된다(값이 없을 수 있다).
//! - 배열: 예시와 실제가 모두 비어 있지 않으면 예시의 첫 원소와 실제의 모든 원소를 대조한다. 예시가 빈 배열이면 원소를 보지 않는다.

#![allow(dead_code)]

use std::collections::BTreeMap;

use pg_base::Value;

fn kind(v: &Value) -> &'static str {
    match v {
        Value::Null => "null",
        Value::Bool(_) => "bool",
        Value::Num(_) => "number",
        Value::Str(_) => "string",
        Value::Arr(_) => "array",
        Value::Obj(_) => "object",
    }
}

/// 꼴을 대조한다. 어긋난 곳을 `out`에 적는다.
pub fn compare(example: &Value, actual: &Value, path: &str, out: &mut Vec<String>) {
    if example.is_null() || actual.is_null() {
        return;
    }
    match (example, actual) {
        (Value::Obj(ex), Value::Obj(ac)) => {
            let partial = ex.iter().any(|(k, _)| k == "…");
            for (k, v) in ex {
                if k == "…" {
                    continue;
                }
                match actual.get(k) {
                    None => out.push(format!("{path}.{k}: 실제 응답에 없습니다")),
                    Some(a) => compare(v, a, &format!("{path}.{k}"), out),
                }
            }
            if !partial {
                for (k, _) in ac {
                    if example.get(k).is_none() {
                        out.push(format!("{path}.{k}: 문서 예시에 없습니다"));
                    }
                }
            }
        }
        (Value::Arr(ex), Value::Arr(ac)) => {
            if let Some(first) = ex.first() {
                for (i, a) in ac.iter().enumerate() {
                    compare(first, a, &format!("{path}[{i}]"), out);
                }
            }
        }
        _ => {
            if kind(example) != kind(actual) {
                out.push(format!(
                    "{path}: 문서는 {}인데 실제는 {}입니다",
                    kind(example),
                    kind(actual)
                ));
            }
        }
    }
}

/// API.md에서 이름 붙은 예시 JSON을 모은다.
pub fn examples() -> BTreeMap<String, Value> {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("API.md");
    let text = std::fs::read_to_string(&path).expect("API.md를 읽지 못했습니다");
    let mut out = BTreeMap::new();
    let mut lines = text.lines();
    while let Some(line) = lines.next() {
        let Some(rest) = line.trim().strip_prefix("```json") else {
            continue;
        };
        let Some(name) = rest.trim().strip_prefix("example=") else {
            continue;
        };
        let mut body = String::new();
        for l in lines.by_ref() {
            if l.trim() == "```" {
                break;
            }
            body.push_str(l);
            body.push('\n');
        }
        let v = Value::parse(&body)
            .unwrap_or_else(|e| panic!("API.md 예시 {name}의 JSON이 틀렸습니다: {e}"));
        out.insert(name.trim().to_string(), v);
    }
    out
}

/// 실제 응답들과 문서 예시를 대조한다. 실제 응답이 있는 예시만 본다(모든 예시가 실제 응답을 가져야 한다).
pub fn check_examples(seen: &BTreeMap<String, Value>) {
    let ex = examples();
    assert!(!ex.is_empty(), "API.md에 예시가 없습니다");
    let mut problems = Vec::new();
    for (name, example) in &ex {
        match seen.get(name) {
            None => problems.push(format!("예시 {name}: 시험에서 받은 응답이 없습니다")),
            Some(actual) => compare(example, actual, name, &mut problems),
        }
    }
    assert!(
        problems.is_empty(),
        "API.md와 실제 응답이 어긋납니다:\n{}",
        problems.join("\n")
    );
}

#[test]
fn comparison_rules() {
    let ex = Value::parse(r#"{"a":1,"b":[{"x":"s"}],"c":null,"d":{"…":"", "k":true}}"#).unwrap();
    let ok = Value::parse(r#"{"a":2,"b":[{"x":"t"},{"x":"u"}],"c":[1],"d":{"k":false,"extra":1}}"#)
        .unwrap();
    let mut out = Vec::new();
    compare(&ex, &ok, "", &mut out);
    assert!(out.is_empty(), "{out:?}");
    let bad = Value::parse(r#"{"a":"2","b":[{"y":1}],"c":1,"d":{},"z":0}"#).unwrap();
    let mut out = Vec::new();
    compare(&ex, &bad, "", &mut out);
    assert!(out.len() >= 4, "{out:?}");
}
