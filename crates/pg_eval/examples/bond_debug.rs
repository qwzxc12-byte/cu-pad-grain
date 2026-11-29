//! 접합면 가짜 다리 진단(개발용): 합성 접합 쌍 한 장을 기본 설정으로 분석해, 참값에 없는 자동 다리를
//! 폭이 넓은 순으로 찍고, 가장 넓은 몇 개 둘레를 그림(PPM)으로 남긴다.
//!
//! 실행: `cargo run -p pg_eval --release --example bond_debug -- <preset> <seed> <폭> <높이> <출력 폴더>`
//! 씨앗은 1~999만 받는다. 그림 색: 노랑 = 자동 경계, 하늘색 = 답 경계, 빨강 = 접합선, 자홍 = 가짜 다리 열.

use pg_eval::bond_truth::{bond_truth, truth_regions};
use pg_eval::grain_eval::ppm_bytes;
use pg_pipeline::{
    AnalysisInput, BondLine, CachePolicy, RunOptions, Settings, StageCache, analyze,
};
use pg_segment::boundary_mask;
use pg_synth::{Case, Layout, Preset, SynthSpec, generate};

fn run(args: &[String]) -> Result<(), String> {
    if args.len() < 5 {
        return Err("쓰는 법: bond_debug <preset> <seed> <폭> <높이> <출력 폴더>".into());
    }
    let preset = Preset::all()
        .into_iter()
        .find(|p| p.name() == args[0])
        .ok_or("없는 preset")?;
    let seed: u64 = args[1].parse().map_err(|_| "씨앗")?;
    if !(1..=999).contains(&seed) {
        return Err("씨앗은 1~999만 받는다".into());
    }
    let w: usize = args[2].parse().map_err(|_| "폭")?;
    let h: usize = args[3].parse().map_err(|_| "높이")?;
    let out = &args[4];
    let mut spec = SynthSpec::preset(preset, Layout::Bonded, Case::Case1, seed, w, h);
    spec.databar_px = 0;
    let s = generate(&spec).map_err(|e| e.to_string())?;
    let t = &s.truth;
    let regions = truth_regions(t);
    let tl = t.bond_line.ok_or("접합선 없음")?;
    let line = BondLine {
        y0: tl.y0,
        slope: tl.slope,
    };
    let settings = Settings::default();
    let truth = bond_truth(t, &regions, &settings, None)?.ok_or("접합 쌍 아님")?;
    let input = AnalysisInput {
        image: &s.gray8,
        regions: &regions,
        bond_line: Some(line),
        px_w_nm: t.px_w_nm,
        px_h_nm: t.px_h_nm,
        settings: &settings,
        group_max_px_nm: None,
    };
    let mut cache = StageCache::new(CachePolicy::keep_all());
    let a =
        analyze(&input, &mut cache, &mut RunOptions::with_threads(0)).map_err(|e| e.to_string())?;
    let b = a.measurements.bond.as_ref().ok_or("접합면 결과 없음")?;
    let m = &b.metrics;
    let mut truth_col = vec![false; w];
    for br in &truth.bridges {
        for c in truth_col.iter_mut().take(br.x_end).skip(br.x_start) {
            *c = true;
        }
    }
    println!(
        "BIF 자동 {:.3} / 참값 {:.3}, 겹침 {}열, 자동 다리 {}열, 참값 다리 {}열",
        m.bif.unwrap_or(f64::NAN),
        truth.bif.unwrap_or(f64::NAN),
        m.overlap_cols,
        m.bridge_cols,
        truth
            .bridges
            .iter()
            .map(|b| b.x_end - b.x_start)
            .sum::<usize>()
    );
    let mut false_bridges: Vec<(usize, usize, usize, u32, f64)> = Vec::new();
    for br in &m.bridges {
        let wrong = (br.x_start..br.x_end).filter(|&x| !truth_col[x]).count();
        if wrong > 0 {
            let depth = m
                .straddlers
                .iter()
                .find(|g| g.label == br.label)
                .map_or(0.0, |g| g.depth_nm);
            false_bridges.push((wrong, br.x_start, br.x_end, br.label, depth));
        }
    }
    false_bridges.sort_by(|a, b| b.0.cmp(&a.0).then(a.1.cmp(&b.1)));
    println!("가짜 다리(틀린 열 수, x 범위, 번호, 깊이 nm, 깊이 px):");
    let px_h = t.px_h_nm;
    for f in false_bridges.iter().take(15) {
        let g = m.straddlers.iter().find(|g| g.label == f.3);
        println!(
            "  {:4}열  x {:5}..{:5}  번호 {:5}  깊이 {:7.1} nm ({:5.1} px)  위/아래 넓이 {:?}",
            f.0,
            f.1,
            f.2,
            f.3,
            f.4,
            f.4 / px_h,
            g.map(|g| (g.upper_area_px, g.lower_area_px))
        );
    }
    // 그림: 가장 넓은 가짜 다리 3개 둘레(가로 240, 세로 120).
    let labels = a.labels();
    let auto_b = boundary_mask(&labels, false).map_err(|e| e.to_string())?;
    let truth_b = boundary_mask(&t.labels, false).map_err(|e| e.to_string())?;
    for (k, f) in false_bridges.iter().take(3).enumerate() {
        let cx = (f.1 + f.2) / 2;
        let cy = line.split_row(cx, h);
        let (x0, x1) = (cx.saturating_sub(120), (cx + 120).min(w));
        let (y0, y1) = (cy.saturating_sub(60), (cy + 60).min(h));
        let (cw, ch) = (x1 - x0, y1 - y0);
        let mut rgb = Vec::with_capacity(cw * ch * 3);
        for y in y0..y1 {
            for x in x0..x1 {
                let i = y * w + x;
                let g = s.gray8.data[i];
                let on_line = line.split_row(x, h) == y;
                let fb = x >= f.1 && x < f.2 && (y + 3 >= cy && y <= cy + 2);
                let px = if auto_b.data[i] != 0 {
                    [255, 230, 0]
                } else if truth_b.data[i] != 0 {
                    [0, 200, 255]
                } else if on_line {
                    [255, 40, 40]
                } else if fb {
                    [255, 0, 255]
                } else {
                    [g, g, g]
                };
                rgb.extend_from_slice(&px);
            }
        }
        let path = format!("{out}/false_bridge_{}.ppm", k + 1);
        std::fs::write(&path, ppm_bytes(cw, ch, &rgb)).map_err(|e| e.to_string())?;
        println!("그림: {path}");
    }
    Ok(())
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if let Err(e) = run(&args) {
        eprintln!("{e}");
        std::process::exit(1);
    }
}
