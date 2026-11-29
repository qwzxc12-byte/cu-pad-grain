//! 옆벽 모형: 원본 해상도에서 띠마다 잰 경계 위치(점)로 벽이 직선 하나인지, 중간에서 꺾이거나
//! 어긋나는 두 직선인지 정하고, 주어진 세로 범위의 벽 직선을 맞춘다.

use crate::ctx::{Ctx, median};
use crate::profile::{EdgeGeom, build_bands};
use crate::robust::robust_fit;
use crate::types::PadParams;
use crate::walls::{CoarseWall, Scale};

/// 띠 하나에서 잰 벽 위치.
#[derive(Debug, Clone, Copy)]
pub(crate) struct WallPt {
    /// 띠 가운데의 y.
    pub y: f64,
    /// 벽(Cu가 시작되는 전이의 가운데)의 x.
    pub x: f64,
    /// 전이의 크기(DN). 맞춤의 무게로 쓴다.
    pub amp: f64,
    /// 계단의 치우침(화소). 크면 가는 세로 줄이 벽에 붙어 있어 위치가 밀렸을 수 있다.
    pub skew: f64,
}

/// 옆벽이 꺾이거나 어긋나는 곳(위 pad와 아래 pad가 만나는 높이의 단서).
#[derive(Debug, Clone, Copy)]
pub(crate) struct Kink {
    /// 높이(화소 y).
    pub y: f64,
    /// 그 높이에서의 벽 x.
    pub x: f64,
    /// 높이의 불확실성(화소).
    pub tol: f64,
    /// 위아래 pad의 턱(가로 Cu 면)을 직접 재서 정한 높이인지. 거짓이면 벽 직선의 꺾임에서 어림한 값이다.
    pub precise: bool,
}

/// 가는 세로 줄(커튼)을 지우는 이동 중앙값의 폭(화소). 격자가 커지면 함께 커진다.
fn stripe_median_px(sc: &Scale) -> f64 {
    ((3 * sc.s + 1) as f64).max(5.0)
}

/// 거친 벽 조각들을 기준선으로 삼아, `[ytop, ybot]` 범위에서 띠마다 벽 위치를 잰다(위에서 아래 순서).
///
/// 띠마다 바깥(절연막)에서 안으로 가면서 처음 만나는 계단의 가운데를 잰다([`Bands::step_edges`]).
/// 가는 세로 줄과 Cu 면 바깥의 가는 선은 중앙값으로 지운 뒤에 재므로, 잰 위치는 Cu가 시작되는 면이다.
pub(crate) fn wall_points(
    ctx: &Ctx,
    sc: &Scale,
    p: &PadParams,
    coarse: &[CoarseWall],
    ytop: f64,
    ybot: f64,
    left: bool,
) -> Vec<WallPt> {
    let mut out = Vec::new();
    let trim = (sc.barrier + 2 * sc.s + 2) as f64;
    let (lo_all, hi_all) = (ytop + trim, ybot - trim);
    let total = hi_all - lo_all;
    if !(total.is_finite() && total >= 12.0) {
        return out;
    }
    let band = ((total / 24.0) as usize).clamp(4, 8 * sc.s);
    let w = (sc.barrier + 4 * sc.s + 2) as f64;
    let dir = if left { 1.0 } else { -1.0 };
    // 조각 사이의 빈 구간은 양쪽 조각의 기준선으로 모두 잰다(벽이 어긋나는 높이를 점으로 가려내기 위해).
    for (i, seg) in coarse.iter().enumerate() {
        let lo = if i == 0 {
            lo_all
        } else {
            coarse[i - 1].y1.min(seg.y0).max(lo_all)
        };
        let hi = if i + 1 == coarse.len() {
            hi_all
        } else {
            seg.y1.max(coarse[i + 1].y0).min(hi_all)
        };
        let g = EdgeGeom {
            wall: true,
            p0: seg.a,
            p1: seg.b,
            u0: lo,
            u1: hi,
            dir,
        };
        let Some(b) = build_bands(ctx, &g, band, w + 1.0, 0.5) else {
            continue;
        };
        let edges = b.step_edges(
            w,
            p.min_dispersion_dn,
            sc.barrier as f64,
            stripe_median_px(sc),
        );
        for e in edges {
            out.push(WallPt {
                y: e.u,
                x: seg.x_at(e.u) + dir * e.t,
                amp: e.amp,
                skew: e.skew,
            });
        }
    }
    out.sort_by(|a, b| a.y.total_cmp(&b.y).then(a.x.total_cmp(&b.x)));
    out
}

/// 점들에 무게 있는 직선 `x = a + b * y`를 강건하게 맞춘다([`robust_fit`]).
/// 점이 3개 미만이거나 y가 퍼져 있지 않으면 `None`.
pub(crate) fn robust_line(pts: &[WallPt]) -> Option<(f64, f64)> {
    let list: Vec<(f64, f64, f64)> = pts.iter().map(|q| (q.y, q.x, q.amp)).collect();
    robust_fit(&list, 1.0).map(|f| (f.a, f.b))
}

/// 직선 `x = a + b * y`의 `(a, b)`.
type Line = (f64, f64);

/// 직선에 대한 점들의 비용: 잔차 제곱의 합(점마다 `tau^2`에서 자른다).
fn cost(pts: &[WallPt], line: (f64, f64), tau: f64) -> f64 {
    pts.iter()
        .map(|q| {
            let r = q.x - line.0 - line.1 * q.y;
            (r * r).min(tau * tau)
        })
        .sum()
}

/// 점들로 벽 모형을 정한다. 돌려주는 것은 `(직선 1~2개, 꺾이거나 어긋나는 곳)`.
///
/// 한 직선으로 맞춘 비용과, 한 곳에서 나눠 두 직선으로 맞춘 비용 가운데 가장 작은 것을 견줘
/// 두 직선이 점의 1/4 이상을 "직선에서 1픽셀 넘게 벗어남"에서 "직선 위"로 바꿀 만큼 나으면 두 직선으로 본다.
/// 점이 모자라면 `None`(호출자가 거친 조각을 그대로 쓴다).
pub(crate) fn model_wall(
    pts: &[WallPt],
    ytop: f64,
    ybot: f64,
    template: &CoarseWall,
) -> Option<(Vec<CoarseWall>, Option<Kink>)> {
    let n = pts.len();
    if n < 4 {
        return None;
    }
    let tau = 1.0;
    let one = robust_line(pts)?;
    let c1 = cost(pts, one, tau);
    let span = pts[n - 1].y - pts[0].y;
    let mut spacing: Vec<f64> = pts.windows(2).map(|w| w[1].y - w[0].y).collect();
    let spacing = median(&mut spacing).max(1.0);
    let mut best: Option<(f64, Line, Line)> = None;
    if n >= 8 {
        for k in 3..=(n - 3) {
            if pts[k - 1].y - pts[0].y < 0.15 * span || pts[n - 1].y - pts[k].y < 0.15 * span {
                continue;
            }
            let (Some(l1), Some(l2)) = (robust_line(&pts[..k]), robust_line(&pts[k..])) else {
                continue;
            };
            let c2 = cost(&pts[..k], l1, tau) + cost(&pts[k..], l2, tau);
            if best.is_none_or(|(c, ..)| c2 < c) {
                best = Some((c2, l1, l2));
            }
        }
    }
    let seg = |line: (f64, f64), y0: f64, y1: f64| CoarseWall {
        a: line.0,
        b: line.1,
        y0,
        y1,
        ..*template
    };
    if let Some((c2, l1, l2)) = best
        && c1 - c2 > 0.25 * n as f64 * tau * tau
    {
        // 바뀌는 자리를 다시 정한다: 점마다 가까운 직선에 표를 주고, 어긋난 표가 가장 적은 자리를 고른다.
        // (자리 근처의 이상점 몇 개에 나누는 자리가 끌려가지 않게 한다.)
        let near_first: Vec<bool> = pts
            .iter()
            .map(|q| (q.x - l1.0 - l1.1 * q.y).abs() <= (q.x - l2.0 - l2.1 * q.y).abs())
            .collect();
        let mut wrong = near_first.iter().filter(|&&f| f).count();
        let (mut best_wrong, mut k) = (wrong, 0usize);
        for (i, &f) in near_first.iter().enumerate() {
            if f {
                wrong -= 1;
            } else {
                wrong += 1;
            }
            if wrong < best_wrong {
                best_wrong = wrong;
                k = i + 1;
            }
        }
        let k = k.clamp(1, n - 1);
        let (ua, ub) = (pts[k - 1].y, pts[k].y);
        let db = l1.1 - l2.1;
        let mut kink = None;
        if db.abs() > 0.02 {
            let y = (l2.0 - l1.0) / db;
            if y >= ua - 2.0 * spacing && y <= ub + 2.0 * spacing {
                // 꺾임: 두 직선이 만나는 높이. 직선 위치의 오차가 기울기 차로 나뉘어 높이 오차가 된다.
                kink = Some(Kink {
                    y,
                    x: l1.0 + l1.1 * y,
                    tol: (0.6 / db.abs()).clamp(3.0, 12.0) + 2.0,
                    precise: false,
                });
            }
        }
        let kink = kink.unwrap_or_else(|| {
            // 어긋남: 두 직선이 바뀌는 두 띠 사이.
            let y = 0.5 * (ua + ub);
            Kink {
                y,
                x: 0.5 * ((l1.0 + l1.1 * y) + (l2.0 + l2.1 * y)),
                tol: 0.5 * (ub - ua) + spacing + 2.0,
                precise: false,
            }
        });
        return Some((
            vec![seg(l1, ytop, kink.y), seg(l2, kink.y, ybot)],
            Some(kink),
        ));
    }
    Some((vec![seg(one, ytop, ybot)], None))
}

/// [`fit_range`]의 결과.
#[derive(Debug, Clone, Copy)]
pub(crate) struct RangeFit {
    /// 직선 `x = a + b * y`의 절편.
    pub a: f64,
    /// 기울기.
    pub b: f64,
    /// 쓴 점의 전이 크기 중앙값(DN).
    pub amp: f64,
    /// 믿기 어려운 점의 비율: 계단이 한쪽으로 치우친 점(가는 세로 줄이 붙은 띠)과, 치우치지 않았지만
    /// 직선에서 1.5화소 넘게 벗어난 점을 범위 안의 모든 점으로 나눈 값.
    /// 크면 벽을 따라 다른 세로 경계가 섞여 있어 직선이 밀렸을 수 있다.
    pub suspect_frac: f64,
}

/// 계단의 치우침이 이 값(화소)을 넘는 점은 가는 세로 줄에 밀린 것으로 본다.
const SKEW_MAX_PX: f64 = 1.2;

/// `[y0, y1]` 범위의 점으로 벽 직선을 맞춘다. 점이 4개 미만이거나 범위의 40%도 덮지 못하면 `None`.
///
/// 계단이 한쪽으로 치우친 점(가는 세로 줄이 붙은 띠)은, 나머지 점이 범위의 60% 이상을 덮으면 빼고 맞춘다.
pub(crate) fn fit_range(pts: &[WallPt], y0: f64, y1: f64) -> Option<RangeFit> {
    let all: Vec<WallPt> = pts
        .iter()
        .filter(|q| q.y >= y0 && q.y <= y1)
        .copied()
        .collect();
    if all.len() < 4 {
        return None;
    }
    if all[all.len() - 1].y - all[0].y < 0.4 * (y1 - y0) {
        return None;
    }
    let clean: Vec<WallPt> = all
        .iter()
        .filter(|q| q.skew.abs() <= SKEW_MAX_PX)
        .copied()
        .collect();
    let clean_ok = clean.len() >= 6 && clean[clean.len() - 1].y - clean[0].y >= 0.6 * (y1 - y0);
    let (n_all, n_skewed) = (all.len(), all.len() - clean.len());
    let sel = if clean_ok { clean } else { all };
    // 점이 직선 둘레에 넓게 흩어져 있으면(잡음이 큰 영상) 허용 폭을 늘려 다시 맞춘다.
    let list: Vec<(f64, f64, f64)> = sel.iter().map(|q| (q.y, q.x, q.amp)).collect();
    let mut fit = None;
    for tau in [1.0, 2.0, 3.0] {
        let f = robust_fit(&list, tau)?;
        let used = f.used.iter().filter(|&&u| u).count();
        fit = Some((f.a, f.b));
        if 2 * used >= list.len() {
            break;
        }
    }
    let (a, b) = fit?;
    let mut amps: Vec<f64> = sel.iter().map(|q| q.amp).collect();
    let far = sel
        .iter()
        .filter(|q| q.skew.abs() <= SKEW_MAX_PX && (q.x - a - b * q.y).abs() > 1.5)
        .count();
    Some(RangeFit {
        a,
        b,
        amp: median(&mut amps),
        suspect_frac: (n_skewed + far) as f64 / n_all as f64,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn template() -> CoarseWall {
        CoarseWall {
            a: 0.0,
            b: 0.0,
            y0: 0.0,
            y1: 0.0,
            n_points: 0,
            n_inliers: 0,
            rms: 0.0,
        }
    }

    fn pts_from(f: impl Fn(f64) -> f64, n: usize) -> Vec<WallPt> {
        (0..n)
            .map(|i| {
                let y = 100.0 + 6.0 * i as f64;
                WallPt {
                    y,
                    x: f(y),
                    amp: 50.0,
                    skew: 0.0,
                }
            })
            .collect()
    }

    #[test]
    fn straight_wall_is_one_line_even_with_outliers() {
        let mut pts = pts_from(|y| 300.0 + 0.05 * y, 30);
        pts[7].x += 9.0;
        pts[8].x += 11.0;
        pts[20].x += 6.0;
        let (segs, kink) = model_wall(&pts, 90.0, 290.0, &template()).unwrap();
        assert_eq!(segs.len(), 1);
        assert!(kink.is_none());
        assert!((segs[0].b - 0.05).abs() < 1e-6 && (segs[0].a - 300.0).abs() < 1e-3);
    }

    #[test]
    fn bent_wall_gives_kink_at_intersection() {
        // y = 190에서 꺾인다.
        let pts = pts_from(|y| 300.0 - 0.0875 * (y - 190.0).abs(), 30);
        let (segs, kink) = model_wall(&pts, 90.0, 290.0, &template()).unwrap();
        assert_eq!(segs.len(), 2);
        let k = kink.unwrap();
        assert!((k.y - 190.0).abs() < 1.0, "{k:?}");
        assert!((segs[0].b - 0.0875).abs() < 1e-3 && (segs[1].b + 0.0875).abs() < 1e-3);
    }

    #[test]
    fn offset_wall_gives_kink_between_bands() {
        let pts = pts_from(|y| if y < 187.0 { 300.0 } else { 320.0 }, 30);
        let (segs, kink) = model_wall(&pts, 90.0, 290.0, &template()).unwrap();
        assert_eq!(segs.len(), 2);
        let k = kink.unwrap();
        assert!((k.y - 187.0).abs() <= 3.0, "{k:?}");
        assert!(k.tol >= 5.0);
        assert!((segs[0].x_at(120.0) - 300.0).abs() < 1e-6);
        assert!((segs[1].x_at(250.0) - 320.0).abs() < 1e-6);
    }

    #[test]
    fn too_few_points_is_none() {
        let pts = pts_from(|_| 10.0, 3);
        assert!(model_wall(&pts, 0.0, 100.0, &template()).is_none());
        assert!(fit_range(&pts, 0.0, 1000.0).is_none());
        assert!(robust_line(&pts[..2]).is_none());
    }
}
