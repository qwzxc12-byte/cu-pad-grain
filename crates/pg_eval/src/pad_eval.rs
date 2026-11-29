//! pad 윤곽·접합선 찾기 평가.
//!
//! `pg_synth`의 답(`Truth`)과 `pg_pad::detect_pad`의 결과를 견줘 옆벽·윗면·아랫면·접합선 오차,
//! 유형 판정, 상태값, 윤곽 안에 든 barrier 화소 수를 낸다. 조건 목록(배치 x CASE x 사전 설정 x
//! 모습 x 변형 x 시드)을 만들고 돌려 표와 합격선 집계를 만드는 함수도 여기 있다.
//!
//! 조정 단계와 판정 단계가 같은 함수를 시드만 바꿔 부른다. 조건 목록은 사전 설정의 구체적인
//! 숫자에 기대지 않고, 만든 `SynthSpec`의 필드를 상대적으로 바꿔 만든다.
//!
//! 합격선(Clean·Normal): "자동" 윤곽의 Cu면 옆벽 오차 1픽셀 이하, "자동" 접합선 오차 2픽셀 이하,
//! "자동" 윤곽 안의 barrier 화소 0, 보이지 않는 접합선의 자동 확정 0건, 유형을 확신하고 틀린 것 0건.

use pg_img::geom::{LineY, Polygon, Pt, Segment};
use pg_img::{Gray8, Mask};
use pg_pad::{
    BondStatus, Confidence, OutlineStatus, PadDetection, PadKind, PadParams, PadPart, Side,
    detect_pad,
};
use pg_synth::rng::Rng;
use pg_synth::{
    BarrierLook, BondLineLook, BondLineSpec, Case, DielectricLayer, DielectricLine, Layout, Look,
    PadSide, Preset, SynthImage, SynthSpec, Truth, WallSide, generate,
};

/// 찾은 결과와 답의 차이.
#[derive(Debug, Clone, PartialEq)]
pub struct PadMetrics {
    /// 답의 옆벽 선분 위의 점에서 찾은 윤곽(안으로 들인 다각형)까지 거리의 최댓값(화소).
    pub wall_max: f64,
    /// 그 평균.
    pub wall_mean: f64,
    /// 안으로 들이기 전의 옆벽 직선(Cu 면, `WallFit`)과 답의 옆벽 사이 가로 거리의 최댓값(화소).
    /// 답의 옆벽에 짝이 되는 `WallFit`이 없으면(유형이 틀렸거나 위아래를 나누지 못함) 무한대다.
    pub raw_wall_max: f64,
    /// 그 평균(짝이 없으면 무한대).
    pub raw_wall_mean: f64,
    /// 답의 윗면 위의 점에서 찾은 윤곽까지 거리의 최댓값(화소).
    pub top_max: f64,
    /// 답의 아랫면 위의 점에서 찾은 윤곽까지 거리의 최댓값(화소).
    pub bottom_max: f64,
    /// 안으로 들이기 전의 윗면 직선(Cu 면, `FaceFit`)과 답의 윗면 사이 세로 거리의 최댓값(화소).
    /// 윗면을 찾지 못했으면 무한대다.
    pub raw_top_max: f64,
    /// 안으로 들이기 전의 아랫면 직선과 답의 아랫면 사이 세로 거리의 최댓값(화소).
    pub raw_bottom_max: f64,
    /// 찾은 접합선(`bond.line`)과 답의 세로 거리의 최댓값(pad 폭 범위). 둘 중 하나가 없으면 `None`.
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

/// 선분의 5%~95% 구간에 고르게 놓은 점 `n`개(모서리의 둥근 부분은 견주지 않는다).
fn sample(a: (f64, f64), b: (f64, f64), n: usize) -> Vec<Pt> {
    let n = n.max(2);
    (0..n)
        .map(|i| {
            let t = 0.05 + 0.9 * i as f64 / (n - 1) as f64;
            Pt::new(a.0 + t * (b.0 - a.0), a.1 + t * (b.1 - a.1))
        })
        .collect()
}

/// 찾은 결과를 답과 견준다.
///
/// 받는 것: `detect_pad`의 결과와, 같은 영상(데이터 바를 잘라 낸 스캔 영역)의 답.
/// 영상 크기가 답과 달라 윤곽을 칠할 수 없으면 화소 수 항목은 0으로 둔다(panic하지 않는다).
pub fn evaluate_pad(det: &PadDetection, truth: &Truth) -> PadMetrics {
    let (mut wall_max, mut wall_sum, mut wall_n) = (0.0f64, 0.0f64, 0usize);
    let (mut raw_max, mut raw_sum, mut raw_n) = (0.0f64, 0.0f64, 0usize);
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
        match det.walls.iter().find(|w| w.side == side && w.part == part) {
            Some(wf) => {
                for p in &pts {
                    let d = (wf.x_at(p.y) - p.x).abs();
                    raw_max = raw_max.max(d);
                    raw_sum += d;
                    raw_n += 1;
                }
            }
            None => raw_max = f64::INFINITY,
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
    let raw_face_err =
        |a: Option<(f64, f64)>, b: Option<(f64, f64)>, face: Option<&pg_pad::FaceFit>| -> f64 {
            match (a, b, face) {
                (Some(a), Some(b), Some(f)) => sample(a, b, 21)
                    .iter()
                    .map(|p| (f.line.y_at(p.x) - p.y).abs())
                    .fold(0.0, f64::max),
                (Some(_), Some(_), None) => f64::INFINITY,
                _ => f64::NAN,
            }
        };
    let (top_ends, bottom_ends) = match truth.layout {
        Layout::Single => (
            (
                end(PadSide::Single, WallSide::Left, true),
                end(PadSide::Single, WallSide::Right, true),
            ),
            (
                end(PadSide::Single, WallSide::Left, false),
                end(PadSide::Single, WallSide::Right, false),
            ),
        ),
        Layout::Bonded => (
            (
                end(PadSide::Upper, WallSide::Left, false),
                end(PadSide::Upper, WallSide::Right, false),
            ),
            (
                end(PadSide::Lower, WallSide::Left, false),
                end(PadSide::Lower, WallSide::Right, false),
            ),
        ),
    };
    let (top_max, bottom_max) = (
        face_err(top_ends.0, top_ends.1),
        face_err(bottom_ends.0, bottom_ends.1),
    );
    let raw_top_max = raw_face_err(top_ends.0, top_ends.1, det.top.as_ref());
    let raw_bottom_max = raw_face_err(bottom_ends.0, bottom_ends.1, det.bottom.as_ref());
    let x_range = {
        let lo = truth
            .cu_outline
            .iter()
            .map(|p| p.0)
            .fold(f64::INFINITY, f64::min);
        let hi = truth
            .cu_outline
            .iter()
            .map(|p| p.0)
            .fold(f64::NEG_INFINITY, f64::max);
        (lo, hi)
    };
    let line_err = |line: Option<LineY>| -> Option<f64> {
        let (l, t) = (line?, truth.bond_line?);
        if !(x_range.0.is_finite() && x_range.1.is_finite()) {
            return None;
        }
        let mut m = 0.0f64;
        for i in 0..=20 {
            let x = x_range.0 + (x_range.1 - x_range.0) * i as f64 / 20.0;
            m = m.max((l.y_at(x) - t.y_at(x)).abs());
        }
        Some(m)
    };
    let (mut barrier_in, mut non_cu_in, mut cu_out, mut cu_total) = (0, 0, 0, 0);
    let mask: Option<Mask> = det.outline.rasterize(truth.width, truth.height).ok();
    if let Some(mask) = mask
        && mask.data.len() == truth.cu_mask.data.len()
        && mask.data.len() == truth.barrier_mask.data.len()
    {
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
    }
    let kind_ok = matches!(
        (det.kind, truth.layout),
        (PadKind::Single, Layout::Single) | (PadKind::Bonded, Layout::Bonded)
    );
    PadMetrics {
        wall_max,
        wall_mean: wall_sum / wall_n.max(1) as f64,
        raw_wall_max: raw_max,
        raw_wall_mean: if raw_max.is_finite() {
            raw_sum / raw_n.max(1) as f64
        } else {
            f64::INFINITY
        },
        top_max,
        bottom_max,
        raw_top_max,
        raw_bottom_max,
        bond_max: line_err(det.bond.line),
        weak_max: line_err(det.bond.weak_candidate),
        barrier_in,
        non_cu_in,
        cu_out,
        cu_total,
        kind_ok,
    }
}

/// 조건이 속한 묶음.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CondGroup {
    /// 기본 격자: 배치 x CASE x 사전 설정 x 모습 x 시드.
    Base,
    /// 구조·모습을 하나씩 바꾼 변형(회전, 어긋남, barrier 모습, 접합선 숨김 등).
    Variant,
    /// 생성기의 매개변수(밝기, 두께, 대비, 크기)를 한꺼번에 크게 흔든 변형.
    Shaken,
    /// 일부러 어려운 조건(대비가 아주 낮음, pad 일부만 보임 등). 정확도가 아니라 상태값이
    /// 정직한지("자동"으로 틀린 결과를 내지 않는지)를 본다.
    Hard,
}

impl CondGroup {
    /// 표에 쓰는 짧은 이름.
    pub fn name(self) -> &'static str {
        match self {
            CondGroup::Base => "기본",
            CondGroup::Variant => "변형",
            CondGroup::Shaken => "흔듦",
            CondGroup::Hard => "어려움",
        }
    }
}

/// 시험 조건 하나.
#[derive(Debug, Clone, PartialEq)]
pub struct PadCondition {
    /// 표에 쓰는 이름(조건마다 고유).
    pub name: String,
    /// 묶음.
    pub group: CondGroup,
    /// 사전 설정(열화 정도).
    pub preset: Preset,
    /// 합성 설정.
    pub spec: SynthSpec,
    /// 접합 쌍에서 절연막의 접합선이 보이는지(단독 pad는 거짓).
    pub bond_visible: bool,
    /// 영상을 잘라 쓸 범위 `(x0, y0, x1, y1)`(영상 크기에 대한 비율, 0~1). 자르면 pad가 영상
    /// 테두리에 걸리므로 답과 견주지 않고 상태값만 본다.
    pub crop: Option<(f64, f64, f64, f64)>,
    /// 참이면 정확한 결과를 기대하지 않는 조건이다: "자동"이 나오면 답과 견줘 틀렸는지만 본다.
    pub expect_not_auto: bool,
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

fn cond(name: String, group: CondGroup, preset: Preset, spec: SynthSpec) -> PadCondition {
    let bond_visible = spec.layout == Layout::Bonded && spec.dielectric.bond_line.visible;
    PadCondition {
        name,
        group,
        preset,
        spec,
        bond_visible,
        crop: None,
        expect_not_auto: false,
    }
}

/// 기본 격자: 배치 x CASE x 사전 설정 x 모습 x 시드.
pub fn base_grid(
    seeds: &[u64],
    presets: &[Preset],
    looks: &[Look],
    w: usize,
    h: usize,
) -> Vec<PadCondition> {
    let mut out = Vec::new();
    for layout in [Layout::Bonded, Layout::Single] {
        for case in [Case::Case1, Case::Case2] {
            for &preset in presets {
                for &look in looks {
                    for &seed in seeds {
                        let spec =
                            SynthSpec::preset_with_look(preset, look, layout, case, seed, w, h);
                        out.push(cond(
                            format!(
                                "{} {} {} {} s{seed} {w}x{h}",
                                layout_name(layout),
                                case_name(case),
                                preset.name(),
                                look.name()
                            ),
                            CondGroup::Base,
                            preset,
                            spec,
                        ));
                    }
                }
            }
        }
    }
    out
}

/// 구조·모습을 하나씩 바꾼 변형 목록(1536x1024).
pub fn variants(preset: Preset, seed: u64) -> Vec<PadCondition> {
    let (w, h) = (1536usize, 1024usize);
    let mut out: Vec<PadCondition> = Vec::new();
    let p = preset.name();
    let bonded = |case: Case| SynthSpec::preset(preset, Layout::Bonded, case, seed, w, h);
    let single = |case: Case| SynthSpec::preset(preset, Layout::Single, case, seed, w, h);
    let c1 = Case::Case1;
    let mut push = |name: &str, spec: SynthSpec| {
        out.push(cond(
            format!("{p} {name} s{seed}"),
            CondGroup::Variant,
            preset,
            spec,
        ));
    };
    let hidden = |s: &SynthSpec| BondLineSpec::with_look(BondLineLook::Hidden, 2.0 * s.px_nm, 0.0);

    for rot in [-2.0, -1.0, 1.0, 2.0] {
        let mut s = bonded(c1);
        s.rotation_deg = rot;
        push(&format!("접합 회전 {rot:+}도"), s);
        let mut s = single(c1);
        s.rotation_deg = rot;
        push(&format!("단독 회전 {rot:+}도"), s);
    }
    for mis in [0.0, 40.0, 320.0, -200.0] {
        let mut s = bonded(c1);
        s.misalign_nm = mis;
        push(&format!("접합 어긋남 {mis}nm"), s);
    }
    {
        let mut s = bonded(c1);
        s.upper.width_nm = 0.8 * s.lower.width_nm;
        push("접합 위 pad 좁음", s);
        let mut s = bonded(c1);
        s.lower.width_nm = 0.85 * s.upper.width_nm;
        s.misalign_nm = 0.0;
        push("접합 아래 pad 좁음, 어긋남 0", s);
        // 한쪽 벽만 나란해지는 경우(오른쪽 벽이 일직선).
        let mut s = bonded(c1);
        s.upper.width_nm = s.lower.width_nm - 200.0;
        s.misalign_nm = -100.0;
        s.upper.sidewall_deg = 90.0;
        s.lower.sidewall_deg = 90.0;
        push("접합 수직 벽, 오른쪽만 나란", s);
        // 위아래가 똑같은 pad(벽에 꺾임도 어긋남도 없다).
        let mut s = bonded(c1);
        s.upper = s.lower;
        s.upper.sidewall_deg = 90.0;
        s.lower.sidewall_deg = 90.0;
        s.misalign_nm = 0.0;
        push("접합 위아래 같은 pad, 수직 벽, 어긋남 0", s);
    }
    for deg in [80.0, 90.0] {
        let mut s = bonded(c1);
        s.upper.sidewall_deg = deg;
        s.lower.sidewall_deg = deg;
        push(&format!("접합 옆벽 {deg}도"), s);
        let mut s = bonded(Case::Case2);
        s.upper.sidewall_deg = deg;
        s.lower.sidewall_deg = deg;
        s.misalign_nm = 0.0;
        push(&format!("접합 C2 옆벽 {deg}도, 어긋남 0"), s);
        let mut s = single(c1);
        s.single.sidewall_deg = deg;
        push(&format!("단독 옆벽 {deg}도"), s);
    }
    for (name, look) in [
        ("밝음", BarrierLook::Bright),
        ("어두움", BarrierLook::Dark),
        ("중간 단", BarrierLook::MidStep),
    ] {
        let mut s = bonded(c1);
        s.barrier.look = look;
        push(&format!("접합 barrier {name}"), s);
        let mut s = single(c1);
        s.barrier.look = look;
        push(&format!("단독 barrier {name}"), s);
    }
    {
        let mut s = bonded(c1);
        s.barrier.enabled = false;
        push("접합 barrier 없음", s);
        let mut s = bonded(c1);
        s.barrier.look = BarrierLook::Bright;
        s.barrier.thickness_nm = 8.0 * s.px_nm;
        push("접합 barrier 밝고 두꺼움(8px)", s);
        let mut s = bonded(c1);
        s.edges.face_line = false;
        push("접합 면 바깥 선 없음", s);
        let mut s = single(c1);
        s.edges.face_line = false;
        push("단독 면 바깥 선 없음", s);
    }
    {
        let mut s = bonded(c1);
        s.dielectric.layers.clear();
        push("접합 절연막 층 없음", s);
        let mut s = bonded(c1);
        s.dielectric.layers.clear();
        s.dielectric.layers.push(DielectricLayer {
            top_nm: -60.0,
            thickness_nm: 120.0,
            brightness: s.dielectric.brightness + 12.0,
        });
        push("접합 절연막 층 뚜렷함", s);
        let mut s = bonded(c1);
        s.strata.clear();
        push("접합 위아래 층 없음", s);
        let mut s = single(c1);
        s.strata.clear();
        push("단독 아래 기판 없음", s);
        // 위쪽 층이 위 pad 윗면에 바로 붙은 접합 쌍(단독 pad의 보호층과 헷갈리기 쉽다).
        let mut s = bonded(c1);
        let top = -(s.upper.height_nm + s.barrier.thickness_nm);
        if let Some(st) = s.strata.first_mut() {
            st.top_nm = top - st.thickness_nm;
        }
        push("접합 위쪽 층이 윗면에 붙음", s);
    }
    {
        // 접합선이 안 보이는 경우들.
        let mut s = bonded(c1);
        s.dielectric.bond_line = hidden(&s);
        push("접합선 안 보임", s);
        let mut s = bonded(Case::Case2);
        s.dielectric.bond_line = hidden(&s);
        push("접합 C2 접합선 안 보임", s);
        let mut s = bonded(c1);
        s.dielectric.bond_line = hidden(&s);
        s.dielectric.layers.clear();
        push("접합선 안 보임, 층 없음", s);
        let mut s = bonded(c1);
        s.dielectric.bond_line = hidden(&s);
        s.misalign_nm = 0.0;
        s.upper.sidewall_deg = 90.0;
        s.lower.sidewall_deg = 90.0;
        push("접합선 안 보임, 수직 벽, 어긋남 0", s);
        let mut s = bonded(c1);
        s.dielectric.bond_line = hidden(&s);
        let t = 2.0 * s.px_nm;
        s.dielectric.extra_lines.push(DielectricLine {
            y_nm: 0.45 * s.lower.height_nm,
            thickness_nm: t,
            delta_dn: 12.0,
        });
        push("접합선 안 보임, 중간 높이 가짜 선", s);
        // 가짜 선이 접합면 바로 옆(벽이 꺾이는 높이의 허용 범위 안팎)에 있는 경우.
        for off_px in [4.0, 8.0, 14.0] {
            let mut s = bonded(c1);
            s.dielectric.bond_line = hidden(&s);
            s.dielectric.layers.clear();
            let t = 2.0 * s.px_nm;
            s.dielectric.extra_lines.push(DielectricLine {
                y_nm: off_px * s.px_nm,
                thickness_nm: t,
                delta_dn: 12.0,
            });
            push(
                &format!("접합선 안 보임, 접합면 {off_px}px 아래 가짜 선"),
                s,
            );
        }
        let mut s = bonded(c1);
        s.dielectric.bond_line = hidden(&s);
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
        let mut s = bonded(c1);
        s.dielectric.bond_line = BondLineSpec::with_look(BondLineLook::Dark, 2.0 * s.px_nm, 10.0);
        push("접합선 어두운 선", s);
        let mut s = bonded(c1);
        s.dielectric.bond_line = BondLineSpec::with_look(BondLineLook::Bright, 2.0 * s.px_nm, 10.0);
        push("접합선 밝은 선", s);
        let mut s = bonded(c1);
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
        let mut s = single(c1);
        let t = 2.0 * s.px_nm;
        s.dielectric.extra_lines.push(DielectricLine {
            y_nm: 0.5 * s.single.height_nm,
            thickness_nm: t,
            delta_dn: 12.0,
        });
        push("단독 중간 높이 가로선", s);
    }
    {
        // pad 크기와 자리.
        let mut s = bonded(c1);
        s.px_nm *= 2.2;
        push("접합 pad 작음", s);
        let mut s = single(c1);
        s.px_nm *= 2.2;
        push("단독 pad 작음", s);
        let mut s = bonded(c1);
        s.px_nm = s.upper.width_nm.max(s.lower.width_nm) / (0.8 * w as f64);
        push("접합 pad 큼", s);
        let mut s = single(c1);
        s.px_nm = s.single.width_nm / (0.8 * w as f64);
        push("단독 pad 큼", s);
        let mut s = bonded(c1);
        s.center_frac = (0.36, 0.55);
        push("접합 pad 왼쪽으로 치우침", s);
        let mut s = single(c1);
        s.center_frac = (0.62, 0.5);
        push("단독 pad 오른쪽으로 치우침", s);
    }
    {
        // 어려운 상황.
        let mut s = bonded(c1);
        s.tone.surround_min_diff_dn = 0.0;
        s.tone.range = (s.dielectric.brightness - 3.0, s.tone.range.1);
        s.tone.mid_weight = 0.0;
        push("접합 절연막만큼 어두운 grain", s);
        let mut s = single(c1);
        s.tone.surround_min_diff_dn = 0.0;
        s.tone.range = (s.dielectric.brightness - 3.0, s.tone.range.1);
        s.tone.mid_weight = 0.0;
        push("단독 절연막만큼 어두운 grain", s);
        let mut s = single(c1);
        s.protective.brightness = 0.5 * (s.tone.range.0 + s.tone.range.1);
        s.protective.texture_dn = 0.0;
        s.protective.bottom_dark_dn = 0.0;
        s.edges.face_line = false;
        push("단독 Pt 밝기 = Cu 평균, 선 없음", s);
        let mut s = bonded(c1);
        s.edges.transition_sigma_px = 3.5;
        push("접합 옆벽 경계 넓음(8px)", s);
        let mut s = single(c1);
        s.edges.transition_sigma_px = 3.5;
        push("단독 옆벽 경계 넓음(8px)", s);
        let mut s = bonded(c1);
        s.degrade.thin_curtain_count = s.degrade.thin_curtain_count.max(150) * 2;
        s.degrade.thin_curtain_strength_dn = s.degrade.thin_curtain_strength_dn.max(40.0) * 1.3;
        push("접합 가는 커튼 많음", s);
        let mut s = single(c1);
        s.degrade.thin_curtain_count = s.degrade.thin_curtain_count.max(150) * 2;
        s.degrade.thin_curtain_strength_dn = s.degrade.thin_curtain_strength_dn.max(40.0) * 1.3;
        push("단독 가는 커튼 많음", s);
        let mut s = bonded(c1);
        s.degrade.curtain_count = 16;
        s.degrade.curtain_strength_dn = 14.0;
        push("접합 넓은 줄무늬 많음", s);
        let mut s = bonded(c1);
        s.use_mid_gray_dielectric();
        push("접합 절연막 중간 회색", s);
        let mut s = single(c1);
        s.use_mid_gray_dielectric();
        push("단독 절연막 중간 회색", s);
    }
    out
}

/// 생성기의 매개변수를 한꺼번에 크게 흔든 변형 `count`개(배치·CASE·모습을 돌려 가며).
///
/// 흔드는 것: 절연막 밝기, grain 밝기 범위(대비), Pt·층 밝기, barrier 모습·두께, 재질 경계 흐림,
/// 흐림·잡음 세기, 커튼 세기, pad 크기(화소 크기), 자리, 회전, 접합선 세기. 같은 인자면 같은 목록이다.
pub fn shaken(preset: Preset, seed: u64, count: usize) -> Vec<PadCondition> {
    let (w, h) = (1536usize, 1024usize);
    let mut out = Vec::new();
    let looks = Look::all();
    for i in 0..count {
        let mut r = Rng::fork(seed, 0x5AD_E7A1 + i as u64);
        let layout = if i % 2 == 0 {
            Layout::Bonded
        } else {
            Layout::Single
        };
        let case = if (i / 2) % 2 == 0 {
            Case::Case1
        } else {
            Case::Case2
        };
        let look = looks[(i / 4) % looks.len()];
        let mut s = SynthSpec::preset_with_look(preset, look, layout, case, seed + i as u64, w, h);
        // 밝기 구성: 절연막 10~95 DN, grain 범위는 절연막과 떨어뜨리되 폭(대비)을 0.45~1배로.
        let old_d = s.dielectric.brightness;
        let new_d = r.range(10.0, 95.0);
        s.dielectric.brightness = new_d;
        for layer in s.dielectric.layers.iter_mut() {
            layer.brightness = (layer.brightness - old_d + new_d).clamp(0.0, 255.0);
        }
        let span = (s.tone.range.1 - s.tone.range.0) * r.range(0.45, 1.0);
        let lo = (new_d + r.range(4.0, 30.0)).min(235.0 - span);
        s.tone.range = (lo.max(5.0), (lo.max(5.0) + span).min(250.0));
        // 생성기는 밝기 범위가 이웃 최소 밝기 차의 5배 이상이기를 요구한다(노출 흔들기 여유로 8배).
        let width = s.tone.range.1 - s.tone.range.0;
        s.tone.min_neighbor_diff_dn = s.tone.min_neighbor_diff_dn.min(width / 8.0);
        s.protective.brightness = r.range(60.0, 190.0);
        s.protective.bottom_dark_dn *= r.range(0.0, 1.5);
        for st in s.strata.iter_mut() {
            st.brightness = r.range(45.0, 215.0);
            st.edge_dn *= r.range(0.0, 1.5);
        }
        // barrier.
        match r.below(6) {
            0 => s.barrier.look = BarrierLook::Bright,
            1 => s.barrier.look = BarrierLook::Dark,
            2 => s.barrier.enabled = false,
            _ => {}
        }
        s.barrier.thickness_nm = r.range(1.0, 5.0) * s.px_nm;
        s.edges.face_line = r.chance(0.6);
        s.edges.face_line_thickness_nm *= r.range(0.5, 1.6);
        // 경계와 열화.
        s.edges.transition_sigma_px = (s.edges.transition_sigma_px * r.range(0.5, 1.6)).max(0.3);
        s.degrade.blur_sigma_px *= r.range(0.6, 1.5);
        s.degrade.noise_sigma_dn *= r.range(0.5, 1.6);
        s.degrade.thin_curtain_strength_dn *= r.range(0.4, 1.5);
        // 크기·자리·회전.
        s.px_nm *= r.range(0.8, 1.9);
        s.center_frac = (
            (s.center_frac.0 + r.range(-0.08, 0.08)).clamp(0.3, 0.7),
            (s.center_frac.1 + r.range(-0.05, 0.05)).clamp(0.35, 0.65),
        );
        s.rotation_deg = r.range(-1.5, 1.5);
        // 접합선.
        if layout == Layout::Bonded {
            let hide = r.chance(0.25);
            let scale = r.range(0.6, 1.8);
            if hide {
                s.dielectric.bond_line =
                    BondLineSpec::with_look(BondLineLook::Hidden, 2.0 * s.px_nm, 0.0);
            } else {
                s.dielectric.bond_line.delta_dn *= scale;
                s.dielectric.bond_line.thickness_nm = r.range(1.0, 3.5) * s.px_nm;
            }
        }
        out.push(cond(
            format!(
                "{} 흔듦{i} {} {} {} s{}",
                preset.name(),
                layout_name(layout),
                case_name(case),
                look.name(),
                seed + i as u64
            ),
            CondGroup::Shaken,
            preset,
            s,
        ));
    }
    out
}

/// 일부러 어려운 조건: 대비가 아주 낮음, 접합선 없음, pad 일부만 보임, 잡음이 아주 큼.
/// 정확한 결과를 기대하지 않으며 상태값이 정직한지를 본다.
pub fn hard_conditions(seed: u64) -> Vec<PadCondition> {
    let (w, h) = (1536usize, 1024usize);
    let mut out = Vec::new();
    let mut push =
        |name: &str, preset: Preset, spec: SynthSpec, crop: Option<(f64, f64, f64, f64)>| {
            let mut c = cond(
                format!("어려움 {name} s{seed}"),
                CondGroup::Hard,
                preset,
                spec,
            );
            c.crop = crop;
            c.expect_not_auto = true;
            out.push(c);
        };
    for layout in [Layout::Bonded, Layout::Single] {
        let ln = layout_name(layout);
        let mk = |preset: Preset| SynthSpec::preset(preset, layout, Case::Case1, seed, w, h);
        // 대비가 아주 낮음: grain 밝기가 절연막 바로 위의 좁은 범위.
        for (name, span) in [
            ("대비 낮음(폭 24 DN)", 24.0),
            ("대비 아주 낮음(폭 10 DN)", 10.0),
        ] {
            let mut s = mk(Preset::Normal);
            let d = s.dielectric.brightness;
            s.tone.range = (d + 3.0, d + 3.0 + span);
            s.tone.surround_min_diff_dn = 0.0;
            s.tone.min_neighbor_diff_dn = (span / 8.0).min(s.tone.min_neighbor_diff_dn);
            s.protective.brightness = d + 3.0 + 0.5 * span;
            for st in s.strata.iter_mut() {
                st.brightness = d + 3.0 + 0.6 * span;
            }
            push(&format!("{ln} {name}"), Preset::Normal, s, None);
        }
        // 잡음이 아주 큼.
        let mut s = mk(Preset::Degraded);
        s.degrade.noise_sigma_dn *= 2.5;
        push(&format!("{ln} 잡음 2.5배"), Preset::Degraded, s, None);
        // 흐림이 아주 큼.
        let mut s = mk(Preset::Degraded);
        s.degrade.blur_sigma_px *= 3.0;
        s.edges.transition_sigma_px *= 2.0;
        push(&format!("{ln} 흐림 3배"), Preset::Degraded, s, None);
        // pad 일부만 보임(영상 테두리에 잘림).
        for (name, crop) in [
            ("왼쪽 절반만", (0.5, 0.0, 1.0, 1.0)),
            ("오른쪽 절반만", (0.0, 0.0, 0.5, 1.0)),
            ("위쪽 절반만", (0.0, 0.0, 1.0, 0.5)),
            ("아래쪽 절반만", (0.0, 0.5, 1.0, 1.0)),
            ("가운데만(벽이 안 보임)", (0.38, 0.3, 0.62, 0.7)),
        ] {
            let s = mk(Preset::Clean);
            push(&format!("{ln} {name}"), Preset::Clean, s, Some(crop));
        }
        // pad가 영상보다 큼(벽이 테두리 밖).
        let mut s = mk(Preset::Clean);
        let wide = match layout {
            Layout::Bonded => s.upper.width_nm.max(s.lower.width_nm),
            Layout::Single => s.single.width_nm,
        };
        s.px_nm = wide / (1.1 * w as f64);
        push(&format!("{ln} pad가 영상보다 넓음"), Preset::Clean, s, None);
    }
    // 접합선 없음 + 벽에 단서 없음.
    let mut s = SynthSpec::preset(Preset::Normal, Layout::Bonded, Case::Case1, seed, w, h);
    s.dielectric.bond_line = BondLineSpec::with_look(BondLineLook::Hidden, 2.0 * s.px_nm, 0.0);
    s.dielectric.layers.clear();
    s.upper = s.lower;
    s.upper.sidewall_deg = 90.0;
    s.lower.sidewall_deg = 90.0;
    s.misalign_nm = 0.0;
    push(
        "접합 접합선 없음, 위아래 같은 수직 벽",
        Preset::Normal,
        s,
        None,
    );
    out
}

/// 1차 판정이 쓴 변형 이름(생성기 설정 하나씩을 조정 격자 밖의 값으로 바꾼 것).
pub const SPEC_VARIANTS: [&str; 17] = [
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

/// 변형 하나를 합성 설정에 적용한다(판정 예제 `judge_table`의 정의와 같다). 모르는 이름이면 오류.
///
/// 이름: `기본`, `pad작음`(폭 0.62배·높이 0.72배), `pad넓음`(폭 1.4배), `grain200`·`grain480`,
/// `밝기좁음`(70~165 DN)·`밝기넓음`(12~245 DN), `barrier밝음`(150 DN, 3화소), `barrier어두움`(4 DN, 2화소),
/// `절연막50`·`절연막10`, 그리고 값을 직접 주는 `barrier:밝기DN:두께px`, `절연막:밝기DN`, `grain:크기nm`.
pub fn apply_spec_variant(name: &str, s: &mut SynthSpec) -> Result<(), String> {
    let custom_barrier = |s: &mut SynthSpec, dn: f64, px: f64| {
        s.barrier.enabled = true;
        s.barrier.look = BarrierLook::Custom;
        s.barrier.brightness = dn;
        s.barrier.thickness_nm = px * s.px_nm;
    };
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
        "barrier밝음" => custom_barrier(s, 150.0, 3.0),
        "barrier어두움" => custom_barrier(s, 4.0, 2.0),
        "절연막50" => shift_dielectric(s, 50.0),
        "절연막10" => shift_dielectric(s, 10.0),
        other => {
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
                    let (dn, px) = (num(1)?, num(2)?);
                    custom_barrier(s, dn, px);
                }
                Some("절연막") => shift_dielectric(s, num(1)?),
                Some("grain") => s.grain.mean_size_nm = num(1)?,
                _ => return Err(format!("모르는 변형: {other}")),
            }
        }
    }
    Ok(())
}

/// 변형 격자: 변형 x 사전 설정 x 배치(접합·단독) x CASE x 시드, equiaxed 모습, 데이터 바 없음.
/// 조건 이름은 `"<변형> <사전 설정> <배치> <CASE> s<시드>"`다.
pub fn variant_grid(
    names: &[String],
    presets: &[Preset],
    seeds: &[u64],
    w: usize,
    h: usize,
) -> Result<Vec<PadCondition>, String> {
    let mut out = Vec::new();
    for v in names {
        for &preset in presets {
            for layout in [Layout::Bonded, Layout::Single] {
                for case in [Case::Case1, Case::Case2] {
                    for &seed in seeds {
                        let mut spec = SynthSpec::preset_with_look(
                            preset,
                            Look::Equiaxed,
                            layout,
                            case,
                            seed,
                            w,
                            h,
                        );
                        spec.databar_px = 0;
                        apply_spec_variant(v, &mut spec)?;
                        out.push(cond(
                            format!(
                                "{v} {} {} {} s{seed}",
                                preset.name(),
                                layout_name(layout),
                                case_name(case)
                            ),
                            CondGroup::Variant,
                            preset,
                            spec,
                        ));
                    }
                }
            }
        }
    }
    Ok(out)
}

/// 무조건 기준과 "자동" 조건부 기준을 나란히 적는 집계.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct StrictTally {
    /// 결과 수(답과 견준 것).
    pub n: usize,
    /// 상태와 상관없이 옆벽 오차가 한도 안인 수(유형이 틀리거나 벽 짝이 없으면 밖으로 센다).
    pub wall_within: usize,
    /// 유한한 옆벽 오차의 평균과 최댓값(화소).
    pub wall_mean: f64,
    /// 유한한 옆벽 오차의 최댓값.
    pub wall_max: f64,
    /// 상태와 상관없이 윗면·아랫면 오차가 모두 한도 안인 수.
    pub face_within: usize,
    /// 윤곽이 "자동"인 수.
    pub auto: usize,
    /// "자동" 가운데 옆벽 오차가 한도를 넘은 수.
    pub auto_wall_over: usize,
    /// "자동"의 옆벽 오차 최댓값.
    pub auto_wall_max: f64,
    /// "자동" 가운데 윗면·아랫면 오차가 한도를 넘은 수.
    pub auto_face_over: usize,
    /// "자동"의 윗면·아랫면 오차 최댓값.
    pub auto_face_max: f64,
    /// "자동" 윤곽 가운데 barrier 화소가 든 수와 그 최대 화소 수.
    pub auto_barrier: (usize, usize),
    /// 모든 윤곽 가운데 barrier 화소가 든 수와 그 최대 화소 수.
    pub all_barrier: (usize, usize),
    /// 접합선이 보이는 접합 조건의 수.
    pub bond_visible: usize,
    /// 그 가운데 선(`bond.line`)을 낸 수.
    pub bond_found: usize,
    /// 그 가운데 오차가 한도 안인 수(선을 못 내면 밖으로 센다).
    pub bond_within: usize,
    /// 찾은 선의 오차 최댓값.
    pub bond_max: f64,
    /// 접합선 "자동"의 수, 그 가운데 한도 초과 수, 최댓값.
    pub bond_auto: (usize, usize, f64),
    /// 보이지 않는 접합선을 "자동"으로 확정한 수.
    pub hidden_auto: usize,
    /// 유형이 틀린 수, 확신하고 틀린 수, 확신한 수.
    pub kind: (usize, usize, usize),
    /// "자동"은 아니지만 정확한(유형 맞음, 옆벽·면 한도 안, barrier 화소 0) 수.
    pub accurate_not_auto: usize,
    /// 합격선(자동 조건부)을 어긴 수.
    pub violating: usize,
}

/// 결과가 "정확"한지: 유형이 맞고 옆벽·윗면·아랫면이 한도 안이며 윤곽 안에 barrier 화소가 없다.
pub fn is_accurate(m: &PadMetrics, lim: &PadLimits) -> bool {
    let face_ok = |v: f64| v.is_nan() || v <= lim.face_px;
    m.kind_ok
        && m.raw_wall_max <= lim.wall_px
        && face_ok(m.raw_top_max)
        && face_ok(m.raw_bottom_max)
        && m.barrier_in == 0
}

/// 무조건 기준과 "자동" 조건부 기준으로 집계한다. 답과 견주지 않은 결과(잘라 쓴 조건)는 뺀다.
pub fn strict_tally(outcomes: &[&PadOutcome], lim: &PadLimits) -> StrictTally {
    let mut t = StrictTally::default();
    let mut walls: Vec<f64> = Vec::new();
    for o in outcomes {
        if !violations(o, lim).is_empty() {
            t.violating += 1;
        }
        let Some(m) = &o.metrics else { continue };
        t.n += 1;
        if o.kind_status == Confidence::Sure {
            t.kind.2 += 1;
        }
        if !m.kind_ok {
            t.kind.0 += 1;
            if o.kind_status == Confidence::Sure {
                t.kind.1 += 1;
            }
        }
        if m.raw_wall_max.is_finite() {
            walls.push(m.raw_wall_max);
        }
        if m.raw_wall_max <= lim.wall_px {
            t.wall_within += 1;
        }
        let face_over = m.raw_top_max > lim.face_px || m.raw_bottom_max > lim.face_px;
        if !face_over {
            t.face_within += 1;
        }
        if m.barrier_in > 0 {
            t.all_barrier.0 += 1;
            t.all_barrier.1 = t.all_barrier.1.max(m.barrier_in);
        }
        if o.outline_status == OutlineStatus::Auto {
            t.auto += 1;
            if m.raw_wall_max > lim.wall_px {
                t.auto_wall_over += 1;
            }
            t.auto_wall_max = t.auto_wall_max.max(m.raw_wall_max);
            if face_over {
                t.auto_face_over += 1;
            }
            for f in [m.raw_top_max, m.raw_bottom_max] {
                if !f.is_nan() {
                    t.auto_face_max = t.auto_face_max.max(f);
                }
            }
            if m.barrier_in > 0 {
                t.auto_barrier.0 += 1;
                t.auto_barrier.1 = t.auto_barrier.1.max(m.barrier_in);
            }
        } else if is_accurate(m, lim) {
            t.accurate_not_auto += 1;
        }
        if o.layout == Layout::Bonded {
            if o.bond_visible {
                t.bond_visible += 1;
                if let Some(e) = m.bond_max {
                    t.bond_found += 1;
                    t.bond_max = t.bond_max.max(e);
                    if e <= lim.bond_px {
                        t.bond_within += 1;
                    }
                }
                if o.bond_status == BondStatus::Auto {
                    t.bond_auto.0 += 1;
                    let e = m.bond_max.unwrap_or(f64::INFINITY);
                    if e > lim.bond_px {
                        t.bond_auto.1 += 1;
                    }
                    t.bond_auto.2 = t.bond_auto.2.max(e);
                }
            } else if o.bond_status == BondStatus::Auto {
                t.hidden_auto += 1;
            }
        }
    }
    if !walls.is_empty() {
        t.wall_mean = walls.iter().sum::<f64>() / walls.len() as f64;
        t.wall_max = walls.iter().copied().fold(0.0, f64::max);
    }
    t
}

/// [`strict_tally`] 표의 머리.
pub fn strict_header() -> String {
    "| 묶음 | 장수 | 전체 옆벽<=1 (평균/최대 px) | 전체 면<=1 | 윤곽 자동 | 자동 중 옆벽 초과 (최대) | 자동 중 면 초과 (최대) | barrier 든 윤곽: 자동/전체 (최대 화소) | 접합선: 보임/찾음/<=2 (최대) | 접합선 자동 (초과, 최대) | 안 보이는 접합선 자동 | 유형 틀림/확신+틀림/확신 | 정확한데 자동 아님 | 어김 |\n|---|---|---|---|---|---|---|---|---|---|---|---|---|---|".to_string()
}

/// [`strict_tally`] 표의 한 줄.
pub fn strict_row(name: &str, t: &StrictTally) -> String {
    format!(
        "| {name} | {} | {} ({:.2}/{:.2}) | {} | {} | {} ({:.2}) | {} ({:.2}) | {}/{} ({}) | {}/{}/{} ({:.2}) | {} ({}, {:.2}) | {} | {}/{}/{} | {} | {} |",
        t.n,
        t.wall_within,
        t.wall_mean,
        t.wall_max,
        t.face_within,
        t.auto,
        t.auto_wall_over,
        t.auto_wall_max,
        t.auto_face_over,
        t.auto_face_max,
        t.auto_barrier.0,
        t.all_barrier.0,
        t.all_barrier.1,
        t.bond_visible,
        t.bond_found,
        t.bond_within,
        t.bond_max,
        t.bond_auto.0,
        t.bond_auto.1,
        t.bond_auto.2,
        t.hidden_auto,
        t.kind.0,
        t.kind.1,
        t.kind.2,
        t.accurate_not_auto,
        t.violating,
    )
}

/// 사유 문장에서 숫자를 `#`로 바꿔 같은 종류끼리 묶을 열쇠를 만든다.
pub fn reason_key(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut prev_hash = false;
    for c in s.chars() {
        if c.is_ascii_digit() || (prev_hash && c == '.') {
            if !prev_hash {
                out.push('#');
            }
            prev_hash = true;
        } else {
            out.push(c);
            prev_hash = false;
        }
    }
    out
}

/// 조건 하나를 돌린 결과(표의 한 줄).
#[derive(Debug, Clone, PartialEq)]
pub struct PadOutcome {
    /// 조건 이름.
    pub name: String,
    /// 묶음.
    pub group: CondGroup,
    /// 사전 설정.
    pub preset: Preset,
    /// 답의 배치.
    pub layout: Layout,
    /// 접합선이 보이는 조건인지.
    pub bond_visible: bool,
    /// 정확한 결과를 기대하지 않는 조건인지.
    pub expect_not_auto: bool,
    /// 영상을 잘라 쓴 조건인지(답과 견주지 않는다).
    pub cropped: bool,
    /// 찾은 유형.
    pub kind: PadKind,
    /// 유형 신뢰도.
    pub kind_status: Confidence,
    /// 윤곽 상태.
    pub outline_status: OutlineStatus,
    /// 접합선 상태.
    pub bond_status: BondStatus,
    /// 답과 견준 값. 영상을 만들지 못했거나 잘라 쓴 조건이면 `None`.
    pub metrics: Option<PadMetrics>,
    /// 윤곽·접합선·유형의 사유를 모은 것.
    pub reasons: Vec<String>,
    /// 윤곽 상태의 사유만(`PadDetection::reasons`).
    pub outline_reasons: Vec<String>,
    /// `detect_pad`에 걸린 시간(ms). 표에만 쓰며 판정에는 쓰지 않는다.
    pub millis: f64,
    /// 영상을 만들지 못했으면 그 오류.
    pub error: Option<String>,
}

/// 영상을 비율 범위로 잘라 낸다. 범위가 비면 원본을 그대로 돌려준다.
fn crop_gray(g: &Gray8, c: (f64, f64, f64, f64)) -> Gray8 {
    let fx = |v: f64| ((v.clamp(0.0, 1.0) * g.w as f64).round() as usize).min(g.w);
    let fy = |v: f64| ((v.clamp(0.0, 1.0) * g.h as f64).round() as usize).min(g.h);
    let (x0, y0, x1, y1) = (fx(c.0), fy(c.1), fx(c.2), fy(c.3));
    if x1 <= x0 || y1 <= y0 || g.data.len() != g.w * g.h {
        return g.clone();
    }
    let (cw, ch) = (x1 - x0, y1 - y0);
    let mut out = Gray8::filled(cw, ch, 0);
    for y in 0..ch {
        let src = (y0 + y) * g.w + x0;
        out.data[y * cw..(y + 1) * cw].copy_from_slice(&g.data[src..src + cw]);
    }
    out
}

/// 데이터 바를 잘라 낸 스캔 영역.
fn scan_area(img: &SynthImage) -> Gray8 {
    let t = &img.truth;
    if t.scan_height < img.gray8.h && t.scan_height > 0 {
        crop_gray(
            &img.gray8,
            (0.0, 0.0, 1.0, t.scan_height as f64 / img.gray8.h as f64),
        )
    } else {
        img.gray8.clone()
    }
}

/// 조건 하나의 영상·찾은 결과·표 한 줄.
#[derive(Debug, Clone)]
pub struct PadRun {
    /// `detect_pad`에 넣은 영상.
    pub gray: Gray8,
    /// 합성 이미지의 답(영상을 잘라 쓴 조건이면 좌표가 맞지 않는다).
    pub truth: Truth,
    /// 찾은 결과.
    pub detection: PadDetection,
    /// 표 한 줄.
    pub outcome: PadOutcome,
}

fn blank_outcome(c: &PadCondition, error: String) -> PadOutcome {
    PadOutcome {
        name: c.name.clone(),
        group: c.group,
        preset: c.preset,
        layout: c.spec.layout,
        bond_visible: c.bond_visible,
        expect_not_auto: c.expect_not_auto,
        cropped: c.crop.is_some(),
        kind: PadKind::Single,
        kind_status: Confidence::NeedsConfirm,
        outline_status: OutlineStatus::NotFound,
        bond_status: BondStatus::NotFound,
        metrics: None,
        reasons: Vec::new(),
        outline_reasons: Vec::new(),
        millis: 0.0,
        error: Some(error),
    }
}

/// 조건 하나를 돌린다. 영상을 만들지 못하면 오류 문구를 돌려준다.
pub fn run_condition(c: &PadCondition, params: &PadParams) -> Result<PadRun, String> {
    let img = generate(&c.spec).map_err(|e| e.to_string())?;
    let scan = scan_area(&img);
    let gray = match c.crop {
        Some(r) => crop_gray(&scan, r),
        None => scan,
    };
    let t0 = std::time::Instant::now();
    let det = detect_pad(&gray, params, None);
    let millis = t0.elapsed().as_secs_f64() * 1000.0;
    let metrics = if c.crop.is_some() {
        None
    } else {
        Some(evaluate_pad(&det, &img.truth))
    };
    let reasons: Vec<String> = det
        .reasons
        .iter()
        .chain(&det.bond.reasons)
        .chain(&det.kind_reasons)
        .cloned()
        .collect();
    let outcome = PadOutcome {
        name: c.name.clone(),
        group: c.group,
        preset: c.preset,
        layout: c.spec.layout,
        bond_visible: c.bond_visible,
        expect_not_auto: c.expect_not_auto,
        cropped: c.crop.is_some(),
        kind: det.kind,
        kind_status: det.kind_status,
        outline_status: det.outline_status,
        bond_status: det.bond.status,
        metrics,
        reasons,
        outline_reasons: det.reasons.clone(),
        millis,
        error: None,
    };
    Ok(PadRun {
        gray,
        truth: img.truth,
        detection: det,
        outcome,
    })
}

/// 조건들을 스레드 `threads`개로 나눠 돌린다. 결과는 입력 순서대로이며 스레드 수와 상관없이 같다
/// (걸린 시간 `millis`만 다르다).
pub fn run_conditions(
    conds: &[PadCondition],
    params: &PadParams,
    threads: usize,
) -> Vec<PadOutcome> {
    let threads = threads.clamp(1, 64);
    let mut all: Vec<(usize, PadOutcome)> = std::thread::scope(|sc| {
        let handles: Vec<_> = (0..threads)
            .map(|t| {
                sc.spawn(move || {
                    let mut out = Vec::new();
                    for (i, c) in conds.iter().enumerate() {
                        if i % threads != t {
                            continue;
                        }
                        let o = match run_condition(c, params) {
                            Ok(r) => r.outcome,
                            Err(e) => blank_outcome(c, e),
                        };
                        out.push((i, o));
                    }
                    out
                })
            })
            .collect();
        let mut all = Vec::new();
        for (t, h) in handles.into_iter().enumerate() {
            match h.join() {
                Ok(v) => all.extend(v),
                Err(_) => {
                    // 스레드가 panic했다: 그 스레드 몫의 조건을 오류로 채운다(검출기는 panic하면 안 된다).
                    for (i, c) in conds.iter().enumerate() {
                        if i % threads == t {
                            all.push((
                                i,
                                blank_outcome(c, "panic: 검출 중 스레드가 멈췄습니다".to_string()),
                            ));
                        }
                    }
                }
            }
        }
        all
    });
    all.sort_by_key(|(i, _)| *i);
    all.into_iter().map(|(_, o)| o).collect()
}

/// 합격선.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PadLimits {
    /// "자동" 윤곽의 Cu면 옆벽 오차 한도(화소).
    pub wall_px: f64,
    /// "자동" 윤곽의 윗면·아랫면 오차 한도(화소, 안으로 들이기 전의 Cu 면 기준).
    pub face_px: f64,
    /// "자동" 접합선의 오차 한도(화소).
    pub bond_px: f64,
}

impl Default for PadLimits {
    /// 옆벽 1픽셀, 윗면·아랫면 1픽셀, 접합선 2픽셀.
    fn default() -> Self {
        PadLimits {
            wall_px: 1.0,
            face_px: 1.0,
            bond_px: 2.0,
        }
    }
}

/// 결과 하나가 합격선을 어긴 내용. 비어 있으면 통과다.
///
/// 보는 것: 유형을 확신하고 틀림, "자동" 윤곽의 옆벽·면 오차와 barrier 포함, "자동" 접합선의 오차,
/// 보이지 않는 접합선의 자동 확정, 영상을 잘라 pad가 테두리에 걸렸는데 "자동"인 것.
pub fn violations(o: &PadOutcome, lim: &PadLimits) -> Vec<String> {
    let mut bad = Vec::new();
    if let Some(e) = &o.error {
        bad.push(format!("실행 실패: {e}"));
        return bad;
    }
    if o.cropped {
        if o.outline_status == OutlineStatus::Auto {
            bad.push("잘린 pad인데 윤곽이 자동".to_string());
        }
        if o.bond_status == BondStatus::Auto {
            bad.push("잘린 pad인데 접합선이 자동".to_string());
        }
        return bad;
    }
    let Some(m) = &o.metrics else {
        return bad;
    };
    if o.kind_status == Confidence::Sure && !m.kind_ok {
        bad.push("유형을 확신했지만 틀림".to_string());
    }
    if o.outline_status == OutlineStatus::Auto {
        if !m.kind_ok {
            bad.push("유형이 틀렸는데 윤곽이 자동".to_string());
        }
        if m.raw_wall_max > lim.wall_px {
            bad.push(format!("자동 윤곽의 옆벽 오차 {:.2}px", m.raw_wall_max));
        }
        // NaN(답에 면이 없음)은 견주지 않는다.
        if m.raw_top_max > lim.face_px || m.raw_bottom_max > lim.face_px {
            bad.push(format!(
                "자동 윤곽의 윗면·아랫면 오차 {:.2}, {:.2}px",
                m.raw_top_max, m.raw_bottom_max
            ));
        }
        if m.barrier_in > 0 {
            bad.push(format!("자동 윤곽 안에 barrier 화소 {}개", m.barrier_in));
        }
    }
    if o.bond_status == BondStatus::Auto {
        if o.layout == Layout::Bonded && !o.bond_visible {
            bad.push("보이지 않는 접합선을 자동으로 확정".to_string());
        } else {
            match m.bond_max {
                Some(e) if e <= lim.bond_px => {}
                Some(e) => bad.push(format!("자동 접합선의 오차 {e:.2}px")),
                None => bad.push("접합선이 없는 영상에서 접합선이 자동".to_string()),
            }
        }
    }
    bad
}

/// 결과 묶음의 집계.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct PadTally {
    /// 결과 수.
    pub n: usize,
    /// 윤곽이 "자동"인 수.
    pub outline_auto: usize,
    /// "자동" 윤곽 가운데 옆벽 오차가 한도를 넘은 수.
    pub auto_wall_over: usize,
    /// "자동" 윤곽의 옆벽 오차 최댓값(화소).
    pub auto_wall_max: f64,
    /// "자동" 윤곽의 옆벽 오차 평균의 평균(화소).
    pub auto_wall_mean: f64,
    /// "자동" 윤곽의 윗면·아랫면 오차 최댓값(화소, Cu 면 기준).
    pub auto_face_max: f64,
    /// "자동" 윤곽 가운데 barrier 화소가 든 수.
    pub auto_barrier: usize,
    /// "자동" 윤곽 안의 barrier 화소 수의 최댓값.
    pub auto_barrier_max: usize,
    /// 모든 결과(자동이 아닌 것 포함)에서 유형이 맞고 벽 짝이 있는 것의 옆벽 오차 중앙값(화소).
    pub all_wall_median: f64,
    /// 모든 결과 가운데 옆벽 오차가 한도 안인 수(유형이 틀리거나 벽 짝이 없으면 한도 밖으로 센다).
    pub all_wall_within: usize,
    /// 접합선이 보이는 접합 조건의 수.
    pub bonded_visible: usize,
    /// 그 가운데 접합선이 "자동"인 수.
    pub bond_auto: usize,
    /// "자동" 접합선 가운데 오차가 한도를 넘은 수.
    pub bond_auto_over: usize,
    /// "자동" 접합선의 오차 최댓값(화소).
    pub bond_auto_max: f64,
    /// 접합선이 보이지 않는 접합 조건의 수.
    pub bonded_hidden: usize,
    /// 그 가운데 접합선을 "자동"으로 확정한 수.
    pub hidden_auto: usize,
    /// 유형이 틀린 수.
    pub kind_wrong: usize,
    /// 유형을 확신하고 틀린 수.
    pub kind_sure_wrong: usize,
    /// 유형이 "확실"인 수.
    pub kind_sure: usize,
    /// 합격선을 하나라도 어긴 결과의 수.
    pub violating: usize,
}

/// 결과 묶음을 집계한다. 영상을 잘라 쓴 조건은 `n`과 `violating`에만 들어간다.
pub fn tally(outcomes: &[&PadOutcome], lim: &PadLimits) -> PadTally {
    let mut t = PadTally {
        n: outcomes.len(),
        ..PadTally::default()
    };
    let mut wall_all: Vec<f64> = Vec::new();
    let mut auto_mean_sum = 0.0;
    for o in outcomes {
        if !violations(o, lim).is_empty() {
            t.violating += 1;
        }
        let Some(m) = &o.metrics else { continue };
        if o.kind_status == Confidence::Sure {
            t.kind_sure += 1;
        }
        if !m.kind_ok {
            t.kind_wrong += 1;
            if o.kind_status == Confidence::Sure {
                t.kind_sure_wrong += 1;
            }
        }
        if m.raw_wall_max.is_finite() {
            wall_all.push(m.raw_wall_max);
        }
        if m.raw_wall_max <= lim.wall_px {
            t.all_wall_within += 1;
        }
        if o.outline_status == OutlineStatus::Auto {
            t.outline_auto += 1;
            if m.raw_wall_max > lim.wall_px {
                t.auto_wall_over += 1;
            }
            t.auto_wall_max = t.auto_wall_max.max(m.raw_wall_max);
            if m.raw_wall_mean.is_finite() {
                auto_mean_sum += m.raw_wall_mean;
            }
            t.auto_face_max = t.auto_face_max.max(m.raw_top_max).max(m.raw_bottom_max);
            if m.barrier_in > 0 {
                t.auto_barrier += 1;
            }
            t.auto_barrier_max = t.auto_barrier_max.max(m.barrier_in);
        }
        if o.layout == Layout::Bonded {
            if o.bond_visible {
                t.bonded_visible += 1;
                if o.bond_status == BondStatus::Auto {
                    t.bond_auto += 1;
                    let e = m.bond_max.unwrap_or(f64::INFINITY);
                    if e > lim.bond_px {
                        t.bond_auto_over += 1;
                    }
                    t.bond_auto_max = t.bond_auto_max.max(e);
                }
            } else {
                t.bonded_hidden += 1;
                if o.bond_status == BondStatus::Auto {
                    t.hidden_auto += 1;
                }
            }
        }
    }
    if t.outline_auto > 0 {
        t.auto_wall_mean = auto_mean_sum / t.outline_auto as f64;
    }
    wall_all.sort_by(|a, b| a.total_cmp(b));
    if !wall_all.is_empty() {
        t.all_wall_median = wall_all[wall_all.len() / 2];
    }
    t
}

/// 집계 표의 머리.
pub fn tally_header() -> String {
    "| 묶음 | 장수 | 윤곽 자동 | 자동 중 옆벽 초과 (최대 / 평균 px) | 자동 중 면 최대 px | 자동 중 barrier 포함 (최대 화소) | 전체 옆벽 한도 안 (중앙값 px) | 접합선 자동 / 보이는 접합 (초과, 최대 px) | 안 보이는 접합선 자동 / 조건 수 | 유형 틀림 / 확신+틀림 | 합격선 어김 |\n|---|---|---|---|---|---|---|---|---|---|---|".to_string()
}

/// 집계 표의 한 줄.
pub fn tally_row(name: &str, t: &PadTally) -> String {
    format!(
        "| {name} | {} | {} | {} ({:.2} / {:.2}) | {:.2} | {} ({}) | {} ({:.2}) | {} / {} ({}, {:.2}) | {} / {} | {} / {} | {} |",
        t.n,
        t.outline_auto,
        t.auto_wall_over,
        t.auto_wall_max,
        t.auto_wall_mean,
        t.auto_face_max,
        t.auto_barrier,
        t.auto_barrier_max,
        t.all_wall_within,
        t.all_wall_median,
        t.bond_auto,
        t.bonded_visible,
        t.bond_auto_over,
        t.bond_auto_max,
        t.hidden_auto,
        t.bonded_hidden,
        t.kind_wrong,
        t.kind_sure_wrong,
        t.violating,
    )
}

/// 결과 표의 머리.
pub fn outcome_header() -> String {
    "| 이미지 | 유형 | 윤곽 | 옆벽 최대/평균(윤곽) | Cu면 옆벽 최대/평균 | Cu면 윗면 | Cu면 아랫면 | 접합선 | 접합선 오차 | 약한 후보 오차 | barrier 포함 | Cu 아닌 화소 포함 | 밖에 남은 Cu | ms | 어긴 것 |\n|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|".to_string()
}

/// 결과 표의 한 줄.
pub fn outcome_row(o: &PadOutcome, lim: &PadLimits) -> String {
    if let Some(e) = &o.error {
        return format!("| {} | 실행 실패: {e} |", o.name);
    }
    let kind = match (o.kind, o.kind_status) {
        (PadKind::Single, Confidence::Sure) => "단독/확실",
        (PadKind::Single, Confidence::NeedsConfirm) => "단독/확인",
        (PadKind::Bonded, Confidence::Sure) => "접합/확실",
        (PadKind::Bonded, Confidence::NeedsConfirm) => "접합/확인",
    };
    let outline = match o.outline_status {
        OutlineStatus::Auto => "자동",
        OutlineStatus::NeedsConfirm => "확인",
        OutlineStatus::NotFound => "못찾음",
    };
    let bond = match o.bond_status {
        BondStatus::Auto => "자동",
        BondStatus::NeedsConfirm => "확인",
        BondStatus::NotFound => "못찾음",
        BondStatus::NotApplicable => "-",
    };
    let bad = violations(o, lim).join("; ");
    let opt = |v: Option<f64>| v.map_or("-".to_string(), |x| format!("{x:.2}"));
    match &o.metrics {
        Some(m) => format!(
            "| {} | {kind}{} | {outline} | {:.2} / {:.2} | {:.2} / {:.2} | {:.2} | {:.2} | {bond}{} | {} | {} | {} | {} | {} | {:.0} | {bad} |",
            o.name,
            if m.kind_ok { "" } else { " (틀림)" },
            m.wall_max,
            m.wall_mean,
            m.raw_wall_max,
            m.raw_wall_mean,
            m.raw_top_max,
            m.raw_bottom_max,
            if o.layout == Layout::Bonded && !o.bond_visible {
                " (안 보임)"
            } else {
                ""
            },
            opt(m.bond_max),
            opt(m.weak_max),
            m.barrier_in,
            m.non_cu_in,
            m.cu_out,
            o.millis,
        ),
        None => format!(
            "| {} | {kind} | {outline} | - | - | - | - | {bond} | - | - | - | - | - | {:.0} | {bad} |",
            o.name, o.millis
        ),
    }
}

/// 영상에 답과 찾은 결과를 겹쳐 그린 RGB 자료(`w * h * 3`바이트)를 만든다.
///
/// 색: 답의 Cu 윤곽 = 파랑, 답의 접합선 = 하늘, 찾은 윤곽 = 초록(자동)·주황(확인 필요)·빨강(찾지 못함),
/// 접합선 = 자홍(자동)·분홍(확인 필요), 약한 후보 = 보라, 옆벽 후보점 = 노랑(왼쪽)·청록(오른쪽),
/// 원본 해상도 벽 위치 = 빨간 점, 절연막의 가는 선 후보 = 흰 점.
pub fn overlay_rgb(gray: &Gray8, truth: Option<&Truth>, det: &PadDetection) -> Vec<u8> {
    let (w, h) = (gray.w, gray.h);
    let mut rgb = Vec::with_capacity(gray.data.len() * 3);
    for &v in &gray.data {
        rgb.extend_from_slice(&[v, v, v]);
    }
    if rgb.len() != w * h * 3 {
        return rgb;
    }
    let mut put = |x: i64, y: i64, c: [u8; 3]| {
        if x >= 0 && y >= 0 && (x as usize) < w && (y as usize) < h {
            let i = (y as usize * w + x as usize) * 3;
            rgb[i..i + 3].copy_from_slice(&c);
        }
    };
    let mut dot = |p: Pt, r: i64, c: [u8; 3]| {
        if !p.is_finite() {
            return;
        }
        let (cx, cy) = (p.x.floor() as i64, p.y.floor() as i64);
        for dy in -r..=r {
            for dx in -r..=r {
                put(cx + dx, cy + dy, c);
            }
        }
    };
    let mut line = |a: Pt, b: Pt, c: [u8; 3]| {
        if !(a.is_finite() && b.is_finite()) {
            return;
        }
        let n = (a.dist(b).ceil() as usize).clamp(1, 100_000);
        for i in 0..=n {
            let t = i as f64 / n as f64;
            dot(Pt::new(a.x + t * (b.x - a.x), a.y + t * (b.y - a.y)), 0, c);
        }
    };
    let wf = w as f64;
    if let Some(t) = truth {
        let tp: Vec<Pt> = t.cu_outline.iter().map(|p| Pt::new(p.0, p.1)).collect();
        for i in 0..tp.len() {
            line(tp[i], tp[(i + 1) % tp.len()], [40, 90, 255]);
        }
        if let Some(l) = t.bond_line {
            line(
                Pt::new(0.0, l.y_at(0.0)),
                Pt::new(0.08 * wf, l.y_at(0.08 * wf)),
                [0, 200, 255],
            );
            line(
                Pt::new(0.92 * wf, l.y_at(0.92 * wf)),
                Pt::new(wf, l.y_at(wf)),
                [0, 200, 255],
            );
        }
    }
    if let Some(l) = &det.bond.weak_candidate {
        line(
            Pt::new(0.0, l.y_at(0.0)),
            Pt::new(wf, l.y_at(wf)),
            [150, 60, 255],
        );
    }
    if let Some(l) = &det.bond.line {
        let c = if det.bond.status == BondStatus::Auto {
            [255, 0, 255]
        } else {
            [255, 150, 200]
        };
        line(Pt::new(0.0, l.y_at(0.0)), Pt::new(wf, l.y_at(wf)), c);
    }
    let c = match det.outline_status {
        OutlineStatus::Auto => [0, 255, 0],
        OutlineStatus::NeedsConfirm => [255, 160, 0],
        OutlineStatus::NotFound => [255, 0, 0],
    };
    let op = &det.outline.pts;
    for i in 0..op.len() {
        line(op[i], op[(i + 1) % op.len()], c);
    }
    drop(line);
    for p in &det.debug.left_candidates {
        dot(*p, 1, [255, 230, 0]);
    }
    for p in &det.debug.right_candidates {
        dot(*p, 1, [0, 220, 200]);
    }
    for p in &det.debug.wall_points {
        dot(*p, 0, [255, 40, 40]);
    }
    for (p, _) in det.debug.left_lines.iter().chain(&det.debug.right_lines) {
        dot(*p, 2, [255, 255, 255]);
    }
    for p in det.bond.left_points.iter().chain(&det.bond.right_points) {
        dot(*p, 3, [255, 0, 255]);
    }
    for p in op {
        dot(*p, 2, c);
    }
    rgb
}

/// RGB 자료를 압축하지 않은 PNG로 만든다(개발용 확인 그림. 이 crate는 `pg_enc`에 기대지 않는다).
/// 크기가 맞지 않거나 너무 크면 빈 벡터를 돌려준다.
pub fn png_rgb_stored(w: usize, h: usize, rgb: &[u8]) -> Vec<u8> {
    let Some(n) = w.checked_mul(h).and_then(|v| v.checked_mul(3)) else {
        return Vec::new();
    };
    if w == 0 || h == 0 || rgb.len() != n || w > 1 << 16 || h > 1 << 16 {
        return Vec::new();
    }
    fn crc32(parts: &[&[u8]]) -> u32 {
        let mut c = 0xFFFF_FFFFu32;
        for part in parts {
            for &b in *part {
                c ^= u32::from(b);
                for _ in 0..8 {
                    c = if c & 1 != 0 {
                        (c >> 1) ^ 0xEDB8_8320
                    } else {
                        c >> 1
                    };
                }
            }
        }
        !c
    }
    fn chunk(out: &mut Vec<u8>, kind: &[u8; 4], data: &[u8]) {
        out.extend_from_slice(&(data.len() as u32).to_be_bytes());
        out.extend_from_slice(kind);
        out.extend_from_slice(data);
        out.extend_from_slice(&crc32(&[kind, data]).to_be_bytes());
    }
    // 걸러 내기 0번(그대로)을 쓴 화소 줄.
    let mut raw = Vec::with_capacity(n + h);
    for row in rgb.chunks_exact(w * 3) {
        raw.push(0);
        raw.extend_from_slice(row);
    }
    // zlib: 압축하지 않은 블록(블록마다 최대 65535바이트).
    let mut z = Vec::with_capacity(raw.len() + raw.len() / 65535 * 5 + 16);
    z.extend_from_slice(&[0x78, 0x01]);
    let mut blocks = raw.chunks(65535).peekable();
    while let Some(b) = blocks.next() {
        z.push(u8::from(blocks.peek().is_none()));
        let len = b.len() as u16;
        z.extend_from_slice(&len.to_le_bytes());
        z.extend_from_slice(&(!len).to_le_bytes());
        z.extend_from_slice(b);
    }
    let (mut a, mut b) = (1u32, 0u32);
    for &v in &raw {
        a = (a + u32::from(v)) % 65521;
        b = (b + a) % 65521;
    }
    z.extend_from_slice(&((b << 16) | a).to_be_bytes());
    if z.len() > u32::MAX as usize {
        return Vec::new();
    }
    let mut out = Vec::with_capacity(z.len() + 64);
    out.extend_from_slice(&[0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A]);
    let mut ihdr = Vec::with_capacity(13);
    ihdr.extend_from_slice(&(w as u32).to_be_bytes());
    ihdr.extend_from_slice(&(h as u32).to_be_bytes());
    ihdr.extend_from_slice(&[8, 2, 0, 0, 0]);
    chunk(&mut out, b"IHDR", &ihdr);
    chunk(&mut out, b"IDAT", &z);
    chunk(&mut out, b"IEND", &[]);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn condition_lists_are_deterministic_and_named_uniquely() {
        let mut all = base_grid(&[1, 2], &Preset::all(), &Look::all(), 640, 400);
        all.extend(variants(Preset::Normal, 3));
        all.extend(shaken(Preset::Clean, 4, 6));
        all.extend(hard_conditions(5));
        let again = {
            let mut v = base_grid(&[1, 2], &Preset::all(), &Look::all(), 640, 400);
            v.extend(variants(Preset::Normal, 3));
            v.extend(shaken(Preset::Clean, 4, 6));
            v.extend(hard_conditions(5));
            v
        };
        assert_eq!(all, again);
        let mut names: Vec<&str> = all.iter().map(|c| c.name.as_str()).collect();
        let n = names.len();
        names.sort_unstable();
        names.dedup();
        assert_eq!(names.len(), n, "조건 이름이 겹친다");
        for c in &all {
            assert_eq!(c.spec.validate(), Ok(()), "{}", c.name);
        }
        assert!(
            all.iter()
                .any(|c| c.spec.layout == Layout::Bonded && !c.bond_visible)
        );
        assert!(all.iter().any(|c| c.crop.is_some()));
    }

    #[test]
    fn perfect_detection_has_zero_error() {
        // 답을 그대로 결과로 넣으면 오차가 0에 가깝고, 윤곽을 2픽셀 밀면 그만큼 나온다.
        let spec = SynthSpec::preset(Preset::Clean, Layout::Single, Case::Case1, 3, 480, 320);
        let img = generate(&spec).unwrap();
        let mut det = detect_pad(&img.gray8, &PadParams::default(), Some(PadKind::Single));
        det.outline = Polygon::new(
            img.truth
                .cu_outline
                .iter()
                .map(|p| Pt::new(p.0, p.1))
                .collect(),
        );
        let m = evaluate_pad(&det, &img.truth);
        assert!(m.kind_ok);
        assert!(
            m.wall_max < 1e-6 && m.top_max < 1e-6 && m.bottom_max < 1e-6,
            "{m:?}"
        );
        assert!(m.cu_out * 50 < m.cu_total, "{m:?}");
        for p in det.outline.pts.iter_mut() {
            p.x += 2.0;
        }
        let m2 = evaluate_pad(&det, &img.truth);
        assert!(m2.wall_max > 1.5 && m2.wall_max < 2.5, "{m2:?}");
    }

    #[test]
    fn violations_follow_the_limits() {
        let base = PadOutcome {
            name: "x".to_string(),
            group: CondGroup::Base,
            preset: Preset::Clean,
            layout: Layout::Bonded,
            bond_visible: false,
            expect_not_auto: false,
            cropped: false,
            kind: PadKind::Bonded,
            kind_status: Confidence::Sure,
            outline_status: OutlineStatus::Auto,
            bond_status: BondStatus::Auto,
            metrics: Some(PadMetrics {
                wall_max: 0.5,
                wall_mean: 0.5,
                raw_wall_max: 0.4,
                raw_wall_mean: 0.2,
                top_max: 0.5,
                bottom_max: 0.5,
                raw_top_max: 0.2,
                raw_bottom_max: 0.2,
                bond_max: Some(0.3),
                weak_max: None,
                barrier_in: 0,
                non_cu_in: 0,
                cu_out: 0,
                cu_total: 100,
                kind_ok: true,
            }),
            reasons: Vec::new(),
            outline_reasons: Vec::new(),
            millis: 0.0,
            error: None,
        };
        let lim = PadLimits::default();
        // 보이지 않는 접합선을 자동으로 확정하면 오차가 작아도 어긴 것이다.
        assert_eq!(violations(&base, &lim).len(), 1);
        let mut ok = base.clone();
        ok.bond_visible = true;
        assert!(violations(&ok, &lim).is_empty());
        let mut wrong = ok.clone();
        if let Some(m) = wrong.metrics.as_mut() {
            m.kind_ok = false;
            m.raw_wall_max = 1.2;
            m.barrier_in = 3;
        }
        assert_eq!(violations(&wrong, &lim).len(), 4);
        let t = tally(&[&base, &ok, &wrong], &lim);
        assert_eq!(
            (t.n, t.violating, t.kind_sure_wrong, t.hidden_auto),
            (3, 2, 1, 1)
        );
        assert_eq!((t.bond_auto, t.bonded_visible, t.auto_barrier), (2, 2, 1));
    }

    #[test]
    fn stored_png_has_the_right_size_and_signature() {
        let rgb = vec![7u8; 5 * 3 * 3];
        let png = png_rgb_stored(5, 3, &rgb);
        assert_eq!(&png[..8], &[0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A]);
        assert!(png_rgb_stored(5, 3, &rgb[1..]).is_empty());
        assert!(png_rgb_stored(0, 3, &[]).is_empty());
    }
}
