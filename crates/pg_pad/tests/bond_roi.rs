//! 합성 접합 쌍으로 `detect_bond_in_roi`(Cu ROI 안 접합선 찾기)를 확인한다.
//!
//! 답의 접합선(`Truth::bond_line`)과 견주어 선의 위치 오차와 상태(`Auto`/`NeedsConfirm`/`NotFound`)를 본다.
//! ROI는 답의 Cu 윤곽과 `detect_cu_roi`가 찾은 윤곽 두 가지로 돌린다. 정밀도가 먼저다: `Auto`로 낸 선은
//! 맞아야 하고, 접합선이 없는 단독 pad에서 `Auto`로 선을 내면 안 된다.

use pg_img::Gray8;
use pg_img::geom::{LineY, Polygon, Pt};
use pg_pad::{CuRoiParams, OutlineStatus, RoiBondDetection, detect_bond_in_roi, detect_cu_roi};
use pg_synth::{Case, Layout, Look, Preset, SynthImage, SynthSpec, generate};

/// 표준 합성 영상 크기.
const W: usize = 1536;
const H: usize = 1024;
/// 기준 씨앗.
const SEEDS: [u64; 4] = [3, 5, 7, 11];

/// ROI를 어디서 얻는지.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum RoiFrom {
    /// 답의 Cu 윤곽.
    Truth,
    /// `detect_cu_roi`가 찾은 윤곽.
    Auto,
}

/// 시험 영상 하나.
struct Job {
    name: String,
    spec: SynthSpec,
    look: Look,
    /// 접합선 위에 그려 넣을 렌즈 void 수.
    voids: usize,
}

/// 한 영상의 결과.
struct Outcome {
    name: String,
    look: Look,
    det: RoiBondDetection,
    /// 찾은 선과 답의 세로 거리의 최댓값(Cu끼리 겹친 구간, 화소). 답이나 선이 없으면 `None`.
    err: Option<f64>,
}

fn roi_of(s: &SynthImage, from: RoiFrom) -> Polygon {
    match from {
        RoiFrom::Truth => Polygon::from_xy(&s.truth.cu_outline),
        RoiFrom::Auto => detect_cu_roi(&s.gray8, &CuRoiParams::default()).outline,
    }
}

/// 찾은 선과 답의 접합선 사이 세로 거리의 최댓값(Cu끼리 겹친 구간의 양 끝에서 잰다).
fn line_error(s: &SynthImage, line: Option<LineY>) -> Option<f64> {
    let (l, t) = (line?, s.truth.bond_line?);
    let (xa, xb) = s.truth.overlap_px?;
    Some(
        [xa, xb]
            .iter()
            .map(|&x| (l.y_at(x) - t.y_at(x)).abs())
            .fold(0.0, f64::max),
    )
}

/// 결정적 난수(splitmix64, 시험 전용).
struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }

    fn range(&mut self, lo: f64, hi: f64) -> f64 {
        lo + (hi - lo) * ((self.next() >> 11) as f64 / (1u64 << 53) as f64)
    }
}

/// 접합선 위에 렌즈 모양 void `count`개를 그린다(폭 12~40화소, 두께 6~10화소, 가장자리는 매끄럽게).
/// 합성 생성기의 pore는 Cu 안쪽에만 놓이므로 접합면 void는 시험이 그려 넣는다(`tests/voids.rs`와 같은 방법).
fn add_lens_voids(s: &mut SynthImage, seed: u64, count: usize) {
    let t = &s.truth;
    let (Some(line), Some((xa, xb))) = (t.bond_line, t.overlap_px) else {
        return;
    };
    let (w, h) = (s.gray8.w, s.gray8.h);
    let mut rng = Rng(seed ^ 0x51ED_2701);
    // 검정 수준: 생성기의 pore 안 밝기(12 DN)에 이 영상의 노출을 넣은 값.
    let core = (12.0 * t.exposure_gain + t.exposure_offset_dn).clamp(0.0, 255.0);
    let span = (xb - xa) / count as f64;
    for k in 0..count {
        let (rx, ry) = (rng.range(6.0, 20.0), rng.range(3.0, 5.0));
        let cx = xa + span * (k as f64 + rng.range(0.3, 0.7));
        let cy = line.y_at(cx) + rng.range(-1.0, 1.0);
        let y_from = (cy - ry - 2.0).floor().max(0.0) as usize;
        let y_to = ((cy + ry + 2.0).ceil().max(0.0) as usize).min(h.saturating_sub(1));
        let x_from = (cx - rx - 2.0).floor().max(0.0) as usize;
        let x_to = ((cx + rx + 2.0).ceil().max(0.0) as usize).min(w.saturating_sub(1));
        for y in y_from..=y_to {
            for x in x_from..=x_to {
                let (dx, dy) = ((x as f64 + 0.5 - cx) / rx, (y as f64 + 0.5 - cy) / ry);
                // 타원 안은 1, 가장자리 둘레에서 매끄럽게 0으로.
                let a = ((1.15 - (dx * dx + dy * dy).sqrt()) / 0.3).clamp(0.0, 1.0);
                let i = y * w + x;
                let v = f64::from(s.gray8.data[i]) * (1.0 - a) + core * a;
                s.gray8.data[i] = v.round().clamp(0.0, 255.0) as u8;
            }
        }
    }
}

fn outcome(job: &Job, from: RoiFrom, draw: Option<&str>) -> Outcome {
    let mut s = generate(&job.spec).expect("합성 이미지를 만들 수 있어야 한다");
    if job.voids > 0 {
        add_lens_voids(&mut s, job.spec.seed, job.voids);
    }
    let roi = roi_of(&s, from);
    let det = detect_bond_in_roi(&s.gray8, &roi);
    assert_sane(&job.name, &det);
    let err = line_error(&s, det.line);
    if let Some(dir) = draw {
        let truth = s.truth.bond_line.map(|l| LineY::new(l.y0, l.slope));
        let name = format!("{}_{from:?}", job.name);
        write_overlay(dir, &name, &s.gray8, &roi, &det, truth);
    }
    Outcome {
        name: job.name.clone(),
        look: job.look,
        det,
        err,
    }
}

/// 여러 영상을 스레드로 나눠 돌린다. 결과는 입력 순서대로 돌려준다.
fn run_all(jobs: &[Job], from: RoiFrom, draw: Option<&str>) -> Vec<Outcome> {
    let threads = std::thread::available_parallelism()
        .map_or(4, |n| n.get())
        .min(8);
    let mut all: Vec<(usize, Outcome)> = std::thread::scope(|sc| {
        let handles: Vec<_> = (0..threads)
            .map(|t| {
                sc.spawn(move || {
                    jobs.iter()
                        .enumerate()
                        .filter(|(i, _)| i % threads == t)
                        .map(|(i, job)| (i, outcome(job, from, draw)))
                        .collect::<Vec<_>>()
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

/// 기준 영상: 사전 설정 3 x 모습 3 x 씨앗 4 = 36장(CASE 1).
fn grid(layout: Layout) -> Vec<Job> {
    let mut out = Vec::new();
    for preset in Preset::all() {
        for look in Look::all() {
            for seed in SEEDS {
                let spec =
                    SynthSpec::preset_with_look(preset, look, layout, Case::Case1, seed, W, H);
                out.push(Job {
                    name: format!("{} {} s{seed}", preset.name(), look.name()),
                    spec,
                    look,
                    voids: 0,
                });
            }
        }
    }
    out
}

/// 접합 쌍 변형: 기울어진 시료, 계단이 없는 pad(폭이 같고 어긋남 0), 접합면의 어두운 선이 없는 경우, void가 줄 선 경우.
fn variants() -> Vec<Job> {
    let mut out = Vec::new();
    let base = |preset, look, seed| {
        SynthSpec::preset_with_look(preset, look, Layout::Bonded, Case::Case1, seed, W, H)
    };
    for preset in Preset::all() {
        let p = preset.name();
        for rot in [-2.0, -1.0, 1.0, 2.0] {
            let mut spec = base(preset, Look::Equiaxed, 5);
            spec.rotation_deg = rot;
            out.push(Job {
                name: format!("{p} 회전 {rot:+}도"),
                spec,
                look: Look::Equiaxed,
                voids: 0,
            });
        }
        let mut spec = base(preset, Look::Equiaxed, 5);
        spec.lower = spec.upper;
        spec.misalign_nm = 0.0;
        spec.upper.sidewall_deg = 90.0;
        spec.lower.sidewall_deg = 90.0;
        out.push(Job {
            name: format!("{p} 계단 없음"),
            spec,
            look: Look::Equiaxed,
            voids: 0,
        });
        let mut spec = base(preset, Look::Equiaxed, 11);
        spec.bond.cu_line_dn = 0.0;
        out.push(Job {
            name: format!("{p} 접합면 어두운 선 없음"),
            spec,
            look: Look::Equiaxed,
            voids: 0,
        });
        for look in [Look::Equiaxed, Look::Nanotwin] {
            let mut spec = base(preset, look, 11);
            spec.pores.density_per_um2 = 0.0;
            out.push(Job {
                name: format!("{p} {} 줄 선 void 6개", look.name()),
                spec,
                look,
                voids: 6,
            });
        }
    }
    out
}

fn summary(o: &Outcome) -> String {
    format!(
        "{}: {:?}, 오차 {:?}, 선 {:?}, 사유 {:?}",
        o.name, o.det.status, o.err, o.det.line, o.det.reasons
    )
}

/// 어느 결과든 지켜야 하는 것: 상태와 선·사유가 서로 맞는다.
fn assert_sane(name: &str, det: &RoiBondDetection) {
    match det.status {
        OutlineStatus::Auto => {
            assert!(det.line.is_some(), "{name}: 자동이면 선이 있어야 한다");
            assert!(
                det.reasons.is_empty(),
                "{name}: 자동이면 사유가 없어야 한다"
            );
        }
        OutlineStatus::NeedsConfirm => {
            assert!(det.line.is_some(), "{name}: 후보면 선이 있어야 한다");
            assert!(!det.reasons.is_empty(), "{name}: 사유가 있어야 한다");
        }
        OutlineStatus::NotFound => {
            assert!(det.line.is_none(), "{name}: 못 찾았으면 선이 없어야 한다");
            assert!(!det.reasons.is_empty(), "{name}: 사유가 있어야 한다");
        }
    }
    if let Some(l) = det.line {
        assert!(l.is_finite(), "{name}: 선의 값이 유한해야 한다");
        assert!(l.slope.abs() <= 0.06 + 1e-12, "{name}: 기울기 {}", l.slope);
    }
}

fn count(results: &[Outcome], status: OutlineStatus) -> usize {
    results.iter().filter(|o| o.det.status == status).count()
}

/// 접합 쌍 기준 영상에서 지켜야 하는 것.
/// - 어느 영상에서든 선(자동이든 후보든)을 낸다.
/// - `Auto`로 낸 선은 답에서 2화소 안이다.
/// - 가로 쌍정이 촘촘하지 않은 영상(equiaxed·columnar)은 모두 2화소 안이고 대부분 `Auto`다.
/// - 나노쌍정은 계단만으로 후보를 내므로 ROI 윤곽의 정확도만큼만 맞는다(`step_only_px` 안).
fn check_bonded(results: &[Outcome], step_only_px: f64) {
    let mut bad = Vec::new();
    for o in results {
        let err = o.err.unwrap_or(f64::INFINITY);
        let ok = match (o.det.status, o.look) {
            (OutlineStatus::NotFound, _) => false,
            (OutlineStatus::Auto, _) => err <= 2.0,
            (OutlineStatus::NeedsConfirm, Look::Nanotwin) => err <= step_only_px,
            (OutlineStatus::NeedsConfirm, _) => err <= 2.0,
        };
        if !ok {
            bad.push(summary(o));
        }
    }
    assert!(bad.is_empty(), "기준에 못 미친 영상:\n{}", bad.join("\n"));
    let plain: Vec<&Outcome> = results
        .iter()
        .filter(|o| o.look != Look::Nanotwin)
        .collect();
    let auto = plain
        .iter()
        .filter(|o| o.det.status == OutlineStatus::Auto)
        .count();
    assert!(
        auto * 10 >= plain.len() * 8,
        "equiaxed·columnar {}장 가운데 자동이 {auto}장뿐이다",
        plain.len()
    );
}

#[test]
fn bonded_pairs_with_truth_roi_give_the_bond_line() {
    let results = run_all(&grid(Layout::Bonded), RoiFrom::Truth, None);
    check_bonded(&results, 2.0);
}

#[test]
fn bonded_pairs_with_detected_roi_give_the_bond_line() {
    let results = run_all(&grid(Layout::Bonded), RoiFrom::Auto, None);
    // 자동 ROI는 윤곽을 안으로 들이므로 계단만으로 잡은 선은 그만큼(10화소 안) 치우칠 수 있다.
    check_bonded(&results, 10.0);
}

#[test]
fn single_pads_never_get_an_auto_line() {
    for from in [RoiFrom::Truth, RoiFrom::Auto] {
        let results = run_all(&grid(Layout::Single), from, None);
        let auto: Vec<String> = results
            .iter()
            .filter(|o| o.det.status == OutlineStatus::Auto)
            .map(summary)
            .collect();
        assert!(
            auto.is_empty(),
            "단독 pad에서 자동으로 낸 선:\n{}",
            auto.join("\n")
        );
        // 후보(확인 필요)도 드물어야 한다.
        let candidates = count(&results, OutlineStatus::NeedsConfirm);
        assert!(
            candidates * 5 <= results.len(),
            "{from:?}: 단독 pad {}장 가운데 후보가 {candidates}장",
            results.len()
        );
    }
}

#[test]
fn variants_are_right_or_ask_for_confirmation() {
    let jobs = variants();
    for from in [RoiFrom::Truth, RoiFrom::Auto] {
        let results = run_all(&jobs, from, None);
        let mut bad = Vec::new();
        for o in &results {
            let err = o.err.unwrap_or(f64::INFINITY);
            // 자동으로 낸 선은 맞아야 한다. 답의 윤곽에 계단이 없으면 단서가 하나뿐이라 자동이면 안 된다
            // (찾은 윤곽에는 접합면 높이에 작은 턱이 남을 수 있어 그때는 맞기만 하면 된다).
            let one_cue = from == RoiFrom::Truth && o.name.contains("계단 없음");
            let ok = match o.det.status {
                OutlineStatus::Auto => err <= 2.5 && !one_cue,
                OutlineStatus::NeedsConfirm => o.look == Look::Nanotwin || err <= 2.5,
                OutlineStatus::NotFound => false,
            };
            if !ok {
                bad.push(format!("{from:?} {}", summary(o)));
            }
        }
        assert!(bad.is_empty(), "기준에 못 미친 영상:\n{}", bad.join("\n"));
        // 기울어진 시료에서도 기울기를 따라간다.
        for o in results.iter().filter(|o| o.name.contains("회전")) {
            let slope = o.det.line.map_or(0.0, |l| l.slope);
            let want = if o.name.contains('+') { 1.0 } else { -1.0 };
            assert!(slope * want > 0.005, "{from:?} {}", summary(o));
        }
    }
}

#[test]
fn row_of_voids_supports_the_line_where_grain_boundaries_do_not() {
    // 나노쌍정: 가로 경계 단서가 없어 계단만으로는 후보다. 접합면에 void가 줄 서 있으면 두 단서가 맞아 자동이 된다.
    let plain = |voids| Job {
        name: format!("normal nanotwin void {voids}"),
        spec: {
            let mut s = SynthSpec::preset_with_look(
                Preset::Normal,
                Look::Nanotwin,
                Layout::Bonded,
                Case::Case1,
                11,
                W,
                H,
            );
            s.pores.density_per_um2 = 0.0;
            s
        },
        look: Look::Nanotwin,
        voids,
    };
    let without = outcome(&plain(0), RoiFrom::Truth, None);
    let with = outcome(&plain(6), RoiFrom::Truth, None);
    assert_eq!(
        without.det.status,
        OutlineStatus::NeedsConfirm,
        "{}",
        summary(&without)
    );
    assert_eq!(with.det.status, OutlineStatus::Auto, "{}", summary(&with));
    assert!(with.err.is_some_and(|e| e <= 2.0), "{}", summary(&with));
}

#[test]
fn result_is_deterministic() {
    for (layout, look) in [
        (Layout::Bonded, Look::Equiaxed),
        (Layout::Bonded, Look::Nanotwin),
        (Layout::Single, Look::Columnar),
    ] {
        let spec =
            SynthSpec::preset_with_look(Preset::Normal, look, layout, Case::Case1, 3, 768, 512);
        let s = generate(&spec).unwrap();
        let roi = roi_of(&s, RoiFrom::Truth);
        let a = detect_bond_in_roi(&s.gray8, &roi);
        let b = std::thread::scope(|sc| {
            sc.spawn(|| detect_bond_in_roi(&s.gray8, &roi))
                .join()
                .unwrap()
        });
        assert_eq!(a, b);
        assert_eq!(a, detect_bond_in_roi(&s.gray8, &roi));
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
fn empty_tiny_and_broken_inputs_do_not_panic() {
    for (w, h) in [
        (0usize, 0usize),
        (0, 5),
        (5, 0),
        (1, 1),
        (2, 3),
        (7, 300),
        (300, 7),
        (31, 31),
        (33, 33),
        (64, 40),
        (127, 65),
        (1025, 34),
    ] {
        let mut g = Gray8::filled(w, h, 0);
        let mut st = (w * 131 + h) as u64;
        for px in g.data.iter_mut() {
            *px = lcg(&mut st);
        }
        let (wf, hf) = (w as f64, h as f64);
        let rois = [
            Polygon::rect(0.0, 0.0, wf.max(1.0), hf.max(1.0)),
            Polygon::rect(1.0, 1.0, wf - 1.0, hf - 1.0),
            Polygon::rect(-50.0, -50.0, wf + 50.0, hf + 50.0),
            Polygon::rect(wf + 10.0, hf + 10.0, wf + 90.0, hf + 90.0),
            Polygon::new(Vec::new()),
            Polygon::new(vec![Pt::new(0.0, 0.0), Pt::new(wf, hf)]),
            Polygon::new(vec![
                Pt::new(0.0, 0.0),
                Pt::new(f64::NAN, 3.0),
                Pt::new(wf, hf),
            ]),
            Polygon::new(vec![
                Pt::new(0.0, 0.0),
                Pt::new(f64::INFINITY, 0.0),
                Pt::new(wf, 1e300),
            ]),
            // 자기 교차하는 다각형(나비넥타이).
            Polygon::new(vec![
                Pt::new(0.0, 0.0),
                Pt::new(wf, hf),
                Pt::new(wf, 0.0),
                Pt::new(0.0, hf),
            ]),
        ];
        for (k, roi) in rois.iter().enumerate() {
            let det = detect_bond_in_roi(&g, roi);
            assert_sane(&format!("{w}x{h} ROI {k}"), &det);
            if w < 32 || h < 32 || k >= 3 && k != 8 {
                assert_eq!(det.status, OutlineStatus::NotFound, "{w}x{h} ROI {k}");
            }
        }
    }
    // 자료 길이가 크기와 맞지 않는 영상.
    let broken = Gray8 {
        w: 100,
        h: 100,
        data: vec![0; 50],
    };
    let det = detect_bond_in_roi(&broken, &Polygon::rect(0.0, 0.0, 100.0, 100.0));
    assert_eq!(det.status, OutlineStatus::NotFound);
    assert!(det.line.is_none());
}

#[test]
fn flat_noise_and_block_images_do_not_give_an_auto_line() {
    let roi = Polygon::rect(20.0, 20.0, 620.0, 380.0);
    // 고른 영상: 단서가 없다.
    for v in [0u8, 128, 255] {
        let det = detect_bond_in_roi(&Gray8::filled(640, 400, v), &roi);
        assert_sane(&format!("고른 영상 {v}"), &det);
        assert_eq!(det.status, OutlineStatus::NotFound, "고른 영상 {v}");
    }
    // 잡음뿐인 영상.
    let mut st = 2024u64;
    let mut noise = Gray8::filled(640, 400, 0);
    for px in noise.data.iter_mut() {
        *px = lcg(&mut st);
    }
    let det = detect_bond_in_roi(&noise, &roi);
    assert_sane("잡음", &det);
    assert_ne!(det.status, OutlineStatus::Auto, "잡음: {det:?}");
    // 크기가 제각각인 밝기 조각(포화된 값 포함).
    for block in [5usize, 17, 64] {
        let cols = 640usize.div_ceil(block);
        let tones: Vec<u8> = (0..cols * 400usize.div_ceil(block))
            .map(|_| match lcg(&mut st) {
                v if v < 30 => 0,
                v if v > 225 => 255,
                v => v,
            })
            .collect();
        let mut g = Gray8::filled(640, 400, 0);
        for y in 0..400 {
            for x in 0..640 {
                g.set(x, y, tones[(y / block) * cols + x / block]);
            }
        }
        assert_sane(&format!("조각 {block}"), &detect_bond_in_roi(&g, &roi));
    }
}

#[test]
fn hand_made_pair_with_a_step_and_a_boundary_row_is_auto() {
    // 위 pad(폭 300)와 아래 pad(폭 400)가 y = 120에서 맞닿은 영상. grain은 pad마다 다른 격자이고,
    // 한 pad 안의 가로 경계는 열마다 높이가 다르다(접합면에서만 모든 열의 경계가 한 높이에 놓인다).
    let (w, h) = (480usize, 240usize);
    let mut g = Gray8::filled(w, h, 20);
    let mut st = 99u64;
    let mut tones = |n: usize| -> Vec<u8> { (0..n).map(|_| 60 + lcg(&mut st) % 160).collect() };
    let (up, low) = (tones(64), tones(64));
    for y in 40..200 {
        let (x_from, x_to, cell, row0, table) = if y < 120 {
            (90, 390, 37, 40, &up)
        } else {
            (40, 440, 53, 120, &low)
        };
        for x in x_from..x_to {
            let col = (x - x_from) / cell;
            let k = ((y - row0 + (col * 11) % 31) / 31) * 13 + col;
            g.set(x, y, table[k % table.len()]);
        }
    }
    let roi = Polygon::from_xy(&[
        (90.0, 40.0),
        (390.0, 40.0),
        (390.0, 120.0),
        (440.0, 120.0),
        (440.0, 200.0),
        (40.0, 200.0),
        (40.0, 120.0),
        (90.0, 120.0),
    ]);
    let det = detect_bond_in_roi(&g, &roi);
    assert_eq!(det.status, OutlineStatus::Auto, "{det:?}");
    let line = det.line.expect("선");
    assert!((line.y_at(240.0) - 120.0).abs() <= 1.0, "{line:?}");
    assert!(line.slope.abs() < 0.01, "{line:?}");

    // 같은 영상에서 ROI를 아래 pad로만 주면(접합면 없음) 자동으로 선을 내지 않는다.
    let lower_only = Polygon::rect(40.0, 124.0, 440.0, 200.0);
    let det = detect_bond_in_roi(&g, &lower_only);
    assert_ne!(det.status, OutlineStatus::Auto, "{det:?}");
}

/// 배포 빌드에서 2048x1536 한 장이 1초 안에 끝나는지 본다(디버그 빌드에서는 재지 않는다).
#[test]
fn large_image_is_fast_in_release() {
    let spec = SynthSpec::preset(Preset::Normal, Layout::Bonded, Case::Case1, 7, 2048, 1536);
    let s = generate(&spec).unwrap();
    let roi = roi_of(&s, RoiFrom::Truth);
    let t0 = std::time::Instant::now();
    let det = detect_bond_in_roi(&s.gray8, &roi);
    let dt = t0.elapsed().as_secs_f64();
    assert_ne!(det.status, OutlineStatus::NotFound);
    println!("2048x1536 한 장: {:.0} ms", dt * 1000.0);
    if !cfg!(debug_assertions) {
        assert!(dt < 1.0, "2048x1536에 {dt:.2}초 걸렸다");
    }
}

/// 겹친 그림을 쓴다: ROI는 초록, 답의 접합선은 파랑, 찾은 선은 자홍(자동)·노랑(후보).
/// 작은 영상은 보기 쉽게 정수 배로 키운다.
fn write_overlay(
    dir: &str,
    name: &str,
    gray: &Gray8,
    roi: &Polygon,
    det: &RoiBondDetection,
    truth: Option<LineY>,
) {
    let k = (1200 / gray.w.max(1)).clamp(1, 4);
    let (w, h) = (gray.w * k, gray.h * k);
    let mut rgb = vec![0u8; w * h * 3];
    for y in 0..h {
        for x in 0..w {
            let v = gray.data[(y / k) * gray.w + x / k];
            rgb[(y * w + x) * 3..(y * w + x) * 3 + 3].copy_from_slice(&[v, v, v]);
        }
    }
    let kf = k as f64;
    let mut seg = |a: Pt, b: Pt, c: [u8; 3]| {
        let (a, b) = (Pt::new(a.x * kf, a.y * kf), Pt::new(b.x * kf, b.y * kf));
        let n = (a.dist(b).ceil() as usize).clamp(1, 100_000);
        for i in 0..=n {
            let t = i as f64 / n as f64;
            let (x, y) = (a.x + t * (b.x - a.x), a.y + t * (b.y - a.y));
            if x >= 0.0 && y >= 0.0 && (x as usize) < w && (y as usize) < h {
                let i = (y as usize * w + x as usize) * 3;
                rgb[i..i + 3].copy_from_slice(&c);
            }
        }
    };
    for i in 0..roi.pts.len() {
        seg(roi.pts[i], roi.pts[(i + 1) % roi.pts.len()], [0, 220, 0]);
    }
    let (xa, xb) = roi.bbox().map_or((0.0, gray.w as f64), |b| (b.x0, b.x1));
    let mut draw_line = |l: LineY, c: [u8; 3]| {
        seg(Pt::new(xa, l.y_at(xa)), Pt::new(xb, l.y_at(xb)), c);
    };
    if let Some(t) = truth {
        draw_line(t, [60, 120, 255]);
    }
    if let Some(l) = det.line {
        let color = if det.status == OutlineStatus::Auto {
            [255, 0, 255]
        } else {
            [255, 220, 0]
        };
        draw_line(l, color);
    }
    let png = pg_enc::png::encode_rgb8(w as u32, h as u32, &rgb, &Default::default())
        .expect("PNG로 쓸 수 있어야 한다");
    let file: String = name
        .chars()
        .map(|c| if c.is_alphanumeric() { c } else { '_' })
        .collect();
    std::fs::write(format!("{dir}/{file}.png"), png).expect("그림을 쓸 수 있어야 한다");
}

/// 개발용: 합성 영상의 결과 표를 찍는다. `BOND_ROI_OUT=<폴더>`를 주면 겹친 그림도 쓴다.
/// `cargo test --release -p pg_pad --test bond_roi eval_table -- --ignored --nocapture`
#[test]
#[ignore]
fn eval_table() {
    let dir = std::env::var("BOND_ROI_OUT").ok();
    if let Some(d) = &dir {
        std::fs::create_dir_all(d).expect("폴더를 만들 수 있어야 한다");
    }
    println!(
        "| 묶음 | ROI | 장 | 자동 | 후보 | 못 찾음 | 2화소 안 | 자동 중 2화소 안 | 최대 오차 |"
    );
    println!("|---|---|---|---|---|---|---|---|---|");
    let groups: Vec<(String, Vec<Job>)> = vec![
        ("접합 기준".to_string(), grid(Layout::Bonded)),
        ("접합 변형".to_string(), variants()),
        ("단독(접합선 없음)".to_string(), grid(Layout::Single)),
    ];
    for (title, jobs) in &groups {
        for from in [RoiFrom::Truth, RoiFrom::Auto] {
            let results = run_all(jobs, from, dir.as_deref());
            let mut looks: Vec<(String, Vec<&Outcome>)> =
                vec![("전체".to_string(), results.iter().collect())];
            if title != "접합 변형" {
                for look in Look::all() {
                    looks.push((
                        look.name().to_string(),
                        results.iter().filter(|o| o.look == look).collect(),
                    ));
                }
            }
            for (look, rows) in &looks {
                let n = |s: OutlineStatus| rows.iter().filter(|o| o.det.status == s).count();
                let within = rows
                    .iter()
                    .filter(|o| o.err.is_some_and(|e| e <= 2.0))
                    .count();
                let auto_within = rows
                    .iter()
                    .filter(|o| {
                        o.det.status == OutlineStatus::Auto && o.err.is_some_and(|e| e <= 2.0)
                    })
                    .count();
                let worst = rows.iter().filter_map(|o| o.err).fold(f64::NAN, f64::max);
                println!(
                    "| {title} {look} | {from:?} | {} | {} | {} | {} | {within} | {auto_within} | {worst:.1} |",
                    rows.len(),
                    n(OutlineStatus::Auto),
                    n(OutlineStatus::NeedsConfirm),
                    n(OutlineStatus::NotFound),
                );
            }
            for o in &results {
                println!("    {from:?} {}", summary(o));
            }
        }
    }
}

/// 8비트 회색 PNG를 읽는다(개발용).
fn read_png(path: &std::path::Path) -> Option<Gray8> {
    let bytes = std::fs::read(path).ok()?;
    let img = pg_codec::png::decode(&bytes, &Default::default()).ok()?;
    let shift = img.bits.saturating_sub(8);
    Some(Gray8 {
        w: img.width,
        h: img.height,
        data: img.data.iter().map(|&v| (v >> shift) as u8).collect(),
    })
}

/// 개발용: 폴더의 PNG마다 `detect_cu_roi` → `detect_bond_in_roi`를 돌려 겹친 그림을 쓴다(눈 확인용, 기준 없음).
/// `BOND_ROI_REAL_IN=<PNG 폴더>`, `BOND_ROI_REAL_OUT=<출력 폴더>`, `BOND_ROI_REAL_PREFIX=<파일 이름 앞머리>`(선택).
/// `BOND_ROI_REAL_ROI=<폴더>`(선택)에 `<파일 이름>.txt`(한 줄에 `x y`)가 있으면 그 다각형을 ROI로 한 번 더 돌린다.
/// `cargo test --release -p pg_pad --test bond_roi real_images -- --ignored --nocapture`
#[test]
#[ignore]
fn real_images() {
    let (Ok(input), Ok(output)) = (
        std::env::var("BOND_ROI_REAL_IN"),
        std::env::var("BOND_ROI_REAL_OUT"),
    ) else {
        println!("BOND_ROI_REAL_IN, BOND_ROI_REAL_OUT을 주어야 한다");
        return;
    };
    let prefix = std::env::var("BOND_ROI_REAL_PREFIX").unwrap_or_default();
    std::fs::create_dir_all(&output).expect("폴더를 만들 수 있어야 한다");
    let mut paths: Vec<_> = std::fs::read_dir(&input)
        .expect("입력 폴더를 읽을 수 있어야 한다")
        .filter_map(|e| e.ok().map(|e| e.path()))
        .filter(|p| p.extension().is_some_and(|e| e == "png"))
        .filter(|p| {
            p.file_name()
                .and_then(|n| n.to_str())
                .is_some_and(|n| n.starts_with(&prefix))
        })
        .collect();
    paths.sort();
    for path in paths {
        let name = path.file_stem().and_then(|n| n.to_str()).unwrap_or("image");
        let Some(gray) = read_png(&path) else {
            println!("{name}: PNG를 읽지 못했다");
            continue;
        };
        let roi = detect_cu_roi(&gray, &CuRoiParams::default());
        let det = detect_bond_in_roi(&gray, &roi.outline);
        assert_sane(name, &det);
        println!(
            "{name} ({}x{}): ROI {:?} coverage {:.2} | 접합선 {:?} {:?} {:?}",
            gray.w,
            gray.h,
            roi.status,
            roi.coverage,
            det.status,
            det.line.map(|l| (
                (l.y_at(gray.w as f64 / 2.0) * 10.0).round() / 10.0,
                (l.slope * 1000.0).round() / 1000.0
            )),
            det.reasons
        );
        write_overlay(&output, name, &gray, &roi.outline, &det, None);

        // 손으로 그린 ROI가 있으면 그것으로도 돌린다(ROI 찾기와 따로 접합선 찾기만 보려는 것).
        let manual = std::env::var("BOND_ROI_REAL_ROI")
            .ok()
            .and_then(|dir| std::fs::read_to_string(format!("{dir}/{name}.txt")).ok());
        if let Some(text) = manual {
            let pts: Vec<Pt> = text
                .lines()
                .filter_map(|l| {
                    let mut it = l.split_whitespace().filter_map(|v| v.parse::<f64>().ok());
                    Some(Pt::new(it.next()?, it.next()?))
                })
                .collect();
            let poly = Polygon::new(pts);
            let det = detect_bond_in_roi(&gray, &poly);
            assert_sane(name, &det);
            println!(
                "{name} (손으로 그린 ROI): 접합선 {:?} {:?} {:?}",
                det.status,
                det.line.map(|l| (
                    (l.y_at(gray.w as f64 / 2.0) * 10.0).round() / 10.0,
                    (l.slope * 1000.0).round() / 1000.0
                )),
                det.reasons
            );
            write_overlay(&output, &format!("{name}_manual"), &gray, &poly, &det, None);
        }
    }
}
