//! 옆벽의 거친 찾기: 행마다 바깥에서 안으로 훑어 처음 만나는 강한 가로 밝기 차를 후보점으로 삼고,
//! 후보점들에서 가장 많은 점이 지지하는 직선을 순차적으로 뽑는다.

use crate::ctx::{Ctx, median};
use crate::types::PadParams;

/// 작업 격자와 창 크기(화소 단위로 풀어 둔 값).
#[derive(Debug, Clone, Copy)]
pub(crate) struct Scale {
    /// 격자 한 칸의 크기(화소).
    pub s: usize,
    /// 밝기 차를 재는 창의 폭(화소).
    pub arm: usize,
    /// 두 창 사이 간격의 절반(화소).
    pub gap: usize,
    /// 세로 평균의 반높이(화소).
    pub rhalf: usize,
    /// 건너뛸 줄무늬의 최대 폭(화소).
    pub stripe: usize,
    /// barrier 최대 두께(화소).
    pub barrier: usize,
}

impl Scale {
    /// 영상 폭과 설정으로 격자를 정한다.
    pub fn new(w: usize, p: &PadParams) -> Scale {
        let s = ((w as f64 / p.work_width as f64).round() as usize).max(1);
        Scale {
            s,
            arm: p.step_arm * s,
            gap: p.step_gap * s,
            rhalf: p.row_half * s,
            stripe: p.stripe_max * s,
            barrier: p.barrier_max * s,
        }
    }

    /// 격자 행의 수.
    pub fn rows(&self, h: usize) -> usize {
        h / self.s
    }

    /// 격자 행 `i`의 세로 평균 범위 `[ya, yb)`와 가운데의 연속 좌표 `y`.
    pub fn row_band(&self, i: usize, h: usize) -> (isize, isize, f64) {
        let c = i * self.s + self.s / 2;
        let ya = c as isize - self.rhalf as isize;
        let yb = (c + self.rhalf + 1).min(h) as isize;
        (ya.max(0), yb, c as f64 + 0.5)
    }
}

/// 옆벽 후보점 하나.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Cand {
    /// 경계의 연속 좌표 x.
    pub x: f64,
    /// 행 가운데의 연속 좌표 y.
    pub y: f64,
    /// 격자 행 번호.
    pub row: usize,
}

/// 거친 옆벽 직선 `x = a + b * y`.
#[derive(Debug, Clone, Copy)]
pub(crate) struct CoarseWall {
    /// `y = 0`에서의 x.
    pub a: f64,
    /// 기울기.
    pub b: f64,
    /// 세로 범위의 위쪽 끝(연속 좌표 y).
    pub y0: f64,
    /// 세로 범위의 아래쪽 끝.
    pub y1: f64,
    /// 범위 안의 후보점 수.
    pub n_points: usize,
    /// 범위 안에서 직선을 지지하는 후보점 수.
    pub n_inliers: usize,
    /// 지지하는 점의 잔차 RMS(화소).
    pub rms: f64,
}

impl CoarseWall {
    /// `y`에서의 x.
    pub fn x_at(&self, y: f64) -> f64 {
        self.a + self.b * y
    }
}

/// 가로 밝기 차 문턱을 영상에서 정한다. `(문턱 DN, 잡음 수준 DN, 밝기 범위 DN)`.
pub(crate) fn edge_threshold(ctx: &Ctx, sc: &Scale, p: &PadParams) -> (f64, f64, f64) {
    let (lo, hi) = ctx.percentiles(0.02, 0.98);
    let range = (hi - lo).max(0.0);
    let (g, k) = (sc.gap as isize, sc.arm as isize);
    let w = ctx.w as isize;
    let rows = sc.rows(ctx.h);
    let mut vals: Vec<f64> = Vec::new();
    let row_step = (rows / 96).max(1);
    let mut i = 0;
    while i < rows {
        let (ya, yb, _) = sc.row_band(i, ctx.h);
        let mut x = g + k;
        while x + g + k <= w {
            let l = ctx.mean(x - g - k, ya, x - g, yb);
            let r = ctx.mean(x + g, ya, x + g + k, yb);
            if let (Some(l), Some(r)) = (l, r) {
                vals.push((r - l).abs());
            }
            x += k.max(1);
        }
        i += row_step;
    }
    let sigma = 1.4826 * median(&mut vals);
    let thr = (p.edge_k_sigma * sigma)
        .max(p.edge_rel_range * range)
        .max(p.edge_min_dn);
    (thr, sigma, range)
}

/// 한쪽(왼쪽 또는 오른쪽)에서 안으로 훑어 행마다 후보점을 찾는다.
pub(crate) fn scan_side(ctx: &Ctx, sc: &Scale, thr: f64, left: bool) -> Vec<Cand> {
    let rows = sc.rows(ctx.h);
    let mut out = Vec::new();
    for i in 0..rows {
        let (ya, yb, yc) = sc.row_band(i, ctx.h);
        if let Some(x) = scan_row(ctx, sc, thr, ya, yb, left) {
            out.push(Cand { x, y: yc, row: i });
        }
    }
    out
}

/// 한 행에서 바깥부터 훑어 처음 만나는 "계단"의 위치. 좁은 줄(지나면 다시 바깥 밝기로 돌아오는 것)은 건너뛴다.
fn scan_row(ctx: &Ctx, sc: &Scale, thr: f64, ya: isize, yb: isize, left: bool) -> Option<f64> {
    let w = ctx.w as isize;
    let (g, k, st) = (sc.gap as isize, sc.arm as isize, sc.s as isize);
    let (lo, hi) = (g + k, w - g - k);
    if lo > hi {
        return None;
    }
    let dir: isize = if left { 1 } else { -1 };
    // (바깥 창 평균, 안쪽 창 평균)
    let levels = |x: isize| -> Option<(f64, f64)> {
        let l = ctx.mean(x - g - k, ya, x - g, yb)?;
        let r = ctx.mean(x + g, ya, x + g + k, yb)?;
        Some(if left { (l, r) } else { (r, l) })
    };
    // `x`에서 안쪽으로 `off`만큼 들어간 곳부터 폭 `len`인 창의 평균. 영상 밖으로 나가면 `None`.
    let inner_mean = |x: isize, off: isize, len: isize| -> Option<f64> {
        let (a, b) = if left {
            (x + off, x + off + len)
        } else {
            (x - off - len, x - off)
        };
        if a < 0 || b > w {
            return None;
        }
        ctx.mean(a, ya, b, yb)
    };
    // 줄을 건너뛴 직후에는 바깥 창에 줄이 섞여 있으므로, 줄을 만나기 전의 바깥 밝기를 잠시 대신 쓴다.
    let mut hold: Option<(isize, f64)> = None;
    let mut x = if left { lo } else { hi };
    while x >= lo && x <= hi {
        let outer_of = |xx: isize, raw: f64| -> f64 {
            match hold {
                Some((until, level)) if (until - xx) * dir > 0 => level,
                _ => raw,
            }
        };
        let Some((o_raw, i)) = levels(x) else {
            x += dir * st;
            continue;
        };
        let o = outer_of(x, o_raw);
        let d = i - o;
        if d.abs() >= thr {
            // 가까이에서 차이가 가장 큰 자리를 고른다.
            let (mut best, mut xp, mut ob) = (d.abs(), x, o);
            let mut dx = -(st - 1);
            while dx <= k + g {
                let xx = x + dir * dx;
                if xx >= lo
                    && xx <= hi
                    && let Some((o2_raw, i2)) = levels(xx)
                {
                    let o2 = outer_of(xx, o2_raw);
                    let d2 = i2 - o2;
                    if d2 * d > 0.0 && d2.abs() > best {
                        best = d2.abs();
                        xp = xx;
                        ob = o2;
                    }
                }
                dx += 1;
            }
            // 줄무늬 검사: 줄 폭 한도 안에서 바깥과 같은 밝기가 두 창 연달아 나오면 좁은 줄이다.
            let sw = 2 * st;
            let mut skip_to: Option<isize> = None;
            let mut off = st;
            while off <= sc.stripe as isize {
                if let (Some(m1), Some(m2)) =
                    (inner_mean(xp, off, sw), inner_mean(xp, off + sw, sw))
                    && (m1 - ob).abs() < 0.5 * thr
                    && (m2 - ob).abs() < 0.5 * thr
                {
                    skip_to = Some(xp + dir * off);
                    break;
                }
                off += st;
            }
            if let Some(a0) = skip_to {
                hold = Some((a0 + dir * (g + k + 1), ob));
                // 반드시 앞으로 나아간다.
                x = if (a0 - x) * dir >= st {
                    a0
                } else {
                    x + dir * st
                };
                continue;
            }
            return Some(xp as f64);
        }
        x += dir * st;
    }
    None
}

/// 후보점에서 가장 많은 점이 지지하는 직선(기울기 한도 안)을 찾는다. `(a, b, 지지 수)`.
fn hough_best(
    cands: &[Cand],
    active: &[bool],
    bin: f64,
    max_slope: f64,
    w: usize,
    h: usize,
) -> Option<(f64, f64, usize)> {
    let offset = max_slope * h as f64 + 2.0 * bin;
    let nb = (((w as f64 + 2.0 * offset) / bin).ceil() as usize).saturating_add(4);
    if nb > 50_000_000 {
        return None;
    }
    let mut hist = vec![0u32; nb];
    let mut touched: Vec<usize> = Vec::with_capacity(cands.len());
    let db = (0.75 * bin / h.max(1) as f64).max(1e-6);
    let n = ((max_slope / db).ceil() as usize).min(4000);
    let mut best: Option<(f64, f64, usize)> = None;
    // 기울기 0부터 바깥으로(0, +1, -1, +2, ...) 훑어, 지지 수가 같으면 기울기가 작은 쪽을 고른다.
    for step in 0..=(2 * n) {
        let j = if step == 0 {
            0isize
        } else if step % 2 == 1 {
            step.div_ceil(2) as isize
        } else {
            -((step / 2) as isize)
        };
        let b = j as f64 * db;
        touched.clear();
        for c in cands {
            if !active[c.row] {
                continue;
            }
            let a = c.x - b * c.y + offset;
            if a < 0.0 {
                continue;
            }
            let idx = (a / bin) as usize;
            if idx + 1 >= nb {
                continue;
            }
            hist[idx] += 1;
            touched.push(idx);
        }
        for &idx in &touched {
            let lo = idx.saturating_sub(1);
            for center in lo..=(idx + 1).min(nb - 2) {
                let left = if center > 0 { hist[center - 1] } else { 0 };
                let cnt = (left + hist[center] + hist[center + 1]) as usize;
                if best.is_none_or(|(_, _, c)| cnt > c) {
                    let a = (center as f64 + 0.5) * bin - offset;
                    best = Some((a, b, cnt));
                }
            }
        }
        for &idx in &touched {
            hist[idx] = 0;
        }
    }
    best
}

/// `x = a + b * y` 최소제곱 맞춤. 점이 2개 미만이거나 y가 모두 같으면 `None`.
fn least_squares(pts: &[(f64, f64)]) -> Option<(f64, f64)> {
    let n = pts.len() as f64;
    if pts.len() < 2 {
        return None;
    }
    let my = pts.iter().map(|p| p.1).sum::<f64>() / n;
    let mx = pts.iter().map(|p| p.0).sum::<f64>() / n;
    let (mut sxy, mut syy) = (0.0, 0.0);
    for &(x, y) in pts {
        sxy += (x - mx) * (y - my);
        syy += (y - my) * (y - my);
    }
    if syy <= 0.0 {
        return None;
    }
    let b = sxy / syy;
    Some((mx - b * my, b))
}

/// 직선 하나를 뽑는다: 지지 점이 가장 많은 직선 → 최소제곱으로 다듬기 → 이어진 세로 범위 정하기.
/// 돌려주는 것은 `(직선, 범위의 첫 행, 범위의 끝 행, 점수)`.
fn extract_line(
    cands: &[Cand],
    active: &[bool],
    nrows: usize,
    sc: &Scale,
    p: &PadParams,
    w: usize,
    h: usize,
) -> Option<(CoarseWall, usize, usize, f64)> {
    let bin = sc.s as f64;
    let tol = 1.5 * bin;
    let (mut a, mut b, _) = hough_best(cands, active, bin, p.max_wall_slope, w, h)?;
    for _ in 0..3 {
        let pts: Vec<(f64, f64)> = cands
            .iter()
            .filter(|c| active[c.row] && (c.x - a - b * c.y).abs() <= tol)
            .map(|c| (c.x, c.y))
            .collect();
        match least_squares(&pts) {
            Some((na, nb)) if nb.abs() <= p.max_wall_slope * 1.05 => {
                a = na;
                b = nb;
            }
            _ => break,
        }
    }
    // 행마다 지지(+1)·비지지(-0.6)로 점수를 매겨 점수 합이 가장 큰 이어진 구간을 고른다.
    // 어두운 grain 때문에 벽이 잠깐 안 보이는 구간은 넘어가고, 멀리 떨어진 우연한 점은 버린다.
    let mut state = vec![0i8; nrows]; // 0: 점 없음, 1: 지지, -1: 다른 곳의 점
    for c in cands {
        if c.row < nrows {
            state[c.row] = if (c.x - a - b * c.y).abs() <= tol {
                1
            } else {
                -1
            };
        }
    }
    let (mut best_score, mut best_i0, mut best_i1) = (0.0f64, 0usize, 0usize);
    let (mut cur, mut cur_i0) = (0.0f64, 0usize);
    let mut found = false;
    for i in 0..nrows {
        if !active[i] {
            cur = 0.0;
            cur_i0 = i + 1;
            continue;
        }
        let v = if state[i] == 1 { 1.0 } else { -0.6 };
        if cur <= 0.0 {
            cur = v;
            cur_i0 = i;
        } else {
            cur += v;
        }
        if state[i] == 1 && cur > best_score {
            best_score = cur;
            best_i0 = cur_i0;
            best_i1 = i;
            found = true;
        }
    }
    if !found {
        return None;
    }
    let inl: Vec<&Cand> = cands
        .iter()
        .filter(|c| c.row >= best_i0 && c.row <= best_i1 && state[c.row] == 1)
        .collect();
    let pts: Vec<(f64, f64)> = inl.iter().map(|c| (c.x, c.y)).collect();
    if let Some((na, nb)) = least_squares(&pts)
        && nb.abs() <= p.max_wall_slope * 1.05
    {
        a = na;
        b = nb;
    }
    let mut ss = 0.0;
    for &(x, y) in &pts {
        let r = x - a - b * y;
        ss += r * r;
    }
    let n_points = cands
        .iter()
        .filter(|c| c.row >= best_i0 && c.row <= best_i1)
        .count();
    let y0 = inl.iter().map(|c| c.y).fold(f64::INFINITY, f64::min);
    let y1 = inl.iter().map(|c| c.y).fold(f64::NEG_INFINITY, f64::max);
    let wall = CoarseWall {
        a,
        b,
        y0,
        y1,
        n_points,
        n_inliers: inl.len(),
        rms: if pts.is_empty() {
            0.0
        } else {
            (ss / pts.len() as f64).sqrt()
        },
    };
    Some((wall, best_i0, best_i1, best_score))
}

/// 한쪽 후보점에서 옆벽 직선을 최대 2개(위 pad, 아래 pad) 뽑는다. 위에서 아래 순서로 돌려준다.
pub(crate) fn fit_walls(
    cands: &[Cand],
    sc: &Scale,
    p: &PadParams,
    w: usize,
    h: usize,
) -> Vec<CoarseWall> {
    let nrows = sc.rows(h);
    if nrows == 0 || cands.is_empty() {
        return Vec::new();
    }
    let min_rows = (p.min_wall_frac * nrows as f64).max(6.0);
    let mut active = vec![true; nrows];
    let Some((first, i0, i1, score1)) = extract_line(cands, &active, nrows, sc, p, w, h) else {
        return Vec::new();
    };
    if score1 < min_rows {
        return Vec::new();
    }
    let lo = i0.saturating_sub(1);
    let hi = (i1 + 1).min(nrows - 1);
    for a in active.iter_mut().take(hi + 1).skip(lo) {
        *a = false;
    }
    let mut out = vec![first];
    if let Some((second, _, _, score2)) = extract_line(cands, &active, nrows, sc, p, w, h)
        && score2 >= min_rows
        && score2 >= 0.25 * score1
    {
        let (up, dn) = if second.y0 < first.y0 {
            (second, first)
        } else {
            (first, second)
        };
        let gap = dn.y0 - up.y1;
        let len_sum = (up.y1 - up.y0) + (dn.y1 - dn.y0);
        if gap <= (6.0 * sc.s as f64).max(0.6 * len_sum) {
            // 두 직선이 범위의 경계에서 만나면(어긋나지 않고 꺾이기만 하면) 만나는 높이에서 범위를 나눈다
            // (꺾이는 곳 근처의 점은 두 직선 모두에 가까워 먼저 뽑은 직선이 가져가기 때문이다).
            let (mut up, mut dn) = (up, dn);
            let db = up.b - dn.b;
            let ym = 0.5 * (up.y1 + dn.y0);
            let meet = (up.x_at(ym) - dn.x_at(ym)).abs() <= 2.0 * sc.s as f64;
            if meet && db.abs() > 0.03 {
                let y = (dn.a - up.a) / db;
                if y > up.y0 + 0.25 * (up.y1 - up.y0) && y < dn.y1 - 0.25 * (dn.y1 - dn.y0) {
                    up.y1 = up.y1.min(y);
                    dn.y0 = dn.y0.max(y);
                }
            }
            out = vec![up, dn];
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use pg_img::Gray8;

    fn rect_image(w: usize, h: usize, x0: usize, x1: usize, y0: usize, y1: usize) -> Gray8 {
        let mut img = Gray8::filled(w, h, 40);
        for y in y0..y1 {
            for x in x0..x1 {
                // 가로로 밝기가 바뀌는 조각(grain 흉내).
                let v = 90 + (((x / 23) * 53 + (y / 31) * 29) % 120) as u8;
                img.set(x, y, v);
            }
        }
        img
    }

    #[test]
    fn finds_vertical_walls_of_a_rectangle() {
        let img = rect_image(400, 300, 100, 300, 80, 220);
        let ctx = Ctx::new(&img).unwrap();
        let p = PadParams::default();
        let sc = Scale::new(img.w, &p);
        let (thr, _, _) = edge_threshold(&ctx, &sc, &p);
        let left = scan_side(&ctx, &sc, thr, true);
        let right = scan_side(&ctx, &sc, thr, false);
        let lw = fit_walls(&left, &sc, &p, img.w, img.h);
        let rw = fit_walls(&right, &sc, &p, img.w, img.h);
        assert_eq!(lw.len(), 1);
        assert_eq!(rw.len(), 1);
        assert!((lw[0].x_at(150.0) - 100.0).abs() <= 1.5, "{:?}", lw[0]);
        assert!((rw[0].x_at(150.0) - 300.0).abs() <= 1.5, "{:?}", rw[0]);
        assert!(lw[0].y0 < 95.0 && lw[0].y1 > 205.0, "{:?}", lw[0]);
    }

    #[test]
    fn narrow_bright_stripe_is_not_a_wall() {
        let mut img = rect_image(400, 300, 150, 300, 80, 220);
        for y in 0..300 {
            for x in 60..63 {
                img.set(x, y, 120);
            }
        }
        let ctx = Ctx::new(&img).unwrap();
        let p = PadParams::default();
        let sc = Scale::new(img.w, &p);
        let (thr, _, _) = edge_threshold(&ctx, &sc, &p);
        let left = scan_side(&ctx, &sc, thr, true);
        let lw = fit_walls(&left, &sc, &p, img.w, img.h);
        assert_eq!(lw.len(), 1);
        assert!((lw[0].x_at(150.0) - 150.0).abs() <= 1.5, "{:?}", lw[0]);
    }

    #[test]
    fn constant_image_has_no_walls() {
        let img = Gray8::filled(200, 150, 77);
        let ctx = Ctx::new(&img).unwrap();
        let p = PadParams::default();
        let sc = Scale::new(img.w, &p);
        let (thr, _, _) = edge_threshold(&ctx, &sc, &p);
        assert!(scan_side(&ctx, &sc, thr, true).is_empty());
        assert!(scan_side(&ctx, &sc, thr, false).is_empty());
    }
}
