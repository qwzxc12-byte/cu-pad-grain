//! 경계 모형 맞춤: 띠별 수직 윤곽 전체에 "바깥 → (barrier 띠) → Cu" 모형을 한꺼번에 맞춰 Cu 면을 찾는다.
//!
//! 모형(띠 `j`, 수직 거리 `t`, 안쪽이 +):
//!
//! ```text
//! p_j(t) = d_j + b * [Phi((t - x0_j) / s) - Phi((t - x1_j) / s)] + g_j * Phi((t - x1_j) / s)
//! x1_j = alpha + beta * (u_j - umid),   x0_j = x1_j - T
//! ```
//!
//! - `d_j`: 그 띠의 바깥(절연막·보호층) 밝기, `g_j`: 그 띠의 Cu grain과 바깥의 밝기 차(띠마다 다르다).
//! - `b`: 경계를 따라 놓인 고른 띠(barrier, 면 바깥의 가는 선)와 바깥의 밝기 차, `T`: 그 두께. 벽 전체에 하나.
//! - `s`: 흐림(가우스 시그마, 화소), `alpha`·`beta`: Cu 면의 자리와 기울기(기준선에 대해).
//!
//! `d_j`, `g_j`, `b`는 최소제곱으로 바로 풀리고, `(alpha, beta, T, s)`만 훑어서 찾는다. grain마다 밝기가
//! 다르면 `g_j`가 띠마다 달라 Cu 면(`x1`)이 barrier의 밝기·두께·흐림과 상관없이 정해진다. 벽을 따라
//! grain이 하나뿐이고 barrier가 흐림에 묻히면 `x1`이 정해지지 않으므로([`EdgeModel::pinned`]가 거짓),
//! 같은 pad의 다른 벽에서 잰 `T`와 `s`를 받아 다시 맞춘다([`Fixed`]).
//!
//! barrier가 없는 모형(`T = 0`)은 이 모형의 특수한 경우다. 띠를 넣어도 남은 차이가 뚜렷이 줄지 않으면
//! `T = 0`을 고른다(없는 barrier를 만들어 내지 않는다).

use crate::ctx::median;
use crate::profile::Bands;

/// 표준정규 누적분포 `Phi(x)`의 직접 계산. 오차 1e-7 이하(Abramowitz·Stegun 7.1.26).
fn phi_exact(x: f64) -> f64 {
    let z = x.abs() / std::f64::consts::SQRT_2;
    let t = 1.0 / (1.0 + 0.327_591_1 * z);
    let poly = t
        * (0.254_829_592
            + t * (-0.284_496_736
                + t * (1.421_413_741 + t * (-1.453_152_027 + t * 1.061_405_429))));
    let erf = 1.0 - poly * (-z * z).exp();
    if x >= 0.0 {
        0.5 * (1.0 + erf)
    } else {
        0.5 * (1.0 - erf)
    }
}

/// 표의 범위(±`PHI_SPAN`)와 1당 칸 수.
const PHI_SPAN: f64 = 8.0;
const PHI_PER_UNIT: f64 = 256.0;

/// 표준정규 누적분포 `Phi(x)`. 맞춤에서 수백만 번 부르므로 표에서 선형 보간한다(오차 1e-6 이하).
/// 표는 처음 부를 때 한 번 만들며 내용은 언제나 같다.
fn phi(x: f64) -> f64 {
    static TABLE: std::sync::OnceLock<Vec<f64>> = std::sync::OnceLock::new();
    let table = TABLE.get_or_init(|| {
        let n = (2.0 * PHI_SPAN * PHI_PER_UNIT) as usize;
        (0..=n)
            .map(|i| phi_exact(i as f64 / PHI_PER_UNIT - PHI_SPAN))
            .collect()
    });
    if x.is_nan() {
        return 0.5;
    }
    if x <= -PHI_SPAN {
        return 0.0;
    }
    if x >= PHI_SPAN {
        return 1.0;
    }
    let f = (x + PHI_SPAN) * PHI_PER_UNIT;
    let i = (f as usize).min(table.len() - 2);
    let r = f - i as f64;
    table[i] + r * (table[i + 1] - table[i])
}

/// 맞춘 모형.
#[derive(Debug, Clone, Copy)]
pub(crate) struct EdgeModel {
    /// Cu 면의 수직 거리(기준선에서, 범위 가운데 `umid`에서, 안쪽이 +).
    pub alpha: f64,
    /// Cu 면의 기울기 변화량: 수직 거리가 직선 방향 좌표 1마다 느는 양.
    pub beta: f64,
    /// 고른 띠(barrier)의 두께(화소). 0이면 띠가 없다.
    pub thick: f64,
    /// 흐림 시그마(화소).
    pub sigma: f64,
    /// 고른 띠와 바깥의 밝기 차(DN). `thick`이 0이면 0.
    pub band_dn: f64,
    /// 쓴 띠의 수.
    pub n_used: usize,
    /// 전체 띠의 수.
    pub n_bands: usize,
    /// 쓴 띠의 `g_j`(Cu와 바깥의 밝기 차)의 크기 중앙값(DN).
    pub step_dn: f64,
    /// Cu 면이 grain 밝기 차로 정해졌는지: Cu 면을 1화소 옮기고(바깥 면은 그대로) 나머지를 다시 맞췄을 때
    /// 남은 차이가 뚜렷이 느는지. 거짓이면 Cu 면의 자리는 띠의 두께와 맞바꿀 수 있어 믿기 어렵다.
    pub pinned: bool,
    /// 다른 벽에서 받은 두께·흐림으로 맞췄는지.
    pub borrowed: bool,
}

/// 띠(barrier)를 둔 모형을 받아들이는 한도: 남은 제곱합이 띠 없는 모형의 이 비율 아래여야 한다.
const BAND_COST_RATIO: f64 = 0.85;

/// Cu 면이 정해졌다고 보는 값([`EdgeModel::pinned`]): Cu 면을 1화소 옮겼을 때 늘어난 제곱합을 표본 하나의
/// 잡음 분산으로 나눈 값의 최솟값.
const PIN_GAIN_MIN: f64 = 60.0;

/// 다른 벽에서 받아 고정할 값.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Fixed {
    /// 띠의 두께(화소).
    pub thick: f64,
    /// 흐림 시그마(화소).
    pub sigma: f64,
    /// 띠의 밝기 차(바깥 밝기 기준, DN). `Some`이면 이 값으로 고정한다. 띠의 밝기를 풀어 두면 grain이
    /// 하나뿐인 벽에서 Cu의 바깥쪽 몇 화소를 띠로 보는 해가 똑같이 잘 맞기 때문이다.
    pub band: Option<f64>,
}

/// 맞춤 설정.
#[derive(Debug, Clone, Copy)]
pub(crate) struct FitOpts {
    /// 윤곽에서 쓸 바깥쪽 범위(기준선에서 바깥으로, 화소).
    pub out_px: f64,
    /// Cu 면에서 안쪽으로 쓸 범위(화소). 더 안쪽은 grain 경계가 섞이므로 쓰지 않는다.
    pub in_px: f64,
    /// Cu 면을 찾을 범위(기준선에서의 수직 거리).
    pub alpha_lo: f64,
    /// Cu 면을 찾을 범위의 끝.
    pub alpha_hi: f64,
    /// 띠의 최대 두께(화소).
    pub thick_max: f64,
    /// 띠로 인정하는 최소 밝기 차(DN).
    pub min_band_dn: f64,
    /// 범위의 양 끝에서 Cu 면이 기준선과 벌어질 수 있는 한도(화소).
    pub tilt_max_px: f64,
}

/// 띠 하나의 표본(창 안의 것만).
struct Samples {
    /// 수직 거리.
    t: Vec<f64>,
    /// 밝기.
    p: Vec<f64>,
    /// 직선 방향 좌표 - 가운데.
    du: f64,
}

/// 맞춤 하나의 합계.
#[derive(Debug, Clone, Copy, Default)]
struct Acc {
    /// 띠의 밝기 차 `b`를 풀기 전의 남은 제곱합.
    a: f64,
    /// `b`의 분자.
    bc: f64,
    /// `b`의 분모.
    c: f64,
}

/// 띠 하나를 `(alpha, beta, T, s)`에서 평가한다. 돌려주는 것은 `(|P p|^2, <P p, P f>, |P f|^2, g의 분자 재료)`.
/// 여기서 `P`는 `{1, Phi1}`이 만드는 공간을 뺀 나머지로의 사영이다.
fn band_terms(sm: &Samples, x1: f64, thick: f64, sigma: f64) -> (f64, f64, f64, [f64; 6]) {
    let n = sm.t.len() as f64;
    let inv = 1.0 / sigma;
    let (mut ss, mut sss, mut sp, mut sps, mut spp) = (0.0, 0.0, 0.0, 0.0, 0.0);
    let (mut sf, mut sfs, mut sff, mut spf) = (0.0, 0.0, 0.0, 0.0);
    let has_band = thick > 1e-9;
    for (&t, &p) in sm.t.iter().zip(&sm.p) {
        let s = phi((t - x1) * inv);
        ss += s;
        sss += s * s;
        sp += p;
        sps += p * s;
        spp += p * p;
        if has_band {
            let f = phi((t - x1 + thick) * inv) - s;
            sf += f;
            sfs += f * s;
            sff += f * f;
            spf += p * f;
        }
    }
    let det = n * sss - ss * ss;
    // 창 안에서 Phi1이 거의 일정하면(면이 창 밖) 상수만 뺀다.
    let (pp, pf, ff) = if det > 1e-9 * n * n.max(1.0) {
        let qp0 = (sss * sp - ss * sps) / det;
        let qp1 = (n * sps - ss * sp) / det;
        let qf0 = (sss * sf - ss * sfs) / det;
        let qf1 = (n * sfs - ss * sf) / det;
        (
            spp - (qp0 * sp + qp1 * sps),
            spf - (qp0 * sf + qp1 * sfs),
            sff - (qf0 * sf + qf1 * sfs),
        )
    } else {
        (spp - sp * sp / n, spf - sp * sf / n, sff - sf * sf / n)
    };
    (pp.max(0.0), pf, ff.max(0.0), [n, ss, sss, sp, sps, det])
}

/// 모든 띠를 평가해 남은 제곱합(띠의 밝기 차를 푼 뒤)과 그 밝기 차를 낸다.
fn evaluate(
    bands: &[Samples],
    used: &[bool],
    alpha: f64,
    beta: f64,
    thick: f64,
    sigma: f64,
    fb: Option<f64>,
) -> (f64, f64) {
    let mut acc = Acc::default();
    for (sm, &ok) in bands.iter().zip(used) {
        if !ok {
            continue;
        }
        let (pp, pf, ff, _) = band_terms(sm, alpha + beta * sm.du, thick, sigma);
        acc.a += pp;
        acc.bc += pf;
        acc.c += ff;
    }
    if let Some(b) = fb.filter(|_| thick > 1e-9) {
        // 띠의 밝기 차가 주어졌다.
        ((acc.a - 2.0 * b * acc.bc + b * b * acc.c).max(0.0), b)
    } else if acc.c > 1e-9 {
        let b = acc.bc / acc.c;
        ((acc.a - b * acc.bc).max(0.0), b)
    } else {
        (acc.a, 0.0)
    }
}

/// 띠별 남은 제곱합과 `g_j`.
fn per_band(
    bands: &[Samples],
    alpha: f64,
    beta: f64,
    thick: f64,
    sigma: f64,
    b: f64,
) -> Vec<(f64, f64)> {
    bands
        .iter()
        .map(|sm| {
            let x1 = alpha + beta * sm.du;
            let (pp, pf, ff, m) = band_terms(sm, x1, thick, sigma);
            let res = (pp - 2.0 * b * pf + b * b * ff).max(0.0);
            // g_j: (p - b f)를 {1, Phi1}로 맞춘 Phi1의 계수. f의 몫은 작으므로 p만으로 어림한다.
            let [n, ss, _sss, sp, sps, det] = m;
            let g = if det > 1e-9 * n * n.max(1.0) {
                (n * sps - ss * sp) / det
            } else {
                0.0
            };
            (res, g)
        })
        .collect()
}

/// `(alpha, beta, T, s)`를 좌표별로 조금씩 움직여 남은 제곱합을 줄인다.
#[allow(clippy::too_many_arguments)]
fn descend(
    bands: &[Samples],
    used: &[bool],
    start: (f64, f64, f64, f64),
    o: &FitOpts,
    half_span: f64,
    free_thick: bool,
    free_sigma: bool,
    fb: Option<f64>,
) -> ((f64, f64, f64, f64), f64, f64) {
    let (mut a, mut be, mut th, mut sg) = start;
    let (mut cost, mut b) = evaluate(bands, used, a, be, th, sg, fb);
    let beta_max = if half_span > 1.0 {
        o.tilt_max_px / half_span
    } else {
        0.0
    };
    let mut steps = [
        0.5,
        if half_span > 1.0 {
            0.5 / half_span
        } else {
            0.0
        },
        0.5,
        0.25,
    ];
    for _ in 0..6 {
        for _ in 0..8 {
            let mut moved = false;
            for which in 0..4 {
                if steps[which] <= 0.0 || (which == 2 && !free_thick) || (which == 3 && !free_sigma)
                {
                    continue;
                }
                for sign in [-1.0, 1.0] {
                    let (mut a2, mut be2, mut th2, mut sg2) = (a, be, th, sg);
                    match which {
                        0 => a2 += sign * steps[0],
                        1 => be2 += sign * steps[1],
                        2 => {
                            // 두께를 바꿀 때는 바깥 면을 그대로 두고 Cu 면을 옮기는 쪽도 본다.
                            th2 += sign * steps[2];
                        }
                        _ => sg2 *= 1.0 + sign * steps[3],
                    }
                    if a2 < o.alpha_lo
                        || a2 > o.alpha_hi
                        || be2.abs() > beta_max
                        || th2 < 0.0
                        || th2 > o.thick_max
                        || !(0.35..=6.0).contains(&sg2)
                    {
                        continue;
                    }
                    let (c2, b2) = evaluate(bands, used, a2, be2, th2, sg2, fb);
                    if c2 < cost * (1.0 - 1e-9) {
                        (a, be, th, sg, cost, b) = (a2, be2, th2, sg2, c2, b2);
                        moved = true;
                    }
                    if which == 2 {
                        // 바깥 면 고정: Cu 면도 같은 만큼 옮긴다.
                        let a3 = a + sign * steps[2];
                        let th3 = th + sign * steps[2];
                        if a3 >= o.alpha_lo && a3 <= o.alpha_hi && th3 >= 0.0 && th3 <= o.thick_max
                        {
                            let (c3, b3) = evaluate(bands, used, a3, be, th3, sg, fb);
                            if c3 < cost * (1.0 - 1e-9) {
                                (a, th, cost, b) = (a3, th3, c3, b3);
                                moved = true;
                            }
                        }
                    }
                }
            }
            if !moved {
                break;
            }
        }
        for s in steps.iter_mut() {
            *s *= 0.5;
        }
    }
    ((a, be, th, sg), cost, b)
}

/// 띠별 윤곽에 경계 모형을 맞춘다. 띠가 4개 미만이거나 표본이 모자라면 `None`.
///
/// `fixed`가 있으면 띠의 두께와 흐림을 그 값으로 고정한다(다른 벽에서 받은 값).
pub(crate) fn fit_edge_model(
    bands: &Bands,
    o: &FitOpts,
    fixed: Option<Fixed>,
) -> Option<EdgeModel> {
    let n_bands = bands.count();
    if n_bands < 4 || o.alpha_hi.partial_cmp(&o.alpha_lo) != Some(std::cmp::Ordering::Greater) {
        return None;
    }
    let fb = fixed.and_then(|f| f.band);
    let dt = bands.dt;
    let nt = bands.prof.first().map_or(0, Vec::len);
    // 1단계 창: 기준선에서 바깥으로 out_px, 안으로는 찾는 범위의 끝 + in_px.
    let window = |t_hi: f64| -> Vec<Samples> {
        bands
            .prof
            .iter()
            .zip(&bands.u)
            .map(|(pr, &u)| {
                let mut t = Vec::new();
                let mut p = Vec::new();
                for (k, &v) in pr.iter().enumerate().take(nt) {
                    let tk = bands.tmin + k as f64 * dt;
                    if tk >= -o.out_px && tk <= t_hi {
                        t.push(tk);
                        p.push(f64::from(v));
                    }
                }
                Samples {
                    t,
                    p,
                    du: u - bands.umid,
                }
            })
            .collect()
    };
    let half_span = 0.5
        * (bands.u.last().copied().unwrap_or(0.0) - bands.u.first().copied().unwrap_or(0.0)).abs();
    let wide = window(o.alpha_hi.min(o.thick_max + 2.0) + o.in_px);
    if wide.iter().any(|s| s.t.len() < 12) {
        return None;
    }
    let all = vec![true; n_bands];
    // 1) 거친 훑기(기울기 0). 자리만 어림하면 되므로 띠를 12개쯤으로 고르게 솎아 쓴다.
    let stride = n_bands.div_ceil(12).max(1);
    let sparse: Vec<bool> = (0..n_bands).map(|j| j % stride == stride / 2).collect();
    let sigmas: Vec<f64> = match fixed {
        Some(f) => vec![f.sigma],
        None => vec![0.7, 1.2, 2.0, 3.2],
    };
    let thicks: Vec<f64> = match fixed {
        Some(f) => vec![f.thick],
        None => (0..=(o.thick_max.floor() as usize))
            .map(|k| k as f64)
            .collect(),
    };
    let n_alpha = ((o.alpha_hi - o.alpha_lo) / 0.5).floor() as usize;
    let mut best: Option<((f64, f64, f64, f64), f64)> = None;
    let mut best0: Option<((f64, f64, f64, f64), f64)> = None;
    for &sg in &sigmas {
        for &th in &thicks {
            for ia in 0..=n_alpha {
                let a = o.alpha_lo + 0.5 * ia as f64;
                let (c, _) = evaluate(&wide, &sparse, a, 0.0, th, sg, fb);
                if best.is_none_or(|(_, bc)| c < bc) {
                    best = Some(((a, 0.0, th, sg), c));
                }
                if th == 0.0 && best0.is_none_or(|(_, bc)| c < bc) {
                    best0 = Some(((a, 0.0, th, sg), c));
                }
            }
        }
    }
    let (start, _) = best?;
    // 2) 다듬기: 창을 거친 Cu 면 둘레로 좁히고 좌표별로 내려간다. 남은 차이가 큰 띠를 빼고 한 번 더.
    let narrow = window(start.0 + o.in_px);
    if narrow.iter().any(|s| s.t.len() < 12) {
        return None;
    }
    let (free_t, free_s) = (fixed.is_none(), fixed.is_none());
    let (mut par, _, mut b) = descend(&narrow, &all, start, o, half_span, free_t, free_s, fb);
    let mut used = all.clone();
    for _ in 0..2 {
        let pb = per_band(&narrow, par.0, par.1, par.2, par.3, b);
        let mut res: Vec<f64> = pb
            .iter()
            .zip(&narrow)
            .map(|((r, _), s)| r / s.t.len() as f64)
            .collect();
        let med = median(&mut res.clone());
        let limit = (9.0 * med).max(1.0);
        let mut next: Vec<bool> = res.iter().map(|&r| r <= limit).collect();
        // 너무 많이 빼지 않는다(띠의 60%는 남긴다).
        let kept = next.iter().filter(|&&v| v).count();
        if 10 * kept < 6 * n_bands {
            res.sort_by(|x, y| x.total_cmp(y));
            let cut = res[(6 * n_bands).div_ceil(10).min(n_bands) - 1];
            let pb2: Vec<f64> = pb
                .iter()
                .zip(&narrow)
                .map(|((r, _), s)| r / s.t.len() as f64)
                .collect();
            next = pb2.iter().map(|&r| r <= cut).collect();
        }
        if next == used {
            break;
        }
        used = next;
        let (p2, _, b2) = descend(&narrow, &used, par, o, half_span, free_t, free_s, fb);
        par = p2;
        b = b2;
    }
    let (mut cost, _) = evaluate(&narrow, &used, par.0, par.1, par.2, par.3, fb);
    // 3) 띠가 없는 모형과 견준다: 띠를 넣어 남은 제곱합이 15% 넘게 줄고 띠의 밝기 차가 뚜렷해야 띠를 둔다.
    if fixed.is_none() && par.2 > 0.0 {
        let start0 = best0.map_or((par.0, 0.0, 0.0, par.3), |(s, _)| s);
        let (p0, c0, _) = descend(&narrow, &used, start0, o, half_span, false, true, fb);
        let band_ok = b.abs() >= o.min_band_dn && par.2 >= 0.5;
        // 띠는 Cu와 밝기가 달라야 띠다. 띠의 밝기가 그 안쪽 Cu와 같은 구간이 절반을 넘으면(벽을 따라 grain이
        // 하나뿐이라 그 grain의 바깥쪽 몇 화소를 띠로 본 경우) 띠가 아니다. 두께가 찾는 한계에 붙은 해도
        // 띠의 안쪽 끝을 보지 못한 것이므로 믿지 않는다.
        let band_ok = band_ok && par.2 <= o.thick_max - 0.5 && {
            let n = used.iter().filter(|&&v| v).count().max(1);
            let nt: usize = narrow
                .iter()
                .zip(&used)
                .filter(|(_, ok)| **ok)
                .map(|(s, _)| s.t.len())
                .sum();
            let rms_t = (cost / nt.max(1) as f64).sqrt();
            let need = o.min_band_dn.max(3.0 * rms_t);
            let distinct = per_band(&narrow, par.0, par.1, par.2, par.3, b)
                .iter()
                .zip(&used)
                .filter(|((_, g), ok)| **ok && (g - b).abs() >= need)
                .count();
            2 * distinct >= n
        };
        if !band_ok || cost > BAND_COST_RATIO * c0 {
            par = p0;
            cost = c0;
            b = 0.0;
        }
    }
    let n_used = used.iter().filter(|&&v| v).count();
    let n_samples: usize = narrow
        .iter()
        .zip(&used)
        .filter(|(_, ok)| **ok)
        .map(|(s, _)| s.t.len())
        .sum();
    if n_used < 3 || n_samples == 0 {
        return None;
    }
    let pb = per_band(&narrow, par.0, par.1, par.2, par.3, b);
    let mut gs: Vec<f64> = pb
        .iter()
        .zip(&used)
        .filter(|(_, ok)| **ok)
        .map(|((_, g), _)| g.abs())
        .collect();
    let step_dn = median(&mut gs);
    // 4) Cu 면이 정해졌는지: Cu 면을 1화소 안팎으로 옮겨 놓고 띠의 두께·흐림·밝기를 모두 다시 맞췄을 때
    //    남은 제곱합이 얼마나 느는지 본다(띠의 두께·밝기·흐림은 서로 맞바꿀 수 있으므로 다 풀어 준다).
    let pin_gain = {
        // 주어진 Cu 면과 두께에서 흐림만 맞춘 남은 제곱합.
        let best_sigma = |a2: f64, th2: f64| -> f64 {
            let mut c_best = f64::INFINITY;
            let mut sg_best = par.3;
            for sg in [0.7 * par.3, par.3, 1.4 * par.3] {
                if !(0.35..=6.0).contains(&sg) {
                    continue;
                }
                let (c, _) = evaluate(&narrow, &used, a2, par.1, th2, sg, fb);
                if c < c_best {
                    c_best = c;
                    sg_best = sg;
                }
            }
            let mut step = 0.15;
            for _ in 0..3 {
                for cand in [sg_best * (1.0 - step), sg_best * (1.0 + step)] {
                    if (0.35..=6.0).contains(&cand) {
                        let (c, _) = evaluate(&narrow, &used, a2, par.1, th2, cand, fb);
                        if c < c_best {
                            c_best = c;
                            sg_best = cand;
                        }
                    }
                }
                step *= 0.5;
            }
            c_best
        };
        let mut worst = f64::INFINITY;
        for sign in [-1.0, 1.0] {
            let a2 = par.0 + sign;
            let mut c_best = f64::INFINITY;
            match fixed {
                Some(f) => c_best = best_sigma(a2, f.thick),
                None => {
                    // 두께 후보: 띠 없음, 그리고 맞춘 두께 둘레 ±2화소(Cu 면을 1화소 옮겼을 때 두께가
                    // 그보다 많이 바뀌어야 맞는 일은 없다).
                    let mut th_best = 0.0;
                    let mut cands = vec![0.0];
                    for d in [-2.0, -1.0, 0.0, 1.0, 2.0] {
                        let th = par.2 + d;
                        if th > 0.0 && th <= o.thick_max {
                            cands.push(th);
                        }
                    }
                    for th in cands {
                        let c = best_sigma(a2, th);
                        if c < c_best {
                            c_best = c;
                            th_best = th;
                        }
                    }
                    for d in [-0.5, 0.5, -0.25, 0.25] {
                        let th = th_best + d;
                        if th >= 0.0 && th <= o.thick_max {
                            let c = best_sigma(a2, th);
                            if c < c_best {
                                c_best = c;
                                th_best = th;
                            }
                        }
                    }
                }
            }
            worst = worst.min(c_best);
        }
        // 늘어난 제곱합을 표본 하나의 잡음 분산(남은 차이)으로 나눈 값. 벽을 따라 grain 밝기가 여럿이면
        // 수백 이상이고, grain이 하나뿐이면 0에 가깝다.
        let var = (cost / n_samples as f64).max(0.25);
        (worst - cost) / var
    };
    Some(EdgeModel {
        alpha: par.0,
        beta: par.1,
        thick: par.2,
        sigma: par.3,
        band_dn: if par.2 > 0.0 { b } else { 0.0 },
        n_used,
        n_bands,
        step_dn,
        pinned: pin_gain >= PIN_GAIN_MIN,
        borrowed: fixed.is_some(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ctx::Ctx;
    use crate::profile::{EdgeGeom, build_bands};
    use pg_img::Gray8;

    /// 세로 벽(Cu 면이 x = `edge`), 그 오른쪽은 띠마다 밝기가 다른 Cu. 바깥에 `barrier`화소 두께,
    /// 밝기 `b_dn`의 띠를 두고 가로로 시그마 `blur`의 가우스 흐림을 건다.
    fn wall_image(edge: f64, barrier: f64, b_dn: f64, tones: &[f64], blur: f64) -> Gray8 {
        let (w, h) = (120usize, 200usize);
        let mut img = Gray8::filled(w, h, 0);
        let mut state = 0x9E37_79B9_7F4A_7C15u64;
        for y in 0..h {
            let tone = tones[(y / 20) % tones.len()];
            for x in 0..w {
                let xc = x as f64 + 0.5;
                // 정해진 순서의 유사 잡음(+-5 DN 고른 분포).
                state = state
                    .wrapping_mul(6_364_136_223_846_793_005)
                    .wrapping_add(1_442_695_040_888_963_407);
                let noise = ((state >> 40) as f64 / (1u64 << 24) as f64 - 0.5) * 10.0;
                let v = 25.0
                    + noise
                    + (b_dn - 25.0) * (phi((xc - edge + barrier) / blur) - phi((xc - edge) / blur))
                    + (tone - 25.0) * phi((xc - edge) / blur);
                img.set(x, y, v.round().clamp(0.0, 255.0) as u8);
            }
        }
        img
    }

    fn opts() -> FitOpts {
        FitOpts {
            out_px: 20.0,
            in_px: 6.0,
            alpha_lo: -4.0,
            alpha_hi: 14.0,
            thick_max: 10.0,
            min_band_dn: 3.0,
            tilt_max_px: 2.0,
        }
    }

    fn fit(img: &Gray8, base: f64, fixed: Option<Fixed>) -> EdgeModel {
        let ctx = Ctx::new(img).unwrap();
        let g = EdgeGeom {
            wall: true,
            p0: base,
            p1: 0.0,
            u0: 0.0,
            u1: 200.0,
            dir: 1.0,
        };
        let b = build_bands(&ctx, &g, 8, 21.0, 0.5).unwrap();
        fit_edge_model(&b, &opts(), fixed).unwrap()
    }

    #[test]
    fn copper_face_is_found_behind_a_blurred_bright_or_dark_band() {
        let tones = [100.0, 180.0, 60.0, 140.0, 210.0, 90.0];
        for (barrier, b_dn, blur) in [
            (0.0, 25.0, 1.0),
            (0.0, 25.0, 2.5),
            (3.0, 150.0, 2.5),
            (3.0, 225.0, 1.0),
            (5.0, 225.0, 2.5),
            (3.0, 110.0, 2.5),
            (2.0, 4.0, 2.0),
        ] {
            let img = wall_image(60.3, barrier, b_dn, &tones, blur);
            let m = fit(&img, 57.0, None);
            let x = 57.0 + m.alpha;
            assert!(
                (x - 60.3).abs() < 0.3,
                "barrier {barrier} {b_dn} blur {blur}: x = {x}, {m:?}"
            );
            assert!(m.pinned, "{m:?}");
            if barrier >= 3.0 {
                assert!((m.thick - barrier).abs() <= 1.0, "{m:?}");
            }
        }
    }

    #[test]
    fn single_grain_with_blurred_band_is_not_pinned_and_can_borrow() {
        // 벽을 따라 grain이 하나뿐이고 3화소 띠가 흐림에 묻혔다: Cu 면의 자리는 정해지지 않는다.
        let img = wall_image(60.0, 3.0, 150.0, &[70.0], 2.5);
        let m = fit(&img, 57.0, None);
        assert!(!m.pinned, "{m:?}");
        // 다른 벽에서 잰 두께와 흐림을 받으면 맞는다.
        let m2 = fit(
            &img,
            57.0,
            Some(Fixed {
                thick: 3.0,
                sigma: 2.5,
                band: None,
            }),
        );
        assert!((57.0 + m2.alpha - 60.0).abs() < 0.3, "{m2:?}");
        assert!(m2.borrowed);
    }

    #[test]
    fn phi_matches_known_values() {
        assert!((phi(0.0) - 0.5).abs() < 1e-7);
        assert!((phi(1.0) - 0.841_344_746).abs() < 1e-6);
        assert!((phi(-1.96) - 0.024_997_895).abs() < 2e-6);
        assert!((phi_exact(-1.96) - 0.024_997_895).abs() < 1e-6);
        assert_eq!(phi(-9.0), 0.0);
        assert_eq!(phi(9.0), 1.0);
        // 표 보간이 직접 계산과 어긋나지 않는다.
        let mut x = -7.9;
        while x < 7.9 {
            assert!((phi(x) - phi_exact(x)).abs() < 1e-6, "{x}");
            x += 0.0137;
        }
    }
}
