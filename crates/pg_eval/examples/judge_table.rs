//! 판정표: 조정에 쓰지 않은 씨앗(1000 이상)과 조정 격자에 없던 변형으로 완료 기준을 다시 잰다.
//!
//! 실행: `cargo run -p pg_eval --release --example judge_table -- [옵션]`
//!
//! 옵션(모두 생략 가능):
//! - `--part pad,grain,e2e,case2,det,hint,diag` 잴 부분(기본: diag를 뺀 전부)
//! - `--seeds 1000-1019` 씨앗(1000 이상만 받는다)
//! - `--size 1536x1024` 영상 크기
//! - `--variants 기본,grain480` 변형 이름(기본: 부분마다 정해 둔 목록)
//! - `--presets clean,normal,degraded`
//! - `--set key=value` 기본 설정에서 고칠 값(여러 번)
//! - `--rows` 이미지마다 한 줄씩도 찍는다
//! - `--jobs N` 동시에 돌릴 이미지 수
//!
//! 참값은 언제나 "답의 번호 지도와 답의 영역을 `pg_pipeline::measure_labels`로 잰 값"이다
//! (자동 분석과 같은 시험선·끝 규칙). `pg_eval::grain_eval`을 거치지 않고 여기서 따로 계산한다.
//!
//! 2차 판정에서 더한 것:
//! - 접합면 지표의 공식 참값은 `pg_eval::bond_truth`의 물리적 참값(실제 접합면을 넘은 grain만 다리)이다.
//!   예전 참값(직선 기준 답 지도)과 설계값 대비 차도 함께 찍는다.
//! - 경계 정밀도·재현율(허용 2화소), 영역 수 비, 참고 참값('보이는 경계' 지도: 밝기 차 4 DN 미만 / 잰 잡음 σ 미만인
//!   이웃을 합친 답) 대비 절편 오차.
//! - pad: 상태와 무관한 윗면·아랫면 1px 안 장수, 모든 윤곽 가운데 barrier 화소가 든 장수.
//! - 안내(`--part hint`): 분석 흐름의 진단 값과 안내(`Diagnostics::hints`)가 설정을 일부러 틀리게 했을 때 나오는지.
//! - 판정 씨앗: 1차 1000~1999, 2차 3000 이상.
//!
//! 변형(사전 설정으로 만든 `SynthSpec`의 필드를 조정 때와 다른 값으로 바꾼다):
//! - `pad작음`: pad 폭 0.62배, 높이 0.72배 / `pad넓음`: 폭 1.4배(시야의 80 %까지)
//! - `grain200`, `grain480`: 평균 grain 크기 200 nm, 480 nm(조정 때는 300 nm)
//! - `밝기좁음`: grain 밝기 70~165 DN(이웃 최소 차도 같은 비율로 줄임) / `밝기넓음`: 12~245 DN
//! - `barrier밝음`: 밝기 150 DN, 3화소 / `barrier어두움`: 4 DN, 2화소(조정 때는 분해되지 않음·225·8 DN)
//! - `절연막50`, `절연막10`: 절연막 밝기 50 DN, 10 DN(조정 때는 25 DN과 105 DN)

use pg_eval::pad_eval::{
    CondGroup, PadCondition, PadLimits, PadOutcome, run_conditions, violations,
};
use pg_img::{Labels, Mask};
use pg_pad::{BondStatus, OutlineStatus, PadKind, PadParams};
use pg_pipeline::{
    AnalysisInput, BondLine, Diagnostics, HintKind, Regions, RunOptions, SettingKind, SettingValue,
    Settings, analyze_fresh, estimate_noise_dn, measure_labels,
};
use pg_segment::compare_label_maps;
use pg_synth::{BarrierLook, Case, Layout, Look, Preset, SynthImage, SynthSpec, generate};
use std::sync::Mutex;
use std::sync::atomic::{AtomicUsize, Ordering};

/// 변형 이름 전체.
const ALL_VARIANTS: [&str; 17] = [
    "기본",
    "pad작음",
    "pad넓음",
    "grain200",
    "grain480",
    "밝기좁음",
    "밝기넓음",
    "barrier밝음",
    "barrier:225:3",
    "barrier:225:4",
    "barrier:225:5",
    "barrier:190:4",
    "barrier:110:3",
    "barrier어두움",
    "절연막50",
    "절연막:70",
    "절연막10",
];

fn shift_dielectric(s: &mut SynthSpec, new: f64) {
    let old = s.dielectric.brightness;
    s.dielectric.brightness = new;
    for layer in s.dielectric.layers.iter_mut() {
        layer.brightness = (layer.brightness - old + new).clamp(0.0, 255.0);
    }
}

/// 변형 하나를 설정에 적용한다. 모르는 이름이면 오류.
fn apply_variant(name: &str, s: &mut SynthSpec) -> Result<(), String> {
    match name {
        "기본" => {}
        "pad작음" => {
            for d in [&mut s.upper, &mut s.lower, &mut s.single] {
                d.width_nm *= 0.62;
                d.height_nm *= 0.72;
            }
        }
        "pad넓음" => {
            let cap = 0.8 * s.px_nm * s.width as f64;
            for d in [&mut s.upper, &mut s.lower, &mut s.single] {
                d.width_nm = (d.width_nm * 1.4).min(cap);
            }
        }
        "grain200" => s.grain.mean_size_nm = 200.0,
        "grain480" => s.grain.mean_size_nm = 480.0,
        "밝기좁음" => {
            let old = s.tone.range.1 - s.tone.range.0;
            s.tone.range = (70.0, 165.0);
            if old > 0.0 {
                s.tone.min_neighbor_diff_dn *= 95.0 / old;
            }
        }
        "밝기넓음" => s.tone.range = (12.0, 245.0),
        "barrier밝음" => {
            s.barrier.enabled = true;
            s.barrier.look = BarrierLook::Custom;
            s.barrier.brightness = 150.0;
            s.barrier.thickness_nm = 3.0 * s.px_nm;
        }
        "barrier어두움" => {
            s.barrier.enabled = true;
            s.barrier.look = BarrierLook::Custom;
            s.barrier.brightness = 4.0;
            s.barrier.thickness_nm = 2.0 * s.px_nm;
        }
        "절연막50" => shift_dielectric(s, 50.0),
        "절연막10" => shift_dielectric(s, 10.0),
        other => {
            // 값을 직접 주는 꼴: `barrier:밝기DN:두께px`, `절연막:밝기DN`, `grain:크기nm`.
            let parts: Vec<&str> = other.split(':').collect();
            let num = |i: usize| -> Result<f64, String> {
                parts
                    .get(i)
                    .and_then(|v| v.parse::<f64>().ok())
                    .filter(|v| v.is_finite())
                    .ok_or_else(|| format!("변형의 값을 읽지 못했다: {other}"))
            };
            match parts.first().copied() {
                Some("barrier") => {
                    s.barrier.enabled = true;
                    s.barrier.look = BarrierLook::Custom;
                    s.barrier.brightness = num(1)?;
                    s.barrier.thickness_nm = num(2)? * s.px_nm;
                }
                Some("절연막") => shift_dielectric(s, num(1)?),
                Some("grain") => s.grain.mean_size_nm = num(1)?,
                _ => return Err(format!("모르는 변형: {other}")),
            }
        }
    }
    Ok(())
}

fn layout_name(l: Layout) -> &'static str {
    match l {
        Layout::Single => "단독",
        Layout::Bonded => "접합",
    }
}

fn case_name(c: Case) -> &'static str {
    match c {
        Case::Case1 => "C1",
        Case::Case2 => "C2",
    }
}

/// 시험 조건 하나.
#[derive(Clone)]
struct Cond {
    variant: String,
    preset: Preset,
    layout: Layout,
    case: Case,
    seed: u64,
    spec: SynthSpec,
}

impl Cond {
    fn name(&self) -> String {
        format!(
            "{} {} {} {} s{}",
            self.variant,
            self.preset.name(),
            layout_name(self.layout),
            case_name(self.case),
            self.seed
        )
    }
}

#[allow(clippy::too_many_arguments)]
fn make_conds(
    look: Look,
    variants: &[String],
    presets: &[Preset],
    layouts: &[Layout],
    cases: &[Case],
    seeds: &[u64],
    w: usize,
    h: usize,
) -> Result<Vec<Cond>, String> {
    let mut out = Vec::new();
    for v in variants {
        for &preset in presets {
            for &layout in layouts {
                for &case in cases {
                    for &seed in seeds {
                        let mut spec =
                            SynthSpec::preset_with_look(preset, look, layout, case, seed, w, h);
                        spec.databar_px = 0;
                        apply_variant(v, &mut spec)?;
                        out.push(Cond {
                            variant: v.clone(),
                            preset,
                            layout,
                            case,
                            seed,
                            spec,
                        });
                    }
                }
            }
        }
    }
    Ok(out)
}

/// 이미지 한 장의 경계·측정 평가.
#[derive(Clone, Debug)]
struct GrainRow {
    /// 합친 평균 절편의 상대 오차(부위 평균, 부호 있음).
    err_int: f64,
    /// 부위별 합친 평균 절편 오차 절댓값 가운데 가장 큰 값.
    err_int_worst_part: f64,
    err_h: f64,
    err_v: f64,
    err_ecd: f64,
    bif_truth: Option<f64>,
    bif_auto: Option<f64>,
    bif_designed: f64,
    gpd_truth: Option<f64>,
    gpd_auto: Option<f64>,
    d_max_px: Option<f64>,
    truth_ecd_px: f64,
    barrier_regions: u32,
    barrier_px: u64,
    noise_est: Option<f64>,
    truth_mean_nm: Vec<(f64, f64, f64)>,
    auto_mean_nm: Vec<(f64, f64, f64)>,
    outline_auto: bool,
    bond_auto: bool,
    /// 물리적 참값(공식): BIF, GPD, 그리고 grain 단위로만 거른 BIF.
    bif_phys: Option<f64>,
    gpd_phys: Option<f64>,
    bif_grain_level: Option<f64>,
    /// 경계 정밀도·재현율(허용 2화소).
    precision: f64,
    recall: f64,
    /// 잘리지 않은 grain 수 비(자동/답, 부위 평균).
    count_ratio: f64,
    /// 참고: '보이는 경계' 지도 대비 합친 평균 절편 오차(4 DN, 잰 잡음 σ).
    vis_fixed_err: f64,
    vis_noise_err: f64,
    /// 분석 흐름의 진단 값과 안내.
    diag: Diagnostics,
    hints: Vec<HintKind>,
}

/// 밝기 차가 `min_diff` DN 미만인 이웃을 합친 답 지도를 같은 시험선으로 잰 값 대비 자동의 절편 오차(부위 평균).
fn visible_err(
    img: &SynthImage,
    t_regions: &Regions,
    t_bond: Option<&BondLine>,
    settings: &Settings,
    auto: &pg_pipeline::Measurements,
    min_diff: f32,
) -> Result<f64, String> {
    let t = &img.truth;
    let (labels, _) = t.visible_labels(min_diff);
    let vis = measure_labels(
        &labels, t_regions, t_bond, t.px_w_nm, t.px_h_nm, settings, None,
    )
    .map_err(|e| format!("보이는 경계 지도 측정 실패: {e}"))?;
    let (mut s, mut n) = (0.0, 0usize);
    for vp in &vis.parts {
        if let (Some(a), Some(v)) = (
            auto.part(vp.part).and_then(|p| p.mean_intercept_nm.value),
            vp.mean_intercept_nm.value,
        ) {
            s += a / v - 1.0;
            n += 1;
        }
    }
    Ok(if n == 0 { f64::NAN } else { s / n as f64 })
}

fn truth_regions(s: &SynthImage) -> Regions {
    let t = &s.truth;
    let r = Regions::new(t.cu_mask.clone());
    match (&t.upper_mask, &t.lower_mask) {
        (Some(u), Some(l)) => r.with_parts(u.clone(), l.clone()),
        _ => r,
    }
}

fn barrier_hits(labels: &Labels, barrier: &Mask) -> (u32, u64) {
    let max = labels.data.iter().copied().max().unwrap_or(0) as usize;
    let mut area = vec![0u64; max + 1];
    let mut on = vec![0u64; max + 1];
    for (&l, &b) in labels.data.iter().zip(&barrier.data) {
        if l == 0 {
            continue;
        }
        area[l as usize] += 1;
        if b != 0 {
            on[l as usize] += 1;
        }
    }
    let regions = area
        .iter()
        .zip(&on)
        .filter(|&(&a, &o)| a > 0 && 2 * o >= a)
        .count() as u32;
    (regions, on.iter().sum())
}

/// 합성 이미지 한 장을 분석해 답과 견준다. `auto_pad`가 참이면 `pg_pad`가 찾은 윤곽·접합선을 쓴다.
fn eval_grain(
    spec: &SynthSpec,
    settings: &Settings,
    auto_pad: bool,
    threads: usize,
) -> Result<GrainRow, String> {
    let img = generate(spec).map_err(|e| format!("합성 실패: {e}"))?;
    let t = &img.truth;
    let t_regions = truth_regions(&img);
    let t_bond = t.bond_line.map(|l| BondLine {
        y0: l.y0,
        slope: l.slope,
    });
    let (regions, bond, outline_auto, bond_auto) = if auto_pad {
        let det = pg_pad::detect_pad(&img.gray8, &PadParams::default(), None);
        let want = match spec.layout {
            Layout::Single => PadKind::Single,
            Layout::Bonded => PadKind::Bonded,
        };
        if det.kind != want {
            return Err("pad 찾기: 유형이 답과 다르다".to_string());
        }
        if det.outline_status == OutlineStatus::NotFound {
            return Err("pad 찾기: 윤곽을 찾지 못했다".to_string());
        }
        let line = match spec.layout {
            Layout::Single => None,
            Layout::Bonded => Some(
                det.bond
                    .best_line()
                    .ok_or_else(|| "pad 찾기: 접합선을 찾지 못했다".to_string())?,
            ),
        };
        let masks = pg_pad::regions(&det.outline, line.as_ref(), img.gray8.w, img.gray8.h)
            .map_err(|e| format!("pad 찾기: 영역 마스크 실패({e})"))?;
        (
            Regions::new(masks.all),
            line.map(|l| BondLine {
                y0: l.y0,
                slope: l.slope,
            }),
            det.outline_status == OutlineStatus::Auto,
            det.bond.status == BondStatus::Auto,
        )
    } else {
        (t_regions.clone(), t_bond, false, false)
    };
    let input = AnalysisInput {
        image: &img.gray8,
        regions: &regions,
        bond_line: bond,
        px_w_nm: t.px_w_nm,
        px_h_nm: t.px_h_nm,
        settings,
        group_max_px_nm: None,
    };
    let analysis = analyze_fresh(&input, &mut RunOptions::with_threads(threads))
        .map_err(|e| format!("분석 실패: {e}"))?;
    let truth = measure_labels(
        &t.labels,
        &t_regions,
        t_bond.as_ref(),
        t.px_w_nm,
        t.px_h_nm,
        settings,
        None,
    )
    .map_err(|e| format!("참값 측정 실패: {e}"))?;
    let auto = &analysis.measurements;
    let v = |m: &pg_pipeline::Metric| m.value.unwrap_or(f64::NAN);
    let (mut e_int, mut e_h, mut e_v, mut e_ecd, mut worst, mut n) =
        (0.0, 0.0, 0.0, 0.0, 0.0f64, 0);
    let (mut t_nm, mut a_nm) = (Vec::new(), Vec::new());
    let mut count = 0.0f64;
    let px = (t.px_w_nm * t.px_h_nm).sqrt();
    let mut ecd_px = 0.0f64;
    for tp in &truth.parts {
        let ap = auto
            .part(tp.part)
            .ok_or_else(|| "자동 결과에 부위가 없다".to_string())?;
        let ei = v(&ap.mean_intercept_nm) / v(&tp.mean_intercept_nm) - 1.0;
        e_int += ei;
        worst = worst.max(ei.abs());
        e_h += v(&ap.mean_horizontal_nm) / v(&tp.mean_horizontal_nm) - 1.0;
        e_v += v(&ap.mean_vertical_nm) / v(&tp.mean_vertical_nm) - 1.0;
        e_ecd += v(&ap.mean_ecd_nm) / v(&tp.mean_ecd_nm) - 1.0;
        count += ap.uncut_grain_count as f64 / tp.uncut_grain_count.max(1) as f64;
        ecd_px = ecd_px.max(v(&tp.mean_ecd_nm) / px);
        t_nm.push((
            v(&tp.mean_horizontal_nm),
            v(&tp.mean_vertical_nm),
            v(&tp.mean_ecd_nm),
        ));
        a_nm.push((
            v(&ap.mean_horizontal_nm),
            v(&ap.mean_vertical_nm),
            v(&ap.mean_ecd_nm),
        ));
        n += 1;
    }
    if n == 0 {
        return Err("부위가 없다".to_string());
    }
    let nf = n as f64;
    let labels = analysis.labels();
    let (barrier_regions, barrier_px) = barrier_hits(&labels, &t.barrier_mask);
    let (tb, ab) = (truth.bond.as_ref(), auto.bond.as_ref());
    let score =
        compare_label_maps(&labels, &t.labels, 2.0).map_err(|e| format!("경계 비교 실패: {e}"))?;
    let phys = pg_eval::bond_truth::bond_truth(t, &t_regions, settings, None)?;
    let noise_est = estimate_noise_dn(&img.gray8, &regions.full);
    let vis_fixed_err = visible_err(&img, &t_regions, t_bond.as_ref(), settings, auto, 4.0)?;
    let vis_noise_err = match noise_est {
        Some(n) if n.is_finite() => {
            visible_err(&img, &t_regions, t_bond.as_ref(), settings, auto, n as f32)?
        }
        _ => f64::NAN,
    };
    let diag = analysis.diagnostics;
    Ok(GrainRow {
        bif_phys: phys.as_ref().and_then(|b| b.bif),
        gpd_phys: phys.as_ref().and_then(|b| b.gpd),
        bif_grain_level: phys.as_ref().and_then(|b| b.bif_grain_level),
        precision: score.boundary.precision,
        recall: score.boundary.recall,
        count_ratio: count / nf,
        vis_fixed_err,
        vis_noise_err,
        diag,
        hints: diag.hints(settings).iter().map(|h| h.kind).collect(),
        err_int: e_int / nf,
        err_int_worst_part: worst,
        err_h: e_h / nf,
        err_v: e_v / nf,
        err_ecd: e_ecd / nf,
        bif_truth: tb.and_then(|b| b.bif.value),
        bif_auto: ab.and_then(|b| b.bif.value),
        bif_designed: t.bif_designed,
        gpd_truth: tb.and_then(|b| b.gpd.value),
        gpd_auto: ab.and_then(|b| b.gpd.value),
        d_max_px: tb.and_then(|b| b.metrics.d_max_nm).map(|d| d / px),
        truth_ecd_px: ecd_px,
        barrier_regions,
        barrier_px,
        noise_est,
        truth_mean_nm: t_nm,
        auto_mean_nm: a_nm,
        outline_auto,
        bond_auto,
    })
}

/// 일을 `jobs`개 스레드로 나눠 돌린다. 결과는 입력 순서대로다.
fn par_map<T: Sync, R: Send>(items: &[T], jobs: usize, f: impl Fn(&T) -> R + Sync) -> Vec<R> {
    let next = AtomicUsize::new(0);
    let out: Mutex<Vec<(usize, R)>> = Mutex::new(Vec::with_capacity(items.len()));
    std::thread::scope(|sc| {
        for _ in 0..jobs.clamp(1, 64) {
            sc.spawn(|| {
                loop {
                    let i = next.fetch_add(1, Ordering::Relaxed);
                    let Some(item) = items.get(i) else { break };
                    let r = f(item);
                    if let Ok(mut g) = out.lock() {
                        g.push((i, r));
                    }
                }
            });
        }
    });
    let mut v = out.into_inner().unwrap_or_default();
    v.sort_by_key(|(i, _)| *i);
    v.into_iter().map(|(_, r)| r).collect()
}

/// 평균, 최댓값, 한도 이하인 개수.
fn stat(vals: &[f64], limit: f64) -> (f64, f64, usize) {
    if vals.is_empty() {
        return (f64::NAN, f64::NAN, 0);
    }
    let mut sum = 0.0;
    let mut max = f64::NEG_INFINITY;
    let mut pass = 0;
    for &v in vals {
        sum += v;
        max = max.max(v);
        if v <= limit {
            pass += 1;
        }
    }
    (sum / vals.len() as f64, max, pass)
}

fn mean(vals: &[f64]) -> f64 {
    if vals.is_empty() {
        f64::NAN
    } else {
        vals.iter().sum::<f64>() / vals.len() as f64
    }
}

fn limits(preset: Preset) -> (f64, f64) {
    match preset {
        Preset::Clean => (0.02, 0.05),
        Preset::Normal => (0.05, 0.05),
        Preset::Degraded => (0.10, 0.10),
    }
}

struct Args {
    parts: Vec<String>,
    seeds: Vec<u64>,
    size: (usize, usize),
    variants: Option<Vec<String>>,
    presets: Vec<Preset>,
    sets: Vec<(String, String)>,
    rows: bool,
    jobs: usize,
}

fn parse_seeds(s: &str) -> Result<Vec<u64>, String> {
    let mut out = Vec::new();
    for part in s.split(',') {
        let bad = || format!("씨앗을 읽지 못했다: {part}");
        if let Some((a, b)) = part.split_once('-') {
            let a: u64 = a.parse().map_err(|_| bad())?;
            let b: u64 = b.parse().map_err(|_| bad())?;
            if b < a || b - a > 10_000 {
                return Err(bad());
            }
            out.extend(a..=b);
        } else {
            out.push(part.parse().map_err(|_| bad())?);
        }
    }
    if out.iter().any(|&s| s < 1000) {
        return Err("판정에는 1000 이상의 씨앗만 쓴다".to_string());
    }
    Ok(out)
}

fn parse_args() -> Result<Args, String> {
    let mut a = Args {
        parts: ["pad", "grain", "e2e", "case2", "det", "hint"]
            .iter()
            .map(|s| s.to_string())
            .collect(),
        seeds: (1000..=1019).collect(),
        size: (1536, 1024),
        variants: None,
        presets: Preset::all().to_vec(),
        sets: Vec::new(),
        rows: false,
        jobs: std::thread::available_parallelism().map_or(4, |n| n.get()),
    };
    let args: Vec<String> = std::env::args().skip(1).collect();
    let mut i = 0;
    while i < args.len() {
        let key = args[i].as_str();
        if key == "--rows" {
            a.rows = true;
            i += 1;
            continue;
        }
        let val = args
            .get(i + 1)
            .ok_or_else(|| format!("{key} 뒤에 값이 없다"))?;
        match key {
            "--part" => a.parts = val.split(',').map(str::to_string).collect(),
            "--seeds" => a.seeds = parse_seeds(val)?,
            "--size" => {
                let (w, h) = val
                    .split_once('x')
                    .ok_or_else(|| "--size는 폭x높이로 적는다".to_string())?;
                a.size = (
                    w.parse().map_err(|_| "폭을 읽지 못했다".to_string())?,
                    h.parse().map_err(|_| "높이를 읽지 못했다".to_string())?,
                );
            }
            "--variants" => a.variants = Some(val.split(',').map(str::to_string).collect()),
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
            "--set" => {
                let (k, v) = val
                    .split_once('=')
                    .ok_or_else(|| "--set은 key=value로 적는다".to_string())?;
                a.sets.push((k.to_string(), v.to_string()));
            }
            "--jobs" => a.jobs = val.parse().map_err(|_| "--jobs 값".to_string())?,
            other => return Err(format!("모르는 옵션: {other}")),
        }
        i += 2;
    }
    Ok(a)
}

fn build_settings(sets: &[(String, String)]) -> Result<Settings, String> {
    let mut s = Settings::default();
    for (k, v) in sets {
        let info = Settings::describe()
            .into_iter()
            .find(|d| d.key == k.as_str())
            .ok_or_else(|| format!("모르는 설정: {k}"))?;
        let bad = || format!("설정 값을 읽지 못했다: {k}={v}");
        let value = match info.kind {
            SettingKind::Bool => SettingValue::Bool(match v.as_str() {
                "true" | "1" | "on" => true,
                "false" | "0" | "off" => false,
                _ => return Err(bad()),
            }),
            SettingKind::Int => SettingValue::Int(v.parse().map_err(|_| bad())?),
            SettingKind::Num => SettingValue::Num(v.parse().map_err(|_| bad())?),
            SettingKind::EdgeMethod => SettingValue::EdgeMethod(pg_pipeline::EdgeMethod::from_id(v).ok_or_else(bad)?),
            SettingKind::OptNum => SettingValue::OptNum(if v == "auto" {
                None
            } else {
                Some(v.parse().map_err(|_| bad())?)
            }),
        };
        s.set(k, value).map_err(|e| format!("{k}: {e}"))?;
    }
    Ok(s)
}

fn variant_list(args: &Args, default: &[&str]) -> Vec<String> {
    args.variants
        .clone()
        .unwrap_or_else(|| default.iter().map(|s| s.to_string()).collect())
}

// ---------------------------------------------------------------------------
// pad 윤곽·접합선
// ---------------------------------------------------------------------------

fn part_pad(args: &Args) -> Result<(), String> {
    let variants = variant_list(args, &ALL_VARIANTS);
    let (w, h) = args.size;
    let conds = make_conds(
        Look::Equiaxed,
        &variants,
        &args.presets,
        &[Layout::Bonded, Layout::Single],
        &[Case::Case1, Case::Case2],
        &args.seeds,
        w,
        h,
    )?;
    let pcs: Vec<PadCondition> = conds
        .iter()
        .map(|c| PadCondition {
            name: c.name(),
            group: CondGroup::Variant,
            preset: c.preset,
            bond_visible: c.layout == Layout::Bonded && c.spec.dielectric.bond_line.visible,
            spec: c.spec.clone(),
            crop: None,
            expect_not_auto: false,
        })
        .collect();
    let outcomes: Vec<PadOutcome> = run_conditions(&pcs, &PadParams::default(), args.jobs.min(16));
    let lim = PadLimits::default();
    println!(
        "== pad 윤곽·접합선: 조건 {}개, {w}x{h}, 씨앗 {}개 ==",
        conds.len(),
        args.seeds.len()
    );
    println!(
        "옆벽 오차 = 안으로 들이기 전 Cu 면 직선과 답 옆벽의 가로 거리 최댓값(화소). 한도: 옆벽 1, 접합선 2."
    );
    println!(
        "변형 사전설정 | 장수 실패 유형틀림(확신) | 전체: 옆벽<=1 (평균 최대) | 자동윤곽: 수 옆벽초과 최대 면최대 barrier장수(최대화소) | 접합선(보이는 접합): 수 찾음 <=2 (최대) 자동 자동초과 자동최대 | 어김"
    );
    let mut failures: Vec<String> = Vec::new();
    let mut tot_auto = 0usize;
    let mut tot_auto_over = 0usize;
    for v in &variants {
        for &preset in &args.presets {
            let sel: Vec<(&Cond, &PadOutcome)> = conds
                .iter()
                .zip(&outcomes)
                .filter(|(c, _)| &c.variant == v && c.preset == preset)
                .collect();
            if sel.is_empty() {
                continue;
            }
            let n = sel.len();
            let errors = sel.iter().filter(|(_, o)| o.error.is_some()).count();
            let mut kind_wrong = 0;
            let mut kind_sure_wrong = 0;
            let mut walls: Vec<f64> = Vec::new();
            let (mut auto_n, mut auto_over, mut auto_max, mut auto_face) = (0, 0, 0.0f64, 0.0f64);
            let (mut bar_n, mut bar_max) = (0usize, 0usize);
            let (mut face_within, mut bar_all, mut auto_face_over) = (0usize, 0usize, 0usize);
            let (mut hidden_auto, mut acc_not_auto) = (0usize, 0usize);
            let (mut bond_n, mut bond_found, mut bond_ok, mut bond_max) = (0, 0, 0, 0.0f64);
            let (mut bond_auto, mut bond_auto_over, mut bond_auto_max) = (0, 0, 0.0f64);
            let mut viol = 0;
            for (c, o) in &sel {
                let bad = violations(o, &lim);
                if !bad.is_empty() {
                    viol += 1;
                    if preset != Preset::Degraded {
                        failures.push(format!("{}: {}", c.name(), bad.join("; ")));
                    }
                }
                let Some(m) = &o.metrics else { continue };
                if !m.kind_ok {
                    kind_wrong += 1;
                    if o.kind_status == pg_pad::Confidence::Sure {
                        kind_sure_wrong += 1;
                    }
                }
                walls.push(m.raw_wall_max);
                // NaN(면이 없는 경우)은 넘지 않은 것으로 센다.
                let face_over = m.raw_top_max > lim.face_px || m.raw_bottom_max > lim.face_px;
                if !face_over {
                    face_within += 1;
                }
                if m.barrier_in > 0 {
                    bar_all += 1;
                }
                if c.layout == Layout::Bonded
                    && !o.bond_visible
                    && o.bond_status == BondStatus::Auto
                {
                    hidden_auto += 1;
                }
                if o.outline_status != OutlineStatus::Auto
                    && m.kind_ok
                    && m.raw_wall_max <= lim.wall_px
                    && !face_over
                    && m.barrier_in == 0
                {
                    acc_not_auto += 1;
                }
                if o.outline_status == OutlineStatus::Auto && face_over {
                    auto_face_over += 1;
                }
                if o.outline_status == OutlineStatus::Auto {
                    auto_n += 1;
                    if m.raw_wall_max > lim.wall_px {
                        auto_over += 1;
                    }
                    auto_max = auto_max.max(m.raw_wall_max);
                    for f in [m.raw_top_max, m.raw_bottom_max] {
                        if !f.is_nan() {
                            auto_face = auto_face.max(f);
                        }
                    }
                    if m.barrier_in > 0 {
                        bar_n += 1;
                        bar_max = bar_max.max(m.barrier_in);
                    }
                }
                if o.bond_visible {
                    bond_n += 1;
                    if let Some(e) = m.bond_max {
                        bond_found += 1;
                        bond_max = bond_max.max(e);
                        if e <= lim.bond_px {
                            bond_ok += 1;
                        }
                        if o.bond_status == BondStatus::Auto {
                            bond_auto += 1;
                            bond_auto_max = bond_auto_max.max(e);
                            if e > lim.bond_px {
                                bond_auto_over += 1;
                            }
                        }
                    }
                }
            }
            let finite: Vec<f64> = walls.iter().copied().filter(|x| x.is_finite()).collect();
            let within = walls.iter().filter(|&&x| x <= lim.wall_px).count();
            let fmax = finite.iter().copied().fold(0.0, f64::max);
            if preset != Preset::Degraded {
                tot_auto += auto_n;
                tot_auto_over += auto_over;
            }
            println!(
                "{v} {} | {n} {errors} {kind_wrong}({kind_sure_wrong}) | {within}/{} ({:.2} {:.2}) | {auto_n} {auto_over} {auto_max:.2} {auto_face:.2} {bar_n}({bar_max}) | {bond_n} {bond_found} {bond_ok} ({bond_max:.2}) {bond_auto} {bond_auto_over} {bond_auto_max:.2} | {viol} || 면<=1 {face_within} | 자동 중 면 초과 {auto_face_over} | barrier 든 윤곽(전체) {bar_all} | 안 보이는 접합선 자동 {hidden_auto} | 정확한데 자동 아님 {acc_not_auto}",
                preset.name(),
                walls.len(),
                mean(&finite),
                fmax,
            );
            if args.rows {
                for (c, o) in &sel {
                    if let Some(m) = &o.metrics {
                        println!(
                            "    {} 윤곽 {:?} 접합선 {:?} 유형 {:?}/{:?} 옆벽 {:.2} 윗면 {:.2} 아랫면 {:.2} 접합선 {:?} barrier {}",
                            c.name(),
                            o.outline_status,
                            o.bond_status,
                            o.kind,
                            o.kind_status,
                            m.raw_wall_max,
                            m.raw_top_max,
                            m.raw_bottom_max,
                            m.bond_max,
                            m.barrier_in
                        );
                    } else {
                        println!("    {} 실패: {:?}", c.name(), o.error);
                    }
                }
            }
        }
    }
    println!("Clean·Normal 자동 윤곽 {tot_auto}장 가운데 옆벽 한도 초과 {tot_auto_over}장");
    println!("Clean·Normal에서 합격선을 어긴 조건 {}개:", failures.len());
    for f in &failures {
        println!("  - {f}");
    }
    Ok(())
}

// ---------------------------------------------------------------------------
// 경계 인식·측정
// ---------------------------------------------------------------------------

fn print_grain_header() {
    println!(
        "묶음 | 장수 실패 | 절편 |오차|% 평균 최대 치우침 합격 | 가로 세로 치우침% | ECD |오차|% 평균 최대 치우침 합격 | 접합(Dmax>=64), 예전 참값(직선 기준 답 지도): 수 BIF|차|%p 평균 최대 합격, 자동-설계 평균, 답-설계 평균, GPD|차| 평균 최대 합격 | barrier 영역/화소 | 답 ECD px || 수비 정밀/재현 | 보이는 경계 대비 절편 |오차|% 4DN, 잡음σ (치우침) | 물리 참값(공식): 수 BIF|차|%p 평균 최대 합격, 자동-물리 치우침, 물리-설계, grain단위-설계, GPD|차| 평균 최대 합격 | 안내 민감도/줄무늬/SNR | 잡음 퍼짐 배수 단위"
    );
}

fn print_grain_group(name: &str, preset: Preset, rows: &[&Result<GrainRow, String>]) {
    let ok: Vec<&GrainRow> = rows.iter().filter_map(|r| r.as_ref().ok()).collect();
    let fails = rows.len() - ok.len();
    let (li, le) = limits(preset);
    let ints: Vec<f64> = ok.iter().map(|r| r.err_int.abs() * 100.0).collect();
    let ecds: Vec<f64> = ok.iter().map(|r| r.err_ecd.abs() * 100.0).collect();
    let (im, ix, ip) = stat(&ints, li * 100.0);
    let (em, ex, ep) = stat(&ecds, le * 100.0);
    let bias =
        |f: &dyn Fn(&GrainRow) -> f64| mean(&ok.iter().map(|r| f(r) * 100.0).collect::<Vec<_>>());
    let bond: Vec<&&GrainRow> = ok
        .iter()
        .filter(|r| {
            r.d_max_px.is_some_and(|d| d >= 64.0) && r.bif_auto.is_some() && r.bif_truth.is_some()
        })
        .collect();
    let bifs: Vec<f64> = bond
        .iter()
        .map(|r| (r.bif_auto.unwrap_or(f64::NAN) - r.bif_truth.unwrap_or(f64::NAN)).abs() * 100.0)
        .collect();
    let bif_des: Vec<f64> = bond
        .iter()
        .map(|r| (r.bif_auto.unwrap_or(f64::NAN) - r.bif_designed).abs() * 100.0)
        .collect();
    let truth_des: Vec<f64> = bond
        .iter()
        .map(|r| (r.bif_truth.unwrap_or(f64::NAN) - r.bif_designed) * 100.0)
        .collect();
    let gpds: Vec<f64> = bond
        .iter()
        .filter_map(|r| Some((r.gpd_auto? - r.gpd_truth?).abs()))
        .collect();
    let (bm, bx, bp) = stat(&bifs, 2.0);
    let (gm, gx, gp) = stat(&gpds, 0.05);
    let bar_r: u32 = ok.iter().map(|r| r.barrier_regions).sum();
    let bar_p: u64 = ok.iter().map(|r| r.barrier_px).sum();
    let ecd_px = mean(&ok.iter().map(|r| r.truth_ecd_px).collect::<Vec<_>>());
    // 2차에서 더한 열.
    let col = |f: &dyn Fn(&GrainRow) -> f64| -> f64 {
        mean(
            &ok.iter()
                .map(|r| f(r))
                .filter(|v| v.is_finite())
                .collect::<Vec<_>>(),
        )
    };
    let pb: Vec<&&GrainRow> = ok
        .iter()
        .filter(|r| {
            r.d_max_px.is_some_and(|d| d >= 64.0) && r.bif_auto.is_some() && r.bif_phys.is_some()
        })
        .collect();
    let pd = |f: &dyn Fn(&GrainRow) -> Option<f64>| -> Vec<f64> {
        pb.iter().filter_map(|r| f(r)).collect()
    };
    let p_bif = pd(&|r| Some((r.bif_auto? - r.bif_phys?).abs() * 100.0));
    let p_bias = pd(&|r| Some((r.bif_auto? - r.bif_phys?) * 100.0));
    let p_des = pd(&|r| Some((r.bif_phys? - r.bif_designed) * 100.0));
    let g_des = pd(&|r| Some((r.bif_grain_level? - r.bif_designed) * 100.0));
    let p_gpd = pd(&|r| Some((r.gpd_auto? - r.gpd_phys?).abs()));
    let (pm, pmax, pp) = stat(&p_bif, 2.0);
    let (qm, qmax, qp) = stat(&p_gpd, 0.05);
    let hint = |k: HintKind| ok.iter().filter(|r| r.hints.contains(&k)).count();
    let extra = format!(
        " || {:.2} {:.2}/{:.2} | {:.1} {:.1} ({:+.1} {:+.1}) | {} {pm:.1} {pmax:.1} {pp}/{}, {:+.1}, {:+.1}, {:+.1}, {qm:.3} {qmax:.3} {qp}/{} | {}/{}/{} | {:.1} {:.0} {:.2} {:.2}",
        col(&|r| r.count_ratio),
        col(&|r| r.precision),
        col(&|r| r.recall),
        col(&|r| r.vis_fixed_err.abs() * 100.0),
        col(&|r| r.vis_noise_err.abs() * 100.0),
        col(&|r| r.vis_fixed_err * 100.0),
        col(&|r| r.vis_noise_err * 100.0),
        pb.len(),
        p_bif.len(),
        mean(&p_bias),
        mean(&p_des),
        mean(&g_des),
        p_gpd.len(),
        hint(HintKind::RaiseSensitivity),
        hint(HintKind::TryDestripe),
        hint(HintKind::LowSignalToNoise),
        col(&|r| r.diag.noise_dn.unwrap_or(f64::NAN)),
        col(&|r| r.diag.contrast_dn.unwrap_or(f64::NAN)),
        col(&|r| r.diag.contrast_factor),
        col(&|r| r.diag.threshold_unit),
    );
    println!(
        "{name} | {} {fails} | {im:.1} {ix:.1} {:+.1} {ip}/{} | {:+.1} {:+.1} | {em:.1} {ex:.1} {:+.1} {ep}/{} | {} {bm:.1} {bx:.1} {bp}/{}, {:.1}, {:+.1}, {gm:.3} {gx:.3} {gp}/{} | {bar_r}/{bar_p} | {ecd_px:.0}{extra}",
        rows.len(),
        bias(&|r| r.err_int),
        ok.len(),
        bias(&|r| r.err_h),
        bias(&|r| r.err_v),
        bias(&|r| r.err_ecd),
        ok.len(),
        bond.len(),
        bifs.len(),
        mean(&bif_des),
        mean(&truth_des),
        gpds.len(),
    );
}

fn print_grain_rows(conds: &[Cond], results: &[Result<GrainRow, String>]) {
    for (c, r) in conds.iter().zip(results) {
        match r {
            Ok(g) => println!(
                "    {} 절편 {:+.1}% (가로 {:+.1} 세로 {:+.1}, 부위 최악 {:.1}) ECD {:+.1}% BIF 자동 {:?} 답 {:?} 설계 {:.3} GPD 자동 {:?} 답 {:?} Dmax {:?} barrier {}/{} 잡음어림 {:?} 윤곽자동 {} 접합선자동 {} | 물리 BIF {:?} GPD {:?} grain단위 {:?} 정밀 {:.2} 재현 {:.2} 수비 {:.2} 안내 {:?}",
                c.name(),
                g.err_int * 100.0,
                g.err_h * 100.0,
                g.err_v * 100.0,
                g.err_int_worst_part * 100.0,
                g.err_ecd * 100.0,
                g.bif_auto,
                g.bif_truth,
                g.bif_designed,
                g.gpd_auto,
                g.gpd_truth,
                g.d_max_px.map(|d| d.round()),
                g.barrier_regions,
                g.barrier_px,
                g.noise_est,
                g.outline_auto,
                g.bond_auto,
                g.bif_phys,
                g.gpd_phys,
                g.bif_grain_level,
                g.precision,
                g.recall,
                g.count_ratio,
                g.hints.iter().map(|h| h.key()).collect::<Vec<_>>(),
            ),
            Err(e) => println!("    {} 실패: {e}", c.name()),
        }
    }
}

fn grain_tables(
    title: &str,
    args: &Args,
    settings: &Settings,
    variants: &[String],
    cases: &[Case],
    auto_pad: bool,
) -> Result<(), String> {
    let (w, h) = args.size;
    let conds = make_conds(
        Look::Equiaxed,
        variants,
        &args.presets,
        &[Layout::Single, Layout::Bonded],
        cases,
        &args.seeds,
        w,
        h,
    )?;
    let results = par_map(&conds, args.jobs, |c| {
        eval_grain(&c.spec, settings, auto_pad, 1)
    });
    println!(
        "== {title}: 조건 {}개, {w}x{h}, 씨앗 {}개 ==",
        conds.len(),
        args.seeds.len()
    );
    print_grain_header();
    for v in variants {
        for &preset in &args.presets {
            for &case in cases {
                for layout in [Layout::Single, Layout::Bonded] {
                    let sel: Vec<&Result<GrainRow, String>> = conds
                        .iter()
                        .zip(&results)
                        .filter(|(c, _)| {
                            &c.variant == v
                                && c.preset == preset
                                && c.case == case
                                && c.layout == layout
                        })
                        .map(|(_, r)| r)
                        .collect();
                    if !sel.is_empty() {
                        print_grain_group(
                            &format!(
                                "{v} {} {} {}",
                                preset.name(),
                                layout_name(layout),
                                case_name(case)
                            ),
                            preset,
                            &sel,
                        );
                    }
                }
            }
            let sel: Vec<&Result<GrainRow, String>> = conds
                .iter()
                .zip(&results)
                .filter(|(c, _)| &c.variant == v && c.preset == preset)
                .map(|(_, r)| r)
                .collect();
            if !sel.is_empty() {
                print_grain_group(&format!("{v} {} 전체", preset.name()), preset, &sel);
            }
        }
    }
    // 실패 사유 모음.
    let mut reasons: Vec<(String, usize)> = Vec::new();
    for r in &results {
        if let Err(e) = r {
            match reasons.iter_mut().find(|(k, _)| k == e) {
                Some((_, n)) => *n += 1,
                None => reasons.push((e.clone(), 1)),
            }
        }
    }
    for (e, n) in &reasons {
        println!("  실패 {n}건: {e}");
    }
    if auto_pad {
        // 자동 윤곽(상태 '자동')만 따로: barrier를 grain으로 잡은 것.
        for &preset in &args.presets {
            let sel: Vec<&GrainRow> = conds
                .iter()
                .zip(&results)
                .filter(|(c, _)| c.preset == preset)
                .filter_map(|(_, r)| r.as_ref().ok())
                .filter(|g| g.outline_auto)
                .collect();
            let regions: u32 = sel.iter().map(|g| g.barrier_regions).sum();
            let with_px = sel.iter().filter(|g| g.barrier_px > 0).count();
            let px_max = sel.iter().map(|g| g.barrier_px).max().unwrap_or(0);
            println!(
                "  {} 윤곽 상태 '자동' {}장: barrier 위 영역 {regions}개, barrier 화소가 든 이미지 {with_px}장(최대 {px_max}화소)",
                preset.name(),
                sel.len()
            );
        }
    }
    if args.rows {
        print_grain_rows(&conds, &results);
    }
    Ok(())
}

// ---------------------------------------------------------------------------
// CASE 2 보정: 같은 구조를 CASE 1과 CASE 2로 찍어 nm 값을 견준다
// ---------------------------------------------------------------------------

fn part_case2(args: &Args, settings: &Settings) -> Result<(), String> {
    let (w, h) = args.size;
    #[derive(Clone)]
    struct Pair {
        layout: Layout,
        seed: u64,
    }
    let mut pairs = Vec::new();
    for layout in [Layout::Single, Layout::Bonded] {
        for &seed in &args.seeds {
            pairs.push(Pair { layout, seed });
        }
    }
    let results = par_map(&pairs, args.jobs, |p| {
        let mk = |case| {
            let mut s = SynthSpec::preset(Preset::Clean, p.layout, case, p.seed, w, h);
            s.databar_px = 0;
            s
        };
        let c1 = eval_grain(&mk(Case::Case1), settings, false, 1)?;
        let c2 = eval_grain(&mk(Case::Case2), settings, false, 1)?;
        Ok::<_, String>((c1, c2))
    });
    println!(
        "== CASE 2 보정(깨끗한 이미지, {w}x{h}, 씨앗 {}개): 같은 씨앗의 CASE 1 답(nm) 대비 ==",
        args.seeds.len()
    );
    println!(
        "보정이 빠지면 세로 값이 -21.2 %, 두 번 들어가면 +26.9 % 어긋난다(1/sin 52도 = 1.269)."
    );
    let (mut tv, mut th, mut te, mut av, mut am) = (vec![], vec![], vec![], vec![], vec![]);
    let mut fails = 0;
    for (p, r) in pairs.iter().zip(&results) {
        let Ok((c1, c2)) = r else {
            fails += 1;
            continue;
        };
        if c1.truth_mean_nm.len() != c2.truth_mean_nm.len() {
            fails += 1;
            continue;
        }
        let n = c1.truth_mean_nm.len() as f64;
        let (mut dv, mut dh, mut de, mut dav, mut dam) = (0.0, 0.0, 0.0, 0.0, 0.0);
        for i in 0..c1.truth_mean_nm.len() {
            let (h1, v1, e1) = c1.truth_mean_nm[i];
            let (h2, v2, e2) = c2.truth_mean_nm[i];
            let (ah2, av2, _) = c2.auto_mean_nm[i];
            dh += h2 / h1 - 1.0;
            dv += v2 / v1 - 1.0;
            de += e2 / e1 - 1.0;
            dav += av2 / v1 - 1.0;
            dam += (ah2 + av2) / (h1 + v1) - 1.0;
        }
        tv.push(dv / n * 100.0);
        th.push(dh / n * 100.0);
        te.push(de / n * 100.0);
        av.push(dav / n * 100.0);
        am.push(dam / n * 100.0);
        if args.rows {
            println!(
                "    {} s{}: CASE 2 답/CASE 1 답 가로 {:+.2}% 세로 {:+.2}% ECD {:+.2}% | CASE 2 자동/CASE 1 답 세로 {:+.2}% 합친 절편 {:+.2}% | CASE 2 자동/CASE 2 답 절편 {:+.2}%",
                layout_name(p.layout),
                p.seed,
                dh / n * 100.0,
                dv / n * 100.0,
                de / n * 100.0,
                dav / n * 100.0,
                dam / n * 100.0,
                c2.err_int * 100.0
            );
        }
    }
    let abs = |v: &[f64]| v.iter().map(|x| x.abs()).collect::<Vec<_>>();
    let line = |name: &str, v: &[f64]| {
        let (m, x, p) = stat(&abs(v), 2.0);
        println!(
            "{name}: 치우침 {:+.2}%, |차| 평균 {m:.2}% 최대 {x:.2}%, 2% 이하 {p}/{}",
            mean(v),
            v.len()
        );
    };
    line("CASE 2 답의 가로 평균 절편 / CASE 1 답", &th);
    line("CASE 2 답의 세로 평균 절편 / CASE 1 답", &tv);
    line("CASE 2 답의 평균 ECD / CASE 1 답", &te);
    line("CASE 2 자동의 세로 평균 절편 / CASE 1 답", &av);
    line("CASE 2 자동의 합친 평균 절편 / CASE 1 답", &am);
    let c2err: Vec<f64> = results
        .iter()
        .filter_map(|r| r.as_ref().ok())
        .map(|(_, c2)| c2.err_int * 100.0)
        .collect();
    line(
        "CASE 2 자동의 합친 평균 절편 / CASE 2 답(같은 영상)",
        &c2err,
    );
    println!("실패 {fails}건");
    Ok(())
}

// ---------------------------------------------------------------------------
// 결정성
// ---------------------------------------------------------------------------

fn part_det(args: &Args, settings: &Settings) -> Result<(), String> {
    let (w, h) = args.size;
    println!("== 결정성({w}x{h}): 같은 입력·설정으로 스레드 1, 3, 8개와 같은 스레드로 한 번 더 ==");
    let seed = args.seeds.first().copied().unwrap_or(1000);
    let mut all_same = true;
    for (preset, layout, case) in [
        (Preset::Clean, Layout::Bonded, Case::Case1),
        (Preset::Normal, Layout::Single, Case::Case2),
        (Preset::Degraded, Layout::Bonded, Case::Case2),
    ] {
        let mut spec = SynthSpec::preset(preset, layout, case, seed, w, h);
        spec.databar_px = 0;
        let a = generate(&spec).map_err(|e| e.to_string())?;
        let b = generate(&spec).map_err(|e| e.to_string())?;
        let same_image = a.gray8.data == b.gray8.data && a.truth.labels.data == b.truth.labels.data;
        let regions = truth_regions(&a);
        let bond = a.truth.bond_line.map(|l| BondLine {
            y0: l.y0,
            slope: l.slope,
        });
        let input = AnalysisInput {
            image: &a.gray8,
            regions: &regions,
            bond_line: bond,
            px_w_nm: a.truth.px_w_nm,
            px_h_nm: a.truth.px_h_nm,
            settings,
            group_max_px_nm: None,
        };
        let mut runs = Vec::new();
        for threads in [1usize, 3, 8, 8] {
            runs.push(
                analyze_fresh(&input, &mut RunOptions::with_threads(threads))
                    .map_err(|e| e.to_string())?,
            );
        }
        let first = &runs[0];
        let same_labels = runs.iter().all(|r| r.labels_rle == first.labels_rle);
        let same_meas = runs.iter().all(|r| r.measurements == first.measurements);
        let same_all = runs.iter().all(|r| r.same_result(first));
        let dets: Vec<_> = (0..3)
            .map(|_| pg_pad::detect_pad(&a.gray8, &PadParams::default(), None))
            .collect();
        let same_pad = dets.iter().all(|d| {
            d.outline == dets[0].outline
                && d.bond.line == dets[0].bond.line
                && d.kind == dets[0].kind
                && d.outline_status == dets[0].outline_status
                && d.bond.status == dets[0].bond.status
        });
        all_same &= same_image && same_labels && same_meas && same_all && same_pad;
        println!(
            "{} {} {} s{seed}: 합성 영상 같음 {same_image}, grain 지도 같음 {same_labels}, 측정값 같음 {same_meas}, same_result {same_all}, pad 찾기 3번 같음 {same_pad}, 영역 수 {}",
            preset.name(),
            layout_name(layout),
            case_name(case),
            first.n_regions
        );
    }
    println!("결정성 전체: {}", if all_same { "같음" } else { "다름" });
    Ok(())
}

// ---------------------------------------------------------------------------
// 안내 기준(잡음 -> h, Canny 경계 비율)
// ---------------------------------------------------------------------------

/// 안내 기준 한 줄: (잡음 어림, 넣은 잡음 시그마, Canny 경계 비율, 답 경계 화소 비율).
type HintRow = (f64, f64, f64, f64);

fn part_hint(args: &Args, settings: &Settings) -> Result<(), String> {
    let (w, h) = args.size;
    let seeds: Vec<u64> = args.seeds.iter().copied().take(8).collect();
    let conds = make_conds(
        Look::Equiaxed,
        &[
            "기본".to_string(),
            "grain200".to_string(),
            "grain480".to_string(),
        ],
        &args.presets,
        &[Layout::Single],
        &[Case::Case1],
        &seeds,
        w,
        h,
    )?;
    let th = settings.canny_thresholds().map_err(|e| e.to_string())?;
    let rows = par_map(&conds, args.jobs, |c| -> Result<HintRow, String> {
        let img = generate(&c.spec).map_err(|e| e.to_string())?;
        let region = &img.truth.cu_mask;
        let noise = estimate_noise_dn(&img.gray8, region).unwrap_or(f64::NAN);
        // 분석 흐름과 같은 순서(줄무늬 줄이기는 뺀다): 잡음 제거 -> CLAHE -> Canny.
        let den = pg_filter::nl_means(
            &img.gray8,
            settings.denoise_h as f32,
            settings.nlm_template_window,
            settings.nlm_search_window,
            1,
        )
        .map_err(|e| e.to_string())?;
        let cl = pg_pipeline::contrast::prepare_image(&den, region, settings, None)
            .map_err(|e| e.to_string())?;
        let edges =
            settings.edge_method.detect(&cl, th.0, th.1, settings.canny_l2).map_err(|e| e.to_string())?;
        let (mut n, mut hit) = (0u64, 0u64);
        for (&r, &e) in region.data.iter().zip(&edges.data) {
            if r != 0 {
                n += 1;
                hit += u64::from(e != 0);
            }
        }
        let frac = hit as f64 / n.max(1) as f64;
        // 답 번호 지도의 경계 화소 비율(오른쪽·아래 이웃과 번호가 다른 화소).
        let lab = &img.truth.labels;
        let (mut tn, mut tb) = (0u64, 0u64);
        for y in 0..lab.h {
            for x in 0..lab.w {
                let l = lab.data[y * lab.w + x];
                if l == 0 {
                    continue;
                }
                tn += 1;
                let r = if x + 1 < lab.w {
                    lab.data[y * lab.w + x + 1]
                } else {
                    0
                };
                let d = if y + 1 < lab.h {
                    lab.data[(y + 1) * lab.w + x]
                } else {
                    0
                };
                if (r != 0 && r != l) || (d != 0 && d != l) {
                    tb += 1;
                }
            }
        }
        Ok((
            noise,
            c.spec.degrade.noise_sigma_dn,
            frac,
            tb as f64 / tn.max(1) as f64,
        ))
    });
    println!(
        "== 안내 기준({w}x{h}, 단독 C1, 씨앗 {}개): 잡음 어림과 Canny 경계 화소 비율(고정 h {}, 줄무늬 줄이기 없음) ==",
        seeds.len(),
        settings.denoise_h
    );
    println!(
        "변형 사전설정 | 잡음 어림 DN 평균(최소~최대) / 넣은 잡음 시그마 | Canny 경계 비율 % 평균(최소~최대) | 답 경계 화소 비율 %"
    );
    for v in ["기본", "grain200", "grain480"] {
        for &preset in &args.presets {
            let sel: Vec<&HintRow> = conds
                .iter()
                .zip(&rows)
                .filter(|(c, _)| c.variant == v && c.preset == preset)
                .filter_map(|(_, r)| r.as_ref().ok())
                .collect();
            if sel.is_empty() {
                continue;
            }
            let col = |f: &dyn Fn(&HintRow) -> f64| -> (f64, f64, f64) {
                let v: Vec<f64> = sel.iter().map(|r| f(r)).collect();
                (
                    mean(&v),
                    v.iter().copied().fold(f64::INFINITY, f64::min),
                    v.iter().copied().fold(f64::NEG_INFINITY, f64::max),
                )
            };
            let n = col(&|r| r.0);
            let s = col(&|r| r.1);
            let c = col(&|r| r.2 * 100.0);
            let t = col(&|r| r.3 * 100.0);
            println!(
                "{v} {} | {:.1} ({:.1}~{:.1}) / {:.1} | {:.2} ({:.2}~{:.2}) | {:.2}",
                preset.name(),
                n.0,
                n.1,
                n.2,
                s.0,
                c.0,
                c.1,
                c.2,
                t.0
            );
        }
    }
    Ok(())
}

/// 안내가 맞게 나오는지: 설정을 일부러 틀리게 해서 돌리고, 절편 치우침과 안내가 나온 장수를 나란히 적는다.
///
/// 조건: 씨앗 앞 4개 x 단독·접합 x CASE 1·2(사전 설정마다 16장), 답의 윤곽·접합선.
/// 마지막에 기둥 모양(columnar)·나노쌍정 grain에서 줄무늬 제거를 끄면 세로 줄 안내가 잘못 나오는지도 본다.
fn part_hint_diag(args: &Args) -> Result<(), String> {
    let (w, h) = args.size;
    let seeds: Vec<u64> = args.seeds.iter().copied().take(4).collect();
    let sweeps: [(&str, &[(&str, &str)]); 9] = [
        ("기본", &[]),
        ("민감도30", &[("edge_sensitivity", "30")]),
        ("민감도50", &[("edge_sensitivity", "50")]),
        ("민감도85", &[("edge_sensitivity", "85")]),
        ("줄무늬제거0", &[("destripe_strength", "0")]),
        ("줄무늬제거0.5", &[("destripe_strength", "0.5")]),
        ("잡음제거5", &[("denoise_h", "5")]),
        ("잡음제거14", &[("denoise_h", "14")]),
        (
            "잡음제거5+민감도85",
            &[("denoise_h", "5"), ("edge_sensitivity", "85")],
        ),
    ];
    println!(
        "== 안내 진단({w}x{h}, 씨앗 {}개 x 단독·접합 x CASE 1·2): 설정을 바꿨을 때 절편 치우침과 안내 ==",
        seeds.len()
    );
    println!(
        "모습 설정 사전설정 | 장수 | 절편 치우침% |오차|% | 정밀/재현 | 안내가 나온 장수: 민감도 올리기 / 줄무늬 제거 / SNR 낮음 | 섞인 넓이 비율, 남는 비율, 세로 줄 비율, 받침 비율 평균 | 세로 줄 비율 최소~최대"
    );
    let run = |look: Look,
               name: &str,
               sets: &[(&str, &str)],
               presets: &[Preset]|
     -> Result<(), String> {
        let mut all = args.sets.clone();
        all.extend(sets.iter().map(|(k, v)| (k.to_string(), v.to_string())));
        let settings = build_settings(&all)?;
        let conds = make_conds(
            look,
            &["기본".to_string()],
            presets,
            &[Layout::Single, Layout::Bonded],
            &[Case::Case1, Case::Case2],
            &seeds,
            w,
            h,
        )?;
        let rows = par_map(&conds, args.jobs, |c| {
            eval_grain(&c.spec, &settings, false, 1)
        });
        for &preset in presets {
            let ok: Vec<&GrainRow> = conds
                .iter()
                .zip(&rows)
                .filter(|(c, _)| c.preset == preset)
                .filter_map(|(_, r)| r.as_ref().ok())
                .collect();
            let col = |f: &dyn Fn(&GrainRow) -> Option<f64>| -> Vec<f64> {
                ok.iter()
                    .filter_map(|r| f(r))
                    .filter(|v| v.is_finite())
                    .collect()
            };
            let hint = |k: HintKind| ok.iter().filter(|r| r.hints.contains(&k)).count();
            let vs = col(&|r| r.diag.edges.vertical_share());
            println!(
                "{look:?} {name} {} | {} | {:+.1} {:.1} | {:.2}/{:.2} | {} / {} / {} | {:.2}, {:.2}, {:.2}, {:.2} | {:.2}~{:.2}",
                preset.name(),
                ok.len(),
                mean(&col(&|r| Some(r.err_int * 100.0))),
                mean(&col(&|r| Some(r.err_int.abs() * 100.0))),
                mean(&col(&|r| Some(r.precision))),
                mean(&col(&|r| Some(r.recall))),
                hint(HintKind::RaiseSensitivity),
                hint(HintKind::TryDestripe),
                hint(HintKind::LowSignalToNoise),
                mean(&col(&|r| r.diag.edges.mixed_share())),
                mean(&col(&|r| r.diag.edges.unused_ratio())),
                mean(&vs),
                mean(&col(&|r| r.diag.edges.support_ratio())),
                vs.iter().copied().fold(f64::INFINITY, f64::min),
                vs.iter().copied().fold(f64::NEG_INFINITY, f64::max),
            );
        }
        Ok(())
    };
    for (name, sets) in sweeps {
        run(Look::Equiaxed, name, sets, &args.presets)?;
    }
    // 세로로 긴 grain에서 세로 줄 안내가 잘못 나오는지(커튼이 없는 깨끗한 이미지 포함).
    for look in Look::all() {
        if look != Look::Equiaxed {
            run(
                look,
                "줄무늬제거0",
                &[("destripe_strength", "0")],
                &args.presets,
            )?;
        }
    }
    Ok(())
}

fn run() -> Result<(), String> {
    let args = parse_args()?;
    let settings = build_settings(&args.sets)?;
    let has = |p: &str| args.parts.iter().any(|x| x == p);
    println!(
        "판정표: 씨앗 {:?}..{:?}, 크기 {}x{}, 기본 설정에서 고친 값 {:?}",
        args.seeds.first(),
        args.seeds.last(),
        args.size.0,
        args.size.1,
        args.sets
    );
    if has("pad") {
        part_pad(&args)?;
        println!();
    }
    if has("grain") {
        let variants = variant_list(
            &args,
            &[
                "기본",
                "pad작음",
                "grain200",
                "grain480",
                "밝기좁음",
                "밝기넓음",
                "절연막50",
            ],
        );
        grain_tables(
            "경계 인식·측정(답의 윤곽·접합선)",
            &args,
            &settings,
            &variants,
            &[Case::Case1, Case::Case2],
            false,
        )?;
        println!();
    }
    if has("e2e") {
        let variants = variant_list(&args, &["기본", "barrier밝음", "barrier어두움"]);
        grain_tables(
            "끝에서 끝까지(pg_pad 자동 윤곽·접합선 + 자동 경계)",
            &args,
            &settings,
            &variants,
            &[Case::Case1, Case::Case2],
            true,
        )?;
        println!();
    }
    if has("case2") {
        part_case2(&args, &settings)?;
        println!();
    }
    if has("det") {
        part_det(&args, &settings)?;
        println!();
    }
    if has("hint") {
        part_hint(&args, &settings)?;
        println!();
    }
    if has("diag") {
        part_hint_diag(&args)?;
    }
    Ok(())
}

fn main() {
    if let Err(e) = run() {
        eprintln!("오류: {e}");
        std::process::exit(2);
    }
}
