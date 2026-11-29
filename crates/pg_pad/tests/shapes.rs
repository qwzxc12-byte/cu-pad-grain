//! 실제 대상 모양 네 가지(십자 접합, 직사각형, 사다리꼴, T자)로 `detect_cu_roi`와 `detect_bond_in_roi`를 확인한다.
//!
//! - ROI: 답의 Cu 마스크에 대한 정밀도·재현율, 윤곽의 꼭짓점 수, 계단(pad와 stem 사이의 턱) 높이 오차.
//!   대상은 식각·도금으로 만든 pad·via라 옆벽이 곧고 턱이 수평이므로, 윤곽은 꼭짓점이 적은 곧은 변 다각형이어야 한다.
//! - 접합선: 십자 접합에서만 선이 있다. 접합선은 가운데 넓은 띠 안에 있고, 턱(pad와 stem 사이)은 접합선이 아니다.
//!   단독 모양(직사각형·사다리꼴·T자)에서는 `Auto`로 선을 내면 안 된다.

use pg_img::Gray8;
use pg_img::geom::{LineY, Polygon, Pt};
use pg_pad::{
    CuRoiDetection, CuRoiParams, OutlineStatus, RoiBondDetection, detect_bond_in_roi, detect_cu_roi,
};
use pg_synth::{Look, Preset, Shape, SynthImage, SynthSpec, generate};

/// 표준 합성 영상 크기.
const W: usize = 1536;
const H: usize = 1024;
/// 기준 씨앗.
const SEEDS: [u64; 3] = [3, 5, 7];
/// 찾은 윤곽의 가로 변이 답의 턱에서 이보다 멀면(화소) 그 턱을 놓친 것으로 센다.
const LEDGE_MISS_PX: f64 = 20.0;

/// 시험 영상 하나.
struct Job {
    name: String,
    shape: Shape,
    preset: Preset,
    look: Look,
    spec: SynthSpec,
}

/// 한 영상의 결과.
struct Outcome {
    name: String,
    shape: Shape,
    preset: Preset,
    look: Look,
    roi: CuRoiDetection,
    /// ROI 안의 Cu 비율.
    precision: f64,
    /// Cu 가운데 ROI에 든 비율.
    recall: f64,
    /// 답의 턱(계단)마다, 찾은 윤곽의 가로 변까지의 세로 거리(화소). 맞는 변이 없으면 무한대.
    step_err: Vec<f64>,
    /// 찾은 ROI에서 찾은 접합선.
    bond: RoiBondDetection,
    /// 답의 윤곽에서 찾은 접합선.
    bond_truth_roi: RoiBondDetection,
    /// 접합선 오차(찾은 ROI, 답의 윤곽). 답이나 선이 없으면 `None`.
    err: Option<f64>,
    err_truth_roi: Option<f64>,
    /// 찾은 선(찾은 ROI, 답의 윤곽)이 답의 턱(pad와 stem 사이)에서 떨어진 세로 거리의 최솟값. 선이나 턱이 없으면 `None`.
    ledge_gap: Option<f64>,
    ledge_gap_truth_roi: Option<f64>,
}

/// 기준 영상: 모양 4 x 사전 설정 3 x 모습 3 x 씨앗 3 = 108장.
fn grid() -> Vec<Job> {
    let mut out = Vec::new();
    for shape in Shape::all() {
        for preset in Preset::all() {
            for look in Look::all() {
                for seed in SEEDS {
                    out.push(Job {
                        name: format!("{} {} {} s{seed}", shape.name(), preset.name(), look.name()),
                        shape,
                        preset,
                        look,
                        spec: SynthSpec::preset_shape(shape, preset, look, seed, W, H),
                    });
                }
            }
        }
    }
    out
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

/// 답의 윤곽에서 턱(계단)인 변: 가로에 가까운 변 가운데 윤곽의 맨 위·맨 아래 면이 아닌 것.
/// 돌려주는 것: (왼쪽 끝 x, 오른쪽 끝 x, 가운데 높이).
fn truth_ledges(outline: &[(f64, f64)]) -> Vec<(f64, f64, f64)> {
    let n = outline.len();
    let top = outline.iter().map(|p| p.1).fold(f64::INFINITY, f64::min);
    let bottom = outline
        .iter()
        .map(|p| p.1)
        .fold(f64::NEG_INFINITY, f64::max);
    let height = bottom - top;
    let mut out = Vec::new();
    for i in 0..n {
        let (a, b) = (outline[i], outline[(i + 1) % n]);
        let (dx, dy) = ((b.0 - a.0).abs(), (b.1 - a.1).abs());
        let y = (a.1 + b.1) / 2.0;
        // 가로에 가깝고, 짧지 않고, 위·아래 끝에서 높이의 5 % 넘게 떨어진 변.
        if dx >= 8.0 && dy <= 0.2 * dx && y - top > 0.05 * height && bottom - y > 0.05 * height {
            out.push((a.0.min(b.0), a.0.max(b.0), y));
        }
    }
    out
}

/// 답의 턱 하나에 대해, 찾은 윤곽에서 그 턱과 가로로 절반 넘게 겹치는 가로 변까지의 세로 거리(가장 가까운 것).
fn ledge_error(roi: &Polygon, (xa, xb, y): (f64, f64, f64)) -> f64 {
    let n = roi.pts.len();
    let mut best = f64::INFINITY;
    for i in 0..n {
        let (p, q) = (roi.pts[i], roi.pts[(i + 1) % n]);
        let (dx, dy) = ((q.x - p.x).abs(), (q.y - p.y).abs());
        if dy > dx || dx < 1.0 {
            continue;
        }
        let (lo, hi) = (p.x.min(q.x).max(xa), p.x.max(q.x).min(xb));
        if hi - lo < 0.5 * (xb - xa) {
            continue;
        }
        let xm = (lo + hi) / 2.0;
        let ym = p.y + (q.y - p.y) * (xm - p.x) / (q.x - p.x);
        best = best.min((ym - y).abs());
    }
    best
}

fn outcome(job: &Job, draw: Option<&str>) -> Outcome {
    let s = generate(&job.spec).expect("합성 이미지를 만들 수 있어야 한다");
    let roi = detect_cu_roi(&s.gray8, &CuRoiParams::default());
    let mask = roi
        .outline
        .rasterize(s.gray8.w, s.gray8.h)
        .expect("윤곽을 칠할 수 있어야 한다");
    let (mut tp, mut fp, mut cu) = (0usize, 0usize, 0usize);
    for (&r, &t) in mask.data.iter().zip(&s.truth.cu_mask.data) {
        cu += usize::from(t != 0);
        if r != 0 {
            if t != 0 {
                tp += 1;
            } else {
                fp += 1;
            }
        }
    }
    let ledges = truth_ledges(&s.truth.cu_outline);
    let step_err = ledges
        .iter()
        .map(|&l| ledge_error(&roi.outline, l))
        .collect();
    let bond = detect_bond_in_roi(&s.gray8, &roi.outline);
    let truth_roi = Polygon::from_xy(&s.truth.cu_outline);
    let bond_truth_roi = detect_bond_in_roi(&s.gray8, &truth_roi);
    // 선이 턱에서 떨어진 거리: 턱의 가운데 x에서 잰다.
    let ledge_gap = |line: Option<LineY>| {
        let l = line?;
        ledges
            .iter()
            .map(|&(xa, xb, y)| (l.y_at((xa + xb) / 2.0) - y).abs())
            .min_by(f64::total_cmp)
    };
    let o = Outcome {
        name: job.name.clone(),
        shape: job.shape,
        preset: job.preset,
        look: job.look,
        precision: tp as f64 / (tp + fp).max(1) as f64,
        recall: tp as f64 / cu.max(1) as f64,
        step_err,
        err: line_error(&s, bond.line),
        err_truth_roi: line_error(&s, bond_truth_roi.line),
        ledge_gap: ledge_gap(bond.line),
        ledge_gap_truth_roi: ledge_gap(bond_truth_roi.line),
        roi,
        bond,
        bond_truth_roi,
    };
    if let Some(dir) = draw {
        write_overlay(dir, &s, &o);
    }
    o
}

/// 여러 영상을 스레드로 나눠 돌린다. 결과는 입력 순서대로 돌려준다.
fn run_all(jobs: &[Job], draw: Option<&str>) -> Vec<Outcome> {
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
                        .map(|(i, job)| (i, outcome(job, draw)))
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

fn summary(o: &Outcome) -> String {
    format!(
        "{}: ROI {:?} 정밀도 {:.4} 재현율 {:.4} 꼭짓점 {} 계단 오차 {:.1?} {:?} / 접합선 {:?} 오차 {:.1?} (답 윤곽: {:?} 오차 {:.1?})",
        o.name,
        o.roi.status,
        o.precision,
        o.recall,
        o.roi.outline.len(),
        o.step_err,
        o.roi.reasons,
        o.bond.status,
        o.err,
        o.bond_truth_roi.status,
        o.err_truth_roi,
    )
}

/// 겹친 그림을 쓴다: 답의 윤곽은 빨강, 찾은 윤곽은 초록(꼭짓점은 흰 점), 답의 접합선은 파랑,
/// 찾은 선은 자홍(자동)·노랑(후보).
fn write_overlay(dir: &str, s: &SynthImage, o: &Outcome) {
    let gray: &Gray8 = &s.gray8;
    let (w, h) = (gray.w, gray.h);
    let mut rgb: Vec<u8> = gray.data.iter().flat_map(|&v| [v, v, v]).collect();
    let mut dot = |x: f64, y: f64, c: [u8; 3]| {
        if x >= 0.0 && y >= 0.0 && (x as usize) < w && (y as usize) < h {
            let k = (y as usize * w + x as usize) * 3;
            rgb[k..k + 3].copy_from_slice(&c);
        }
    };
    let mut seg = |a: Pt, b: Pt, c: [u8; 3]| {
        let n = (a.dist(b).ceil() as usize).clamp(1, 100_000);
        for i in 0..=n {
            let t = i as f64 / n as f64;
            dot(a.x + t * (b.x - a.x), a.y + t * (b.y - a.y), c);
        }
    };
    let truth: Vec<Pt> = s
        .truth
        .cu_outline
        .iter()
        .map(|p| Pt::new(p.0, p.1))
        .collect();
    for i in 0..truth.len() {
        seg(truth[i], truth[(i + 1) % truth.len()], [255, 0, 0]);
    }
    let pts = &o.roi.outline.pts;
    for i in 0..pts.len() {
        seg(pts[i], pts[(i + 1) % pts.len()], [0, 255, 0]);
    }
    let (xa, xb) = o
        .roi
        .outline
        .bbox()
        .map_or((0.0, w as f64), |b| (b.x0, b.x1));
    if let Some(t) = s.truth.bond_line {
        seg(
            Pt::new(xa, t.y_at(xa)),
            Pt::new(xb, t.y_at(xb)),
            [60, 120, 255],
        );
    }
    if let Some(l) = o.bond.line {
        let color = if o.bond.status == OutlineStatus::Auto {
            [255, 0, 255]
        } else {
            [255, 220, 0]
        };
        seg(Pt::new(xa, l.y_at(xa)), Pt::new(xb, l.y_at(xb)), color);
    }
    for p in pts {
        for dy in -2..=2 {
            for dx in -2..=2 {
                dot(p.x + f64::from(dx), p.y + f64::from(dy), [255, 255, 255]);
            }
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

/// 값들의 중앙값(비어 있으면 NaN).
fn median(values: &mut [f64]) -> f64 {
    if values.is_empty() {
        return f64::NAN;
    }
    values.sort_by(f64::total_cmp);
    values[values.len() / 2]
}

/// 기준 영상 108장의 결과. 여러 시험이 함께 쓰므로 한 번만 계산한다.
fn results() -> &'static [Outcome] {
    static ALL: std::sync::OnceLock<Vec<Outcome>> = std::sync::OnceLock::new();
    ALL.get_or_init(|| run_all(&grid(), None))
}

/// 결과 하나에서 상태를 고르는 함수(찾은 ROI의 접합선, 답의 윤곽의 접합선 등).
type StatusOf = fn(&Outcome) -> OutlineStatus;

fn count(rows: &[&Outcome], status: StatusOf, want: OutlineStatus) -> usize {
    rows.iter().filter(|o| status(o) == want).count()
}

/// ROI: 네 모양 모두 Cu가 아닌 곳을 넣지 않고, 깨끗한·보통 영상에서는 꼭짓점이 적은 곧은 변 다각형으로 턱까지 따라간다.
#[test]
fn roi_is_a_straight_sided_polygon_that_follows_the_ledges() {
    let mut bad = Vec::new();
    for o in results() {
        let mut ok = o.roi.status != OutlineStatus::NotFound && o.precision >= 0.98;
        if o.preset == Preset::Degraded {
            // 열화가 심한 영상은 Cu를 많이 놓쳤으면 "확인 필요"여야 한다.
            ok &= o.recall >= 0.8 || o.roi.status == OutlineStatus::NeedsConfirm;
        } else {
            // 사람이 볼 필요 없이 통과하고(T자·십자형의 계단은 파인 곳이 아니다), 꼭짓점이 모양의 모서리 수
            // (직사각형·사다리꼴 4, T자 8, 십자형 12)에서 크게 늘지 않고, 턱을 놓치지 않는다.
            let corners = match o.shape {
                Shape::CrossJoint => 12,
                Shape::TPad => 8,
                Shape::RectPad | Shape::TrapezoidPad => 4,
            };
            ok &= o.roi.status == OutlineStatus::Auto
                && o.recall >= 0.85
                && o.roi.outline.len() <= corners + 12
                && o.step_err.iter().all(|&e| e <= 10.0);
        }
        if !ok {
            bad.push(summary(o));
        }
    }
    assert!(bad.is_empty(), "기준에 못 미친 영상:\n{}", bad.join("\n"));
}

/// 십자 접합: 접합선은 가운데 넓은 띠 안에서 찾는다. pad와 stem 사이의 턱을 접합선으로 내지 않는다.
#[test]
fn cross_joint_bond_line_is_inside_the_wide_band() {
    let cross: Vec<&Outcome> = results()
        .iter()
        .filter(|o| o.shape == Shape::CrossJoint)
        .collect();
    let mut bad = Vec::new();
    for o in &cross {
        // 답의 윤곽으로는 늘 선(자동이든 후보든)을 내고, 그 선은 턱이 아니다(턱에서 20화소 넘게 떨어져 있다).
        let mut ok = o.bond_truth_roi.status != OutlineStatus::NotFound
            && o.ledge_gap_truth_roi.is_some_and(|g| g > LEDGE_MISS_PX);
        // 자동으로 낸 선은 맞아야 한다.
        for (det, err) in [(&o.bond, o.err), (&o.bond_truth_roi, o.err_truth_roi)] {
            ok &= det.status != OutlineStatus::Auto || err.is_some_and(|e| e <= 2.0);
        }
        if o.preset != Preset::Degraded {
            // 찾은 ROI로도 선을 내고 그 선은 턱이 아니다.
            ok &= o.bond.status != OutlineStatus::NotFound
                && o.ledge_gap.is_some_and(|g| g > LEDGE_MISS_PX);
            // 가로 쌍정이 촘촘하지 않으면(equiaxed·columnar) 후보든 자동이든 2.5화소 안이다.
            if o.look != Look::Nanotwin {
                ok &= o.err.is_some_and(|e| e <= 2.5) && o.err_truth_roi.is_some_and(|e| e <= 2.5);
            }
        }
        if !ok {
            bad.push(summary(o));
        }
    }
    assert!(bad.is_empty(), "기준에 못 미친 영상:\n{}", bad.join("\n"));
    // 자동으로 끝나는 영상이 어느 정도는 있어야 한다(가로 경계가 뚜렷한 columnar가 대부분이다).
    let auto = count(&cross, |o| o.bond.status, OutlineStatus::Auto);
    let auto_truth = count(&cross, |o| o.bond_truth_roi.status, OutlineStatus::Auto);
    assert!(
        auto >= 6 && auto_truth >= 8,
        "십자 접합 {}장 가운데 자동이 {auto}장(답의 윤곽으로는 {auto_truth}장)뿐이다",
        cross.len()
    );
}

/// 단독 모양에는 접합선이 없다. 직사각형·사다리꼴에서는 자동으로 선을 내지 않고 후보도 드물다.
/// T자는 턱의 높이를 후보로 내는 것까지는 받는다(모양만으로는 "폭이 다른 두 pad"와 구별하지 못한다).
#[test]
fn single_shapes_do_not_get_an_auto_line() {
    let of = |shapes: &[Shape]| -> Vec<&Outcome> {
        results()
            .iter()
            .filter(|o| shapes.contains(&o.shape))
            .collect()
    };
    let plain = of(&[Shape::RectPad, Shape::TrapezoidPad]);
    let t = of(&[Shape::TPad]);
    let sources: [(&str, StatusOf); 2] = [
        ("찾은 ROI", |o| o.bond.status),
        ("답의 윤곽", |o| o.bond_truth_roi.status),
    ];
    for (name, status) in sources {
        let auto = count(&plain, status, OutlineStatus::Auto);
        assert_eq!(
            auto, 0,
            "{name}: 직사각형·사다리꼴에서 자동으로 낸 선 {auto}개"
        );
        let candidates = count(&plain, status, OutlineStatus::NeedsConfirm);
        assert!(
            candidates * 5 <= plain.len(),
            "{name}: 직사각형·사다리꼴 {}장 가운데 후보가 {candidates}장",
            plain.len()
        );
        // T자: 가로 경계가 우연히 턱의 높이에 늘어서면 자동이 될 수 있다(알려진 한계). 드물어야 한다.
        let auto = count(&t, status, OutlineStatus::Auto);
        assert!(
            auto * 20 <= t.len(),
            "{name}: T자 {}장 가운데 자동이 {auto}장",
            t.len()
        );
    }
}

/// 같은 영상이면 늘 같은 결과다(스레드로 나눠 돌린 결과와 한 장씩 돌린 결과가 같다).
#[test]
fn result_is_deterministic() {
    for (i, job) in grid().iter().enumerate().step_by(31) {
        let s = generate(&job.spec).expect("합성 이미지를 만들 수 있어야 한다");
        let roi = detect_cu_roi(&s.gray8, &CuRoiParams::default());
        let bond = detect_bond_in_roi(&s.gray8, &roi.outline);
        assert_eq!(roi, results()[i].roi, "{}", job.name);
        assert_eq!(bond, results()[i].bond, "{}", job.name);
    }
}

/// 개발용: 모양별 결과 표를 찍는다. `SHAPES_OUT=<폴더>`를 주면 겹친 그림도 쓴다.
/// `cargo test --release -p pg_pad --test shapes eval_table -- --ignored --nocapture`
#[test]
#[ignore]
fn eval_table() {
    let dir = std::env::var("SHAPES_OUT").ok();
    if let Some(d) = &dir {
        std::fs::create_dir_all(d).expect("폴더를 만들 수 있어야 한다");
    }
    let results = run_all(&grid(), dir.as_deref());
    println!(
        "| 모양 | 묶음 | 장 | ROI 자동 | 정밀도 최소 | 재현율 최소 | 재현율 중앙 | 꼭짓점 중앙(최소~최대) | 계단 오차 중앙/최대 | 계단 놓침 | 접합선 자동/후보/없음 | 2화소 안 | 최대 오차 | (답 윤곽) 자동/후보/없음 | 2화소 안 |"
    );
    println!("|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|");
    for shape in Shape::all() {
        let of_shape: Vec<&Outcome> = results.iter().filter(|o| o.shape == shape).collect();
        let mut groups: Vec<(String, Vec<&Outcome>)> = vec![("전체".to_string(), of_shape.clone())];
        for preset in Preset::all() {
            groups.push((
                preset.name().to_string(),
                of_shape
                    .iter()
                    .copied()
                    .filter(|o| o.preset == preset)
                    .collect(),
            ));
        }
        for look in Look::all() {
            groups.push((
                look.name().to_string(),
                of_shape
                    .iter()
                    .copied()
                    .filter(|o| o.look == look)
                    .collect(),
            ));
        }
        for (title, rows) in &groups {
            let min = |f: fn(&Outcome) -> f64| rows.iter().map(|o| f(o)).fold(1.0, f64::min);
            let mut recalls: Vec<f64> = rows.iter().map(|o| o.recall).collect();
            let mut verts: Vec<f64> = rows.iter().map(|o| o.roi.outline.len() as f64).collect();
            let (vmin, vmax) = (
                verts.iter().copied().fold(f64::INFINITY, f64::min),
                verts.iter().copied().fold(0.0, f64::max),
            );
            let mut steps: Vec<f64> = rows
                .iter()
                .flat_map(|o| o.step_err.iter().copied())
                .filter(|&e| e <= LEDGE_MISS_PX)
                .collect();
            let missed = rows
                .iter()
                .flat_map(|o| o.step_err.iter())
                .filter(|&&e| e > LEDGE_MISS_PX)
                .count();
            let step_max = steps.iter().copied().fold(f64::NAN, f64::max);
            let n = |pick: StatusOf, s: OutlineStatus| rows.iter().filter(|o| pick(o) == s).count();
            let roi_auto = n(|o| o.roi.status, OutlineStatus::Auto);
            let within = rows
                .iter()
                .filter(|o| o.err.is_some_and(|e| e <= 2.0))
                .count();
            let within_truth = rows
                .iter()
                .filter(|o| o.err_truth_roi.is_some_and(|e| e <= 2.0))
                .count();
            let worst = rows.iter().filter_map(|o| o.err).fold(f64::NAN, f64::max);
            println!(
                "| {} | {title} | {} | {roi_auto} | {:.4} | {:.4} | {:.4} | {:.0} ({vmin:.0}~{vmax:.0}) | {:.1}/{step_max:.1} | {missed} | {}/{}/{} | {within} | {worst:.1} | {}/{}/{} | {within_truth} |",
                shape.name(),
                rows.len(),
                min(|o| o.precision),
                min(|o| o.recall),
                median(&mut recalls),
                median(&mut verts),
                median(&mut steps),
                n(|o| o.bond.status, OutlineStatus::Auto),
                n(|o| o.bond.status, OutlineStatus::NeedsConfirm),
                n(|o| o.bond.status, OutlineStatus::NotFound),
                n(|o| o.bond_truth_roi.status, OutlineStatus::Auto),
                n(|o| o.bond_truth_roi.status, OutlineStatus::NeedsConfirm),
                n(|o| o.bond_truth_roi.status, OutlineStatus::NotFound),
            );
        }
    }
    for o in &results {
        println!("    {}", summary(o));
    }
}
