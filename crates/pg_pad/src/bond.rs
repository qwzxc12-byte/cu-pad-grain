//! pad 양옆 절연막 창의 세로 밝기 윤곽: 가는 가로 선(접합선 후보)과 밝기 계단(보호층 단서)을 찾는다.

use pg_img::geom::Pt;

use crate::ctx::{Ctx, median};
use crate::types::PadParams;

/// 절연막 창 하나의 세로 윤곽.
#[derive(Debug, Clone)]
pub(crate) struct SideProfile {
    /// 창 가운데의 x(윤곽의 기준 x).
    pub xmid: f64,
    /// 윤곽을 만들 때 쓴 기울기(`dy/dx`).
    pub tilt: f64,
    /// 행별 밝기(기준 x에서 본 높이 순서, 길이 = 영상 높이).
    pub p: Vec<f64>,
    /// 행별 밝기의 잡음 수준(DN).
    pub sigma: f64,
    /// 가로 블록별 행 평균.
    blocks: Vec<Vec<f32>>,
    /// 블록 가운데의 x.
    block_xc: Vec<f64>,
}

/// 절연막에서 찾은 가는 가로 선 하나.
#[derive(Debug, Clone)]
pub(crate) struct Ridge {
    /// 기준 x에서의 선 중심 y(연속 좌표).
    pub y: f64,
    /// 주변 대비 밝기 차(DN, 부호 있음: 음수면 어두운 선).
    pub r: f64,
    /// 창을 가로로 나눈 구간마다 잰 선 위의 점.
    pub pts: Vec<Pt>,
}

/// 블록들의 행 윤곽을 기울기에 맞춰 밀어서 모은다(가운데 60%의 평균: 줄무늬·구멍 같은 국소 이상에 강하다).
fn aggregate(blocks: &[Vec<f32>], xc: &[f64], xmid: f64, tilt: f64, h: usize) -> Vec<f64> {
    let n = blocks.len();
    let mut out = vec![0.0f64; h];
    let mut vals = vec![0.0f64; n];
    let trim = if n >= 5 { n / 5 } else { 0 };
    for (y, slot) in out.iter_mut().enumerate() {
        for (j, blk) in blocks.iter().enumerate() {
            let pos = y as f64 + tilt * (xc[j] - xmid);
            vals[j] = if pos <= 0.0 {
                f64::from(blk[0])
            } else if pos >= (h - 1) as f64 {
                f64::from(blk[h - 1])
            } else {
                let i = pos as usize;
                let f = pos - i as f64;
                let a = f64::from(blk[i]);
                a + (f64::from(blk[i + 1]) - a) * f
            };
        }
        if trim > 0 {
            vals.sort_by(|a, b| a.total_cmp(b));
        }
        let used = &vals[trim..n - trim];
        *slot = used.iter().sum::<f64>() / used.len() as f64;
    }
    out
}

/// 윤곽의 잡음 수준: 이웃 세 행의 2차 차분에서 잰다(완만한 변화와 계단에는 둔감하다).
fn profile_noise(p: &[f64]) -> f64 {
    if p.len() < 5 {
        return 0.0;
    }
    let mut e: Vec<f64> = (1..p.len() - 1)
        .map(|y| (p[y - 1] - 2.0 * p[y] + p[y + 1]).abs())
        .collect();
    1.4826 * median(&mut e) / 6.0f64.sqrt()
}

/// 윤곽이 얼마나 또렷한지(2행 간격 차이의 제곱합). 기울기를 고를 때 쓴다.
fn sharpness(p: &[f64]) -> f64 {
    let mut e = 0.0;
    for y in 2..p.len() {
        let d = p[y] - p[y - 2];
        e += d * d;
    }
    e
}

/// 절연막 창 `[x0, x1)`의 세로 윤곽을 만든다. 창이 블록 하나보다 좁으면 `None`.
///
/// `tilt_prior`가 있으면 그 기울기를 쓰고(pad 윗면·아랫면에서 잰 기울기), 없으면 윤곽이 가장 또렷해지는
/// 기울기를 `±max_tilt` 안에서 찾는다.
pub(crate) fn side_profile(
    ctx: &Ctx,
    x0: usize,
    x1: usize,
    block_w: usize,
    tilt_prior: Option<f64>,
    max_tilt: f64,
) -> Option<SideProfile> {
    if x1 <= x0 || x1 > ctx.w || block_w == 0 {
        return None;
    }
    let width = x1 - x0;
    let nb = width / block_w;
    if nb == 0 {
        return None;
    }
    let h = ctx.h;
    let mut blocks = Vec::with_capacity(nb);
    let mut block_xc = Vec::with_capacity(nb);
    for j in 0..nb {
        let bx0 = x0 + j * block_w;
        let bx1 = if j + 1 == nb { x1 } else { bx0 + block_w };
        let mut col = Vec::with_capacity(h);
        for y in 0..h {
            let m = ctx
                .mean(bx0 as isize, y as isize, bx1 as isize, y as isize + 1)
                .unwrap_or(0.0);
            col.push(m as f32);
        }
        blocks.push(col);
        block_xc.push(0.5 * (bx0 + bx1) as f64);
    }
    let xmid = 0.5 * (x0 + x1) as f64;
    let tilt = match tilt_prior {
        Some(t) if t.is_finite() => t,
        _ => {
            let step = (0.5 / width as f64).max(1e-5);
            let n = ((max_tilt / step).ceil() as isize).clamp(0, 300);
            let (mut best, mut best_e) = (0.0, f64::NEG_INFINITY);
            for step_i in 0..=(2 * n) {
                let j = if step_i == 0 {
                    0
                } else if step_i % 2 == 1 {
                    (step_i + 1) / 2
                } else {
                    -(step_i / 2)
                };
                let t = j as f64 * step;
                let e = sharpness(&aggregate(&blocks, &block_xc, xmid, t, h));
                if e > best_e {
                    best_e = e;
                    best = t;
                }
            }
            best
        }
    };
    let p = aggregate(&blocks, &block_xc, xmid, tilt, h);
    let sigma = profile_noise(&p);
    Some(SideProfile {
        xmid,
        tilt,
        p,
        sigma,
        blocks,
        block_xc,
    })
}

/// 창의 구성(가는 선 검출기의 치수, 화소).
#[derive(Debug, Clone, Copy)]
struct RidgeShape {
    /// 가운데 평균의 반폭.
    hw: usize,
    /// 가운데와 양옆 기준 구간 사이의 간격.
    gap: usize,
    /// 양옆 기준 구간의 길이.
    arm: usize,
}

impl RidgeShape {
    fn reach(&self) -> usize {
        self.hw + self.gap + self.arm
    }
}

/// 윤곽의 행 `y`에서 가는 선 응답. `(응답, 위 기준 평균, 아래 기준 평균)`.
fn ridge_at(p: &[f64], y: usize, sh: &RidgeShape) -> Option<(f64, f64, f64)> {
    let reach = sh.reach();
    if y < reach || y + reach >= p.len() {
        return None;
    }
    let mean = |a: usize, b: usize| p[a..b].iter().sum::<f64>() / (b - a) as f64;
    let c = mean(y - sh.hw, y + sh.hw + 1);
    let up = mean(y - reach, y - sh.hw - sh.gap);
    let dn = mean(y + sh.hw + sh.gap + 1, y + reach + 1);
    Some((c - 0.5 * (up + dn), up, dn))
}

impl SideProfile {
    /// 가는 가로 선 후보를 찾는다(세기 순이 아니라 위에서 아래 순서).
    pub fn ridges(&self, prm: &PadParams) -> Vec<Ridge> {
        let h = self.p.len();
        // 선의 굵기를 모르므로 세 가지 반폭(기본 1, 2, 4화소)으로 찾아 가장 뚜렷한 것을 남긴다.
        let base = prm.bond_line_half_px.max(1);
        let mut found: Vec<(f64, usize, Ridge)> = Vec::new(); // (잡음 대비 세기, 반폭, 선)
        for mult in [1usize, 2, 4] {
            let hw = base * mult;
            let sh = RidgeShape {
                hw,
                gap: hw + 1,
                arm: (3 * hw).max(6),
            };
            let resp: Vec<Option<(f64, f64, f64)>> =
                (0..h).map(|y| ridge_at(&self.p, y, &sh)).collect();
            // 잡음 수준은 응답 자체의 분포에서 잰다(대부분의 행에는 선이 없다). 화소 사이에 상관이 있는
            // 잡음이나 행마다 밝기가 흔들리는 잡음도 이렇게 재면 그대로 반영된다.
            let mut mags: Vec<f64> = resp.iter().flatten().map(|v| v.0.abs()).collect();
            let sigma_r = 1.4826 * median(&mut mags);
            let thr = (prm.bond_k_sigma * sigma_r).max(prm.bond_min_dn);
            for y in 1..h.saturating_sub(1) {
                let Some((r, up, dn)) = resp[y] else { continue };
                if r.abs() < thr {
                    continue;
                }
                let prev = resp[y - 1].map_or(0.0, |v| v.0);
                let next = resp[y + 1].map_or(0.0, |v| v.0);
                // 같은 부호의 극값이어야 한다.
                if !(r.abs() >= prev.abs() && r.abs() > next.abs()) || r * prev < 0.0 {
                    continue;
                }
                // 양옆 높이가 다르면 선이 아니라 계단(층 경계)의 가장자리다.
                if (up - dn).abs() > 0.6 * r.abs() {
                    continue;
                }
                let yc = centroid(&self.p, y, r.signum(), 0.5 * (up + dn), hw + 2);
                let pts = self.segment_points(yc, r, &sh);
                let z = if sigma_r > 0.0 {
                    r.abs() / sigma_r
                } else {
                    f64::MAX
                };
                found.push((z, hw, Ridge { y: yc, r, pts }));
            }
        }
        // 가는 것부터(같은 굵기에서는 뚜렷한 것부터) 받아들이고, 이미 받아들인 선과 겹치는 것은 버린다.
        // 가는 선의 위치가 더 정확하기 때문이다(굵은 띠는 가운데가 접합선이라는 보장이 약하다).
        found.sort_by(|a, b| {
            a.1.cmp(&b.1)
                .then(b.0.total_cmp(&a.0))
                .then(a.2.y.total_cmp(&b.2.y))
        });
        let mut kept: Vec<(usize, Ridge)> = Vec::new();
        for (_, hw, r) in found {
            if kept
                .iter()
                .all(|(khw, k)| (k.y - r.y).abs() > (khw + hw + 2) as f64)
            {
                kept.push((hw, r));
            }
        }
        let mut out: Vec<Ridge> = kept.into_iter().map(|(_, r)| r).collect();
        out.sort_by(|a, b| a.y.total_cmp(&b.y));
        out
    }

    /// 창을 가로로 2~3구간으로 나눠 구간마다 선의 위치를 잰다. 구간이 좁으면 창 전체의 점 하나만 돌려준다.
    fn segment_points(&self, yc: f64, r: f64, sh: &RidgeShape) -> Vec<Pt> {
        let nb = self.blocks.len();
        let h = self.p.len();
        let whole = vec![Pt::new(self.xmid, yc)];
        let nseg = (nb / 4).min(3);
        if nseg < 2 {
            return whole;
        }
        let y_i = (yc - 0.5).round().clamp(0.0, (h - 1) as f64) as usize;
        let mut pts = Vec::new();
        for s in 0..nseg {
            let a = s * nb / nseg;
            let b = (s + 1) * nb / nseg;
            let prof = aggregate(
                &self.blocks[a..b],
                &self.block_xc[a..b],
                self.xmid,
                self.tilt,
                h,
            );
            // 창 전체의 위치에서 ±2행 안에서 가장 센 자리를 찾는다.
            let mut best: Option<(usize, f64, f64)> = None;
            for y in y_i.saturating_sub(2)..=(y_i + 2).min(h - 1) {
                if let Some((rr, up, dn)) = ridge_at(&prof, y, sh)
                    && rr * r > 0.0
                    && best.is_none_or(|(_, b, _)| rr.abs() > b)
                {
                    best = Some((y, rr.abs(), 0.5 * (up + dn)));
                }
            }
            let Some((yb, rr, base)) = best else { continue };
            if rr < 0.4 * r.abs() {
                continue;
            }
            let ys = centroid(&prof, yb, r.signum(), base, sh.hw + 2);
            let xc = self.block_xc[a..b].iter().sum::<f64>() / (b - a) as f64;
            pts.push(Pt::new(xc, ys + self.tilt * (xc - self.xmid)));
        }
        if pts.len() < 2 { whole } else { pts }
    }

    /// 높이 `y`에서의 밝기 계단: 아래쪽 평균 - 위쪽 평균(각각 길이 `arm`행, `gap`행 띄움).
    /// 창이 영상 밖으로 나가면 `None`.
    pub fn step_at(&self, y: f64, gap: usize, arm: usize) -> Option<f64> {
        if !y.is_finite() || arm == 0 {
            return None;
        }
        let yi = (y - 0.5).round();
        if yi < (gap + arm) as f64 || yi + (gap + arm) as f64 >= self.p.len() as f64 {
            return None;
        }
        let yi = yi as usize;
        let mean = |a: usize, b: usize| self.p[a..b].iter().sum::<f64>() / (b - a) as f64;
        let up = mean(yi - gap - arm, yi - gap);
        let dn = mean(yi + gap + 1, yi + gap + arm + 1);
        Some(dn - up)
    }

    /// 높이 `y`의 가는 선 세기와 그 자리의 밝기 계단. 돌려주는 것은 `(선의 세기, 계단의 크기)` (둘 다 DN, 0 이상).
    ///
    /// 선의 세기는 `y ± gap`행 안에서 위아래 기준(각각 `arm`행 평균)의 가운데 값보다 가장 많이 튀어나온 양이다.
    /// 층 경계(위아래 밝기가 다른 계단)는 계단이 크고 선의 세기는 계단의 절반을 넘지 못한다.
    /// 창이 영상 밖으로 나가면 `None`.
    pub fn line_vs_step(&self, y: f64, gap: usize, arm: usize) -> Option<(f64, f64)> {
        let step = self.step_at(y, gap, arm)?;
        let yi = (y - 0.5).round() as usize;
        let mean = |a: usize, b: usize| self.p[a..b].iter().sum::<f64>() / (b - a) as f64;
        let up = mean(yi - gap - arm, yi - gap);
        let dn = mean(yi + gap + 1, yi + gap + arm + 1);
        let base = 0.5 * (up + dn);
        let line = self.p[yi - gap..=yi + gap]
            .iter()
            .map(|v| (v - base).abs())
            .fold(0.0, f64::max);
        Some((line, step.abs()))
    }
}

/// 행 `y` 둘레의 선 중심(연속 좌표 y).
///
/// 기준 높이 대비 튀어나온 양이 꼭대기의 절반이 되는 위·아래 두 자리의 가운데를 쓴다(굵기와 상관없이
/// 대칭인 선의 가운데를 가리킨다). 두 자리를 `±3 * half`행 안에서 찾지 못하면 `±half`행의 무게중심을 쓴다.
fn centroid(p: &[f64], y: usize, sign: f64, base: f64, half: usize) -> f64 {
    let amp = |i: usize| (p[i] - base) * sign;
    // 꼭대기: ±half 안에서 가장 많이 튀어나온 행.
    let a = y.saturating_sub(half);
    let b = (y + half).min(p.len() - 1);
    let mut top = y;
    for i in a..=b {
        if amp(i) > amp(top) {
            top = i;
        }
    }
    let level = 0.5 * amp(top);
    if level > 0.0 {
        let reach = 3 * half;
        let mut up = None;
        let mut i = top;
        while i > 0 && top - i < reach {
            if amp(i - 1) < level {
                let f = (amp(i) - level) / (amp(i) - amp(i - 1)).max(1e-12);
                up = Some(i as f64 + 0.5 - f);
                break;
            }
            i -= 1;
        }
        let mut dn = None;
        let mut i = top;
        while i + 1 < p.len() && i - top < reach {
            if amp(i + 1) < level {
                let f = (amp(i) - level) / (amp(i) - amp(i + 1)).max(1e-12);
                dn = Some(i as f64 + 0.5 + f);
                break;
            }
            i += 1;
        }
        if let (Some(u), Some(d)) = (up, dn) {
            return 0.5 * (u + d);
        }
    }
    let (mut sw, mut swy) = (0.0, 0.0);
    for i in a..=b {
        let wgt = amp(i).max(0.0);
        sw += wgt;
        swy += wgt * (i as f64 + 0.5);
    }
    if sw > 0.0 { swy / sw } else { y as f64 + 0.5 }
}

#[cfg(test)]
mod tests {
    use super::*;
    use pg_img::Gray8;

    #[test]
    fn finds_thin_dark_line_but_not_a_layer_step() {
        let (w, h) = (200usize, 120usize);
        let mut img = Gray8::filled(w, h, 70);
        for x in 0..w {
            // 행 40~41: 어두운 가는 선, 행 80부터: 밝은 층.
            img.set(x, 40, 56);
            img.set(x, 41, 56);
            for y in 80..h {
                img.set(x, y, 95);
            }
        }
        let ctx = Ctx::new(&img).unwrap();
        let sp = side_profile(&ctx, 10, 190, 16, Some(0.0), 0.06).unwrap();
        let ridges = sp.ridges(&PadParams::default());
        assert_eq!(ridges.len(), 1, "{ridges:?}");
        assert!((ridges[0].y - 41.0).abs() < 0.3, "{}", ridges[0].y);
        assert!(ridges[0].r < 0.0);
        assert!(ridges[0].pts.len() >= 2);
        let step = sp.step_at(80.0, 3, 8).unwrap();
        assert!((step - 25.0).abs() < 1.0, "{step}");
        assert!(sp.step_at(40.0, 3, 8).unwrap().abs() < 1.0);
        assert!(sp.step_at(2.0, 3, 8).is_none());
    }

    #[test]
    fn follows_a_tilted_line_without_prior() {
        let (w, h) = (300usize, 100usize);
        let mut img = Gray8::filled(w, h, 70);
        for x in 0..w {
            let yc = 50.0 + 0.03 * (x as f64 - 150.0);
            let y = yc.floor() as usize;
            img.set(x, y, 50);
            img.set(x, y + 1, 50);
        }
        let ctx = Ctx::new(&img).unwrap();
        let sp = side_profile(&ctx, 0, 300, 12, None, 0.06).unwrap();
        assert!((sp.tilt - 0.03).abs() < 0.004, "{}", sp.tilt);
        let ridges = sp.ridges(&PadParams::default());
        assert_eq!(ridges.len(), 1);
        for pt in &ridges[0].pts {
            let truth = 51.0 + 0.03 * (pt.x - 150.0);
            assert!((pt.y - truth).abs() < 1.0, "{pt:?} vs {truth}");
        }
    }
}
