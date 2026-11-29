//! 이상한 입력(NaN, 무한대, 0, 비정규 수, f64의 양 끝)을 넣어도 panic하지 않고 `Ok`나 `Err`를
//! 돌려주는지, `Ok`로 돌려준 값이 기본 성질(확률은 0~1, 하한 <= 상한 등)을 지키는지 본다.
//!
//! 난수는 고정 시드라 돌릴 때마다 같은 입력을 쓴다.

use pg_stats::{
    Bounds, ManualVerdict, StatsError, auto_bin_edges, bin_counts, format_sig,
    freedman_diaconis_bins, histogram, inc_beta, inc_beta_upper, intercept_ratios, jackknife,
    jackknife_diff, jackknife_sums, ln_beta, ln_gamma, manual_compare, mean_ci, median, norm_cdf,
    norm_quantile, norm_sf, percentile, ratio_jackknife, round_sig, summarize, t_cdf, t_critical,
    t_quantile, t_sf, welch_diff,
};

/// 시험에 쓰는 까다로운 값들.
const SPECIALS: [f64; 34] = [
    0.0,
    -0.0,
    1.0,
    -1.0,
    0.5,
    2.0,
    0.025,
    0.1,
    0.95,
    0.975,
    4.0,
    10.0,
    37.0,
    -37.0,
    100.0,
    1e6,
    1e25,
    1e26,
    1e-300,
    -1e-300,
    1e300,
    -1e300,
    5e-324,
    -5e-324,
    f64::MIN_POSITIVE,
    f64::EPSILON,
    0.999_999_999_999_999_9,
    1.000_000_000_000_000_2,
    f64::MAX,
    f64::MIN,
    f64::NAN,
    f64::INFINITY,
    f64::NEG_INFINITY,
    -0.5,
];

/// 고정 시드 난수(xorshift64*).
struct Rng(u64);

impl Rng {
    fn next_u64(&mut self) -> u64 {
        self.0 ^= self.0 >> 12;
        self.0 ^= self.0 << 25;
        self.0 ^= self.0 >> 27;
        self.0.wrapping_mul(0x2545_f491_4f6c_dd1d)
    }

    fn below(&mut self, n: usize) -> usize {
        (self.next_u64() % n.max(1) as u64) as usize
    }

    fn uniform(&mut self) -> f64 {
        (self.next_u64() >> 11) as f64 / (1u64 << 53) as f64
    }

    /// 까다로운 값 하나.
    fn special(&mut self) -> f64 {
        SPECIALS[self.below(SPECIALS.len())]
    }

    /// 유한한 값: 평범한 값, 아주 큰 값, 아주 작은 값을 섞는다.
    fn finite(&mut self) -> f64 {
        let sign = if self.below(4) == 0 { -1.0 } else { 1.0 };
        let scale = [
            1.0, 1.0, 1.0, 1e-3, 1e3, 1e150, 1e-150, 1e300, 1e-300, 1e-320,
        ][self.below(10)];
        sign * scale * (0.5 + self.uniform())
    }

    /// 길이 0~`max_len`의 목록. `bad`가 참이면 가끔 NaN·무한대 같은 값을 섞는다.
    fn list(&mut self, max_len: usize, bad: bool) -> Vec<f64> {
        let n = self.below(max_len + 1);
        let same = self.below(5) == 0;
        let first = self.finite();
        (0..n)
            .map(|_| {
                if bad && self.below(12) == 0 {
                    self.special()
                } else if same {
                    first
                } else {
                    self.finite()
                }
            })
            .collect()
    }
}

fn is_prob(p: f64) -> bool {
    (0.0..=1.0).contains(&p)
}

#[test]
fn distribution_functions_never_panic() {
    for &a in &SPECIALS {
        if let Ok(v) = ln_gamma(a) {
            assert!(v.is_finite(), "ln_gamma({a:e}) = {v:e}");
        }
        for f in [norm_cdf, norm_sf] {
            if let Ok(p) = f(a) {
                assert!(is_prob(p), "정규 확률({a:e}) = {p:e}");
            }
        }
        if let Ok(z) = norm_quantile(a) {
            assert!(z.is_finite(), "norm_quantile({a:e}) = {z:e}");
        }
        for &b in &SPECIALS {
            if let Ok(v) = ln_beta(a, b) {
                assert!(v.is_finite(), "ln_beta({a:e}, {b:e}) = {v:e}");
            }
            for f in [t_cdf, t_sf] {
                if let Ok(p) = f(a, b) {
                    assert!(is_prob(p), "t 확률({a:e}, 자유도 {b:e}) = {p:e}");
                }
            }
            for f in [t_quantile, t_critical] {
                if let Ok(t) = f(a, b) {
                    assert!(t.is_finite(), "t 분위수({a:e}, 자유도 {b:e}) = {t:e}");
                }
            }
        }
    }
    // 올바른 범위의 확률과 자유도(0.001 이상)면 분위수는 값을 내거나(유한) 넘침 오류를 낸다.
    for &p in &[
        5e-324,
        1e-300,
        1e-10,
        0.025,
        0.3,
        0.5,
        0.7,
        0.975,
        0.999_999_999_999_999_9,
    ] {
        for &df in &[
            1e-3,
            0.01,
            0.5,
            1.0,
            4.0,
            1e6,
            1e25,
            1e26,
            f64::MAX,
            f64::INFINITY,
        ] {
            match t_quantile(p, df) {
                Ok(t) => assert!(t.is_finite(), "p={p:e} 자유도={df:e}"),
                Err(e) => assert!(
                    matches!(e, StatsError::Overflow { .. }),
                    "p={p:e} 자유도={df:e}: {e}"
                ),
            }
        }
        // 그보다 작은 자유도는 매개변수 오류다.
        for &df in &[5e-324, 1e-300, 9.9e-4] {
            assert!(
                matches!(
                    t_quantile(p, df),
                    Err(StatsError::InvalidParam { name: "df", .. })
                ),
                "자유도={df:e}"
            );
        }
    }
}

#[test]
fn incomplete_beta_never_panics() {
    let params = [
        0.0,
        5e-324,
        1e-300,
        1e-5,
        0.5,
        1.0,
        2.5,
        30.0,
        1e4,
        1e15,
        1e300,
        f64::MAX,
        f64::NAN,
        -1.0,
    ];
    let xs = [
        0.0,
        5e-324,
        1e-300,
        1e-3,
        0.5,
        0.999,
        0.999_999_999_999_999_9,
        1.0,
        1.5,
        -0.1,
        f64::NAN,
    ];
    for &a in &params {
        for &b in &params {
            for &x in &xs {
                match (inc_beta(a, b, x), inc_beta_upper(a, b, x)) {
                    (Ok(p), Ok(q)) => {
                        assert!(
                            is_prob(p) && is_prob(q),
                            "a={a:e} b={b:e} x={x:e}: {p:e}, {q:e}"
                        );
                        assert!(
                            (p + q - 1.0).abs() <= 1e-15,
                            "a={a:e} b={b:e} x={x:e}: 합 {:e}",
                            p + q
                        );
                    }
                    (Err(_), Err(_)) => {}
                    other => panic!("a={a:e} b={b:e} x={x:e}: 한쪽만 실패 {other:?}"),
                }
            }
        }
    }
}

#[test]
fn interval_functions_never_panic() {
    let mut rng = Rng(0x1234_5678_9abc_def1);
    for round in 0..4000 {
        let bad = round % 3 == 0;
        let a = rng.list(9, bad);
        let b = rng.list(9, bad);
        let conf = if rng.below(6) == 0 {
            rng.special()
        } else {
            [0.8, 0.9, 0.95, 0.99][rng.below(4)]
        };

        if let Ok(r) = mean_ci(&a, conf) {
            assert_eq!(r.n, a.len());
            assert_eq!(r.mean.is_some(), !a.is_empty());
            assert_eq!(r.ci.is_some(), a.len() >= 2);
            if let (Some(mean), Some(ci)) = (r.mean, &r.ci) {
                assert!(ci.lower <= mean && mean <= ci.upper, "{a:?}: {ci:?}");
                assert!(
                    ci.sd >= 0.0 && ci.se >= 0.0 && ci.half_width >= 0.0 && ci.t >= 0.0,
                    "{ci:?}"
                );
                assert!(ci.lower.is_finite() && ci.upper.is_finite(), "{ci:?}");
            }
        }
        if let Ok(r) = welch_diff(&a, &b, conf) {
            assert_eq!(r.diff.is_some(), !a.is_empty() && !b.is_empty());
            assert_eq!(r.ci.is_some(), a.len() >= 2 && b.len() >= 2);
            if let (Some(diff), Some(ci)) = (r.diff, &r.ci) {
                assert!(ci.lower <= diff && diff <= ci.upper, "{a:?} {b:?}: {ci:?}");
                assert!(ci.lower.is_finite() && ci.upper.is_finite(), "{ci:?}");
                assert_eq!(ci.df.is_some(), ci.t.is_some());
            }
        }
        if let Ok(r) = manual_compare(&a, &b) {
            let enough = a.len() >= 2 && b.len() >= 2;
            assert_eq!(
                r.verdict == ManualVerdict::Undetermined,
                !enough,
                "{a:?} {b:?}"
            );
            assert_eq!(r.ci.is_some(), enough);
        }
        if let Ok(ratios) = intercept_ratios(&a, &b) {
            assert_eq!(ratios.len(), a.len());
            assert!(
                ratios.iter().all(|r| r.is_finite() && *r > 0.0),
                "{ratios:?}"
            );
        }
    }
}

#[test]
fn jackknife_functions_never_panic() {
    let mut rng = Rng(0x0fed_cba9_8765_4321);
    let bounds = [
        None,
        Some(Bounds::UNIT),
        Some(Bounds::UNIT_DIFF),
        Some(Bounds::NON_NEGATIVE),
    ];
    let mut previous = None;
    for round in 0..3000 {
        let bad = round % 3 == 0;
        let n = rng.below(10);
        let pairs: Vec<(f64, f64)> = (0..n)
            .map(|_| {
                if bad && rng.below(8) == 0 {
                    (rng.special(), rng.special())
                } else if rng.below(10) == 0 {
                    (0.0, 0.0)
                } else {
                    let den = rng.finite().abs();
                    (den * rng.uniform(), den)
                }
            })
            .collect();
        let conf = if rng.below(8) == 0 {
            rng.special()
        } else {
            0.95
        };
        let b = if rng.below(10) == 0 {
            Some(Bounds {
                lo: rng.special(),
                hi: rng.special(),
            })
        } else {
            bounds[rng.below(bounds.len())]
        };
        if let Ok(r) = ratio_jackknife(&pairs, conf, b) {
            assert_eq!(r.n + r.n_skipped, pairs.len());
            assert_eq!(r.estimate.is_some(), r.n > 0);
            if let Some(ci) = &r.ci {
                assert!(r.n >= 3);
                assert!(
                    ci.lower <= ci.upper && ci.se >= 0.0 && ci.half_width >= 0.0,
                    "{pairs:?}: {ci:?}"
                );
                assert!(!ci.lower.is_nan() && !ci.upper.is_nan(), "{ci:?}");
            }
            if let Some(prev) = &previous
                && let Ok(d) = jackknife_diff(prev, &r, conf, b)
                && let Some(ci) = &d.ci
            {
                assert!(ci.lower <= ci.upper, "{ci:?}");
            }
            previous = Some(r);
        }

        // 일반형: 함수가 이상한 값을 돌려줘도 panic하지 않는다.
        let units: Vec<[f64; 3]> = (0..n)
            .map(|_| {
                let v = if bad && rng.below(10) == 0 {
                    rng.special()
                } else {
                    rng.finite()
                };
                [v, rng.finite().abs(), rng.uniform()]
            })
            .collect();
        let _ = jackknife_sums(&units, conf, b, |s| {
            if s[1] > 0.0 { Some(s[0] / s[1]) } else { None }
        });
        let mode = rng.below(4);
        let _ = jackknife(n, conf, b, |idx| match mode {
            0 => None,
            1 => Some(f64::NAN),
            2 => Some(idx.len() as f64),
            _ => idx.iter().map(|&i| units[i][2]).reduce(f64::max),
        });
    }
    // die 수가 상한을 넘으면 함수를 부르지 않고 바로 오류를 낸다.
    let mut calls = 0;
    assert!(
        jackknife(usize::MAX, 0.95, None, |_| {
            calls += 1;
            Some(0.0)
        })
        .is_err()
    );
    assert_eq!(calls, 0);
}

#[test]
fn summary_and_histogram_never_panic() {
    let mut rng = Rng(0x5555_aaaa_3333_cccc);
    for round in 0..3000 {
        let bad = round % 3 == 0;
        let values = rng.list(40, bad);
        let p = if rng.below(4) == 0 {
            rng.special()
        } else {
            100.0 * rng.uniform()
        };
        if let Ok(Some(v)) = percentile(&values, p) {
            assert!(v.is_finite(), "{values:?} p={p:e}");
        }
        let _ = median(&values);
        if let Ok(s) = summarize(&values) {
            assert_eq!(s.n, values.len());
            if let (Some(min), Some(q1), Some(med), Some(q3), Some(max)) =
                (s.min, s.q1, s.median, s.q3, s.max)
            {
                assert!(
                    min <= q1 && q1 <= med && med <= q3 && q3 <= max,
                    "{values:?}: {s:?}"
                );
            }
        }
        let _ = freedman_diaconis_bins(&values);
        match (auto_bin_edges(&values), histogram(&values)) {
            (Ok(edges), Ok(h)) => {
                assert_eq!(edges, h.edges);
                assert_eq!(h.total(), values.len() as u64, "{values:?}: {h:?}");
                assert_eq!((h.below, h.above), (0, 0));
                assert!(edges.windows(2).all(|w| w[0] < w[1]), "{edges:?}");
                assert!(edges.iter().all(|e| e.is_finite()), "{edges:?}");
                assert_eq!(edges.is_empty(), values.is_empty());
                assert!(h.bins() <= 40, "{values:?}: 구간 {}개", h.bins());
            }
            (Err(_), Err(_)) => assert!(values.iter().any(|v| !v.is_finite())),
            other => panic!("{values:?}: 한쪽만 실패 {other:?}"),
        }
        // 아무 경계나 줘도 panic하지 않는다.
        let edges = rng.list(6, true);
        if let Ok(h) = bin_counts(&values, &edges) {
            assert_eq!(h.total() + h.below + h.above, values.len() as u64);
        }
    }
}

#[test]
fn rounding_never_panics() {
    let mut rng = Rng(0x0bad_5eed_0bad_5eed);
    let digit_choices = [0, 1, 2, 3, 15, 16, 17, 18, 1000, u32::MAX];
    let mut xs: Vec<f64> = SPECIALS.to_vec();
    xs.extend((0..2000).map(|_| rng.finite()));
    for &x in &xs {
        for &digits in &digit_choices {
            let rounded = round_sig(x, digits);
            let text = format_sig(x, digits);
            let valid = x.is_finite() && (1..=17).contains(&digits);
            assert_eq!(text.is_ok(), valid, "format_sig({x:e}, {digits})");
            if !valid {
                assert!(rounded.is_err(), "round_sig({x:e}, {digits})");
                continue;
            }
            let text = text.unwrap();
            assert!(text.len() <= 40, "format_sig({x:e}, {digits}) = {text}");
            match rounded {
                // 글자로 만든 값을 다시 읽으면 반올림한 값이다.
                Ok(r) => assert_eq!(
                    text.parse::<f64>().unwrap(),
                    r,
                    "x={x:e} digits={digits} text={text}"
                ),
                Err(e) => assert!(
                    matches!(e, StatsError::Overflow { .. }),
                    "x={x:e} digits={digits}: {e}"
                ),
            }
        }
    }
}
