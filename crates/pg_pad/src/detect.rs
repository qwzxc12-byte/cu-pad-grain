//! pad 찾기의 전체 흐름: 거친 옆벽 → 윗면·아랫면 → 절연막 윤곽(접합선·보호층 단서) → 유형 판정
//! → 옆벽 다듬기 → 윤곽 다각형 → 자기 점검.

use pg_img::Gray8;
use pg_img::geom::{FitAxis, LineY, Polygon, Pt, fit_line};

use crate::bond::{Ridge, SideProfile, side_profile};
use crate::ctx::{Ctx, median};
use crate::edgefit::{EdgeModel, FitOpts, Fixed, fit_edge_model};
use crate::profile::{EdgeFit, EdgeGeom, LocateOpts, build_bands, locate};
use crate::robust::robust_fit;
use crate::types::{
    BondLine, BondStatus, Confidence, Corner, DebugInfo, EdgeMethod, FaceFit, OutlineStatus,
    PadDetection, PadKind, PadParams, PadPart, Side, VertexRole, WallFit, sanitized,
};
use crate::wallfit::{Kink, WallPt, fit_range, model_wall, wall_points};
use crate::walls::{CoarseWall, Scale, edge_threshold, fit_walls, scan_side};

/// 양쪽 절연막에서 짝이 맞은 가는 선.
#[derive(Debug, Clone)]
struct PairCand {
    line: LineY,
    left: Vec<Pt>,
    right: Vec<Pt>,
    max_res: f64,
    rms: f64,
    strength: f64,
    supported: bool,
}

/// 찾지 못했을 때의 결과: 영상 가운데의 기본 사각형.
fn not_found(
    w: usize,
    h: usize,
    hint: Option<PadKind>,
    reason: &str,
    debug: DebugInfo,
) -> PadDetection {
    let (wf, hf) = (w.max(1) as f64, h.max(1) as f64);
    let outline = Polygon::rect(0.25 * wf, 0.25 * hf, 0.75 * wf, 0.75 * hf);
    let kind = hint.unwrap_or(PadKind::Single);
    let mut bond = BondLine::not_applicable();
    if kind == PadKind::Bonded {
        bond.status = BondStatus::NotFound;
        bond.reasons
            .push("pad를 찾지 못해 접합선도 찾지 못했습니다. 선을 직접 지정해 주세요.".to_string());
    }
    PadDetection {
        kind,
        kind_status: if hint.is_some() {
            Confidence::Sure
        } else {
            Confidence::NeedsConfirm
        },
        kind_reasons: vec![if hint.is_some() {
            "사용자가 지정한 유형입니다.".to_string()
        } else {
            "pad를 찾지 못해 유형을 판정하지 못했습니다.".to_string()
        }],
        outline,
        vertex_roles: single_roles(),
        walls: Vec::new(),
        top: None,
        bottom: None,
        bond,
        barrier_px: None,
        outline_status: OutlineStatus::NotFound,
        reasons: vec![reason.to_string()],
        debug,
    }
}

/// 단독 pad 사각형의 꼭짓점 역할(왼쪽 위부터 시계 방향).
fn single_roles() -> Vec<VertexRole> {
    [
        Corner::TopLeft,
        Corner::TopRight,
        Corner::BottomRight,
        Corner::BottomLeft,
    ]
    .into_iter()
    .map(|corner| VertexRole::Corner {
        pad: PadPart::Single,
        corner,
        on_bond: false,
        merged: false,
    })
    .collect()
}

/// 옆벽 선(`x = a + b * y`)과 가로 선(`y = c + d * x`)의 교점.
fn cross(a: f64, b: f64, line: &LineY) -> Pt {
    let den = 1.0 - b * line.slope;
    let x = if den.abs() > 1e-9 {
        (a + b * line.y0) / den
    } else {
        a
    };
    Pt::new(x, line.y_at(x))
}

/// 거친 옆벽 조각들에서 꺾이거나 어긋나는 곳을 어림한다(원본 해상도의 점이 모자랄 때만 쓴다).
fn kink_of(segs: &[CoarseWall], sc: &Scale) -> Option<Kink> {
    if segs.len() != 2 {
        return None;
    }
    let (u, d) = (&segs[0], &segs[1]);
    let y = 0.5 * (u.y1 + d.y0);
    Some(Kink {
        y,
        x: 0.5 * (u.x_at(y) + d.x_at(y)),
        tol: 0.5 * (d.y0 - u.y1).abs() + (2 * sc.rhalf + sc.s + 2) as f64,
        precise: false,
    })
}

/// 윗면 또는 아랫면을 찾는다. 돌려주는 것은 `(면의 직선, 쓴 가로 범위, 맞춤 결과)`.
#[allow(clippy::too_many_arguments)]
fn find_face(
    ctx: &Ctx,
    sc: &Scale,
    p: &PadParams,
    y_est: f64,
    xl: f64,
    xr: f64,
    pad_h: f64,
    top: bool,
) -> Option<(LineY, f64, f64, EdgeFit)> {
    let m = (sc.barrier + 2 * sc.s + 2) as f64;
    let u0 = (xl + m).max(0.0);
    let u1 = (xr - m).min(ctx.w as f64);
    let len = u1 - u0;
    if !(len.is_finite() && len >= 12.0) {
        return None;
    }
    let dir = if top { 1.0 } else { -1.0 };
    let band = ((len / 24.0) as usize).clamp(2, 4 * sc.s);
    // 1차: 넓은 창에서 면이 어디 있는지, 얼마나 기울었는지 찾는다.
    let w1 = (0.3 * pad_h)
        .clamp((sc.barrier + 6 * sc.s) as f64, (40 * sc.s) as f64)
        .min(0.45 * pad_h)
        .max(6.0);
    let g1 = EdgeGeom {
        wall: false,
        p0: y_est,
        p1: 0.0,
        u0,
        u1,
        dir,
    };
    let wide = w1 + 0.5 * p.max_tilt_slope * len;
    let b1 = build_bands(ctx, &g1, band, wide + 1.0, 1.0)?;
    // 면을 세 구간으로 나눠 구간마다 띠 사이 밝기의 사분위 범위가 커지기 시작하는 높이를 재고,
    // 세 높이가 한 직선에 놓이면 그 직선을 쓴다(Cu 안의 가로 줄에 기울기가 끌리지 않는다).
    let by_spread = {
        let n = b1.count();
        let parts: Vec<(usize, usize)> = if n >= 24 {
            vec![(0, n / 3), (n / 3, 2 * n / 3), (2 * n / 3, n)]
        } else {
            vec![(0, n)]
        };
        let pts: Vec<(f64, f64)> = parts
            .iter()
            .filter_map(|&(a, b)| {
                b1.iqr_rise(wide, a, b, p.min_dispersion_dn)
                    .map(|t| (b1.u_center(a, b), t))
            })
            .collect();
        match pts.as_slice() {
            [l, m, r] if r.0 > l.0 => {
                let beta = (r.1 - l.1) / (r.0 - l.0);
                let alpha = l.1 + beta * (b1.umid - l.0);
                let mid_res = (m.1 - (l.1 + beta * (m.0 - l.0))).abs();
                if beta.abs() <= p.max_tilt_slope && mid_res <= 3.0 {
                    Some((alpha, dir * beta))
                } else {
                    None
                }
            }
            [only] if parts.len() == 1 => Some((only.1, 0.0)),
            _ => None,
        }
    };
    let f1 = locate(
        &b1,
        &LocateOpts {
            wc: w1,
            shear_max: p.max_tilt_slope,
            shear_step: 1.0 / len,
            min_disp: p.min_dispersion_dn,
            barrier_max: sc.barrier as f64,
            per_band: false,
        },
    );
    // 흩어짐 탐색이 되면 그것을 쓰고, 안 될 때만 사분위 범위로 잰 직선을 쓴다.
    let (t1, slope1) = match (&f1, by_spread) {
        (Some(f), _) => (f.t, f.shear),
        (None, Some((t, shear))) => (t, shear),
        (None, None) => return None,
    };
    let f1 = f1.unwrap_or(EdgeFit {
        t: t1,
        shear: slope1,
        method: EdgeMethod::Dispersion,
        contrast: 0.0,
        barrier_px: None,
    });
    let y_mid1 = y_est + dir * t1;
    let line1 = LineY::new(y_mid1 - slope1 * b1.umid, slope1);
    // 2차: 좁은 창에서 부화소로 다듬는다.
    let w2 = (sc.barrier + 3 * sc.s + 3) as f64;
    let g2 = EdgeGeom {
        wall: false,
        p0: line1.y0,
        p1: line1.slope,
        u0,
        u1,
        dir,
    };
    let b2 = build_bands(ctx, &g2, band, w2 + 2.0, 0.5);
    // 띠마다 기준선에 가장 가까운 계단을 재고 강건한 직선을 맞춘다. 세로 줄(커튼)은 띠 전체의 밝기를
    // 함께 올리거나 내릴 뿐 계단의 자리는 바꾸지 않고, 면 바깥의 가는 선은 중앙값으로 지워진다.
    let stepped = b2.as_ref().and_then(|b2| {
        let edges = b2.face_edges(w2, p.min_dispersion_dn, sc.barrier as f64);
        // 점 `(u, t, 크기)`에 강건한 직선을 맞춘다. `min_share`는 직선 위에 있어야 하는 점의 비율.
        let fit_set = |list: &[(f64, f64, f64)], min_share: f64| -> Option<(f64, f64, f64)> {
            if list.len() < 6 {
                return None;
            }
            let f = robust_fit(list, 1.0)?;
            let kept: Vec<&(f64, f64, f64)> = list
                .iter()
                .zip(&f.used)
                .filter(|(_, ok)| **ok)
                .map(|(e, _)| e)
                .collect();
            if kept.len() < 6 || (kept.len() as f64) < min_share * list.len() as f64 {
                return None;
            }
            let lo = kept.iter().map(|e| e.0).fold(f64::INFINITY, f64::min);
            let hi = kept.iter().map(|e| e.0).fold(f64::NEG_INFINITY, f64::max);
            if hi - lo < 0.4 * len || (dir * f.b).abs() > 4.0 / len {
                return None;
            }
            let mut amps: Vec<f64> = kept.iter().map(|e| e.2).collect();
            Some((f.a, f.b, median(&mut amps)))
        };
        let outer: Vec<(f64, f64, f64)> = edges
            .iter()
            .map(|e| (e.u - b2.umid, e.t_outer, e.amp_outer))
            .collect();
        // 띠마다 가장 안쪽 계단(짝이 있으면 안쪽 것, 없으면 그 띠의 계단). 바깥 선이 약해 짝을 이루지
        // 못한 띠에서는 하나뿐인 계단이 곧 Cu 면이므로 함께 맞춘다.
        let n_paired = edges.iter().filter(|e| e.inner.is_some()).count();
        let inner: Vec<(f64, f64, f64)> = edges
            .iter()
            .map(|e| match e.inner {
                Some(n) => (e.u - b2.umid, n.t, n.amp),
                None => (e.u - b2.umid, e.t_outer, e.amp_outer),
            })
            .collect();
        // 안쪽 계단이 면을 따라 한결같이 이어지고(짝이 있는 띠의 60% 이상이 한 직선 위) 두 계단 사이의
        // 밝기가 띠마다 같으면, 면 바로 바깥에 고른 선·띠가 있는 것이고 Cu는 안쪽 계단에서 시작한다.
        // 사이의 밝기가 띠마다 다르면 Cu 안의 가로 줄(면과 나란한 쌍정 띠)이다.
        let spread = |vals: &mut Vec<f64>| -> f64 {
            let m = median(vals);
            let mut dev: Vec<f64> = vals.iter().map(|v| (v - m).abs()).collect();
            1.4826 * median(&mut dev)
        };
        let mut mids: Vec<f64> = edges
            .iter()
            .filter_map(|e| e.inner.map(|n| n.mid))
            .collect();
        let mut afters: Vec<f64> = edges
            .iter()
            .filter_map(|e| e.inner.map(|n| n.after))
            .collect();
        let uniform_line =
            spread(&mut mids) <= (0.5 * spread(&mut afters)).max(p.min_dispersion_dn);
        let inner_fit = if uniform_line && 20 * n_paired >= 3 * b2.count() {
            fit_set(&inner, 0.5)
        } else {
            None
        };
        let outer_fit = fit_set(&outer, 1.0 / 3.0);
        let (alpha, beta, amp, barrier_px) = match (inner_fit, outer_fit) {
            (Some((a, b, amp)), o) => (a, b, amp, o.map(|(ao, _, _)| a - ao).filter(|d| *d > 0.5)),
            (None, Some((a, b, amp))) => (a, b, amp, None),
            (None, None) => return None,
        };
        let shear = dir * beta;
        let slope = line1.slope + shear;
        let y_mid = line1.y_at(b2.umid) + dir * alpha;
        Some((
            LineY::new(y_mid - slope * b2.umid, slope),
            EdgeFit {
                t: alpha,
                shear,
                method: EdgeMethod::MeanStep,
                contrast: amp,
                barrier_px,
            },
        ))
    });
    if let Some((line, fit)) = stepped {
        // 맞춘 직선을 따라 띠 사이 밝기 흩어짐이 시작되는 곳도 잰다. 면은 길어서 grain이 여럿 닿으므로
        // 흩어짐이 시작되는 곳이 Cu가 시작되는 면을 치우침 없이 가리킨다(면 바깥의 고른 선에 끌리지 않는다).
        // 계단에서 `barrier_max` 안이면 그 자리를 쓴다.
        let g3 = EdgeGeom {
            p0: line.y0,
            p1: line.slope,
            ..g2
        };
        let b3 = build_bands(ctx, &g3, band, w2 + 1.0, 0.5);
        let disp = b3.as_ref().and_then(|b3| {
            locate(
                b3,
                &LocateOpts {
                    wc: w2,
                    shear_max: 0.0,
                    shear_step: 0.0,
                    min_disp: p.min_dispersion_dn,
                    barrier_max: sc.barrier as f64,
                    per_band: false,
                },
            )
        });
        if let (Some(f), Some(b3)) = (disp, &b3)
            && f.method == EdgeMethod::Dispersion
        {
            // 조금 다르면(2.5화소 안) 흩어짐 쪽을 쓰고, barrier 두께만큼 안쪽이면 그 사이가 면을 따라
            // 고른 띠일 때만 옮긴다.
            let small = f.t.abs() <= 2.5;
            let gap_ok = f.t >= 3.0
                && f.t <= sc.barrier as f64 + 1.0
                && b3
                    .dispersion_between(w2, 1.0, f.t - 1.0)
                    .is_some_and(|(gap, d_out)| gap <= (2.5 * d_out).max(1.0));
            if small || gap_ok {
                let moved = LineY::new(line.y0 + dir * f.t, line.slope);
                return Some((
                    moved,
                    u0,
                    u1,
                    EdgeFit {
                        method: EdgeMethod::Dispersion,
                        contrast: f.contrast,
                        barrier_px: if gap_ok { Some(f.t) } else { fit.barrier_px },
                        ..fit
                    },
                ));
            }
        }
        return Some((line, u0, u1, fit));
    }
    let fine = b2.and_then(|b2| {
        let f2 = locate(
            &b2,
            &LocateOpts {
                wc: w2,
                shear_max: 4.0 / len,
                shear_step: 0.5 / len,
                min_disp: p.min_dispersion_dn,
                barrier_max: sc.barrier as f64,
                per_band: true,
            },
        )?;
        let slope = line1.slope + f2.shear;
        let y_mid = line1.y_at(b2.umid) + dir * f2.t;
        Some((LineY::new(y_mid - slope * b2.umid, slope), f2))
    });
    match fine {
        Some((line, f2)) => Some((line, u0, u1, f2)),
        None => Some((line1, u0, u1, f1)),
    }
}

/// 맞춘 직선(계단의 가운데)을 따라 띠 사이 밝기 흩어짐을 재서 두 가지를 본다.
///
/// - 직선과 흩어짐이 시작되는 곳 사이(3화소 이상, barrier 최대 두께 안)가 경계를 따라 고른 띠이면
///   barrier로 보고 `Some((두께, 안쪽 흩어짐))`을 돌려준다. Cu가 시작되는 면은 그만큼 안쪽이다.
/// - 흩어짐이 직선보다 2.5화소 넘게 바깥에서 시작되면 두 번째 값이 참이다(바깥에도 Cu 같은 무늬가 있다).
/// - 흩어짐이 2~3화소 안쪽에서 시작되면(barrier로 확인하기에는 얇다) 세 번째 값이 그 거리다
///   (직선이 Cu 면보다 그만큼 바깥일 수 있다).
fn barrier_gap(
    ctx: &Ctx,
    sc: &Scale,
    p: &PadParams,
    g: &EdgeGeom,
    band: usize,
    w: f64,
) -> (Option<(f64, f64)>, bool, Option<f64>) {
    let Some(bands) = build_bands(ctx, g, band, w + 1.0, 0.5) else {
        return (None, false, None);
    };
    let Some(f) = locate(
        &bands,
        &LocateOpts {
            wc: w,
            shear_max: 0.0,
            shear_step: 0.0,
            min_disp: p.min_dispersion_dn,
            barrier_max: sc.barrier as f64,
            per_band: false,
        },
    ) else {
        return (None, false, None);
    };
    if f.method != EdgeMethod::Dispersion {
        return (None, false, None);
    }
    if f.t >= 3.0 && f.t <= sc.barrier as f64 + 1.0 {
        if let Some((gap, d_out)) = bands.dispersion_between(w, 1.0, f.t - 1.0)
            && gap <= (2.5 * d_out).max(1.0)
        {
            return (Some((f.t, f.contrast)), false, None);
        }
        // 사이가 고르지 않으면 벽을 따라 놓인 큰 grain 하나일 뿐이다(barrier가 아니다).
        return (None, false, None);
    }
    // 2~3화소 안쪽에서 시작되면 얇은 barrier인지 번진 경계인지 가릴 수 없다.
    let unclear = if f.t >= 2.0 && f.t < 3.0 {
        Some(f.t)
    } else {
        None
    };
    (None, f.t < -2.5, unclear)
}

/// 옆벽 한 부분을 다듬은 결과.
#[derive(Debug, Clone)]
struct Refined {
    /// 직선 `x = a + b * y`의 절편.
    a: f64,
    /// 기울기.
    b: f64,
    /// 방법.
    method: EdgeMethod,
    /// 대비(DN).
    contrast: f64,
    /// barrier 두께(화소).
    barrier_px: Option<f64>,
    /// 벽 바깥에도 Cu 같은 무늬가 있는지.
    outside_texture: bool,
    /// 믿기 어려운 벽 위치 점(계단이 치우쳤거나 직선에서 벗어난 점)의 비율.
    suspect_frac: f64,
    /// 경계 모형을 맞춘 기준선(바깥에서 처음 만나는 계단에 맞춘 직선)과 띠 묶음 크기.
    base: Option<(EdgeGeom, usize)>,
    /// 맞춘 경계 모형.
    model: Option<EdgeModel>,
    /// Cu 면의 자리를 정하지 못했는지(벽을 따라 grain이 하나뿐인데 받아 올 다른 벽의 측정도 없다).
    unsure: bool,
    /// 이 벽만 뚜렷한 띠(barrier)를 쟀고 다른 벽은 띠가 없다고 쟀다(어느 한쪽이 틀렸다).
    conflict: bool,
}

/// 옆벽 경계 모형의 맞춤 설정.
fn wall_fit_opts(sc: &Scale, p: &PadParams) -> FitOpts {
    FitOpts {
        out_px: (sc.barrier + 4 * sc.s + 2) as f64,
        in_px: (2 * sc.s + 2) as f64,
        alpha_lo: -((2 * sc.s) as f64),
        alpha_hi: (sc.barrier + 2 * sc.s) as f64,
        thick_max: sc.barrier as f64,
        min_band_dn: p.min_dispersion_dn,
        tilt_max_px: (2 * sc.s) as f64,
    }
}

/// 맞춘 모형을 벽 직선에 반영한다.
fn apply_model(r: &mut Refined, m: &EdgeModel, umid: f64) {
    let Some((g, _)) = r.base else { return };
    r.b = g.p1 + g.dir * m.beta;
    r.a = g.p0 + g.dir * (m.alpha - m.beta * umid);
    r.method = EdgeMethod::Dispersion;
    r.contrast = m.step_dn;
    r.barrier_px = (m.thick >= 1.0).then_some(m.thick);
    r.model = Some(*m);
}

/// 옆벽 한 부분(`[y0, y1]`)의 직선을 정한다.
///
/// 띠마다 잰 벽 위치(바깥에서 처음 만나는 계단의 가운데)에 강건한 직선을 맞추고, 그 직선을 기준선으로
/// 경계 모형([`fit_edge_model`])을 맞춰 Cu 면을 정한다. Cu 면이 grain 밝기 차로 정해지지 않으면
/// 일단 계단의 직선을 두고, 다른 벽의 측정을 받아 다시 맞춘다([`borrow_models`]).
/// 점이 모자라면 `base`의 직선을 따라 흩어짐만으로 정한다.
#[allow(clippy::too_many_arguments)]
fn refine_wall(
    ctx: &Ctx,
    sc: &Scale,
    p: &PadParams,
    pts: &[WallPt],
    base: &CoarseWall,
    y0: f64,
    y1: f64,
    left: bool,
) -> Option<Refined> {
    let len = y1 - y0;
    if !(len.is_finite() && len >= 12.0) {
        return None;
    }
    let band = ((len / 24.0) as usize).clamp(2, 8 * sc.s);
    let w = (sc.barrier + 4 * sc.s + 2) as f64;
    let dir = if left { 1.0 } else { -1.0 };
    if let Some(fit) = fit_range(pts, y0, y1) {
        let g = EdgeGeom {
            wall: true,
            p0: fit.a,
            p1: fit.b,
            u0: y0,
            u1: y1,
            dir,
        };
        let (_, outside_texture, _) = barrier_gap(ctx, sc, p, &g, band, w);
        let mut out = Refined {
            a: fit.a,
            b: fit.b,
            method: EdgeMethod::MeanStep,
            contrast: fit.amp,
            barrier_px: None,
            outside_texture,
            suspect_frac: fit.suspect_frac,
            base: Some((g, band)),
            model: None,
            unsure: false,
            conflict: false,
        };
        if let Some(bands) = build_bands(ctx, &g, band, w + 1.0, 0.5)
            && let Some(m) = fit_edge_model(&bands, &wall_fit_opts(sc, p), None)
        {
            if m.pinned {
                apply_model(&mut out, &m, bands.umid);
            } else {
                out.model = Some(m);
            }
        }
        return Some(out);
    }
    let g = EdgeGeom {
        wall: true,
        p0: base.a,
        p1: base.b,
        u0: y0,
        u1: y1,
        dir,
    };
    let f = build_bands(ctx, &g, band, w + 1.0, 0.5).and_then(|b| {
        locate(
            &b,
            &LocateOpts {
                wc: w,
                shear_max: 0.0,
                shear_step: 0.0,
                min_disp: p.min_dispersion_dn,
                barrier_max: sc.barrier as f64,
                per_band: false,
            },
        )
    })?;
    Some(Refined {
        a: base.a + dir * f.t,
        b: base.b,
        method: f.method,
        contrast: f.contrast,
        barrier_px: f.barrier_px,
        outside_texture: false,
        suspect_frac: 0.0,
        base: None,
        model: None,
        unsure: false,
        conflict: false,
    })
}

/// 윗면·아랫면에 경계 모형을 맞춰 Cu 면을 다시 정한다. 돌려주는 것은 `(고친 면, 모형)`.
///
/// 면은 길어서 grain이 여럿 닿으므로 거의 언제나 Cu 면이 정해진다. 정해지지 않으면 `None`
/// (호출자가 계단으로 찾은 면을 그대로 쓴다).
fn face_model(
    ctx: &Ctx,
    sc: &Scale,
    p: &PadParams,
    face: &FaceFit,
    is_top: bool,
) -> Option<(FaceFit, EdgeModel)> {
    if face.method == EdgeMethod::Fallback {
        return None;
    }
    let len = face.x_end - face.x_start;
    if !(len.is_finite() && len >= 12.0) {
        return None;
    }
    let dir = if is_top { 1.0 } else { -1.0 };
    let band = ((len / 40.0) as usize).max(2);
    let w = (sc.barrier + 4 * sc.s + 2) as f64;
    let g = EdgeGeom {
        wall: false,
        p0: face.line.y0,
        p1: face.line.slope,
        u0: face.x_start,
        u1: face.x_end,
        dir,
    };
    let bands = build_bands(ctx, &g, band, w + 1.0, 0.5)?;
    let m = fit_edge_model(&bands, &wall_fit_opts(sc, p), None)?;
    // 믿는 해는 둘뿐이다: (가) Cu 면이 계단으로 찾은 면에서 1.5화소 안인 해, (나) 띠의 바깥 면이
    // 계단으로 찾은 면과 1화소 안에서 겹치는 해(계단이 barrier나 면 바깥 가는 선의 바깥 면에 잡힌 경우).
    // 그 밖의 해(띠의 절반만 barrier로 본 해 등)와 두께가 찾는 한계에 붙은 해(면 바깥의 넓은 층을
    // barrier로 본 해)는 버리고 계단으로 찾은 면을 그대로 둔다.
    let o = wall_fit_opts(sc, p);
    let near = m.alpha.abs() <= 1.5;
    let outer = m.thick >= 1.0 && (m.alpha - m.thick).abs() <= 1.0;
    if !m.pinned || !(near || outer) || m.thick > o.thick_max - 0.5 {
        return None;
    }
    let slope = g.p1 + dir * m.beta;
    let y0 = g.p0 + dir * (m.alpha - m.beta * bands.umid);
    Some((
        FaceFit {
            line: LineY::new(y0, slope),
            x_start: face.x_start,
            x_end: face.x_end,
            method: EdgeMethod::Dispersion,
            contrast_dn: m.step_dn,
            barrier_px: (m.thick >= 1.0).then_some(m.thick),
        },
        m,
    ))
}

/// 벽마다 Cu 면을 마무리한다: 다른 벽에서 잰 띠(barrier)의 두께와 흐림을 모아 견주고,
/// Cu 면이 grain 밝기 차로 정해지지 않은 벽(벽을 따라 grain이 하나뿐인 벽 등)은 그 값을 받아 다시 맞춘다.
///
/// - 받을 값: 같은 pad의 다른 벽에서 정해진 맞춤의 두께·흐림(여럿이면 중앙값). 같은 pad에 없으면
///   다른 pad의 벽 것을 쓴다. 윗면·아랫면의 맞춤은 받지 않는다(면 바깥의 가는 선이나 보호층을 띠로 보는
///   일이 있어 벽의 barrier 두께로 쓰면 벽이 안쪽으로 치우친다).
/// - 정해진 벽이라도 두께가 같은 pad의 다른 맞춤 둘 이상과 1.25화소 넘게 다르면(벽과 나란한 grain 경계를
///   barrier로 본 경우) 받은 값으로 다시 맞춘다.
/// - 받을 값이 없으면 자기 맞춤을 쓰되 `unsure`로 표시한다.
fn borrow_models(
    ctx: &Ctx,
    sc: &Scale,
    p: &PadParams,
    parts: &mut [(Side, PadPart, Option<Refined>)],
    faces: &[(PadPart, EdgeModel)],
) {
    let n = parts.len();
    let w = (sc.barrier + 4 * sc.s + 2) as f64;
    // 처음 맞춤에서 정해진 것들(다시 맞춘 것은 남에게 주지 않는다).
    let firm: Vec<Option<EdgeModel>> = parts
        .iter()
        .map(|x| x.2.as_ref().and_then(|r| r.model).filter(|m| m.pinned))
        .collect();
    // 한 벽만 뚜렷한 띠를 쟀는데 같은 띠를 잰 벽·면은 없고, 띠가 없거나 반대 부호의 띠를 잰 벽·면이 있으면
    // 벽과 나란한 grain 경계(기둥 모양 grain의 첫 줄 등)를 띠로 보았을 수 있다. 위치는 그대로 두고
    // 확인을 받는다(그 벽에서 띠를 받은 벽이 있어도 영상 전체가 확인 필요가 된다). 견주는 면은 그 pad의
    // barrier 쪽 면이다.
    // 같은 띠로 치는 기준은 느슨하다: 띠가 있고 밝기 차의 부호가 같으면 된다(흐린 영상에서는 띠의 두께와
    // 밝기 차가 서로 맞바뀌어 값이 벽마다 다르게 나온다).
    let same_band = |a: &EdgeModel, b: &EdgeModel| b.thick >= 0.75 && a.band_dn * b.band_dn > 0.0;
    let mut conflict = vec![false; n];
    for i in 0..n {
        let Some(own) = firm[i] else { continue };
        if !(own.thick >= 1.0 && own.band_dn.abs() >= 0.25 * own.step_dn) {
            continue;
        }
        let others: Vec<EdgeModel> = (0..n)
            .filter(|&j| j != i)
            .filter_map(|j| firm[j])
            .chain(faces.iter().filter(|f| f.0 == parts[i].1).map(|f| f.1))
            .collect();
        let confirmed = others.iter().any(|m| same_band(&own, m));
        if !others.is_empty() && !confirmed {
            conflict[i] = true;
        }
    }
    for i in 0..n {
        if conflict[i]
            && let Some(r) = parts[i].2.as_mut()
        {
            r.conflict = true;
        }
    }
    for i in 0..n {
        let Some(r) = &parts[i].2 else { continue };
        let Some(own) = r.model else { continue };
        let Some((g, band)) = r.base else { continue };
        let part = parts[i].1;
        let same: Vec<EdgeModel> = (0..n)
            .filter(|&j| j != i && parts[j].1 == part)
            .filter_map(|j| firm[j])
            .collect();
        let other: Vec<EdgeModel> = (0..n)
            .filter(|&j| j != i && parts[j].1 != part)
            .filter_map(|j| firm[j])
            .collect();
        let donors = if same.is_empty() { &other } else { &same };
        let summarize = |ms: &[EdgeModel]| {
            let mut ts: Vec<f64> = ms.iter().map(|m| m.thick).collect();
            let mut ss: Vec<f64> = ms.iter().map(|m| m.sigma).collect();
            let mut bs: Vec<f64> = ms.iter().map(|m| m.band_dn).collect();
            let spread = |v: &[f64]| {
                v.iter().copied().fold(f64::NEG_INFINITY, f64::max)
                    - v.iter().copied().fold(f64::INFINITY, f64::min)
            };
            let (st, sb) = (spread(&ts), spread(&bs));
            (
                median(&mut ts),
                median(&mut ss),
                ms.len(),
                st,
                median(&mut bs),
                sb,
            )
        };
        let mut reference = (!donors.is_empty()).then(|| summarize(donors));
        let need = if !own.pinned {
            true
        } else {
            // 정해졌지만, 다른 벽 둘 이상이 서로 같은 띠(두께 1화소 안, 밝기 차 30% 안)를 쟀는데 이 벽만
            // 두께나 밝기가 크게 다르다(벽과 나란한 grain 경계나 약한 무늬를 띠로 본 경우).
            let all: Vec<EdgeModel> = same.iter().chain(other.iter()).copied().collect();
            let (t, _, k, st, bd, sb) = summarize(&all);
            let agree = k >= 2 && st <= 1.0 && sb <= 0.3 * bd.abs().max(p.min_dispersion_dn);
            let differs = (own.thick - t).abs() > 1.25
                || (t >= 0.75
                    && (own.band_dn - bd).abs() > 0.5 * bd.abs().max(p.min_dispersion_dn));
            if agree && differs {
                reference = Some(summarize(&all));
                true
            } else {
                false
            }
        };
        if !need {
            continue;
        }
        let Some(bands) = build_bands(ctx, &g, band, w + 1.0, 0.5) else {
            continue;
        };
        let refit = reference.and_then(|(t, sg, _, _, bd, _)| {
            fit_edge_model(
                &bands,
                &wall_fit_opts(sc, p),
                Some(Fixed {
                    thick: if t >= 0.75 { t } else { 0.0 },
                    sigma: sg,
                    band: Some(bd),
                }),
            )
        });
        let Some(r) = parts[i].2.as_mut() else {
            continue;
        };
        match refit {
            Some(m) => {
                // 받은 띠로도 Cu 면이 정해지지 않으면(띠와 Cu의 밝기가 같다) 확인이 필요하다.
                if !m.pinned {
                    r.unsure = true;
                }
                apply_model(r, &m, bands.umid);
            }
            None => {
                // 받을 측정이 없다: 자기 맞춤을 쓰되 확인이 필요하다.
                r.unsure = true;
                apply_model(r, &own, bands.umid);
            }
        }
    }
}

/// 위아래 pad의 턱(벽이 어긋나는 높이의 가로 Cu 면)을 직접 잰다. 돌려주는 것은 `(턱의 y, 잰 자리의 x)`.
///
/// 위 pad 벽과 아래 pad 벽 사이의 가로 띠에서, 벽의 꺾임으로 어림한 높이에 가장 가까운 가로 계단을 찾는다.
/// 어긋남이 작아 띠가 3화소보다 좁거나, 계단이 뚜렷하지 않거나, 띠마다 잰 높이가 흩어지면 `None`.
#[allow(clippy::too_many_arguments)]
fn measure_ledge(
    ctx: &Ctx,
    sc: &Scale,
    p: &PadParams,
    up: &CoarseWall,
    dn: &CoarseWall,
    k: &Kink,
    tilt: f64,
    left: bool,
) -> Option<(f64, f64)> {
    let (xu, xl) = (up.x_at(k.y), dn.x_at(k.y));
    let width = (xu - xl).abs();
    let m = (sc.s + 2) as f64;
    if !(width.is_finite() && width >= 2.0 * m + 3.0) {
        return None;
    }
    // 바깥 방향(왼쪽 벽은 -x, 오른쪽 벽은 +x).
    let o = if left { -1.0 } else { 1.0 };
    let lower_wider = (xl - xu) * o > 0.0;
    let x_out = if lower_wider { xl } else { xu };
    // 안쪽 모서리에는 틈(void)이 있을 수 있으므로 바깥쪽 70%만 쓴다.
    let xa = x_out - o * m;
    let xb = x_out - o * (m + 0.7 * (width - 2.0 * m)).max(m + 3.0);
    let (u0, u1) = (xa.min(xb), xa.max(xb));
    if u1 - u0 < 3.0 || u0 < 0.0 || u1 > ctx.w as f64 {
        return None;
    }
    // 아래 pad가 더 넓으면 턱은 아래 pad의 윗면(Cu가 아래), 위 pad가 더 넓으면 위 pad의 아랫면(Cu가 위).
    let dir = if lower_wider { 1.0 } else { -1.0 };
    let wy = k.tol + (sc.barrier + 2 * sc.s + 4) as f64;
    let xm = 0.5 * (u0 + u1);
    let g = EdgeGeom {
        wall: false,
        p0: k.y - tilt * xm,
        p1: tilt,
        u0,
        u1,
        dir,
    };
    let band = (((u1 - u0) as usize) / 4).clamp(1, 4 * sc.s);
    let b = build_bands(ctx, &g, band, wy + 1.0, 0.5)?;
    let edges = b.face_edges(wy, p.min_dispersion_dn, sc.barrier as f64);
    if edges.len() < 2 || 2 * edges.len() < b.count() {
        return None;
    }
    // 턱 바로 바깥에 절연막보다 밝지 않은 어두운 선이 있으면(그런 띠가 절반 이상) 안쪽 계단이 Cu 면이다.
    // 띠가 몇 개뿐이라 밝기가 띠마다 같은지로는 가릴 수 없으므로, 선이 바깥(절연막)보다 밝으면
    // Cu 안의 가로 줄로 보고 바깥쪽 계단을 쓴다.
    let dark_line = |e: &crate::profile::FaceEdge| {
        e.inner
            .is_some_and(|n| n.mid <= e.before + p.min_dispersion_dn && n.after > n.mid)
    };
    let n_inner = edges.iter().filter(|e| dark_line(e)).count();
    let use_inner = 2 * n_inner >= edges.len() && n_inner >= 2;
    let mut ts: Vec<f64> = edges
        .iter()
        .filter_map(|e| {
            if use_inner {
                e.inner.filter(|_| dark_line(e)).map(|n| n.t)
            } else {
                Some(e.t_outer)
            }
        })
        .collect();
    let t = median(&mut ts);
    let mut dev: Vec<f64> = ts.iter().map(|v| (v - t).abs()).collect();
    if median(&mut dev) > 1.0 || t.abs() > k.tol + 2.0 {
        return None;
    }
    Some((k.y + dir * t, xm))
}

/// 옆벽 바깥이 가로로 고른지 잰다. `(바깥의 블록 평균 범위, 안쪽의 블록 평균 범위)`의 행 중앙값.
fn outside_flatness(ctx: &Ctx, sc: &Scale, wall: &CoarseWall, left: bool) -> Option<(f64, f64)> {
    let k = sc.arm as isize;
    let off = (sc.barrier + 2 * sc.s) as isize;
    let (mut outs, mut ins) = (Vec::new(), Vec::new());
    let rows = sc.rows(ctx.h);
    for i in 0..rows {
        let (ya, yb, yc) = sc.row_band(i, ctx.h);
        if yc < wall.y0 || yc > wall.y1 {
            continue;
        }
        let xw = wall.x_at(yc).round() as isize;
        let spread = |outward: bool| -> Option<f64> {
            let sgn: isize = if outward == left { -1 } else { 1 };
            let (mut lo, mut hi, mut n) = (f64::INFINITY, f64::NEG_INFINITY, 0);
            for j in 0..6isize {
                let a = xw + sgn * (off + j * k);
                let b = a + sgn * k;
                let (x0, x1) = (a.min(b), a.max(b));
                if x0 < 0 || x1 > ctx.w as isize {
                    break;
                }
                let m = ctx.mean(x0, ya, x1, yb)?;
                lo = lo.min(m);
                hi = hi.max(m);
                n += 1;
            }
            if n >= 2 { Some(hi - lo) } else { None }
        };
        if let (Some(o), Some(inn)) = (spread(true), spread(false)) {
            outs.push(o);
            ins.push(inn);
        }
    }
    if outs.len() < 3 {
        return None;
    }
    Some((median(&mut outs), median(&mut ins)))
}

/// 면 바깥(아랫면이면 아래, 윗면이면 위)이 Cu처럼 가로로 고르지 않은지 본다.
/// 돌려주는 것은 `(바깥 띠의 가로 밝기 흩어짐, 안쪽 띠의 흩어짐)` (각각 칸 평균의 10~90% 범위, DN).
///
/// 절연막은 가로로 고르고 Cu는 grain마다 밝기가 다르다. 면 바깥이 안쪽만큼 고르지 않으면 pad가 그 면
/// 너머로 이어진다(접합 쌍의 한쪽 pad만 잡았거나 면을 pad 안의 가로 경계에 잡았다).
fn beyond_face(
    ctx: &Ctx,
    sc: &Scale,
    face: &FaceFit,
    below: bool,
    xl: f64,
    xr: f64,
) -> Option<(f64, f64)> {
    let k = (sc.arm as isize).max(2);
    let off = (sc.barrier + 2 * sc.s) as isize;
    let (x_lo, x_hi) = ((xl.ceil() as isize) + off, (xr.floor() as isize) - off);
    if x_hi - x_lo < 4 * k {
        return None;
    }
    let (mut outs, mut ins) = (Vec::new(), Vec::new());
    let mut x = x_lo;
    while x + k <= x_hi {
        let yf = face.line.y_at(x as f64 + 0.5 * k as f64).round() as isize;
        let sgn: isize = if below { 1 } else { -1 };
        let strip = |outward: bool| -> Option<f64> {
            let d = if outward { sgn } else { -sgn };
            let a = yf + d * off;
            let b = a + d * k;
            let (y0, y1) = (a.min(b), a.max(b));
            if y0 < 0 || y1 > ctx.h as isize || x < 0 || x + k > ctx.w as isize {
                return None;
            }
            ctx.mean(x, y0, x + k, y1)
        };
        if let (Some(o), Some(i)) = (strip(true), strip(false)) {
            outs.push(o);
            ins.push(i);
        }
        x += k;
    }
    if outs.len() < 4 {
        return None;
    }
    let range = |v: &mut Vec<f64>| {
        v.sort_by(|a, b| a.total_cmp(b));
        let n = v.len();
        v[(9 * (n - 1)).div_ceil(10)] - v[(n - 1) / 10]
    };
    Some((range(&mut outs), range(&mut ins)))
}

/// 좌우 가는 선의 짝을 맞춘다.
fn pair_ridges(
    left: &[&Ridge],
    right: &[&Ridge],
    lp: &SideProfile,
    rp: &SideProfile,
    tilt: f64,
    p: &PadParams,
) -> Vec<PairCand> {
    let dx = rp.xmid - lp.xmid;
    let tol_pair = p.bond_tolerance_px + 0.002 * dx.abs();
    let mut out = Vec::new();
    for l in left {
        for r in right {
            if l.r * r.r <= 0.0 {
                continue;
            }
            if (r.y - (l.y + tilt * dx)).abs() > tol_pair {
                continue;
            }
            let mut pts: Vec<Pt> = l.pts.clone();
            pts.extend(r.pts.iter().copied());
            let Ok(fit) = fit_line(&pts, FitAxis::YofX) else {
                continue;
            };
            if fit.slope.abs() > p.max_tilt_slope * 1.2 || fit.max_abs > p.bond_tolerance_px {
                continue;
            }
            out.push(PairCand {
                line: LineY::new(fit.intercept, fit.slope),
                left: l.pts.clone(),
                right: r.pts.clone(),
                max_res: fit.max_abs,
                rms: fit.rms,
                strength: l.r.abs().min(r.r.abs()),
                supported: false,
            });
        }
    }
    out
}

/// 선이 옆벽의 꺾임 높이와 맞는지.
fn supported_by(line: &LineY, kinks: &[Kink]) -> bool {
    !kinks.is_empty() && kinks.iter().all(|k| (line.y_at(k.x) - k.y).abs() <= k.tol)
}

/// Cu pad의 바깥 윤곽과 접합선을 찾는다.
///
/// 받는 것: 데이터 바를 잘라 낸 8비트 영상, 설정, 유형 지정(`None`이면 자동 판정).
/// 돌려주는 것: [`PadDetection`]. 잘못된 영상(빈 영상, 길이가 맞지 않는 자료, 너무 작은 영상)이나
/// pad가 없는 영상에도 panic하지 않고 `outline_status`가 `NotFound`인 결과(영상 가운데의 기본 사각형)를 돌려준다.
///
/// 같은 영상과 설정이면 언제나 같은 결과가 나온다(한 스레드에서 정해진 순서로 계산한다).
pub fn detect_pad(gray: &Gray8, params: &PadParams, kind_hint: Option<PadKind>) -> PadDetection {
    let p = sanitized(params);
    let (w, h) = (gray.w, gray.h);
    let mut debug = DebugInfo::default();
    let Some(ctx) = Ctx::new(gray) else {
        return not_found(
            w,
            h,
            kind_hint,
            "영상이 비었거나 자료 길이가 맞지 않거나 너무 큽니다.",
            debug,
        );
    };
    let sc = Scale::new(w, &p);
    debug.grid_px = sc.s;
    if w < 4 * (sc.arm + sc.gap) || h < 16 * sc.s {
        return not_found(
            w,
            h,
            kind_hint,
            "영상이 너무 작아 pad를 찾을 수 없습니다.",
            debug,
        );
    }

    // 1) 거친 옆벽.
    let (thr, _sigma, range) = edge_threshold(&ctx, &sc, &p);
    debug.edge_threshold_dn = thr;
    let lc = scan_side(&ctx, &sc, thr, true);
    let rc = scan_side(&ctx, &sc, thr, false);
    debug.left_candidates = lc.iter().map(|c| Pt::new(c.x, c.y)).collect();
    debug.right_candidates = rc.iter().map(|c| Pt::new(c.x, c.y)).collect();
    let mut lw = fit_walls(&lc, &sc, &p, w, h);
    let mut rw = fit_walls(&rc, &sc, &p, w, h);
    // 좌우 벽은 같은 높이 범위에 있어야 한다. 한쪽이 다른 쪽과 거의 겹치지 않으면(pad 위아래의 다른
    // 세로 경계를 잡은 것) 더 길게 잡힌 쪽의 높이 범위 안에 있는 후보점만으로 다시 맞춘다.
    {
        let extent = |ws: &[CoarseWall]| -> Option<(f64, f64)> {
            let a = ws.iter().map(|c| c.y0).fold(f64::INFINITY, f64::min);
            let b = ws.iter().map(|c| c.y1).fold(f64::NEG_INFINITY, f64::max);
            (b > a).then_some((a, b))
        };
        if let (Some((la, lb)), Some((ra, rb))) = (extent(&lw), extent(&rw)) {
            let overlap = lb.min(rb) - la.max(ra);
            let (ll, rl) = (lb - la, rb - ra);
            if overlap < 0.5 * ll.max(rl) {
                let margin = (4 * sc.s) as f64;
                let within =
                    |cs: &[crate::walls::Cand], a: f64, b: f64| -> Vec<crate::walls::Cand> {
                        cs.iter()
                            .filter(|c| c.y >= a - margin && c.y <= b + margin)
                            .cloned()
                            .collect()
                    };
                if ll >= rl {
                    let again = fit_walls(&within(&rc, la, lb), &sc, &p, w, h);
                    if !again.is_empty() {
                        rw = again;
                    }
                } else {
                    let again = fit_walls(&within(&lc, ra, rb), &sc, &p, w, h);
                    if !again.is_empty() {
                        lw = again;
                    }
                }
            }
        }
    }
    if lw.is_empty() && rw.is_empty() {
        return not_found(
            w,
            h,
            kind_hint,
            "pad 옆벽(길게 이어지는 세로 경계)을 찾지 못했습니다. 윤곽의 꼭짓점을 끌어 pad에 맞춰 주세요.",
            debug,
        );
    }
    let mut reasons: Vec<String> = Vec::new();
    let (mut left_border, mut right_border) = (false, false);
    if lw.is_empty() {
        left_border = true;
        let (y0, y1) = (rw[0].y0, rw[rw.len() - 1].y1);
        lw.push(CoarseWall {
            a: 0.0,
            b: 0.0,
            y0,
            y1,
            n_points: 0,
            n_inliers: 0,
            rms: 0.0,
        });
        reasons.push(
            "왼쪽 옆벽을 찾지 못해 영상 왼쪽 테두리를 썼습니다(pad가 영상 밖으로 나갔을 수 있습니다).".to_string(),
        );
    }
    if rw.is_empty() {
        right_border = true;
        let (y0, y1) = (lw[0].y0, lw[lw.len() - 1].y1);
        rw.push(CoarseWall {
            a: w as f64,
            b: 0.0,
            y0,
            y1,
            n_points: 0,
            n_inliers: 0,
            rms: 0.0,
        });
        reasons.push(
            "오른쪽 옆벽을 찾지 못해 영상 오른쪽 테두리를 썼습니다(pad가 영상 밖으로 나갔을 수 있습니다).".to_string(),
        );
    }
    // 좌우가 뒤집힌 결과(왼쪽 벽이 오른쪽 벽보다 오른쪽)는 pad가 아니다.
    {
        let ym = 0.5 * (lw[0].y0.min(rw[0].y0) + lw[lw.len() - 1].y1.max(rw[rw.len() - 1].y1));
        let xl = lw.iter().map(|s| s.x_at(ym)).fold(f64::INFINITY, f64::min);
        let xr = rw
            .iter()
            .map(|s| s.x_at(ym))
            .fold(f64::NEG_INFINITY, f64::max);
        if xr - xl < (4 * sc.arm) as f64 {
            return not_found(
                w,
                h,
                kind_hint,
                "좌우 옆벽 사이가 너무 좁아 pad로 볼 수 없습니다. 윤곽의 꼭짓점을 끌어 pad에 맞춰 주세요.",
                debug,
            );
        }
    }

    let y_top_est = lw[0].y0.min(rw[0].y0);
    let y_bot_est = lw[lw.len() - 1].y1.max(rw[rw.len() - 1].y1);
    let pad_h_est = (y_bot_est - y_top_est).max(1.0);

    // 2) 윗면·아랫면.
    let (lu, ru) = (lw[0], rw[0]);
    let (ll, rl) = (lw[lw.len() - 1], rw[rw.len() - 1]);
    // 넓은 창에서 찾은 면이 옆벽이 끝나는 높이와 맞지 않거나 좌우 옆벽이 끝나는 높이가 서로 다르면,
    // 안쪽(pad 쪽) 끝 높이 둘레의 좁은 창에서 다시 찾아 그쪽에 면이 있으면 그것을 쓴다.
    // (위아래의 다른 층 경계를 면으로 잡는 것을 막는다.)
    let face_tol = ((10 * sc.s) as f64).max(0.06 * pad_h_est);
    let mut face_doubt = [false; 2];
    let mut search_face = |is_top: bool| -> Option<(LineY, f64, f64, EdgeFit)> {
        let (el, er, wl_, wr_) = if is_top {
            (lw[0].y0, rw[0].y0, lu, ru)
        } else {
            (lw[lw.len() - 1].y1, rw[rw.len() - 1].y1, ll, rl)
        };
        let (e_out, e_in) = if is_top {
            (el.min(er), el.max(er))
        } else {
            (el.max(er), el.min(er))
        };
        let xmid = 0.5 * (wl_.x_at(e_out) + wr_.x_at(e_out));
        let wide = find_face(
            &ctx,
            &sc,
            &p,
            e_out,
            wl_.x_at(e_out),
            wr_.x_at(e_out),
            pad_h_est,
            is_top,
        );
        let dist = |f: &Option<(LineY, f64, f64, EdgeFit)>, e: f64| -> f64 {
            f.as_ref()
                .map_or(f64::INFINITY, |(l, ..)| (l.y_at(xmid) - e).abs())
        };
        let wide_ok = dist(&wide, e_out).min(dist(&wide, e_in)) <= face_tol;
        if wide_ok && (e_in - e_out).abs() <= face_tol {
            return wide;
        }
        let narrow_h = (30 * sc.s) as f64;
        let near_in = find_face(
            &ctx,
            &sc,
            &p,
            e_in,
            wl_.x_at(e_in),
            wr_.x_at(e_in),
            narrow_h,
            is_top,
        );
        if dist(&near_in, e_in) <= face_tol {
            return near_in;
        }
        if wide_ok {
            return wide;
        }
        let near_out = find_face(
            &ctx,
            &sc,
            &p,
            e_out,
            wl_.x_at(e_out),
            wr_.x_at(e_out),
            narrow_h,
            is_top,
        );
        if dist(&near_out, e_out) <= face_tol {
            return near_out;
        }
        face_doubt[usize::from(!is_top)] = true;
        wide
    };
    let top_found = search_face(true);
    let bot_found = search_face(false);
    if face_doubt[0] {
        reasons.push(
            "pad 윗면의 높이가 옆벽이 끝나는 높이와 맞지 않습니다. 윗변의 꼭짓점을 확인해 주세요."
                .to_string(),
        );
    }
    if face_doubt[1] {
        reasons.push("pad 아랫면의 높이가 옆벽이 끝나는 높이와 맞지 않습니다. 아랫변의 꼭짓점을 확인해 주세요.".to_string());
    }
    let mut tilts: Vec<f64> = Vec::new();
    if let Some((l, ..)) = &top_found {
        tilts.push(l.slope);
    }
    if let Some((l, ..)) = &bot_found {
        tilts.push(l.slope);
    }
    let tilt_prior = if tilts.is_empty() {
        None
    } else {
        Some(tilts.iter().sum::<f64>() / tilts.len() as f64)
    };
    let tilt = tilt_prior.unwrap_or(0.0);
    let xc_pad = 0.5 * (lu.x_at(y_top_est) + ru.x_at(y_top_est));
    let make_face =
        |found: &Option<(LineY, f64, f64, EdgeFit)>, y_est: f64, xa: f64, xb: f64| -> FaceFit {
            match found {
                Some((line, x0, x1, f)) => FaceFit {
                    line: *line,
                    x_start: *x0,
                    x_end: *x1,
                    method: f.method,
                    contrast_dn: f.contrast,
                    barrier_px: f.barrier_px,
                },
                None => FaceFit {
                    line: LineY::new(y_est.clamp(0.0, h as f64) - tilt * xc_pad, tilt),
                    x_start: xa,
                    x_end: xb,
                    method: EdgeMethod::Fallback,
                    contrast_dn: 0.0,
                    barrier_px: None,
                },
            }
        };
    let top = make_face(
        &top_found,
        y_top_est,
        lu.x_at(y_top_est),
        ru.x_at(y_top_est),
    );
    let bottom = make_face(
        &bot_found,
        y_bot_est,
        ll.x_at(y_bot_est),
        rl.x_at(y_bot_est),
    );
    if top.method == EdgeMethod::Fallback {
        reasons.push(
            "pad 윗면을 찾지 못해 옆벽이 끝나는 높이를 썼습니다. 윗변의 꼭짓점을 확인해 주세요."
                .to_string(),
        );
    }
    if bottom.method == EdgeMethod::Fallback {
        reasons.push(
            "pad 아랫면을 찾지 못해 옆벽이 끝나는 높이를 썼습니다. 아랫변의 꼭짓점을 확인해 주세요.".to_string(),
        );
    }
    let y_top_c = top.line.y_at(xc_pad);
    let y_bot_c = bottom.line.y_at(xc_pad);
    let pad_h = y_bot_c - y_top_c;
    if !(pad_h.is_finite() && pad_h >= (4 * sc.s) as f64) {
        return not_found(
            w,
            h,
            kind_hint,
            "pad의 윗면과 아랫면이 구분되지 않습니다. 윤곽의 꼭짓점을 끌어 pad에 맞춰 주세요.",
            debug,
        );
    }

    // 3) 옆벽 모형: 원본 해상도에서 띠마다 벽 위치를 재고, 직선 하나인지 꺾이거나 어긋나는 두 직선인지 정한다.
    let model = |coarse: &[CoarseWall],
                 left: bool,
                 border: bool|
     -> (Vec<CoarseWall>, Option<Kink>, Vec<WallPt>) {
        if border {
            return (coarse.to_vec(), None, Vec::new());
        }
        let xm = coarse[0].x_at(0.5 * (y_top_c + y_bot_c));
        let (yt, yb) = (top.line.y_at(xm), bottom.line.y_at(xm));
        let pts = wall_points(&ctx, &sc, &p, coarse, yt, yb, left);
        match model_wall(&pts, yt, yb, &coarse[0]) {
            Some((mut segs, kink)) => {
                // 후보점 수와 잔차는 거친 조각의 것을 물려받는다.
                if segs.len() == coarse.len() {
                    for (sg, c) in segs.iter_mut().zip(coarse) {
                        sg.n_points = c.n_points;
                        sg.n_inliers = c.n_inliers;
                        sg.rms = c.rms;
                    }
                }
                (segs, kink, pts)
            }
            None => (coarse.to_vec(), kink_of(coarse, &sc), pts),
        }
    };
    let coarse_rms = |segs: &[CoarseWall]| segs.iter().map(|s| s.rms).fold(0.0f64, f64::max);
    let (lw_rms, rw_rms) = (coarse_rms(&lw), coarse_rms(&rw));
    let (lw_hough, rw_hough) = (lw.clone(), rw.clone());
    let (mut lw, kink_l, l_pts) = model(&lw, true, left_border);
    let (mut rw, kink_r, r_pts) = model(&rw, false, right_border);
    // 벽이 어긋나는 곳이면 위아래 pad의 턱(가로 Cu 면)을 직접 재서 꺾임 높이를 정밀하게 고친다.
    let ledge = |segs: &mut Vec<CoarseWall>, kink: Option<Kink>, left: bool| -> Option<Kink> {
        let k = kink?;
        if segs.len() != 2 {
            return Some(k);
        }
        let tilt0 = tilt_prior.unwrap_or(0.0);
        match measure_ledge(&ctx, &sc, &p, &segs[0], &segs[1], &k, tilt0, left) {
            Some((y, x)) => {
                segs[0].y1 = y;
                segs[1].y0 = y;
                Some(Kink {
                    y,
                    x,
                    tol: p.bond_tolerance_px,
                    precise: true,
                })
            }
            None => Some(k),
        }
    };
    let kink_l = ledge(&mut lw, kink_l, true);
    let kink_r = ledge(&mut rw, kink_r, false);
    // 다듬은 벽의 가로 범위로 윗면·아랫면을 다시 잰다(거친 벽이 pad 밖의 다른 세로 경계를 잡았으면
    // 처음 잰 면에 pad 밖 구간이 섞여 있다). 처음 잰 높이 둘레의 좁은 창에서만 찾는다.
    let refind =
        |face: &FaceFit, wl: &CoarseWall, wr: &CoarseWall, is_top: bool| -> Option<FaceFit> {
            if face.method == EdgeMethod::Fallback {
                return None;
            }
            let y = face.line.y_at(xc_pad);
            let (xl, xr) = (wl.x_at(y), wr.x_at(y));
            let (line, x0, x1, f) =
                find_face(&ctx, &sc, &p, y, xl, xr, (30 * sc.s) as f64, is_top)?;
            if (line.y_at(xc_pad) - y).abs() > face_tol {
                return None;
            }
            Some(FaceFit {
                line,
                x_start: x0,
                x_end: x1,
                method: f.method,
                contrast_dn: f.contrast,
                barrier_px: f.barrier_px,
            })
        };
    let top = refind(&top, &lw[0], &rw[0], true).unwrap_or(top);
    let bottom = refind(&bottom, &lw[lw.len() - 1], &rw[rw.len() - 1], false).unwrap_or(bottom);
    // 면에 경계 모형을 맞춰 Cu 면을 다시 정한다(면 바깥의 가는 선이나 barrier가 흐림에 묻혀 있어도
    // grain마다 밝기가 다른 Cu가 시작되는 자리가 정해진다). 계단으로 찾은 면에서 멀리 가지는 않는다.
    let (top, top_model) = match face_model(&ctx, &sc, &p, &top, true) {
        Some((f, m)) => (f, Some(m)),
        None => (top, None),
    };
    let (bottom, bottom_model) = match face_model(&ctx, &sc, &p, &bottom, false) {
        Some((f, m)) => (f, Some(m)),
        None => (bottom, None),
    };
    let y_top_c = top.line.y_at(xc_pad);
    let y_bot_c = bottom.line.y_at(xc_pad);
    let pad_h = y_bot_c - y_top_c;
    if !(pad_h.is_finite() && pad_h >= (4 * sc.s) as f64) {
        return not_found(
            w,
            h,
            kind_hint,
            "pad의 윗면과 아랫면이 구분되지 않습니다. 윤곽의 꼭짓점을 끌어 pad에 맞춰 주세요.",
            debug,
        );
    }
    debug.wall_points = l_pts
        .iter()
        .chain(&r_pts)
        .map(|q| Pt::new(q.x, q.y))
        .collect();
    let kinks: Vec<Kink> = kink_l.iter().chain(kink_r.iter()).copied().collect();
    let kink_line: Option<LineY> = match (kink_l, kink_r) {
        // 양쪽 턱을 직접 쟀고 두 높이를 잇는 기울기가 윗면·아랫면의 기울기와 맞으면 두 점을 잇는다.
        (Some(a), Some(b))
            if a.precise
                && b.precise
                && (b.x - a.x).abs() > 1.0
                && ((b.y - a.y) / (b.x - a.x) - tilt).abs() <= 0.01
                && ((b.y - a.y) / (b.x - a.x)).abs() <= p.max_tilt_slope =>
        {
            let slope = (b.y - a.y) / (b.x - a.x);
            Some(LineY::new(a.y - slope * a.x, slope))
        }
        (Some(a), Some(b)) => {
            // 정확한 쪽에 무게를 더 두고, 기울기는 윗면·아랫면에서 잰 값을 쓴다.
            let (wa, wb) = (1.0 / (a.tol * a.tol), 1.0 / (b.tol * b.tol));
            let xm = (wa * a.x + wb * b.x) / (wa + wb);
            let ym = (wa * (a.y - tilt * (a.x - xm)) + wb * (b.y - tilt * (b.x - xm))) / (wa + wb);
            Some(LineY::new(ym - tilt * xm, tilt))
        }
        (Some(k), None) | (None, Some(k)) => Some(LineY::new(k.y - tilt * k.x, tilt)),
        (None, None) => None,
    };
    let kinks_consistent = match (kink_l, kink_r) {
        (Some(a), Some(b)) => ((b.y - a.y) - tilt * (b.x - a.x)).abs() <= a.tol + b.tol,
        _ => false,
    };

    // 4) 양옆 절연막의 세로 윤곽.
    let wall_gap = sc.barrier + p.bond_wall_gap * sc.s;
    let block_w = (8 * sc.s).max(4);
    let left_profile = if left_border {
        None
    } else {
        let xmin = lw
            .iter()
            .map(|s| s.x_at(s.y0).min(s.x_at(s.y1)))
            .fold(f64::INFINITY, f64::min);
        let x1 = xmin.floor() - wall_gap as f64;
        if x1 >= (sc.s + block_w) as f64 {
            side_profile(
                &ctx,
                sc.s,
                x1 as usize,
                block_w,
                tilt_prior,
                p.max_tilt_slope,
            )
        } else {
            None
        }
    };
    let right_profile = if right_border {
        None
    } else {
        let xmax = rw
            .iter()
            .map(|s| s.x_at(s.y0).max(s.x_at(s.y1)))
            .fold(f64::NEG_INFINITY, f64::max);
        let x0 = xmax.ceil() + wall_gap as f64;
        if x0 >= 0.0 && x0 + (block_w + sc.s) as f64 <= w as f64 {
            side_profile(
                &ctx,
                x0 as usize,
                w - sc.s,
                block_w,
                tilt_prior,
                p.max_tilt_slope,
            )
        } else {
            None
        }
    };
    let tilt = match tilt_prior {
        Some(t) => t,
        None => {
            let ts: Vec<f64> = left_profile
                .iter()
                .chain(right_profile.iter())
                .map(|s| s.tilt)
                .collect();
            if ts.is_empty() {
                0.0
            } else {
                ts.iter().sum::<f64>() / ts.len() as f64
            }
        }
    };

    // 가는 선 후보: pad 윗면·아랫면 높이 근처는 접합선 후보에서 뺀다.
    let face_margin = (p.bond_face_margin * pad_h).max((3 * sc.s) as f64);
    let mid_ridges = |sp: &Option<SideProfile>| -> (Vec<Ridge>, Vec<Ridge>) {
        let Some(sp) = sp else {
            return (Vec::new(), Vec::new());
        };
        let all = sp.ridges(&p);
        let yt = top.line.y_at(sp.xmid);
        let yb = bottom.line.y_at(sp.xmid);
        let mid = all
            .iter()
            .filter(|r| r.y > yt + face_margin && r.y < yb - face_margin)
            .cloned()
            .collect();
        (all, mid)
    };
    let (l_all, l_mid) = mid_ridges(&left_profile);
    let (r_all, r_mid) = mid_ridges(&right_profile);
    if let Some(sp) = &left_profile {
        debug.left_lines = l_all.iter().map(|r| (Pt::new(sp.xmid, r.y), r.r)).collect();
    }
    if let Some(sp) = &right_profile {
        debug.right_lines = r_all.iter().map(|r| (Pt::new(sp.xmid, r.y), r.r)).collect();
    }
    let mut pairs = match (&left_profile, &right_profile) {
        (Some(lp), Some(rp)) => {
            let l: Vec<&Ridge> = l_mid.iter().collect();
            let r: Vec<&Ridge> = r_mid.iter().collect();
            pair_ridges(&l, &r, lp, rp, tilt, &p)
        }
        _ => Vec::new(),
    };
    for pc in pairs.iter_mut() {
        pc.supported = supported_by(&pc.line, &kinks);
    }

    // 5) 유형 판정.
    let (mut score_b, mut score_s) = (0.0f64, 0.0f64);
    let mut kind_reasons: Vec<String> = Vec::new();
    let any_ledge = kinks.iter().any(|k| k.precise);
    if kink_l.is_some() && kink_r.is_some() {
        if kinks_consistent {
            score_b += 2.0;
            kind_reasons.push(
                "좌우 옆벽이 같은 높이에서 꺾이거나 어긋납니다(위아래 pad가 만나는 곳)."
                    .to_string(),
            );
        } else {
            score_b += 1.0;
            kind_reasons.push("좌우 옆벽이 꺾이지만 높이가 서로 다릅니다.".to_string());
        }
    } else if !kinks.is_empty() {
        score_b += 1.5;
        kind_reasons.push("한쪽 옆벽이 꺾이거나 어긋납니다.".to_string());
    }
    if any_ledge {
        score_b += 1.0;
        kind_reasons.push(
            "옆벽이 어긋난 자리에 위아래 pad가 만나는 가로 Cu 면(턱)이 있습니다.".to_string(),
        );
    }
    if !pairs.is_empty() {
        score_b += 1.0;
        if pairs.iter().any(|pc| pc.supported) {
            score_b += 0.5;
        }
        kind_reasons
            .push("pad 양옆 절연막에 pad 높이 중간을 지나는 가는 가로 선이 있습니다.".to_string());
    }
    // 윗면 높이에 꼭 맞춰 양옆의 밝기가 계단처럼 바뀌면 보호층(pad 윗면 바로 위에 영상 폭 전체로 깔린 층)의
    // 단서다. 계단이 윗면에서 떨어져 있으면 접합 쌍 위쪽의 다른 층이다. 아랫면 높이에도 같은 계단이 있으면
    // 위아래 대칭인 절연막 층으로 보고 단서로 치지 않는다.
    let step_arm = 8 * sc.s;
    let step_tol = (2 * sc.s + 2) as f64;
    let mut top_steps: Vec<(f64, f64, f64)> = Vec::new(); // (계단, 판정 문턱, 윗면에서 떨어진 거리)
    let mut bottom_step_like = false;
    for sp in left_profile.iter().chain(right_profile.iter()) {
        let sigma_step = sp.sigma * (2.0 / step_arm as f64).sqrt();
        let big = p.protective_step_dn.max(0.08 * range).max(8.0 * sigma_step);
        let yt = top.line.y_at(sp.xmid);
        // 윗면 둘레에서 계단이 가장 큰 높이를 찾는다.
        let reach = (sc.barrier + 4 * sc.s) as isize;
        let mut best: Option<(f64, f64)> = None;
        for dy in -reach..=reach {
            if let Some(v) = sp.step_at(yt + dy as f64, sc.s, step_arm)
                && best.is_none_or(|(b, _)| v.abs() > b.abs())
            {
                best = Some((v, dy as f64));
            }
        }
        if let Some((v, dy)) = best {
            top_steps.push((v, big, dy.abs()));
        }
        let yb = bottom.line.y_at(sp.xmid);
        for dy in -(step_tol as isize)..=(step_tol as isize) {
            if let Some(v) = sp.step_at(yb + dy as f64, sc.s, step_arm)
                && v.abs() >= big
            {
                bottom_step_like = true;
            }
        }
    }
    let n_sides = left_profile.iter().chain(right_profile.iter()).count();
    let mut protective_like = false;
    if !top_steps.is_empty() && top_steps.len() == n_sides && top.method != EdgeMethod::Fallback {
        let all_big = top_steps.iter().all(|&(v, big, _)| v.abs() >= big);
        let same_sign = top_steps.iter().all(|&(v, _, _)| v * top_steps[0].0 > 0.0);
        let all_flat = top_steps.iter().all(|&(v, big, _)| v.abs() < 0.35 * big);
        let at_face = top_steps.iter().all(|&(_, _, d)| d <= step_tol);
        if all_big && same_sign && at_face && !bottom_step_like {
            protective_like = true;
            score_s += 1.5;
            kind_reasons.push(
                "pad 윗면 높이에 꼭 맞춰 양옆 밝기가 계단처럼 바뀝니다(윗면 바로 위에 영상 폭 전체로 깔린 보호층)."
                    .to_string(),
            );
        } else if all_flat {
            score_b += 1.5;
            kind_reasons.push(
                "pad 윗면 높이에서 양옆 절연막이 그대로 이어집니다(보호층이 없습니다).".to_string(),
            );
        } else if all_big && same_sign && !at_face {
            score_b += 0.5;
            kind_reasons.push(
                "pad 위쪽의 층이 윗면에서 떨어져 있습니다(보호층이 아닌 다른 층).".to_string(),
            );
        }
    }
    let one_trapezoid = lw.len() == 1
        && rw.len() == 1
        && !left_border
        && !right_border
        && lw[0].b > 0.02
        && rw[0].b < -0.02;
    if one_trapezoid {
        score_s += 1.5;
        kind_reasons.push("옆벽이 아래로 갈수록 안으로 좁아지는 사다리꼴 하나입니다.".to_string());
    }
    debug.kind_scores = (score_b, score_s);
    let (kind, kind_status) = match kind_hint {
        Some(k) => {
            kind_reasons.insert(0, "사용자가 지정한 유형입니다.".to_string());
            (k, Confidence::Sure)
        }
        None => {
            let kind = if score_b > score_s {
                PadKind::Bonded
            } else {
                PadKind::Single
            };
            // 접합 쌍은 위아래 pad가 만나는 단서(벽의 꺾임·턱)가 있어야, 단독 pad는 보호층 단서가 있고
            // 벽에 꺾임이 전혀 없어야 확신한다.
            let sure = (score_b - score_s).abs() >= 1.5
                && match kind {
                    // 양쪽 벽에서 턱을 직접 쟀고 두 높이가 한 가로 선에 놓일 때만 접합 쌍으로 확신한다
                    // (한쪽 벽만 꺾인 것은 벽에 붙은 줄무늬나 영상 가장자리로도 생긴다).
                    PadKind::Bonded => {
                        kinks.len() == 2
                            && kinks.iter().all(|k| k.precise)
                            && kinks_consistent
                            && !protective_like
                            && score_b >= 2.0
                    }
                    PadKind::Single => {
                        protective_like && kinks.is_empty() && pairs.is_empty() && score_s >= 1.5
                    }
                };
            if !sure {
                kind_reasons
                    .push("근거가 모자라거나 서로 어긋납니다. 유형을 확인해 주세요.".to_string());
            }
            (
                kind,
                if sure {
                    Confidence::Sure
                } else {
                    Confidence::NeedsConfirm
                },
            )
        }
    };

    // 6) 접합선.
    let bond = if kind == PadKind::Single {
        BondLine::not_applicable()
    } else {
        decide_bond(
            &p,
            &pairs,
            (&l_mid, left_profile.as_ref()),
            (&r_mid, right_profile.as_ref()),
            &kinks,
            kink_line,
            tilt,
            (xc_pad, y_top_c, y_bot_c),
            sc.s,
        )
    };

    // 7) 옆벽 다듬기와 윤곽 다각형.
    let trim = ((sc.barrier + 2 * sc.s + 2) as f64).max(0.03 * pad_h);
    // 접합선이 확정되지 않았고 옆벽이 꺾이는 높이를 알면, 윤곽은 꺾이는 높이에서 나눈다(벽이 실제로 바뀌는 곳).
    let split_line = if kind == PadKind::Bonded {
        if bond.status == BondStatus::Auto {
            bond.best_line()
        } else {
            kink_line.or(bond.best_line())
        }
    } else {
        None
    };
    // 접합선이 확정되지 않았어도 턱을 직접 잰 높이에서 나눴으면 접합면 높이의 꼭짓점은 믿을 수 있다.
    let split_precise = bond.status == BondStatus::Auto || (kink_line.is_some() && any_ledge);
    let mut walls: Vec<WallFit> = Vec::new();
    let mut refine_failed = false;
    let mut methods_disagree = false;
    let mut wall_notes: Vec<String> = Vec::new();
    // 한쪽 벽의 한 부분을 다듬는다. `(a, b)`와 기록.
    let prep = |side: Side, coarse: &CoarseWall, y0: f64, y1: f64, border: bool| {
        if border {
            return None;
        }
        let left = side == Side::Left;
        let pts: &[WallPt] = if left { &l_pts } else { &r_pts };
        refine_wall(&ctx, &sc, &p, pts, coarse, y0 + trim, y1 - trim, left)
    };
    let mut do_wall = |side: Side,
                       part: PadPart,
                       coarse: &CoarseWall,
                       y0: f64,
                       y1: f64,
                       border: bool,
                       refined: Option<Refined>|
     -> (f64, f64) {
        let left = side == Side::Left;
        let (a, b, method, contrast, barrier_px) = match refined {
            Some(r) => {
                if r.outside_texture {
                    methods_disagree = true;
                }
                let name = if left { "왼쪽" } else { "오른쪽" };
                let part_name = match part {
                    PadPart::Single => "",
                    PadPart::Upper => " 위쪽",
                    PadPart::Lower => " 아래쪽",
                };
                // 띠(barrier)가 있는 벽에서는 계단이 띠의 바깥 면과 Cu 면에 나뉘어 잡혀 한 직선에 놓이지 않는다.
                // 경계 모형이 그 띠를 자기 힘으로 정했고 띠의 대부분이 모형에 맞으면 이 의심은 설명된 것이다.
                let explained = r.model.is_some_and(|m| {
                    m.pinned && !m.borrowed && m.thick >= 1.0 && 4 * m.n_used >= 3 * m.n_bands
                });
                if r.suspect_frac > 0.25 && !explained {
                    wall_notes.push(format!(
                        "{name}{part_name} 옆벽에서 잰 위치의 {:.0}%가 한 직선에 놓이지 않거나 경계가 한쪽으로 번져 있습니다(가는 세로 줄무늬가 벽에 붙어 있을 수 있습니다). 옆벽 위치를 확인해 주세요.",
                        100.0 * r.suspect_frac
                    ));
                }
                if r.conflict {
                    wall_notes.push(format!(
                        "{name}{part_name} 옆벽에서만 벽을 따라 밝기가 다른 띠가 보입니다(다른 옆벽에는 없습니다). barrier인지 벽과 나란한 grain 경계인지 가리지 못했습니다. 옆벽 위치를 확인해 주세요."
                    ));
                }
                if r.unsure {
                    wall_notes.push(format!(
                        "{name}{part_name} 옆벽을 따라 Cu의 밝기가 한결같아 barrier와 Cu의 경계를 가리지 못했습니다(barrier가 윤곽에 들어갔을 수 있습니다). 옆벽 위치를 확인해 주세요."
                    ));
                }
                // 큰 창으로 잰 거친 직선(가는 줄무늬에 덜 흔들리는 독립된 측정)과 견준다.
                let (ya, yb) = (y0 + trim, y1 - trim);
                let hough: &[CoarseWall] = if left { &lw_hough } else { &rw_hough };
                let mut best: Option<(f64, f64, f64)> = None; // (겹친 길이, 겹친 범위)
                for hseg in hough {
                    let (oa, ob) = (ya.max(hseg.y0), yb.min(hseg.y1));
                    if hseg.n_inliers >= 8 && ob - oa > best.map_or(0.0, |b| b.0) {
                        best = Some((ob - oa, oa, ob));
                    }
                }
                if let Some((len, oa, ob)) = best
                    && len >= 0.5 * (yb - ya)
                    && let Some(hseg) = hough
                        .iter()
                        .find(|hseg| hseg.y0 <= oa + 1e-9 && hseg.y1 >= ob - 1e-9)
                {
                    let shift = r.barrier_px.unwrap_or(0.0);
                    let da = (r.a + r.b * oa - hseg.x_at(oa)).abs();
                    let db = (r.a + r.b * ob - hseg.x_at(ob)).abs();
                    let d = da.max(db);
                    if d > (1.25 * sc.s as f64).max(2.0) + shift {
                        wall_notes.push(format!(
                            "{name}{part_name} 옆벽을 넓은 창과 좁은 창으로 잰 위치가 {d:.1}픽셀 다릅니다. 옆벽 위치를 확인해 주세요."
                        ));
                    }
                }
                (r.a, r.b, r.method, r.contrast, r.barrier_px)
            }
            None => {
                if !border {
                    refine_failed = true;
                }
                (
                    coarse.a,
                    coarse.b,
                    if border {
                        EdgeMethod::Fallback
                    } else {
                        EdgeMethod::Coarse
                    },
                    0.0,
                    None,
                )
            }
        };
        walls.push(WallFit {
            side,
            part,
            x0: a,
            slope: b,
            y_start: y0,
            y_end: y1,
            n_points: coarse.n_points,
            n_inliers: coarse.n_inliers,
            rms: coarse.rms,
            method,
            contrast_dn: contrast,
            barrier_px,
        });
        (a, b)
    };
    let longest = |segs: &[CoarseWall]| -> CoarseWall {
        let mut best = segs[0];
        for s in segs {
            if s.n_inliers > best.n_inliers {
                best = *s;
            }
        }
        best
    };
    let inset = p.outline_inset_px;
    let top_in = LineY::new(top.line.y0 + inset, top.line.slope);
    let bot_in = LineY::new(bottom.line.y0 - inset, bottom.line.slope);
    let (mut pts, mut roles): (Vec<Pt>, Vec<VertexRole>) = (Vec::new(), Vec::new());
    match split_line {
        Some(bl) => {
            let (cl_u, cl_d) = (lw[0], lw[lw.len() - 1]);
            let (cr_u, cr_d) = (rw[0], rw[rw.len() - 1]);
            let yl = bl.y_at(cl_u.x_at(0.5 * (y_top_c + y_bot_c)));
            let yr = bl.y_at(cr_u.x_at(0.5 * (y_top_c + y_bot_c)));
            let ytl = top.line.y_at(cl_u.x_at(y_top_c));
            let ytr = top.line.y_at(cr_u.x_at(y_top_c));
            let ybl = bottom.line.y_at(cl_d.x_at(y_bot_c));
            let ybr = bottom.line.y_at(cr_d.x_at(y_bot_c));
            let spans = [
                (Side::Left, PadPart::Upper, cl_u, ytl, yl, left_border),
                (Side::Left, PadPart::Lower, cl_d, yl, ybl, left_border),
                (Side::Right, PadPart::Upper, cr_u, ytr, yr, right_border),
                (Side::Right, PadPart::Lower, cr_d, yr, ybr, right_border),
            ];
            let mut parts: Vec<(Side, PadPart, Option<Refined>)> = spans
                .iter()
                .map(|(sd, pt, c, y0, y1, bd)| (*sd, *pt, prep(*sd, c, *y0, *y1, *bd)))
                .collect();
            {
                // 견줄 면: 접합 쌍에서 위 pad의 barrier 쪽 면은 윗면, 아래 pad는 아랫면이다. 단독 pad는 아랫면.
                let mut faces: Vec<(PadPart, EdgeModel)> = Vec::new();
                if let Some(m) = top_model {
                    faces.push((PadPart::Upper, m));
                }
                if let Some(m) = bottom_model {
                    faces.push((PadPart::Lower, m));
                    faces.push((PadPart::Single, m));
                }
                borrow_models(&ctx, &sc, &p, &mut parts, &faces);
            }
            let mut done = [(0.0f64, 0.0f64); 4];
            for (slot, ((sd, pt, c, y0, y1, bd), part)) in
                done.iter_mut().zip(spans.iter().zip(parts))
            {
                *slot = do_wall(*sd, *pt, c, *y0, *y1, *bd, part.2);
            }
            let [(lua, lub), (lda, ldb), (rua, rub), (rda, rdb)] = done;
            let li = if left_border { 0.0 } else { inset };
            let ri = if right_border { 0.0 } else { inset };
            let tl = cross(lua + li, lub, &top_in);
            let tr = cross(rua - ri, rub, &top_in);
            let br = cross(rda - ri, rdb, &bot_in);
            let blp = cross(lda + li, ldb, &bot_in);
            // 턱(위아래 pad가 어긋나 드러난 가로 Cu 면)도 barrier로 덮여 있으므로 Cu 쪽으로 같은 만큼 들인다.
            // 위 pad가 더 나와 있으면 Cu는 턱의 위쪽, 아래 pad가 더 나와 있으면 아래쪽이다.
            let ledge = |ua: f64, ub: f64, da: f64, db: f64, upper_out: bool| -> (Pt, Pt) {
                let (u0, d0) = (cross(ua, ub, &bl), cross(da, db, &bl));
                if u0.dist(d0) < 0.5 {
                    return (u0, d0);
                }
                let dy = if upper_out { -inset } else { inset };
                let line = LineY::new(bl.y0 + dy, bl.slope);
                (cross(ua, ub, &line), cross(da, db, &line))
            };
            let (rbu0, rbl0) = (cross(rua - ri, rub, &bl), cross(rda - ri, rdb, &bl));
            let (rbu, rbl) = ledge(rua - ri, rub, rda - ri, rdb, rbu0.x > rbl0.x);
            let (lbu0, lbl0) = (cross(lua + li, lub, &bl), cross(lda + li, ldb, &bl));
            let (lbu, lbl) = ledge(lua + li, lub, lda + li, ldb, lbu0.x < lbl0.x);
            let corner = |pad, corner, on_bond, merged| VertexRole::Corner {
                pad,
                corner,
                on_bond,
                merged,
            };
            pts.push(tl);
            roles.push(corner(PadPart::Upper, Corner::TopLeft, false, false));
            pts.push(tr);
            roles.push(corner(PadPart::Upper, Corner::TopRight, false, false));
            if rbu.dist(rbl) < 0.5 {
                pts.push(Pt::new(0.5 * (rbu.x + rbl.x), 0.5 * (rbu.y + rbl.y)));
                roles.push(corner(PadPart::Upper, Corner::BottomRight, true, true));
            } else {
                pts.push(rbu);
                roles.push(corner(PadPart::Upper, Corner::BottomRight, true, false));
                pts.push(rbl);
                roles.push(corner(PadPart::Lower, Corner::TopRight, true, false));
            }
            pts.push(br);
            roles.push(corner(PadPart::Lower, Corner::BottomRight, false, false));
            pts.push(blp);
            roles.push(corner(PadPart::Lower, Corner::BottomLeft, false, false));
            if lbu.dist(lbl) < 0.5 {
                pts.push(Pt::new(0.5 * (lbu.x + lbl.x), 0.5 * (lbu.y + lbl.y)));
                roles.push(corner(PadPart::Upper, Corner::BottomLeft, true, true));
            } else {
                pts.push(lbl);
                roles.push(corner(PadPart::Lower, Corner::TopLeft, true, false));
                pts.push(lbu);
                roles.push(corner(PadPart::Upper, Corner::BottomLeft, true, false));
            }
        }
        None => {
            let cl = longest(&lw);
            let cr = longest(&rw);
            if kind == PadKind::Single && (lw.len() > 1 || rw.len() > 1) {
                reasons.push(
                    "옆벽이 중간에서 꺾이거나 어긋납니다. 단독 pad가 맞는지, 윤곽이 pad 전체를 덮는지 확인해 주세요."
                        .to_string(),
                );
            }
            let ytl = top.line.y_at(cl.x_at(y_top_c));
            let ytr = top.line.y_at(cr.x_at(y_top_c));
            let ybl = bottom.line.y_at(cl.x_at(y_bot_c));
            let ybr = bottom.line.y_at(cr.x_at(y_bot_c));
            let mut parts = vec![
                (
                    Side::Left,
                    PadPart::Single,
                    prep(Side::Left, &cl, ytl, ybl, left_border),
                ),
                (
                    Side::Right,
                    PadPart::Single,
                    prep(Side::Right, &cr, ytr, ybr, right_border),
                ),
            ];
            {
                // 견줄 면: 접합 쌍에서 위 pad의 barrier 쪽 면은 윗면, 아래 pad는 아랫면이다. 단독 pad는 아랫면.
                let mut faces: Vec<(PadPart, EdgeModel)> = Vec::new();
                if let Some(m) = top_model {
                    faces.push((PadPart::Upper, m));
                }
                if let Some(m) = bottom_model {
                    faces.push((PadPart::Lower, m));
                    faces.push((PadPart::Single, m));
                }
                borrow_models(&ctx, &sc, &p, &mut parts, &faces);
            }
            let right_part = parts.pop().and_then(|x| x.2);
            let left_part = parts.pop().and_then(|x| x.2);
            let (la, lb) = do_wall(
                Side::Left,
                PadPart::Single,
                &cl,
                ytl,
                ybl,
                left_border,
                left_part,
            );
            let (ra, rb) = do_wall(
                Side::Right,
                PadPart::Single,
                &cr,
                ytr,
                ybr,
                right_border,
                right_part,
            );
            let li = if left_border { 0.0 } else { inset };
            let ri = if right_border { 0.0 } else { inset };
            pts.push(cross(la + li, lb, &top_in));
            pts.push(cross(ra - ri, rb, &top_in));
            pts.push(cross(ra - ri, rb, &bot_in));
            pts.push(cross(la + li, lb, &bot_in));
            roles = single_roles();
        }
    }

    // 8) 자기 점검.
    let mut beyond = false;
    let (wf, hf) = (w as f64, h as f64);
    // 테두리에서 이 거리 안에 꼭짓점이 있으면 pad가 잘렸을 수 있다(면을 재는 창이 영상 밖으로 나간다).
    let edge_margin = (sc.barrier + 2 * sc.s + 2) as f64;
    let mut touches = false;
    for q in pts.iter_mut() {
        if !q.is_finite() {
            return not_found(
                w,
                h,
                kind_hint,
                "윤곽을 계산하지 못했습니다. 윤곽의 꼭짓점을 끌어 pad에 맞춰 주세요.",
                debug,
            );
        }
        if q.x < edge_margin
            || q.y < edge_margin
            || q.x > wf - edge_margin
            || q.y > hf - edge_margin
        {
            touches = true;
        }
        q.x = q.x.clamp(0.0, wf);
        q.y = q.y.clamp(0.0, hf);
    }
    if touches {
        reasons.push(
            "pad 윤곽이 영상 테두리에 닿았습니다. pad가 잘린 영상이면 잘린 변을 확인해 주세요."
                .to_string(),
        );
    }
    let outline = Polygon::new(pts);
    if !outline.is_simple() || outline.signed_area() <= 0.0 {
        let mut det = not_found(
            w,
            h,
            kind_hint,
            "찾은 윤곽이 꼬였습니다(변이 서로 만납니다). 윤곽의 꼭짓점을 끌어 pad에 맞춰 주세요.",
            debug,
        );
        det.kind = kind;
        // 윤곽을 만들지 못했으면 유형도 확신하지 않는다(사용자가 지정한 유형은 그대로 둔다).
        det.kind_status = if kind_hint.is_some() {
            kind_status
        } else {
            Confidence::NeedsConfirm
        };
        det.kind_reasons = kind_reasons;
        return det;
    }
    // 한 pad(접합 쌍)의 윗면과 아랫면은 나란하다. 두 기울기가 pad 폭에 걸쳐 1화소 넘게 벌어지면
    // 어느 한쪽 면의 기울기를 잘못 잰 것이다.
    {
        let xs = outline.pts.iter().map(|q| q.x);
        let span = xs.clone().fold(f64::NEG_INFINITY, f64::max) - xs.fold(f64::INFINITY, f64::min);
        let gap = (top.line.slope - bottom.line.slope).abs() * 0.5 * span;
        if gap.is_finite() && gap > 1.0 {
            reasons.push(format!(
                "윗면과 아랫면의 기울기가 달라 pad 양 끝에서 {gap:.1}픽셀씩 벌어집니다. 윗면과 아랫면의 위치를 확인해 주세요."
            ));
        }
    }
    if methods_disagree {
        reasons.push(
            "찾은 옆벽의 바깥쪽에도 Cu처럼 밝기가 고르지 않은 무늬가 있습니다(벽을 pad 안쪽에 잡았을 수 있습니다). 옆벽 위치를 확인해 주세요."
                .to_string(),
        );
    }
    if refine_failed {
        reasons.push(
            "옆벽 위치를 정밀하게 다듬지 못해 거친 위치를 썼습니다(벽 안팎의 밝기 차가 약합니다)."
                .to_string(),
        );
    }
    // 정한 벽 직선을 원본 해상도의 벽 위치(점)가 처음부터 끝까지 받치는지 본다.
    // 벽이 없는 높이까지 윤곽이 뻗었거나(윗면·아랫면·접합선을 잘못 잡음) 직선이 벽에서 벗어나면 받침이 빈다.
    for wl in &walls {
        let (border, wpts, name) = match wl.side {
            Side::Left => (left_border, &l_pts, "왼쪽"),
            Side::Right => (right_border, &r_pts, "오른쪽"),
        };
        if border || wl.method == EdgeMethod::Fallback {
            continue;
        }
        let (ya, yb) = (wl.y_start + trim, wl.y_end - trim);
        if yb - ya < 24.0 {
            continue;
        }
        // 점(바깥에서 처음 만나는 계단)이 벽 직선에서 벗어난 거리. 벽 바깥에 띠(barrier)를 쟀으면 계단은
        // 띠의 바깥 면에서 Cu 면 사이 어디에나 잡힐 수 있으므로 그 사이는 벗어난 것으로 치지 않는다.
        let out_sign = if wl.side == Side::Left { 1.0 } else { -1.0 };
        let band_px = wl
            .barrier_px
            .filter(|t| t.is_finite() && *t > 0.0)
            .unwrap_or(0.0);
        let off = |q: &WallPt| {
            let o = out_sign * (wl.x_at(q.y) - q.x);
            if o < 0.0 { -o } else { (o - band_px).max(0.0) }
        };
        const BINS: usize = 10;
        let mut hit = [false; BINS];
        for q in wpts.iter() {
            if q.y >= ya && q.y <= yb && off(q) <= 2.0 {
                let i = (((q.y - ya) / (yb - ya)) * BINS as f64) as usize;
                hit[i.min(BINS - 1)] = true;
            }
        }
        let covered = hit.iter().filter(|&&v| v).count();
        let mut res: Vec<f64> = wpts
            .iter()
            .filter(|q| q.y >= ya && q.y <= yb)
            .map(off)
            .filter(|r| *r <= 4.0)
            .collect();
        if res.len() >= 6 {
            let spread = 1.4826 * median(&mut res);
            if spread > p.check_rms {
                reasons.push(format!(
                    "{name} 옆벽의 위치가 높이에 따라 흔들립니다(흩어짐 {spread:.1}픽셀). 옆벽 위치를 확인해 주세요."
                ));
            }
        }
        // 절연막만큼 어두운 grain이 벽에 닿으면 그 높이의 벽은 원래 보이지 않으므로 넉넉히 허용한다.
        let end_gap = hit[..4].iter().all(|&v| !v) || hit[BINS - 4..].iter().all(|&v| !v);
        if covered < 4 || end_gap {
            let part = match wl.part {
                PadPart::Single => "",
                PadPart::Upper => " 위쪽",
                PadPart::Lower => " 아래쪽",
            };
            reasons.push(format!(
                "{name}{part} 옆벽의 일부 높이에서 벽이 보이지 않습니다. 윤곽의 위아래 끝과 옆벽 위치를 확인해 주세요."
            ));
        }
    }
    reasons.append(&mut wall_notes);
    if kind == PadKind::Bonded && !split_precise {
        reasons.push(
            "접합선이 확정되지 않아 접합면 높이의 꼭짓점이 어림값입니다. 접합선을 정한 뒤 윤곽을 확인해 주세요.".to_string(),
        );
    }
    if kind_status != Confidence::Sure {
        reasons.push(
            "pad 유형(접합·단독)이 확실하지 않습니다. 유형을 고른 뒤 윤곽을 확인해 주세요."
                .to_string(),
        );
    }
    for (segs, border, name) in [(&lw, left_border, "왼쪽"), (&rw, right_border, "오른쪽")] {
        if border {
            continue;
        }
        for s in segs.iter() {
            let rms = if name == "왼쪽" { lw_rms } else { rw_rms };
            if rms > p.check_rms * sc.s as f64 && std::ptr::eq(s, &segs[0]) {
                reasons.push(format!(
                    "{name} 옆벽 후보점이 직선에서 많이 벗어납니다(잔차 {rms:.1}픽셀)."
                ));
            }
            if let Some((o, i)) = outside_flatness(&ctx, &sc, s, name == "왼쪽")
                && o > thr.max(0.5 * i)
            {
                reasons.push(format!(
                    "{name} 옆벽 바깥이 고르지 않습니다(절연막이 아닌 것 같습니다). 옆벽 위치를 확인해 주세요."
                ));
            }
        }
    }
    // 면 너머가 Cu처럼 고르지 않으면 pad가 그 면 너머로 이어진다. 단독 pad의 윗면 위는 보호층이라 보지 않는다.
    if !left_border && !right_border {
        let x_of = |side: Side, first: bool| {
            let mut it = walls.iter().filter(|wl| wl.side == side);
            let wl = if first { it.next() } else { it.next_back() };
            wl.map(|wl| wl.x_at(if first { wl.y_start } else { wl.y_end }))
        };
        let mut checks: Vec<(&FaceFit, bool, &str)> = vec![(&bottom, true, "아랫면 아래")];
        if kind == PadKind::Bonded {
            checks.push((&top, false, "윗면 위"));
        }
        for (face, below, name) in checks {
            if face.method == EdgeMethod::Fallback {
                continue;
            }
            if let (Some(xl), Some(xr)) = (x_of(Side::Left, !below), x_of(Side::Right, !below))
                && let Some((o, i)) = beyond_face(&ctx, &sc, face, below, xl, xr)
                && o > thr.max(0.5 * i)
            {
                reasons.push(format!(
                    "{name}에도 Cu처럼 밝기가 고르지 않은 무늬가 있습니다(pad가 더 이어지는데 한쪽만 잡았을 수 있습니다). 윤곽과 pad 유형을 확인해 주세요."
                ));
                beyond = true;
            }
        }
    }
    if !left_border && !right_border {
        let d_top = (lw[0].y0 - rw[0].y0).abs();
        let d_bot = (lw[lw.len() - 1].y1 - rw[rw.len() - 1].y1).abs();
        if d_top.max(d_bot) > p.check_extent_ratio * pad_h {
            reasons
                .push("좌우 옆벽의 위아래 범위가 크게 다릅니다. 윤곽을 확인해 주세요.".to_string());
        }
    }
    if let Some(bb) = outline.bbox() {
        if bb.width() < 0.05 * wf || bb.height() < 0.03 * hf {
            reasons.push("찾은 pad가 영상에 비해 너무 작습니다. 윤곽을 확인해 주세요.".to_string());
        }
        if bb.width() > 0.98 * wf || bb.height() > 0.98 * hf {
            reasons.push("찾은 pad가 영상을 거의 다 덮습니다. 윤곽을 확인해 주세요.".to_string());
        }
    }
    if let (Some(t), Some(b)) = (&top_found, &bot_found)
        && (t.0.slope - b.0.slope).abs() > 0.02
    {
        reasons.push("윗면과 아랫면의 기울기가 서로 다릅니다. 윤곽을 확인해 주세요.".to_string());
    }

    let mut ths: Vec<f64> = walls
        .iter()
        .filter_map(|wl| wl.barrier_px)
        .chain(top.barrier_px)
        .chain(bottom.barrier_px)
        .collect();
    let barrier_px = if ths.is_empty() {
        None
    } else {
        Some(median(&mut ths))
    };
    // 윤곽이 의심스러운데 "단독"이라고 확신할 수는 없다(접합 pad의 한쪽만 잡았을 수 있다).
    // pad가 테두리에 닿았거나 벽을 한쪽만 찾았거나 면 너머로 이어지면 유형도 확신할 수 없다.
    let cut = touches || left_border || right_border || beyond;
    let kind_status =
        if kind_hint.is_none() && ((kind == PadKind::Single && !reasons.is_empty()) || cut) {
            Confidence::NeedsConfirm
        } else {
            kind_status
        };
    let outline_status = if reasons.is_empty() {
        OutlineStatus::Auto
    } else {
        OutlineStatus::NeedsConfirm
    };
    PadDetection {
        kind,
        kind_status,
        kind_reasons,
        outline,
        vertex_roles: roles,
        walls,
        top: Some(top),
        bottom: Some(bottom),
        bond,
        barrier_px,
        outline_status,
        reasons,
        debug,
    }
}

/// 접합선의 상태와 선을 정한다.
#[allow(clippy::too_many_arguments)]
fn decide_bond(
    p: &PadParams,
    pairs: &[PairCand],
    left: (&[Ridge], Option<&SideProfile>),
    right: (&[Ridge], Option<&SideProfile>),
    kinks: &[Kink],
    kink_line: Option<LineY>,
    tilt: f64,
    pad: (f64, f64, f64),
    scale: usize,
) -> BondLine {
    let (xc, y_top, y_bot) = pad;
    let kink_y = kink_line.map(|l| l.y_at(xc));
    let mut out = BondLine {
        status: BondStatus::NotFound,
        line: None,
        left_points: Vec::new(),
        right_points: Vec::new(),
        max_residual: 0.0,
        rms: 0.0,
        weak_candidate: None,
        kink_y,
        reasons: Vec::new(),
    };
    let take = |out: &mut BondLine, pc: &PairCand| {
        out.line = Some(pc.line);
        out.left_points = pc.left.clone();
        out.right_points = pc.right.clone();
        out.max_residual = pc.max_res;
        out.rms = pc.rms;
    };
    // 가장 센 것(같으면 위쪽 것)을 고른다.
    let strongest = |list: &[&PairCand]| -> Option<PairCand> {
        let mut best: Option<&PairCand> = None;
        for pc in list {
            if best.is_none_or(|b| pc.strength > b.strength) {
                best = Some(pc);
            }
        }
        best.cloned()
    };
    if !pairs.is_empty() {
        let all: Vec<&PairCand> = pairs.iter().collect();
        if !kinks.is_empty() {
            let sup: Vec<&PairCand> = pairs.iter().filter(|pc| pc.supported).collect();
            if let Some(best) = strongest(&sup) {
                let rivals = sup
                    .iter()
                    .filter(|pc| {
                        pc.line != best.line && pc.strength >= p.bond_rival_ratio * best.strength
                    })
                    .count();
                take(&mut out, &best);
                // 가는 선이어야 한다: 선의 자리에서 위아래 절연막의 밝기가 계단처럼 바뀌고 선이 그 계단보다
                // 세지 않으면 접합선이 아니라 층 경계일 수 있다(접합선이 보이지 않는 영상에서 층 경계를 고른 경우).
                let thin = |pts: &[Pt], sp: Option<&SideProfile>| -> bool {
                    let Some(sp) = sp else { return true };
                    if pts.is_empty() {
                        return true;
                    }
                    let y = pts.iter().map(|q| q.y).sum::<f64>() / pts.len() as f64;
                    match sp.line_vs_step(y, 3 * scale, 8 * scale) {
                        Some((line, step)) => line >= step,
                        None => true,
                    }
                };
                let is_line = thin(&best.left, left.1) && thin(&best.right, right.1);
                if rivals == 0 && kinks.len() == 2 && kinks.iter().all(|k| k.precise) && !is_line {
                    out.status = BondStatus::NeedsConfirm;
                    out.reasons.push(
                        "찾은 가로 선의 자리에서 위아래 절연막의 밝기가 계단처럼 달라, 접합선인지 절연막의 층 경계인지 가리지 못했습니다. 접합선을 확인해 주세요.".to_string(),
                    );
                } else if rivals == 0 && kinks.len() == 2 && kinks.iter().all(|k| k.precise) {
                    out.status = BondStatus::Auto;
                } else if rivals == 0 {
                    // 벽이 꺾이는 높이는 몇 픽셀까지 틀릴 수 있어, 그 근처의 다른 가로 선과 가려낼 수 없다.
                    out.status = BondStatus::NeedsConfirm;
                    out.weak_candidate = kink_line;
                    out.reasons.push(
                        "절연막의 가는 가로 선이 옆벽이 꺾이는 높이 근처에 있지만, 위아래 pad가 만나는 턱이 보이지 않아 확정하지 못했습니다. 접합선을 확인해 주세요.".to_string(),
                    );
                } else {
                    out.status = BondStatus::NeedsConfirm;
                    out.reasons.push(
                        "옆벽이 꺾이는 높이 근처에 가는 가로 선이 여럿 있습니다. 접합선을 확인해 주세요.".to_string(),
                    );
                }
            } else {
                // 꺾임 높이에 가장 가까운 것을 후보로 준다.
                let ky = kink_y.unwrap_or(0.5 * (y_top + y_bot));
                let mut best = all[0];
                for pc in &all {
                    if (pc.line.y_at(xc) - ky).abs() < (best.line.y_at(xc) - ky).abs() {
                        best = pc;
                    }
                }
                take(&mut out, best);
                out.status = BondStatus::NeedsConfirm;
                out.weak_candidate = kink_line;
                out.reasons.push(
                    "절연막에서 찾은 가로 선이 옆벽이 꺾이는 높이와 다릅니다. 접합선을 확인해 주세요.".to_string(),
                );
            }
        } else if let Some(best) = strongest(&all) {
            let rivals = all
                .iter()
                .filter(|pc| {
                    pc.line != best.line && pc.strength >= p.bond_rival_ratio * best.strength
                })
                .count();
            let frac = (best.line.y_at(xc) - y_top) / (y_bot - y_top).max(1.0);
            take(&mut out, &best);
            // 옆벽에 꺾이는 곳이 없으면 가는 선이 접합선인지 절연막의 다른 층 경계인지 영상만으로는
            // 가릴 수 없다. 후보로만 주고 사람이 확인하게 한다.
            out.status = BondStatus::NeedsConfirm;
            out.reasons.push(if rivals > 0 {
                "절연막에 비슷한 가는 가로 선이 여럿 있고 옆벽에 꺾이는 곳이 없어 고르지 못했습니다. 접합선을 확인해 주세요."
                    .to_string()
            } else if (0.3..=0.7).contains(&frac) {
                "절연막에서 가는 가로 선을 찾았지만 옆벽에 꺾이는 곳이 없어 접합선인지 확정하지 못했습니다. 접합선을 확인해 주세요."
                    .to_string()
            } else {
                "찾은 가로 선이 pad 높이의 가운데에서 멀고 옆벽에 꺾이는 곳이 없습니다. 접합선을 확인해 주세요."
                    .to_string()
            });
        }
        return out;
    }
    // 한쪽에서만 찾은 선.
    let mut singles: Vec<(&Ridge, &SideProfile, bool)> = Vec::new();
    if let Some(sp) = left.1 {
        singles.extend(left.0.iter().map(|r| (r, sp, true)));
    }
    if let Some(sp) = right.1 {
        singles.extend(right.0.iter().map(|r| (r, sp, false)));
    }
    if !singles.is_empty() {
        let line_of = |r: &Ridge, sp: &SideProfile| LineY::new(r.y - tilt * sp.xmid, tilt);
        let mut best: Option<(&Ridge, &SideProfile, bool, bool)> = None;
        for &(r, sp, is_left) in &singles {
            let sup = supported_by(&line_of(r, sp), kinks);
            let better = match best {
                None => true,
                Some((br, _, _, bsup)) => (sup && !bsup) || (sup == bsup && r.r.abs() > br.r.abs()),
            };
            if better {
                best = Some((r, sp, is_left, sup));
            }
        }
        if let Some((r, sp, is_left, _)) = best {
            out.line = Some(line_of(r, sp));
            if is_left {
                out.left_points = r.pts.clone();
            } else {
                out.right_points = r.pts.clone();
            }
            out.status = BondStatus::NeedsConfirm;
            out.weak_candidate = kink_line;
            out.reasons.push(
                "가는 가로 선을 pad 한쪽 절연막에서만 찾았습니다. 후보 선을 확인해 수락하거나 옮겨 주세요.".to_string(),
            );
            return out;
        }
    }
    out.weak_candidate = kink_line;
    out.reasons.push(if kink_line.is_some() {
        "절연막에서 접합선을 찾지 못했습니다. 옆벽이 꺾이는 높이로 만든 약한 후보가 있습니다. 확인하거나 선을 직접 지정해 주세요."
            .to_string()
    } else {
        "접합선을 찾지 못했습니다. 선을 직접 지정해 주세요.".to_string()
    });
    out
}
