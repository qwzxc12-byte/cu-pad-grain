//! grain 크기 직선성 시험: grain을 화소로 작게~크게 찍은 합성 이미지에서 '답 평균 절편 대 잰 평균 절편'이
//! 직선(기울기 1, 절편 0)인지 본다.
//!
//! 이 프로그램의 목적은 공정 조건끼리의 비교이므로, 절대값보다 "크기가 두 배면 잰 값도 두 배"가 더 중요하다.
//! 작은 grain은 크게, 큰 grain은 작게 재면(크기 변화 압축) 조건 차이가 눌려 보인다.
//!
//! 실행: `cargo run -p pg_eval --release --example grain_linearity -- [옵션]`
//!
//! 옵션(모두 생략 가능):
//! - `--presets clean,normal,degraded` 사전 설정
//! - `--variants 기본,키움,jpeg,쌍정` 변형
//!   - `기본`: 등축 grain 그대로
//!   - `키움`: 2x2 평균으로 줄였다가 2배로 다시 키운 그림(출판 과정에서 키우고 흐려진 그림. 화소 잡음은 작고
//!     경계는 여러 화소에 번진다)
//!   - `jpeg`: 8x8 칸 DCT 계수를 굵게 양자화한 그림(JPEG과 비슷한 덩어리·물결 무늬)
//!   - `쌍정`: 쌍정이 많은 모습(`Look::Nanotwin`)
//! - `--steps 8,11,16,23,32,45,64` grain 크기 단계(평균 grain 지름, 화소)
//! - `--seeds 1-3` 난수 씨앗(1~999만 받는다. 1000 이상은 판정용이다)
//! - `--size 1536x1024` 영상 크기
//! - `--set key=value` 기본 설정에서 고칠 값(여러 번 줄 수 있다. 값 `auto`는 자동)
//! - `--rows` 이미지마다 한 줄씩도 찍는다
//! - `--jobs N` 동시에 돌릴 이미지 수(기본: 논리 코어 수)
//!
//! 만드는 이미지: 단독 pad를 시야의 대부분(폭 78 %, 높이 50 %)으로 키우고, 평균 grain 크기를 단계마다 바꾼다.
//! 쌍정 띠 폭은 grain 크기에 비례해 바꾼다(같은 조직을 다른 배율로 찍은 것). 잡음·흐림·커튼은 화소 기준 그대로다.
//!
//! 표의 값:
//! - 답: 답의 번호 지도를 같은 시험선으로 잰 평균 절편(화소). 잰: 자동 분석의 평균 절편(화소).
//! - 직선 맞춤: `잰 = 기울기 x 답 + 절편`(이미지 한 장이 한 점), 결정계수 R².
//! - 배율 지수: `ln 잰 = 지수 x ln 답 + 상수`의 지수. 1이면 크기 비가 그대로 나온다. 1보다 작으면 크기 변화가 눌린다
//!   (지수 0.5면 4배 차이가 2배로 보인다).
//! - 끝 비: (가장 큰 단계의 잰 평균 / 가장 작은 단계의 잰 평균) ÷ (답의 같은 비). 1이면 눌림이 없다.

use pg_eval::grain_eval::{GrainCase, GrainEval, RegionSource, evaluate, prepare_spec};
use pg_img::Gray8;
use pg_pipeline::{SettingKind, SettingValue, Settings};
use pg_synth::{Case, Layout, Look, Preset, SynthSpec};
use std::sync::Mutex;
use std::sync::atomic::{AtomicUsize, Ordering};

/// 변형.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Variant {
    Base,
    Enlarged,
    Jpeg,
    Twin,
}

impl Variant {
    fn name(self) -> &'static str {
        match self {
            Variant::Base => "기본",
            Variant::Enlarged => "키움",
            Variant::Jpeg => "jpeg",
            Variant::Twin => "쌍정",
        }
    }
    fn parse(s: &str) -> Result<Variant, String> {
        [
            Variant::Base,
            Variant::Enlarged,
            Variant::Jpeg,
            Variant::Twin,
        ]
        .into_iter()
        .find(|v| v.name() == s)
        .ok_or_else(|| format!("모르는 변형: {s}"))
    }
    fn look(self) -> Look {
        match self {
            Variant::Twin => Look::Nanotwin,
            _ => Look::Equiaxed,
        }
    }
}

struct Args {
    presets: Vec<Preset>,
    variants: Vec<Variant>,
    steps: Vec<f64>,
    seeds: Vec<u64>,
    size: (usize, usize),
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
                return Err(format!("씨앗 범위가 올바르지 않다: {part}"));
            }
            out.extend(a..=b);
        } else {
            out.push(part.parse().map_err(|_| bad())?);
        }
    }
    Ok(out)
}

fn parse_args() -> Result<Args, String> {
    let mut a = Args {
        presets: Preset::all().to_vec(),
        variants: vec![
            Variant::Base,
            Variant::Enlarged,
            Variant::Jpeg,
            Variant::Twin,
        ],
        steps: vec![8.0, 11.0, 16.0, 23.0, 32.0, 45.0, 64.0],
        seeds: (1..=3).collect(),
        size: (1536, 1024),
        sets: Vec::new(),
        rows: false,
        jobs: std::thread::available_parallelism().map_or(4, |n| n.get()),
    };
    let argv: Vec<String> = std::env::args().skip(1).collect();
    let mut i = 0;
    while i < argv.len() {
        let key = argv[i].as_str();
        if key == "--rows" {
            a.rows = true;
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
            "--variants" => {
                a.variants = val
                    .split(',')
                    .map(Variant::parse)
                    .collect::<Result<_, _>>()?;
            }
            "--steps" => {
                a.steps = val
                    .split(',')
                    .map(|s| {
                        s.parse::<f64>()
                            .ok()
                            .filter(|v| v.is_finite() && *v >= 4.0 && *v <= 400.0)
                            .ok_or_else(|| {
                                format!("grain 크기 단계(4~400 화소)를 읽지 못했다: {s}")
                            })
                    })
                    .collect::<Result<_, _>>()?;
            }
            "--seeds" => {
                a.seeds = parse_seeds(val)?;
                if a.seeds.iter().any(|&s| s >= 1000) {
                    return Err("씨앗 1000 이상은 판정용이라 이 도구에서 쓰지 않는다".to_string());
                }
            }
            "--size" => {
                let bad = || format!("크기는 폭x높이로 적는다: {val}");
                let (w, h) = val.split_once('x').ok_or_else(bad)?;
                a.size = (w.parse().map_err(|_| bad())?, h.parse().map_err(|_| bad())?);
            }
            "--set" => {
                let (k, v) = val
                    .split_once('=')
                    .ok_or_else(|| format!("--set은 key=value로 적는다: {val}"))?;
                a.sets.push((k.to_string(), v.to_string()));
            }
            "--jobs" => {
                a.jobs = val
                    .parse()
                    .map_err(|_| format!("--jobs 값을 읽지 못했다: {val}"))?;
            }
            _ => return Err(format!("모르는 옵션: {key}")),
        }
        i += 2;
    }
    a.jobs = a.jobs.max(1);
    if a.steps.is_empty() || a.seeds.is_empty() || a.presets.is_empty() || a.variants.is_empty() {
        return Err("단계·씨앗·사전 설정·변형은 하나 이상이어야 한다".to_string());
    }
    Ok(a)
}

/// 글자 값을 설정에 넣는다(`grain_table`과 같은 규칙).
fn apply_setting(settings: &mut Settings, key: &str, value: &str) -> Result<(), String> {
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

/// 단계 하나의 합성 설정: 큰 단독 pad, 평균 grain 지름 `grain_px` 화소.
fn spec_for(
    preset: Preset,
    look: Look,
    seed: u64,
    size: (usize, usize),
    grain_px: f64,
) -> SynthSpec {
    let mut s = SynthSpec::preset_with_look(
        preset,
        look,
        Layout::Single,
        Case::Case1,
        seed,
        size.0,
        size.1,
    );
    s.databar_px = 0;
    let px = s.px_nm;
    // pad를 시야의 대부분으로 키운다(큰 grain 단계에서도 grain 수가 모자라지 않게).
    let old_h = s.single.height_nm;
    let new_h = 0.50 * px * size.1 as f64;
    s.single.width_nm = 0.78 * px * size.0 as f64;
    s.single.height_nm = new_h;
    // pad 아랫면 높이에 맞춰 둔 층과 가로선을 새 높이로 옮긴다.
    for st in s.strata.iter_mut() {
        st.top_nm += new_h - old_h;
    }
    for line in s.dielectric.extra_lines.iter_mut() {
        line.y_nm = new_h;
    }
    // 같은 조직을 다른 배율로: 쌍정 띠 폭도 grain 크기와 같은 비율로 바꾼다.
    let k = grain_px * px / s.grain.mean_size_nm;
    s.grain.mean_size_nm = grain_px * px;
    s.grain.twin_width_nm = (s.grain.twin_width_nm.0 * k, s.grain.twin_width_nm.1 * k);
    s
}

/// 2x2 평균으로 줄였다가 bilinear로 2배 키운 그림(크기는 그대로).
fn enlarge2(img: &Gray8) -> Gray8 {
    let (w, h) = (img.w, img.h);
    let (sw, sh) = (w.div_ceil(2), h.div_ceil(2));
    let mut small = vec![0f32; sw * sh];
    for sy in 0..sh {
        for sx in 0..sw {
            let (mut sum, mut n) = (0u32, 0u32);
            for y in (2 * sy)..(2 * sy + 2).min(h) {
                for x in (2 * sx)..(2 * sx + 2).min(w) {
                    sum += u32::from(img.data[y * w + x]);
                    n += 1;
                }
            }
            small[sy * sw + sx] = sum as f32 / n.max(1) as f32;
        }
    }
    let at = |x: usize, y: usize| small[y.min(sh - 1) * sw + x.min(sw - 1)];
    let mut out = vec![0u8; w * h];
    for y in 0..h {
        // 큰 화소 중심 (y + 0.5) / 2 - 0.5 = 작은 그림 좌표.
        let fy = ((y as f32 + 0.5) / 2.0 - 0.5).max(0.0);
        let (y0, ty) = (fy.floor() as usize, fy.fract());
        for x in 0..w {
            let fx = ((x as f32 + 0.5) / 2.0 - 0.5).max(0.0);
            let (x0, tx) = (fx.floor() as usize, fx.fract());
            let top = at(x0, y0) * (1.0 - tx) + at(x0 + 1, y0) * tx;
            let bot = at(x0, y0 + 1) * (1.0 - tx) + at(x0 + 1, y0 + 1) * tx;
            out[y * w + x] = (top * (1.0 - ty) + bot * ty).round().clamp(0.0, 255.0) as u8;
        }
    }
    Gray8 { w, h, data: out }
}

/// JPEG 표준의 밝기 양자화 표(화질 50). 값이 클수록 그 주파수를 굵게 깎는다.
const JPEG_Q50: [f32; 64] = [
    16.0, 11.0, 10.0, 16.0, 24.0, 40.0, 51.0, 61.0, 12.0, 12.0, 14.0, 19.0, 26.0, 58.0, 60.0, 55.0,
    14.0, 13.0, 16.0, 24.0, 40.0, 57.0, 69.0, 56.0, 14.0, 17.0, 22.0, 29.0, 51.0, 87.0, 80.0, 62.0,
    18.0, 22.0, 37.0, 56.0, 68.0, 109.0, 103.0, 77.0, 24.0, 35.0, 55.0, 64.0, 81.0, 104.0, 113.0,
    92.0, 49.0, 64.0, 78.0, 87.0, 103.0, 121.0, 120.0, 101.0, 72.0, 92.0, 95.0, 98.0, 112.0, 100.0,
    103.0, 99.0,
];

/// 8x8 칸마다 DCT 계수를 화질 50 표로 양자화했다가 되돌린 그림. 가장자리의 모자란 칸은 끝 화소를 늘려 채운다.
fn jpeg_like(img: &Gray8) -> Gray8 {
    let (w, h) = (img.w, img.h);
    // cos 표: c[u][x] = a(u) cos((2x + 1) u pi / 16).
    let mut c = [[0f32; 8]; 8];
    for (u, row) in c.iter_mut().enumerate() {
        let a = if u == 0 { (1.0f64 / 8.0).sqrt() } else { 0.5 };
        for (x, v) in row.iter_mut().enumerate() {
            *v = (a * ((2 * x + 1) as f64 * u as f64 * std::f64::consts::PI / 16.0).cos()) as f32;
        }
    }
    let mut out = vec![0u8; w * h];
    for by in (0..h).step_by(8) {
        for bx in (0..w).step_by(8) {
            let mut blk = [[0f32; 8]; 8];
            for (y, row) in blk.iter_mut().enumerate() {
                for (x, v) in row.iter_mut().enumerate() {
                    let (sx, sy) = ((bx + x).min(w - 1), (by + y).min(h - 1));
                    *v = f32::from(img.data[sy * w + sx]) - 128.0;
                }
            }
            // 순방향 DCT: F = C B C^T.
            let mut tmp = [[0f32; 8]; 8];
            for u in 0..8 {
                for x in 0..8 {
                    tmp[u][x] = (0..8).map(|y| c[u][y] * blk[y][x]).sum();
                }
            }
            let mut f = [[0f32; 8]; 8];
            for u in 0..8 {
                for v in 0..8 {
                    let coef: f32 = (0..8).map(|x| tmp[u][x] * c[v][x]).sum();
                    let q = JPEG_Q50[u * 8 + v];
                    f[u][v] = (coef / q).round() * q;
                }
            }
            // 역방향: B = C^T F C.
            for u in 0..8 {
                for x in 0..8 {
                    tmp[u][x] = (0..8).map(|v| f[u][v] * c[v][x]).sum();
                }
            }
            for y in 0..8 {
                for x in 0..8 {
                    if bx + x < w && by + y < h {
                        let v: f32 = (0..8).map(|u| c[u][y] * tmp[u][x]).sum();
                        out[(by + y) * w + bx + x] = (v + 128.0).round().clamp(0.0, 255.0) as u8;
                    }
                }
            }
        }
    }
    Gray8 { w, h, data: out }
}

/// 일 하나: (변형, 사전 설정, 단계 번호, 씨앗).
#[derive(Debug, Clone, Copy)]
struct Job {
    variant: Variant,
    preset: Preset,
    step: usize,
    seed: u64,
}

/// 일 하나의 결과.
#[derive(Debug, Clone)]
struct Point {
    job: Job,
    truth_px: f64,
    auto_px: f64,
    ecd_err: f64,
    /// 잡음 어림의 자세한 값(고친 값, 모든 쌍의 사분위수, grain 속 쌍의 몫 어림).
    noise: Option<pg_pipeline::NoiseEstimate>,
    /// 답의 번호 지도에서 센 grain 속 쌍의 몫(세로로 4화소 떨어진 두 화소의 번호가 같은 비율).
    within_truth: f64,
    eval: GrainEval,
}

fn run_job(job: &Job, args: &Args, settings: &Settings) -> Result<Point, String> {
    let grain_px = args.steps[job.step];
    let spec = spec_for(
        job.preset,
        job.variant.look(),
        job.seed,
        args.size,
        grain_px,
    );
    let case = GrainCase {
        preset: job.preset,
        look: job.variant.look(),
        layout: Layout::Single,
        case: Case::Case1,
        seed: job.seed,
        width: args.size.0,
        height: args.size.1,
    };
    let mut p = prepare_spec(&case, &spec, RegionSource::Truth)?;
    match job.variant {
        Variant::Enlarged => p.synth.gray8 = enlarge2(&p.synth.gray8),
        Variant::Jpeg => p.synth.gray8 = jpeg_like(&p.synth.gray8),
        Variant::Base | Variant::Twin => {}
    }
    let e = evaluate(&mut p, settings, 1)?;
    let noise = pg_pipeline::estimate_noise(&p.synth.gray8, &p.regions.full);
    let within_truth = {
        let (lab, reg) = (&p.synth.truth.labels, &p.regions.full);
        let step = pg_pipeline::NOISE_LAG_PX * lab.w;
        let (mut same, mut all) = (0u64, 0u64);
        for i in 0..lab.data.len().saturating_sub(step) {
            if reg.data[i] != 0 && reg.data[i + step] != 0 {
                all += 1;
                same += u64::from(lab.data[i] == lab.data[i + step]);
            }
        }
        same as f64 / all.max(1) as f64
    };
    let px = p.synth.truth.px_w_nm;
    let part = e.parts.first().ok_or("부위가 없다")?;
    Ok(Point {
        job: *job,
        truth_px: part.truth_mean_nm / px,
        auto_px: part.auto_mean_nm / px,
        ecd_err: part.err_ecd(),
        noise,
        within_truth,
        eval: e,
    })
}

/// 최소제곱 직선 `y = a x + b`와 결정계수. 점이 둘보다 적거나 x가 모두 같으면 `None`.
fn fit(points: &[(f64, f64)]) -> Option<(f64, f64, f64)> {
    let n = points.len() as f64;
    if points.len() < 2 {
        return None;
    }
    let mx = points.iter().map(|p| p.0).sum::<f64>() / n;
    let my = points.iter().map(|p| p.1).sum::<f64>() / n;
    let sxx: f64 = points.iter().map(|p| (p.0 - mx).powi(2)).sum();
    let sxy: f64 = points.iter().map(|p| (p.0 - mx) * (p.1 - my)).sum();
    let syy: f64 = points.iter().map(|p| (p.1 - my).powi(2)).sum();
    if sxx <= 0.0 {
        return None;
    }
    let a = sxy / sxx;
    let b = my - a * mx;
    let r2 = if syy > 0.0 {
        sxy * sxy / (sxx * syy)
    } else {
        1.0
    };
    Some((a, b, r2))
}

fn mean(it: impl Iterator<Item = f64>) -> f64 {
    let (mut s, mut n) = (0.0, 0usize);
    for v in it {
        if v.is_finite() {
            s += v;
            n += 1;
        }
    }
    if n == 0 { f64::NAN } else { s / n as f64 }
}

fn main() {
    let args = match parse_args() {
        Ok(a) => a,
        Err(e) => {
            eprintln!("{e}");
            std::process::exit(2);
        }
    };
    let mut settings = Settings::default();
    for (k, v) in &args.sets {
        if let Err(e) = apply_setting(&mut settings, k, v) {
            eprintln!("{e}");
            std::process::exit(2);
        }
    }
    let mut jobs = Vec::new();
    for &variant in &args.variants {
        for &preset in &args.presets {
            for step in 0..args.steps.len() {
                for &seed in &args.seeds {
                    jobs.push(Job {
                        variant,
                        preset,
                        step,
                        seed,
                    });
                }
            }
        }
    }
    let next = AtomicUsize::new(0);
    let results: Mutex<Vec<(usize, Result<Point, String>)>> = Mutex::new(Vec::new());
    std::thread::scope(|sc| {
        for _ in 0..args.jobs.min(jobs.len()) {
            sc.spawn(|| {
                loop {
                    let i = next.fetch_add(1, Ordering::Relaxed);
                    let Some(job) = jobs.get(i) else { break };
                    let r = run_job(job, &args, &settings);
                    if let Ok(mut g) = results.lock() {
                        g.push((i, r));
                    }
                }
            });
        }
    });
    let mut results = results.into_inner().unwrap_or_default();
    results.sort_by_key(|r| r.0);
    let mut points = Vec::new();
    for (i, r) in results {
        match r {
            Ok(p) => points.push(p),
            Err(e) => eprintln!(
                "실패: {}/{}/{}px/s{}: {e}",
                jobs[i].variant.name(),
                jobs[i].preset.name(),
                args.steps[jobs[i].step],
                jobs[i].seed
            ),
        }
    }

    println!(
        "# grain 크기 직선성 ({}x{}, 씨앗 {:?}, 설정 변경 {:?})",
        args.size.0, args.size.1, args.seeds, args.sets
    );
    if args.rows {
        println!("\n## 이미지별");
        println!(
            "변형 | 사전설정 | 단계px | 씨앗 | 답px | 잰px | 오차% | ECD오차% | 잡음DN | h | 대비배수 | 단위 | 모든쌍잡음DN | 속몫어림 | 속몫답 | 닮음비 | 안내"
        );
        for p in &points {
            let d = &p.eval.diagnostics;
            println!(
                "{} | {} | {} | {} | {:.2} | {:.2} | {:+.1} | {:+.1} | {:.2} | {:.1} | {:.2} | {:.2} | {:.2} | {:.2} | {:.2} | {:.2} | {}",
                p.job.variant.name(),
                p.job.preset.name(),
                args.steps[p.job.step],
                p.job.seed,
                p.truth_px,
                p.auto_px,
                100.0 * (p.auto_px / p.truth_px - 1.0),
                100.0 * p.ecd_err,
                d.noise_dn.unwrap_or(f64::NAN),
                d.denoise_h,
                d.contrast_factor,
                d.threshold_unit,
                p.noise.map_or(f64::NAN, |n| n.plain_dn),
                p.noise.map_or(f64::NAN, |n| n.within_fraction),
                p.within_truth,
                p.noise.and_then(|n| n.near_ratio).unwrap_or(f64::NAN),
                p.eval
                    .hints
                    .iter()
                    .map(|h| h.key())
                    .collect::<Vec<_>>()
                    .join(",")
            );
        }
    }

    println!("\n## 단계별 평균(씨앗 평균)");
    println!(
        "변형 | 사전설정 | 단계px | 답px | 잰px | 오차% | ECD오차% | grain수비 | 잡음DN | h | 대비배수 | 단위 | 닮음비"
    );
    let mut fits = Vec::new();
    for &variant in &args.variants {
        for &preset in &args.presets {
            let group: Vec<&Point> = points
                .iter()
                .filter(|p| p.job.variant == variant && p.job.preset == preset)
                .collect();
            let mut step_means = Vec::new();
            for (si, step) in args.steps.iter().enumerate() {
                let g: Vec<&&Point> = group.iter().filter(|p| p.job.step == si).collect();
                if g.is_empty() {
                    continue;
                }
                let t = mean(g.iter().map(|p| p.truth_px));
                let a = mean(g.iter().map(|p| p.auto_px));
                step_means.push((t, a));
                println!(
                    "{} | {} | {} | {:.2} | {:.2} | {:+.1} | {:+.1} | {:.2} | {:.2} | {:.1} | {:.2} | {:.2} | {:.2}",
                    variant.name(),
                    preset.name(),
                    step,
                    t,
                    a,
                    100.0 * mean(g.iter().map(|p| p.auto_px / p.truth_px - 1.0)),
                    100.0 * mean(g.iter().map(|p| p.ecd_err)),
                    mean(g.iter().map(|p| p.eval.count_ratio())),
                    mean(
                        g.iter()
                            .map(|p| p.eval.diagnostics.noise_dn.unwrap_or(f64::NAN))
                    ),
                    mean(g.iter().map(|p| p.eval.diagnostics.denoise_h)),
                    mean(g.iter().map(|p| p.eval.diagnostics.contrast_factor)),
                    mean(g.iter().map(|p| p.eval.diagnostics.threshold_unit)),
                    mean(
                        g.iter()
                            .map(|p| { p.noise.and_then(|n| n.near_ratio).unwrap_or(f64::NAN) })
                    ),
                );
            }
            let xy: Vec<(f64, f64)> = group
                .iter()
                .filter(|p| p.truth_px.is_finite() && p.auto_px.is_finite())
                .map(|p| (p.truth_px, p.auto_px))
                .collect();
            let ln: Vec<(f64, f64)> = xy
                .iter()
                .filter(|p| p.0 > 0.0 && p.1 > 0.0)
                .map(|p| (p.0.ln(), p.1.ln()))
                .collect();
            let end_ratio = match (step_means.first(), step_means.last()) {
                (Some(a), Some(b)) if step_means.len() >= 2 => (b.1 / a.1) / (b.0 / a.0),
                _ => f64::NAN,
            };
            let worst = group
                .iter()
                .map(|p| (p.auto_px / p.truth_px - 1.0).abs())
                .fold(f64::NAN, f64::max);
            // 해상도 안내 기준(평균 절편 12화소) 이상인 점만으로 맞춘 직선: 안내가 나가지 않는 범위의 직선성.
            let xy_ok: Vec<(f64, f64)> = xy
                .iter()
                .copied()
                .filter(|p| p.0 >= pg_pipeline::diagnostics::HINT_MIN_INTERCEPT_PX)
                .collect();
            let worst_ok = xy_ok
                .iter()
                .map(|p| (p.1 / p.0 - 1.0).abs())
                .fold(f64::NAN, f64::max);
            fits.push((
                variant,
                preset,
                fit(&xy),
                fit(&ln),
                end_ratio,
                worst,
                fit(&xy_ok),
                worst_ok,
            ));
        }
    }

    println!("\n## 직선 맞춤(이미지 한 장이 한 점)");
    println!(
        "변형 | 사전설정 | 기울기 | 절편px | R² | 배율지수 | 끝비 | 최대오차% | 답 12px 이상만: 기울기 절편px 최대오차%"
    );
    for (variant, preset, lin, log, end_ratio, worst, lin_ok, worst_ok) in &fits {
        let (a, b, r2) = lin.unwrap_or((f64::NAN, f64::NAN, f64::NAN));
        let (a2, b2, _) = lin_ok.unwrap_or((f64::NAN, f64::NAN, f64::NAN));
        let k = log.map_or(f64::NAN, |f| f.0);
        println!(
            "{} | {} | {:.3} | {:+.2} | {:.4} | {:.3} | {:.3} | {:.1} | {:.3} {:+.2} {:.1}",
            variant.name(),
            preset.name(),
            a,
            b,
            r2,
            k,
            end_ratio,
            100.0 * worst,
            a2,
            b2,
            100.0 * worst_ok
        );
    }
}
