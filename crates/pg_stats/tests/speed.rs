//! 속도 재기. 판정에는 쓰지 않으므로 기본 실행에서는 건너뛴다.
//!
//! ```text
//! cargo test -p pg_stats --release --test speed -- --ignored --nocapture
//! ```
//!
//! 일마다 여러 번 재서 가장 짧은 시간을 적는다. 다른 빌드가 함께 돌면 값이 흔들리므로
//! 몇 차례 돌려 가장 좋은 값을 본다.

use std::hint::black_box;
use std::time::Instant;

use pg_stats::{
    Bounds, format_sig, histogram, inc_beta, jackknife_sums, manual_compare, mean_ci, percentile,
    ratio_jackknife, round_sig, summarize, t_cdf, t_critical, t_quantile, welch_diff,
};

/// 고정 시드 난수(xorshift64*). 0 이상 1 미만.
struct Rng(u64);

impl Rng {
    fn uniform(&mut self) -> f64 {
        self.0 ^= self.0 >> 12;
        self.0 ^= self.0 << 25;
        self.0 ^= self.0 >> 27;
        (self.0.wrapping_mul(0x2545_f491_4f6c_dd1d) >> 11) as f64 / (1u64 << 53) as f64
    }

    fn values(&mut self, n: usize, lo: f64, hi: f64) -> Vec<f64> {
        (0..n).map(|_| lo + (hi - lo) * self.uniform()).collect()
    }
}

/// `reps`번 되풀이하는 일을 `rounds`번 재서, 가장 빨랐던 차례의 한 번당 시간(나노초)을 돌려준다.
fn best_ns<F: FnMut(usize)>(rounds: usize, reps: usize, mut f: F) -> f64 {
    let mut best = f64::INFINITY;
    for _ in 0..rounds {
        let start = Instant::now();
        for i in 0..reps {
            f(i);
        }
        best = best.min(start.elapsed().as_nanos() as f64 / reps as f64);
    }
    best
}

/// 결과를 컴파일러가 지워 버리지 못하게 넘긴다.
fn sink<T>(value: T) {
    black_box(value);
}

fn show(what: &str, ns: f64) {
    if ns >= 1e6 {
        println!("{what}: {:.2} ms", ns / 1e6);
    } else if ns >= 1e3 {
        println!("{what}: {:.2} µs", ns / 1e3);
    } else {
        println!("{what}: {ns:.0} ns");
    }
}

#[test]
#[ignore = "속도를 재는 용도라 기본 실행에서는 건너뛴다"]
fn speed() {
    let mut rng = Rng(0x9e37_79b9_7f4a_7c15);
    let rounds = 7;

    // t 분포
    let dfs: Vec<f64> = (0..64).map(|i| 1.0 + 0.47 * i as f64).collect();
    show(
        "t_critical(0.95, 자유도 1~30.6)",
        best_ns(rounds, 20_000, |i| {
            black_box(t_critical(black_box(0.95), dfs[i % dfs.len()]).unwrap());
        }),
    );
    show(
        "t_quantile(0.975, 자유도 1e6)",
        best_ns(rounds, 5_000, |i| {
            black_box(t_quantile(black_box(0.975), 1e6 + i as f64).unwrap());
        }),
    );
    show(
        "t_cdf(-2.5~2.5, 자유도 1~30.6)",
        best_ns(rounds, 20_000, |i| {
            let t = -2.5 + 5.0 * (i % 101) as f64 / 100.0;
            black_box(t_cdf(t, dfs[i % dfs.len()]).unwrap());
        }),
    );
    show(
        "inc_beta(30, 45, x)",
        best_ns(rounds, 20_000, |i| {
            black_box(inc_beta(30.0, 45.0, 0.01 + 0.98 * (i % 97) as f64 / 96.0).unwrap());
        }),
    );

    // 평균의 신뢰구간, Welch, 수동 비교
    let die10 = rng.values(10, 0.9, 1.2);
    let die5 = rng.values(5, 1.0, 1.3);
    let n1000 = rng.values(1000, 0.5, 1.5);
    show(
        "mean_ci(10개)",
        best_ns(rounds, 20_000, |_| {
            sink(mean_ci(black_box(&die10), 0.95).unwrap())
        }),
    );
    show(
        "mean_ci(1,000개)",
        best_ns(rounds, 500, |_| {
            sink(mean_ci(black_box(&n1000), 0.95).unwrap())
        }),
    );
    show(
        "welch_diff(10개, 5개)",
        best_ns(rounds, 20_000, |_| {
            sink(welch_diff(black_box(&die10), black_box(&die5), 0.95).unwrap())
        }),
    );
    let ratios_a = rng.values(5, 1.05, 1.11);
    let ratios_b = rng.values(5, 1.04, 1.10);
    show(
        "manual_compare(5장, 5장)",
        best_ns(rounds, 20_000, |_| {
            sink(manual_compare(black_box(&ratios_a), black_box(&ratios_b)).unwrap());
        }),
    );

    // 잭나이프
    for (n, reps) in [
        (10_usize, 20_000_usize),
        (100, 1_000),
        (1_000, 20),
        (10_000, 1),
    ] {
        let pairs: Vec<(f64, f64)> = (0..n)
            .map(|_| {
                let den = 8.0 + 4.0 * rng.uniform();
                (den * rng.uniform(), den)
            })
            .collect();
        let label = format!("ratio_jackknife(die {n}개)");
        let rounds = if n >= 10_000 { 3 } else { rounds };
        show(
            &label,
            best_ns(rounds, reps, |_| {
                sink(ratio_jackknife(black_box(&pairs), 0.95, Some(Bounds::UNIT)).unwrap());
            }),
        );
    }
    let gpd: Vec<[f64; 6]> = (0..10)
        .map(|_| {
            [
                100.0 + 300.0 * rng.uniform(),
                1.0 + (5.0 * rng.uniform()).floor(),
                5000.0 + 1000.0 * rng.uniform(),
                20.0,
                5000.0 + 1000.0 * rng.uniform(),
                21.0,
            ]
        })
        .collect();
    show(
        "jackknife_sums(GPD, die 10개)",
        best_ns(rounds, 20_000, |_| {
            let r = jackknife_sums(black_box(&gpd), 0.95, Some(Bounds::NON_NEGATIVE), |s| {
                if s[1] == 0.0 {
                    None
                } else {
                    Some((s[0] / s[1]) / (s[2] / s[3]).max(s[4] / s[5]))
                }
            });
            sink(r.unwrap());
        }),
    );

    // 분포 요약, 히스토그램
    let ecd = rng.values(100_000, 100.0, 2500.0);
    show(
        "summarize(100,000개)",
        best_ns(rounds, 3, |_| sink(summarize(black_box(&ecd)).unwrap())),
    );
    show(
        "histogram(100,000개)",
        best_ns(rounds, 3, |_| sink(histogram(black_box(&ecd)).unwrap())),
    );
    show(
        "percentile(100,000개, 50)",
        best_ns(rounds, 3, |_| {
            sink(percentile(black_box(&ecd), 50.0).unwrap())
        }),
    );

    // 반올림
    show(
        "round_sig(x, 3)",
        best_ns(rounds, 50_000, |i| {
            black_box(round_sig(ecd[i % ecd.len()], 3).unwrap());
        }),
    );
    show(
        "format_sig(x, 3)",
        best_ns(rounds, 50_000, |i| {
            black_box(format_sig(ecd[i % ecd.len()], 3).unwrap());
        }),
    );
}
