//! 계면 void 검출과 IVL 평가 표(합성 십자 접합, CASE 1).
//!
//! 실행: `cargo run -p pg_eval --release --example ivl_eval -- [--seeds 1-4] [--rows]`
//!
//! 합성 생성기의 접합면 void(`SynthSpec::interface_voids`, 렌즈 모양, 절반은 밝은 테)를 넣은
//! 십자 접합(`SynthSpec::cross_joint`, 1536x1024)에서 두 경우를 잰다.
//! - `답 접합선`: 답의 윤곽·접합선을 `pg_pad::detect_bond_voids`에 주고, 겹침 구간은 답의 위아래 pad 마스크로 정한다.
//! - `프로그램 접합선`: `pg_pad::detect_pad`가 찾은 윤곽·접합선으로 void를 찾고, 겹침 구간도 그 윤곽·접합선으로 정한다.
//!
//! 지표
//! - void 재현율: 답 계면 void(답 마스크의 8-이웃 덩어리) 가운데 찾은 계면 void(확정이고 `touches_interface`)와
//!   화소가 겹친 것의 비율. 헛것: 답 계면 void와 겹치지 않는 찾은 계면 void 수.
//! - IVL 차이: 답 IVL(답 마스크를 확정 void로 놓고 답 접합선·답 pad 마스크로 `bond_metrics_with_voids`)과
//!   프로그램 IVL의 차이(%p).
//! - 오탐: 접합면 void를 넣지 않은 같은 영상에서 프로그램 IVL(답은 0 %).
//!
//! - `세션 순서 접합선`: 세션과 같은 순서(Cu 자동 ROI → `detect_bond_in_roi` → 못 찾으면 `detect_pad`의 선)로
//!   고른 선과 Cu 자동 ROI로 void를 찾는다. 선의 출처, 답 접합선과의 높이 차도 센다.
//!
//! 알고리즘은 바꾸지 않고 재기만 한다.

use pg_img::geom::{LineY, Polygon};
use pg_img::{Gray8, Labels, Mask};
use pg_measure::{
    BondLine, DEFAULT_MIN_BRIDGE_NM, Scale, VoidGrade, bond_metrics_with_voids,
    min_bridge_width_nm, void_blobs,
};
use pg_pad::{BondVoidParams, detect_bond_voids, void_grade};
use pg_synth::{InterfaceVoidSpec, Look, Preset, SynthImage, SynthSpec, Truth, generate};

/// 0이 아닌 화소의 덩어리(8-이웃)에 1부터 번호를 준다. 돌려주는 것: (번호 지도, 덩어리 수).
fn components(mask: &[bool], w: usize, h: usize) -> (Vec<u32>, usize) {
    let mut lab = vec![0u32; mask.len()];
    let mut n = 0usize;
    let mut stack = Vec::new();
    for start in 0..mask.len() {
        if !mask[start] || lab[start] != 0 {
            continue;
        }
        n += 1;
        lab[start] = n as u32;
        stack.push(start);
        while let Some(i) = stack.pop() {
            let (x, y) = (i % w, i / w);
            for ny in y.saturating_sub(1)..=(y + 1).min(h - 1) {
                for nx in x.saturating_sub(1)..=(x + 1).min(w - 1) {
                    let j = ny * w + nx;
                    if mask[j] && lab[j] == 0 {
                        lab[j] = n as u32;
                        stack.push(j);
                    }
                }
            }
        }
    }
    (lab, n)
}

/// IVL을 내는 데 쓰는 것: 번호 지도(겹침 구간만 쓰므로 pad 안이면 아무 번호나), 위아래 pad 마스크, 접합선.
struct Geometry {
    labels: Labels,
    upper: Mask,
    lower: Mask,
    line: LineY,
    roi: Polygon,
}

fn bond_line(l: &LineY) -> BondLine {
    BondLine {
        y0: l.y0,
        slope: l.slope,
    }
}

/// 등급 지도로 IVL(0~1)을 낸다.
fn ivl(g: &Geometry, grades: &Gray8, scale: &Scale, px_w: f64) -> Option<f64> {
    let m = bond_metrics_with_voids(
        &g.labels,
        &g.upper,
        &g.lower,
        None,
        Some(grades),
        &bond_line(&g.line),
        scale,
        min_bridge_width_nm(DEFAULT_MIN_BRIDGE_NM, px_w),
    )
    .ok()?;
    m.ivl
}

fn truth_geometry(t: &Truth) -> Option<Geometry> {
    let l = t.bond_line?;
    Some(Geometry {
        labels: t.labels.clone(),
        upper: t.upper_mask.clone()?,
        lower: t.lower_mask.clone()?,
        line: LineY::new(l.y0, l.slope),
        roi: Polygon::from_xy(&t.cu_outline),
    })
}

/// 프로그램이 찾은 윤곽·접합선. 접합 쌍으로 못 찾으면 `None`.
fn program_geometry(s: &SynthImage) -> Option<Geometry> {
    let det = pg_pad::detect_pad(&s.gray8, &pg_pad::PadParams::default(), None);
    if det.kind != pg_pad::PadKind::Bonded || det.outline_status == pg_pad::OutlineStatus::NotFound
    {
        return None;
    }
    let line = det.bond.best_line()?;
    let r = pg_pad::regions(&det.outline, Some(&line), s.gray8.w, s.gray8.h).ok()?;
    let labels = Labels::from_vec(
        r.all.w,
        r.all.h,
        r.all.data.iter().map(|&v| u32::from(v != 0)).collect(),
    )
    .ok()?;
    Some(Geometry {
        labels,
        upper: r.top?,
        lower: r.bottom?,
        line,
        roi: det.outline,
    })
}

/// 세션 순서의 접합선 찾기 결과: Cu 자동 ROI → ROI 안 접합선(`detect_bond_in_roi`) → 못 찾으면 `detect_pad`의 선.
/// 사용자 선은 없다고 본다(`pg_session::image::choose_bond`와 같은 순서).
struct SessionLine {
    geo: Option<Geometry>,
    /// 0 = ROI 자동, 1 = ROI 후보, 2 = detect_pad의 선, 3 = 못 찾음.
    origin: usize,
    /// Cu 자동 ROI의 상태와 구조물 수.
    cu: (pg_pad::OutlineStatus, usize),
}

fn session_geometry(s: &SynthImage) -> SessionLine {
    let (w, h) = (s.gray8.w, s.gray8.h);
    let cu = pg_pad::detect_cu_roi(&s.gray8, &pg_pad::CuRoiParams::default());
    let rb = pg_pad::detect_bond_in_roi(&s.gray8, &cu.outline);
    let (line, origin) = match (rb.line, rb.status) {
        (Some(l), pg_pad::OutlineStatus::Auto) => (Some(l), 0),
        (Some(l), pg_pad::OutlineStatus::NeedsConfirm) => (Some(l), 1),
        _ => {
            let det = pg_pad::detect_pad(
                &s.gray8,
                &pg_pad::PadParams::default(),
                Some(pg_pad::PadKind::Bonded),
            );
            (det.bond.best_line(), 2)
        }
    };
    let Some(line) = line else {
        return SessionLine {
            geo: None,
            origin: 3,
            cu: (cu.status, cu.structure_count),
        };
    };
    let geo = pg_pad::regions(&cu.outline, Some(&line), w, h)
        .ok()
        .and_then(|r| {
            let labels = Labels::from_vec(
                r.all.w,
                r.all.h,
                r.all.data.iter().map(|&v| u32::from(v != 0)).collect(),
            )
            .ok()?;
            Some(Geometry {
                labels,
                upper: r.top?,
                lower: r.bottom?,
                line,
                roi: cu.outline.clone(),
            })
        });
    SessionLine {
        geo,
        origin,
        cu: (cu.status, cu.structure_count),
    }
}

/// 답 접합선과 찾은 선의 높이 차(화소): 답 pad 윤곽이 걸친 열 전체에서의 최대 |차|.
fn line_error(truth: &Geometry, found: &LineY) -> f64 {
    let xs: Vec<f64> = truth.roi.pts.iter().map(|p| p.x).collect();
    let (a, b) = (
        xs.iter().copied().fold(f64::INFINITY, f64::min),
        xs.iter().copied().fold(f64::NEG_INFINITY, f64::max),
    );
    [a, b]
        .iter()
        .map(|&x| (truth.line.y_at(x) - found.y_at(x)).abs())
        .fold(0.0, f64::max)
}

/// 세션 순서 선을 "맞음"으로 보는 답과의 높이 차(화소). 계면 void 두께(2.5~5화소)의 절반 남짓이라
/// 이 안이면 선이 void를 지난다.
const LINE_OK_PX: f64 = 3.0;

#[derive(Debug, Default, Clone, Copy)]
struct VoidScore {
    truth: usize,
    hit: usize,
    found: usize,
    false_found: usize,
    pores_found: usize,
}

impl VoidScore {
    fn add(&mut self, o: &VoidScore) {
        self.truth += o.truth;
        self.hit += o.hit;
        self.found += o.found;
        self.false_found += o.false_found;
        self.pores_found += o.pores_found;
    }
}

/// 찾은 계면 void를 답 계면 void 마스크와 견준다.
fn score_voids(grades: &Gray8, truth: &Mask, g: &Geometry, scale: &Scale) -> VoidScore {
    let (w, h) = (grades.w, grades.h);
    let t: Vec<bool> = truth.data.iter().map(|&v| v != 0).collect();
    let (tl, tn) = components(&t, w, h);
    let mut s = VoidScore {
        truth: tn,
        ..VoidScore::default()
    };
    let mut t_hit = vec![false; tn + 1];
    let blobs = void_blobs(grades, &bond_line(&g.line), scale).unwrap_or_default();
    for b in blobs.iter().filter(|b| b.grade == VoidGrade::Confirmed) {
        if !b.touches_interface() {
            s.pores_found += 1;
            continue;
        }
        s.found += 1;
        let mut any = false;
        for y in b.y_min..=b.y_max.min(h - 1) {
            for x in b.x_min..=b.x_max.min(w - 1) {
                let i = y * w + x;
                if grades.data[i] == void_grade::CONFIRMED && tl[i] != 0 {
                    t_hit[tl[i] as usize] = true;
                    any = true;
                }
            }
        }
        if !any {
            s.false_found += 1;
        }
    }
    s.hit = t_hit.iter().filter(|&&v| v).count();

    s
}

/// 답 마스크를 확정 void로 놓은 등급 지도(나머지는 '아님').
fn truth_grades(mask: &Mask) -> Gray8 {
    let mut g = Gray8::filled(mask.w, mask.h, void_grade::NONE);
    for (o, &m) in g.data.iter_mut().zip(&mask.data) {
        if m != 0 {
            *o = void_grade::CONFIRMED;
        }
    }
    g
}

fn spec_of(preset: Preset, look: Look, seed: u64, voids: bool) -> SynthSpec {
    let mut s = SynthSpec::cross_joint(preset, look, seed, 1536, 1024);
    if voids {
        let px = s.px_nm;
        // 폭 6~25화소, 두께 2.5~5화소(4 nm/px면 24~100 nm, 10~20 nm).
        s.interface_voids = Some(InterfaceVoidSpec {
            count: (3, 6),
            width_nm: (6.0 * px, 25.0 * px),
            thickness_nm: (2.5 * px, 5.0 * px),
            ..InterfaceVoidSpec::default()
        });
    }
    s
}

/// IVL 차이 모음(%p).
#[derive(Debug, Default, Clone)]
struct Diffs {
    v: Vec<f64>,
    missing: usize,
}

impl Diffs {
    fn push(&mut self, d: Option<f64>) {
        match d {
            Some(d) => self.v.push(d),
            None => self.missing += 1,
        }
    }
    fn mean_abs(&self) -> f64 {
        if self.v.is_empty() {
            return f64::NAN;
        }
        self.v.iter().map(|d| d.abs()).sum::<f64>() / self.v.len() as f64
    }
    fn mean(&self) -> f64 {
        if self.v.is_empty() {
            return f64::NAN;
        }
        self.v.iter().sum::<f64>() / self.v.len() as f64
    }
    fn max_abs(&self) -> f64 {
        self.v.iter().fold(f64::NAN, |m, d| m.max(d.abs()))
    }
}

#[derive(Debug, Default, Clone)]
struct Row {
    tag: String,
    images: usize,
    v_truth: VoidScore,
    v_prog: VoidScore,
    d_truth: Diffs,
    d_prog: Diffs,
    ivl_true_sum: f64,
    fp_truth: Diffs,
    fp_prog: Diffs,
    /// 세션 순서 접합선(Cu 자동 ROI → ROI 안 접합선 → detect_pad).
    v_sess: VoidScore,
    d_sess: Diffs,
    fp_sess: Diffs,
    /// 세션 순서 선의 답과의 높이 차(화소, 양 끝 열의 최대).
    line_err: Vec<f64>,
    /// 선의 출처별 장수: ROI 자동, ROI 후보, detect_pad, 못 찾음.
    origin: [usize; 4],
    /// ROI 자동인데 선이 답에서 `LINE_OK_PX` 넘게 벗어난 장수.
    auto_bad: usize,
}

impl Row {
    fn merge(&mut self, o: &Row) {
        self.images += o.images;
        self.v_truth.add(&o.v_truth);
        self.v_prog.add(&o.v_prog);
        self.d_truth.v.extend(&o.d_truth.v);
        self.d_truth.missing += o.d_truth.missing;
        self.d_prog.v.extend(&o.d_prog.v);
        self.d_prog.missing += o.d_prog.missing;
        self.ivl_true_sum += o.ivl_true_sum;
        self.fp_truth.v.extend(&o.fp_truth.v);
        self.fp_truth.missing += o.fp_truth.missing;
        self.fp_prog.v.extend(&o.fp_prog.v);
        self.fp_prog.missing += o.fp_prog.missing;
        self.v_sess.add(&o.v_sess);
        self.d_sess.v.extend(&o.d_sess.v);
        self.d_sess.missing += o.d_sess.missing;
        self.fp_sess.v.extend(&o.fp_sess.v);
        self.fp_sess.missing += o.fp_sess.missing;
        self.line_err.extend(&o.line_err);
        for (a, b) in self.origin.iter_mut().zip(o.origin) {
            *a += b;
        }
        self.auto_bad += o.auto_bad;
    }
}

fn pct(a: usize, b: usize) -> String {
    if b == 0 {
        "-".into()
    } else {
        format!("{:.0}", 100.0 * a as f64 / b as f64)
    }
}

fn f2(v: f64) -> String {
    if v.is_finite() {
        format!("{v:.2}")
    } else {
        "-".into()
    }
}

fn one(preset: Preset, look: Look, seed: u64, rows: bool) -> Row {
    let params = BondVoidParams::default();
    let mut r = Row {
        tag: format!("{} {} s{seed}", preset.name(), look.name()),
        ..Row::default()
    };
    // 계면 void를 넣은 영상.
    let Ok(s) = generate(&spec_of(preset, look, seed, true)) else {
        eprintln!("합성 실패: {}", r.tag);
        return r;
    };
    let t = &s.truth;
    let Ok(scale) = Scale::new(t.px_w_nm, t.px_h_nm) else {
        return r;
    };
    let Some(tg) = truth_geometry(t) else {
        return r;
    };
    r.images = 1;
    let truth_ivl = ivl(
        &tg,
        &truth_grades(&t.interface_void_mask),
        &scale,
        t.px_w_nm,
    );
    r.ivl_true_sum += truth_ivl.unwrap_or(0.0);
    // 답 접합선.
    let det = detect_bond_voids(&s.gray8, &tg.roi, &tg.line, &params);
    r.v_truth = score_voids(&det.grades, &t.interface_void_mask, &tg, &scale);
    let a = ivl(&tg, &det.grades, &scale, t.px_w_nm);
    r.d_truth
        .push(a.zip(truth_ivl).map(|(a, b)| 100.0 * (a - b)));
    // 프로그램 접합선.
    let pg = program_geometry(&s);
    let b = pg.as_ref().and_then(|g| {
        let det = detect_bond_voids(&s.gray8, &g.roi, &g.line, &params);
        r.v_prog = score_voids(&det.grades, &t.interface_void_mask, g, &scale);
        ivl(g, &det.grades, &scale, t.px_w_nm)
    });
    if pg.is_none() {
        r.v_prog.truth = r.v_truth.truth;
    }
    r.d_prog
        .push(b.zip(truth_ivl).map(|(a, b)| 100.0 * (a - b)));
    // 세션 순서 접합선.
    let ss = session_geometry(&s);
    r.origin[ss.origin] += 1;
    let mut err = f64::NAN;
    let c = ss.geo.as_ref().and_then(|g| {
        err = line_error(&tg, &g.line);
        r.line_err.push(err);
        if ss.origin == 0 && err > LINE_OK_PX {
            r.auto_bad += 1;
        }
        let det = detect_bond_voids(&s.gray8, &g.roi, &g.line, &params);
        r.v_sess = score_voids(&det.grades, &t.interface_void_mask, g, &scale);
        ivl(g, &det.grades, &scale, t.px_w_nm)
    });
    if ss.geo.is_none() {
        r.v_sess.truth = r.v_truth.truth;
    }
    r.d_sess
        .push(c.zip(truth_ivl).map(|(a, b)| 100.0 * (a - b)));

    // 계면 void 없는 같은 영상: 오탐.
    if let Ok(s0) = generate(&spec_of(preset, look, seed, false)) {
        let t0 = &s0.truth;
        if let Some(tg0) = truth_geometry(t0) {
            let det = detect_bond_voids(&s0.gray8, &tg0.roi, &tg0.line, &params);
            r.fp_truth
                .push(ivl(&tg0, &det.grades, &scale, t0.px_w_nm).map(|v| 100.0 * v));
        }
        let v0 = program_geometry(&s0).and_then(|g| {
            let det = detect_bond_voids(&s0.gray8, &g.roi, &g.line, &params);
            ivl(&g, &det.grades, &scale, t0.px_w_nm)
        });
        r.fp_prog.push(v0.map(|v| 100.0 * v));
        let v0 = session_geometry(&s0).geo.and_then(|g| {
            let det = detect_bond_voids(&s0.gray8, &g.roi, &g.line, &params);
            ivl(&g, &det.grades, &scale, t0.px_w_nm)
        });
        r.fp_sess.push(v0.map(|v| 100.0 * v));
    }
    if rows {
        println!(
            "  {} | 답 IVL {:.2} % | 답선 {}/{} 헛 {} -> {} | 프로그램선 {}/{} 헛 {} -> {} | 세션선 [Cu ROI {:?}/{}] {} (답 y {:.0}, 찾은 y {:.0}) 차 {:.1}px {}/{} 헛 {} -> {} | 오탐 {} / {} / {}",
            r.tag,
            100.0 * truth_ivl.unwrap_or(f64::NAN),
            r.v_truth.hit,
            r.v_truth.truth,
            r.v_truth.false_found,
            a.map_or("-".into(), |v| format!("{:.2}", 100.0 * v)),
            r.v_prog.hit,
            r.v_prog.truth,
            r.v_prog.false_found,
            b.map_or("-".into(), |v| format!("{:.2}", 100.0 * v)),
            ss.cu.0,
            ss.cu.1,
            ["ROI자동", "ROI후보", "pad선", "없음"][ss.origin],
            tg.line.y_at(s.gray8.w as f64 / 2.0),
            ss.geo
                .as_ref()
                .map_or(f64::NAN, |g| g.line.y_at(s.gray8.w as f64 / 2.0)),
            err,
            r.v_sess.hit,
            r.v_sess.truth,
            r.v_sess.false_found,
            c.map_or("-".into(), |v| format!("{:.2}", 100.0 * v)),
            r.fp_truth
                .v
                .first()
                .map_or("-".into(), |v| format!("{v:.2}")),
            r.fp_prog
                .v
                .first()
                .map_or("-".into(), |v| format!("{v:.2}")),
            r.fp_sess
                .v
                .first()
                .map_or("-".into(), |v| format!("{v:.2}")),
        );
    }
    r
}

fn parse_args() -> (Vec<u64>, bool) {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let mut seeds: Vec<u64> = (1..=4).collect();
    let mut rows = false;
    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--rows" => rows = true,
            "--seeds" => {
                if let Some(v) = args.get(i + 1) {
                    let (a, b) = v.split_once('-').unwrap_or((v, v));
                    if let (Ok(a), Ok(b)) = (a.parse::<u64>(), b.parse::<u64>()) {
                        seeds = (a..=b.max(a)).collect();
                    }
                    i += 1;
                }
            }
            other => eprintln!("모르는 옵션: {other}"),
        }
        i += 1;
    }
    (seeds, rows)
}

fn print_row(r: &Row) {
    println!(
        "| {} | {} | {:.2} | {} ({}/{}) | {} | {} | {} | {} ({}/{}) | {} | {} | {} | {} | {} |",
        r.tag,
        r.images,
        100.0 * r.ivl_true_sum / r.images.max(1) as f64,
        pct(r.v_truth.hit, r.v_truth.truth),
        r.v_truth.hit,
        r.v_truth.truth,
        r.v_truth.false_found,
        f2(r.d_truth.mean_abs()),
        f2(r.d_truth.max_abs()),
        pct(r.v_prog.hit, r.v_prog.truth),
        r.v_prog.hit,
        r.v_prog.truth,
        r.v_prog.false_found,
        f2(r.d_prog.mean_abs()),
        f2(r.d_prog.max_abs()),
        format_args!("{} / {}", f2(r.fp_truth.mean()), f2(r.fp_truth.max_abs())),
        format_args!(
            "{} / {}{}",
            f2(r.fp_prog.mean()),
            f2(r.fp_prog.max_abs()),
            if r.d_prog.missing + r.fp_prog.missing > 0 {
                format!(" (못 찾음 {})", r.d_prog.missing + r.fp_prog.missing)
            } else {
                String::new()
            }
        ),
    );
}

fn main() {
    let (seeds, rows) = parse_args();
    println!(
        "씨앗 {seeds:?}, 십자 접합 CASE 1, 1536x1024, 계면 void 3~6개(폭 6~25화소, 두께 2.5~5화소, 절반 밝은 테)"
    );
    let looks = [Look::Equiaxed, Look::Columnar, Look::Nanotwin];
    let mut table: Vec<Row> = Vec::new();
    let mut total = Row {
        tag: "전체".into(),
        ..Row::default()
    };
    for preset in Preset::all() {
        let mut by_preset = Row {
            tag: format!("{} 전체", preset.name()),
            ..Row::default()
        };
        for look in looks {
            let mut row = Row {
                tag: format!("{} {}", preset.name(), look.name()),
                ..Row::default()
            };
            for &seed in &seeds {
                let r = one(preset, look, seed, rows);
                row.merge(&r);
            }
            by_preset.merge(&row);
            table.push(row);
        }
        total.merge(&by_preset);
        table.push(by_preset);
    }
    table.push(total);
    println!(
        "\n| 조건 | 장수 | 답 IVL 평균 % | 답선 void 재현율 % (맞음/답) | 답선 헛것 | 답선 |IVL 차| 평균 %p | 답선 최대 %p | 프로그램선 재현율 % | 프로그램선 헛것 | 프로그램선 |IVL 차| 평균 %p | 프로그램선 최대 %p | 오탐 IVL 답선 평균/최대 % | 오탐 IVL 프로그램선 평균/최대 % |"
    );
    println!("|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|");
    for r in &table {
        print_row(r);
    }
    println!(
        "
세션 순서 접합선(Cu 자동 ROI → ROI 안 접합선 → detect_pad). 선 맞음 = 양 끝 열에서 답과 {LINE_OK_PX} 화소 안."
    );
    println!(
        "| 조건 | ROI자동/ROI후보/pad선/없음 | 자동인데 틀림 | 선 맞음 % | 선 차 중앙값 px | void 재현율 % (맞음/답) | 헛것 | |IVL 차| 평균 %p | 최대 %p | 오탐 IVL 평균/최대 % |"
    );
    println!("|---|---|---|---|---|---|---|---|---|---|");
    for r in &table {
        let mut e = r.line_err.clone();
        e.sort_by(f64::total_cmp);
        let ok = r.line_err.iter().filter(|&&v| v <= LINE_OK_PX).count();
        println!(
            "| {} | {}/{}/{}/{} | {} | {} | {} | {} ({}/{}) | {} | {} | {} | {} / {} |",
            r.tag,
            r.origin[0],
            r.origin[1],
            r.origin[2],
            r.origin[3],
            r.auto_bad,
            pct(ok, r.images),
            e.get(e.len() / 2).map_or("-".into(), |v| format!("{v:.1}")),
            pct(r.v_sess.hit, r.v_sess.truth),
            r.v_sess.hit,
            r.v_sess.truth,
            r.v_sess.false_found,
            f2(r.d_sess.mean_abs()),
            f2(r.d_sess.max_abs()),
            f2(r.fp_sess.mean()),
            f2(r.fp_sess.max_abs()),
        );
    }
}
