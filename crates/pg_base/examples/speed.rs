//! pg_base의 속도를 재 본다. 숫자는 PC마다 다르므로 같은 PC에서 앞뒤를 비교할 때만 쓴다.
//!
//! 실행: `cargo run --release -p pg_base --example speed`
//!
//! 항목마다 세 번 돌려 가장 빠른 값을 적는다. 결과 값에는 시각이 들어가지 않는다
//! (시각은 걸린 시간을 재는 데만 쓴다).

use std::hint::black_box;
use std::time::Instant;

use pg_base::encode::{base64_decode, base64_encode, hex_lower};
use pg_base::json::{Obj, Value};
use pg_base::rng::Xoshiro256StarStar;
use pg_base::text::{extract_numbers, format_sig, html_escape, parse_number_lenient};

/// `work`를 세 번 돌려 가장 짧게 걸린 시간(초)을 돌려준다.
fn best_seconds<R>(mut work: impl FnMut() -> R) -> f64 {
    let mut best = f64::INFINITY;
    for _ in 0..3 {
        let started = Instant::now();
        black_box(work());
        best = best.min(started.elapsed().as_secs_f64());
    }
    best
}

/// 한 줄을 적는다: 초당 처리량, 단위, 이름. 한글은 글자 폭이 달라 줄을 맞추기 어려우므로
/// 숫자를 맨 앞에 둔다.
fn report(label: &str, amount: f64, unit: &str, seconds: f64) {
    println!("{:>10.1} {unit}  {label}", amount / seconds);
}

/// grain 측정 결과를 닮은 문서를 만든다.
fn sample_document(grains: u32) -> Value {
    let mut rng = Xoshiro256StarStar::new(2026);
    let items: Vec<Value> = (0..grains)
        .map(|id| {
            Obj::new()
                .put("id", id)
                .put("area_nm2", 2000.0 + 150_000.0 * rng.next_f64())
                .put("ecd_nm", 50.0 + 400.0 * rng.next_f64())
                .put(
                    "centroid",
                    vec![4096.0 * rng.next_f64(), 4096.0 * rng.next_f64()],
                )
                .put("on_edge", rng.range_u32(0, 8) == 0)
                .put("pad", "Cu pad 상단")
                .build()
        })
        .collect();
    Obj::new()
        .put("version", 1)
        .put("case", "CASE 1")
        .put("grains", items)
        .build()
}

fn measure_rng() {
    println!("[난수]");
    let million = 1.0e6;

    let count = 50_000_000_u32;
    let seconds = best_seconds(|| {
        let mut rng = Xoshiro256StarStar::new(1);
        let mut acc = 0_u64;
        for _ in 0..count {
            acc ^= rng.next_u64();
        }
        acc
    });
    report("next_u64", f64::from(count) / million, "백만 번/s", seconds);

    let seconds = best_seconds(|| {
        let mut rng = Xoshiro256StarStar::new(2);
        let mut acc = 0.0;
        for _ in 0..count {
            acc += rng.next_f64();
        }
        acc
    });
    report("next_f64", f64::from(count) / million, "백만 번/s", seconds);

    let seconds = best_seconds(|| {
        let mut rng = Xoshiro256StarStar::new(3);
        let mut acc = 0_u32;
        for _ in 0..count {
            acc ^= rng.range_u32(0, 1000);
        }
        acc
    });
    report(
        "range_u32(0, 1000)",
        f64::from(count) / million,
        "백만 번/s",
        seconds,
    );

    let count = 20_000_000_u32;
    let seconds = best_seconds(|| {
        let mut rng = Xoshiro256StarStar::new(4);
        let mut acc = 0.0;
        for _ in 0..count {
            acc += rng.normal();
        }
        acc
    });
    report("normal", f64::from(count) / million, "백만 번/s", seconds);

    let mut items: Vec<u32> = (0..4_000_000).collect();
    let length = items.len() as f64;
    let seconds = best_seconds(|| {
        Xoshiro256StarStar::new(5).shuffle(&mut items);
        items.first().copied()
    });
    report("shuffle(400만 개)", length / million, "백만 개/s", seconds);
}

fn measure_json() {
    println!("[JSON] grain 10만 개짜리 문서");
    let megabyte = 1.0e6;
    let document = sample_document(100_000);

    let compact = document.to_json();
    let seconds = best_seconds(|| document.to_json().len());
    report("to_json", compact.len() as f64 / megabyte, "MB/s", seconds);

    let pretty = document.to_json_pretty();
    let seconds = best_seconds(|| document.to_json_pretty().len());
    report(
        "to_json_pretty",
        pretty.len() as f64 / megabyte,
        "MB/s",
        seconds,
    );

    let seconds = best_seconds(|| Value::parse(&compact).is_ok());
    report(
        "parse(한 줄)",
        compact.len() as f64 / megabyte,
        "MB/s",
        seconds,
    );

    let seconds = best_seconds(|| Value::parse(&pretty).is_ok());
    report(
        "parse(들여쓰기)",
        pretty.len() as f64 / megabyte,
        "MB/s",
        seconds,
    );
    println!(
        "    문서 크기: 한 줄 {:.1} MB, 들여쓰기 {:.1} MB",
        compact.len() as f64 / megabyte,
        pretty.len() as f64 / megabyte
    );
}

fn measure_text() {
    println!("[글자]");
    let million = 1.0e6;
    let mut rng = Xoshiro256StarStar::new(6);

    // 크기가 여러 자릿수에 걸친 값들
    let values: Vec<f64> = (0..500_000)
        .map(|_| {
            let exponent = f64::from(rng.range_u32(0, 24));
            (0.1 + rng.next_f64()) * 1.0e-12 * 10f64.powf(exponent)
        })
        .collect();
    let count = values.len() as f64;

    let seconds = best_seconds(|| {
        let mut total = 0;
        for &value in &values {
            total += format_sig(value, 6).len();
        }
        total
    });
    report("format_sig(6자리)", count / million, "백만 번/s", seconds);

    let texts: Vec<String> = values.iter().map(|&value| format_sig(value, 6)).collect();
    let seconds = best_seconds(|| {
        let mut total = 0.0;
        for text in &texts {
            total += parse_number_lenient(text).unwrap_or(0.0);
        }
        total
    });
    report(
        "parse_number_lenient",
        count / million,
        "백만 번/s",
        seconds,
    );

    let line = "HFW=2.56e-05, PixelWidth=6.25e-09 StageT=0.907571 (1024x884) CD: 512.3 nm";
    let repeats = 300_000_u32;
    let seconds = best_seconds(|| {
        let mut total = 0;
        for _ in 0..repeats {
            total += extract_numbers(black_box(line)).len();
        }
        total
    });
    report(
        "extract_numbers(장비 정보 한 줄)",
        f64::from(repeats) / million,
        "백만 줄/s",
        seconds,
    );

    let page =
        "<tr><td class=\"name\">Cu pad 상단 & 하단</td><td>512.3 nm</td></tr>\n".repeat(100_000);
    let seconds = best_seconds(|| html_escape(&page).len());
    report("html_escape", page.len() as f64 / million, "MB/s", seconds);
}

fn measure_encode() {
    println!("[인코딩] 16 MB");
    let megabyte = 1.0e6;
    let mut rng = Xoshiro256StarStar::new(7);
    let data: Vec<u8> = (0..16_000_000).map(|_| rng.next_u64() as u8).collect();
    let size = data.len() as f64 / megabyte;

    let encoded = base64_encode(&data);
    let seconds = best_seconds(|| base64_encode(&data).len());
    report("base64_encode", size, "MB/s", seconds);

    let seconds = best_seconds(|| base64_decode(&encoded).map(|bytes| bytes.len()));
    report("base64_decode", size, "MB/s", seconds);

    let seconds = best_seconds(|| hex_lower(&data).len());
    report("hex_lower", size, "MB/s", seconds);
}

fn main() {
    if cfg!(debug_assertions) {
        println!("참고: 디버그 빌드입니다. 제대로 재려면 --release를 붙여 다시 실행하세요.\n");
    }
    measure_rng();
    measure_json();
    measure_text();
    measure_encode();
}
