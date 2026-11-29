//! 접합면 지표 표: 자동 BIF·GPD와 물리적 참값, 직선 기준 답 지도(예전 참값), 설계값을 나란히 적는다.
//!
//! 실행: `cargo run -p pg_eval --release --example bond_table -- [옵션]`
//!
//! 옵션(모두 생략 가능):
//! - `--seeds 1-8` 씨앗(1~999만 받는다. 1000 이상은 판정용이라 만들지 않는다)
//! - `--conds 3072x2048,1536x1024:grain480` 영상 크기와 변형(`:grain480`은 평균 grain 480 nm)
//! - `--presets clean,normal,degraded`
//! - `--cases c1,c2`
//! - `--rows` 이미지마다 한 줄씩도 찍는다
//! - `--bridges` (`--rows`와 함께) 넣은 넘김마다 설계 폭·깊이와 참값 다리 폭·깊이를 찍는다
//! - `--jobs N` 동시에 돌릴 이미지 수(기본 2)
//!
//! 자동 결과는 두 가지다.
//! - `답영역`: 답의 윤곽·접합선을 분석 영역으로 준 `pg_pipeline::analyze`(기본 설정)
//! - `pad`: `pg_pad::detect_pad`가 찾은 윤곽·접합선(유형이 답과 다르거나 접합선을 못 찾으면 빠진다)
//!
//! 각각 `bridge_min_depth_px` 0(기본값)과 3으로 잰다. 참값은 [`pg_eval::bond_truth`]의 물리적 참값이고
//! (걸친 grain 최소 깊이는 적용하지 않는다), 예전 참값은 답 번호 지도를 직선 접합선에 그대로 댄 값이다.
//! 합격선(BIF 2 %p, GPD 0.05)은 위아래 중 큰 평균 ECD가 64화소 이상인 이미지(`n64`)에만 적용한다.
//!
//! 자동 다리 열 분해(답영역, 깊이 0): 자동 다리의 열을 참값 다리 열과 견준다. '얕음'은 그 grain이 반대쪽으로
//! 넘어간 깊이가 2행 이하인 것, '예전에만 다리'는 틀린 열 가운데 직선 기준 답 지도(예전 참값)에서는 다리였던 열
//! (물결 조각·void)이다. 값은 겹침 구간 열 수 대비 %다.

use pg_eval::bond_truth::{BondTruth, bond_truth, spanning_mismatch, truth_regions};
use pg_eval::grain_eval::GrainCase;
use pg_pipeline::{
    AnalysisInput, BondLine, BondResult, CachePolicy, Regions, RunOptions, Settings, StageCache,
    analyze,
};
use pg_synth::{Case, Layout, Look, Preset, SynthImage, generate};
use std::sync::Mutex;
use std::sync::atomic::{AtomicUsize, Ordering};

#[derive(Debug, Clone)]
struct Cond {
    w: usize,
    h: usize,
    grain_nm: Option<f64>,
}

impl Cond {
    fn name(&self) -> String {
        match self.grain_nm {
            Some(g) => format!("{}x{} grain{g}", self.w, self.h),
            None => format!("{}x{}", self.w, self.h),
        }
    }
}

struct Args {
    seeds: Vec<u64>,
    conds: Vec<Cond>,
    presets: Vec<Preset>,
    cases: Vec<Case>,
    rows: bool,
    bridges: bool,
    jobs: usize,
}

fn parse_seeds(s: &str) -> Result<Vec<u64>, String> {
    let mut out = Vec::new();
    for part in s.split(',') {
        let bad = || format!("씨앗을 읽지 못했다: {part}");
        if let Some((a, b)) = part.split_once('-') {
            let a: u64 = a.parse().map_err(|_| bad())?;
            let b: u64 = b.parse().map_err(|_| bad())?;
            if b < a {
                return Err(bad());
            }
            out.extend(a..=b);
        } else {
            out.push(part.parse().map_err(|_| bad())?);
        }
    }
    if out.iter().any(|&s| s == 0 || s >= 1000) {
        return Err("조정·확인에는 1~999 씨앗만 쓴다(1000 이상은 판정용)".to_string());
    }
    Ok(out)
}

fn parse_cond(s: &str) -> Result<Cond, String> {
    let bad = || format!("조건을 읽지 못했다: {s}");
    let (size, var) = match s.split_once(':') {
        Some((a, b)) => (a, Some(b)),
        None => (s, None),
    };
    let (w, h) = size.split_once('x').ok_or_else(bad)?;
    let w: usize = w.parse().map_err(|_| bad())?;
    let h: usize = h.parse().map_err(|_| bad())?;
    let grain_nm = match var {
        None => None,
        Some(v) => Some(
            v.strip_prefix("grain")
                .and_then(|g| g.parse::<f64>().ok())
                .filter(|g| g.is_finite() && *g > 0.0)
                .ok_or_else(bad)?,
        ),
    };
    Ok(Cond { w, h, grain_nm })
}

fn parse_args() -> Result<Args, String> {
    let mut a = Args {
        seeds: (1..=8).collect(),
        conds: vec![
            Cond {
                w: 3072,
                h: 2048,
                grain_nm: None,
            },
            Cond {
                w: 1536,
                h: 1024,
                grain_nm: Some(480.0),
            },
        ],
        presets: Preset::all().to_vec(),
        cases: vec![Case::Case1, Case::Case2],
        rows: false,
        bridges: false,
        jobs: 2,
    };
    let args: Vec<String> = std::env::args().skip(1).collect();
    let mut i = 0;
    while i < args.len() {
        let key = args[i].as_str();
        if key == "--rows" || key == "--bridges" {
            if key == "--rows" {
                a.rows = true;
            } else {
                a.bridges = true;
            }
            i += 1;
            continue;
        }
        let val = args
            .get(i + 1)
            .ok_or_else(|| format!("{key} 뒤에 값이 없다"))?;
        match key {
            "--seeds" => a.seeds = parse_seeds(val)?,
            "--conds" => {
                a.conds = val.split(',').map(parse_cond).collect::<Result<_, _>>()?;
            }
            "--presets" => {
                a.presets = val
                    .split(',')
                    .map(|p| match p {
                        "clean" => Ok(Preset::Clean),
                        "normal" => Ok(Preset::Normal),
                        "degraded" => Ok(Preset::Degraded),
                        _ => Err(format!("모르는 사전 설정: {p}")),
                    })
                    .collect::<Result<_, _>>()?;
            }
            "--cases" => {
                a.cases = val
                    .split(',')
                    .map(|c| match c {
                        "c1" => Ok(Case::Case1),
                        "c2" => Ok(Case::Case2),
                        _ => Err(format!("모르는 CASE: {c}")),
                    })
                    .collect::<Result<_, _>>()?;
            }
            "--jobs" => {
                a.jobs = val
                    .parse::<usize>()
                    .ok()
                    .filter(|&j| j > 0)
                    .ok_or_else(|| format!("--jobs 값이 올바르지 않다: {val}"))?;
            }
            _ => return Err(format!("모르는 옵션: {key}")),
        }
        i += 2;
    }
    Ok(a)
}

/// 자동 결과 하나(설정 하나).
#[derive(Debug, Clone, Copy, Default)]
struct AutoVal {
    bif: Option<f64>,
    gpd: Option<f64>,
}

fn auto_val(b: Option<&BondResult>) -> AutoVal {
    AutoVal {
        bif: b.and_then(|b| b.bif.value),
        gpd: b.and_then(|b| b.gpd.value),
    }
}

/// 자동 다리 열 분해(열 수).
#[derive(Debug, Clone, Copy, Default)]
struct Split {
    tp_deep: usize,
    tp_shallow: usize,
    fp_deep: usize,
    fp_shallow: usize,
    fp_wave: usize,
    fn_cols: usize,
}

#[derive(Debug, Clone)]
struct Row {
    group: String,
    name: String,
    d_max_px: f64,
    designed: f64,
    truth: BondTruth,
    auto0: AutoVal,
    auto3: AutoVal,
    pad0: Option<AutoVal>,
    pad3: Option<AutoVal>,
    split: Split,
    mismatch: usize,
    /// 넘김마다: (번호, 종류, 설계 x 범위, 설계 폭 열 수, 참값 다리 열 수, 참값 다리 x 범위, 설계 깊이 nm, 참값 깊이 nm)
    bridge_detail: Vec<String>,
}

fn classify(bt: &BondTruth, auto: &BondResult, w: usize, px_w: f64, px_h: f64) -> Split {
    let mut truth_col = vec![false; w];
    for b in &bt.bridges {
        for c in truth_col.iter_mut().take(b.x_end.min(w)).skip(b.x_start) {
            *c = true;
        }
    }
    // 예전 참값(직선 기준 답 지도)에서만 다리였던 열.
    let mut wave_col = vec![false; w];
    for b in &bt.straight.metrics.bridges {
        for c in wave_col.iter_mut().take(b.x_end.min(w)).skip(b.x_start) {
            *c = true;
        }
    }
    for (c, &t) in wave_col.iter_mut().zip(&truth_col) {
        *c = *c && !t;
    }
    let m = &auto.metrics;
    let per_row = if m.col_length_nm > 0.0 {
        px_h * (px_w / m.col_length_nm)
    } else {
        px_h
    };
    let mut s = Split::default();
    let mut auto_col = vec![false; w];
    for b in &m.bridges {
        let depth = m
            .straddlers
            .iter()
            .find(|g| g.label == b.label)
            .map_or(0.0, |g| g.depth_nm);
        let shallow = depth <= 2.0 * per_row * (1.0 + 1e-9);
        for x in b.x_start..b.x_end.min(w) {
            auto_col[x] = true;
            match (truth_col[x], shallow) {
                (true, false) => s.tp_deep += 1,
                (true, true) => s.tp_shallow += 1,
                (false, false) => s.fp_deep += 1,
                (false, true) => s.fp_shallow += 1,
            }
            if !truth_col[x] && wave_col[x] {
                s.fp_wave += 1;
            }
        }
    }
    s.fn_cols = truth_col
        .iter()
        .zip(&auto_col)
        .filter(|&(&t, &a)| t && !a)
        .count();
    s
}

fn with_depth(base: &Settings, d: u32) -> Settings {
    Settings {
        bridge_min_depth_px: d,
        ..base.clone()
    }
}

fn run_auto(
    s: &SynthImage,
    regions: &Regions,
    bond: BondLine,
    cache: &mut StageCache,
    threads: usize,
) -> Result<(BondResult, BondResult), String> {
    let t = &s.truth;
    let base = Settings::default();
    let mut out = Vec::new();
    for d in [0, 3] {
        let st = with_depth(&base, d);
        let input = AnalysisInput {
            image: &s.gray8,
            regions,
            bond_line: Some(bond),
            px_w_nm: t.px_w_nm,
            px_h_nm: t.px_h_nm,
            settings: &st,
            group_max_px_nm: None,
        };
        let mut opts = RunOptions::with_threads(threads);
        let a = analyze(&input, cache, &mut opts).map_err(|e| format!("분석 실패: {e}"))?;
        out.push(
            a.measurements
                .bond
                .ok_or_else(|| "자동 결과에 접합면 결과가 없다".to_string())?,
        );
    }
    let b3 = out.pop().ok_or("결과 없음")?;
    let b0 = out.pop().ok_or("결과 없음")?;
    Ok((b0, b3))
}

fn pad_regions(s: &SynthImage) -> Option<(Regions, BondLine)> {
    let det = pg_pad::detect_pad(&s.gray8, &pg_pad::PadParams::default(), None);
    if det.kind != pg_pad::PadKind::Bonded || det.outline_status == pg_pad::OutlineStatus::NotFound
    {
        return None;
    }
    let line = det.bond.best_line()?;
    let masks = pg_pad::regions(&det.outline, Some(&line), s.gray8.w, s.gray8.h).ok()?;
    Some((
        Regions::new(masks.all),
        BondLine {
            y0: line.y0,
            slope: line.slope,
        },
    ))
}

fn one_image(
    preset: Preset,
    case: Case,
    cond: &Cond,
    seed: u64,
    threads: usize,
) -> Result<Row, String> {
    let gc = GrainCase {
        preset,
        look: Look::Equiaxed,
        layout: Layout::Bonded,
        case,
        seed,
        width: cond.w,
        height: cond.h,
    };
    let mut spec = gc.spec();
    if let Some(g) = cond.grain_nm {
        spec.grain.mean_size_nm = g;
    }
    let s = generate(&spec).map_err(|e| format!("합성 실패: {e}"))?;
    let t = &s.truth;
    let regions = truth_regions(t);
    let tl = t.bond_line.ok_or("접합선이 없다")?;
    let line = BondLine {
        y0: tl.y0,
        slope: tl.slope,
    };
    let truth = bond_truth(t, &regions, &Settings::default(), None)?.ok_or("접합 쌍이 아니다")?;
    let px = (t.px_w_nm * t.px_h_nm).sqrt();
    let d_max_px = truth.d_max_nm.map_or(f64::NAN, |d| d / px);

    let mut cache = StageCache::new(CachePolicy::default());
    let (a0, a3) = run_auto(&s, &regions, line, &mut cache, threads)?;
    let split = classify(&truth, &a0, t.width, t.px_w_nm, t.px_h_nm);
    let (pad0, pad3) = match pad_regions(&s) {
        Some((r, l)) => match run_auto(&s, &r, l, &mut cache, threads) {
            Ok((p0, p3)) => (Some(auto_val(Some(&p0))), Some(auto_val(Some(&p3)))),
            Err(_) => (None, None),
        },
        None => (None, None),
    };
    let mut bridge_detail = Vec::new();
    for rec in &t.bridges {
        let mine: Vec<&pg_measure::Bridge> = truth
            .bridges
            .iter()
            .filter(|b| b.label == rec.label)
            .collect();
        let cols: usize = mine.iter().map(|b| b.x_end - b.x_start).sum();
        let span = match (mine.first(), mine.last()) {
            (Some(a), Some(b)) => format!("{}~{}", a.x_start, b.x_end),
            _ => "-".to_string(),
        };
        let depth = truth
            .straddlers
            .iter()
            .find(|g| g.label == rec.label)
            .map_or(f64::NAN, |g| g.depth_nm);
        bridge_detail.push(format!(
            "  넘김 {} {:?}: 설계 x {:.0}~{:.0}({:.1}열), 참값 다리 {}열 x {}, 깊이 설계 {:.0} / 참값 {} nm",
            rec.label,
            rec.kind,
            rec.x_start_px,
            rec.x_end_px,
            rec.width_nm / t.px_w_nm,
            cols,
            span,
            rec.depth_nm,
            f(depth, 0)
        ));
    }
    let case_name = match case {
        Case::Case1 => "c1",
        Case::Case2 => "c2",
    };
    Ok(Row {
        group: format!("{} {} {}", cond.name(), preset.name(), case_name),
        name: gc.name(),
        d_max_px,
        designed: t.bif_designed,
        truth,
        auto0: auto_val(Some(&a0)),
        auto3: auto_val(Some(&a3)),
        pad0,
        pad3,
        split,
        mismatch: spanning_mismatch(t),
        bridge_detail,
    })
}

fn mean(v: impl Iterator<Item = f64>) -> f64 {
    let (mut s, mut n) = (0.0, 0usize);
    for x in v {
        if x.is_finite() {
            s += x;
            n += 1;
        }
    }
    if n == 0 { f64::NAN } else { s / n as f64 }
}

fn f(v: f64, d: usize) -> String {
    if v.is_finite() {
        format!("{v:.d$}")
    } else {
        "-".to_string()
    }
}

/// 자동 값과 참값 차 절댓값의 평균(둘 다 있는 이미지만).
fn mae(rows: &[&Row], a: impl Fn(&Row) -> Option<f64>, t: impl Fn(&Row) -> Option<f64>) -> f64 {
    mean(rows.iter().filter_map(|r| Some((a(r)? - t(r)?).abs())))
}

fn summary_line(label: &str, all: &[&Row]) {
    let rows: Vec<&Row> = all.iter().copied().filter(|r| r.d_max_px >= 64.0).collect();
    let n_pad = rows.iter().filter(|r| r.pad0.is_some()).count();
    let pp = |v: f64| f(100.0 * v, 1);
    let new_b = |r: &Row| r.truth.bif;
    let old_b = |r: &Row| r.truth.straight.bif.value;
    let new_g = |r: &Row| r.truth.gpd;
    let old_g = |r: &Row| r.truth.straight.gpd.value;
    let des = |r: &Row| Some(r.designed);
    println!(
        "{label} | {}/{} | {} | {} | {} | {} | {} | {} | {} | {} | {} | {} ({}) | {} | {} | {} | {} | {} | {} |",
        rows.len(),
        all.len(),
        pp(mean(rows.iter().map(|r| r.designed))),
        pp(mean(rows.iter().filter_map(|r| new_b(r)))),
        pp(mean(rows.iter().filter_map(|r| r.truth.bif_grain_level))),
        pp(mean(rows.iter().filter_map(|r| old_b(r)))),
        pp(mean(rows.iter().filter_map(|r| r.auto0.bif))),
        pp(mae(&rows, new_b, des)),
        pp(mae(&rows, |r| r.auto0.bif, new_b)),
        pp(mae(&rows, |r| r.auto0.bif, old_b)),
        pp(mae(&rows, |r| r.auto3.bif, new_b)),
        pp(mae(&rows, |r| r.pad0.and_then(|p| p.bif), new_b)),
        n_pad,
        pp(mae(&rows, |r| r.pad3.and_then(|p| p.bif), new_b)),
        f(mae(&rows, |r| r.auto0.gpd, new_g), 3),
        f(mae(&rows, |r| r.auto0.gpd, old_g), 3),
        f(mae(&rows, |r| r.auto3.gpd, new_g), 3),
        f(mae(&rows, |r| r.pad0.and_then(|p| p.gpd), new_g), 3),
        f(mae(&rows, |r| r.pad3.and_then(|p| p.gpd), new_g), 3),
    );
}

fn split_line(label: &str, all: &[&Row]) {
    let rows: Vec<&Row> = all.iter().copied().filter(|r| r.d_max_px >= 64.0).collect();
    let ov: f64 = rows.iter().map(|r| r.truth.overlap_cols as f64).sum();
    let p = |v: usize| f(100.0 * v as f64 / ov, 1);
    let sum = |g: &dyn Fn(&Row) -> usize| rows.iter().map(|r| g(r)).sum::<usize>();
    let excluded = sum(&|r| {
        r.truth
            .excluded_bridges
            .iter()
            .map(|b| b.x_end - b.x_start)
            .sum()
    });
    println!(
        "{label} | {} | {} | {} | {} | {} ({}) | {} | {} | {} | {} | {} | {} |",
        rows.len(),
        p(sum(&|r| r.split.tp_deep)),
        p(sum(&|r| r.split.tp_shallow)),
        p(sum(&|r| r.split.fp_deep)),
        p(sum(&|r| r.split.fp_shallow)),
        p(sum(&|r| r.split.fp_wave)),
        p(sum(&|r| r.split.fn_cols)),
        p(excluded),
        p(sum(&|r| r.truth.void_overlap_cols)),
        p(sum(&|r| r.truth.void_bridge_cols)),
        sum(&|r| r.truth.spanning_without_bridge.len()),
        p(sum(&|r| r.truth.bulge_cols.unwrap_or(0))),
    );
}

fn main() {
    let args = match parse_args() {
        Ok(a) => a,
        Err(e) => {
            eprintln!("{e}");
            std::process::exit(2);
        }
    };
    let mut jobs_list = Vec::new();
    for cond in &args.conds {
        for &preset in &args.presets {
            for &case in &args.cases {
                for &seed in &args.seeds {
                    jobs_list.push((cond.clone(), preset, case, seed));
                }
            }
        }
    }
    let cores = std::thread::available_parallelism().map_or(4, |n| n.get());
    let threads = (cores / args.jobs).max(1);
    let next = AtomicUsize::new(0);
    let results: Mutex<Vec<(usize, Result<Row, String>)>> = Mutex::new(Vec::new());
    std::thread::scope(|sc| {
        for _ in 0..args.jobs {
            sc.spawn(|| {
                loop {
                    let i = next.fetch_add(1, Ordering::SeqCst);
                    let Some((cond, preset, case, seed)) = jobs_list.get(i) else {
                        break;
                    };
                    let r = one_image(*preset, *case, cond, *seed, threads);
                    if let Ok(mut v) = results.lock() {
                        v.push((i, r));
                    }
                }
            });
        }
    });
    let mut results = results.into_inner().unwrap_or_default();
    results.sort_by_key(|(i, _)| *i);
    let mut rows = Vec::new();
    for (i, r) in results {
        match r {
            Ok(row) => rows.push(row),
            Err(e) => {
                let (c, p, k, s) = &jobs_list[i];
                eprintln!("실패: {} {} {:?} s{s}: {e}", c.name(), p.name(), k);
            }
        }
    }

    println!(
        "씨앗 {:?}, 이미지 {}장, 동시 {}장 x 스레드 {}",
        args.seeds,
        rows.len(),
        args.jobs,
        threads
    );
    println!(
        "spans_bond와 넘김 목록 불일치 합: {}",
        rows.iter().map(|r| r.mismatch).sum::<usize>()
    );
    if args.rows {
        println!(
            "\n이미지 | D_max px | 설계 | 새 참값 | 예전 | 자동0 | 자동3 | pad0 | pad3 | GPD 새 | 예전 | 자동0 | 자동3 | 뺀 물결 열 | void 열"
        );
        let o = |v: Option<f64>| v.map_or("-".to_string(), |x| f(100.0 * x, 1));
        let g = |v: Option<f64>| v.map_or("-".to_string(), |x| f(x, 3));
        for r in &rows {
            let ex: usize = r
                .truth
                .excluded_bridges
                .iter()
                .map(|b| b.x_end - b.x_start)
                .sum();
            println!(
                "{} | {} | {} | {} | {} | {} | {} | {} | {} | {} | {} | {} | {} | {} | {}",
                r.name,
                f(r.d_max_px, 0),
                f(100.0 * r.designed, 1),
                o(r.truth.bif),
                o(r.truth.straight.bif.value),
                o(r.auto0.bif),
                o(r.auto3.bif),
                o(r.pad0.and_then(|p| p.bif)),
                o(r.pad3.and_then(|p| p.bif)),
                g(r.truth.gpd),
                g(r.truth.straight.gpd.value),
                g(r.auto0.gpd),
                g(r.auto3.gpd),
                ex,
                r.truth.void_overlap_cols,
            );
            if args.bridges {
                for d in &r.bridge_detail {
                    println!("{d}");
                }
            }
        }
    }

    let mut groups: Vec<String> = Vec::new();
    for r in &rows {
        if !groups.contains(&r.group) {
            groups.push(r.group.clone());
        }
    }
    let mut cond_presets: Vec<String> = Vec::new();
    for r in &rows {
        let key = r
            .group
            .rsplit_once(' ')
            .map_or(r.group.clone(), |(a, _)| a.to_string());
        if !cond_presets.contains(&key) {
            cond_presets.push(key);
        }
    }

    println!(
        "\n[BIF %, GPD] 평균과 |차| 평균. n64 = 큰 평균 ECD 64화소 이상인 장수 / 전체. 값은 n64 이미지만."
    );
    println!(
        "조건 | n64 | 설계 | 새 참값 | grain 단위 | 예전 참값 | 자동0 | |새-설계| | |자동0-새| | |자동0-예전| | |자동3-새| | |pad0-새| (pad 장수) | |pad3-새| | GPD |자동0-새| | |자동0-예전| | |자동3-새| | |pad0-새| | |pad3-새| |"
    );
    for g in &groups {
        let sel: Vec<&Row> = rows.iter().filter(|r| &r.group == g).collect();
        summary_line(g, &sel);
    }
    for key in &cond_presets {
        let sel: Vec<&Row> = rows
            .iter()
            .filter(|r| r.group.starts_with(key.as_str()) && r.group.len() == key.len() + 3)
            .collect();
        summary_line(&format!("{key} 전체"), &sel);
    }

    println!(
        "\n[자동 다리 열 분해, 답영역·깊이 0, 겹침 구간 열 대비 %] 맞음(깊음/얕음), 틀림(깊음/얕음, 그중 예전 참값에서만 다리였던 열), 놓침 | 참값 진단: 걸치지 않은 grain이라 뺀 열, void 겹침 열, void로 뺀 다리 열, 다리 없는 걸친 grain 수, 걸친 grain의 넘김 구간 밖 물결 조각이라 뺀 열"
    );
    println!(
        "조건 | n64 | 맞음 깊음 | 맞음 얕음 | 틀림 깊음 | 틀림 얕음 (예전에만 다리) | 놓침 | 걸치지 않은 grain 뺌 | void 겹침 | void 뺌 | 다리 없는 걸친 grain | 넘김 밖 물결 뺌 |"
    );
    for g in &groups {
        let sel: Vec<&Row> = rows.iter().filter(|r| &r.group == g).collect();
        split_line(g, &sel);
    }
    for key in &cond_presets {
        let sel: Vec<&Row> = rows
            .iter()
            .filter(|r| r.group.starts_with(key.as_str()) && r.group.len() == key.len() + 3)
            .collect();
        split_line(&format!("{key} 전체"), &sel);
    }
}
