//! tools/gen_stats_reference.py가 scipy·numpy·고정밀(decimal 80자리, 분수) 계산으로 만든 기준값과 견준다.
//!
//! 기준값은 tests/fixtures/reference_values.rs에 있다(스크립트가 만든 파일이라 손으로 고치지 않는다).
//! 표마다 잰 가장 큰 차이는 아래처럼 돌리면 볼 수 있다.
//!
//! ```text
//! cargo test -p pg_stats --test reference -- --nocapture
//! ```
//!
//! 허용 한계는 이 PC에서 잰 값의 몇 배로 잡았다. `ln`·`exp`는 C 런타임 것을 쓰므로 CPU에 따라
//! 마지막 자리가 다를 수 있어 여유를 뒀다.

#[allow(
    dead_code,
    clippy::approx_constant,
    clippy::excessive_precision,
    clippy::unreadable_literal
)]
mod refdata {
    include!("fixtures/reference_values.rs");
}

use pg_stats::{
    Bounds, ManualVerdict, auto_bin_edges, bin_counts, format_sig, freedman_diaconis_bins,
    histogram, inc_beta, inc_beta_upper, jackknife, jackknife_diff, jackknife_sums, ln_beta,
    ln_gamma, manual_compare, mean_ci, median, norm_cdf, norm_quantile, norm_sf, percentile,
    ratio_jackknife, round_sig, summarize, t_cdf, t_critical, t_quantile, t_sf, welch_diff,
};
use refdata::{
    AUTO_HIST_CASES, COUNT_CASES, GPD_CASES, INC_BETA_HP, JACK_DIFF_CASES, LN_BETA_HP, LN_GAMMA_HP,
    MANUAL_CASES, MEAN_CI_CASES, NORM_ISF_HP, NORM_PPF, NORM_SF_HP, PERCENTILE_PS, RATIO_CASES,
    ROUND_CASES, SUMMARY_CASES, T_CRIT, T_ISF_HP, T_ISF_SMALL_DF_HP, T_ISF_SMALL_DF_OVERFLOW,
    T_PPF, T_SF_HP, WELCH_CASES,
};

/// 상대 차이. 기준이 0이면 절대 차이.
fn rel(got: f64, want: f64) -> f64 {
    if got == want {
        0.0
    } else if want == 0.0 {
        got.abs()
    } else {
        ((got - want) / want).abs()
    }
}

/// `scale`에 대한 차이(구간의 끝처럼 0 근처일 수 있는 값에 쓴다). `scale`이 0이면 절대 차이.
fn rel_to(got: f64, want: f64, scale: f64) -> f64 {
    let d = (got - want).abs();
    if d == 0.0 || scale == 0.0 {
        d
    } else {
        d / scale.abs()
    }
}

/// 값이 1보다 크면 상대 차이, 작으면 절대 차이.
fn mixed(got: f64, want: f64) -> f64 {
    (got - want).abs() / want.abs().max(1.0)
}

/// 표 하나에서 가장 큰 차이와 그 위치를 기억한다.
struct Worst {
    what: &'static str,
    value: f64,
    at: String,
    count: usize,
}

impl Worst {
    fn new(what: &'static str) -> Self {
        Worst {
            what,
            value: 0.0,
            at: String::from("모두 일치"),
            count: 0,
        }
    }

    /// 차이 하나를 본다. NaN은 가장 나쁜 값으로 친다.
    fn see(&mut self, diff: f64, at: impl FnOnce() -> String) {
        self.count += 1;
        let d = if diff.is_nan() { f64::INFINITY } else { diff };
        if d > self.value {
            self.value = d;
            self.at = at();
        }
    }

    /// 잰 값을 출력하고 허용 한계 안인지 확인한다.
    fn finish(self, limit: f64) {
        println!(
            "{}: {}개, 최대 차이 {:.2e} ({}), 허용 {:.0e}",
            self.what, self.count, self.value, self.at, limit
        );
        assert!(self.count > 0, "{}: 견준 값이 없다", self.what);
        assert!(
            self.value <= limit,
            "{}: 최대 차이 {:e}가 허용 {:e}를 넘었다 ({})",
            self.what,
            self.value,
            limit,
            self.at
        );
    }
}

/// 두 `Option<f64>`가 같은 꼴이면 차이를, 아니면 무한대를 돌려준다.
fn rel_opt(got: Option<f64>, want: Option<f64>) -> f64 {
    match (got, want) {
        (Some(g), Some(w)) => rel(g, w),
        (None, None) => 0.0,
        _ => f64::INFINITY,
    }
}

// ---------------------------------------------------------------- t 분포

#[test]
fn t_quantile_matches_scipy() {
    // 요구 정확도는 scipy.stats.t.ppf와 상대 오차 1e-9 이내(자유도 1~1e6)다. 훨씬 좁게 확인한다.
    let mut all = Worst::new("t_quantile vs scipy.stats.t.ppf (전체)");
    let mut main = Worst::new("t_quantile vs scipy.stats.t.ppf (p = 0.9, 0.95, 0.975, 0.995)");
    let (mut df_min, mut df_max) = (f64::INFINITY, 0.0_f64);
    for &(p, df, want) in T_PPF {
        let got = t_quantile(p, df).unwrap();
        let d = rel(got, want);
        all.see(d, || format!("p={p}, 자유도={df}"));
        if [0.9, 0.95, 0.975, 0.995].contains(&p) {
            main.see(d, || format!("p={p}, 자유도={df}"));
        }
        df_min = df_min.min(df);
        df_max = df_max.max(df);
    }
    assert_eq!((df_min, df_max), (1.0, 1e6));
    main.finish(1e-13);
    all.finish(1e-13);
}

#[test]
fn t_critical_matches_scipy() {
    let mut w = Worst::new("t_critical vs scipy.stats.t.isf");
    for &(conf, df, want) in T_CRIT {
        w.see(rel(t_critical(conf, df).unwrap(), want), || {
            format!("신뢰수준={conf}, 자유도={df}")
        });
    }
    w.finish(1e-13);
}

#[test]
fn t_quantile_matches_high_precision() {
    // scipy가 부정확한 p ≈ 0.5 근처와 먼 꼬리까지 고정밀 기준으로 확인한다.
    let mut usual = Worst::new("t_quantile vs 고정밀 (q >= 1e-10)");
    let mut far = Worst::new("t_quantile vs 고정밀 (q < 1e-10)");
    for &(q, df, want) in T_ISF_HP {
        let got = -t_quantile(q, df).unwrap();
        let at = || format!("q={q:e}, 자유도={df}");
        if q >= 1e-10 {
            usual.see(rel(got, want), at)
        } else {
            far.see(rel(got, want), at)
        }
    }
    usual.finish(1e-13);
    // 꼬리 확률이 아주 작으면 exp(ln …) 계산의 오차가 |ln q|에 비례해 늘어난다.
    far.finish(2e-13);
}

#[test]
fn t_quantile_small_df_matches_high_precision() {
    // 자유도가 1보다 작으면 분위수가 확률에 아주 민감해서(t ∝ q^(-1/ν)) 상대 오차가 1/자유도에 비례해 는다.
    // 그래서 "상대 오차 × 자유도"로 본다.
    let mut scaled = Worst::new("t_quantile vs 고정밀 (자유도 0.001~0.75, 상대 차이 × 자유도)");
    let mut plain = Worst::new("t_quantile vs 고정밀 (자유도 0.001~0.75, 상대 차이)");
    let mut crit = Worst::new("t_critical vs 고정밀 (자유도 0.001~0.75, 상대 차이 × 자유도)");
    let (mut df_min, mut df_max) = (f64::INFINITY, 0.0_f64);
    for &(q, df, want) in T_ISF_SMALL_DF_HP {
        let got = -t_quantile(q, df).unwrap();
        let d = rel(got, want);
        let at = || format!("q={q:e}, 자유도={df}, t={want:e}");
        scaled.see(d * df, at);
        plain.see(d, at);
        // 양쪽 임계값: 신뢰수준 1 - 2q가 반올림 없이 만들어지는 q만 본다(가운데 가지와 꼬리 가지 둘 다 지난다).
        let conf = 1.0 - 2.0 * q;
        let exact = if conf <= 0.5 {
            0.5 * conf == 0.5 - q
        } else {
            0.5 * (1.0 - conf) == q
        };
        if exact {
            crit.see(rel(t_critical(conf, df).unwrap(), want) * df, at);
        }
        df_min = df_min.min(df);
        df_max = df_max.max(df);
    }
    assert_eq!((df_min, df_max), (0.001, 0.75));
    scaled.finish(5e-14);
    plain.finish(5e-11);
    crit.finish(5e-14);

    // 답이 f64 범위를 넘는 경우는 틀린 값이 아니라 넘침 오류여야 한다.
    assert!(!T_ISF_SMALL_DF_OVERFLOW.is_empty());
    for &(q, df) in T_ISF_SMALL_DF_OVERFLOW {
        let r = t_quantile(q, df);
        assert!(
            matches!(r, Err(pg_stats::StatsError::Overflow { .. })),
            "q={q:e}, 자유도={df}: {r:?}"
        );
    }
}

#[test]
fn t_tail_matches_high_precision() {
    let mut usual = Worst::new("t_sf, t_cdf vs 고정밀 (꼬리 확률 >= 1e-30)");
    let mut far = Worst::new("t_sf, t_cdf vs 고정밀 (꼬리 확률 < 1e-30)");
    let mut upper = Worst::new("t_cdf(t), t_sf(-t) vs 고정밀 (절대 차이)");
    for &(t, df, tail, central) in T_SF_HP {
        let sf = t_sf(t, df).unwrap();
        let cdf_neg = t_cdf(-t, df).unwrap();
        assert_eq!(
            sf.to_bits(),
            cdf_neg.to_bits(),
            "t={t}, 자유도={df}: 대칭이 깨졌다"
        );
        let at = || format!("t={t}, 자유도={df}, 꼬리={tail:e}");
        if tail < 1e-300 {
            // f64로 나타낼 수 없거나 비정규 수인 꼬리: 0에 가깝기만 하면 된다.
            assert!(sf <= 2e-300, "{}", at());
        } else if tail >= 1e-30 {
            usual.see(rel(sf, tail), at);
        } else {
            far.see(rel(sf, tail), at);
        }
        let want_upper = 0.5 + central;
        upper.see((t_cdf(t, df).unwrap() - want_upper).abs(), || {
            format!("t={t}, 자유도={df}")
        });
        upper.see((t_sf(-t, df).unwrap() - want_upper).abs(), || {
            format!("t={t}, 자유도={df}")
        });
    }
    usual.finish(1e-13);
    // 꼬리 확률이 아주 작으면 exp(ln …) 계산의 오차가 |ln p|에 비례해 늘어난다.
    far.finish(3e-13);
    // 1에 가까운 쪽은 1에서 뺀 값이라 절대 오차가 작은 쪽 꼬리의 절대 오차와 같다.
    upper.finish(2e-14);
}

// ---------------------------------------------------------------- 정규분포

#[test]
fn normal_quantile_matches_references() {
    let mut hp = Worst::new("norm_quantile vs 고정밀");
    for &(q, want) in NORM_ISF_HP {
        hp.see(rel(-norm_quantile(q).unwrap(), want), || format!("q={q}"));
    }
    hp.finish(2e-15);

    let mut sp = Worst::new("norm_quantile vs scipy.special.ndtri");
    for &(p, want) in NORM_PPF {
        sp.see(rel(norm_quantile(p).unwrap(), want), || format!("p={p}"));
    }
    sp.finish(2e-15);
}

#[test]
fn normal_tail_matches_high_precision() {
    let mut tail = Worst::new("norm_sf, norm_cdf vs 고정밀");
    let mut upper = Worst::new("norm_cdf(z), norm_sf(-z) vs 고정밀 (절대 차이)");
    for &(z, want) in NORM_SF_HP {
        let sf = norm_sf(z).unwrap();
        assert_eq!(
            sf.to_bits(),
            norm_cdf(-z).unwrap().to_bits(),
            "z={z}: 대칭이 깨졌다"
        );
        tail.see(rel(sf, want), || format!("z={z}"));
        upper.see((norm_cdf(z).unwrap() - (1.0 - want)).abs(), || {
            format!("z={z}")
        });
        upper.see((norm_sf(-z).unwrap() - (1.0 - want)).abs(), || {
            format!("z={z}")
        });
    }
    tail.finish(2e-14);
    upper.finish(1e-15);
}

// ---------------------------------------------------------------- 특수 함수

#[test]
fn incomplete_beta_matches_high_precision() {
    // 평균에서 먼 쪽 꼬리(직접 계산하는 쪽)는 상대 오차를, 반대쪽(1에서 뺀 값)은 절대 오차를 본다.
    let mut direct = Worst::new("inc_beta 직접 계산한 쪽 vs 고정밀 (상대)");
    let mut other = Worst::new("inc_beta 1에서 뺀 쪽 vs 고정밀 (절대)");
    for &(a, b, x, p, q) in INC_BETA_HP {
        let got_p = inc_beta(a, b, x).unwrap();
        let got_q = inc_beta_upper(a, b, x).unwrap();
        let at = || format!("a={a}, b={b}, x={x}");
        let p_is_direct = a * (1.0 - x) - b * x >= 0.0;
        let (got_d, want_d, got_o, want_o) = if p_is_direct {
            (got_p, p, got_q, q)
        } else {
            (got_q, q, got_p, p)
        };
        if want_d < 1e-290 {
            assert!(got_d <= 2e-290, "{}", at());
        } else {
            direct.see(rel(got_d, want_d), at);
        }
        other.see((got_o - want_o).abs(), at);
        assert!(
            (0.0..=1.0).contains(&got_p) && (0.0..=1.0).contains(&got_q),
            "{}",
            at()
        );
    }
    direct.finish(5e-13);
    // 1에서 뺀 쪽의 절대 오차는 직접 계산한 쪽의 절대 오차와 같다.
    other.finish(5e-14);
}

#[test]
fn log_gamma_and_log_beta_match_high_precision() {
    let mut g = Worst::new("ln_gamma vs 고정밀 (값이 1보다 크면 상대)");
    for &(x, want) in LN_GAMMA_HP {
        g.see(mixed(ln_gamma(x).unwrap(), want), || format!("x={x}"));
    }
    g.finish(2e-14);

    let mut b = Worst::new("ln_beta vs 고정밀 (값이 1보다 크면 상대)");
    for &(a, bb, want) in LN_BETA_HP {
        b.see(mixed(ln_beta(a, bb).unwrap(), want), || {
            format!("a={a}, b={bb}")
        });
        assert_eq!(
            ln_beta(a, bb).unwrap().to_bits(),
            ln_beta(bb, a).unwrap().to_bits(),
            "a={a}, b={bb}"
        );
    }
    b.finish(2e-14);
}

// ---------------------------------------------------------------- 평균의 신뢰구간, Welch

#[test]
fn mean_ci_matches_reference() {
    let mut w = Worst::new("mean_ci vs 분수 계산 + scipy t");
    for c in MEAN_CI_CASES {
        let got = mean_ci(c.values, c.conf).unwrap();
        assert_eq!(got.n, c.values.len(), "{}", c.name);
        assert_eq!(got.conf, c.conf, "{}", c.name);
        let mean = got.mean.expect("평균");
        let ci = got.ci.as_ref().expect("신뢰구간");
        let scale = c.mean.abs() + c.half_width;
        assert_eq!(ci.df, c.df, "{}", c.name);
        w.see(rel(mean, c.mean), || format!("{} 평균", c.name));
        w.see(rel(ci.sd, c.sd), || format!("{} 표준편차", c.name));
        w.see(rel(ci.se, c.se), || format!("{} 표준오차", c.name));
        w.see(rel(ci.t, c.t), || format!("{} t", c.name));
        w.see(rel(ci.half_width, c.half_width), || {
            format!("{} 반폭", c.name)
        });
        w.see(rel_to(ci.lower, c.lower, scale), || {
            format!("{} 하한", c.name)
        });
        w.see(rel_to(ci.upper, c.upper, scale), || {
            format!("{} 상한", c.name)
        });
        w.see(rel_opt(ci.rel_precision, c.rel_precision), || {
            format!("{} 상대 정확도", c.name)
        });
        // 값의 순서를 바꿔도 결과는 비트까지 같다.
        let mut reversed = c.values.to_vec();
        reversed.reverse();
        assert_eq!(mean_ci(&reversed, c.conf).unwrap(), got, "{}", c.name);
    }
    w.finish(1e-13);
}

#[test]
fn welch_diff_matches_reference_and_scipy() {
    let mut w = Worst::new("welch_diff vs 분수 계산 + scipy t");
    let mut sp = Worst::new("welch_diff vs scipy.stats.ttest_ind");
    for c in WELCH_CASES {
        let got = welch_diff(c.reference, c.condition, c.conf).unwrap();
        assert_eq!(
            (got.n_ref, got.n_cond),
            (c.reference.len(), c.condition.len()),
            "{}",
            c.name
        );
        let ci = got.ci.as_ref().expect("신뢰구간");
        let diff = got.diff.expect("차이");
        let scale = c.diff.abs() + c.half_width;
        w.see(rel(got.mean_ref.unwrap(), c.mean_ref), || {
            format!("{} 기준 평균", c.name)
        });
        w.see(rel(got.mean_cond.unwrap(), c.mean_cond), || {
            format!("{} 조건 평균", c.name)
        });
        w.see(rel_to(diff, c.diff, scale), || format!("{} 차이", c.name));
        w.see(rel_opt(got.rel_change, c.rel_change), || {
            format!("{} 변화율", c.name)
        });
        w.see(rel(ci.se, c.se), || format!("{} 표준오차", c.name));
        w.see(rel_opt(ci.df, c.df), || format!("{} 자유도", c.name));
        w.see(rel_opt(ci.t, c.t), || format!("{} t", c.name));
        w.see(rel(ci.half_width, c.half_width), || {
            format!("{} 반폭", c.name)
        });
        w.see(rel_to(ci.lower, c.lower, scale), || {
            format!("{} 하한", c.name)
        });
        w.see(rel_to(ci.upper, c.upper, scale), || {
            format!("{} 상한", c.name)
        });
        assert!(!ci.clipped, "{}", c.name);
        if let Some((df, lower, upper)) = c.scipy {
            sp.see(rel_opt(ci.df, Some(df)), || format!("{} 자유도", c.name));
            sp.see(rel_to(ci.lower, lower, scale), || {
                format!("{} 하한", c.name)
            });
            sp.see(rel_to(ci.upper, upper, scale), || {
                format!("{} 상한", c.name)
            });
        }
        // 조건 안에서 순서를 바꿔도 결과는 같다.
        let mut r = c.reference.to_vec();
        r.reverse();
        let mut d = c.condition.to_vec();
        d.reverse();
        assert_eq!(welch_diff(&r, &d, c.conf).unwrap(), got, "{}", c.name);
    }
    w.finish(1e-13);
    sp.finish(1e-12);
}

// ---------------------------------------------------------------- 잭나이프

#[test]
fn ratio_jackknife_matches_reference_and_numpy() {
    let mut w = Worst::new("ratio_jackknife vs 분수 계산 + scipy t");
    let mut np = Worst::new("ratio_jackknife vs numpy 직접 계산");
    for c in RATIO_CASES {
        let got = ratio_jackknife(c.pairs, c.conf, None).unwrap();
        assert_eq!(
            (got.n, got.n_skipped, got.loo_undefined),
            (c.n, c.n_skipped, 0),
            "{}",
            c.name
        );
        let est = got.estimate.expect("조건값");
        let ci = got.ci.as_ref().expect("신뢰구간");
        let scale = c.estimate.abs() + c.half_width;
        assert_eq!(ci.df, c.df, "{}", c.name);
        assert!(!ci.clipped, "{}", c.name);
        w.see(rel(est, c.estimate), || format!("{} 조건값", c.name));
        w.see(rel(ci.se, c.se), || format!("{} 표준오차", c.name));
        w.see(rel(ci.t, c.t), || format!("{} t", c.name));
        w.see(rel(ci.half_width, c.half_width), || {
            format!("{} 반폭", c.name)
        });
        w.see(rel_to(ci.lower, c.lower, scale), || {
            format!("{} 하한", c.name)
        });
        w.see(rel_to(ci.upper, c.upper, scale), || {
            format!("{} 상한", c.name)
        });
        if let Some((est_np, se_np)) = c.numpy {
            np.see(rel(est, est_np), || format!("{} 조건값", c.name));
            np.see(rel(ci.se, se_np), || format!("{} 표준오차", c.name));
        }
        // 0~1로 자르면 구간의 끝만 바뀌고 반폭과 표준오차는 그대로다.
        let cut = ratio_jackknife(c.pairs, c.conf, Some(Bounds::UNIT)).unwrap();
        let cut_ci = cut.ci.as_ref().expect("자른 신뢰구간");
        assert_eq!(cut.estimate, got.estimate, "{}", c.name);
        assert_eq!(cut_ci.lower, ci.lower.clamp(0.0, 1.0), "{}", c.name);
        assert_eq!(cut_ci.upper, ci.upper.clamp(0.0, 1.0), "{}", c.name);
        assert_eq!(
            cut_ci.clipped,
            cut_ci.lower != ci.lower || cut_ci.upper != ci.upper,
            "{}",
            c.name
        );
        assert_eq!(
            (cut_ci.half_width, cut_ci.se),
            (ci.half_width, ci.se),
            "{}",
            c.name
        );
        // die 순서를 바꿔도 결과는 비트까지 같다.
        let mut reversed = c.pairs.to_vec();
        reversed.reverse();
        assert_eq!(
            ratio_jackknife(&reversed, c.conf, None).unwrap(),
            got,
            "{}",
            c.name
        );
    }
    w.finish(1e-13);
    np.finish(1e-12);
    // 기준 자료에 실제로 잘리는 경우가 들어 있는지 확인한다.
    let clipped = RATIO_CASES
        .iter()
        .filter(|c| c.lower < 0.0 || c.upper > 1.0)
        .count();
    assert!(clipped >= 2, "잘리는 경우가 {clipped}개뿐이다");
}

/// GPD = (깊이 합 / 걸친 grain 수) / max(위 ECD 합 / 위 grain 수, 아래 ECD 합 / 아래 grain 수).
fn gpd_from_sums(s: &[f64; 6]) -> Option<f64> {
    if s[1] == 0.0 || s[3] == 0.0 || s[5] == 0.0 {
        return None;
    }
    Some((s[0] / s[1]) / (s[2] / s[3]).max(s[4] / s[5]))
}

#[test]
fn general_jackknife_matches_gpd_reference() {
    let mut w = Worst::new("jackknife, jackknife_sums (GPD) vs 분수 계산 + scipy t");
    let mut np = Worst::new("jackknife, jackknife_sums (GPD) vs numpy 직접 계산");
    let mut undefined_cases = 0;
    for c in GPD_CASES {
        let units = c.units;
        let general = jackknife(units.len(), c.conf, None, |idx| {
            let mut s = [0.0_f64; 6];
            for &i in idx {
                for (slot, v) in s.iter_mut().zip(&units[i]) {
                    *slot += v;
                }
            }
            gpd_from_sums(&s)
        })
        .unwrap();
        let by_sums = jackknife_sums(units, c.conf, None, gpd_from_sums).unwrap();
        for (label, got) in [("jackknife", &general), ("jackknife_sums", &by_sums)] {
            assert_eq!(got.n, units.len(), "{} {label}", c.name);
            assert_eq!(got.loo_undefined, c.loo_undefined, "{} {label}", c.name);
            let est = got.estimate.expect("조건값");
            w.see(rel(est, c.estimate), || {
                format!("{} {label} 조건값", c.name)
            });
            match (&got.ci, c.ci) {
                (Some(ci), Some((se, t, half_width, lower, upper))) => {
                    let scale = c.estimate.abs() + half_width;
                    assert_eq!(ci.df, (units.len() - 1) as f64, "{} {label}", c.name);
                    w.see(rel(ci.se, se), || format!("{} {label} 표준오차", c.name));
                    w.see(rel(ci.t, t), || format!("{} {label} t", c.name));
                    w.see(rel(ci.half_width, half_width), || {
                        format!("{} {label} 반폭", c.name)
                    });
                    w.see(rel_to(ci.lower, lower, scale), || {
                        format!("{} {label} 하한", c.name)
                    });
                    w.see(rel_to(ci.upper, upper, scale), || {
                        format!("{} {label} 상한", c.name)
                    });
                    if let Some((est_np, se_np)) = c.numpy {
                        np.see(rel(est, est_np), || format!("{} {label} 조건값", c.name));
                        np.see(rel(ci.se, se_np), || format!("{} {label} 표준오차", c.name));
                    }
                }
                (None, None) => {}
                (got_ci, want_ci) => {
                    panic!("{} {label}: 신뢰구간 {got_ci:?}, 기준 {want_ci:?}", c.name)
                }
            }
        }
        if c.ci.is_none() {
            undefined_cases += 1;
        }
        // 0 이상으로 자르기.
        let cut = jackknife_sums(units, c.conf, Some(Bounds::NON_NEGATIVE), gpd_from_sums).unwrap();
        if let (Some(a), Some(b)) = (&by_sums.ci, &cut.ci) {
            assert_eq!(
                (b.lower, b.upper),
                (a.lower.max(0.0), a.upper.max(0.0)),
                "{}",
                c.name
            );
            assert_eq!(b.clipped, a.lower < 0.0 || a.upper < 0.0, "{}", c.name);
        }
        // die 순서를 바꿔도 jackknife_sums의 결과는 비트까지 같다.
        let mut reversed = units.to_vec();
        reversed.reverse();
        assert_eq!(
            jackknife_sums(&reversed, c.conf, None, gpd_from_sums).unwrap(),
            by_sums,
            "{}",
            c.name
        );
    }
    assert_eq!(
        undefined_cases, 1,
        "die 하나를 빼면 값을 못 내는 경우가 기준 자료에 하나 있어야 한다"
    );
    w.finish(1e-13);
    np.finish(1e-12);
}

#[test]
fn jackknife_diff_matches_reference() {
    let mut w = Worst::new("jackknife_diff vs 분수 계산 + scipy t");
    for c in JACK_DIFF_CASES {
        let (r, d) = (&RATIO_CASES[c.reference], &RATIO_CASES[c.condition]);
        let jr = ratio_jackknife(r.pairs, r.conf, None).unwrap();
        let jd = ratio_jackknife(d.pairs, d.conf, None).unwrap();
        let got = jackknife_diff(&jr, &jd, c.conf, None).unwrap();
        let diff = got.diff.expect("차이");
        let ci = got.ci.as_ref().expect("신뢰구간");
        let scale = c.diff.abs() + c.half_width;
        w.see(rel_to(diff, c.diff, scale), || format!("{} 차이", c.name));
        w.see(rel(ci.se, c.se), || format!("{} 표준오차", c.name));
        w.see(rel_opt(ci.df, c.df), || format!("{} 자유도", c.name));
        w.see(rel_opt(ci.t, c.t), || format!("{} t", c.name));
        w.see(rel(ci.half_width, c.half_width), || {
            format!("{} 반폭", c.name)
        });
        w.see(rel_to(ci.lower, c.lower, scale), || {
            format!("{} 하한", c.name)
        });
        w.see(rel_to(ci.upper, c.upper, scale), || {
            format!("{} 상한", c.name)
        });
        assert!(!ci.clipped, "{}", c.name);
        // 두 비율의 차이는 -1~1로 자른다.
        let cut = jackknife_diff(&jr, &jd, c.conf, Some(Bounds::UNIT_DIFF)).unwrap();
        let cut_ci = cut.ci.as_ref().expect("자른 신뢰구간");
        assert_eq!(cut_ci.lower, ci.lower.clamp(-1.0, 1.0), "{}", c.name);
        assert_eq!(cut_ci.upper, ci.upper.clamp(-1.0, 1.0), "{}", c.name);
        assert_eq!(
            cut_ci.clipped,
            cut_ci.lower != ci.lower || cut_ci.upper != ci.upper,
            "{}",
            c.name
        );
    }
    w.finish(1e-13);
}

// ---------------------------------------------------------------- 수동 비교

#[test]
fn manual_compare_matches_reference_and_scipy() {
    let mut w = Worst::new("manual_compare vs 분수 계산 + scipy t");
    let mut sp = Worst::new("manual_compare vs scipy.stats.ttest_ind");
    let (mut passes, mut fails) = (0, 0);
    for c in MANUAL_CASES {
        let got = manual_compare(c.ratios_a, c.ratios_b).unwrap();
        let groups = [
            (
                "A",
                &got.a,
                c.ratios_a.len(),
                c.mean_a,
                c.sd_a,
                c.cv_a,
                c.scattered_a,
            ),
            (
                "B",
                &got.b,
                c.ratios_b.len(),
                c.mean_b,
                c.sd_b,
                c.cv_b,
                c.scattered_b,
            ),
        ];
        for (label, g, n, mean, sd, cv, scattered) in groups {
            assert_eq!(g.n, n, "{} {label}", c.name);
            w.see(rel_opt(g.mean_ratio, Some(mean)), || {
                format!("{} {label} 평균 비", c.name)
            });
            w.see(rel_opt(g.sd, Some(sd)), || {
                format!("{} {label} 표준편차", c.name)
            });
            w.see(rel_opt(g.cv, Some(cv)), || {
                format!("{} {label} 변동계수", c.name)
            });
            assert_eq!(g.scattered, Some(scattered), "{} {label}", c.name);
            assert_eq!(
                g.needs_more_images(),
                scattered && n < 8,
                "{} {label}",
                c.name
            );
        }
        let ci = got.ci.as_ref().expect("신뢰구간");
        let scale = c.diff.abs() + (c.upper - c.lower) / 2.0;
        w.see(rel_to(got.diff.unwrap(), c.diff, scale), || {
            format!("{} 차", c.name)
        });
        w.see(rel(ci.se, c.se), || format!("{} 표준오차", c.name));
        w.see(rel_opt(ci.df, Some(c.df)), || format!("{} 자유도", c.name));
        w.see(rel_opt(ci.t, Some(c.t)), || format!("{} t", c.name));
        w.see(rel_to(ci.lower, c.lower, scale), || {
            format!("{} 하한", c.name)
        });
        w.see(rel_to(ci.upper, c.upper, scale), || {
            format!("{} 상한", c.name)
        });
        w.see(rel_to(got.common_bias.unwrap(), c.common_bias, 1.0), || {
            format!("{} 공통 치우침", c.name)
        });
        sp.see(rel_to(ci.lower, c.scipy.0, scale), || {
            format!("{} 하한", c.name)
        });
        sp.see(rel_to(ci.upper, c.scipy.1, scale), || {
            format!("{} 상한", c.name)
        });
        let want = if c.pass {
            ManualVerdict::Pass
        } else {
            ManualVerdict::Fail
        };
        assert_eq!(got.verdict, want, "{}", c.name);
        if c.pass {
            passes += 1;
        } else {
            fails += 1;
        }
    }
    assert!(
        passes >= 2 && fails >= 2,
        "합격 {passes}개, 불합격 {fails}개"
    );
    w.finish(1e-13);
    sp.finish(1e-12);
}

// ---------------------------------------------------------------- 분포 요약

#[test]
fn percentiles_and_summary_match_numpy() {
    let at = |p: f64| {
        PERCENTILE_PS
            .iter()
            .position(|&q| q == p)
            .expect("기준에 있는 백분위")
    };
    let mut w = Worst::new("percentile vs numpy.percentile");
    let mut m = Worst::new("summarize 평균·표준편차 vs 분수 계산");
    let (mut exact, mut total) = (0, 0);
    for c in SUMMARY_CASES {
        assert_eq!(c.percentiles.len(), PERCENTILE_PS.len(), "{}", c.name);
        for (&p, &want) in PERCENTILE_PS.iter().zip(c.percentiles) {
            let got = percentile(c.values, p).unwrap().expect("백분위");
            total += 1;
            if got.to_bits() == want.to_bits() {
                exact += 1;
            }
            w.see(rel(got, want), || format!("{} p={p}", c.name));
        }
        let s = summarize(c.values).unwrap();
        assert_eq!(s.n, c.values.len(), "{}", c.name);
        m.see(rel_opt(s.mean, Some(c.mean)), || format!("{} 평균", c.name));
        m.see(rel_opt(s.sd, c.sd), || format!("{} 표준편차", c.name));
        // 요약의 백분위는 percentile 함수와 같은 값이다.
        for (got, p) in [
            (s.min, 0.0),
            (s.p10, 10.0),
            (s.q1, 25.0),
            (s.median, 50.0),
            (s.q3, 75.0),
            (s.p90, 90.0),
        ] {
            assert_eq!(got, percentile(c.values, p).unwrap(), "{} p={p}", c.name);
        }
        assert_eq!(s.max, percentile(c.values, 100.0).unwrap(), "{}", c.name);
        assert_eq!(s.min, Some(c.percentiles[at(0.0)]), "{}", c.name);
        assert_eq!(s.max, Some(c.percentiles[at(100.0)]), "{}", c.name);
        assert_eq!(median(c.values).unwrap(), s.median, "{}", c.name);
    }
    println!("percentile: numpy와 비트까지 같은 값 {exact}/{total}");
    w.finish(1e-15);
    m.finish(1e-14);
}

// ---------------------------------------------------------------- 히스토그램

#[test]
fn bin_counts_match_numpy() {
    for c in COUNT_CASES {
        let h = bin_counts(c.values, c.edges).unwrap();
        assert_eq!(h.counts, c.counts, "{}", c.name);
        assert_eq!((h.below, h.above), (c.below, c.above), "{}", c.name);
        assert_eq!(h.edges, c.edges, "{}", c.name);
        assert_eq!(
            h.total() + h.below + h.above,
            c.values.len() as u64,
            "{}",
            c.name
        );
    }
    println!(
        "bin_counts vs numpy.histogram: {}개 경우 모두 일치",
        COUNT_CASES.len()
    );
}

#[test]
fn auto_histogram_matches_reference() {
    let mut fd_checked = 0;
    for c in AUTO_HIST_CASES {
        assert_eq!(
            freedman_diaconis_bins(c.values).unwrap(),
            c.fd_bins,
            "{}: FD 구간 수",
            c.name
        );
        if c.fd_bins.is_some() {
            fd_checked += 1;
        }
        let edges = auto_bin_edges(c.values).unwrap();
        assert_eq!(edges, c.edges, "{}: 경계", c.name);
        let h = histogram(c.values).unwrap();
        assert_eq!(h.edges, c.edges, "{}", c.name);
        assert_eq!(h.counts, c.counts, "{}: 개수", c.name);
        assert_eq!((h.below, h.above), (0, 0), "{}", c.name);
        assert_eq!(h.total(), c.values.len() as u64, "{}", c.name);
        // 값의 순서를 바꿔도 같은 히스토그램이다.
        let mut reversed = c.values.to_vec();
        reversed.reverse();
        assert_eq!(histogram(&reversed).unwrap(), h, "{}", c.name);
    }
    println!(
        "자동 히스토그램: {}개 경우의 경계·개수 일치, FD 구간 수는 {}개 경우에서 numpy와 일치",
        AUTO_HIST_CASES.len(),
        fd_checked
    );
    assert!(fd_checked >= 5);
}

// ---------------------------------------------------------------- 반올림

#[test]
fn rounding_matches_decimal_reference() {
    for &(x, digits, want, text) in ROUND_CASES {
        let got = round_sig(x, digits).unwrap();
        assert_eq!(
            got.to_bits(),
            want.to_bits(),
            "round_sig({x:e}, {digits}) = {got:e}, 기준 {want:e}"
        );
        assert_eq!(
            format_sig(x, digits).unwrap(),
            text,
            "format_sig({x:e}, {digits})"
        );
    }
    println!(
        "round_sig, format_sig vs Decimal(ROUND_HALF_UP): {}개 모두 일치",
        ROUND_CASES.len()
    );
}
