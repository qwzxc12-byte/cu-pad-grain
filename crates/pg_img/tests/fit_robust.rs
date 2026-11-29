//! 강건한 직선 맞춤: 이상점이 20% 섞여도(흩어져 있든, 한쪽으로 몰렸든, 한쪽 끝에 뭉쳤든) 참 계수를 되찾는지.

mod common;

use common::Rng;
use pg_img::geom::{FitAxis, LineFit, Pt, RobustFitOptions, fit_line, fit_line_robust};

/// 참 직선 `v = a + b * t` 위에 고른 잡음(±noise)을 얹은 점 `n`개. `t`는 `0..span`에 고르게 놓는다.
fn noisy_line(rng: &mut Rng, n: usize, a: f64, b: f64, noise: f64, span: f64) -> Vec<(f64, f64)> {
    (0..n)
        .map(|i| {
            let t = span * (i as f64 + rng.unit()) / n as f64;
            (t, a + b * t + rng.range(-noise, noise))
        })
        .collect()
}

fn to_pts(tv: &[(f64, f64)], axis: FitAxis) -> Vec<Pt> {
    tv.iter()
        .map(|&(t, v)| match axis {
            FitAxis::YofX => Pt::new(t, v),
            FitAxis::XofY => Pt::new(v, t),
        })
        .collect()
}

/// 맞춤 결과가 참 계수에 가깝고, 표시한 이상점을 하나도 쓰지 않았는지 본다.
fn assert_recovers(
    label: &str,
    fit: &LineFit,
    truth: (f64, f64),
    is_outlier: &[bool],
    noise: f64,
    tol: (f64, f64),
) {
    let n_out = is_outlier.iter().filter(|&&o| o).count();
    let n_in = is_outlier.len() - n_out;
    assert!(
        (fit.intercept - truth.0).abs() < tol.0,
        "{label}: 절편 {} (참값 {})",
        fit.intercept,
        truth.0
    );
    assert!(
        (fit.slope - truth.1).abs() < tol.1,
        "{label}: 기울기 {} (참값 {})",
        fit.slope,
        truth.1
    );
    assert_eq!(fit.n_total, is_outlier.len(), "{label}");
    assert_eq!(fit.used.len(), is_outlier.len(), "{label}");
    assert_eq!(
        fit.used.iter().filter(|&&u| u).count(),
        fit.n_used,
        "{label}"
    );
    for (i, (&used, &out)) in fit.used.iter().zip(is_outlier).enumerate() {
        assert!(!(used && out), "{label}: 이상점 {i}번을 맞춤에 썼습니다");
    }
    // 정상 점은 거의 다 써야 한다(잡음이 고른 분포라 문턱 밖으로 나갈 일이 없다).
    assert!(
        fit.n_used >= n_in * 98 / 100,
        "{label}: 정상 점 {n_in}개 가운데 {}개만 썼습니다",
        fit.n_used
    );
    assert!(
        fit.max_abs <= 2.5 * noise + 1e-9,
        "{label}: 쓴 점의 최대 잔차 {}",
        fit.max_abs
    );
    assert!(fit.rms <= noise, "{label}: RMS {}", fit.rms);
    assert!(
        fit.converged,
        "{label}: 수렴하지 않았습니다(반복 {}회)",
        fit.iterations
    );
}

#[test]
fn recovers_line_with_twenty_percent_scattered_outliers() {
    let mut rng = Rng::new(0xF17_0001);
    let opt = RobustFitOptions::default();
    for trial in 0..40 {
        let (a, b) = (rng.range(-50.0, 900.0), rng.range(-0.3, 0.3));
        let n = 200;
        let mut tv = noisy_line(&mut rng, n, a, b, 0.3, 1000.0);
        let mut is_outlier = vec![false; n];
        // 다섯 점에 하나꼴(20%)로 아무 데나 튀게 한다.
        for i in 0..n {
            if i % 5 == trial % 5 {
                let jump = rng.range(5.0, 300.0) * if rng.chance(0.5) { 1.0 } else { -1.0 };
                tv[i].1 += jump;
                is_outlier[i] = true;
            }
        }
        let pts = to_pts(&tv, FitAxis::YofX);
        let fit = fit_line_robust(&pts, FitAxis::YofX, &opt).unwrap();
        assert_recovers(
            &format!("흩어진 이상점 {trial}"),
            &fit,
            (a, b),
            &is_outlier,
            0.3,
            (0.15, 3e-4),
        );
        assert_eq!(fit.n_used, 160);
    }
}

#[test]
fn recovers_line_with_twenty_percent_one_sided_outliers() {
    // 이상점이 모두 같은 쪽으로 튀면 최소제곱 직선은 그쪽으로 통째로 끌려간다.
    let mut rng = Rng::new(0xF17_0002);
    let opt = RobustFitOptions::default();
    for trial in 0..40 {
        let (a, b) = (rng.range(100.0, 2000.0), rng.range(-0.05, 0.05));
        let n = 250;
        let mut tv = noisy_line(&mut rng, n, a, b, 0.4, 3000.0);
        let mut is_outlier = vec![false; n];
        // 아무 자리나 골라 정확히 20%를 위쪽으로만 튀게 한다.
        let mut placed = 0;
        while placed < n / 5 {
            let i = rng.below(n);
            if !is_outlier[i] {
                tv[i].1 += rng.range(6.0, 60.0);
                is_outlier[i] = true;
                placed += 1;
            }
        }
        let pts = to_pts(&tv, FitAxis::YofX);
        let fit = fit_line_robust(&pts, FitAxis::YofX, &opt).unwrap();
        assert_recovers(
            &format!("한쪽 이상점 {trial}"),
            &fit,
            (a, b),
            &is_outlier,
            0.4,
            (0.25, 2e-4),
        );
        // 최소제곱만 하면 절편이 이상점 쪽으로 몇 화소씩 끌려간다.
        let plain = fit_line(&pts, FitAxis::YofX).unwrap();
        let mid = 1500.0;
        assert!(
            ((plain.eval(mid)) - (a + b * mid)).abs() > 3.0,
            "한쪽 이상점 {trial}: 최소제곱이 끌려가지 않았습니다"
        );
    }
}

#[test]
fn recovers_line_when_outliers_are_a_block_at_one_end() {
    // 한쪽 끝 20% 구간이 통째로 다른 선(예: 옆의 다른 경계)에 붙은 경우. 지렛대 효과로 최소제곱 직선은 크게 기운다.
    let mut rng = Rng::new(0xF17_0003);
    let opt = RobustFitOptions::default();
    for trial in 0..40 {
        let (a, b) = (rng.range(100.0, 2000.0), rng.range(-0.05, 0.05));
        let n = 200;
        let mut tv = noisy_line(&mut rng, n, a, b, 0.3, 2000.0);
        let mut is_outlier = vec![false; n];
        let shift = rng.range(8.0, 40.0) * if trial % 2 == 0 { 1.0 } else { -1.0 };
        let block = if trial % 4 < 2 {
            0..n / 5
        } else {
            n - n / 5..n
        };
        for i in block {
            tv[i].1 += shift + rng.range(-0.3, 0.3);
            is_outlier[i] = true;
        }
        let pts = to_pts(&tv, FitAxis::YofX);
        let fit = fit_line_robust(&pts, FitAxis::YofX, &opt).unwrap();
        assert_recovers(
            &format!("끝에 뭉친 이상점 {trial}"),
            &fit,
            (a, b),
            &is_outlier,
            0.3,
            (0.2, 3e-4),
        );
        assert_eq!(fit.n_used, 160);
        let plain = fit_line(&pts, FitAxis::YofX).unwrap();
        assert!(
            (plain.slope - b).abs() > 1e-3,
            "끝에 뭉친 이상점 {trial}: 최소제곱이 기울지 않았습니다"
        );
    }
}

#[test]
fn recovers_vertical_wall_with_x_of_y() {
    // 옆벽: x = a + b*y (거의 세로). 가운데 20% 구간에서 다른 경계가 잡힌 경우.
    let mut rng = Rng::new(0xF17_0004);
    let opt = RobustFitOptions::default();
    for trial in 0..30 {
        let (a, b) = (rng.range(200.0, 2800.0), rng.range(-0.08, 0.08));
        let n = 300;
        let mut tv = noisy_line(&mut rng, n, a, b, 0.5, 1500.0);
        let mut is_outlier = vec![false; n];
        let start = rng.below(n - n / 5);
        let shift = rng.range(10.0, 25.0) * if trial % 2 == 0 { 1.0 } else { -1.0 };
        for i in start..start + n / 5 {
            tv[i].1 += shift;
            is_outlier[i] = true;
        }
        let pts = to_pts(&tv, FitAxis::XofY);
        assert_eq!(FitAxis::for_points(&pts), Some(FitAxis::XofY));
        let fit = fit_line_robust(&pts, FitAxis::XofY, &opt).unwrap();
        assert_eq!(fit.axis, FitAxis::XofY);
        assert_recovers(
            &format!("옆벽 {trial}"),
            &fit,
            (a, b),
            &is_outlier,
            0.5,
            (0.3, 4e-4),
        );
        // 맞춘 선 위의 점과 거리
        let p = fit.point_at(700.0);
        assert!((p.x - (a + b * 700.0)).abs() < 0.5 && p.y == 700.0);
        assert!(fit.distance(p) < 1e-9);
        // 세로에 가까운 선을 y = f(x)로 맞추면 기울기가 터무니없이 크다.
        let line = fit.to_line_y();
        assert!(line.is_none_or(|l| l.slope.abs() > 10.0));
    }
}

#[test]
fn recovers_exactly_when_inliers_are_exact_and_survives_forty_percent() {
    let mut rng = Rng::new(0xF17_0005);
    let opt = RobustFitOptions::default();
    for (trial, frac) in [(0usize, 0.2), (1, 0.3), (2, 0.4), (3, 0.45)] {
        let (a, b) = (37.25, -0.125);
        let n = 240;
        let mut tv: Vec<(f64, f64)> = (0..n)
            .map(|i| (i as f64 * 4.0, a + b * (i as f64 * 4.0)))
            .collect();
        let mut is_outlier = vec![false; n];
        let n_out = (n as f64 * frac) as usize;
        let mut placed = 0;
        while placed < n_out {
            let i = rng.below(n);
            if !is_outlier[i] {
                // 모두 위쪽으로, 서로 다른 크기로 튄다.
                tv[i].1 += rng.range(3.0, 500.0);
                is_outlier[i] = true;
                placed += 1;
            }
        }
        let pts = to_pts(&tv, FitAxis::YofX);
        let fit = fit_line_robust(&pts, FitAxis::YofX, &opt).unwrap();
        assert!(
            (fit.intercept - a).abs() < 1e-9,
            "{trial}: 절편 {}",
            fit.intercept
        );
        assert!(
            (fit.slope - b).abs() < 1e-12,
            "{trial}: 기울기 {}",
            fit.slope
        );
        assert_eq!(fit.n_used, n - n_out, "이상점 비율 {frac}");
        assert!(fit.max_abs < 1e-9 && fit.rms < 1e-9);
        for i in 0..n {
            assert_eq!(fit.used[i], !is_outlier[i], "이상점 비율 {frac}, 점 {i}");
        }
    }
}

#[test]
fn quantized_edge_positions_and_many_points() {
    // 화소 단위로 반올림된 경계 위치(잔차가 ±0.5에 고르게 퍼진다)와 400개가 넘는 점(처음 어림은 일부만 뽑아 쓴다).
    let mut rng = Rng::new(0xF17_0006);
    let (a, b) = (512.3, 0.0173);
    let n = 2048;
    let mut is_outlier = vec![false; n];
    let pts: Vec<Pt> = (0..n)
        .map(|i| {
            let y = i as f64 + 0.5;
            let mut x = (a + b * y).round();
            // 다섯 행에 하나꼴로 다른 경계(12~30화소 안쪽)를 잡는다. 위쪽 1/4 구간에서는 연달아 잡는다.
            if i % 5 == 0 || (300..400).contains(&i) {
                x += (12 + rng.below(19)) as f64;
                is_outlier[i] = true;
            }
            Pt::new(x, y)
        })
        .collect();
    let fit = fit_line_robust(&pts, FitAxis::XofY, &RobustFitOptions::default()).unwrap();
    assert!(
        (fit.intercept - a).abs() < 0.1,
        "절편 {} (쓴 점 {}개)",
        fit.intercept,
        fit.n_used
    );
    assert!(
        (fit.slope - b).abs() < 1e-4,
        "기울기 {} (쓴 점 {}개)",
        fit.slope,
        fit.n_used
    );
    assert!(fit.converged);
    let n_out = is_outlier.iter().filter(|&&o| o).count();
    assert!(n_out * 100 / n >= 23);
    assert_eq!(fit.n_used, n - n_out);
    assert!(fit.max_abs <= 0.6, "{}", fit.max_abs);
    // 고르게 퍼진 ±0.5 잔차의 RMS는 1/sqrt(12) = 0.289 근처다.
    assert!((fit.rms - 0.2887).abs() < 0.03, "{}", fit.rms);
    for i in 0..n {
        assert_eq!(fit.used[i], !is_outlier[i], "점 {i}");
    }
}

#[test]
fn robust_fit_is_deterministic_and_options_matter() {
    let mut rng = Rng::new(0xF17_0007);
    let mut tv = noisy_line(&mut rng, 500, 10.0, 0.02, 0.5, 800.0);
    for i in (0..500).step_by(5) {
        tv[i].1 += 25.0;
    }
    let pts = to_pts(&tv, FitAxis::YofX);
    let opt = RobustFitOptions::default();
    let first = fit_line_robust(&pts, FitAxis::YofX, &opt).unwrap();
    for _ in 0..3 {
        let again = fit_line_robust(&pts, FitAxis::YofX, &opt).unwrap();
        assert_eq!(first.intercept.to_bits(), again.intercept.to_bits());
        assert_eq!(first.slope.to_bits(), again.slope.to_bits());
        assert_eq!(first.rms.to_bits(), again.rms.to_bits());
        assert_eq!(first, again);
    }
    assert_eq!(first.n_used, 400);
    assert!((first.intercept - 10.0).abs() < 0.2 && (first.slope - 0.02).abs() < 5e-4);
    // 문턱 바닥값을 이상점 거리보다 크게 주면 이상점도 쓰게 된다.
    let loose = RobustFitOptions {
        min_tol: 100.0,
        ..opt
    };
    let all = fit_line_robust(&pts, FitAxis::YofX, &loose).unwrap();
    assert_eq!(all.n_used, 500);
    let plain = fit_line(&pts, FitAxis::YofX).unwrap();
    assert!(
        (all.intercept - plain.intercept).abs() < 1e-9 && (all.slope - plain.slope).abs() < 1e-12
    );
    // 반복을 한 번으로 막으면 수렴 표시가 꺼진다(결과는 그래도 쓸 만하다).
    let once = fit_line_robust(
        &pts,
        FitAxis::YofX,
        &RobustFitOptions { max_iter: 1, ..opt },
    )
    .unwrap();
    assert_eq!((once.iterations, once.converged), (1, false));
    assert!((once.intercept - 10.0).abs() < 0.2);
    // 이상점이 없으면 최소제곱과 거의 같다.
    let clean = to_pts(
        &noisy_line(&mut rng, 300, -5.0, 0.3, 0.5, 100.0),
        FitAxis::YofX,
    );
    let r = fit_line_robust(&clean, FitAxis::YofX, &opt).unwrap();
    let p = fit_line(&clean, FitAxis::YofX).unwrap();
    assert_eq!(r.n_used, 300);
    assert_eq!(
        (r.intercept.to_bits(), r.slope.to_bits()),
        (p.intercept.to_bits(), p.slope.to_bits())
    );
}

#[test]
fn periodic_outliers_do_not_alias_with_the_initial_sample() {
    // 점이 400개를 넘으면 처음 어림에 400개만 뽑는다. 이상점이 일정한 주기로 섞여 있을 때(예: 2000개 가운데
    // 다섯 점마다 하나) 늘 같은 간격으로 뽑으면 이상점만 뽑힐 수 있다. 구간 안에서 자리를 흩어 뽑으므로
    // 어느 주기·위상에서도 참 직선을 되찾아야 한다.
    let cases: [(usize, usize); 10] = [
        (2000, 5),  // 간격 5로 뽑으면 위상 0에서 이상점만 뽑힌다
        (4000, 10), // 간격 10
        (4000, 5),
        (1200, 6), // 간격 3으로 뽑으면 절반이 이상점
        (1200, 5),
        (2048, 5),
        (3072, 5),
        (401, 5),
        (400, 5), // 모두 쓴다
        (37, 5),
    ];
    // 이상점이 놓이는 다른 선: (x = 0에서의 간격, 기울기 차이). 나란한 선, 조금 벌어지는 선, 크게 벌어지는 선.
    let shapes: [(f64, f64); 3] = [(20.0, 0.0), (20.0, 0.03), (30.0, 0.2)];
    for (n, period) in cases {
        for (gap, tilt) in shapes {
            for phase in 0..period {
                let label =
                    format!("n={n} 주기 {period} 위상 {phase} 다른 선 (+{gap}, 기울기 +{tilt})");
                let (a, b) = (300.0, 0.01);
                let mut is_outlier = vec![false; n];
                let pts: Vec<Pt> = (0..n)
                    .map(|i| {
                        let x = i as f64;
                        if i % period == phase {
                            is_outlier[i] = true;
                            Pt::new(x, a + gap + (b + tilt) * x)
                        } else {
                            // 정상 점은 직선에서 +-0.25로 번갈아 흔들린다.
                            let wobble = if (i / 5) % 2 == 0 { 0.25 } else { -0.25 };
                            Pt::new(x, a + b * x + wobble)
                        }
                    })
                    .collect();
                let n_out = is_outlier.iter().filter(|&&o| o).count();
                assert!(
                    n_out > 0 && n_out * 5 <= n + 4,
                    "{label}: 이상점은 20% 이하여야 합니다({n_out}/{n})"
                );
                let fit =
                    fit_line_robust(&pts, FitAxis::YofX, &RobustFitOptions::default()).unwrap();
                assert!(
                    (fit.intercept - a).abs() < 0.2,
                    "{label}: 절편 {} (쓴 점 {}개)",
                    fit.intercept,
                    fit.n_used
                );
                assert!(
                    (fit.slope - b).abs() < 0.2 / n as f64,
                    "{label}: 기울기 {}",
                    fit.slope
                );
                assert_eq!(fit.n_used, n - n_out, "{label}");
                for i in 0..n {
                    assert_eq!(fit.used[i], !is_outlier[i], "{label}: 점 {i}");
                }
                assert!(fit.converged, "{label}");
            }
        }
    }
}

#[test]
fn periodic_outliers_plus_a_block_at_one_end() {
    // 주기적인 이상점(다른 선 위, 5~10%)과 한쪽 끝에 뭉친 이상점(10~15%)이 함께 있는 경우(합쳐서 20% 이하).
    // 처음 어림의 표본을 늘 같은 간격으로 뽑으면 주기적인 이상점만 뽑혀 엉뚱한 선에서 시작하고,
    // 거기서부터 버리며 되풀이해도 끝의 뭉치에 끌려간 채 멈춘다. 자리를 흩어 뽑아야 참 직선을 되찾는다.
    let setups: [(usize, usize, usize); 2] = [(8000, 20, 15), (4000, 10, 10)];
    let lines: [(f64, f64); 2] = [(20.0, 0.03), (30.0, 0.2)];
    let mut cases = 0;
    for (n, period, block_pct) in setups {
        for (gap, tilt) in lines {
            for block_shift in [8.0, -8.0, 25.0, -25.0] {
                for at_start in [false, true] {
                    let label = format!(
                        "n={n} 주기 {period} 뭉치 {block_pct}%({}) 이동 {block_shift} 다른 선 (+{gap}, 기울기 +{tilt})",
                        if at_start { "앞" } else { "뒤" }
                    );
                    let (a, b) = (300.0, 0.01);
                    let n_block = n * block_pct / 100;
                    let mut is_outlier = vec![false; n];
                    let pts: Vec<Pt> = (0..n)
                        .map(|i| {
                            let x = i as f64;
                            let wobble = if (i / 5) % 2 == 0 { 0.25 } else { -0.25 };
                            let in_block = if at_start {
                                i < n_block
                            } else {
                                i >= n - n_block
                            };
                            if i % period == 0 {
                                is_outlier[i] = true;
                                Pt::new(x, a + gap + (b + tilt) * x)
                            } else if in_block {
                                is_outlier[i] = true;
                                Pt::new(x, a + b * x + wobble + block_shift)
                            } else {
                                Pt::new(x, a + b * x + wobble)
                            }
                        })
                        .collect();
                    let n_out = is_outlier.iter().filter(|&&o| o).count();
                    assert!(
                        n_out * 5 <= n && n_out * 6 > n,
                        "{label}: 이상점 비율 {n_out}/{n}"
                    );
                    let fit =
                        fit_line_robust(&pts, FitAxis::YofX, &RobustFitOptions::default()).unwrap();
                    assert!(
                        (fit.intercept - a).abs() < 0.2,
                        "{label}: 절편 {} (쓴 점 {}개)",
                        fit.intercept,
                        fit.n_used
                    );
                    assert!(
                        (fit.slope - b).abs() < 0.2 / n as f64,
                        "{label}: 기울기 {}",
                        fit.slope
                    );
                    assert_eq!(fit.n_used, n - n_out, "{label}");
                    assert!(
                        fit.used.iter().zip(&is_outlier).all(|(&u, &o)| u != o),
                        "{label}"
                    );
                    assert!(fit.converged, "{label}");
                    cases += 1;
                }
            }
        }
    }
    assert_eq!(cases, 32);
}
