//! 경계 다듬기: 직선을 따라 나눈 띠마다 경계에 수직인 밝기 윤곽을 만들고,
//! 띠 사이의 밝기 흩어짐이 시작되는 곳(Cu가 시작되는 면)을 부화소로 찾는다.
//!
//! 원리: 절연막·barrier·보호층은 경계를 따라 밝기가 같고, Cu는 grain마다 밝기가 다르다.
//! 띠 `j`의 윤곽이 `바깥 공통 모양 + (c_j - 바깥) * Phi(t)`(Phi는 흐림이 만든 0→1 전이)이면
//! 띠 사이 표준편차는 `std(c_j) * Phi(t)`가 되어, 그 절반 높이가 정확히 Cu 면이다.
//! barrier가 밝든 어둡든, 보호층 평균 밝기가 Cu 평균과 같든 결과가 달라지지 않는다.
//! Cu 안의 밝기가 고른 경우(흩어짐이 없다)에는 평균 윤곽의 계단으로 대신 찾는다.

use crate::ctx::{Ctx, median, quantile};
use crate::robust::robust_fit;
use crate::types::EdgeMethod;

/// 다듬을 경계의 기하.
#[derive(Debug, Clone, Copy)]
pub(crate) struct EdgeGeom {
    /// 참이면 옆벽(`x = p0 + p1 * y`, 가로로 표본), 거짓이면 면(`y = p0 + p1 * x`, 세로로 표본).
    pub wall: bool,
    /// 직선의 절편.
    pub p0: f64,
    /// 직선의 기울기.
    pub p1: f64,
    /// 직선을 따라가는 좌표(옆벽은 y, 면은 x)의 범위 시작.
    pub u0: f64,
    /// 범위 끝.
    pub u1: f64,
    /// 안쪽(Cu 쪽)이 수직 좌표가 커지는 쪽이면 +1, 작아지는 쪽이면 -1.
    pub dir: f64,
}

/// 띠별 수직 윤곽.
#[derive(Debug, Clone)]
pub(crate) struct Bands {
    /// 띠 가운데의 직선 방향 좌표.
    pub u: Vec<f64>,
    /// 띠별 윤곽(길이 `nt`). `prof[j][k]`는 수직 거리 `tmin + k * dt`에서의 평균 밝기.
    pub prof: Vec<Vec<f32>>,
    /// 표본 간격(화소).
    pub dt: f64,
    /// 첫 표본의 수직 거리(음수: 바깥쪽).
    pub tmin: f64,
    /// 직선 방향 좌표의 가운데(기울기를 바꿀 때의 축).
    pub umid: f64,
    /// 안쪽 방향(+1/-1).
    dir: f64,
}

/// 직선을 따라 `band`개씩 묶어 띠별 윤곽을 만든다. 수직 범위는 `[-wtot, +wtot]`, 간격 `dt`.
/// 띠가 3개 미만이면 `None`.
pub(crate) fn build_bands(
    ctx: &Ctx,
    g: &EdgeGeom,
    band: usize,
    wtot: f64,
    dt: f64,
) -> Option<Bands> {
    if !(g.p0.is_finite() && g.p1.is_finite() && g.u0.is_finite() && g.u1.is_finite()) {
        return None;
    }
    if !(wtot.is_finite() && dt > 0.0 && wtot >= dt) || band == 0 {
        return None;
    }
    let lim = if g.wall { ctx.h } else { ctx.w } as f64;
    let first = (g.u0 - 0.5).ceil().max(0.0);
    let last = (g.u1 - 0.5).floor().min(lim - 1.0);
    if last < first {
        return None;
    }
    let (first, last) = (first as usize, last as usize);
    let n_along = last - first + 1;
    let n_bands = n_along / band;
    if n_bands < 3 {
        return None;
    }
    let half = (wtot / dt).ceil() as usize;
    let nt = 2 * half + 1;
    if nt.checked_mul(n_bands)? > 50_000_000 {
        return None;
    }
    let tmin = -(half as f64) * dt;
    let mut u = Vec::with_capacity(n_bands);
    let mut prof = Vec::with_capacity(n_bands);
    for j in 0..n_bands {
        let a = first + j * band;
        // 마지막 띠는 남는 표본을 모두 가진다.
        let b = if j + 1 == n_bands { last + 1 } else { a + band };
        let mut acc = vec![0.0f64; nt];
        for i in a..b {
            let uc = i as f64 + 0.5;
            let base = g.p0 + g.p1 * uc;
            for (k, slot) in acc.iter_mut().enumerate() {
                let t = tmin + k as f64 * dt;
                let v = if g.wall {
                    ctx.sample_h(base + g.dir * t, i)
                } else {
                    ctx.sample_v(i, base + g.dir * t)
                };
                *slot += f64::from(v);
            }
        }
        let n = (b - a) as f64;
        prof.push(acc.iter().map(|&s| (s / n) as f32).collect());
        u.push(0.5 * (a + b) as f64);
    }
    let umid = 0.5 * (first as f64 + last as f64 + 1.0);
    Some(Bands {
        u,
        prof,
        dt,
        tmin,
        umid,
        dir: g.dir,
    })
}

/// 한 기울기에서의 통계: 수직 거리별 평균 윤곽(띠별 바깥 밝기를 뺀 것)과 띠 사이 분산.
struct Stats {
    /// 평균 윤곽.
    p: Vec<f64>,
    /// 띠 사이 분산.
    d2: Vec<f64>,
    /// 가운데 창의 첫 표본의 수직 거리.
    t0: f64,
    /// 바깥 기준 구간의 표본 수.
    base_n: usize,
}

impl Bands {
    /// 띠의 수.
    pub fn count(&self) -> usize {
        self.u.len()
    }

    /// 기울기를 `shear`만큼 바꿨을 때(가운데를 축으로) 가운데 창 `[-wc, wc]`의 통계.
    fn stats(&self, shear: f64, wc: f64) -> Stats {
        let half_c = (wc / self.dt).floor() as usize;
        let nc = 2 * half_c + 1;
        let t0 = -(half_c as f64) * self.dt;
        let base_n = ((nc as f64 / 8.0).round() as usize).max(2).min(nc);
        let nt = self.prof.first().map_or(0, Vec::len);
        let mut sum = vec![0.0f64; nc];
        let mut sq = vec![0.0f64; nc];
        let mut tmp = vec![0.0f64; nc];
        for (j, pr) in self.prof.iter().enumerate() {
            let shift = self.dir * shear * (self.u[j] - self.umid);
            let start = (t0 + shift - self.tmin) / self.dt;
            for (k, slot) in tmp.iter_mut().enumerate() {
                let pos = start + k as f64;
                *slot = if pos <= 0.0 {
                    f64::from(pr[0])
                } else if pos >= (nt - 1) as f64 {
                    f64::from(pr[nt - 1])
                } else {
                    let i = pos as usize;
                    let f = pos - i as f64;
                    let a = f64::from(pr[i]);
                    a + (f64::from(pr[i + 1]) - a) * f
                };
            }
            let base = tmp[..base_n].iter().sum::<f64>() / base_n as f64;
            for k in 0..nc {
                let v = tmp[k] - base;
                sum[k] += v;
                sq[k] += v * v;
            }
        }
        let n = self.prof.len().max(1) as f64;
        let mut p = vec![0.0; nc];
        let mut d2 = vec![0.0; nc];
        for k in 0..nc {
            p[k] = sum[k] / n;
            d2[k] = (sq[k] / n - p[k] * p[k]).max(0.0);
        }
        Stats { p, d2, t0, base_n }
    }

    /// 기울기별 "또렷함": 평균 윤곽과 흩어짐 윤곽이 1화소 사이에 변하는 양의 제곱합.
    /// 띠들이 경계에 정확히 나란할 때 가장 크다.
    fn sharpness(&self, shear: f64, wc: f64) -> f64 {
        let st = self.stats(shear, wc);
        let lag = ((1.0 / self.dt).round() as usize).max(1);
        let mut e = 0.0;
        for k in lag..st.p.len() {
            let dp = st.p[k] - st.p[k - lag];
            let dd = st.d2[k].sqrt() - st.d2[k - lag].sqrt();
            e += dp * dp + dd * dd;
        }
        e
    }
}

/// 띠 하나에서 잰 경계 위치.
#[derive(Debug, Clone, Copy)]
struct BandEdge {
    /// 띠 가운데의 직선 방향 좌표.
    u: f64,
    /// 경계의 수직 거리.
    t: f64,
    /// 전이의 크기(DN). 맞춤의 무게로 쓴다.
    amp: f64,
}

impl Bands {
    /// 띠마다 "가장 안쪽 전이의 중간 지점"을 잰다.
    ///
    /// 안쪽 평탄부(Cu)의 밝기에서 출발해 바깥으로 가면서 밝기가 벗어나는 양이 처음 극대가 되는 곳
    /// (barrier의 극값, barrier가 없으면 절연막 높이)을 찾고, 그 절반만큼 벗어난 자리를 경계로 본다.
    /// 전이가 `min_amp`보다 작은 띠(절연막만큼 어두운 grain 등)는 뺀다.
    fn band_edges(&self, wc: f64, noise: f64, min_amp: f64) -> Vec<BandEdge> {
        let half_c = (wc / self.dt).floor() as usize;
        let nc = 2 * half_c + 1;
        let t0 = -(half_c as f64) * self.dt;
        let nt = self.prof.first().map_or(0, Vec::len);
        let start = ((t0 - self.tmin) / self.dt).round().max(0.0) as usize;
        if nt < start + nc || nc < 8 {
            return Vec::new();
        }
        let q0 = nc - (nc / 5).max(3);
        let mut out = Vec::new();
        for (j, pr) in self.prof.iter().enumerate() {
            let v = &pr[start..start + nc];
            let mut inner: Vec<f64> = v[q0..].iter().map(|&x| f64::from(x)).collect();
            let c = median(&mut inner);
            let (mut peak, mut k_peak) = (0.0f64, q0);
            for k in (0..q0).rev() {
                let dev = f64::from(v[k]) - c;
                if dev.abs() > peak.abs() {
                    peak = dev;
                    k_peak = k;
                } else if peak.abs() >= min_amp
                    && dev * peak.signum() < 0.8 * peak.abs() - 2.0 * noise
                {
                    break;
                }
            }
            if peak.abs() < min_amp || k_peak + 1 >= q0 {
                continue;
            }
            let half = 0.5 * peak.abs();
            let sgn = peak.signum();
            let mut pos = None;
            for k in (k_peak..q0).rev() {
                let d_out = (f64::from(v[k]) - c) * sgn;
                let d_in = (f64::from(v[k + 1]) - c) * sgn;
                if d_out >= half && d_in < half {
                    let f = (half - d_in) / (d_out - d_in).max(1e-12);
                    pos = Some(k as f64 + 1.0 - f);
                    break;
                }
            }
            if let Some(pos) = pos {
                out.push(BandEdge {
                    u: self.u[j],
                    t: t0 + pos * self.dt,
                    amp: peak.abs(),
                });
            }
        }
        out
    }
}

impl Bands {
    /// 수직 거리 `[ta, tb]` 구간에서 띠 사이 밝기 흩어짐(바깥 잡음을 뺀 값)의 최댓값과 바깥 잡음 수준.
    /// 구간이 창 밖이거나 비면 `None`. 벽과 Cu 사이에 벽을 따라 고른 띠(barrier)가 있는지 볼 때 쓴다.
    pub fn dispersion_between(&self, wc: f64, ta: f64, tb: f64) -> Option<(f64, f64)> {
        let st = self.stats(0.0, wc);
        let nc = st.d2.len();
        let mut out_d2: Vec<f64> = st.d2[st.base_n.min(nc)..(2 * st.base_n).min(nc)].to_vec();
        let d_out2 = median(&mut out_d2);
        let ka = ((ta - st.t0) / self.dt).ceil();
        let kb = ((tb - st.t0) / self.dt).floor();
        if !(ka.is_finite() && kb.is_finite()) || ka < 0.0 || kb < ka || kb >= nc as f64 {
            return None;
        }
        let m = st.d2[ka as usize..=kb as usize]
            .iter()
            .fold(0.0f64, |m, &v| m.max((v - d_out2).max(0.0)));
        Some((m.sqrt(), d_out2.sqrt()))
    }
}

/// 윤곽에 폭 `m`(홀수)의 이동 중앙값을 건다. 양 끝은 창을 줄여 계산한다.
///
/// 폭의 절반보다 가는 선(커튼 줄무늬, Cu 면 바깥의 가는 선)은 지워지고, 단조로운 계단은 그대로 남는다.
fn running_median(v: &[f32], m: usize) -> Vec<f64> {
    let n = v.len();
    let half = m / 2;
    let mut out = Vec::with_capacity(n);
    let mut buf: Vec<f64> = Vec::with_capacity(m);
    for k in 0..n {
        let a = k.saturating_sub(half);
        let b = (k + half + 1).min(n);
        buf.clear();
        buf.extend(v[a..b].iter().map(|&x| f64::from(x)));
        buf.sort_by(|p, q| p.total_cmp(q));
        out.push(buf[buf.len() / 2]);
    }
    out
}

/// 띠 하나에서 잰 계단.
#[derive(Debug, Clone, Copy)]
pub(crate) struct StepEdge {
    /// 띠 가운데의 직선 방향 좌표.
    pub u: f64,
    /// 계단 가운데의 수직 거리(안쪽이 +).
    pub t: f64,
    /// 계단 크기(DN).
    pub amp: f64,
    /// 계단의 치우침(화소): 밝기가 25%·50%·75% 바뀐 자리 사이의 간격 차 `(x75 - x50) - (x50 - x25)`.
    /// 대칭으로 흐려진 계단이면 0에 가깝다. 가는 세로 줄(커튼)이 계단에 붙어 있으면 크게 벗어난다.
    pub skew: f64,
}

/// `v[a..=b]`에서 `base`에서 `base + frac * rise`로 처음 넘어가는 자리(표본 번호, 선형 보간).
fn crossing(v: &[f64], a: usize, b: usize, base: f64, rise: f64, frac: f64) -> Option<f64> {
    let level = frac * rise.abs();
    let sgn = rise.signum();
    for k in a..b {
        let d0 = (v[k] - base) * sgn;
        let d1 = (v[k + 1] - base) * sgn;
        if d0 < level && d1 >= level {
            return Some(k as f64 + (level - d0) / (d1 - d0).max(1e-12));
        }
    }
    None
}

impl Bands {
    /// 띠마다 "바깥에서 처음 만나는 계단"의 위치를 잰다.
    ///
    /// 1. 윤곽에 폭 `med_px`의 이동 중앙값을 걸어 가는 세로 줄(커튼)과 Cu 면 바깥의 가는 선을 지운다.
    /// 2. 바깥(절연막)에서 안으로 가면서 2화소 간격 밝기 차가 문턱을 처음 넘는 곳의 극대를 계단으로 본다.
    ///    그 계단 뒤 `barrier_max` 안에 반대 방향의 뚜렷한 계단이 있으면(중앙값으로 지워지지 않은 굵은
    ///    barrier 선) 그 안쪽 계단을 Cu 면으로 본다.
    /// 3. 계단의 위치는 밝기 차가 극대의 절반 이상인 구간의 무게중심이다(대칭으로 흐려진 계단의 가운데).
    ///
    /// 기준이 고른 절연막이고 계단 하나만 보므로, 벽 안쪽의 grain 경계나 더 밝은 grain에 끌리지 않는다.
    /// 문턱은 `max(min_amp, 바깥쪽 밝기 차 잡음의 5배)`다. 벽에 닿은 grain이 절연막만큼 어두운 띠는
    /// 계단이 없어 빠지거나 더 안쪽의 grain 경계가 잡힌다(호출자가 강건한 직선 맞춤으로 걸러 낸다).
    pub fn step_edges(
        &self,
        wc: f64,
        min_amp: f64,
        barrier_max: f64,
        med_px: f64,
    ) -> Vec<StepEdge> {
        let half_c = (wc / self.dt).floor() as usize;
        let nc = 2 * half_c + 1;
        let t0 = -(half_c as f64) * self.dt;
        let nt = self.prof.first().map_or(0, Vec::len);
        let start = ((t0 - self.tmin) / self.dt).round().max(0.0) as usize;
        let lag = ((1.0 / self.dt).round() as usize).max(1);
        if nt < start + nc || nc < 6 * lag + 6 {
            return Vec::new();
        }
        let m = 2 * ((0.5 * med_px / self.dt).round() as usize) + 1;
        let filtered: Vec<Vec<f64>> = self
            .prof
            .iter()
            .map(|pr| running_median(&pr[start..start + nc], m))
            .collect();
        let grad = |v: &[f64], k: usize| v[k + lag] - v[k - lag];
        // 잡음: 바깥 1/4 구간의 밝기 차 크기의 중앙값.
        let q0 = (nc / 4).max(2 * lag + 1);
        let mut outer: Vec<f64> = Vec::new();
        for v in &filtered {
            for k in lag..q0.min(nc - lag) {
                outer.push(grad(v, k).abs());
            }
        }
        let sigma = 1.4826 * median(&mut outer);
        let thr = min_amp.max(5.0 * sigma);
        let reach = (((barrier_max + 1.0) / self.dt).round() as usize).max(1);
        let mut out = Vec::new();
        for (j, v) in filtered.iter().enumerate() {
            if let Some((pos, amp, skew)) = first_step(v, lag, thr, sigma, Some(reach), 0) {
                out.push(StepEdge {
                    u: self.u[j],
                    t: t0 + pos * self.dt,
                    amp,
                    skew: skew * self.dt,
                });
            }
        }
        out
    }
}

/// 윤곽 `v`에서 바깥(앞)부터 처음 만나는 계단을 잰다. 돌려주는 것은 `(가운데의 표본 자리, 크기, 치우침(표본))`.
///
/// - `lag`: 밝기 차를 재는 간격의 절반(표본). `thr`: 계단으로 보는 밝기 차. `sigma`: 잡음 수준.
/// - `reach`가 있으면 첫 계단 뒤 그 거리 안의 반대 방향 계단(굵은 선의 안쪽 면)을 대신 고른다.
/// - `hold`가 0보다 크면, 계단을 지난 뒤 그 거리만큼 밝기가 계단 크기의 절반 이상으로 이어지지 않는
///   것(잠깐 튄 것)은 건너뛰고 다음 계단을 찾는다.
///
/// 계단의 가운데는 밝기 차가 극대의 절반 이상인 구간의 무게중심이다. 창의 끝에 걸린 계단은 내지 않는다.
fn first_step(
    v: &[f64],
    lag: usize,
    thr: f64,
    sigma: f64,
    reach: Option<usize>,
    hold: usize,
) -> Option<(f64, f64, f64)> {
    let nc = v.len();
    if nc < 2 * lag + 2 {
        return None;
    }
    let grad = |k: usize| v[k + lag] - v[k - lag];
    let hi = nc - lag;
    let mut from = lag;
    loop {
        let mut k = from;
        // 처음 문턱을 넘는 곳.
        while k < hi && grad(k).abs() < thr {
            k += 1;
        }
        if k >= hi {
            return None;
        }
        // 같은 부호로 이어지는 구간의 극대.
        let sgn = grad(k).signum();
        let mut k1 = k;
        let mut kk = k;
        while kk < hi && grad(kk) * sgn > 0.0 {
            if grad(kk).abs() > grad(k1).abs() {
                k1 = kk;
            }
            kk += 1;
        }
        let mut chosen = k1;
        if let Some(reach) = reach {
            // 바로 뒤에 반대 부호의 뚜렷한 계단이 있으면 그쪽이 Cu 면이다.
            let g1 = grad(k1).abs();
            let mut k2: Option<usize> = None;
            let mut q = kk;
            while q < hi && q <= k1 + reach {
                let g = grad(q);
                if g * sgn < 0.0
                    && g.abs() >= thr.max(0.3 * g1)
                    && k2.is_none_or(|b| g.abs() > grad(b).abs())
                {
                    k2 = Some(q);
                }
                q += 1;
            }
            chosen = k2.unwrap_or(k1);
        }
        let peak = grad(chosen).abs();
        let s2 = grad(chosen).signum();
        let (mut ka, mut kb) = (chosen, chosen);
        while ka > lag && grad(ka - 1) * s2 >= 0.5 * peak {
            ka -= 1;
        }
        while kb + 1 < hi && grad(kb + 1) * s2 >= 0.5 * peak {
            kb += 1;
        }
        // 창의 끝에 걸린 계단은 위치를 믿을 수 없다.
        if ka <= lag || kb + 1 >= hi {
            return None;
        }
        let (mut sw, mut swk) = (0.0, 0.0);
        for kq in ka..=kb {
            let g = grad(kq).abs();
            sw += g;
            swk += g * kq as f64;
        }
        if sw <= 0.0 {
            return None;
        }
        let pos = swk / sw;
        // 계단 양쪽 평탄부: 같은 부호의 밝기 차가 잡음 수준으로 줄어드는 곳까지.
        let floor = (0.15 * peak).max(sigma);
        let (mut lo, mut hi2) = (ka, kb);
        while lo > lag && grad(lo - 1) * s2 >= floor {
            lo -= 1;
        }
        while hi2 + 1 < hi && grad(hi2 + 1) * s2 >= floor {
            hi2 += 1;
        }
        let lo = lo.saturating_sub(lag);
        let hi2 = (hi2 + lag).min(nc - 1);
        let rise = v[hi2] - v[lo];
        let amp = rise.abs().max(peak);
        if hold > 0 {
            // 계단 뒤에도 그 높이가 이어져야 한다.
            let end = (hi2 + hold).min(nc - 1);
            let kept = (hi2..=end).all(|q| (v[q] - v[lo]) * rise.signum() >= 0.5 * rise.abs());
            if !kept || rise.abs() < thr {
                from = kk.max(k + 1);
                continue;
            }
        }
        let skew = match (
            crossing(v, lo, hi2, v[lo], rise, 0.25),
            crossing(v, lo, hi2, v[lo], rise, 0.5),
            crossing(v, lo, hi2, v[lo], rise, 0.75),
        ) {
            (Some(a), Some(b), Some(c)) => (c - b) - (b - a),
            _ => 0.0,
        };
        return Some((pos, amp, skew));
    }
}

/// 밝기 차가 같은 부호로 이어지는 구간 하나(계단 하나).
#[derive(Debug, Clone, Copy)]
struct Run {
    /// 구간의 첫 표본.
    start: usize,
    /// 구간의 끝 표본.
    end: usize,
    /// 밝기 차가 가장 큰 표본.
    peak: usize,
    /// 그 밝기 차(부호 있음).
    g: f64,
}

impl Bands {
    /// 띠 `[j0, j1)`의 직선 방향 좌표의 가운데.
    pub fn u_center(&self, j0: usize, j1: usize) -> f64 {
        let j1 = j1.min(self.u.len());
        if j0 >= j1 {
            return self.umid;
        }
        self.u[j0..j1].iter().sum::<f64>() / (j1 - j0) as f64
    }

    /// 띠 `[j0, j1)`에서 띠 사이 밝기의 사분위 범위가 바깥에서 안으로 가며 처음 커지는 자리(수직 거리).
    ///
    /// 바깥 재질은 경계를 따라 밝기가 같고 Cu는 grain마다 다르므로, 사분위 범위가 안쪽 수준의 절반을
    /// 넘는 곳이 Cu가 시작되는 면이다. 사분위 범위는 띠 몇 개가 세로 줄(커튼)에 걸려도 흔들리지 않고,
    /// Cu 안의 가로 줄(면과 나란한 쌍정 띠)이나 면 바깥의 고른 선에도 끌리지 않는다.
    /// 띠가 8개 미만이거나 안쪽의 범위가 `min_disp`와 바깥 범위의 3배에 못 미치면 `None`.
    pub fn iqr_rise(&self, wc: f64, j0: usize, j1: usize, min_disp: f64) -> Option<f64> {
        let j1 = j1.min(self.prof.len());
        if j1 < j0 + 8 {
            return None;
        }
        let half_c = (wc / self.dt).floor() as usize;
        let nc = 2 * half_c + 1;
        let t0 = -(half_c as f64) * self.dt;
        let nt = self.prof.first().map_or(0, Vec::len);
        let start = ((t0 - self.tmin) / self.dt).round().max(0.0) as usize;
        if nt < start + nc || nc < 16 {
            return None;
        }
        let base_n = (nc / 8).max(2);
        let n = j1 - j0;
        let mut vals = vec![0.0f64; n];
        let mut iqr = vec![0.0f64; nc];
        let bases: Vec<f64> = self.prof[j0..j1]
            .iter()
            .map(|pr| {
                pr[start..start + base_n]
                    .iter()
                    .map(|&x| f64::from(x))
                    .sum::<f64>()
                    / base_n as f64
            })
            .collect();
        for (k, slot) in iqr.iter_mut().enumerate() {
            for (i, pr) in self.prof[j0..j1].iter().enumerate() {
                vals[i] = f64::from(pr[start + k]) - bases[i];
            }
            vals.sort_by(|a, b| a.total_cmp(b));
            *slot = vals[(3 * (n - 1)) / 4] - vals[(n - 1) / 4];
        }
        let mut sm = iqr.clone();
        for k in 1..nc - 1 {
            sm[k] = 0.25 * iqr[k - 1] + 0.5 * iqr[k] + 0.25 * iqr[k + 1];
        }
        let mut outer: Vec<f64> = sm[..nc / 4].to_vec();
        let d_out = median(&mut outer);
        let mut inner: Vec<f64> = sm[nc - (2 * nc) / 5..].to_vec();
        let d_in = median(&mut inner);
        if d_in - d_out < min_disp.max(3.0 * d_out) {
            return None;
        }
        let thr = d_out + 0.5 * (d_in - d_out);
        let hold = ((2.0 / self.dt) as usize).max(1);
        for k in 1..nc {
            if sm[k] >= thr && sm[k - 1] < thr {
                // 바로 뒤에서도 높게 이어져야 한다.
                let k2 = (k + hold).min(nc - 1);
                if sm[k2] >= d_out + 0.4 * (d_in - d_out) {
                    let f = (thr - sm[k - 1]) / (sm[k] - sm[k - 1]).max(1e-12);
                    return Some(t0 + (k as f64 - 1.0 + f) * self.dt);
                }
            }
        }
        None
    }
}

/// 띠 하나에서 잰 가로 면의 계단.
#[derive(Debug, Clone, Copy)]
pub(crate) struct FaceEdge {
    /// 띠 가운데의 직선 방향 좌표.
    pub u: f64,
    /// 바깥쪽 계단(가는 선이 없으면 이것이 면이다)의 수직 거리.
    pub t_outer: f64,
    /// 바깥쪽 계단의 크기(DN).
    pub amp_outer: f64,
    /// 바깥쪽 계단 앞(바깥 재질)의 밝기.
    pub before: f64,
    /// 바깥쪽 계단 뒤 barrier 최대 두께 안에서 반대 방향으로 뒤따르는 안쪽 계단.
    /// 면 바로 바깥에 어두운 선이나 barrier가 있으면 이것이 Cu가 시작되는 면이다.
    pub inner: Option<InnerStep>,
}

/// 짝을 이룬 안쪽 계단.
#[derive(Debug, Clone, Copy)]
pub(crate) struct InnerStep {
    /// 수직 거리.
    pub t: f64,
    /// 크기(DN).
    pub amp: f64,
    /// 두 계단 사이(가는 선·띠)의 밝기.
    pub mid: f64,
    /// 안쪽 계단 뒤의 밝기.
    pub after: f64,
}

impl Bands {
    /// 띠마다 가로 면(윗면·아랫면·턱)의 계단을 잰다.
    ///
    /// 면을 가로지르는 띠의 윤곽에는 세로 줄(커튼)이 가는 선으로 나타나지 않으므로 넓은 중앙값을 걸지 않는다.
    /// 밝기 차가 문턱을 넘는 구간(계단)들 가운데 가장 큰 것의 30% 이상이면서 기준선(수직 거리 0)에 가장
    /// 가까운 것을 고르고, 그 앞뒤 `barrier_max` 안에 반대 방향의 계단이 있으면 짝으로 묶어
    /// 바깥쪽·안쪽 계단을 함께 돌려준다. 어느 쪽이 Cu 면인지는 호출자가 띠들을 모아서 정한다
    /// (면을 따라 한결같이 이어지는 쪽이 재질 경계이고, grain 경계가 만든 짝은 띠마다 자리가 다르다).
    pub fn face_edges(&self, wc: f64, min_amp: f64, barrier_max: f64) -> Vec<FaceEdge> {
        let half_c = (wc / self.dt).floor() as usize;
        let nc = 2 * half_c + 1;
        let t0 = -(half_c as f64) * self.dt;
        let nt = self.prof.first().map_or(0, Vec::len);
        let start = ((t0 - self.tmin) / self.dt).round().max(0.0) as usize;
        let lag = ((1.0 / self.dt).round() as usize).max(1);
        if nt < start + nc || nc < 6 * lag + 6 {
            return Vec::new();
        }
        let profs: Vec<Vec<f64>> = self
            .prof
            .iter()
            .map(|pr| running_median(&pr[start..start + nc], 3))
            .collect();
        let grad = |v: &[f64], k: usize| v[k + lag] - v[k - lag];
        let hi = nc - lag;
        // 잡음: 모든 띠의 밝기 차 크기의 중앙값(계단은 창의 일부에만 있다).
        let mut all: Vec<f64> = Vec::new();
        for v in &profs {
            for k in lag..hi {
                all.push(grad(v, k).abs());
            }
        }
        let sigma = 1.4826 * median(&mut all);
        let thr = min_amp.max(5.0 * sigma);
        let reach = (((barrier_max + 1.0) / self.dt).round() as usize).max(1);
        let center = half_c as isize;
        let mut out = Vec::new();
        for (j, v) in profs.iter().enumerate() {
            // 계단(같은 부호로 문턱의 절반을 넘는 구간, 극대가 문턱 이상) 목록.
            let mut runs: Vec<Run> = Vec::new();
            let mut k = lag;
            while k < hi {
                let g = grad(v, k);
                if g.abs() < 0.5 * thr {
                    k += 1;
                    continue;
                }
                let sgn = g.signum();
                let s0 = k;
                let (mut pk, mut gp) = (k, g);
                while k < hi && grad(v, k) * sgn >= 0.5 * thr {
                    if grad(v, k).abs() > gp.abs() {
                        gp = grad(v, k);
                        pk = k;
                    }
                    k += 1;
                }
                if gp.abs() >= thr {
                    runs.push(Run {
                        start: s0,
                        end: k - 1,
                        peak: pk,
                        g: gp,
                    });
                }
            }
            let gmax = runs.iter().fold(0.0f64, |m, r| m.max(r.g.abs()));
            let mut anchor: Option<usize> = None;
            for (i, r) in runs.iter().enumerate() {
                if r.g.abs() >= 0.3 * gmax
                    && anchor.is_none_or(|b| {
                        (r.peak as isize - center).abs() < (runs[b].peak as isize - center).abs()
                    })
                {
                    anchor = Some(i);
                }
            }
            let Some(ia) = anchor else { continue };
            // 창의 끝에 걸린 계단은 위치를 믿을 수 없다.
            let usable = |r: &Run| r.start > lag && r.end + 1 < hi;
            // 계단의 가운데(밝기 차가 극대의 절반 이상인 구간의 무게중심)와 크기.
            let measure = |r: &Run| -> Option<(f64, f64)> {
                if !usable(r) {
                    return None;
                }
                let peak = r.g.abs();
                let s2 = r.g.signum();
                let (mut ka, mut kb) = (r.peak, r.peak);
                while ka > r.start && grad(v, ka - 1) * s2 >= 0.5 * peak {
                    ka -= 1;
                }
                while kb < r.end && grad(v, kb + 1) * s2 >= 0.5 * peak {
                    kb += 1;
                }
                let (mut sw, mut swk) = (0.0, 0.0);
                for kq in ka..=kb {
                    let g = grad(v, kq).abs();
                    sw += g;
                    swk += g * kq as f64;
                }
                if sw <= 0.0 {
                    return None;
                }
                let lo = r.start.saturating_sub(lag);
                let hi2 = (r.end + lag).min(nc - 1);
                Some((t0 + swk / sw * self.dt, (v[hi2] - v[lo]).abs().max(peak)))
            };
            let paired = |a: &Run, b: &Run| {
                a.g * b.g < 0.0
                    && b.peak.saturating_sub(a.peak) <= reach
                    && b.g.abs().min(a.g.abs()) >= thr.max(0.1 * a.g.abs().max(b.g.abs()))
            };
            let r = runs[ia];
            let before = if ia > 0 && paired(&runs[ia - 1], &r) {
                Some(runs[ia - 1])
            } else {
                None
            };
            let after = runs.get(ia + 1).filter(|n| paired(&r, n)).copied();
            let (outer, inner) = match (before, after) {
                (Some(b), _) => (b, Some(r)),
                (None, Some(n)) => (r, Some(n)),
                (None, None) => (r, None),
            };
            let Some((t_outer, amp_outer)) = measure(&outer) else {
                continue;
            };
            // 두 계단 사이의 밝기: 바깥 계단이 끝난 곳과 안쪽 계단이 시작하는 곳의 가운데 값.
            // (계단의 꼭대기까지 넣으면 Cu 쪽으로 올라가는 중간 밝기가 섞여 grain마다 달라진다.)
            let before = v[outer.start.saturating_sub(lag)];
            let inner = inner.and_then(|n| {
                let (t, amp) = measure(&n)?;
                let (a, b) = (outer.end.min(n.start), outer.end.max(n.start));
                let mid = v[((a + b) / 2).min(nc - 1)];
                Some(InnerStep {
                    t,
                    amp,
                    mid,
                    after: v[(n.end + lag).min(nc - 1)],
                })
            });
            out.push(FaceEdge {
                u: self.u[j],
                t_outer,
                amp_outer,
                before,
                inner,
            });
        }
        out
    }
}

/// 띠별 경계 위치에 무게 있는 직선 `t = alpha + beta * (u - umid)`를 강건하게 맞춘다.
/// 돌려주는 것은 `(alpha, beta, 쓴 띠의 전이 크기 중앙값)`. 띠가 모자라거나 한쪽에 몰려 있으면 `None`.
fn fit_band_edges(edges: &[BandEdge], umid: f64, span: f64) -> Option<(f64, f64, f64)> {
    if edges.len() < 4 {
        return None;
    }
    let list: Vec<(f64, f64, f64)> = edges.iter().map(|e| (e.u - umid, e.t, e.amp)).collect();
    let fit = robust_fit(&list, 1.0)?;
    let kept: Vec<&BandEdge> = edges
        .iter()
        .zip(&fit.used)
        .filter(|(_, ok)| **ok)
        .map(|(e, _)| e)
        .collect();
    if kept.len() < 4 {
        return None;
    }
    // 쓴 띠가 길이의 일부에만 몰려 있으면 기울기를 믿지 않는다.
    let lo = kept.iter().map(|e| e.u).fold(f64::INFINITY, f64::min);
    let hi = kept.iter().map(|e| e.u).fold(f64::NEG_INFINITY, f64::max);
    if hi - lo < 0.4 * span {
        return None;
    }
    let mut amps: Vec<f64> = kept.iter().map(|e| e.amp).collect();
    Some((fit.a, fit.b, median(&mut amps)))
}

/// 다듬기 설정.
#[derive(Debug, Clone, Copy)]
pub(crate) struct LocateOpts {
    /// 가운데 창의 반폭(화소).
    pub wc: f64,
    /// 기울기를 바꿔 보는 범위(±).
    pub shear_max: f64,
    /// 기울기 간격.
    pub shear_step: f64,
    /// 흩어짐으로 정할 때 필요한 최소 흩어짐(DN).
    pub min_disp: f64,
    /// barrier 최대 두께(화소).
    pub barrier_max: f64,
    /// 참이면 기울기를 띠별 경계 위치의 직선 맞춤으로 정한다(좁은 창의 정밀 단계).
    /// 거짓이면 기울기를 바꿔 가며 윤곽이 가장 또렷한 것을 고른다(넓은 창의 탐색 단계).
    pub per_band: bool,
}

/// 다듬은 결과.
#[derive(Debug, Clone, Copy)]
pub(crate) struct EdgeFit {
    /// Cu 면의 수직 거리(직선의 가운데에서, 안쪽이 +).
    pub t: f64,
    /// 고른 기울기 변화량.
    pub shear: f64,
    /// 방법.
    pub method: EdgeMethod,
    /// 안쪽 흩어짐(DN). `MeanStep`이면 계단 크기.
    pub contrast: f64,
    /// barrier 두께(화소).
    pub barrier_px: Option<f64>,
}

/// 띠 윤곽에서 Cu 면을 찾는다. 찾지 못하면 `None`.
pub(crate) fn locate(b: &Bands, o: &LocateOpts) -> Option<EdgeFit> {
    // 1) 기울기.
    let mut best_shear = 0.0;
    let mut band_fit: Option<(f64, f64, f64)> = None;
    if o.per_band {
        // 띠별 경계 위치의 직선 맞춤. 기울기가 허용 범위를 넘으면 믿지 않는다.
        let st0 = b.stats(0.0, o.wc);
        let nc0 = st0.d2.len();
        let mut out_d2: Vec<f64> = st0.d2[st0.base_n.min(nc0)..(2 * st0.base_n).min(nc0)].to_vec();
        let noise = median(&mut out_d2).sqrt();
        let edges = b.band_edges(o.wc, noise, o.min_disp.max(4.0 * noise));
        let span = b.u.last().copied().unwrap_or(0.0) - b.u.first().copied().unwrap_or(0.0);
        if let Some((alpha, beta, amp)) = fit_band_edges(&edges, b.umid, span) {
            // t = alpha + beta * (u - umid)에서 beta는 dir * (기울기 변화량)이다.
            let shear = b.dir * beta;
            if shear.abs() <= o.shear_max {
                best_shear = shear;
                band_fit = Some((alpha, beta, amp));
            }
        }
    } else if o.shear_max > 0.0 && o.shear_step > 0.0 {
        // 거친 간격으로 훑고 가장 좋은 곳 둘레를 4배 촘촘히 다시 훑는다.
        let n = ((o.shear_max / o.shear_step).ceil() as isize).clamp(1, 400);
        let mut best_e = f64::NEG_INFINITY;
        // 0부터 바깥으로 훑어, 또렷함이 같으면 원래 기울기에 가까운 쪽을 고른다.
        for step in 0..=(2 * n) {
            let j = if step == 0 {
                0
            } else if step % 2 == 1 {
                (step + 1) / 2
            } else {
                -(step / 2)
            };
            let s = j as f64 * o.shear_step;
            let e = b.sharpness(s, o.wc);
            if e > best_e {
                best_e = e;
                best_shear = s;
            }
        }
        let fine = o.shear_step / 4.0;
        let center = best_shear;
        for j in -3isize..=3 {
            if j == 0 {
                continue;
            }
            let s = center + j as f64 * fine;
            let e = b.sharpness(s, o.wc);
            if e > best_e {
                best_e = e;
                best_shear = s;
            }
        }
    }
    let st = b.stats(best_shear, o.wc);
    let nc = st.p.len();
    let dt = b.dt;
    let t_of = |k: f64| st.t0 + k * dt;

    // 2) 흩어짐 윤곽: 바깥 잡음을 빼고 [1,2,1]로 고른다.
    let mut out_d2: Vec<f64> = st.d2[st.base_n.min(nc)..(2 * st.base_n).min(nc)].to_vec();
    let d_out2 = median(&mut out_d2);
    let raw: Vec<f64> = st
        .d2
        .iter()
        .map(|&v| (v - d_out2).max(0.0).sqrt())
        .collect();
    let mut dc = raw.clone();
    for k in 1..nc.saturating_sub(1) {
        dc[k] = 0.25 * raw[k - 1] + 0.5 * raw[k] + 0.25 * raw[k + 1];
    }
    let mut inner: Vec<f64> = dc[nc / 2..].to_vec();
    let d_in = quantile(&mut inner, 0.75);
    let d_out = d_out2.sqrt();
    let n_bands = b.count() as f64;
    let sigma_p = (d_out2 / n_bands.max(1.0)).sqrt();

    if d_in >= o.min_disp.max(4.0 * d_out) {
        let thr = 0.5 * d_in;
        let mut cross: Option<f64> = None;
        for k in 1..nc {
            if dc[k] >= thr && dc[k - 1] < thr {
                // 바로 뒤에서도 높게 이어져야 한다(잡음으로 한 번 튄 것은 버린다).
                let k2 = (k + ((1.5 / dt) as usize).max(1)).min(nc - 1);
                if dc[k2] >= 0.8 * thr {
                    let f = (thr - dc[k - 1]) / (dc[k] - dc[k - 1]).max(1e-12);
                    cross = Some(k as f64 - 1.0 + f);
                    break;
                }
            }
        }
        if let Some(kc) = cross {
            let t = t_of(kc);
            let barrier_px = barrier_from_mean(&st.p, st.t0, dt, t, sigma_p, o.barrier_max);
            return Some(EdgeFit {
                t,
                shear: best_shear,
                method: EdgeMethod::Dispersion,
                contrast: d_in,
                barrier_px,
            });
        }
    }

    // 3) 대안 하나: 띠별 경계 위치의 맞춤(Cu 안의 밝기가 고를 때도 띠마다 계단은 뚜렷하다).
    if let Some((alpha, _, amp)) = band_fit {
        let barrier_px = barrier_from_mean(&st.p, st.t0, dt, alpha, sigma_p, o.barrier_max);
        return Some(EdgeFit {
            t: alpha,
            shear: best_shear,
            method: EdgeMethod::MeanStep,
            contrast: amp,
            barrier_px,
        });
    }

    // 4) 대안 둘: 평균 윤곽의 계단.
    let n = ((1.5 / dt).round() as usize).max(1);
    if nc < 2 * n + 3 {
        return None;
    }
    let grad: Vec<f64> = (0..nc)
        .map(|k| {
            if k < n || k + n >= nc {
                0.0
            } else {
                st.p[k + n] - st.p[k - n]
            }
        })
        .collect();
    let gmax = grad.iter().fold(0.0f64, |m, &g| m.max(g.abs()));
    if gmax < o.min_disp.max(8.0 * sigma_p) {
        return None;
    }
    let mut peaks: Vec<usize> = Vec::new();
    for k in n..nc - n {
        let a = grad[k].abs();
        if a >= 0.35 * gmax && a >= grad[k - 1].abs() && a > grad[k + 1].abs() {
            peaks.push(k);
        }
    }
    let &ko = peaks.first()?;
    // 가장 바깥의 뚜렷한 계단에서 barrier 최대 두께 안에 있는 가장 안쪽 계단을 본다.
    let ki = peaks
        .iter()
        .copied()
        .rfind(|&k| (k - ko) as f64 * dt <= o.barrier_max + 1.0)
        .unwrap_or(ko);
    let (chosen, barrier_px) = if ki != ko && grad[ki] * grad[ko] < 0.0 {
        // 올라갔다 내려오는(또는 반대) 가는 선: barrier. Cu 쪽 면은 안쪽 계단이다.
        (ki, Some((ki - ko) as f64 * dt))
    } else if grad[ki].abs() > grad[ko].abs() {
        (ki, None)
    } else {
        (ko, None)
    };
    // 고른 계단 둘레에서 기울기가 절반 이상인 구간의 무게중심(대칭으로 흐려진 계단의 가운데).
    let peak = grad[chosen].abs();
    let sgn = grad[chosen].signum();
    let (mut ka, mut kb) = (chosen, chosen);
    while ka > 0 && grad[ka - 1] * sgn >= 0.5 * peak {
        ka -= 1;
    }
    while kb + 1 < nc && grad[kb + 1] * sgn >= 0.5 * peak {
        kb += 1;
    }
    let (mut sw, mut swk) = (0.0, 0.0);
    for (k, &gv) in grad.iter().enumerate().take(kb + 1).skip(ka) {
        sw += gv.abs();
        swk += gv.abs() * k as f64;
    }
    let off = if sw > 0.0 {
        swk / sw - chosen as f64
    } else {
        0.0
    };
    Some(EdgeFit {
        t: t_of(chosen as f64 + off),
        shear: best_shear,
        method: EdgeMethod::MeanStep,
        contrast: gmax,
        barrier_px,
    })
}

/// 평균 윤곽에서 Cu 면 바로 바깥의 가는 극값(barrier)을 찾아 두께를 잰다.
fn barrier_from_mean(
    p: &[f64],
    t0: f64,
    dt: f64,
    t_edge: f64,
    sigma_p: f64,
    bmax: f64,
) -> Option<f64> {
    let nc = p.len();
    let k_of = |t: f64| ((t - t0) / dt).round();
    let ka = k_of(t_edge - bmax - 1.0).max(0.0) as usize;
    let kb = (k_of(t_edge + 0.5).max(0.0) as usize).min(nc.saturating_sub(1));
    if ka >= kb {
        return None;
    }
    // 안쪽(Cu) 평균 높이.
    let ki0 = (k_of(t_edge + 2.0).max(0.0) as usize).min(nc - 1);
    let ki1 = (k_of(t_edge + 6.0).max(0.0) as usize).min(nc - 1);
    if ki1 <= ki0 {
        return None;
    }
    let mut inside: Vec<f64> = p[ki0..=ki1].to_vec();
    let c = median(&mut inside);
    let (mut ke, mut e) = (ka, p[ka]);
    for (k, &v) in p.iter().enumerate().take(kb + 1).skip(ka) {
        if v.abs() > e.abs() {
            e = v;
            ke = k;
        }
    }
    let margin = (5.0 * sigma_p).max(4.0);
    let distinct = e > c.max(0.0) + margin || e < c.min(0.0) - margin;
    if !distinct {
        return None;
    }
    // 바깥쪽 절반 높이 자리.
    let half = 0.5 * e;
    let mut k_out = None;
    for k in (1..=ke).rev() {
        let (v0, v1) = (p[k - 1], p[k]);
        if (v1 - half) * e.signum() >= 0.0 && (v0 - half) * e.signum() < 0.0 {
            let f = (half - v0) / (v1 - v0);
            k_out = Some(k as f64 - 1.0 + f);
            break;
        }
    }
    let t_out = t0 + k_out? * dt;
    let th = t_edge - t_out;
    if (0.5..=bmax + 1.0).contains(&th) {
        Some(th)
    } else {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use pg_img::Gray8;

    /// 세로 벽이 x = `edge`에 있고 그 오른쪽이 띠마다 밝기가 다른 Cu인 영상. `barrier` 화소만큼 밝은 선을 둔다.
    fn wall_image(edge: usize, barrier: usize, tones: &[u8]) -> Gray8 {
        let (w, h) = (120usize, 160usize);
        let mut img = Gray8::filled(w, h, 60);
        for y in 0..h {
            let tone = tones[(y / 20) % tones.len()];
            for x in 0..w {
                if x >= edge {
                    img.set(x, y, tone);
                } else if x + barrier >= edge {
                    img.set(x, y, 230);
                }
            }
        }
        img
    }

    fn opts() -> LocateOpts {
        LocateOpts {
            wc: 14.0,
            shear_max: 0.02,
            shear_step: 0.005,
            min_disp: 3.0,
            barrier_max: 8.0,
            per_band: false,
        }
    }

    #[test]
    fn dispersion_edge_is_at_copper_face_with_or_without_barrier() {
        for barrier in [0usize, 3, 5] {
            let img = wall_image(60, barrier, &[100, 180, 60, 140, 210, 90]);
            let ctx = Ctx::new(&img).unwrap();
            let g = EdgeGeom {
                wall: true,
                p0: 58.0,
                p1: 0.0,
                u0: 0.0,
                u1: 160.0,
                dir: 1.0,
            };
            let b = build_bands(&ctx, &g, 8, 20.0, 0.5).unwrap();
            let fit = locate(&b, &opts()).unwrap();
            assert_eq!(fit.method, EdgeMethod::Dispersion);
            let x = 58.0 + fit.t;
            assert!((x - 60.0).abs() < 0.3, "barrier {barrier}: x = {x}");
            if barrier >= 3 {
                let th = fit.barrier_px.unwrap();
                assert!((th - barrier as f64).abs() <= 1.0, "두께 {th}");
            } else {
                assert!(fit.barrier_px.is_none());
            }
        }
    }

    #[test]
    fn uniform_copper_falls_back_to_mean_step() {
        let img = wall_image(60, 0, &[170]);
        let ctx = Ctx::new(&img).unwrap();
        let g = EdgeGeom {
            wall: true,
            p0: 61.0,
            p1: 0.0,
            u0: 0.0,
            u1: 160.0,
            dir: 1.0,
        };
        let b = build_bands(&ctx, &g, 8, 20.0, 0.5).unwrap();
        let fit = locate(&b, &opts()).unwrap();
        assert_eq!(fit.method, EdgeMethod::MeanStep);
        assert!((61.0 + fit.t - 60.0).abs() < 0.6, "{fit:?}");
    }

    #[test]
    fn flat_profile_gives_none() {
        let img = Gray8::filled(100, 100, 80);
        let ctx = Ctx::new(&img).unwrap();
        let g = EdgeGeom {
            wall: false,
            p0: 50.0,
            p1: 0.0,
            u0: 10.0,
            u1: 90.0,
            dir: -1.0,
        };
        let b = build_bands(&ctx, &g, 8, 20.0, 0.5).unwrap();
        assert!(locate(&b, &opts()).is_none());
    }
}
