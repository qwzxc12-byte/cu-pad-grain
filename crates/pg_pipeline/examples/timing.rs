//! 단계별 걸린 시간 재기: 합성 Clean 3072x2048 한 장을 처음부터 분석하고, 설정을 하나씩 바꿔 다시 분석한다.
//!
//! 실행: `cargo run --release -p pg_pipeline --example timing -- [스레드 수]` (기본 8).

use pg_pipeline::{
    AnalysisInput, BondLine, CachePolicy, ImageAnalysis, Regions, RunOptions, Settings, StageCache,
    StageStatus, analyze,
};
use pg_synth::{Case, Layout, Preset, SynthSpec, generate};
use std::time::Instant;

fn show(title: &str, a: &ImageAnalysis) {
    let mut line = format!("{title:<28}");
    for r in &a.stages {
        let mark = match r.status {
            StageStatus::Computed => format!("{:7.1}", r.elapsed.as_secs_f64() * 1e3),
            StageStatus::Reused => "   다시씀".to_string(),
            StageStatus::Off => "     꺼짐".to_string(),
            StageStatus::NotNeeded => "      -".to_string(),
        };
        line.push_str(&format!(" {}:{mark}", r.stage.key()));
    }
    line.push_str(&format!(
        "  합계 {:.1} ms",
        a.total_elapsed().as_secs_f64() * 1e3
    ));
    println!("{line}");
}

fn main() {
    let threads: usize = std::env::args()
        .nth(1)
        .and_then(|s| s.parse().ok())
        .unwrap_or(8);
    println!("스레드 {threads}");
    for layout in [Layout::Single, Layout::Bonded] {
        let mut spec = SynthSpec::preset(Preset::Clean, layout, Case::Case1, 7, 3072, 2048);
        spec.databar_px = 0;
        let s = generate(&spec).expect("합성 실패");
        let t = &s.truth;
        let regions = match (&t.upper_mask, &t.lower_mask) {
            (Some(u), Some(l)) => Regions::new(t.cu_mask.clone()).with_parts(u.clone(), l.clone()),
            _ => Regions::new(t.cu_mask.clone()),
        };
        let bond = t.bond_line.map(|l| BondLine {
            y0: l.y0,
            slope: l.slope,
        });
        let mut settings = Settings::default();
        let mut cache = StageCache::new(CachePolicy::default());
        let go = |settings: &Settings, cache: &mut StageCache, title: &str| {
            let input = AnalysisInput {
                image: &s.gray8,
                regions: &regions,
                bond_line: bond,
                px_w_nm: t.px_w_nm,
                px_h_nm: t.px_h_nm,
                settings,
                group_max_px_nm: None,
            };
            let start = Instant::now();
            let a =
                analyze(&input, cache, &mut RunOptions::with_threads(threads)).expect("분석 실패");
            let wall = start.elapsed();
            show(title, &a);
            println!("{:<28} 벽시계 {:.1} ms", "", wall.as_secs_f64() * 1e3);
            a
        };
        println!("== {layout:?} 3072x2048 ==");
        let a = go(&settings, &mut cache, "처음부터");
        for p in &a.measurements.parts {
            println!(
                "  {}: 평균 절편 {:?} nm, 평균 ECD {:?} nm, grain {}",
                p.part.name(),
                p.mean_intercept_nm.value,
                p.mean_ecd_nm.value,
                p.grain_count
            );
        }
        settings.edge_sensitivity = 50.0;
        go(&settings, &mut cache, "경계 민감도만 바꿈");
        settings.min_grain_area_px = 30;
        go(&settings, &mut cache, "최소 grain 크기만 바꿈");
        settings.lines_per_dir = 100;
        go(&settings, &mut cache, "시험선 수만 바꿈");
        settings.destripe_strength = 1.0;
        go(&settings, &mut cache, "줄무늬 제거 켬");
        println!("  캐시 크기 약 {:.1} MB", cache.approx_bytes() as f64 / 1e6);
    }
}
