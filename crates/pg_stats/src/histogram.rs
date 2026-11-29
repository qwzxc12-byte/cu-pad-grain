//! 히스토그램: 구간 경계를 정하고 값을 센다.
//!
//! # 구간을 정하는 규칙 ([`auto_bin_edges`])
//! 1. **목표 구간 수**: Freedman-Diaconis 규칙으로 구간 폭 `h = 2 · IQR · n^(-1/3)`을 구해
//!    `⌈범위 / h⌉`로 한다(IQR은 75 백분위 - 25 백분위, 백분위는 [`crate::summary`]의 선형 보간).
//!    IQR이 0이면 Sturges 규칙 `⌈log₂ n⌉ + 1`을 쓴다. 그 수를 5~40으로 제한한다.
//! 2. **보기 좋은 경계**: 구간 폭은 1, 2, 5 × 10^k 가운데서 고르고 경계는 그 폭의 정수배로 둔다.
//!    최솟값과 최댓값을 모두 덮는 구간 수가 5~40인 폭 가운데 목표 구간 수에 가장 가까운 것을 고른다
//!    (같은 거리면 폭이 큰 쪽).
//! 3. **값이 모두 같을 때**: 그 값의 맨 앞 자릿수보다 한 자리 아래 폭(값이 0이면 1)으로 구간 5개를
//!    만들고 값이 가운데 구간에 오게 한다.
//!
//! 경계값은 십진수 `정수 × 폭`에 가장 가까운 f64다(0.1의 3배가 0.30000000000000004가 아니라 0.3).
//! 결과는 값의 순서와 무관하고, 세제곱근·로그를 운영체제 수학 라이브러리 없이 계산해 어느 PC에서나 같다.
//!
//! # 세는 규칙 ([`bin_counts`])
//! i번째 구간은 `[edges[i], edges[i+1])`이고 마지막 구간만 오른쪽 끝을 포함한다(numpy.histogram과 같다).

use crate::accum::{check_finite, exponent, scalbn};
use crate::error::StatsError;
use crate::summary::SortedSample;

/// 자동으로 정하는 구간 수의 아래쪽 한계.
pub const HIST_MIN_BINS: usize = 5;
/// 자동으로 정하는 구간 수의 위쪽 한계.
pub const HIST_MAX_BINS: usize = 40;

/// 히스토그램.
#[derive(Debug, Clone, PartialEq)]
pub struct Histogram {
    /// 구간 경계(커지는 순서, 구간 수 + 1개). 값이 없어 구간을 못 정했으면 비어 있다.
    pub edges: Vec<f64>,
    /// 구간별 값의 수. i번째 구간은 `[edges[i], edges[i+1])`, 마지막 구간만 오른쪽 끝을 포함한다.
    pub counts: Vec<u64>,
    /// 첫 경계보다 작은 값의 수(자동 경계에서는 항상 0).
    pub below: u64,
    /// 마지막 경계보다 큰 값의 수(자동 경계에서는 항상 0).
    pub above: u64,
}

impl Histogram {
    /// 구간 수.
    pub fn bins(&self) -> usize {
        self.counts.len()
    }

    /// 구간 안에 들어간 값의 수(범위 밖 값은 빼고).
    pub fn total(&self) -> u64 {
        self.counts.iter().sum()
    }
}

/// 구간 폭 `digit × 10^exp` (digit은 1, 2, 5).
#[derive(Debug, Clone, Copy, PartialEq)]
struct Step {
    digit: u8,
    exp: i32,
}

impl Step {
    /// 폭의 값.
    fn value(self) -> f64 {
        decimal(i128::from(self.digit), self.exp)
    }

    /// `i`번째 경계 `i × 폭`.
    fn edge(self, i: i128) -> f64 {
        decimal(i.saturating_mul(i128::from(self.digit)), self.exp)
    }

    /// 바로 아래 단계의 폭(…, 10, 5, 2, 1, 0.5, …).
    fn smaller(self) -> Step {
        match self.digit {
            5 => Step {
                digit: 2,
                exp: self.exp,
            },
            2 => Step {
                digit: 1,
                exp: self.exp,
            },
            _ => Step {
                digit: 5,
                exp: self.exp - 1,
            },
        }
    }
}

/// 십진수 `mantissa × 10^exp`에 가장 가까운 f64. 표준 라이브러리의 문자열 → f64 변환이 정확히
/// 반올림해 주는 것을 이용한다.
fn decimal(mantissa: i128, exp: i32) -> f64 {
    format!("{mantissa}e{exp}")
        .parse::<f64>()
        .unwrap_or(f64::NAN)
}

/// `10^e <= x`인 가장 큰 정수 `e`(x는 0보다 큰 유한한 값).
fn floor_log10(x: f64) -> i32 {
    // 2진 지수에 log10(2) ≈ 1233/4096을 곱해 어림한 뒤 십진 경계와 비교해 바로잡는다.
    let mut e = ((i64::from(exponent(x)) * 1233) >> 12) as i32;
    for _ in 0..4 {
        if decimal(1, e) > x {
            e -= 1;
        } else {
            break;
        }
    }
    for _ in 0..4 {
        if decimal(1, e + 1) <= x {
            e += 1;
        } else {
            break;
        }
    }
    e
}

/// 세제곱근(x > 0). 뉴턴 반복만 써서 어느 PC에서나 같은 값이 나온다.
fn cbrt_newton(x: f64) -> f64 {
    // 2^(⌊e/3⌋+1)은 세제곱근보다 작지 않다. 위에서 시작하면 단조 감소하며 수렴한다.
    let mut y = scalbn(1.0, exponent(x).div_euclid(3) + 1);
    for _ in 0..100 {
        let next = y - (y * y * y - x) / (3.0 * y * y);
        if next >= y || next.is_nan() {
            break;
        }
        y = next;
    }
    y
}

/// 폭 `step`의 격자에서 `[min, max]`를 덮는 칸의 범위 `(i0, i1)`: `i0·폭 <= min`, `max <= i1·폭`.
/// `max`가 격자 위에 있으면 그 경계가 마지막 구간의 오른쪽 끝이 된다. 폭을 쓸 수 없으면 `None`.
fn cell_range(min: f64, max: f64, step: Step) -> Option<(i128, i128)> {
    let w = step.value();
    if !(w > 0.0 && w.is_finite()) {
        return None;
    }
    // f64 -> i128 변환은 범위를 넘으면 끝값에 붙는다. 그 뒤의 덧셈·뺄셈도 넘치지 않게 한다.
    let mut i0 = (min / w).floor() as i128;
    let mut i1 = (max / w).ceil() as i128;
    // 나눗셈의 반올림으로 한 칸 어긋날 수 있으므로 실제 경계값과 비교해 바로잡는다.
    for _ in 0..4 {
        if step.edge(i0) > min {
            i0 = i0.saturating_sub(1);
        } else if step.edge(i0.saturating_add(1)) <= min {
            i0 = i0.saturating_add(1);
        } else {
            break;
        }
    }
    for _ in 0..4 {
        if step.edge(i1) < max {
            i1 = i1.saturating_add(1);
        } else if i1.saturating_sub(1) > i0 && step.edge(i1.saturating_sub(1)) >= max {
            i1 = i1.saturating_sub(1);
        } else {
            break;
        }
    }
    if i1 <= i0 {
        i1 = i0.saturating_add(1);
    }
    Some((i0, i1))
}

/// 경계가 유한하고 엄격히 커지며 `[min, max]`를 덮는지.
fn edges_cover(edges: &[f64], min: f64, max: f64) -> bool {
    let (Some(&first), Some(&last)) = (edges.first(), edges.last()) else {
        return false;
    };
    edges.len() >= 2
        && edges.iter().all(|e| e.is_finite())
        && edges.windows(2).all(|w| matches!(w, [a, b] if a < b))
        && first <= min
        && last >= max
}

/// Freedman-Diaconis 구간 수 `⌈범위 / (2·IQR·n^(-1/3))⌉`. IQR이 0이면 `None`.
fn fd_bins(sample: &SortedSample, range: f64) -> Option<usize> {
    let iqr = sample.percentile_unchecked(75.0)? - sample.percentile_unchecked(25.0)?;
    if !(iqr > 0.0 && iqr.is_finite() && range.is_finite()) {
        return None;
    }
    let k = (range / iqr * 0.5 * cbrt_newton(sample.len() as f64)).ceil();
    // 아주 큰 값은 어차피 40으로 제한되므로 넘치지 않게만 막는다.
    Some(if k >= 1e9 {
        1_000_000_000
    } else if k >= 1.0 {
        k as usize
    } else {
        1
    })
}

/// Sturges 구간 수 `⌈log₂ n⌉ + 1` (n >= 1).
fn sturges_bins(n: usize) -> usize {
    (usize::BITS - n.saturating_sub(1).leading_zeros()) as usize + 1
}

/// 보기 좋은 경계를 고른다. 쓸 수 있는 폭이 없으면 `None`.
fn nice_edges(min: f64, max: f64, range: f64, target: usize) -> Option<Vec<f64>> {
    // 범위보다 큰 첫 10의 거듭제곱에서 시작해 폭을 줄여 간다. 구간 수는 1~2에서 시작해 늘어난다.
    let mut step = Step {
        digit: 1,
        exp: floor_log10(range) + 1,
    };
    let mut best: Option<(Step, i128, i128)> = None;
    let mut best_gap = usize::MAX;
    for _ in 0..24 {
        let Some((i0, i1)) = cell_range(min, max, step) else {
            break;
        };
        let bins = usize::try_from(i1.saturating_sub(i0)).unwrap_or(usize::MAX);
        if bins > HIST_MAX_BINS {
            break;
        }
        if bins >= HIST_MIN_BINS {
            let gap = bins.abs_diff(target);
            if gap < best_gap {
                best_gap = gap;
                best = Some((step, i0, i1));
            }
        }
        step = step.smaller();
    }
    let (step, i0, i1) = best?;
    let edges: Vec<f64> = (i0..=i1).map(|i| step.edge(i)).collect();
    if edges_cover(&edges, min, max) {
        Some(edges)
    } else {
        None
    }
}

/// 값이 모두 `v`일 때의 경계: 구간 5개, `v`는 가운데 구간.
fn single_value_edges(v: f64) -> Vec<f64> {
    let step = if v == 0.0 {
        Step { digit: 1, exp: 0 }
    } else {
        Step {
            digit: 1,
            exp: floor_log10(v.abs()) - 1,
        }
    };
    if let Some((i0, _)) = cell_range(v, v, step) {
        let edges: Vec<f64> = (i0.saturating_sub(2)..=i0.saturating_add(3))
            .map(|i| step.edge(i))
            .collect();
        if edges_cover(&edges, v, v) {
            return edges;
        }
    }
    // f64의 한계 근처나 비정규 수: 값 하나만 담는 가장 좁은 구간.
    let lo = v.next_down();
    if lo.is_finite() {
        vec![lo, v]
    } else {
        vec![v, v.next_up()]
    }
}

/// 같은 폭으로 나눈 경계(보기 좋은 폭을 못 찾았을 때). 그것도 안 되면 구간 하나.
fn plain_edges(min: f64, max: f64) -> Vec<f64> {
    let bins = HIST_MIN_BINS;
    let mut edges: Vec<f64> = (0..bins)
        .map(|j| min * (1.0 - j as f64 / bins as f64) + max * (j as f64 / bins as f64))
        .collect();
    edges.push(max);
    if edges_cover(&edges, min, max) {
        edges
    } else {
        vec![min, max]
    }
}

/// 정렬된 표본에서 자동 경계를 만든다.
fn auto_edges_sorted(sample: &SortedSample) -> Vec<f64> {
    let (Some(min), Some(max)) = (sample.min(), sample.max()) else {
        return Vec::new();
    };
    if min == max {
        return single_value_edges(min);
    }
    let range = max - min;
    if !range.is_finite() {
        return plain_edges(min, max);
    }
    let target = fd_bins(sample, range)
        .unwrap_or_else(|| sturges_bins(sample.len()))
        .clamp(HIST_MIN_BINS, HIST_MAX_BINS);
    nice_edges(min, max, range, target).unwrap_or_else(|| plain_edges(min, max))
}

/// Freedman-Diaconis 규칙의 구간 수 `⌈범위 / (2 · IQR · n^(-1/3))⌉`(5~40으로 제한하기 전 값).
///
/// - 받는 값: 유한한 값의 목록.
/// - 돌려주는 값: 구간 수. 값이 없거나 IQR이 0이면(값의 절반 이상이 같은 값) `None`.
/// - 오류: 값에 NaN·무한대가 있으면 `NonFinite`.
///
/// numpy.histogram_bin_edges(x, "fd")의 구간 수와 같다. 다만 `범위 / 폭`이 정확히 정수에 걸리는
/// 자료에서는 세제곱근의 마지막 자리 반올림에 따라 numpy와 1 차이가 날 수 있다(이 함수의 값은 PC와
/// 상관없이 늘 같다).
pub fn freedman_diaconis_bins(values: &[f64]) -> Result<Option<usize>, StatsError> {
    let sample = SortedSample::new(values)?;
    let (Some(min), Some(max)) = (sample.min(), sample.max()) else {
        return Ok(None);
    };
    Ok(fd_bins(&sample, max - min))
}

/// 히스토그램 구간 경계를 자동으로 정한다(모듈 설명의 규칙).
///
/// - 받는 값: 유한한 값의 목록.
/// - 돌려주는 값: 커지는 순서의 경계(구간 수 + 1개). 구간 수는 5~40이고 모든 값이 첫 경계와 마지막
///   경계 사이에 든다. 값이 없으면 빈 목록이다. 값이 f64의 한계에 가깝거나 비정규 수여서 보기 좋은
///   경계를 만들 수 없으면 같은 폭 5구간 또는 구간 하나를 돌려준다.
/// - 오류: 값에 NaN·무한대가 있으면 `NonFinite`.
///
/// 여러 조건의 분포를 같은 축에 그리려면 모든 조건의 값을 합쳐 경계를 한 번 정하고,
/// 조건마다 [`bin_counts`]로 센다.
pub fn auto_bin_edges(values: &[f64]) -> Result<Vec<f64>, StatsError> {
    Ok(auto_edges_sorted(&SortedSample::new(values)?))
}

/// 주어진 경계로 값을 센다.
///
/// - 받는 값: 유한한 값의 목록과 구간 경계(2개 이상, 엄격히 커지는 순서).
/// - 돌려주는 값: 구간별 개수와 범위 밖(첫 경계보다 작음 / 마지막 경계보다 큼) 개수.
///   i번째 구간은 `[edges[i], edges[i+1])`이고 마지막 구간만 오른쪽 끝을 포함한다.
///   값과 경계가 모두 비어 있으면 빈 히스토그램이다.
/// - 오류: 값·경계에 NaN·무한대가 있으면 `NonFinite`, 경계가 2개 미만이거나 커지는 순서가
///   아니면 `InvalidParam`.
pub fn bin_counts(values: &[f64], edges: &[f64]) -> Result<Histogram, StatsError> {
    check_finite(values, "values")?;
    check_finite(edges, "edges")?;
    let (Some(&first), Some(&last)) = (edges.first(), edges.last()) else {
        if values.is_empty() {
            return Ok(Histogram {
                edges: Vec::new(),
                counts: Vec::new(),
                below: 0,
                above: 0,
            });
        }
        return Err(StatsError::InvalidParam {
            name: "edges",
            value: 0.0,
            expected: "구간 경계가 2개 이상 있어야 합니다.",
        });
    };
    if edges.len() < 2 {
        return Err(StatsError::InvalidParam {
            name: "edges",
            value: edges.len() as f64,
            expected: "구간 경계가 2개 이상 있어야 합니다.",
        });
    }
    if let Some(w) = edges.windows(2).find(|w| matches!(w, [a, b] if a >= b)) {
        return Err(StatsError::InvalidParam {
            name: "edges",
            value: w.last().copied().unwrap_or(f64::NAN),
            expected: "구간 경계는 커지는 순서여야 하고 같은 값이 있으면 안 됩니다.",
        });
    }
    let bins = edges.len() - 1;
    let mut counts = vec![0_u64; bins];
    let mut below = 0_u64;
    let mut above = 0_u64;
    for &v in values {
        if v < first {
            below += 1;
        } else if v > last {
            above += 1;
        } else {
            // v 이하인 경계의 수 - 1이 구간 번호다. v가 마지막 경계와 같으면 마지막 구간에 넣는다.
            let idx = edges
                .partition_point(|&e| e <= v)
                .saturating_sub(1)
                .min(bins - 1);
            if let Some(c) = counts.get_mut(idx) {
                *c += 1;
            }
        }
    }
    Ok(Histogram {
        edges: edges.to_vec(),
        counts,
        below,
        above,
    })
}

/// 구간 경계를 자동으로 정하고([`auto_bin_edges`]) 값을 센다([`bin_counts`]).
///
/// - 받는 값: 유한한 값의 목록(예: grain별 ECD).
/// - 돌려주는 값: 경계와 구간별 개수. 모든 값이 구간 안에 들어가므로 `below`와 `above`는 0이다.
///   값이 없으면 경계와 개수가 모두 비어 있다.
/// - 오류: 값에 NaN·무한대가 있으면 `NonFinite`.
pub fn histogram(values: &[f64]) -> Result<Histogram, StatsError> {
    let sample = SortedSample::new(values)?;
    let edges = auto_edges_sorted(&sample);
    bin_counts(sample.as_slice(), &edges)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 테스트용 고정 시드 난수(xorshift64*). 0 이상 1 미만.
    struct Rng(u64);
    impl Rng {
        fn uniform(&mut self) -> f64 {
            self.0 ^= self.0 >> 12;
            self.0 ^= self.0 << 25;
            self.0 ^= self.0 >> 27;
            (self.0.wrapping_mul(0x2545_F491_4F6C_DD1D) >> 11) as f64 / (1_u64 << 53) as f64
        }
    }

    #[test]
    fn decimal_edges_are_exact() {
        assert_eq!(decimal(3, -1), 0.3);
        assert_eq!(decimal(-35, 0), -35.0);
        assert_eq!(decimal(7, 2), 700.0);
        assert_eq!(Step { digit: 2, exp: -1 }.edge(3), 0.6);
        assert_eq!(Step { digit: 5, exp: 1 }.value(), 50.0);
        let s = Step { digit: 1, exp: 0 };
        assert_eq!(s.smaller(), Step { digit: 5, exp: -1 });
        assert_eq!(s.smaller().smaller(), Step { digit: 2, exp: -1 });
        assert_eq!(s.smaller().smaller().smaller(), Step { digit: 1, exp: -1 });
    }

    #[test]
    fn floor_log10_is_exact_at_powers_of_ten() {
        for e in -300..=300 {
            let x = decimal(1, e);
            assert_eq!(floor_log10(x), e, "10^{e}");
            assert_eq!(floor_log10(x.next_down()), e - 1, "10^{e} 바로 아래");
            assert_eq!(floor_log10(x * 9.5), e, "9.5 × 10^{e}");
        }
    }

    #[test]
    fn cbrt_newton_is_accurate() {
        for &x in &[1.0, 2.0, 8.0, 27.0, 100.0, 1e3, 12_345.0, 1e6, 1e15] {
            let y = cbrt_newton(x);
            assert!((y * y * y / x - 1.0).abs() < 1e-15, "x={x} y={y}");
        }
        assert_eq!(cbrt_newton(8.0), 2.0);
        assert_eq!(cbrt_newton(1e6), 100.0);
    }

    #[test]
    fn sturges_counts() {
        let want = [
            (1, 1),
            (2, 2),
            (3, 3),
            (4, 3),
            (5, 4),
            (8, 4),
            (9, 5),
            (100, 8),
            (1024, 11),
            (1025, 12),
        ];
        for &(n, bins) in &want {
            assert_eq!(sturges_bins(n), bins, "n={n}");
        }
    }

    #[test]
    fn uniform_integers_get_round_edges() {
        // 0..=100: IQR 50, n = 101 → FD 구간 수 ⌈100/50 · 0.5 · 101^(1/3)⌉ = 5 → 폭 20
        let v: Vec<f64> = (0..=100).map(f64::from).collect();
        assert_eq!(freedman_diaconis_bins(&v).unwrap(), Some(5));
        let h = histogram(&v).unwrap();
        assert_eq!(h.edges, vec![0.0, 20.0, 40.0, 60.0, 80.0, 100.0]);
        assert_eq!(h.counts, vec![20, 20, 20, 20, 21]);
        assert_eq!((h.below, h.above, h.bins(), h.total()), (0, 0, 5, 101));
    }

    #[test]
    fn decimal_data_get_decimal_edges() {
        // 0.05, 0.15, …, 0.95 를 여러 번: 폭 0.1 또는 0.2의 정수배 경계가 나온다.
        let mut v = Vec::new();
        for rep in 0..7 {
            for i in 0..10 {
                v.push(0.05 + 0.1 * f64::from(i) + 0.001 * f64::from(rep));
            }
        }
        let edges = auto_bin_edges(&v).unwrap();
        let bins = edges.len() - 1;
        assert!(
            (HIST_MIN_BINS..=HIST_MAX_BINS).contains(&bins),
            "구간 수 {bins}"
        );
        assert_eq!(edges[0], 0.0);
        assert_eq!(*edges.last().unwrap(), 1.0);
        // 경계는 십진수로 깔끔한 값이다(0.30000000000000004 같은 값이 아니다).
        for e in &edges {
            let text = format!("{e}");
            assert!(text.len() <= 4, "경계 {text}");
        }
    }

    #[test]
    fn grain_like_data() {
        // ECD 비슷한 값(nm): 로그 정규 모양. 구간 수와 경계의 성질을 본다.
        let mut rng = Rng(0x9E37_79B9_7F4A_7C15);
        let mut v = Vec::new();
        for _ in 0..600 {
            let u: f64 = (0..6).map(|_| rng.uniform()).sum::<f64>() - 3.0;
            v.push(180.0 * (0.45 * u).exp());
        }
        let h = histogram(&v).unwrap();
        let bins = h.bins();
        assert!(
            (HIST_MIN_BINS..=HIST_MAX_BINS).contains(&bins),
            "bins={bins}"
        );
        assert_eq!(h.total(), 600);
        assert_eq!((h.below, h.above), (0, 0));
        let min = v.iter().copied().fold(f64::INFINITY, f64::min);
        let max = v.iter().copied().fold(f64::NEG_INFINITY, f64::max);
        assert!(h.edges[0] <= min && *h.edges.last().unwrap() >= max);
        // 폭이 일정하고 1, 2, 5 × 10^k 꼴이다.
        let w = h.edges[1] - h.edges[0];
        for pair in h.edges.windows(2) {
            assert!((pair[1] - pair[0] - w).abs() < 1e-9 * w);
        }
        let lead = w / decimal(1, floor_log10(w));
        assert!(
            [1.0, 2.0, 5.0].iter().any(|d| (lead - d).abs() < 1e-9),
            "폭 {w}"
        );
        // 경계는 폭의 정수배다.
        for e in &h.edges {
            let q = e / w;
            assert!((q - q.round()).abs() < 1e-9, "경계 {e}");
        }
        // 순서를 바꿔도 같다.
        let mut shuffled = v.clone();
        shuffled.reverse();
        shuffled.swap(3, 400);
        assert_eq!(histogram(&shuffled).unwrap(), h);
    }

    #[test]
    fn bin_count_limits_hold_for_many_shapes() {
        let mut rng = Rng(0x1234_5678_9ABC_DEF1);
        for case in 0..300 {
            let n = 2 + (rng.uniform() * 400.0) as usize;
            let scale = decimal(1, (rng.uniform() * 12.0) as i32 - 6);
            let offset = (rng.uniform() - 0.5) * 20.0 * scale;
            let v: Vec<f64> = (0..n)
                .map(|_| {
                    let u = rng.uniform();
                    // 꼬리가 긴 모양과 고른 모양을 섞는다.
                    offset + scale * if case % 3 == 0 { u * u * u * 50.0 } else { u }
                })
                .collect();
            let h = histogram(&v).unwrap();
            let min = v.iter().copied().fold(f64::INFINITY, f64::min);
            let max = v.iter().copied().fold(f64::NEG_INFINITY, f64::max);
            if min == max {
                continue;
            }
            assert!(
                (HIST_MIN_BINS..=HIST_MAX_BINS).contains(&h.bins()),
                "case={case} bins={}",
                h.bins()
            );
            assert_eq!(h.total(), n as u64, "case={case}");
            assert!(
                h.edges[0] <= min && *h.edges.last().unwrap() >= max,
                "case={case}"
            );
            assert!(h.edges.windows(2).all(|w| w[0] < w[1]), "case={case}");
            // 양 끝 구간은 비어 있지 않다(쓸데없이 넓히지 않는다).
            assert!(
                h.counts[0] > 0 && *h.counts.last().unwrap() > 0,
                "case={case} {:?} {:?}",
                h.edges,
                h.counts
            );
        }
    }

    #[test]
    fn single_value_gets_five_bins_around_it() {
        let h = histogram(&[37.0; 4]).unwrap();
        assert_eq!(h.edges, vec![35.0, 36.0, 37.0, 38.0, 39.0, 40.0]);
        assert_eq!(h.counts, vec![0, 0, 4, 0, 0]);
        let h = histogram(&[0.0]).unwrap();
        assert_eq!(h.edges, vec![-2.0, -1.0, 0.0, 1.0, 2.0, 3.0]);
        assert_eq!(h.counts, vec![0, 0, 1, 0, 0]);
        let h = histogram(&[-0.5, -0.5]).unwrap();
        assert_eq!(h.edges, vec![-0.52, -0.51, -0.5, -0.49, -0.48, -0.47]);
        assert_eq!(h.counts, vec![0, 0, 2, 0, 0]);
        // 값이 격자 사이에 있어도 가운데 구간에 든다.
        let h = histogram(&[123.456]).unwrap();
        assert_eq!(h.edges, vec![100.0, 110.0, 120.0, 130.0, 140.0, 150.0]);
        assert_eq!(h.counts, vec![0, 0, 1, 0, 0]);
    }

    #[test]
    fn empty_and_extreme_inputs() {
        let h = histogram(&[]).unwrap();
        assert!(h.edges.is_empty() && h.counts.is_empty());
        assert_eq!((h.bins(), h.total()), (0, 0));
        assert!(auto_bin_edges(&[]).unwrap().is_empty());
        assert_eq!(freedman_diaconis_bins(&[]).unwrap(), None);
        // f64 한계: panic 없이 모든 값을 담는다.
        for v in [
            vec![f64::MAX],
            vec![-f64::MAX],
            vec![f64::MAX, -f64::MAX],
            vec![f64::MIN_POSITIVE, 2.0 * f64::MIN_POSITIVE],
            vec![5e-324],
            vec![5e-324, 1e-323],
            vec![1e308, 1.7e308, 1.2e308],
            vec![1.0, 1.0 + f64::EPSILON],
        ] {
            let h = histogram(&v).unwrap();
            assert_eq!(h.total(), v.len() as u64, "{v:?}");
            assert_eq!((h.below, h.above), (0, 0), "{v:?}");
            assert!(
                h.edges.windows(2).all(|w| w[0] < w[1]),
                "{v:?} {:?}",
                h.edges
            );
        }
        assert!(histogram(&[1.0, f64::NAN]).is_err());
        assert!(auto_bin_edges(&[f64::INFINITY]).is_err());
    }

    #[test]
    fn many_ties_fall_back_to_sturges() {
        // 값의 3/4 이상이 같으면 IQR = 0 → Sturges(n = 16 → 5)
        let mut v = vec![10.0; 13];
        v.extend([10.5, 11.0, 12.0]);
        assert_eq!(freedman_diaconis_bins(&v).unwrap(), None);
        let h = histogram(&v).unwrap();
        assert!((HIST_MIN_BINS..=HIST_MAX_BINS).contains(&h.bins()));
        assert_eq!(h.total(), 16);
        assert_eq!(h.edges[0], 10.0);
    }

    #[test]
    fn counting_follows_half_open_rule() {
        let edges = [0.0, 1.0, 2.0, 4.0];
        let v = [-0.5, 0.0, 0.999, 1.0, 1.5, 2.0, 3.9, 4.0, 4.0001, 9.0];
        let h = bin_counts(&v, &edges).unwrap();
        assert_eq!(h.counts, vec![2, 2, 3]);
        assert_eq!((h.below, h.above), (1, 2));
        assert_eq!(h.edges, edges.to_vec());
        assert_eq!(h.total(), 7);
        // 값이 없으면 0으로 채운다.
        let h = bin_counts(&[], &edges).unwrap();
        assert_eq!(h.counts, vec![0, 0, 0]);
        let h = bin_counts(&[], &[]).unwrap();
        assert!(h.edges.is_empty() && h.counts.is_empty());
    }

    #[test]
    fn counting_rejects_bad_edges() {
        for edges in [
            &[][..],
            &[1.0][..],
            &[1.0, 1.0][..],
            &[2.0, 1.0][..],
            &[0.0, 1.0, 1.0, 2.0][..],
        ] {
            assert!(
                matches!(
                    bin_counts(&[0.5], edges),
                    Err(StatsError::InvalidParam { name: "edges", .. })
                ),
                "{edges:?}"
            );
        }
        assert!(matches!(
            bin_counts(&[0.5], &[0.0, f64::NAN]),
            Err(StatsError::NonFinite { what: "edges", .. })
        ));
        assert!(matches!(
            bin_counts(&[f64::NAN], &[0.0, 1.0]),
            Err(StatsError::NonFinite { what: "values", .. })
        ));
        assert!(bin_counts(&[], &[1.0]).is_err());
    }

    #[test]
    fn shared_edges_across_conditions() {
        // 두 조건을 합쳐 경계를 정하고 조건마다 센다.
        let a = [110.0, 125.0, 131.0, 140.0, 152.0, 118.0];
        let b = [210.0, 198.0, 240.0, 225.0, 260.0];
        let all: Vec<f64> = a.iter().chain(&b).copied().collect();
        let edges = auto_bin_edges(&all).unwrap();
        let ha = bin_counts(&a, &edges).unwrap();
        let hb = bin_counts(&b, &edges).unwrap();
        assert_eq!(ha.total() + hb.total(), 11);
        assert_eq!((ha.below, ha.above, hb.below, hb.above), (0, 0, 0, 0));
        let whole = histogram(&all).unwrap();
        let summed: Vec<u64> = ha
            .counts
            .iter()
            .zip(&hb.counts)
            .map(|(x, y)| x + y)
            .collect();
        assert_eq!(summed, whole.counts);
    }
}
