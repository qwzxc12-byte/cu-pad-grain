//! 이상점에 강한 직선 맞춤. 점의 일부(한쪽 끝에 몰린 것 포함)가 다른 경계를 가리켜도 다수가 놓인 직선을 찾는다.

use crate::ctx::{median, quantile};

/// 맞춤 결과: `v = a + b * u`.
#[derive(Debug, Clone)]
pub(crate) struct RobustFit {
    /// 절편.
    pub a: f64,
    /// 기울기.
    pub b: f64,
    /// 점마다 맞춤에 썼는지.
    pub used: Vec<bool>,
}

/// 점 `(u, v, 무게)`에 직선을 맞춘다.
///
/// 1. 충분히 떨어진 두 점을 잇는 직선들 가운데 "무게를 곱한 잔차 제곱의 합(점마다 `tau^2`에서 자름)"이 가장 작은 것을 고른다.
///    이상점이 절반 가까이 되어도 다수가 놓인 직선이 뽑힌다.
/// 2. 그 직선 가까이의 점만으로 무게 있는 최소제곱을 되풀이한다.
///
/// 점이 3개 미만이거나 `u`가 퍼져 있지 않으면 `None`. 같은 입력이면 항상 같은 결과다(난수를 쓰지 않는다).
pub(crate) fn robust_fit(pts: &[(f64, f64, f64)], tau: f64) -> Option<RobustFit> {
    let n = pts.len();
    if n < 3
        || !pts
            .iter()
            .all(|p| p.0.is_finite() && p.1.is_finite() && p.2.is_finite())
    {
        return None;
    }
    let (mut lo, mut hi) = (f64::INFINITY, f64::NEG_INFINITY);
    for p in pts {
        lo = lo.min(p.0);
        hi = hi.max(p.0);
    }
    let span = hi - lo;
    if span <= 0.0 {
        return None;
    }
    let t2 = tau * tau;
    // 무게의 상한: 중앙값의 2배와 75% 분위 가운데 큰 값(센 점 몇 개가 혼자 직선을 정하지 못하게 한다).
    let mut ws: Vec<f64> = pts.iter().map(|p| p.2.max(0.0)).collect();
    let cap = (2.0 * median(&mut ws)).max(quantile(&mut ws, 0.75));
    let capped = |p: &(f64, f64, f64)| p.2.max(0.0).min(cap).max(1e-9);
    let score = |a: f64, b: f64| -> f64 {
        pts.iter()
            .map(|p| {
                let r = p.1 - a - b * p.0;
                capped(p) * (r * r).min(t2)
            })
            .sum()
    };
    // 점이 많으면 건너뛰며 짝을 만든다(짝의 수를 수천 개로 묶는다).
    let stride = n.div_ceil(48).max(1);
    let mut best: Option<(f64, f64, f64)> = None;
    let mut i = 0;
    while i < n {
        let mut j = i + 1;
        while j < n {
            let du = pts[j].0 - pts[i].0;
            if du.abs() >= 0.3 * span {
                let b = (pts[j].1 - pts[i].1) / du;
                let a = pts[i].1 - b * pts[i].0;
                let sc = score(a, b);
                if best.is_none_or(|(s, _, _)| sc < s) {
                    best = Some((sc, a, b));
                }
            }
            j += stride;
        }
        i += stride;
    }
    let (_, mut a, mut b) = best?;
    // 다듬는 단계의 무게는 (상한을 둔) 무게의 제곱이다: 무게가 전이의 크기이면 위치의 잡음은 그에
    // 반비례하므로, 제곱으로 주는 것이 잡음이 가장 작은 맞춤이다.
    let weight = |p: &(f64, f64, f64)| {
        let c = capped(p);
        c * c
    };
    let mut thr = 1.5 * tau;
    let mut used = vec![false; n];
    for _ in 0..4 {
        for (k, p) in pts.iter().enumerate() {
            used[k] = (p.1 - a - b * p.0).abs() <= thr;
        }
        let (mut sw, mut su, mut sv) = (0.0, 0.0, 0.0);
        for (p, &ok) in pts.iter().zip(&used) {
            if ok {
                let w = weight(p);
                sw += w;
                su += w * p.0;
                sv += w * p.1;
            }
        }
        if sw <= 0.0 {
            break;
        }
        let (mu, mv) = (su / sw, sv / sw);
        let (mut suu, mut suv) = (0.0, 0.0);
        let mut count = 0;
        for (p, &ok) in pts.iter().zip(&used) {
            if ok {
                let w = weight(p);
                suu += w * (p.0 - mu) * (p.0 - mu);
                suv += w * (p.0 - mu) * (p.1 - mv);
                count += 1;
            }
        }
        // 남은 점이 한쪽에 몰려 있으면 기울기는 그대로 두고 높이만 맞춘다.
        if count >= 3 && suu / sw >= (0.1 * span) * (0.1 * span) {
            b = suv / suu;
        }
        a = mv - b * mu;
        let mut res: Vec<f64> = pts
            .iter()
            .zip(&used)
            .filter(|(_, ok)| **ok)
            .map(|(p, _)| (p.1 - a - b * p.0).abs())
            .collect();
        thr = (2.5 * 1.4826 * median(&mut res)).clamp(0.5 * tau, 1.5 * tau);
    }
    for (k, p) in pts.iter().enumerate() {
        used[k] = (p.1 - a - b * p.0).abs() <= thr;
    }
    Some(RobustFit { a, b, used })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ignores_a_cluster_of_outliers_at_one_end() {
        // 20점 가운데 처음 6점이 다른 경계(안쪽으로 4~10픽셀)를 가리킨다.
        let mut pts: Vec<(f64, f64, f64)> = (0..20)
            .map(|i| {
                let u = 500.0 + 11.0 * i as f64;
                (u, 393.0 + 0.0875 * (u - 512.0), 40.0)
            })
            .collect();
        for (k, p) in pts.iter_mut().enumerate().take(6) {
            p.1 += 4.0 + k as f64;
        }
        let f = robust_fit(&pts, 1.0).unwrap();
        assert!((f.b - 0.0875).abs() < 1e-9, "{}", f.b);
        assert!((f.a + f.b * 512.0 - 393.0).abs() < 1e-6);
        assert_eq!(f.used.iter().filter(|&&u| u).count(), 14);
    }

    #[test]
    fn degenerate_inputs_are_none() {
        assert!(robust_fit(&[(0.0, 1.0, 1.0), (1.0, 2.0, 1.0)], 1.0).is_none());
        assert!(robust_fit(&[(3.0, 1.0, 1.0), (3.0, 2.0, 1.0), (3.0, 5.0, 1.0)], 1.0).is_none());
        assert!(
            robust_fit(
                &[(0.0, f64::NAN, 1.0), (1.0, 2.0, 1.0), (2.0, 2.0, 1.0)],
                1.0
            )
            .is_none()
        );
    }

    #[test]
    fn many_points_are_handled_by_striding() {
        let pts: Vec<(f64, f64, f64)> = (0..500)
            .map(|i| {
                let u = i as f64;
                let noise = ((i * 37) % 11) as f64 * 0.02 - 0.1;
                (u, 10.0 - 0.02 * u + noise, 1.0 + (i % 3) as f64)
            })
            .collect();
        let f = robust_fit(&pts, 1.0).unwrap();
        assert!((f.b + 0.02).abs() < 1e-3);
    }
}
