//! 예시 보고서(합성 자료)를 만들어 폴더에 쓴다. `tools/check_report.py`가 부른다.
//!
//! ```text
//! cargo run -p pg_report --example make_sample -- <출력 폴더> [example|minimal|large] [장수]
//! ```
//! 쓰는 파일: `report.html`, `report.xlsx`, `input.json`(보고서 자료 JSON), `chart_means.svg`(따로 여는 SVG 예).

use std::path::PathBuf;
use std::time::Instant;

fn main() {
    let mut args = std::env::args().skip(1);
    let Some(dir) = args.next().map(PathBuf::from) else {
        eprintln!("쓰는 법: make_sample <출력 폴더> [example|minimal|large] [장수]");
        std::process::exit(2);
    };
    let kind = args.next().unwrap_or_else(|| "example".to_string());
    let n: usize = args.next().and_then(|s| s.parse().ok()).unwrap_or(20);
    let input = match kind.as_str() {
        "minimal" => pg_report::sample::minimal(),
        "large" => pg_report::sample::large(n, 3072, 2048),
        _ => pg_report::sample::example(),
    };
    if let Err(e) = std::fs::create_dir_all(&dir) {
        eprintln!("폴더를 만들지 못했습니다: {e}");
        std::process::exit(1);
    }
    let t = Instant::now();
    let report = match pg_report::build_report(&input) {
        Ok(r) => r,
        Err(e) => {
            eprintln!("보고서를 만들지 못했습니다: {e}");
            std::process::exit(1);
        }
    };
    let ms = t.elapsed().as_millis();
    let json = input.to_json().to_json();
    let chart = pg_report::svg::to_standalone(&pg_report::svg::chart_condition_means(
        &pg_report::svg::MeansChart {
            title: "예시 그래프".into(),
            axis_label: "평균 절편 길이 (nm)".into(),
            kind: pg_report::svg::ValueKind::Nm,
            zero_based: false,
            conf_label: "95%".into(),
            series: vec![
                pg_report::svg::MeansSeries {
                    name: "A".into(),
                    mean: Some(420.0),
                    ci: Some((405.0, 435.0)),
                    dies: vec![410.0, 418.0, 425.0, 431.0],
                    is_reference: true,
                    note: "die 4개".into(),
                },
                pg_report::svg::MeansSeries {
                    name: "B".into(),
                    mean: Some(468.0),
                    ci: Some((450.0, 486.0)),
                    dies: vec![455.0, 466.0, 470.0, 481.0],
                    is_reference: false,
                    note: "die 4개".into(),
                },
            ],
        },
    ));
    for (name, bytes) in [
        ("report.html", report.html.as_bytes()),
        ("report.xlsx", report.xlsx.as_slice()),
        ("input.json", json.as_bytes()),
        ("chart_means.svg", chart.as_bytes()),
    ] {
        if let Err(e) = std::fs::write(dir.join(name), bytes) {
            eprintln!("{name}을 쓰지 못했습니다: {e}");
            std::process::exit(1);
        }
    }
    println!(
        "html {} bytes, xlsx {} bytes, {} ms, images {}",
        report.html.len(),
        report.xlsx.len(),
        ms,
        input.images.len()
    );
}
