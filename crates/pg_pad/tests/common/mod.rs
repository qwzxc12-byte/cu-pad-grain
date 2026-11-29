//! 시험과 예제가 함께 쓰는 도구: 합성 이미지 변형 목록과, 찾은 결과를 답과 견주는 계산.
#![allow(dead_code)]

use pg_img::Mask;
use pg_img::geom::{Polygon, Pt, Segment};
use pg_pad::{BondStatus, Confidence, OutlineStatus, PadDetection, PadKind, PadPart, Side};
use pg_synth::{
    BarrierLook, BondLineLook, BondLineSpec, Case, DielectricLine, Layout, Look, PadSide, Preset,
    SynthSpec, Truth, WallSide,
};

/// 찾은 결과와 답의 차이.
#[derive(Debug, Clone)]
pub struct Metrics {
    /// 답의 옆벽 선분 위의 점에서 찾은 윤곽까지 거리의 최댓값(화소).
    pub wall_max: f64,
    /// 그 평균.
    pub wall_mean: f64,
    /// 안으로 들이기 전의 옆벽 직선(Cu 면)과 답의 옆벽 사이 가로 거리의 최댓값(화소).
    pub raw_wall_max: f64,
    /// 답의 윗면 위의 점에서 찾은 윤곽까지 거리의 최댓값.
    pub top_max: f64,
    /// 답의 아랫면 위의 점에서 찾은 윤곽까지 거리의 최댓값.
    pub bottom_max: f64,
    /// 찾은 접합선(`bond.line`)과 답의 세로 거리의 최댓값(pad 폭 범위).
    pub bond_max: Option<f64>,
    /// 약한 후보와 답의 세로 거리의 최댓값.
    pub weak_max: Option<f64>,
    /// 윤곽 안에 든 barrier 화소 수.
    pub barrier_in: usize,
    /// 윤곽 안에 든 Cu가 아닌 화소 수(barrier 포함).
    pub non_cu_in: usize,
    /// 윤곽 밖에 남은 Cu 화소 수.
    pub cu_out: usize,
    /// Cu 화소 수.
    pub cu_total: usize,
    /// 유형을 맞혔는지.
    pub kind_ok: bool,
}

fn boundary_distance(poly: &Polygon, p: Pt) -> f64 {
    let n = poly.pts.len();
    let mut best = f64::INFINITY;
    for i in 0..n {
        let seg = Segment::new(poly.pts[i], poly.pts[(i + 1) % n]);
        best = best.min(seg.distance(p));
    }
    best
}

fn sample(a: (f64, f64), b: (f64, f64), n: usize) -> Vec<Pt> {
    (0..n)
        .map(|i| {
            let t = 0.05 + 0.9 * i as f64 / (n - 1) as f64;
            Pt::new(a.0 + t * (b.0 - a.0), a.1 + t * (b.1 - a.1))
        })
        .collect()
}

/// 찾은 결과를 답과 견준다.
pub fn evaluate(det: &PadDetection, truth: &Truth) -> Metrics {
    let (mut wall_max, mut wall_sum, mut wall_n) = (0.0f64, 0.0f64, 0usize);
    let mut raw_wall_max = 0.0f64;
    for sw in &truth.sidewalls {
        let pts = sample(sw.near, sw.far, 41);
        for p in &pts {
            let d = boundary_distance(&det.outline, *p);
            wall_max = wall_max.max(d);
            wall_sum += d;
            wall_n += 1;
        }
        let side = match sw.side {
            WallSide::Left => Side::Left,
            WallSide::Right => Side::Right,
        };
        let part = match sw.pad {
            PadSide::Single => PadPart::Single,
            PadSide::Upper => PadPart::Upper,
            PadSide::Lower => PadPart::Lower,
        };
        if let Some(wf) = det.walls.iter().find(|w| w.side == side && w.part == part) {
            for p in &pts {
                raw_wall_max = raw_wall_max.max((wf.x_at(p.y) - p.x).abs());
            }
        } else {
            raw_wall_max = f64::INFINITY;
        }
    }
    let end = |pad: PadSide, side: WallSide, near: bool| -> Option<(f64, f64)> {
        truth
            .sidewalls
            .iter()
            .find(|s| s.pad == pad && s.side == side)
            .map(|s| if near { s.near } else { s.far })
    };
    let face_err = |a: Option<(f64, f64)>, b: Option<(f64, f64)>| -> f64 {
        match (a, b) {
            (Some(a), Some(b)) => sample(a, b, 21)
                .iter()
                .map(|p| boundary_distance(&det.outline, *p))
                .fold(0.0, f64::max),
            _ => f64::NAN,
        }
    };
    let (top_max, bottom_max) = match truth.layout {
        Layout::Single => (
            face_err(
                end(PadSide::Single, WallSide::Left, true),
                end(PadSide::Single, WallSide::Right, true),
            ),
            face_err(
                end(PadSide::Single, WallSide::Left, false),
                end(PadSide::Single, WallSide::Right, false),
            ),
        ),
        Layout::Bonded => (
            face_err(
                end(PadSide::Upper, WallSide::Left, false),
                end(PadSide::Upper, WallSide::Right, false),
            ),
            face_err(
                end(PadSide::Lower, WallSide::Left, false),
                end(PadSide::Lower, WallSide::Right, false),
            ),
        ),
    };
    let x_range = {
        let xs: Vec<f64> = truth.cu_outline.iter().map(|p| p.0).collect();
        let lo = xs.iter().copied().fold(f64::INFINITY, f64::min);
        let hi = xs.iter().copied().fold(f64::NEG_INFINITY, f64::max);
        (lo, hi)
    };
    let line_err = |line: Option<pg_img::geom::LineY>| -> Option<f64> {
        let (l, t) = (line?, truth.bond_line?);
        let mut m = 0.0f64;
        for i in 0..=20 {
            let x = x_range.0 + (x_range.1 - x_range.0) * i as f64 / 20.0;
            m = m.max((l.y_at(x) - t.y_at(x)).abs());
        }
        Some(m)
    };
    let mask: Mask = det
        .outline
        .rasterize(truth.width, truth.height)
        .unwrap_or_else(|_| Mask::filled(truth.width, truth.height, 0));
    let (mut barrier_in, mut non_cu_in, mut cu_out, mut cu_total) = (0, 0, 0, 0);
    for i in 0..mask.data.len() {
        let inside = mask.data[i] != 0;
        let cu = truth.cu_mask.data[i] != 0;
        if cu {
            cu_total += 1;
            if !inside {
                cu_out += 1;
            }
        } else if inside {
            non_cu_in += 1;
            if truth.barrier_mask.data[i] != 0 {
                barrier_in += 1;
            }
        }
    }
    let kind_ok = matches!(
        (det.kind, truth.layout),
        (PadKind::Single, Layout::Single) | (PadKind::Bonded, Layout::Bonded)
    );
    Metrics {
        wall_max,
        wall_mean: wall_sum / wall_n.max(1) as f64,
        raw_wall_max,
        top_max,
        bottom_max,
        bond_max: line_err(det.bond.line),
        weak_max: line_err(det.bond.weak_candidate),
        barrier_in,
        non_cu_in,
        cu_out,
        cu_total,
        kind_ok,
    }
}

/// 표의 한 줄.
pub fn row(name: &str, det: &PadDetection, m: &Metrics) -> String {
    let kind = match (det.kind, det.kind_status) {
        (PadKind::Single, Confidence::Sure) => "단독/확실",
        (PadKind::Single, Confidence::NeedsConfirm) => "단독/확인",
        (PadKind::Bonded, Confidence::Sure) => "접합/확실",
        (PadKind::Bonded, Confidence::NeedsConfirm) => "접합/확인",
    };
    let outline = match det.outline_status {
        OutlineStatus::Auto => "자동",
        OutlineStatus::NeedsConfirm => "확인",
        OutlineStatus::NotFound => "못찾음",
    };
    let bond = match det.bond.status {
        BondStatus::Auto => "자동",
        BondStatus::NeedsConfirm => "확인",
        BondStatus::NotFound => "못찾음",
        BondStatus::NotApplicable => "-",
    };
    let opt = |v: Option<f64>| v.map_or("-".to_string(), |x| format!("{x:.2}"));
    format!(
        "| {name} | {kind}{} | {outline} | {:.2} / {:.2} | {:.2} | {:.2} | {:.2} | {bond} | {} | {} | {} | {} |",
        if m.kind_ok { "" } else { " (틀림)" },
        m.wall_max,
        m.wall_mean,
        m.raw_wall_max,
        m.top_max,
        m.bottom_max,
        opt(m.bond_max),
        opt(m.weak_max),
        m.barrier_in,
        m.non_cu_in,
    )
}

/// 표의 머리.
pub fn header() -> String {
    "| 이미지 | 유형 | 윤곽 | 옆벽 최대/평균 | Cu면 옆벽 최대 | 윗면 | 아랫면 | 접합선 | 접합선 오차 | 약한 후보 오차 | barrier 포함 | Cu 아닌 화소 포함 |\n|---|---|---|---|---|---|---|---|---|---|---|---|".to_string()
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

/// 기본 조합: 배치 x CASE x 사전 설정 x 시드.
pub fn base_grid(seeds: &[u64], w: usize, h: usize) -> Vec<(String, SynthSpec)> {
    let mut out = Vec::new();
    for layout in [Layout::Bonded, Layout::Single] {
        for case in [Case::Case1, Case::Case2] {
            for preset in Preset::all() {
                for &seed in seeds {
                    let spec = SynthSpec::preset(preset, layout, case, seed, w, h);
                    out.push((
                        format!(
                            "{} {} {} s{seed} {w}x{h}",
                            layout_name(layout),
                            case_name(case),
                            preset.name()
                        ),
                        spec,
                    ));
                }
            }
        }
    }
    out
}

/// 변형 목록. `(이름, 설정, 접합선이 보이는지)`.
pub fn variants(preset: Preset, seed: u64) -> Vec<(String, SynthSpec, bool)> {
    let (w, h) = (1536usize, 1024usize);
    let mut out: Vec<(String, SynthSpec, bool)> = Vec::new();
    let p = preset.name();
    let bonded = |seed: u64| SynthSpec::preset(preset, Layout::Bonded, Case::Case1, seed, w, h);
    let single = |seed: u64| SynthSpec::preset(preset, Layout::Single, Case::Case1, seed, w, h);
    let mut push = |name: &str, spec: SynthSpec| {
        let visible = spec.layout == Layout::Bonded && spec.dielectric.bond_line.visible;
        out.push((format!("{p} {name} s{seed}"), spec, visible));
    };

    for rot in [-2.0, -1.0, 1.0, 2.0] {
        let mut s = bonded(seed);
        s.rotation_deg = rot;
        push(&format!("접합 회전 {rot:+}도"), s);
        let mut s = single(seed);
        s.rotation_deg = rot;
        push(&format!("단독 회전 {rot:+}도"), s);
    }
    for mis in [0.0, 40.0, 320.0, -200.0] {
        let mut s = bonded(seed);
        s.misalign_nm = mis;
        push(&format!("접합 어긋남 {mis}nm"), s);
    }
    {
        let mut s = bonded(seed);
        s.upper.width_nm = 2500.0;
        push("접합 위 pad 좁음", s);
        let mut s = bonded(seed);
        s.lower.width_nm = 2600.0;
        s.misalign_nm = 0.0;
        push("접합 아래 pad 좁음, 어긋남 0", s);
        // 한쪽 벽만 나란해지는 경우(오른쪽 벽이 일직선).
        let mut s = bonded(seed);
        s.upper.width_nm = 2800.0;
        s.misalign_nm = -100.0;
        s.upper.sidewall_deg = 90.0;
        s.lower.sidewall_deg = 90.0;
        push("접합 수직 벽, 오른쪽만 나란", s);
    }
    for deg in [80.0, 90.0] {
        let mut s = bonded(seed);
        s.upper.sidewall_deg = deg;
        s.lower.sidewall_deg = deg;
        push(&format!("접합 옆벽 {deg}도"), s);
        let mut s = bonded(seed);
        s.upper.sidewall_deg = deg;
        s.lower.sidewall_deg = deg;
        s.misalign_nm = 0.0;
        push(&format!("접합 옆벽 {deg}도, 어긋남 0"), s);
        let mut s = single(seed);
        s.single.sidewall_deg = deg;
        push(&format!("단독 옆벽 {deg}도"), s);
    }
    for (name, look) in [
        ("밝음", BarrierLook::Bright),
        ("어두움", BarrierLook::Dark),
        ("중간 단", BarrierLook::MidStep),
    ] {
        let mut s = bonded(seed);
        s.barrier.look = look;
        push(&format!("접합 barrier {name}"), s);
        let mut s = single(seed);
        s.barrier.look = look;
        push(&format!("단독 barrier {name}"), s);
    }
    {
        let mut s = bonded(seed);
        s.barrier.enabled = false;
        push("접합 barrier 없음", s);
        let mut s = bonded(seed);
        s.barrier.look = BarrierLook::Bright;
        s.barrier.thickness_nm = 32.0;
        push("접합 barrier 밝고 두꺼움(8px)", s);
        let mut s = bonded(seed);
        s.edges.face_line = false;
        push("접합 면 바깥 선 없음", s);
    }
    {
        let mut s = bonded(seed);
        s.dielectric.layers.clear();
        push("접합 절연막 층 없음", s);
        let mut s = bonded(seed);
        s.dielectric.layers.clear();
        s.dielectric.layers.push(pg_synth::DielectricLayer {
            top_nm: -60.0,
            thickness_nm: 120.0,
            brightness: s.dielectric.brightness + 12.0,
        });
        push("접합 절연막 층 뚜렷함", s);
        let mut s = bonded(seed);
        s.strata.clear();
        push("접합 위아래 층 없음", s);
        let mut s = single(seed);
        s.strata.clear();
        push("단독 아래 기판 없음", s);
    }
    {
        // 접합선이 안 보이는 경우들.
        let mut s = bonded(seed);
        s.dielectric.bond_line = BondLineSpec::with_look(BondLineLook::Hidden, 2.0 * s.px_nm, 0.0);
        push("접합선 안 보임", s);
        let mut s = bonded(seed);
        s.dielectric.bond_line = BondLineSpec::with_look(BondLineLook::Hidden, 2.0 * s.px_nm, 0.0);
        s.dielectric.layers.clear();
        push("접합선 안 보임, 층 없음", s);
        let mut s = bonded(seed);
        s.dielectric.bond_line = BondLineSpec::with_look(BondLineLook::Hidden, 2.0 * s.px_nm, 0.0);
        s.misalign_nm = 0.0;
        s.upper.sidewall_deg = 90.0;
        s.lower.sidewall_deg = 90.0;
        push("접합선 안 보임, 수직 벽, 어긋남 0", s);
        let mut s = bonded(seed);
        s.dielectric.bond_line = BondLineSpec::with_look(BondLineLook::Hidden, 2.0 * s.px_nm, 0.0);
        let t = 2.0 * s.px_nm;
        s.dielectric.extra_lines.push(DielectricLine {
            y_nm: 0.45 * s.lower.height_nm,
            thickness_nm: t,
            delta_dn: 12.0,
        });
        push("접합선 안 보임, 중간 높이 가짜 선", s);
        let mut s = bonded(seed);
        s.dielectric.bond_line = BondLineSpec::with_look(BondLineLook::Hidden, 2.0 * s.px_nm, 0.0);
        s.misalign_nm = 0.0;
        s.upper.sidewall_deg = 90.0;
        s.lower.sidewall_deg = 90.0;
        let t = 2.0 * s.px_nm;
        s.dielectric.extra_lines.push(DielectricLine {
            y_nm: 0.2 * s.lower.height_nm,
            thickness_nm: t,
            delta_dn: 12.0,
        });
        push("접합선 안 보임, 수직 벽, 가운데 근처 가짜 선", s);
        // 보이는 접합선의 다른 모습.
        let mut s = bonded(seed);
        s.dielectric.bond_line = BondLineSpec::with_look(BondLineLook::Dark, 2.0 * s.px_nm, 10.0);
        push("접합선 어두운 선", s);
        let mut s = bonded(seed);
        let t = 2.0 * s.px_nm;
        s.dielectric.extra_lines.push(DielectricLine {
            y_nm: 0.5 * s.lower.height_nm,
            thickness_nm: t,
            delta_dn: 12.0,
        });
        s.dielectric.extra_lines.push(DielectricLine {
            y_nm: -0.4 * s.upper.height_nm,
            thickness_nm: t,
            delta_dn: -10.0,
        });
        push("접합 중간 높이 가짜 선 2개", s);
        let mut s = single(seed);
        let t = 2.0 * s.px_nm;
        s.dielectric.extra_lines.push(DielectricLine {
            y_nm: 0.5 * s.single.height_nm,
            thickness_nm: t,
            delta_dn: 12.0,
        });
        push("단독 중간 높이 가로선", s);
    }
    {
        // pad 크기.
        let mut s = bonded(seed);
        s.px_nm *= 2.2;
        push("접합 pad 작음", s);
        let mut s = single(seed);
        s.px_nm *= 2.2;
        push("단독 pad 작음", s);
        let mut s = bonded(seed);
        s.px_nm = 3000.0 / (0.84 * w as f64);
        push("접합 pad 큼", s);
        let mut s = single(seed);
        s.px_nm = 3000.0 / (0.84 * w as f64);
        push("단독 pad 큼", s);
        let mut s = bonded(seed);
        s.center_frac = (0.36, 0.55);
        push("접합 pad 왼쪽으로 치우침", s);
    }
    {
        // 어려운 상황.
        let mut s = bonded(seed);
        s.tone.surround_min_diff_dn = 0.0;
        s.tone.range = (s.dielectric.brightness - 3.0, 220.0);
        s.tone.mid_weight = 0.0;
        push("접합 절연막만큼 어두운 grain", s);
        let mut s = single(seed);
        s.tone.surround_min_diff_dn = 0.0;
        s.tone.range = (s.dielectric.brightness - 3.0, 220.0);
        s.tone.mid_weight = 0.0;
        push("단독 절연막만큼 어두운 grain", s);
        let mut s = single(seed);
        s.protective.brightness = 0.5 * (s.tone.range.0 + s.tone.range.1);
        s.protective.texture_dn = 0.0;
        s.edges.face_line = false;
        push("단독 Pt 밝기 = Cu 평균, 선 없음", s);
        let mut s = bonded(seed);
        s.edges.transition_sigma_px = 3.5;
        push("접합 옆벽 경계 넓음(8px)", s);
        let mut s = single(seed);
        s.edges.transition_sigma_px = 3.5;
        push("단독 옆벽 경계 넓음(8px)", s);
        let mut s = bonded(seed);
        s.degrade.thin_curtain_count = 60;
        s.degrade.thin_curtain_strength_dn = 45.0;
        push("접합 가는 커튼 많음", s);
        let mut s = bonded(seed);
        s.degrade.curtain_count = 16;
        s.degrade.curtain_strength_dn = 14.0;
        push("접합 넓은 줄무늬 많음", s);
        let mut s = bonded(seed);
        s.use_mid_gray_dielectric();
        push("접합 절연막 중간 회색", s);
        let mut s = single(seed);
        s.use_mid_gray_dielectric();
        push("단독 절연막 중간 회색", s);
    }
    for look in [Look::Nanotwin, Look::Columnar] {
        let s = SynthSpec::preset_with_look(preset, look, Layout::Bonded, Case::Case1, seed, w, h);
        push(&format!("접합 {}", look.name()), s);
        let s = SynthSpec::preset_with_look(preset, look, Layout::Single, Case::Case1, seed, w, h);
        push(&format!("단독 {}", look.name()), s);
    }
    out
}
