//! 실제 이미지의 흠을 흉내 내는 그리기 효과: pore와 턱 모서리 틈, 재질 경계 흐림, Cu-Cu 접합면 선,
//! 가는 커튼, 상관 잡음과 가로 줄 잡음.
//!
//! 모두 영상의 밝기만 바꾸고 답의 지도(번호 지도·Cu 마스크·재료 지도)는 바꾸지 않는다. pore와 틈은
//! 따로 `void_mask`와 목록으로 답에 적는다. 화소는 정해진 순서로 계산하고 난수는 단계별 흐름에서만
//! 뽑으므로 결과가 실행마다 같다.

use crate::dmath;
use crate::model::{KIND_CU, Model, stream, zone_kind};
use crate::noise::value_noise;
use crate::render::{apply_noise, gauss_kernel, gaussian_blur};
use crate::rng::Rng;
use crate::spec::{Layout, SynthSpec};
use crate::truth::{CurtainRecord, VoidKind, VoidRecord};

/// pad 하나에 넣는 pore의 최대 수(입력이 터무니없이 커도 할당이 커지지 않게 한다).
const MAX_PORES_PER_PAD: f64 = 20_000.0;

/// 구멍 하나(물리 좌표). pore는 원(또는 반지름이 방향에 따라 매끄럽게 바뀌는 덩어리),
/// 틈은 모서리에서 한쪽 사분면만 남긴 타원이다.
#[derive(Debug, Clone, Copy)]
pub(crate) struct VoidShape {
    pub kind: VoidKind,
    /// 중심(nm). 틈은 모서리 점이다.
    pub cx: f64,
    pub cy: f64,
    /// 반지름(nm, 가로·세로). 불규칙한 pore는 평균 반지름이다.
    rx: f64,
    ry: f64,
    /// 사분면 제한: 0이면 없음, +1/-1이면 `(x - cx) * qx >= 0`인 쪽만(세로도 같다).
    qx: f64,
    qy: f64,
    /// 테 폭(nm). 0이면 테가 없다.
    rim: f64,
    core_dn: f32,
    rim_dn: f32,
    /// 반지름 흔들림: k = 1, 2, 3차 성분의 진폭(반지름에 대한 비율)과 위상의 (cos, sin).
    wobble: [(f64, f64, f64); 3],
    /// 테가 가장 밝은 방향(단위 벡터, 물리 좌표)과 한쪽으로 몰린 정도(0~1).
    bright_dir: (f64, f64),
    crescent: f64,
}

impl VoidShape {
    /// 원 모양 구멍(흔들림 없음).
    #[allow(clippy::too_many_arguments)]
    fn plain(
        kind: VoidKind,
        cx: f64,
        cy: f64,
        rx: f64,
        ry: f64,
        q: (f64, f64),
        rim: f64,
        core_dn: f32,
        rim_dn: f32,
    ) -> VoidShape {
        VoidShape {
            kind,
            cx,
            cy,
            rx,
            ry,
            qx: q.0,
            qy: q.1,
            rim,
            core_dn,
            rim_dn,
            wobble: [(0.0, 1.0, 0.0); 3],
            bright_dir: (0.0, -1.0),
            crescent: 0.0,
        }
    }

    /// 반지름 흔들림의 최대 배율(1 + 진폭 합).
    #[inline]
    fn wobble_max(&self) -> f64 {
        1.0 + self.wobble.iter().map(|w| w.0).sum::<f64>()
    }

    /// 세로 반지름의 최댓값(nm).
    pub fn ry_max(&self) -> f64 {
        self.ry * self.wobble_max()
    }

    /// 방향 `(c, s) = (cos, sin)`에서 반지름 배율.
    #[inline]
    fn radius_factor(&self, c: f64, s: f64) -> f64 {
        let (c2, s2) = (c * c - s * s, 2.0 * c * s);
        let (c3, s3) = (c * (4.0 * c * c - 3.0), s * (3.0 - 4.0 * s * s));
        let mut f = 1.0;
        for (k, &(a, pc, ps)) in self.wobble.iter().enumerate() {
            if a == 0.0 {
                continue;
            }
            let (ck, sk) = match k {
                0 => (c, s),
                1 => (c2, s2),
                _ => (c3, s3),
            };
            f += a * (ck * pc + sk * ps);
        }
        f
    }

    /// 점이 구멍 안인지(테 제외).
    #[inline]
    fn contains(&self, x: f64, y: f64) -> bool {
        let dx = x - self.cx;
        let dy = y - self.cy;
        if dx * self.qx < 0.0 || dy * self.qy < 0.0 {
            return false;
        }
        let ex = dx / self.rx;
        let ey = dy / self.ry;
        let e2 = ex * ex + ey * ey;
        if self.wobble[0].0 == 0.0 && self.wobble[1].0 == 0.0 && self.wobble[2].0 == 0.0 {
            return e2 < 1.0;
        }
        let d = e2.sqrt();
        if d == 0.0 {
            return true;
        }
        d < self.radius_factor(ex / d, ey / d)
    }

    /// 답에 적는 기록(화소 좌표).
    pub fn record(&self, model: &Model) -> VoidRecord {
        let f = &model.st.frame;
        VoidRecord {
            kind: self.kind,
            center_px: f.to_px(self.cx, self.cy),
            radius_px: (self.rx / f.px_nm, self.ry / f.py_nm),
        }
    }
}

/// pore와 턱 모서리 틈을 정한다. 중심이 스캔 영역 밖인 pore는 뺀다.
///
/// pore는 테까지 통째로 Cu 안(접합면 물결 진폭만큼 더 안쪽)에 놓으므로 구멍 화소는 늘 Cu 화소다.
/// 틈은 위아래 pad 폭이 2화소 넘게 다른 끝에서, 좁은 pad의 옆벽 barrier 바깥 절연막 모서리에 놓는다.
pub(crate) fn make_voids(spec: &SynthSpec, model: &Model) -> Vec<VoidShape> {
    let mut out = Vec::new();
    let st = &model.st;
    let f = &st.frame;
    let (w, h) = (spec.width as f64, spec.height as f64);
    let p = &spec.pores;
    if p.density_per_um2 > 0.0 {
        let mut rng = Rng::fork(spec.effects_seed(), stream::PORES);
        let rim = p.rim_width_px * f.px_nm.max(f.py_nm);
        let wave = if spec.layout == Layout::Bonded {
            spec.bond.wave_amplitude_px * f.py_nm
        } else {
            0.0
        };
        let shaped = p.irregularity > 0.0 || p.rim_crescent > 0.0;
        let tries = if p.boundary_bias > 0.0 { 60 } else { 30 };
        for pad in &st.pads {
            let want = (p.density_per_um2 * pad.area() / 1.0e6)
                .round()
                .clamp(0.0, MAX_PORES_PER_PAD) as usize;
            for _ in 0..want {
                let r = rng.range(p.radius_nm.0, p.radius_nm.1);
                // 모양 흔들림(1, 2, 3차)과 밝은 테의 방향.
                let mut wobble = [(0.0, 1.0, 0.0); 3];
                let mut bright_dir = (0.0, -1.0);
                if shaped {
                    for (k, slot) in wobble.iter_mut().enumerate() {
                        let share = [0.5, 0.3, 0.2][k];
                        let a = p.irregularity * share * rng.range(0.3, 1.0);
                        let (s, c) = dmath::sin_cos(rng.range(0.0, 2.0 * dmath::PI));
                        *slot = (a, c, s);
                    }
                    // 주로 위나 아래가 밝다(±35도).
                    let base = if rng.chance(0.5) { -0.5 } else { 0.5 } * dmath::PI;
                    let ang = base + dmath::deg_to_rad(rng.range(-35.0, 35.0));
                    let (s, c) = dmath::sin_cos(ang);
                    bright_dir = (c, s);
                }
                let grow = 1.0 + wobble.iter().map(|w| w.0).sum::<f64>();
                let margin = r * grow + rim + wave + 0.5 * f.py_nm;
                let mut placed = None;
                for _ in 0..tries {
                    let d = rng.f64() * pad.h;
                    let x = pad.cx + (2.0 * rng.f64() - 1.0) * pad.half_w;
                    if !(d >= margin && pad.h - d >= margin && pad.wall_clearance(x, d) >= margin) {
                        continue;
                    }
                    let y = d * pad.dir;
                    if p.boundary_bias > 0.0 {
                        // grain 경계·삼중점·Cu 면 가까이면 받고, 아니면 (1 - 쏠림)의 확률로만 받는다.
                        let near = near_boundary(model, x, y, r * grow + rim + 1.5 * f.px_nm)
                            || pad.h - d < 0.15 * pad.h + margin
                            || d < 0.1 * pad.h + margin;
                        if !near && rng.chance(p.boundary_bias) {
                            continue;
                        }
                    }
                    placed = Some((x, y));
                    break;
                }
                let Some((x, y)) = placed else {
                    continue;
                };
                let (u, v) = f.to_px(x, y);
                if u < 0.0 || v < 0.0 || u >= w || v >= h {
                    continue;
                }
                let mut shape = VoidShape::plain(
                    VoidKind::Pore,
                    x,
                    y,
                    r,
                    r,
                    (0.0, 0.0),
                    rim,
                    p.core_dn as f32,
                    p.rim_dn as f32,
                );
                shape.wobble = wobble;
                shape.bright_dir = bright_dir;
                shape.crescent = p.rim_crescent;
                out.push(shape);
            }
        }
    }

    let b = &spec.bond;
    if spec.layout == Layout::Bonded
        && b.step_void
        && b.step_void_width_nm > 0.0
        && b.step_void_height_nm > 0.0
        && st.pads.len() == 2
    {
        let (up, lo) = (&st.pads[0], &st.pads[1]);
        let (ul, ur) = up.face();
        let (ll, lr) = lo.face();
        let tol = 2.0 * f.px_nm;
        // (모서리 x, 가로 방향, 세로 방향): 세로 방향 -1은 접합선 위(좁은 쪽이 위 pad).
        let mut corners: Vec<(f64, f64, f64)> = Vec::new();
        if ul > ll + tol {
            corners.push((ul - up.bar_h, -1.0, -1.0));
        } else if ll > ul + tol {
            corners.push((ll - lo.bar_h, -1.0, 1.0));
        }
        if ur < lr - tol {
            corners.push((ur + up.bar_h, 1.0, -1.0));
        } else if lr < ur - tol {
            corners.push((lr + lo.bar_h, 1.0, 1.0));
        }
        for (cx, qx, qy) in corners {
            out.push(VoidShape::plain(
                VoidKind::StepCorner,
                cx,
                0.0,
                b.step_void_width_nm,
                b.step_void_height_nm,
                (qx, qy),
                0.0,
                b.step_void_dn as f32,
                0.0,
            ));
        }
    }
    out
}

/// 점 `(x, y)` 둘레 거리 `reach`의 8방향 가운데 밝기 묶음이 다르거나 Cu가 아닌 곳이 있는지.
fn near_boundary(model: &Model, x: f64, y: f64, reach: f64) -> bool {
    let here = model.zone_at(x, y);
    if zone_kind(here) != KIND_CU {
        return true;
    }
    let c0 = model.paint_code(here);
    let r = reach * std::f64::consts::FRAC_1_SQRT_2;
    [
        (reach, 0.0),
        (-reach, 0.0),
        (0.0, reach),
        (0.0, -reach),
        (r, r),
        (r, -r),
        (-r, r),
        (-r, -r),
    ]
    .iter()
    .any(|&(dx, dy)| {
        let z = model.zone_at(x + dx, y + dy);
        zone_kind(z) != KIND_CU || model.paint_code(z) != c0
    })
}

/// 구멍을 그리고, 화소 중심이 구멍 안인 화소를 1로 한 마스크(`w * h`)를 돌려준다.
pub(crate) fn paint_voids(
    img: &mut [f32],
    w: usize,
    h: usize,
    model: &Model,
    voids: &[VoidShape],
) -> Vec<u8> {
    let mut mask = vec![0u8; w * h];
    if voids.is_empty() || w == 0 || h == 0 {
        return mask;
    }
    let f = &model.st.frame;
    let s = 0.5 * (f.px_nm + f.py_nm);
    for v in voids {
        // 구멍을 둘러싼 물리 상자의 네 꼭짓점으로 화소 범위를 정한다.
        let grow = v.wobble_max();
        let ex = v.rx * grow + v.rim + 2.0 * s;
        let ey = v.ry * grow + v.rim + 2.0 * s;
        let (mut u0, mut u1, mut v0, mut v1) = (
            f64::INFINITY,
            f64::NEG_INFINITY,
            f64::INFINITY,
            f64::NEG_INFINITY,
        );
        for (dx, dy) in [(-ex, -ey), (ex, -ey), (-ex, ey), (ex, ey)] {
            let (u, vv) = f.to_px(v.cx + dx, v.cy + dy);
            u0 = u0.min(u);
            u1 = u1.max(u);
            v0 = v0.min(vv);
            v1 = v1.max(vv);
        }
        if u1 < 0.0 || v1 < 0.0 || u0 >= w as f64 || v0 >= h as f64 {
            continue;
        }
        let xa = u0.floor().max(0.0) as usize;
        let xb = (u1.ceil().max(0.0) as usize).min(w - 1);
        let ya = v0.floor().max(0.0) as usize;
        let yb = (v1.ceil().max(0.0) as usize).min(h - 1);
        for y in ya..=yb {
            for x in xa..=xb {
                let i = y * w + x;
                let (xn, yn) = f.to_nm(x as f64 + 0.5, y as f64 + 0.5);
                if v.contains(xn, yn)
                    && (v.kind == VoidKind::Pore || zone_kind(model.zone_at(xn, yn)) != KIND_CU)
                {
                    mask[i] = 1;
                }
                let old = img[i];
                match v.kind {
                    VoidKind::Pore => {
                        let (dx, dy) = (xn - v.cx, yn - v.cy);
                        let d = (dx * dx + dy * dy).sqrt();
                        let (c, sn) = if d > 0.0 {
                            (dx / d, dy / d)
                        } else {
                            (1.0, 0.0)
                        };
                        let rr = v.rx * v.radius_factor(c, sn);
                        let a = ((rr - d) / s + 0.5).clamp(0.0, 1.0);
                        let b = if v.rim > 0.0 {
                            (((rr + v.rim) - d) / s + 0.5).clamp(0.0, 1.0) - a
                        } else {
                            0.0
                        };
                        if a > 0.0 || b > 0.0 {
                            // 초승달 테: 밝은 방향에서 멀수록 테가 둘레 밝기에 가까워진다.
                            let rim_dn = if v.crescent > 0.0 {
                                let along = c * v.bright_dir.0 + sn * v.bright_dir.1;
                                let k = 1.0 - v.crescent * (0.5 - 0.5 * along);
                                old + (v.rim_dn - old) * k as f32
                            } else {
                                v.rim_dn
                            };
                            let (a, b) = (a as f32, b as f32);
                            img[i] = old * (1.0 - a - b) + v.core_dn * a + rim_dn * b;
                        }
                    }
                    VoidKind::StepCorner => {
                        // 3x3 점으로 덮임 비율을 구한다. 틈은 절연막 쪽에만 있으므로 Cu인 점은 세지 않는다
                        // (접합면이 화소 경계에 놓이지 않을 때 Cu 화소가 어두워지지 않게).
                        let mut inside = 0u32;
                        for sy in 0..3 {
                            for sx in 0..3 {
                                let (px, py) = f.to_nm(
                                    x as f64 + (sx as f64 + 0.5) / 3.0,
                                    y as f64 + (sy as f64 + 0.5) / 3.0,
                                );
                                inside += (v.contains(px, py)
                                    && zone_kind(model.zone_at(px, py)) != KIND_CU)
                                    as u32;
                            }
                        }
                        if inside > 0 {
                            let c = inside as f32 / 9.0;
                            img[i] = old * (1.0 - c) + v.core_dn * c;
                        }
                    }
                }
            }
        }
    }
    mask
}

/// 접합면 void 하나(물리 좌표): 가로 폭 `2 * half_w`, 가운데 두께 `2 * half_t`인 렌즈.
#[derive(Debug, Clone, Copy)]
pub(crate) struct LensVoid {
    /// 가운데 x(nm).
    cx: f64,
    /// 실제 접합면에서 가운데 선이 비켜난 거리(nm, 아래가 +).
    off: f64,
    half_w: f64,
    half_t: f64,
    /// 밝은 테 폭(nm). 0이면 테가 없다.
    rim: f64,
}

/// 렌즈 하나를 놓을 때 자리를 찾는 최대 횟수.
const LENS_TRIES: usize = 40;

/// 접합면 void를 정한다(접합 쌍이고 설정이 있을 때만). 겹침 구간 안, 양 끝에서 2화소 넘게 안쪽에 놓고
/// 서로 3화소 넘게 띄운다. 자리를 못 찾은 것은 뺀다.
pub(crate) fn make_interface_voids(spec: &SynthSpec, model: &Model) -> Vec<LensVoid> {
    let mut out: Vec<LensVoid> = Vec::new();
    let Some(v) = spec.interface_voids.as_ref() else {
        return out;
    };
    let st = &model.st;
    if spec.layout != Layout::Bonded || st.pads.len() != 2 {
        return out;
    }
    let f = &st.frame;
    let (xa, xb) = st.overlap();
    if !(xa.is_finite() && xb.is_finite() && xb > xa) {
        return out;
    }
    let mut rng = Rng::fork(spec.effects_seed(), stream::INTERFACE_VOIDS);
    let n = v.count.0 + rng.below(u64::from(v.count.1 - v.count.0) + 1) as u32;
    let edge = 2.0 * f.px_nm;
    let gap = 3.0 * f.px_nm;
    let rim = v.rim_width_px * f.px_nm.max(f.py_nm);
    for _ in 0..n {
        let wd = rng.range(v.width_nm.0, v.width_nm.1);
        let th = rng.range(v.thickness_nm.0, v.thickness_nm.1);
        let bright = rng.chance(v.bright_rim_fraction);
        let off = th * rng.range(-0.2, 0.2);
        let (lo, hi) = (xa + 0.5 * wd + edge + rim, xb - 0.5 * wd - edge - rim);
        if hi <= lo {
            continue;
        }
        let mut placed = None;
        for _ in 0..LENS_TRIES {
            let cx = rng.range(lo, hi);
            let clear = out
                .iter()
                .all(|o| (o.cx - cx).abs() >= o.half_w + 0.5 * wd + o.rim + rim + gap);
            if clear {
                placed = Some(cx);
                break;
            }
        }
        let Some(cx) = placed else {
            continue;
        };
        out.push(LensVoid {
            cx,
            off,
            half_w: 0.5 * wd,
            half_t: 0.5 * th,
            rim: if bright { rim } else { 0.0 },
        });
    }
    out
}

/// 접합면 void를 그리고, 화소 중심이 렌즈 안인 화소를 1로 한 마스크(`w * h`)를 돌려준다.
/// 화소마다 3x3개 점으로 렌즈와 테의 덮임 비율을 구해 섞는다.
pub(crate) fn paint_interface_voids(
    img: &mut [f32],
    w: usize,
    h: usize,
    model: &Model,
    spec: &SynthSpec,
    lenses: &[LensVoid],
) -> Vec<u8> {
    let mut mask = vec![0u8; w * h];
    let Some(v) = spec.interface_voids.as_ref() else {
        return mask;
    };
    if lenses.is_empty() || w == 0 || h == 0 {
        return mask;
    }
    let f = &model.st.frame;
    let s = f.px_nm.max(f.py_nm);
    let amp = spec.bond.wave_amplitude_px * f.py_nm;
    let (core, rim_dn) = (v.core_dn as f32, v.rim_dn as f32);
    // 점이 렌즈 안이면 2, 테 안이면 1, 밖이면 0.
    let zone = |l: &LensVoid, xn: f64, yn: f64| -> u8 {
        let u = (xn - l.cx) / l.half_w;
        let hy = l.half_t * (1.0 - u * u);
        let dy = (yn - (model.interface_y(xn) + l.off)).abs();
        if dy < hy {
            2
        } else if l.rim > 0.0 && dy < hy + l.rim && u.abs() < 1.0 + l.rim / l.half_w {
            1
        } else {
            0
        }
    };
    for l in lenses {
        let ex = l.half_w + l.rim + 2.0 * s;
        let ey = l.half_t + l.off.abs() + l.rim + amp + 2.0 * s;
        let (mut u0, mut u1, mut v0, mut v1) = (
            f64::INFINITY,
            f64::NEG_INFINITY,
            f64::INFINITY,
            f64::NEG_INFINITY,
        );
        for (dx, dy) in [(-ex, -ey), (ex, -ey), (-ex, ey), (ex, ey)] {
            let (u, vv) = f.to_px(l.cx + dx, dy);
            u0 = u0.min(u);
            u1 = u1.max(u);
            v0 = v0.min(vv);
            v1 = v1.max(vv);
        }
        if u1 < 0.0 || v1 < 0.0 || u0 >= w as f64 || v0 >= h as f64 {
            continue;
        }
        let xa = u0.floor().max(0.0) as usize;
        let xb = (u1.ceil().max(0.0) as usize).min(w - 1);
        let ya = v0.floor().max(0.0) as usize;
        let yb = (v1.ceil().max(0.0) as usize).min(h - 1);
        for y in ya..=yb {
            for x in xa..=xb {
                let i = y * w + x;
                let (xn, yn) = f.to_nm(x as f64 + 0.5, y as f64 + 0.5);
                if zone(l, xn, yn) == 2 {
                    mask[i] = 1;
                }
                let (mut a, mut b) = (0u32, 0u32);
                for sy in 0..3 {
                    for sx in 0..3 {
                        let (px, py) = f.to_nm(
                            x as f64 + (sx as f64 + 0.5) / 3.0,
                            y as f64 + (sy as f64 + 0.5) / 3.0,
                        );
                        match zone(l, px, py) {
                            2 => a += 1,
                            1 => b += 1,
                            _ => {}
                        }
                    }
                }
                if a + b > 0 {
                    let (a, b) = (a as f32 / 9.0, b as f32 / 9.0);
                    let old = img[i];
                    img[i] = old * (1.0 - a - b) + core * a + rim_dn * b;
                }
            }
        }
    }
    mask
}

/// 재질 경계(구역 종류가 바뀌는 곳) 둘레에만 가우시안 흐림을 섞는다.
///
/// 경계에서 `1.5 * sigma`화소 안은 흐린 영상으로 바꾸고, `3 * sigma`화소까지 차츰 원래 영상으로 돌아온다.
/// grain 사이 경계(같은 Cu 종류)와 절연막 안의 가로 선은 경계로 치지 않는다.
pub(crate) fn material_transition(img: &mut [f32], zones: &[u32], w: usize, h: usize, sigma: f64) {
    if sigma < 0.05 || w == 0 || h == 0 {
        return;
    }
    let n = w * h;
    const FAR: u32 = u32::MAX / 4;
    let mut dist = vec![FAR; n];
    let mut any = false;
    for y in 0..h {
        for x in 0..w {
            let i = y * w + x;
            let k = zone_kind(zones[i]);
            if x + 1 < w && zone_kind(zones[i + 1]) != k {
                dist[i] = 0;
                dist[i + 1] = 0;
                any = true;
            }
            if y + 1 < h && zone_kind(zones[i + w]) != k {
                dist[i] = 0;
                dist[i + w] = 0;
                any = true;
            }
        }
    }
    if !any {
        return;
    }
    // 3-4 chamfer 거리(화소 거리의 약 3배).
    for y in 0..h {
        for x in 0..w {
            let i = y * w + x;
            let mut d = dist[i];
            if x > 0 {
                d = d.min(dist[i - 1] + 3);
            }
            if y > 0 {
                d = d.min(dist[i - w] + 3);
                if x > 0 {
                    d = d.min(dist[i - w - 1] + 4);
                }
                if x + 1 < w {
                    d = d.min(dist[i - w + 1] + 4);
                }
            }
            dist[i] = d;
        }
    }
    for y in (0..h).rev() {
        for x in (0..w).rev() {
            let i = y * w + x;
            let mut d = dist[i];
            if x + 1 < w {
                d = d.min(dist[i + 1] + 3);
            }
            if y + 1 < h {
                d = d.min(dist[i + w] + 3);
                if x + 1 < w {
                    d = d.min(dist[i + w + 1] + 4);
                }
                if x > 0 {
                    d = d.min(dist[i + w - 1] + 4);
                }
            }
            dist[i] = d;
        }
    }
    let mut soft = img.to_vec();
    gaussian_blur(&mut soft, w, h, sigma);
    let inner = (1.5 * sigma).max(1.0);
    let outer = 2.0 * inner;
    for i in 0..n {
        let d = dist[i] as f64 / 3.0;
        let wgt = if d <= inner {
            1.0
        } else if d < outer {
            (outer - d) / inner
        } else {
            continue;
        };
        img[i] += (wgt as f32) * (soft[i] - img[i]);
    }
}

/// Cu-Cu 접합면을 따라 밝기를 더한다(음수면 어두운 선). 접합면을 넘은 grain 안(위아래가 같은
/// 밝기 묶음)에는 그리지 않는다. 접합 쌍이 아니거나 세기·두께가 0이면 아무것도 하지 않는다.
pub(crate) fn cu_bond_line(
    img: &mut [f32],
    zones: &[u32],
    w: usize,
    h: usize,
    model: &Model,
    spec: &SynthSpec,
) {
    let b = &spec.bond;
    if spec.layout != Layout::Bonded || b.cu_line_dn == 0.0 || b.cu_line_thickness_nm <= 0.0 {
        return;
    }
    let f = &model.st.frame;
    let half = 0.5 * b.cu_line_thickness_nm;
    let py = f.py_nm;
    let reach = half + py;
    for y in 0..h {
        for x in 0..w {
            let i = y * w + x;
            if zone_kind(zones[i]) != KIND_CU {
                continue;
            }
            let (xn, yn) = f.to_nm(x as f64 + 0.5, y as f64 + 0.5);
            let yi = model.interface_y(xn);
            let dy = (yn - yi).abs();
            if dy >= reach {
                continue;
            }
            let cover = ((half - dy) / py + 0.5).clamp(0.0, 1.0);
            if cover <= 0.0 {
                continue;
            }
            let za = model.zone_at(xn, yi - reach);
            let zb = model.zone_at(xn, yi + reach);
            if zone_kind(za) == KIND_CU
                && zone_kind(zb) == KIND_CU
                && model.paint_code(za) == model.paint_code(zb)
            {
                continue;
            }
            img[i] += (b.cu_line_dn * cover) as f32;
        }
    }
}

/// 가는 커튼 하나(답에 적는 값 + 그릴 때만 쓰는 값).
#[derive(Debug, Clone, Copy)]
pub(crate) struct ThinCurtain {
    pub record: CurtainRecord,
    flank: f64,
    seed: u64,
}

/// 설정에 따라 가는 커튼을 뽑는다. 수나 세기가 0이면 빈 목록이다.
///
/// `thin_curtain_anchor_fraction`만큼은 `anchors`의 자리(맨 위 재질 경계 또는 pore 바로 아래)에서
/// 시작한다. pore가 있으면 그 가운데 40 %쯤은 pore 아래에서 시작한다.
pub(crate) fn make_thin_curtains(
    spec: &SynthSpec,
    rng: &mut Rng,
    anchors: &CurtainAnchors,
) -> Vec<ThinCurtain> {
    let q = &spec.degrade;
    let mut out = Vec::new();
    if q.thin_curtain_count == 0 || q.thin_curtain_strength_dn <= 0.0 {
        return out;
    }
    let (w, h) = (spec.width as f64, spec.height as f64);
    for _ in 0..q.thin_curtain_count {
        // 시작 자리를 고정할지(0: 임의 높이, 1: 맨 위 재질 경계, 2: pore 아래).
        let mut anchor = 0u8;
        if q.thin_curtain_anchor_fraction > 0.0 && rng.chance(q.thin_curtain_anchor_fraction) {
            anchor = if !anchors.pores.is_empty() && rng.chance(0.4) {
                2
            } else {
                1
            };
        }
        let mut x_center_px = rng.range(0.0, w);
        let width_px = rng.range(q.thin_curtain_width_px.0, q.thin_curtain_width_px.1);
        let sign = if rng.chance(q.thin_curtain_dark_fraction) {
            -1.0
        } else {
            1.0
        };
        let amplitude_dn =
            sign * q.thin_curtain_strength_dn * rng.range(q.thin_curtain_min_strength_frac, 1.0);
        let mut y_start_px = rng.range(-0.1 * h, 0.45 * h);
        match anchor {
            1 => {
                let col = (x_center_px.floor().max(0.0) as usize)
                    .min(anchors.top_edge.len().saturating_sub(1));
                let edge = anchors.top_edge.get(col).copied().unwrap_or(-1.0);
                if edge >= 0.0 {
                    y_start_px = edge + rng.range(0.0, 2.0);
                }
            }
            2 => {
                let k = rng.below(anchors.pores.len() as u64) as usize;
                let (px, py) = anchors.pores[k];
                x_center_px = (px + rng.range(-0.5, 0.5)).clamp(0.0, w);
                y_start_px = py;
            }
            _ => {}
        }
        let length = rng.range(q.thin_curtain_length_frac.0, q.thin_curtain_length_frac.1) * h;
        let seed = rng.next_u64();
        out.push(ThinCurtain {
            record: CurtainRecord {
                x_center_px,
                width_px,
                amplitude_dn,
                y_start_px,
                y_end_px: y_start_px + length.max(1.0),
                thin: true,
            },
            flank: q.thin_curtain_flank,
            seed,
        });
    }
    out
}

/// 구간 `[a, b]`와 화소 `[x, x+1]`이 겹치는 길이.
#[inline]
fn overlap(x: f64, a: f64, b: f64) -> f64 {
    ((x + 1.0).min(b) - x.max(a)).max(0.0)
}

/// 가는 커튼을 더한다. 시작점 아래로 몇 화소에 걸쳐 세기가 올라오고, 끝으로 가며 0으로 약해진다.
///
/// `ref_dn`이 0보다 크면 커튼의 밝기 차가 그 자리 밝기에 비례한다(밝기 `v`에서 진폭 x `v / ref_dn`).
/// 커튼은 표면 요철이 신호를 바꾸는 것이라 어두운 절연막에서는 약하고 밝은 Cu에서는 세다.
/// 0이면 어디서나 같은 DN을 더한다(이전 동작).
pub(crate) fn apply_thin_curtains(
    img: &mut [f32],
    w: usize,
    h: usize,
    curtains: &[ThinCurtain],
    ref_dn: f64,
) {
    if w == 0 || h == 0 {
        return;
    }
    let inv_ref = if ref_dn > 0.0 { 1.0 / ref_dn } else { 0.0 };
    for c in curtains {
        let r = c.record;
        let a = r.x_center_px - 0.5 * r.width_px;
        let b = r.x_center_px + 0.5 * r.width_px;
        let xa = (a - 1.0).floor().max(0.0);
        let xb = (b + 1.0).ceil().min(w as f64 - 1.0);
        if xb < xa {
            continue;
        }
        let (xa, xb) = (xa as usize, xb as usize);
        let profile: Vec<f64> = (xa..=xb)
            .map(|x| {
                let x = x as f64;
                overlap(x, a, b) - c.flank * (overlap(x, a - 1.0, a) + overlap(x, b, b + 1.0))
            })
            .collect();
        let length = r.y_end_px - r.y_start_px;
        let ys = r.y_start_px.max(0.0).floor() as usize;
        let ye = (r.y_end_px.min(h as f64).ceil().max(0.0) as usize).min(h);
        for y in ys..ye {
            let yc = y as f64 + 0.5;
            let t = (yc - r.y_start_px) / length;
            if t <= 0.0 || t >= 1.0 {
                continue;
            }
            let onset = ((yc - r.y_start_px) / 4.0).min(1.0);
            // 대부분의 길이에서 세다가 끝으로 가며 0이 된다((1 - t)^0.7).
            let fade = dmath::exp(0.7 * dmath::ln(1.0 - t));
            let wobble = 0.8 + 0.2 * value_noise(c.seed, yc / 30.0, 0.5);
            let env = r.amplitude_dn * onset * fade * wobble;
            let row = &mut img[y * w + xa..=y * w + xb];
            for (v, &p) in row.iter_mut().zip(profile.iter()) {
                if inv_ref > 0.0 {
                    *v += (env * p * (*v as f64).max(0.0) * inv_ref) as f32;
                } else {
                    *v += (env * p) as f32;
                }
            }
        }
    }
}

/// 잡음을 더한다: 흰 잡음과 화소 사이에 상관이 있는 잡음을 분산 비율 `corr_fraction`으로 섞는다.
///
/// 상관 잡음은 흰 잡음을 시그마 `corr_sigma` 가우시안으로 거르고 표준편차를 1로 다시 맞춘 것이다.
/// 화소마다의 표준편차는 `sqrt(sigma^2 + (ratio * 밝기)^2)`로 섞는 비율과 상관없다.
/// `corr_fraction`이 0이면 예전 흰 잡음과 바이트까지 같다.
#[allow(clippy::too_many_arguments)]
pub(crate) fn apply_mixed_noise(
    img: &mut [f32],
    w: usize,
    h: usize,
    seed: u64,
    sigma: f64,
    ratio: f64,
    corr_fraction: f64,
    corr_sigma: f64,
) {
    if corr_fraction <= 0.0 || corr_sigma < 0.05 {
        apply_noise(img, w, h, seed, sigma, ratio);
        return;
    }
    if (sigma <= 0.0 && ratio <= 0.0) || w == 0 {
        return;
    }
    let mut field = vec![0.0f32; w * h];
    for y in 0..h {
        let mut rng = Rng::fork(seed, stream::NOISE_CORR + ((y as u64) << 12));
        for v in field[y * w..(y + 1) * w].iter_mut() {
            *v = rng.normal() as f32;
        }
    }
    gaussian_blur(&mut field, w, h, corr_sigma);
    // 1차 가중치 k로 가로·세로 두 번 거른 흰 잡음의 분산은 (sum k^2)^2이다.
    let k = gauss_kernel(corr_sigma);
    let s1: f64 = (k[0] as f64) * (k[0] as f64)
        + 2.0 * k[1..].iter().map(|&v| (v as f64) * (v as f64)).sum::<f64>();
    let scale = 1.0 / s1;
    let a = (1.0 - corr_fraction).max(0.0).sqrt();
    let b = corr_fraction.min(1.0).sqrt() * scale;
    for y in 0..h {
        let mut rng = Rng::fork(seed, stream::NOISE + ((y as u64) << 12));
        let row = &mut img[y * w..(y + 1) * w];
        let corr = &field[y * w..(y + 1) * w];
        for (v, &c) in row.iter_mut().zip(corr.iter()) {
            let signal = (*v as f64).max(0.0) * ratio;
            let sd = (sigma * sigma + signal * signal).sqrt();
            *v = (*v as f64 + sd * (a * rng.normal() + b * c as f64)) as f32;
        }
    }
}

/// 잡음 설정 묶음(`DegradeSpec`에서 잡음에 쓰는 값만 모은 것).
#[derive(Debug, Clone, Copy)]
pub(crate) struct NoiseModel {
    pub sigma: f64,
    pub ratio: f64,
    pub corr_fraction: f64,
    pub corr_sigma: f64,
    pub corr_aspect: f64,
    pub level_ref: f64,
    pub level_exp: f64,
    pub floor: f64,
}

impl NoiseModel {
    pub fn from_spec(q: &crate::spec::DegradeSpec) -> NoiseModel {
        NoiseModel {
            sigma: q.noise_sigma_dn,
            ratio: q.noise_signal_ratio,
            corr_fraction: q.noise_corr_fraction,
            corr_sigma: q.noise_corr_sigma_px,
            corr_aspect: q.noise_corr_aspect,
            level_ref: q.noise_level_ref_dn,
            level_exp: q.noise_level_exponent,
            floor: q.noise_floor_dn,
        }
    }

    /// 밝기 `v`에서의 잡음 표준편차.
    #[inline]
    fn sd(&self, v: f64) -> f64 {
        let s = if self.level_ref > 0.0 {
            let r = v.max(0.0) / self.level_ref;
            if r <= 0.0 {
                0.0
            } else {
                self.sigma * dmath::exp(self.level_exp * dmath::ln(r))
            }
        } else {
            self.sigma
        };
        let signal = v.max(0.0) * self.ratio;
        (s * s + self.floor * self.floor + signal * signal).sqrt()
    }
}

/// 잡음을 더한다. 밝기에 따른 잡음 세기·바닥 잡음·세로 결을 쓰지 않으면 `apply_mixed_noise`와
/// 바이트까지 같다.
///
/// 화소마다의 표준편차는 `sqrt((sigma * (v / ref)^exp)^2 + floor^2 + (ratio * v)^2)`이고(`ref`가 0이면
/// 첫 항은 `sigma`), 그 가운데 분산 몫 `corr_fraction`은 화소 사이에 상관이 있다. 상관 잡음은 흰
/// 잡음을 가로 시그마 `corr_sigma`, 세로 시그마 `corr_sigma * corr_aspect`의 가우시안으로 거르고
/// 표준편차를 1로 다시 맞춘 것이다.
pub(crate) fn apply_noise_model(img: &mut [f32], w: usize, h: usize, seed: u64, m: &NoiseModel) {
    let legacy = m.level_ref <= 0.0 && m.floor <= 0.0 && m.corr_aspect == 1.0;
    if legacy {
        apply_mixed_noise(
            img,
            w,
            h,
            seed,
            m.sigma,
            m.ratio,
            m.corr_fraction,
            m.corr_sigma,
        );
        return;
    }
    if (m.sigma <= 0.0 && m.ratio <= 0.0 && m.floor <= 0.0) || w == 0 {
        return;
    }
    let use_corr = m.corr_fraction > 0.0 && m.corr_sigma >= 0.05;
    let (a, b, field) = if use_corr {
        let mut field = vec![0.0f32; w * h];
        for y in 0..h {
            let mut rng = Rng::fork(seed, stream::NOISE_CORR + ((y as u64) << 12));
            for v in field[y * w..(y + 1) * w].iter_mut() {
                *v = rng.normal() as f32;
            }
        }
        let sx = m.corr_sigma;
        let sy = m.corr_sigma * m.corr_aspect;
        crate::render::gaussian_blur_xy(&mut field, w, h, sx, sy);
        // 가로 가중치 kx, 세로 가중치 ky로 거른 흰 잡음의 분산은 (sum kx^2)(sum ky^2)다.
        let sum_sq = |s: f64| -> f64 {
            if s < 0.05 {
                return 1.0;
            }
            let k = gauss_kernel(s);
            (k[0] as f64) * (k[0] as f64)
                + 2.0 * k[1..].iter().map(|&v| (v as f64) * (v as f64)).sum::<f64>()
        };
        let scale = 1.0 / (sum_sq(sx) * sum_sq(sy)).sqrt();
        (
            (1.0 - m.corr_fraction).max(0.0).sqrt(),
            m.corr_fraction.min(1.0).sqrt() * scale,
            field,
        )
    } else {
        (1.0, 0.0, Vec::new())
    };
    for y in 0..h {
        let mut rng = Rng::fork(seed, stream::NOISE + ((y as u64) << 12));
        let row = &mut img[y * w..(y + 1) * w];
        for (x, v) in row.iter_mut().enumerate() {
            let sd = m.sd(*v as f64);
            let c = if use_corr {
                field[y * w + x] as f64
            } else {
                0.0
            };
            *v = (*v as f64 + sd * (a * rng.normal() + b * c)) as f32;
        }
    }
}

/// 자리마다 시그마가 조금씩 다른 흐림. `vary`가 0이면 `gaussian_blur`와 같다.
///
/// 시그마 `sigma * (1 - vary)`와 `sigma * (1 + vary)`로 흐린 두 영상을 넓은 매끄러운 무늬
/// (영상 긴 변의 1/5 크기)의 비율로 섞는다.
pub(crate) fn blur_with_variation(
    img: &mut [f32],
    w: usize,
    h: usize,
    sigma: f64,
    vary: f64,
    seed: u64,
) {
    if vary <= 0.0 || sigma < 0.05 || w == 0 || h == 0 {
        gaussian_blur(img, w, h, sigma);
        return;
    }
    let mut sharp = img.to_vec();
    gaussian_blur(&mut sharp, w, h, sigma * (1.0 - vary));
    gaussian_blur(img, w, h, sigma * (1.0 + vary));
    let scale = 0.2 * w.max(h) as f64;
    let s = crate::rng::mix64(seed ^ stream::BLUR_VARY);
    for y in 0..h {
        for x in 0..w {
            let i = y * w + x;
            let t = 0.5 + 0.5 * value_noise(s, x as f64 / scale, y as f64 / scale);
            img[i] = sharp[i] + (t as f32) * (img[i] - sharp[i]);
        }
    }
}

/// 가는 커튼이 시작할 수 있는 자리: 열마다 맨 위 재질 경계의 화소 y, 그리고 pore 바로 아래 점들.
#[derive(Debug, Clone, Default)]
pub(crate) struct CurtainAnchors {
    /// 열마다 위에서 처음 재료가 바뀌는 행(화소 y, 가장자리 좌표). 없으면 음수.
    pub top_edge: Vec<f64>,
    /// pore 바로 아래 점(화소 좌표).
    pub pores: Vec<(f64, f64)>,
}

impl CurtainAnchors {
    /// 화소 중심의 구역 지도와 pore 목록으로 만든다.
    pub fn new(zones: &[u32], w: usize, h: usize, model: &Model, voids: &[VoidShape]) -> Self {
        let mut top_edge = vec![-1.0f64; w];
        if h > 1 {
            for (x, slot) in top_edge.iter_mut().enumerate() {
                let k0 = crate::model::material_kind(zones[x]);
                for y in 1..h {
                    if crate::model::material_kind(zones[y * w + x]) != k0 {
                        *slot = y as f64;
                        break;
                    }
                }
            }
        }
        let f = &model.st.frame;
        let pores = voids
            .iter()
            .filter(|v| v.kind == VoidKind::Pore)
            .map(|v| {
                let (u, vv) = f.to_px(v.cx, v.cy);
                (u, vv + v.ry_max() / f.py_nm)
            })
            .collect();
        CurtainAnchors { top_edge, pores }
    }
}

/// 가로 스캔 줄 잡음: 행마다 표준편차 `sd`의 밝기를 더한다.
pub(crate) fn apply_line_noise(img: &mut [f32], w: usize, h: usize, seed: u64, sd: f64) {
    if sd <= 0.0 || w == 0 {
        return;
    }
    let mut rng = Rng::fork(seed, stream::LINE_NOISE);
    for y in 0..h {
        let off = (sd * rng.normal()) as f32;
        for v in img[y * w..(y + 1) * w].iter_mut() {
            *v += off;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn stats(v: &[f32]) -> (f64, f64) {
        let n = v.len() as f64;
        let m = v.iter().map(|&x| x as f64).sum::<f64>() / n;
        let var = v
            .iter()
            .map(|&x| (x as f64 - m) * (x as f64 - m))
            .sum::<f64>()
            / n;
        (m, var.sqrt())
    }

    /// 가운데 부분의 가로 이웃 상관계수.
    fn lag1(v: &[f32], w: usize, h: usize) -> f64 {
        let (mut s, mut s0) = (0.0, 0.0);
        let (m, _) = stats(v);
        for y in 8..h - 8 {
            for x in 8..w - 9 {
                let a = v[y * w + x] as f64 - m;
                let b = v[y * w + x + 1] as f64 - m;
                s += a * b;
                s0 += a * a;
            }
        }
        s / s0
    }

    #[test]
    fn mixed_noise_keeps_sigma_and_adds_correlation() {
        let (w, h) = (300, 240);
        for (f, sig) in [(0.0, 1.0), (0.5, 1.0), (1.0, 0.6), (1.0, 1.5)] {
            let mut img = vec![100.0f32; w * h];
            apply_mixed_noise(&mut img, w, h, 3, 8.0, 0.0, f, sig);
            let inner: Vec<f32> = (8..h - 8)
                .flat_map(|y| img[y * w + 8..y * w + w - 8].to_vec())
                .collect();
            let (m, sd) = stats(&inner);
            assert!((m - 100.0).abs() < 0.3, "f={f}: 평균 {m}");
            assert!((sd - 8.0).abs() < 0.4, "f={f} s={sig}: 표준편차 {sd}");
            let rho = lag1(&img, w, h);
            // 가중치 k로 거른 흰 잡음의 가로 이웃 상관은 sum k[i] k[i+1] / sum k[i]^2다
            // (시그마가 크면 exp(-1 / (4 s^2))에 가깝다).
            let k = gauss_kernel(sig);
            let full: Vec<f64> = k
                .iter()
                .rev()
                .chain(k[1..].iter())
                .map(|&v| v as f64)
                .collect();
            let num: f64 = full.windows(2).map(|p| p[0] * p[1]).sum();
            let den: f64 = full.iter().map(|v| v * v).sum();
            let want = f * num / den;
            assert!(
                (rho - want).abs() < 0.05,
                "f={f} s={sig}: 상관 {rho}, 기대 {want}"
            );
        }
        // 비율 0은 예전 흰 잡음과 같다.
        let mut a = vec![50.0f32; w * h];
        let mut b = a.clone();
        apply_mixed_noise(&mut a, w, h, 7, 5.0, 0.01, 0.0, 1.0);
        apply_noise(&mut b, w, h, 7, 5.0, 0.01);
        assert_eq!(a, b);
    }

    /// 가운데 부분의 세로 이웃 상관계수.
    fn lag1_vertical(v: &[f32], w: usize, h: usize) -> f64 {
        let (mut s, mut s0) = (0.0, 0.0);
        let (m, _) = stats(v);
        for y in 8..h - 9 {
            for x in 8..w - 8 {
                let a = v[y * w + x] as f64 - m;
                let b = v[(y + 1) * w + x] as f64 - m;
                s += a * b;
                s0 += a * a;
            }
        }
        s / s0
    }

    #[test]
    fn noise_model_scales_with_brightness_and_has_vertical_grain() {
        let (w, h) = (240, 200);
        let m = NoiseModel {
            sigma: 6.0,
            ratio: 0.0,
            corr_fraction: 0.8,
            corr_sigma: 0.7,
            corr_aspect: 2.5,
            level_ref: 110.0,
            level_exp: 0.9,
            floor: 0.5,
        };
        let sd_at = |level: f32| {
            let mut img = vec![level; w * h];
            apply_noise_model(&mut img, w, h, 4, &m);
            stats(&img).1
        };
        let (dark, bright) = (sd_at(25.0), sd_at(110.0));
        let want_dark = (6.0f64 * (25.0f64 / 110.0).powf(0.9)).hypot(0.5);
        assert!((bright - 6.0f64.hypot(0.5)).abs() < 0.3, "밝은 곳 {bright}");
        assert!(
            (dark - want_dark).abs() < 0.15,
            "어두운 곳 {dark}, 기대 {want_dark}"
        );
        assert!(bright > 3.0 * dark);
        // 세로 결: 세로 이웃 상관이 가로보다 크다.
        let mut img = vec![110.0f32; w * h];
        apply_noise_model(&mut img, w, h, 4, &m);
        let (rx, ry) = (lag1(&img, w, h), lag1_vertical(&img, w, h));
        assert!(ry > rx + 0.15, "가로 {rx}, 세로 {ry}");
        // 세기·바닥·결을 쓰지 않으면 예전 잡음과 바이트까지 같다.
        let legacy = NoiseModel {
            level_ref: 0.0,
            floor: 0.0,
            corr_aspect: 1.0,
            ..m
        };
        let mut a = vec![80.0f32; w * h];
        let mut b = a.clone();
        apply_noise_model(&mut a, w, h, 9, &legacy);
        apply_mixed_noise(&mut b, w, h, 9, 6.0, 0.0, 0.8, 0.7);
        assert_eq!(a, b);
    }

    #[test]
    fn varying_blur_stays_between_the_two_sigmas() {
        let (w, h) = (200, 160);
        let mut base = vec![0.0f32; w * h];
        for y in 0..h {
            for x in w / 2..w {
                base[y * w + x] = 100.0;
            }
        }
        // 흔들림 0이면 보통 흐림과 같다.
        let mut a = base.clone();
        let mut b = base.clone();
        blur_with_variation(&mut a, w, h, 1.5, 0.0, 3);
        gaussian_blur(&mut b, w, h, 1.5);
        assert_eq!(a, b);
        // 흔들리면 화소마다 두 시그마로 흐린 값 사이에 있다.
        let mut lo = base.clone();
        let mut hi = base.clone();
        gaussian_blur(&mut lo, w, h, 1.5 * 0.6);
        gaussian_blur(&mut hi, w, h, 1.5 * 1.4);
        let mut v = base.clone();
        blur_with_variation(&mut v, w, h, 1.5, 0.4, 3);
        for i in 0..w * h {
            let (p, q) = (lo[i].min(hi[i]), lo[i].max(hi[i]));
            assert!(v[i] >= p - 1e-3 && v[i] <= q + 1e-3);
        }
        assert_ne!(v, hi);
        assert_ne!(v, lo);
    }

    #[test]
    fn irregular_pore_and_crescent_rim() {
        let mut p = VoidShape::plain(
            VoidKind::Pore,
            0.0,
            0.0,
            10.0,
            10.0,
            (0.0, 0.0),
            3.0,
            10.0,
            220.0,
        );
        // 원이면 반지름 10 안팎으로 정확히 갈린다.
        assert!(p.contains(9.9, 0.0) && !p.contains(10.1, 0.0));
        p.wobble = [(0.3, 1.0, 0.0), (0.0, 1.0, 0.0), (0.0, 1.0, 0.0)];
        // 1차 흔들림: +x 쪽은 반지름 13, -x 쪽은 7.
        assert!(p.contains(12.9, 0.0) && !p.contains(13.1, 0.0));
        assert!(p.contains(-6.9, 0.0) && !p.contains(-7.1, 0.0));
        assert!((p.ry_max() - 13.0).abs() < 1e-9);
    }

    #[test]
    fn line_noise_shifts_whole_rows() {
        let (w, h) = (50, 400);
        let mut img = vec![10.0f32; w * h];
        apply_line_noise(&mut img, w, h, 1, 3.0);
        let rows: Vec<f32> = (0..h).map(|y| img[y * w]).collect();
        for y in 0..h {
            assert!(img[y * w..(y + 1) * w].iter().all(|&v| v == rows[y]));
        }
        let (_, sd) = stats(&rows);
        assert!((sd - 3.0).abs() < 0.4, "{sd}");
    }

    #[test]
    fn thin_curtain_is_narrow_and_fades() {
        let spec = SynthSpec {
            width: 200,
            height: 400,
            ..SynthSpec::default()
        };
        let mut s = spec.clone();
        s.degrade.thin_curtain_count = 1;
        s.degrade.thin_curtain_strength_dn = 40.0;
        s.degrade.thin_curtain_dark_fraction = 0.0;
        s.degrade.thin_curtain_length_frac = (0.8, 0.8);
        let cs = make_thin_curtains(&s, &mut Rng::new(5), &CurtainAnchors::default());
        assert_eq!(cs.len(), 1);
        let r = cs[0].record;
        assert!(r.thin && r.amplitude_dn > 0.0);
        assert!((r.y_end_px - r.y_start_px - 320.0).abs() < 1e-9);
        let (w, h) = (200, 400);
        let mut img = vec![0.0f32; w * h];
        apply_thin_curtains(&mut img, w, h, &cs, 0.0);
        let xc = r.x_center_px.floor() as usize;
        // 줄에서 3화소 넘게 떨어진 열은 그대로다.
        for y in 0..h {
            for x in 0..w {
                if (x as f64 + 0.5 - r.x_center_px).abs() > 0.5 * r.width_px + 2.0 {
                    assert_eq!(img[y * w + x], 0.0);
                }
            }
        }
        // 위쪽이 아래쪽보다 세고, 끝 아래는 0이다.
        let y1 = (r.y_start_px.max(0.0) + 20.0) as usize;
        let y2 = (r.y_end_px - 20.0).min(h as f64 - 1.0) as usize;
        let col = |y: usize| {
            img[y * w + xc.saturating_sub(1)..=y * w + (xc + 1).min(w - 1)]
                .iter()
                .map(|v| v.abs())
                .fold(0.0f32, f32::max)
        };
        assert!(col(y1) > col(y2), "{} vs {}", col(y1), col(y2));
        let below = r.y_end_px.ceil() as usize;
        if below < h {
            assert!((below..h).all(|y| img[y * w + xc] == 0.0));
        }
        // 세기 0이면 없다.
        s.degrade.thin_curtain_strength_dn = 0.0;
        assert!(make_thin_curtains(&s, &mut Rng::new(5), &CurtainAnchors::default()).is_empty());
    }
}
