//! 합성 이미지 격자(사전 설정 x 배치 x CASE x 시드 x 크기)를 분석 흐름에 넣어 답과 견준 표를 찍는다.
//!
//! 실행: `cargo run -p pg_eval --release --example grain_table -- [옵션]`
//!
//! 옵션(모두 생략 가능):
//! - `--presets clean,normal,degraded` 사전 설정
//! - `--looks equiaxed,nanotwin,columnar` grain 모습(기본 equiaxed)
//! - `--layouts single,bonded` 배치
//! - `--cases 1,2` 측정 CASE
//! - `--seeds 1-6` 또는 `--seeds 1,4,9` 난수 씨앗(1~999만 받는다. 1000 이상은 판정용이다)
//! - `--variants 기본,밝기좁음,grain200` 합성 변형(`pg_eval::grain_eval::apply_variant`. 기본: 기본)
//! - `--size 1536x1024` 영상 크기(여러 번 줄 수 있다)
//! - `--region truth|auto` 분석 영역: 답의 윤곽(기본) 또는 pg_pad가 찾은 윤곽
//! - `--set key=value` 기본 설정에서 고칠 값(여러 번 줄 수 있다. 값 `auto`는 자동)
//! - `--sweep key=v1,v2,...` 값을 바꿔 가며 잰다(여러 번 주면 모든 조합. 잡음 제거 설정을 먼저 적으면 빠르다)
//! - `--rows` 이미지마다 한 줄씩도 찍는다
//! - `--brief` 설정 조합마다 한 줄로 줄여 찍는다(사전 설정별 요약)
//! - `--jobs N` 동시에 돌릴 이미지 수(기본: 논리 코어 수)
//! - `--overlay DIR` 첫 설정의 겹침 그림(PPM: 노랑 = 맞음, 빨강 = 가짜 경계, 하늘색 = 놓친 경계)을 DIR에 쓴다
//!
//! 표의 오차는 "답의 번호 지도와 답의 영역으로 같은 시험선에서 잰 값" 대비다.

use pg_eval::grain_eval::{
    GrainCase, GrainEval, Prepared, RegionSource, Summary, analyze_prepared, case_name, evaluate,
    layout_name, overlay_rgb, ppm_bytes, prepare_variant, stage_images, summarize,
};
use pg_pipeline::{SettingKind, SettingValue, Settings};
use pg_segment::boundary_mask;
use pg_synth::{Case, Layout, Look, Preset};
use std::sync::Mutex;
use std::sync::atomic::{AtomicUsize, Ordering};

struct Args {
    presets: Vec<Preset>,
    looks: Vec<Look>,
    layouts: Vec<Layout>,
    cases: Vec<Case>,
    seeds: Vec<u64>,
    variants: Vec<String>,
    sizes: Vec<(usize, usize)>,
    region: RegionSource,
    sets: Vec<(String, String)>,
    sweeps: Vec<(String, Vec<String>)>,
    rows: bool,
    brief: bool,
    jobs: usize,
    overlay: Option<String>,
}

fn parse_seeds(s: &str) -> Result<Vec<u64>, String> {
    let mut out = Vec::new();
    for part in s.split(',') {
        if let Some((a, b)) = part.split_once('-') {
            let a: u64 = a
                .parse()
                .map_err(|_| format!("씨앗을 읽지 못했다: {part}"))?;
            let b: u64 = b
                .parse()
                .map_err(|_| format!("씨앗을 읽지 못했다: {part}"))?;
            if b < a || b - a > 10_000 {
                return Err(format!("씨앗 범위가 올바르지 않다: {part}"));
            }
            out.extend(a..=b);
        } else {
            out.push(
                part.parse()
                    .map_err(|_| format!("씨앗을 읽지 못했다: {part}"))?,
            );
        }
    }
    Ok(out)
}

fn parse_args() -> Result<Args, String> {
    let mut a = Args {
        presets: Preset::all().to_vec(),
        looks: vec![Look::Equiaxed],
        layouts: vec![Layout::Single, Layout::Bonded],
        cases: vec![Case::Case1],
        seeds: (1..=4).collect(),
        variants: vec!["기본".to_string()],
        sizes: Vec::new(),
        region: RegionSource::Truth,
        sets: Vec::new(),
        sweeps: Vec::new(),
        rows: false,
        brief: false,
        jobs: std::thread::available_parallelism().map_or(4, |n| n.get()),
        overlay: None,
    };
    let argv: Vec<String> = std::env::args().skip(1).collect();
    let mut i = 0;
    while i < argv.len() {
        let key = argv[i].as_str();
        if key == "--rows" || key == "--brief" {
            a.rows |= key == "--rows";
            a.brief |= key == "--brief";
            i += 1;
            continue;
        }
        let val = argv
            .get(i + 1)
            .ok_or_else(|| format!("{key} 뒤에 값이 없다"))?
            .as_str();
        match key {
            "--presets" => {
                a.presets = val
                    .split(',')
                    .map(|s| {
                        Preset::all()
                            .into_iter()
                            .find(|p| p.name() == s)
                            .ok_or_else(|| format!("모르는 사전 설정: {s}"))
                    })
                    .collect::<Result<_, _>>()?;
            }
            "--looks" => {
                a.looks = val
                    .split(',')
                    .map(|s| {
                        Look::all()
                            .into_iter()
                            .find(|p| p.name() == s)
                            .ok_or_else(|| format!("모르는 모습: {s}"))
                    })
                    .collect::<Result<_, _>>()?;
            }
            "--layouts" => {
                a.layouts = val
                    .split(',')
                    .map(|s| match s {
                        "single" => Ok(Layout::Single),
                        "bonded" => Ok(Layout::Bonded),
                        _ => Err(format!("모르는 배치: {s}")),
                    })
                    .collect::<Result<_, _>>()?;
            }
            "--cases" => {
                a.cases = val
                    .split(',')
                    .map(|s| match s {
                        "1" => Ok(Case::Case1),
                        "2" => Ok(Case::Case2),
                        _ => Err(format!("모르는 CASE: {s}")),
                    })
                    .collect::<Result<_, _>>()?;
            }
            "--seeds" => {
                a.seeds = parse_seeds(val)?;
                if a.seeds.iter().any(|&s| s >= 1000) {
                    return Err("씨앗 1000 이상은 판정용이라 이 도구에서 쓰지 않는다".to_string());
                }
            }
            "--variants" => a.variants = val.split(',').map(str::to_string).collect(),
            "--size" => {
                let (w, h) = val
                    .split_once('x')
                    .ok_or_else(|| format!("크기는 폭x높이로 적는다: {val}"))?;
                let w: usize = w
                    .parse()
                    .map_err(|_| format!("크기를 읽지 못했다: {val}"))?;
                let h: usize = h
                    .parse()
                    .map_err(|_| format!("크기를 읽지 못했다: {val}"))?;
                a.sizes.push((w, h));
            }
            "--region" => {
                a.region = match val {
                    "truth" => RegionSource::Truth,
                    "auto" => RegionSource::AutoPad,
                    _ => return Err(format!("모르는 영역 출처: {val}")),
                };
            }
            "--set" => {
                let (k, v) = val
                    .split_once('=')
                    .ok_or_else(|| format!("--set은 key=value로 적는다: {val}"))?;
                a.sets.push((k.to_string(), v.to_string()));
            }
            "--sweep" => {
                let (k, v) = val
                    .split_once('=')
                    .ok_or_else(|| format!("--sweep은 key=v1,v2로 적는다: {val}"))?;
                a.sweeps
                    .push((k.to_string(), v.split(',').map(str::to_string).collect()));
            }
            "--jobs" => {
                a.jobs = val
                    .parse()
                    .map_err(|_| format!("--jobs 값을 읽지 못했다: {val}"))?;
            }
            "--overlay" => a.overlay = Some(val.to_string()),
            _ => return Err(format!("모르는 옵션: {key}")),
        }
        i += 2;
    }
    if a.sizes.is_empty() {
        a.sizes.push((1536, 1024));
    }
    a.jobs = a.jobs.max(1);
    Ok(a)
}

/// 글자 값을 설정에 넣는다(종류는 설정 표에서 찾는다).
fn apply(settings: &mut Settings, key: &str, value: &str) -> Result<(), String> {
    let info = Settings::describe()
        .into_iter()
        .find(|d| d.key == key)
        .ok_or_else(|| format!("없는 설정 이름: {key}"))?;
    let bad = || format!("설정값을 읽지 못했다: {key}={value}");
    let v = match info.kind {
        SettingKind::Bool => SettingValue::Bool(match value {
            "1" | "true" | "on" => true,
            "0" | "false" | "off" => false,
            _ => return Err(bad()),
        }),
        SettingKind::Int => SettingValue::Int(value.parse().map_err(|_| bad())?),
        SettingKind::Num => SettingValue::Num(value.parse().map_err(|_| bad())?),
        SettingKind::EdgeMethod => SettingValue::EdgeMethod(pg_pipeline::EdgeMethod::from_id(value).ok_or_else(bad)?),
        SettingKind::OptNum => SettingValue::OptNum(if value == "auto" {
            None
        } else {
            Some(value.parse().map_err(|_| bad())?)
        }),
    };
    settings.set(key, v).map_err(|e| e.to_string())
}

/// sweep의 모든 조합(첫 sweep이 가장 느리게 바뀐다).
fn sweep_points(sweeps: &[(String, Vec<String>)]) -> Vec<Vec<(String, String)>> {
    let mut points: Vec<Vec<(String, String)>> = vec![Vec::new()];
    for (key, values) in sweeps {
        let mut next = Vec::new();
        for p in &points {
            for v in values {
                let mut q = p.clone();
                q.push((key.clone(), v.clone()));
                next.push(q);
            }
        }
        points = next;
    }
    points
}

fn pct(v: f64) -> String {
    if v.is_nan() {
        "    -".to_string()
    } else {
        format!("{:+5.1}", 100.0 * v)
    }
}

fn upct(v: f64) -> String {
    if v.is_nan() {
        "   -".to_string()
    } else {
        format!("{:4.1}", 100.0 * v)
    }
}

fn num(v: f64) -> String {
    if v.is_nan() {
        "    -".to_string()
    } else {
        format!("{v:5.3}")
    }
}

const HEADER: &str = "묶음                         n | 절편% 치우침 |오차| 최대 | 가로  세로 | ECD% 치우침 |오차| 최대 | 수비  | 정밀 재현  F1  | BIF%p 치우침 |오차| 최대 답-설계 자동-설계 |오차| | GPD |오차| 최대 | 띠 자동/답 | barrier | Canny% |  ms | 보이는4DN 치우침 |오차| 보이는σ 치우침 |오차|";

fn summary_line(name: &str, s: &Summary) -> String {
    format!(
        "{name:<26} {:3} |      {} {} {} | {} {} |      {} {} {} | {:5.2} | {:4.2} {:4.2} {:4.2} | {:2}:   {} {} {} {}   {}  {} | {} {} | {:3}/{:<3} | {:3} | {:5.2} | {:5.0} | {} {} {} {}",
        s.images,
        pct(s.intercept_bias),
        upct(s.intercept_mae),
        upct(s.intercept_max),
        pct(s.h_bias),
        pct(s.v_bias),
        pct(s.ecd_bias),
        upct(s.ecd_mae),
        upct(s.ecd_max),
        s.count_ratio,
        s.precision,
        s.recall,
        s.f1,
        s.bond_images,
        pct(s.bif_bias),
        upct(s.bif_mae),
        upct(s.bif_max),
        pct(s.bif_truth_minus_designed),
        pct(s.bif_auto_minus_designed),
        upct(s.bif_vs_designed_mae),
        num(s.gpd_mae),
        num(s.gpd_max),
        s.slivers_auto,
        s.slivers_truth,
        s.barrier_regions,
        100.0 * s.canny_fraction,
        s.elapsed_ms,
        pct(s.vis_fixed_bias),
        upct(s.vis_fixed_mae),
        pct(s.vis_noise_bias),
        upct(s.vis_noise_mae),
    )
}

fn row_line(e: &GrainEval) -> String {
    let o = |v: Option<f64>| v.map_or("    -".to_string(), |x| format!("{x:5.3}"));
    format!(
        "  {:<34} 절편 {} (가로 {} 세로 {}) ECD {} 수비 {:4.2} F1 {:4.2} (정밀 {:4.2} 재현 {:4.2}) BIF 자동 {} 답 {} 설계 {} GPD 자동 {} 답 {} 걸친 {}/{} Dmax {} 띠 {}/{} 영역 {} 약합 {} 작합 {} Canny {:4.1}% {:5.0}ms",
        e.case.name(),
        pct(e.mean_intercept_err()),
        pct(e.h_err()),
        pct(e.v_err()),
        pct(e.ecd_err()),
        e.count_ratio(),
        e.f1,
        e.precision,
        e.recall,
        o(e.bif_auto),
        o(e.bif_truth),
        o(e.bif_designed),
        o(e.gpd_auto),
        o(e.gpd_truth),
        e.straddlers_auto,
        e.straddlers_truth,
        e.d_max_px.map_or("  -".to_string(), |d| format!("{d:3.0}")),
        e.slivers_auto,
        e.slivers_truth,
        e.n_regions,
        e.merged_weak,
        e.merged_small,
        100.0 * e.canny_fraction,
        e.elapsed_ms,
    )
}

fn write_overlay(dir: &str, p: &mut Prepared, settings: &Settings) -> Result<(), String> {
    let (analysis, _) = analyze_prepared(p, settings, 1)?;
    let found = analysis.boundary_mask();
    let truth = boundary_mask(&p.synth.truth.labels, false).map_err(|e| e.to_string())?;
    let img = &p.synth.gray8;
    let rgb = overlay_rgb(img, &found, Some(&truth), Some(&p.regions.full));
    let name = p.case.name().replace('/', "_");
    std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    let path = std::path::Path::new(dir).join(format!("{name}.ppm"));
    std::fs::write(&path, ppm_bytes(img.w, img.h, &rgb)).map_err(|e| e.to_string())?;
    let write_pgm = |suffix: &str, g: &pg_img::Gray8, scale: u8| -> Result<(), String> {
        let path = std::path::Path::new(dir).join(format!("{name}_{suffix}.pgm"));
        let mut pgm = format!("P5\n{} {}\n255\n", g.w, g.h).into_bytes();
        pgm.extend(g.data.iter().map(|&v| v.saturating_mul(scale)));
        std::fs::write(&path, pgm).map_err(|e| e.to_string())
    };
    write_pgm("raw", img, 1)?;
    if let Some(den) = p.denoised() {
        write_pgm("den", den, 1)?;
    }
    if let Some((contrast, edges)) = stage_images(p, settings)? {
        write_pgm("clahe", &contrast, 1)?;
        write_pgm("canny", &edges, 255)?;
    }
    Ok(())
}

fn main() {
    let args = match parse_args() {
        Ok(a) => a,
        Err(e) => {
            eprintln!("{e}");
            std::process::exit(2);
        }
    };
    let mut base = Settings::default();
    for (k, v) in &args.sets {
        if let Err(e) = apply(&mut base, k, v) {
            eprintln!("{e}");
            std::process::exit(2);
        }
    }
    let points = sweep_points(&args.sweeps);
    let mut point_settings = Vec::new();
    for p in &points {
        let mut s = base.clone();
        for (k, v) in p {
            if let Err(e) = apply(&mut s, k, v) {
                eprintln!("{e}");
                std::process::exit(2);
            }
        }
        point_settings.push(s);
    }

    // 이미지 목록(정해진 순서). `case_variant[i]`는 `cases[i]`의 변형 번호다.
    let mut cases = Vec::new();
    let mut case_variant: Vec<usize> = Vec::new();
    for vi in 0..args.variants.len() {
        for &(w, h) in &args.sizes {
            for &preset in &args.presets {
                for &look in &args.looks {
                    for &layout in &args.layouts {
                        for &case in &args.cases {
                            for &seed in &args.seeds {
                                cases.push(GrainCase {
                                    preset,
                                    look,
                                    layout,
                                    case,
                                    seed,
                                    width: w,
                                    height: h,
                                });
                                case_variant.push(vi);
                            }
                        }
                    }
                }
            }
        }
    }

    // 이미지를 여러 스레드로 나눠 돌린다. 결과는 이미지 순서대로 모으므로 표는 스레드 수와 무관하다.
    type Row = Vec<Result<GrainEval, String>>;
    let results: Mutex<Vec<Option<Row>>> = Mutex::new(vec![None; cases.len()]);
    let next = AtomicUsize::new(0);
    let jobs = args.jobs.min(cases.len().max(1));
    let nlm_threads = if jobs > 1 { 1 } else { 0 };
    std::thread::scope(|scope| {
        for _ in 0..jobs {
            scope.spawn(|| {
                loop {
                    let i = next.fetch_add(1, Ordering::Relaxed);
                    let Some(case) = cases.get(i) else { break };
                    let row: Row =
                        match prepare_variant(case, args.region, &args.variants[case_variant[i]]) {
                            Err(e) => point_settings.iter().map(|_| Err(e.clone())).collect(),
                            Ok(mut p) => {
                                if let Some(dir) = &args.overlay
                                    && let Err(e) = write_overlay(dir, &mut p, &point_settings[0])
                                {
                                    eprintln!("겹침 그림 실패: {e}");
                                }
                                point_settings
                                    .iter()
                                    .map(|s| evaluate(&mut p, s, nlm_threads))
                                    .collect()
                            }
                        };
                    if let Ok(mut guard) = results.lock() {
                        guard[i] = Some(row);
                    }
                }
            });
        }
    });
    let results = results.into_inner().unwrap_or_default();

    println!(
        "영역: {}, 이미지 {}장, 설정 조합 {}개, 기본 설정에서 고친 값: {:?}",
        match args.region {
            RegionSource::Truth => "답의 윤곽·접합선",
            RegionSource::AutoPad => "pg_pad 자동 윤곽·접합선",
        },
        cases.len(),
        points.len(),
        args.sets
    );
    if args.brief {
        // 변형 x 크기 x 사전 설정 x 설정 조합마다 한 줄.
        println!(
            "변형 크기 사전설정 [설정] n | 절편 치우침 |오차| 최대 | 가로 세로 치우침 | ECD 치우침 |오차| | 수비 | 정밀 재현 | 보이는{}DN 치우침 |오차| | 보이는σ 치우침 |오차| | Canny% | ms | 섞임 남음 세로 단위 | 안내(민감도 올림/줄무늬/SNR)",
            pg_eval::grain_eval::VISIBLE_DIFF_DN
        );
        for (vi, variant) in args.variants.iter().enumerate() {
            for &(w, h) in &args.sizes {
                for (pi, point) in points.iter().enumerate() {
                    let label: Vec<String> =
                        point.iter().map(|(k, v)| format!("{k}={v}")).collect();
                    for &preset in &args.presets {
                        let group: Vec<GrainEval> = cases
                            .iter()
                            .zip(&case_variant)
                            .zip(&results)
                            .filter(|((c, v), _)| {
                                **v == vi && c.preset == preset && (c.width, c.height) == (w, h)
                            })
                            .filter_map(|(_, row)| {
                                row.as_ref().and_then(|r| r[pi].as_ref().ok()).cloned()
                            })
                            .collect();
                        let s = summarize(&group);
                        println!(
                            "{variant} {w} {:<8} [{}] {:3} | {} {} {} | {} {} | {} {} | {:4.2} | {:4.2} {:4.2} | {} {} | {} {} | {:5.2} | {:5.0} | {:4.2} {:4.2} {:4.2} {:4.2} | {}/{}/{}",
                            preset.name(),
                            label.join(" "),
                            s.images,
                            pct(s.intercept_bias),
                            upct(s.intercept_mae),
                            upct(s.intercept_max),
                            pct(s.h_bias),
                            pct(s.v_bias),
                            pct(s.ecd_bias),
                            upct(s.ecd_mae),
                            s.count_ratio,
                            s.precision,
                            s.recall,
                            pct(s.vis_fixed_bias),
                            upct(s.vis_fixed_mae),
                            pct(s.vis_noise_bias),
                            upct(s.vis_noise_mae),
                            100.0 * s.canny_fraction,
                            s.elapsed_ms,
                            s.mixed_share,
                            s.unused_ratio,
                            s.vertical_share,
                            s.threshold_unit,
                            s.hint_counts[0],
                            s.hint_counts[1],
                            s.hint_counts[2],
                        );
                    }
                }
            }
        }
        return;
    }
    for (vi, variant) in args.variants.iter().enumerate() {
        for (pi, point) in points.iter().enumerate() {
            println!();
            let label: Vec<String> = point.iter().map(|(k, v)| format!("{k}={v}")).collect();
            println!(
                "== 변형: {variant}, 설정: {} ==",
                if label.is_empty() {
                    "기본".to_string()
                } else {
                    label.join(" ")
                }
            );
            println!("{HEADER}");
            let mut failures: Vec<String> = Vec::new();
            for &(w, h) in &args.sizes {
                for &preset in &args.presets {
                    let mut preset_evals: Vec<GrainEval> = Vec::new();
                    for &look in &args.looks {
                        for &layout in &args.layouts {
                            for &case in &args.cases {
                                let mut group: Vec<GrainEval> = Vec::new();
                                for ((c, &cv), row) in cases.iter().zip(&case_variant).zip(&results)
                                {
                                    if cv != vi
                                        || (c.width, c.height) != (w, h)
                                        || c.preset != preset
                                        || c.look != look
                                        || c.layout != layout
                                        || c.case != case
                                    {
                                        continue;
                                    }
                                    match row.as_ref().map(|r| &r[pi]) {
                                        Some(Ok(e)) => group.push(e.clone()),
                                        Some(Err(e)) => failures.push(format!("{}: {e}", c.name())),
                                        None => failures.push(format!("{}: 결과 없음", c.name())),
                                    }
                                }
                                let look_name = if look == Look::Equiaxed {
                                    String::new()
                                } else {
                                    format!("{} ", look.name())
                                };
                                let name = format!(
                                    "{} {}{} {} {}",
                                    preset.name(),
                                    look_name,
                                    layout_name(layout),
                                    case_name(case),
                                    w
                                );
                                println!("{}", summary_line(&name, &summarize(&group)));
                                if args.rows {
                                    for e in &group {
                                        println!("{}", row_line(e));
                                    }
                                }
                                preset_evals.extend(group);
                            }
                        }
                    }
                    let name = format!("{} 전체 {}", preset.name(), w);
                    println!("{}", summary_line(&name, &summarize(&preset_evals)));
                }
            }
            for f in &failures {
                println!("  실패: {f}");
            }
        }
    }
}
