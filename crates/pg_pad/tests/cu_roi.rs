//! 합성 이미지로 `detect_cu_roi`의 정밀도·재현율·구조물 수·견고성을 확인한다.
//!
//! 기준은 **구조물 하나짜리 영상**(단독 pad, 접합 쌍)이다. 답(`Truth::cu_mask`)과 견주어
//! 정밀도(ROI 안의 Cu 비율)와 재현율(Cu 가운데 ROI에 든 비율)을 본다. 정밀도가 먼저다:
//! ROI 안에 Cu가 아닌 화소가 들어가면 안 되고, 자신 없는 결과는 "확인 필요"로 낮춰야 한다.

use pg_img::geom::Pt;
use pg_img::{Gray8, Mask};
use pg_pad::{CuRoiDetection, CuRoiParams, OutlineStatus, check_outline, detect_cu_roi};
use pg_synth::{Case, Layout, Look, Preset, SynthSpec, generate};

/// 표준 합성 영상 크기.
const W: usize = 1536;
const H: usize = 1024;

/// 시험 영상 하나: 이름과, 가로로 이어 붙일 합성 설정들(하나면 그대로 쓴다).
struct Job {
    name: String,
    tiles: Vec<SynthSpec>,
}

impl Job {
    fn one(name: String, spec: SynthSpec) -> Job {
        Job {
            name,
            tiles: vec![spec],
        }
    }
}

/// 영상과 답.
struct Scene {
    gray: Gray8,
    truth: Mask,
    /// 답의 Cu 윤곽(그림용).
    outlines: Vec<Vec<Pt>>,
}

/// 합성 영상을 만든다. 설정이 여럿이면 가로로 이어 붙인다(높이는 가장 낮은 것에 맞춘다).
fn scene(job: &Job) -> Scene {
    let imgs: Vec<_> = job
        .tiles
        .iter()
        .map(|s| generate(s).expect("합성 이미지를 만들 수 있어야 한다"))
        .collect();
    let h = imgs.iter().map(|i| i.gray8.h).min().unwrap_or(0);
    let w: usize = imgs.iter().map(|i| i.gray8.w).sum();
    let mut gray = Gray8::filled(w, h, 0);
    let mut truth = Mask::filled(w, h, 0);
    let mut outlines = Vec::new();
    let mut x0 = 0;
    for img in &imgs {
        let tw = img.gray8.w;
        for y in 0..h {
            let (d, s) = (y * w + x0, y * tw);
            gray.data[d..d + tw].copy_from_slice(&img.gray8.data[s..s + tw]);
            truth.data[d..d + tw].copy_from_slice(&img.truth.cu_mask.data[s..s + tw]);
        }
        outlines.push(
            img.truth
                .cu_outline
                .iter()
                .map(|p| Pt::new(p.0 + x0 as f64, p.1))
                .collect(),
        );
        x0 += tw;
    }
    Scene {
        gray,
        truth,
        outlines,
    }
}

/// 한 영상의 결과.
struct Outcome {
    name: String,
    det: CuRoiDetection,
    /// ROI 안의 Cu 비율.
    precision: f64,
    /// Cu 가운데 ROI에 든 비율.
    recall: f64,
    /// 찾는 데 걸린 시간(ms).
    ms: f64,
}

fn outcome(job: &Job, sc: &Scene) -> Outcome {
    let t0 = std::time::Instant::now();
    let det = detect_cu_roi(&sc.gray, &CuRoiParams::default());
    let ms = t0.elapsed().as_secs_f64() * 1000.0;
    let roi = det
        .outline
        .rasterize(sc.gray.w, sc.gray.h)
        .expect("윤곽을 칠할 수 있어야 한다");
    let (mut tp, mut fp, mut cu) = (0usize, 0usize, 0usize);
    for (&r, &t) in roi.data.iter().zip(&sc.truth.data) {
        cu += usize::from(t != 0);
        if r != 0 {
            if t != 0 {
                tp += 1;
            } else {
                fp += 1;
            }
        }
    }
    Outcome {
        name: job.name.clone(),
        det,
        precision: tp as f64 / (tp + fp).max(1) as f64,
        recall: tp as f64 / cu.max(1) as f64,
        ms,
    }
}

/// 여러 영상을 스레드로 나눠 돌린다. 결과는 입력 순서대로 돌려준다. `draw`가 있으면 그 폴더에 겹친 그림을 쓴다.
fn run_all(jobs: &[Job], draw: Option<&str>) -> Vec<Outcome> {
    let threads = std::thread::available_parallelism()
        .map_or(4, |n| n.get())
        .min(8);
    let mut all: Vec<(usize, Outcome)> = std::thread::scope(|sc| {
        let handles: Vec<_> = (0..threads)
            .map(|t| {
                sc.spawn(move || {
                    let mut out = Vec::new();
                    for (i, job) in jobs.iter().enumerate() {
                        if i % threads != t {
                            continue;
                        }
                        let scn = scene(job);
                        let o = outcome(job, &scn);
                        if let Some(dir) = draw {
                            write_overlay(dir, &scn, &o);
                        }
                        out.push((i, o));
                    }
                    out
                })
            })
            .collect();
        handles
            .into_iter()
            .flat_map(|h| h.join().expect("스레드가 panic하면 안 된다"))
            .collect()
    });
    all.sort_by_key(|(i, _)| *i);
    all.into_iter().map(|(_, o)| o).collect()
}

/// 기준 영상: 사전 설정 3 x 모습 3 x 배치 2 x CASE 2 = 36장. 모두 구조물 하나다.
fn grid() -> Vec<Job> {
    let mut out = Vec::new();
    for preset in Preset::all() {
        for look in Look::all() {
            for layout in [Layout::Bonded, Layout::Single] {
                for (case, seed) in [(Case::Case1, 3u64), (Case::Case2, 5u64)] {
                    let s = SynthSpec::preset_with_look(preset, look, layout, case, seed, W, H);
                    let name = format!("{} {} {layout:?} {case:?}", preset.name(), look.name());
                    out.push(Job::one(name, s));
                }
            }
        }
    }
    out
}

/// 구조물 하나짜리 변형: 영상을 거의 채운 구조물, 한쪽으로 치우친 구조물, 작은 구조물, 다른 영상 크기,
/// 데이터 바, Cu와 밝기가 겹치는 절연막.
fn variants() -> Vec<Job> {
    let mut out = Vec::new();
    for preset in Preset::all() {
        let p = preset.name();
        let mut s = SynthSpec::preset(preset, Layout::Bonded, Case::Case1, 9, W, H);
        s.px_nm = s.upper.width_nm.max(s.lower.width_nm) / (0.8 * W as f64);
        out.push(Job::one(format!("채움 접합 {p}"), s));
        let mut s = SynthSpec::preset(preset, Layout::Single, Case::Case1, 21, W, H);
        s.px_nm = s.single.width_nm / (0.8 * W as f64);
        out.push(Job::one(format!("채움 단독 {p}"), s));
        let mut s = SynthSpec::preset(preset, Layout::Single, Case::Case1, 22, W, H);
        s.px_nm = s.single.width_nm / (0.6 * W as f64);
        s.center_frac.0 = 0.36;
        out.push(Job::one(format!("치우침 단독 {p}"), s));
        let mut s = SynthSpec::preset(preset, Layout::Bonded, Case::Case1, 23, W, H);
        s.px_nm = s.upper.width_nm.max(s.lower.width_nm) / (0.6 * W as f64);
        s.center_frac.0 = 0.36;
        out.push(Job::one(format!("치우침 접합 {p}"), s));
        let mut s = SynthSpec::preset(preset, Layout::Bonded, Case::Case1, 10, W, H);
        s.px_nm *= 2.2;
        out.push(Job::one(format!("작은 접합 {p}"), s));
        for (w, h, layout, seed) in [
            (3072usize, 2048usize, Layout::Bonded, 13u64),
            (2048, 1536, Layout::Bonded, 15),
            (1024, 884, Layout::Bonded, 16),
            (640, 480, Layout::Single, 14),
        ] {
            let s = SynthSpec::preset(preset, layout, Case::Case1, seed, w, h);
            out.push(Job::one(format!("{w}x{h} {layout:?} {p}"), s));
        }
        let mut s = SynthSpec::preset(preset, Layout::Bonded, Case::Case1, 17, W, H);
        s.databar_px = 96;
        out.push(Job::one(format!("데이터 바 {p}"), s));
        for (layout, seed) in [(Layout::Single, 11u64), (Layout::Bonded, 12)] {
            let mut s = SynthSpec::preset(preset, layout, Case::Case1, seed, W, H);
            s.use_mid_gray_dielectric();
            out.push(Job::one(format!("중간 밝기 절연막 {layout:?} {p}"), s));
        }
    }
    out
}

/// Cu가 영상 끝까지 이어진 영상(구조물 전체가 보이지 않는다): 가로 띠, 영상 전체가 Cu.
fn cut_by_frame() -> Vec<Job> {
    let mut out = Vec::new();
    for preset in Preset::all() {
        let p = preset.name();
        let mut s = SynthSpec::preset(preset, Layout::Single, Case::Case1, 8, W, H);
        s.single.width_nm = 3.0 * s.px_nm * W as f64;
        s.single.sidewall_deg = 90.0;
        out.push(Job::one(format!("가로 띠 {p}"), s));
        let mut s = SynthSpec::preset(preset, Layout::Single, Case::Case1, 7, W, H);
        s.single.width_nm = 3.0 * s.px_nm * W as f64;
        s.single.height_nm = 3.0 * s.px_nm * H as f64;
        s.single.sidewall_deg = 90.0;
        s.center_frac = (0.5, 0.5);
        out.push(Job::one(format!("전체 Cu {p}"), s));
    }
    out
}

/// 구조물 여럿이 나란히 있는 영상: 합성 영상 두세 장을 가로로 이어 붙인다.
fn side_by_side() -> Vec<Job> {
    let mut out = Vec::new();
    for preset in Preset::all() {
        let p = preset.name();
        for layout in [Layout::Bonded, Layout::Single] {
            for (tiles, tw, th, fill) in [(2usize, 768usize, 768usize, 0.6), (3, 512, 640, 0.62)] {
                let specs = (0..tiles)
                    .map(|k| {
                        // 조각마다 씨앗을 달리해 서로 다른 구조물이 되게 한다.
                        let mut s =
                            SynthSpec::preset(preset, layout, Case::Case1, 18 + k as u64, tw, th);
                        let width = match layout {
                            Layout::Bonded => s.upper.width_nm.max(s.lower.width_nm),
                            Layout::Single => s.single.width_nm,
                        };
                        s.px_nm = width / (fill * tw as f64);
                        s.center_frac.0 = 0.5;
                        s
                    })
                    .collect();
                out.push(Job {
                    name: format!("나란히 {tiles}개 {layout:?} {p}"),
                    tiles: specs,
                });
            }
        }
    }
    out
}

fn summary(o: &Outcome) -> String {
    format!(
        "{}: {:?}, 구조물 {}, 정밀도 {:.4}, 재현율 {:.4}, 사유 {:?}",
        o.name, o.det.status, o.det.structure_count, o.precision, o.recall, o.det.reasons
    )
}

/// 어느 결과든 지켜야 하는 것: 윤곽이 유효하고, 상태를 낮췄으면 사유가 있다.
fn assert_sane(name: &str, g: &Gray8, det: &CuRoiDetection) {
    let (w, h) = (g.w.max(1), g.h.max(1));
    assert!(
        check_outline(&det.outline, w, h, 0.0).is_ok(),
        "{name}: 윤곽이 유효해야 한다: {:?}",
        det.outline
    );
    assert!(
        (0.0..=1.0).contains(&det.coverage),
        "{name}: coverage {}",
        det.coverage
    );
    match det.status {
        OutlineStatus::Auto => {
            assert!(
                det.reasons.is_empty(),
                "{name}: 자동이면 사유가 없어야 한다"
            );
            assert_eq!(det.structure_count, 1, "{name}: 자동이면 구조물은 하나다");
        }
        OutlineStatus::NeedsConfirm => {
            assert!(!det.reasons.is_empty(), "{name}: 사유가 있어야 한다");
            assert!(det.structure_count >= 1, "{name}");
        }
        OutlineStatus::NotFound => {
            assert!(!det.reasons.is_empty(), "{name}: 사유가 있어야 한다");
            assert_eq!(
                det.structure_count, 0,
                "{name}: 못 찾았으면 구조물 수는 0이다"
            );
            assert_eq!(
                det.coverage, 1.0,
                "{name}: 못 찾았으면 영상 전체를 돌려준다"
            );
        }
    }
}

#[test]
fn single_structure_grid_is_precise_and_counts_one() {
    let jobs = grid();
    let results = run_all(&jobs, None);
    let mut bad = Vec::new();
    for o in &results {
        let ok = o.det.status != OutlineStatus::NotFound
            && o.det.structure_count == 1
            && o.precision >= 0.98
            && o.recall >= 0.85
            // 깨끗한·보통 영상은 사람이 볼 필요 없이 통과해야 한다.
            && (o.name.starts_with("degraded") || o.det.status == OutlineStatus::Auto);
        if !ok {
            bad.push(summary(o));
        }
    }
    assert!(bad.is_empty(), "기준에 못 미친 영상:\n{}", bad.join("\n"));
}

#[test]
fn single_structure_variants_keep_non_copper_out() {
    let jobs = variants();
    let results = run_all(&jobs, None);
    let mut bad = Vec::new();
    for o in &results {
        // ROI 안에 Cu가 아닌 화소가 들어가면 안 된다. Cu를 많이 놓쳤으면 "확인 필요"여야 한다.
        let ok = o.det.status != OutlineStatus::NotFound
            && o.precision >= 0.98
            && (o.recall >= 0.8 || o.det.status == OutlineStatus::NeedsConfirm);
        if !ok {
            bad.push(summary(o));
        }
    }
    assert!(bad.is_empty(), "기준에 못 미친 영상:\n{}", bad.join("\n"));
}

#[test]
fn copper_cut_by_the_frame_is_never_auto() {
    let jobs = cut_by_frame();
    for o in run_all(&jobs, None) {
        assert!(o.precision >= 0.98, "{}", summary(&o));
        assert_ne!(o.det.status, OutlineStatus::Auto, "{}", summary(&o));
    }
}

#[test]
fn side_by_side_structures_are_counted_as_many() {
    let jobs = side_by_side();
    for o in run_all(&jobs, None) {
        assert!(o.det.structure_count >= 2, "{}", summary(&o));
        assert_eq!(o.det.status, OutlineStatus::NeedsConfirm, "{}", summary(&o));
        assert!(
            o.det.reasons.iter().any(|r| r.contains("여러 개")),
            "{}",
            summary(&o)
        );
    }
}

/// 커튼 줄무늬가 진 기판에 Cu가 박힌 영상(TSV 단면 같은 것): Cu 바깥을 모두 세로 줄무늬로 바꾼다.
/// 배경이 가로로 고르지 않아 처음 찾은 영역이 영상 전체로 퍼지므로, grain 무늬가 있는 Cu만 남기고
/// "확인 필요"로 내야 한다.
#[test]
fn striped_background_is_cut_away_from_copper() {
    for (preset, layout, seed) in [
        (Preset::Clean, Layout::Single, 31u64),
        (Preset::Normal, Layout::Bonded, 32),
    ] {
        let spec = SynthSpec::preset(preset, layout, Case::Case1, seed, W, H);
        let img = generate(&spec).expect("합성 이미지를 만들 수 있어야 한다");
        let mut gray = img.gray8.clone();
        let truth = img.truth.cu_mask.clone();
        // 열 묶음(폭 3~14화소)마다 밝기가 다르고 세로로는 영상 위에서 아래까지 그대로인 줄무늬에 잡음을 조금 얹는다.
        let mut st = seed;
        let mut x = 0;
        while x < W {
            let width = 3 + usize::from(lcg(&mut st) % 12);
            let tone = 50 + lcg(&mut st) % 90;
            for xx in x..(x + width).min(W) {
                for y in 0..H {
                    if truth.data[y * W + xx] == 0 {
                        gray.data[y * W + xx] = tone + lcg(&mut st) % 5;
                    }
                }
            }
            x += width;
        }
        let name = format!("줄무늬 기판 {} {layout:?}", preset.name());
        let sc = Scene {
            gray,
            truth,
            outlines: Vec::new(),
        };
        let o = outcome(&Job::one(name.clone(), spec), &sc);
        assert_sane(&name, &sc.gray, &o.det);
        assert_eq!(o.det.status, OutlineStatus::NeedsConfirm, "{}", summary(&o));
        assert!(
            o.det
                .reasons
                .iter()
                .any(|r| r.contains("가장자리까지 퍼져서")),
            "{}",
            summary(&o)
        );
        println!("{}", summary(&o));
        // 영상 전체로 퍼지지 않고 Cu 둘레로 줄어야 한다. 경계는 무늬를 재는 창 반지름만큼 Cu 밖으로 나갈 수
        // 있어서(줄무늬를 가로지르는 Cu 위·아래 변에서 특히) 고른 배경 때보다 기준이 느슨하다.
        assert!(o.precision >= 0.7 && o.recall >= 0.7, "{}", summary(&o));
    }
}

#[test]
fn result_is_deterministic() {
    for layout in [Layout::Bonded, Layout::Single] {
        let spec = SynthSpec::preset(Preset::Normal, layout, Case::Case2, 3, 768, 512);
        let img = generate(&spec).unwrap();
        let p = CuRoiParams::default();
        let a = detect_cu_roi(&img.gray8, &p);
        let b = std::thread::scope(|sc| sc.spawn(|| detect_cu_roi(&img.gray8, &p)).join().unwrap());
        assert_eq!(a, b);
        assert_eq!(a, detect_cu_roi(&img.gray8, &p));
    }
}

/// 시드가 정해진 작은 난수(시험 전용).
fn lcg(state: &mut u64) -> u8 {
    *state = state
        .wrapping_mul(6364136223846793005)
        .wrapping_add(1442695040888963407);
    (*state >> 56) as u8
}

#[test]
fn flat_images_are_not_found() {
    let p = CuRoiParams::default();
    for v in [0u8, 25, 128, 255] {
        let g = Gray8::filled(640, 400, v);
        let det = detect_cu_roi(&g, &p);
        assert_sane(&format!("고른 영상 {v}"), &g, &det);
        assert_eq!(det.status, OutlineStatus::NotFound, "고른 영상 {v}");
    }
    // 위아래로 밝기가 다른 층만 있는 영상(grain 무늬 없음).
    let mut layers = Gray8::filled(640, 400, 40);
    for y in 150..400 {
        for x in 0..640 {
            layers.set(x, y, if y < 260 { 120 } else { 200 });
        }
    }
    let det = detect_cu_roi(&layers, &p);
    assert_sane("층만 있는 영상", &layers, &det);
    assert_eq!(det.status, OutlineStatus::NotFound);
}

#[test]
fn tiny_odd_and_broken_images_do_not_panic() {
    let p = CuRoiParams::default();
    for (w, h) in [
        (0usize, 0usize),
        (0, 5),
        (5, 0),
        (1, 1),
        (2, 3),
        (7, 300),
        (300, 7),
        (31, 31),
        (33, 9),
        (64, 8),
        (127, 65),
        (1025, 17),
    ] {
        let mut g = Gray8::filled(w, h, 0);
        let mut st = (w * 131 + h) as u64;
        for px in g.data.iter_mut() {
            *px = lcg(&mut st);
        }
        let det = detect_cu_roi(&g, &p);
        assert_sane(&format!("{w}x{h}"), &g, &det);
        if w < 32 || h < 8 {
            assert_eq!(det.status, OutlineStatus::NotFound, "{w}x{h}");
        }
    }
    // 자료 길이가 크기와 맞지 않는 영상.
    let broken = Gray8 {
        w: 100,
        h: 100,
        data: vec![0; 50],
    };
    let det = detect_cu_roi(&broken, &p);
    assert_eq!(det.status, OutlineStatus::NotFound);
    assert_eq!(det.structure_count, 0);
}

#[test]
fn noise_and_block_patterns_do_not_panic() {
    let p = CuRoiParams::default();
    let mut st = 2024u64;
    // 잡음뿐인 영상.
    let mut noise = Gray8::filled(640, 400, 0);
    for px in noise.data.iter_mut() {
        *px = lcg(&mut st);
    }
    assert_sane("잡음", &noise, &detect_cu_roi(&noise, &p));
    // 크기가 제각각인 밝기 조각으로 채운 영상(포화된 값 포함).
    for (k, block) in [3usize, 17, 64, 200].into_iter().enumerate() {
        let (w, h) = (500 + 37 * k, 300 + 53 * k);
        let cols = w.div_ceil(block);
        let tones: Vec<u8> = (0..cols * h.div_ceil(block))
            .map(|_| match lcg(&mut st) {
                v if v < 30 => 0,
                v if v > 225 => 255,
                v => v,
            })
            .collect();
        let mut g = Gray8::filled(w, h, 0);
        for y in 0..h {
            for x in 0..w {
                g.set(x, y, tones[(y / block) * cols + x / block]);
            }
        }
        assert_sane(&format!("조각 {block}"), &g, &detect_cu_roi(&g, &p));
    }
}

#[test]
fn odd_params_do_not_panic() {
    let spec = SynthSpec::preset(Preset::Clean, Layout::Single, Case::Case1, 3, 640, 480);
    let img = generate(&spec).unwrap();
    let base = detect_cu_roi(&img.gray8, &CuRoiParams::default());
    assert_eq!(base.structure_count, 1);
    for bad in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY, -1.0, 0.0, 1e300] {
        for which in 0..3 {
            let mut p = CuRoiParams::default();
            match which {
                0 => p.seed_len_frac = bad,
                1 => p.flat_factor = bad,
                _ => p.inset_px = bad,
            }
            let det = detect_cu_roi(&img.gray8, &p);
            assert_sane(&format!("설정 {which} = {bad}"), &img.gray8, &det);
        }
    }
    // 여백이 영상보다 크면 남는 영역이 없다.
    for margin in [1u32, 50, 100_000, u32::MAX] {
        let p = CuRoiParams {
            margin_px: margin,
            ..CuRoiParams::default()
        };
        let det = detect_cu_roi(&img.gray8, &p);
        assert_sane(&format!("여백 {margin}"), &img.gray8, &det);
        if margin >= 100_000 {
            assert_eq!(det.status, OutlineStatus::NotFound);
        }
    }
}

/// 배포 빌드에서 2048x1536 한 장이 1초 안에 끝나는지 본다(디버그 빌드에서는 재지 않는다).
#[test]
fn large_image_is_fast_in_release() {
    let spec = SynthSpec::preset(Preset::Normal, Layout::Bonded, Case::Case1, 7, 2048, 1536);
    let img = generate(&spec).unwrap();
    let t0 = std::time::Instant::now();
    let det = detect_cu_roi(&img.gray8, &CuRoiParams::default());
    let dt = t0.elapsed().as_secs_f64();
    assert_eq!(det.structure_count, 1);
    println!("2048x1536 한 장: {:.0} ms", dt * 1000.0);
    if !cfg!(debug_assertions) {
        assert!(dt < 1.0, "2048x1536에 {dt:.2}초 걸렸다");
    }
}

/// 겹친 그림을 쓴다: 답의 윤곽은 빨강, 찾은 윤곽은 초록.
fn write_overlay(dir: &str, sc: &Scene, o: &Outcome) {
    let (w, h) = (sc.gray.w, sc.gray.h);
    let mut rgb: Vec<u8> = sc.gray.data.iter().flat_map(|&v| [v, v, v]).collect();
    let mut line = |a: Pt, b: Pt, c: [u8; 3]| {
        let n = (a.dist(b).ceil() as usize).clamp(1, 100_000);
        for i in 0..=n {
            let t = i as f64 / n as f64;
            let (x, y) = (a.x + t * (b.x - a.x), a.y + t * (b.y - a.y));
            if x >= 0.0 && y >= 0.0 && (x as usize) < w && (y as usize) < h {
                let k = (y as usize * w + x as usize) * 3;
                rgb[k..k + 3].copy_from_slice(&c);
            }
        }
    };
    for (pts, color) in sc
        .outlines
        .iter()
        .map(|t| (t.as_slice(), [255, 0, 0]))
        .chain([(o.det.outline.pts.as_slice(), [0, 255, 0])])
    {
        for i in 0..pts.len() {
            line(pts[i], pts[(i + 1) % pts.len()], color);
        }
    }
    let png = pg_enc::png::encode_rgb8(w as u32, h as u32, &rgb, &Default::default())
        .expect("PNG로 쓸 수 있어야 한다");
    let name: String = o
        .name
        .chars()
        .map(|c| if c.is_alphanumeric() { c } else { '_' })
        .collect();
    std::fs::write(format!("{dir}/{name}.png"), png).expect("그림을 쓸 수 있어야 한다");
}

/// 개발용: 폴더의 PNG(공개 실제 그림 등)를 한 장씩 돌려 결과 표를 찍고 겹친 그림을 쓴다.
/// 답이 없으므로 눈으로만 확인한다. 결과를 시험 기준으로 고정하지 않는다.
/// `CU_ROI_REAL=<PNG 폴더>`, `CU_ROI_OUT=<그림 폴더>`를 주고
/// `cargo test --release -p pg_pad --test cu_roi real_images -- --ignored --nocapture`
#[test]
#[ignore]
fn real_images() {
    let Ok(src) = std::env::var("CU_ROI_REAL") else {
        println!("CU_ROI_REAL이 없어 건너뜁니다.");
        return;
    };
    let out = std::env::var("CU_ROI_OUT").ok();
    if let Some(d) = &out {
        std::fs::create_dir_all(d).expect("폴더를 만들 수 있어야 한다");
    }
    let mut files: Vec<_> = std::fs::read_dir(&src)
        .expect("폴더를 읽을 수 있어야 한다")
        .filter_map(|e| e.ok().map(|e| e.path()))
        .filter(|p| p.extension().is_some_and(|x| x.eq_ignore_ascii_case("png")))
        .collect();
    files.sort();
    println!("| 그림 | 크기 | 상태 | 구조물 | coverage | 시간 | 사유 |");
    println!("|---|---|---|---|---|---|---|");
    for path in files {
        let name = path
            .file_stem()
            .map(|s| s.to_string_lossy().into_owned())
            .unwrap_or_default();
        let bytes = std::fs::read(&path).expect("파일을 읽을 수 있어야 한다");
        let Ok(img) = pg_codec::png::decode(&bytes, &Default::default()) else {
            println!("| {name} | 읽지 못함 | | | | | |");
            continue;
        };
        let shift = if img.bits > 8 { 8 } else { 0 };
        let gray = Gray8 {
            w: img.width,
            h: img.height,
            data: img.data.iter().map(|&v| (v >> shift) as u8).collect(),
        };
        let t0 = std::time::Instant::now();
        let det = detect_cu_roi(&gray, &CuRoiParams::default());
        let ms = t0.elapsed().as_secs_f64() * 1000.0;
        assert_sane(&name, &gray, &det);
        println!(
            "| {name} | {}x{} | {:?} | {} | {:.3} | {ms:.0}ms | {} |",
            gray.w,
            gray.h,
            det.status,
            det.structure_count,
            det.coverage,
            det.reasons.join(" / ")
        );
        if let Some(dir) = &out {
            let sc = Scene {
                truth: Mask::filled(gray.w, gray.h, 0),
                gray,
                outlines: Vec::new(),
            };
            let o = Outcome {
                name,
                det,
                precision: 0.0,
                recall: 0.0,
                ms,
            };
            write_overlay(dir, &sc, &o);
        }
    }
}

/// 개발용: 모든 합성 영상의 결과 표를 찍는다. `CU_ROI_OUT=<폴더>`를 주면 겹친 그림도 쓴다.
/// `cargo test --release -p pg_pad --test cu_roi eval_table -- --ignored --nocapture`
#[test]
#[ignore]
fn eval_table() {
    let dir = std::env::var("CU_ROI_OUT").ok();
    if let Some(d) = &dir {
        std::fs::create_dir_all(d).expect("폴더를 만들 수 있어야 한다");
    }
    println!("| 영상 | 상태 | 구조물 | 정밀도 | 재현율 | coverage | 시간 | 사유 |");
    println!("|---|---|---|---|---|---|---|---|");
    for (title, jobs) in [
        ("기준(구조물 하나)", grid()),
        ("변형(구조물 하나)", variants()),
        ("영상 끝까지 이어진 Cu", cut_by_frame()),
        ("구조물 여럿", side_by_side()),
    ] {
        let results = run_all(&jobs, dir.as_deref());
        for o in &results {
            println!(
                "| {} | {:?} | {} | {:.4} | {:.4} | {:.3} | {:.0}ms | {} |",
                o.name,
                o.det.status,
                o.det.structure_count,
                o.precision,
                o.recall,
                o.det.coverage,
                o.ms,
                o.det.reasons.join(" / ")
            );
        }
        let min = |f: fn(&Outcome) -> f64| results.iter().map(f).fold(1.0, f64::min);
        let auto = results
            .iter()
            .filter(|o| o.det.status == OutlineStatus::Auto)
            .count();
        println!(
            "| **{title} {}장** | 자동 {auto}장 | | 최소 {:.4} | 최소 {:.4} | | | |",
            results.len(),
            min(|o| o.precision),
            min(|o| o.recall)
        );
    }
}
