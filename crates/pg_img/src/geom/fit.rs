//! 점 집합에 직선 맞추기: 최소제곱, 그리고 이상점을 버리며 되풀이하는 강건한 맞춤.

use super::{GeomError, LineY, Pt, Segment};
use crate::util::median_in_place;

/// 어느 좌표를 어느 좌표의 함수로 맞출지.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FitAxis {
    /// `y = intercept + slope * x`. 거의 가로인 선(접합선, pad 위·아래 윤곽)에 쓴다.
    YofX,
    /// `x = intercept + slope * y`. 거의 세로인 선(옆벽)에 쓴다.
    XofY,
}

impl FitAxis {
    /// 점들이 더 넓게 퍼진 쪽을 독립 변수로 고른다(가로로 더 퍼졌으면 `YofX`).
    ///
    /// 퍼진 정도는 이상점에 흔들리지 않도록 10%~90% 순위 사이의 폭으로 잰다. 폭이 같으면 `YofX`.
    /// 점이 없거나 유한하지 않은 좌표가 있으면 `None`.
    pub fn for_points(pts: &[Pt]) -> Option<FitAxis> {
        if pts.is_empty() || !pts.iter().all(|p| p.is_finite()) {
            return None;
        }
        let spread = |mut v: Vec<f64>| {
            v.sort_by(|a, b| a.total_cmp(b));
            let n = v.len();
            v[(n - 1) * 9 / 10] - v[(n - 1) / 10]
        };
        let sx = spread(pts.iter().map(|p| p.x).collect());
        let sy = spread(pts.iter().map(|p| p.y).collect());
        Some(if sx >= sy {
            FitAxis::YofX
        } else {
            FitAxis::XofY
        })
    }
}

/// 직선 맞춤 결과.
#[derive(Debug, Clone, PartialEq)]
pub struct LineFit {
    /// 맞춘 꼴. `YofX`면 `y = intercept + slope * x`, `XofY`면 `x = intercept + slope * y`.
    pub axis: FitAxis,
    /// 절편.
    pub intercept: f64,
    /// 기울기.
    pub slope: f64,
    /// 받은 점의 수.
    pub n_total: usize,
    /// 맞춤에 쓴 점의 수(버리지 않은 점).
    pub n_used: usize,
    /// 쓴 점의 잔차 RMS. 잔차는 종속 좌표 방향으로 잰다(`YofX`면 세로, `XofY`면 가로).
    pub rms: f64,
    /// 쓴 점의 잔차 절댓값 가운데 가장 큰 값.
    pub max_abs: f64,
    /// 버리고 다시 맞춘 횟수(최소제곱만 했으면 0).
    pub iterations: usize,
    /// 쓴 점의 집합이 더 바뀌지 않아 멈췄는지(`false`면 반복 한도에 걸려 멈췄다).
    pub converged: bool,
    /// 점마다 맞춤에 썼는지(입력과 같은 순서, 길이 `n_total`).
    pub used: Vec<bool>,
}

impl LineFit {
    /// 독립 좌표 `t`에서의 종속 좌표(`intercept + slope * t`).
    pub fn eval(&self, t: f64) -> f64 {
        self.intercept + self.slope * t
    }

    /// 점의 잔차(종속 좌표 방향: 점의 좌표 - 직선의 좌표).
    pub fn residual(&self, p: Pt) -> f64 {
        match self.axis {
            FitAxis::YofX => p.y - self.eval(p.x),
            FitAxis::XofY => p.x - self.eval(p.y),
        }
    }

    /// 독립 좌표 `t`에서 직선 위의 점.
    pub fn point_at(&self, t: f64) -> Pt {
        match self.axis {
            FitAxis::YofX => Pt::new(t, self.eval(t)),
            FitAxis::XofY => Pt::new(self.eval(t), t),
        }
    }

    /// 독립 좌표 `t0`에서 `t1`까지의 선분.
    pub fn segment(&self, t0: f64, t1: f64) -> Segment {
        Segment {
            a: self.point_at(t0),
            b: self.point_at(t1),
        }
    }

    /// 점과 직선 사이의 수직 거리(항상 0 이상). 잔차를 `sqrt(1 + slope^2)`로 나눈 값이다.
    pub fn distance(&self, p: Pt) -> f64 {
        self.residual(p).abs() / (1.0 + self.slope * self.slope).sqrt()
    }

    /// [`LineY`] 꼴로 바꾼다. `XofY`로 맞춘 선은 기울기가 0이면(정확히 세로선) 바꿀 수 없어 `None`.
    pub fn to_line_y(&self) -> Option<LineY> {
        let line = match self.axis {
            FitAxis::YofX => LineY {
                y0: self.intercept,
                slope: self.slope,
            },
            FitAxis::XofY => {
                if self.slope == 0.0 {
                    return None;
                }
                LineY {
                    y0: -self.intercept / self.slope,
                    slope: 1.0 / self.slope,
                }
            }
        };
        if line.is_finite() { Some(line) } else { None }
    }
}

/// 강건한 맞춤의 설정.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct RobustFitOptions {
    /// 버리는 문턱의 배수. 문턱은 `max(k * 1.4826 * 잔차 절댓값의 중앙값, min_tol)`이다. 1 이상.
    pub k: f64,
    /// 문턱의 바닥값(좌표 단위, 보통 화소). 점들이 선에 거의 정확히 놓여 중앙값이 0에 가까울 때
    /// 반올림 오차만으로 점을 버리지 않게 한다. 0 이상.
    pub min_tol: f64,
    /// 버리고 다시 맞추는 횟수의 한도. 1 이상.
    pub max_iter: usize,
}

impl Default for RobustFitOptions {
    /// `k = 3.0`, `min_tol = 0.5`, `max_iter = 20`.
    fn default() -> Self {
        RobustFitOptions {
            k: 3.0,
            min_tol: 0.5,
            max_iter: 20,
        }
    }
}

/// 처음 어림에 쓰는 점의 최대 개수(이보다 많으면 [`init_sample`]이 이만큼만 뽑는다).
const INIT_SAMPLE: usize = 400;

/// 점을 (독립 좌표, 종속 좌표) 쌍으로 바꾼다. 점 수와 유한성도 확인한다.
fn to_pairs(pts: &[Pt], axis: FitAxis) -> Result<Vec<(f64, f64)>, GeomError> {
    if pts.len() < 2 {
        return Err(GeomError::TooFewPoints {
            needed: 2,
            got: pts.len(),
        });
    }
    if !pts.iter().all(|p| p.is_finite()) {
        return Err(GeomError::NonFinite);
    }
    Ok(pts
        .iter()
        .map(|p| match axis {
            FitAxis::YofX => (p.x, p.y),
            FitAxis::XofY => (p.y, p.x),
        })
        .collect())
}

/// 고른 점만으로 최소제곱 직선 `(절편, 기울기)`을 구한다. 합은 입력 순서대로 더한다.
/// 고른 점이 2개보다 적거나 독립 좌표가 모두 같으면 `None`.
fn least_squares(tv: &[(f64, f64)], used: Option<&[bool]>) -> Option<(f64, f64)> {
    let picked = |i: usize| used.is_none_or(|u| u[i]);
    let mut n = 0usize;
    let (mut sum_t, mut sum_v) = (0.0, 0.0);
    for (i, &(t, v)) in tv.iter().enumerate() {
        if picked(i) {
            n += 1;
            sum_t += t;
            sum_v += v;
        }
    }
    if n < 2 {
        return None;
    }
    // 평균을 뺀 뒤 제곱합을 구해 좌표가 원점에서 멀어도 자릿수를 잃지 않게 한다.
    let (mean_t, mean_v) = (sum_t / n as f64, sum_v / n as f64);
    let (mut s_tt, mut s_tv) = (0.0, 0.0);
    for (i, &(t, v)) in tv.iter().enumerate() {
        if picked(i) {
            let dt = t - mean_t;
            s_tt += dt * dt;
            s_tv += dt * (v - mean_v);
        }
    }
    if s_tt.is_nan() || s_tt <= 0.0 {
        return None;
    }
    let slope = s_tv / s_tt;
    let intercept = mean_v - slope * mean_t;
    if slope.is_finite() && intercept.is_finite() {
        Some((intercept, slope))
    } else {
        None
    }
}

/// 처음 어림에 쓸 점을 고른다. 점이 [`INIT_SAMPLE`]개 이하면 모두 쓴다. 더 많으면 입력 순서를
/// `INIT_SAMPLE`개 구간으로 나눠 구간마다 한 점씩 뽑는다.
///
/// 구간 안에서 뽑는 자리는 고정된 수열(splitmix64)로 흩어 놓는다. 늘 같은 간격으로 뽑으면
/// "다섯 행마다 하나"처럼 주기적으로 섞인 이상점만 골라 뽑는 일이 생길 수 있기 때문이다.
/// 수열은 점의 수에만 달려 있으므로 같은 입력이면 늘 같은 점을 뽑는다(현재 시각이나 시드 없는 난수를 쓰지 않는다).
fn init_sample(tv: &[(f64, f64)]) -> Vec<(f64, f64)> {
    let n = tv.len();
    if n <= INIT_SAMPLE {
        return tv.to_vec();
    }
    // k번째 구간의 시작 자리. 곱이 넘치지 않게 u128로 계산한다(결과는 n 이하라 usize에 들어간다).
    let start = |k: usize| (k as u128 * n as u128 / INIT_SAMPLE as u128) as usize;
    let mut state: u64 = 0x5EED_F17C_0FFE_E123 ^ (n as u64);
    (0..INIT_SAMPLE)
        .map(|k| {
            let (lo, hi) = (start(k), start(k + 1));
            state = state.wrapping_add(0x9E37_79B9_7F4A_7C15);
            let mut z = state;
            z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
            z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
            z ^= z >> 31;
            // n > INIT_SAMPLE이므로 구간에는 점이 하나 이상 있다(max는 만일을 위한 안전장치).
            let width = (hi - lo).max(1) as u64;
            tv[(lo + (z % width) as usize).min(n - 1)]
        })
        .collect()
}

/// repeated median 직선: 점마다 "다른 점들과 이은 기울기의 중앙값"을 구하고 그 중앙값을 기울기로 삼는다.
/// 점의 절반 가까이가 이상점이어도 버틴다. 점이 많으면 [`init_sample`]이 고른 [`INIT_SAMPLE`]개로 기울기를 어림한다
/// (절편은 모든 점으로 구한다).
fn repeated_median(tv: &[(f64, f64)]) -> Option<(f64, f64)> {
    let sample = init_sample(tv);
    let m = sample.len();
    let mut per_point: Vec<f64> = Vec::with_capacity(m);
    let mut slopes: Vec<f64> = Vec::with_capacity(m);
    for (i, &(ti, vi)) in sample.iter().enumerate() {
        slopes.clear();
        for (j, &(tj, vj)) in sample.iter().enumerate() {
            if i == j || tj == ti {
                continue;
            }
            let s = (vj - vi) / (tj - ti);
            if s.is_finite() {
                slopes.push(s);
            }
        }
        if let Some(med) = median_in_place(&mut slopes) {
            per_point.push(med);
        }
    }
    let slope = median_in_place(&mut per_point)?;
    let mut offsets: Vec<f64> = tv.iter().map(|&(t, v)| v - slope * t).collect();
    let intercept = median_in_place(&mut offsets)?;
    if slope.is_finite() && intercept.is_finite() {
        Some((intercept, slope))
    } else {
        None
    }
}

/// 맞춤 결과를 채운다(쓴 점의 잔차 통계 포함).
fn finish(
    tv: &[(f64, f64)],
    axis: FitAxis,
    (intercept, slope): (f64, f64),
    used: Vec<bool>,
    iterations: usize,
    converged: bool,
) -> LineFit {
    let mut n_used = 0usize;
    let mut sum_sq = 0.0;
    let mut max_abs = 0.0f64;
    for (&(t, v), &u) in tv.iter().zip(&used) {
        if u {
            let r = v - (intercept + slope * t);
            n_used += 1;
            sum_sq += r * r;
            max_abs = max_abs.max(r.abs());
        }
    }
    let rms = if n_used > 0 {
        (sum_sq / n_used as f64).sqrt()
    } else {
        0.0
    };
    LineFit {
        axis,
        intercept,
        slope,
        n_total: tv.len(),
        n_used,
        rms,
        max_abs,
        iterations,
        converged,
        used,
    }
}

/// 모든 점을 써서 최소제곱 직선을 맞춘다(이상점을 버리지 않는다).
///
/// 받는 것: 점 목록과 맞출 꼴. 돌려주는 것: 계수, 점 수, 잔차의 RMS와 최댓값([`LineFit`]).
/// 합은 입력 순서대로 더하므로 같은 입력이면 같은 결과가 나온다.
///
/// 오류: 점이 2개보다 적으면 [`GeomError::TooFewPoints`], 유한하지 않은 좌표가 있으면
/// [`GeomError::NonFinite`], 독립 좌표가 모두 같아 기울기를 정할 수 없으면 [`GeomError::Degenerate`]
/// (세로선을 `YofX`로 맞추려 한 경우다. 반대 축으로 맞춘다).
pub fn fit_line(pts: &[Pt], axis: FitAxis) -> Result<LineFit, GeomError> {
    let tv = to_pairs(pts, axis)?;
    let coef = least_squares(&tv, None).ok_or(DEGENERATE)?;
    let used = vec![true; tv.len()];
    Ok(finish(&tv, axis, coef, used, 0, true))
}

const DEGENERATE: GeomError = GeomError::Degenerate(
    "독립 좌표가 모두 같아 기울기를 정할 수 없습니다. 반대 축으로 맞춰 주세요",
);

/// 이상점이 섞인 점 집합에 직선을 맞춘다.
///
/// 순서:
/// 1. 처음 어림은 repeated median 직선으로 잡는다(이상점이 한쪽 끝에 몰려 있어도 끌려가지 않는다.
///    점이 400개를 넘으면 입력 순서를 400구간으로 나눠 구간마다 한 점씩, 고정된 수열로 자리를 흩어 뽑아
///    어림한다. 주기적으로 섞인 이상점만 뽑히는 일을 피하려는 것이며 같은 입력이면 늘 같은 점을 뽑는다).
/// 2. 모든 점의 잔차를 구해, 절댓값이 `max(k * 1.4826 * 잔차 절댓값의 중앙값, min_tol)`보다 큰 점을 버린다.
/// 3. 남은 점으로 최소제곱 직선을 다시 맞춘다.
/// 4. 2~3을 쓴 점의 집합이 바뀌지 않을 때까지(또는 `max_iter`번까지) 되풀이한다.
///    버렸던 점도 새 직선에 가까우면 다시 쓴다.
///
/// 돌려주는 것: 마지막 최소제곱 계수, 쓴 점 수, 쓴 점의 잔차 RMS와 최댓값, 점마다 썼는지([`LineFit`]).
/// 난수를 쓰지 않고 합은 입력 순서대로 더하므로 같은 입력이면 같은 결과가 나온다.
///
/// 오류: [`fit_line`]의 오류에 더해, 설정이 범위를 벗어나면(`k < 1`, `min_tol < 0`, `max_iter == 0`,
/// NaN) [`GeomError::BadParam`].
pub fn fit_line_robust(
    pts: &[Pt],
    axis: FitAxis,
    opt: &RobustFitOptions,
) -> Result<LineFit, GeomError> {
    if opt.k.is_nan() || opt.k < 1.0 || !opt.k.is_finite() {
        return Err(GeomError::BadParam("k는 1 이상의 유한한 수여야 합니다"));
    }
    if opt.min_tol.is_nan() || opt.min_tol < 0.0 || !opt.min_tol.is_finite() {
        return Err(GeomError::BadParam(
            "min_tol은 0 이상의 유한한 수여야 합니다",
        ));
    }
    if opt.max_iter == 0 {
        return Err(GeomError::BadParam("max_iter는 1 이상이어야 합니다"));
    }
    let tv = to_pairs(pts, axis)?;
    let n = tv.len();
    let mut coef = repeated_median(&tv).ok_or(DEGENERATE)?;
    let mut used: Vec<bool> = Vec::new();
    let mut abs_res: Vec<f64> = vec![0.0; n];
    let mut scratch: Vec<f64> = Vec::with_capacity(n);
    let mut iterations = 0;
    let mut converged = false;
    while iterations < opt.max_iter {
        for (r, &(t, v)) in abs_res.iter_mut().zip(&tv) {
            *r = (v - (coef.0 + coef.1 * t)).abs();
        }
        scratch.clear();
        scratch.extend_from_slice(&abs_res);
        let med = median_in_place(&mut scratch).unwrap_or(0.0);
        let limit = (opt.k * 1.4826 * med).max(opt.min_tol);
        let now: Vec<bool> = abs_res.iter().map(|&r| r <= limit).collect();
        if now == used {
            converged = true;
            break;
        }
        // 문턱이 중앙값 이상이므로 점의 절반 이상이 남는다. 그래도 2개보다 적게 남으면 앞의 결과에서 멈춘다.
        let Some(next) = least_squares(&tv, Some(&now)) else {
            if now.iter().filter(|&&u| u).count() >= 2 {
                return Err(DEGENERATE);
            }
            break;
        };
        coef = next;
        used = now;
        iterations += 1;
    }
    if used.is_empty() {
        // 한 번도 다시 맞추지 못했다(남은 점이 2개보다 적었다). 처음 어림을 모든 점에 대한 결과로 돌려준다.
        used = vec![true; n];
    }
    Ok(finish(&tv, axis, coef, used, iterations, converged))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn p(x: f64, y: f64) -> Pt {
        Pt::new(x, y)
    }

    #[test]
    fn least_squares_exact_line() {
        // y = 2 + 0.5x 위의 점
        let pts: Vec<Pt> = (0..10).map(|i| p(i as f64, 2.0 + 0.5 * i as f64)).collect();
        let f = fit_line(&pts, FitAxis::YofX).unwrap();
        assert!(
            (f.intercept - 2.0).abs() < 1e-12 && (f.slope - 0.5).abs() < 1e-12,
            "{f:?}"
        );
        assert_eq!(
            (f.n_total, f.n_used, f.iterations, f.converged),
            (10, 10, 0, true)
        );
        assert!(f.rms < 1e-12 && f.max_abs < 1e-12);
        assert!((f.eval(4.0) - 4.0).abs() < 1e-12);
        assert!(f.residual(p(4.0, 5.0)) > 0.99);
        assert_eq!(
            f.to_line_y().map(|l| (l.y0, l.slope)),
            Some((f.intercept, f.slope))
        );
    }

    #[test]
    fn least_squares_hand_computed() {
        // 점 (0,0), (1,1), (2,1): 평균 (1, 2/3), Sxx = 2, Sxy = 1 → 기울기 0.5, 절편 1/6.
        // 잔차: -1/6, 1/3, -1/6 → RMS = sqrt((1/36 + 4/36 + 1/36) / 3) = sqrt(1/18), 최대 1/3.
        let f = fit_line(&[p(0.0, 0.0), p(1.0, 1.0), p(2.0, 1.0)], FitAxis::YofX).unwrap();
        assert!((f.slope - 0.5).abs() < 1e-15);
        assert!((f.intercept - 1.0 / 6.0).abs() < 1e-15);
        assert!((f.rms - (1.0f64 / 18.0).sqrt()).abs() < 1e-15);
        assert!((f.max_abs - 1.0 / 3.0).abs() < 1e-15);
        assert_eq!(f.used, vec![true; 3]);
    }

    #[test]
    fn vertical_wall_needs_x_of_y() {
        // 옆벽: x = 100 + 0.02y
        let pts: Vec<Pt> = (0..50)
            .map(|i| p(100.0 + 0.02 * i as f64, i as f64))
            .collect();
        let f = fit_line(&pts, FitAxis::XofY).unwrap();
        assert!((f.intercept - 100.0).abs() < 1e-10 && (f.slope - 0.02).abs() < 1e-12);
        assert_eq!(f.point_at(10.0), p(f.eval(10.0), 10.0));
        assert!((f.distance(p(101.2, 10.0)) - 1.0 / (1.0f64 + 0.02 * 0.02).sqrt()).abs() < 1e-9);
        // LineY로 바꾸면 y = (x - 100) / 0.02
        let l = f.to_line_y().unwrap();
        assert!((l.y_at(100.2) - 10.0).abs() < 1e-6);
        // 정확히 세로인 선은 YofX로 맞출 수 없고, XofY로 맞춘 뒤에도 LineY로는 바꿀 수 없다.
        let wall: Vec<Pt> = (0..5).map(|i| p(7.0, i as f64)).collect();
        assert!(matches!(
            fit_line(&wall, FitAxis::YofX),
            Err(GeomError::Degenerate(_))
        ));
        assert!(matches!(
            fit_line_robust(&wall, FitAxis::YofX, &RobustFitOptions::default()),
            Err(GeomError::Degenerate(_))
        ));
        let f = fit_line(&wall, FitAxis::XofY).unwrap();
        assert_eq!((f.intercept, f.slope), (7.0, 0.0));
        assert_eq!(f.to_line_y(), None);
        assert_eq!(FitAxis::for_points(&wall), Some(FitAxis::XofY));
        assert_eq!(FitAxis::for_points(&pts), Some(FitAxis::XofY));
    }

    #[test]
    fn axis_choice() {
        let flat: Vec<Pt> = (0..20).map(|i| p(i as f64, 3.0 + 0.1 * i as f64)).collect();
        assert_eq!(FitAxis::for_points(&flat), Some(FitAxis::YofX));
        // 가로로 뻗은 선에 세로로 크게 튄 점 하나가 있어도 가로로 본다.
        let mut noisy = flat.clone();
        noisy.push(p(5.0, 1000.0));
        assert_eq!(FitAxis::for_points(&noisy), Some(FitAxis::YofX));
        assert_eq!(FitAxis::for_points(&[]), None);
        assert_eq!(FitAxis::for_points(&[p(f64::NAN, 0.0)]), None);
        assert_eq!(FitAxis::for_points(&[p(1.0, 1.0)]), Some(FitAxis::YofX));
    }

    #[test]
    fn robust_two_points_and_errors() {
        let f = fit_line_robust(
            &[p(0.0, 1.0), p(4.0, 3.0)],
            FitAxis::YofX,
            &RobustFitOptions::default(),
        )
        .unwrap();
        assert_eq!((f.intercept, f.slope, f.n_used), (1.0, 0.5, 2));
        assert!(f.converged);
        let opt = RobustFitOptions::default();
        assert_eq!(
            fit_line_robust(&[p(0.0, 1.0)], FitAxis::YofX, &opt),
            Err(GeomError::TooFewPoints { needed: 2, got: 1 })
        );
        assert_eq!(
            fit_line(&[], FitAxis::YofX),
            Err(GeomError::TooFewPoints { needed: 2, got: 0 })
        );
        assert_eq!(
            fit_line_robust(&[p(0.0, 1.0), p(f64::NAN, 2.0)], FitAxis::YofX, &opt),
            Err(GeomError::NonFinite)
        );
        let two = [p(0.0, 1.0), p(4.0, 3.0)];
        for bad in [
            RobustFitOptions { k: 0.5, ..opt },
            RobustFitOptions { k: f64::NAN, ..opt },
            RobustFitOptions {
                k: f64::INFINITY,
                ..opt
            },
            RobustFitOptions {
                min_tol: -1.0,
                ..opt
            },
            RobustFitOptions {
                min_tol: f64::NAN,
                ..opt
            },
            RobustFitOptions { max_iter: 0, ..opt },
        ] {
            assert!(
                matches!(
                    fit_line_robust(&two, FitAxis::YofX, &bad),
                    Err(GeomError::BadParam(_))
                ),
                "{bad:?}"
            );
        }
    }

    #[test]
    fn robust_drops_a_single_wild_point() {
        // y = 1 + 2x 위의 점 9개와 크게 튄 점 1개.
        let mut pts: Vec<Pt> = (0..9).map(|i| p(i as f64, 1.0 + 2.0 * i as f64)).collect();
        pts.push(p(4.5, 500.0));
        let f = fit_line_robust(&pts, FitAxis::YofX, &RobustFitOptions::default()).unwrap();
        assert!(
            (f.intercept - 1.0).abs() < 1e-9 && (f.slope - 2.0).abs() < 1e-9,
            "{f:?}"
        );
        assert_eq!((f.n_total, f.n_used), (10, 9));
        assert!(!f.used[9]);
        assert!(f.used[..9].iter().all(|&u| u));
        assert!(f.max_abs < 1e-9);
        assert!(f.converged);
        // 최소제곱만 하면 튄 점에 끌려간다.
        let plain = fit_line(&pts, FitAxis::YofX).unwrap();
        assert!((plain.intercept - 1.0).abs() > 10.0);
    }
}
