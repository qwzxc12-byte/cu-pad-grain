//! 통계: t 분포 분위수, 평균의 신뢰구간, Welch 차이 신뢰구간, 잭나이프 비율 추정, 수동 비교 합격 판정,
//! 분포 요약, 히스토그램 구간, 표시용 반올림.
//!
//! 외부 crate 없이 표준 라이브러리만 쓰고, 작업 공간의 다른 crate에도 기대지 않는다.
//!
//! # 공통 약속
//! - **관측 단위는 die다.** 이 crate의 함수는 "die마다 하나씩"인 값(die 평균, die별 분자·분모)을 받는다.
//!   한 die 안의 절편 수천 개를 그대로 넣으면 신뢰구간이 실제보다 훨씬 좁게 나온다.
//! - **신뢰수준은 비율로 준다**(95%는 `0.95`). 0 초과 1 미만이 아니면 오류다.
//! - **`None`과 `Err`를 구분한다.** 자료가 모자라 계산할 수 없는 값(표본 1개의 신뢰구간, 유효 die 3개 미만의
//!   잭나이프 구간)은 오류가 아니라 `None`이다. 화면에는 "die를 더 넣으세요"로 보여 주면 된다.
//!   입력이 잘못된 경우(NaN·무한대, 범위를 벗어난 매개변수, 길이가 다른 짝)만 [`StatsError`]를 돌려준다.
//!   어떤 입력에도 panic하지 않는다.
//! - **결과는 넣은 순서와 상관없다.** 합은 값을 정렬한 뒤 보정 합(Neumaier)으로 구하므로 die를 올린 순서나
//!   스레드 수가 달라도 같은 비트의 결과가 나온다. 현재 시각·난수·`HashMap` 순서를 쓰지 않는다.
//! - 표준편차는 n-1로 나눈 표본 표준편차다.
//!
//! # 모듈
//! | 모듈 | 내용 |
//! |---|---|
//! | [`special`] | ln Γ, ln B, 정규화 불완전 베타 함수 |
//! | [`normal`] | 표준 정규 누적분포·분위수 |
//! | [`student`] | Student t 누적분포·분위수(자유도가 정수가 아니어도 된다) |
//! | [`interval`] | 평균의 신뢰구간([`mean_ci`]), 두 조건 평균 차이의 Welch 신뢰구간([`welch_diff`]) |
//! | [`jackknife`](mod@jackknife) | die를 하나씩 빼는 잭나이프: 비율(BIF), 일반 통계량(GPD), 두 조건의 차이 |
//! | [`manual`] | 수동 측정과의 비교 합격 판정 |
//! | [`summary`] | 중앙값·백분위·평균·표준편차 |
//! | [`histogram`](mod@histogram) | 히스토그램 구간 나누기와 세기 |
//! | [`round`] | 유효 숫자 반올림과 표시 |
//!
//! 모든 공개 항목은 crate 최상위에서도 바로 쓸 수 있다(`pg_stats::mean_ci` 등).
//!
//! # 쓰는 법
//! ```
//! use pg_stats::{DEFAULT_CONF, mean_ci, welch_diff};
//!
//! // die별 평균 절편 길이(µm).
//! let reference = [1.02, 0.98, 1.05, 0.99, 1.01];
//! let condition = [1.21, 1.18, 1.25, 1.16];
//!
//! let r = mean_ci(&reference, DEFAULT_CONF).unwrap();
//! let ci = r.ci.expect("die가 2개 이상이면 신뢰구간이 있다");
//! assert!(ci.lower < r.mean.unwrap() && r.mean.unwrap() < ci.upper);
//!
//! // 차이는 "조건 - 기준"이다.
//! let d = welch_diff(&reference, &condition, DEFAULT_CONF).unwrap();
//! assert!(d.diff.unwrap() > 0.0);
//! assert!(!d.ci.unwrap().contains_zero());
//! ```

mod accum;
mod error;

pub mod histogram;
pub mod interval;
pub mod jackknife;
pub mod manual;
pub mod normal;
pub mod round;
pub mod special;
pub mod student;
pub mod summary;

pub use crate::error::StatsError;
pub use crate::histogram::{
    HIST_MAX_BINS, HIST_MIN_BINS, Histogram, auto_bin_edges, bin_counts, freedman_diaconis_bins,
    histogram,
};
pub use crate::interval::{
    DEFAULT_CONF, DiffInterval, MEAN_CI_MIN_N, MeanCi, MeanInterval, REL_PRECISION_LIMIT,
    WelchDiff, mean_ci, welch_diff,
};
pub use crate::jackknife::{
    Bounds, EstimateDiff, JACKKNIFE_MAX_UNITS, JACKKNIFE_MIN_UNITS, JackknifeEstimate,
    JackknifeInterval, jackknife, jackknife_diff, jackknife_sums, ratio_jackknife,
};
pub use crate::manual::{
    MANUAL_CONF, MANUAL_CV_LIMIT, MANUAL_DIFF_LIMIT, MANUAL_MIN_IMAGES, MANUAL_MORE_IMAGES_MAX,
    MANUAL_MORE_IMAGES_MIN, MANUAL_START_IMAGES, ManualCompare, ManualCriteria, ManualGroup,
    ManualVerdict, intercept_ratios, manual_compare, manual_compare_with,
};
pub use crate::normal::{norm_cdf, norm_quantile, norm_sf};
pub use crate::round::{MAX_SIG_DIGITS, format_sig, round_sig};
pub use crate::special::{inc_beta, inc_beta_upper, ln_beta, ln_gamma};
pub use crate::student::{T_QUANTILE_MIN_DF, t_cdf, t_critical, t_quantile, t_sf};
pub use crate::summary::{SortedSample, Summary, median, percentile, summarize};
