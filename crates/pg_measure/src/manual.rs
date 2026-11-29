//! 수동 비교: 사람이 같은 시험선에서 센 경계 수로 평균 절편 길이를 내고 자동 값과 견준다.
//!
//! 계획서의 "시험선 배치와 추가 순서를 고정하고 자동과 수동에 같은 선과 끝점 규칙을 적용한다"를 따른다.
//! 수동 값은 자동 결과의 Cu 구간에 붙여서 받으므로 구간 길이와 끝 종류(실제 끝·잘린 끝)가 자동과 같다.

use crate::error::MeasureError;
use crate::intercept::{Counts, InterceptResult, combine};
use crate::lines::Dir;

/// Cu 구간 하나에서 사람이 센 경계 수.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct ManualCount {
    /// 시험선 색인: 자동 결과 `InterceptResult::lines`에서 몇 번째 선인지(0부터).
    pub line: usize,
    /// 구간 색인: 그 시험선의 `LineRecord::runs`에서 몇 번째 구간인지(0부터).
    pub run: usize,
    /// 사람이 그 구간 안에서 센 경계 수.
    pub k: usize,
}

/// 한 방향의 수동 비교 결과. 수동 값이 들어온 구간만으로 계산한 값이다.
#[derive(Debug, Clone, PartialEq)]
pub struct ManualDir {
    /// 방향.
    pub dir: Dir,
    /// 비교에 쓴 Cu 구간 수.
    pub runs: usize,
    /// 비교에 쓴 구간 길이의 합(화소).
    pub total_length_px: u64,
    /// 비교에 쓴 구간 길이의 합(nm).
    pub total_length_nm: f64,
    /// 사람이 센 경계 수의 합(수동 교차점 수).
    pub manual_boundaries: u64,
    /// 같은 구간에서 프로그램이 센 경계 수의 합(자동 교차점 수).
    pub auto_boundaries: u64,
    /// 수동 가중 절편 수의 합.
    pub manual_weighted: f64,
    /// 자동 가중 절편 수의 합.
    pub auto_weighted: f64,
    /// 수동 평균 절편 길이(nm). 가중 절편 수 합이 0이면 `None`.
    pub manual_mean_nm: Option<f64>,
    /// 같은 구간만으로 낸 자동 평균 절편 길이(nm). 가중 절편 수 합이 0이면 `None`.
    pub auto_mean_nm: Option<f64>,
    /// 자동 / 수동 비. 둘 중 하나라도 미산출이면 `None`.
    pub ratio: Option<f64>,
}

/// 수동 비교 결과.
#[derive(Debug, Clone, PartialEq)]
pub struct ManualComparison {
    /// 가로선 결과.
    pub horizontal: ManualDir,
    /// 세로선 결과.
    pub vertical: ManualDir,
    /// 합친 수동 평균 절편 길이(nm): 가로와 세로의 산술평균. 한 방향이라도 미산출이면 `None`.
    pub manual_mean_nm: Option<f64>,
    /// 합친 자동 평균 절편 길이(nm): 같은 구간만으로 낸 가로와 세로의 산술평균. 한 방향이라도 미산출이면 `None`.
    pub auto_mean_nm: Option<f64>,
    /// 합친 값의 자동 / 수동 비. 둘 중 하나라도 미산출이면 `None`.
    pub ratio: Option<f64>,
    /// 수동 교차점 수 합계(가로 + 세로).
    pub manual_boundaries: u64,
    /// 자동 교차점 수 합계(가로 + 세로, 같은 구간).
    pub auto_boundaries: u64,
}

/// 한 방향의 누적값.
#[derive(Default)]
struct Acc {
    manual: Counts,
    auto: Counts,
}

impl Acc {
    fn finish(&self, dir: Dir, px_nm: f64) -> Result<ManualDir, MeasureError> {
        let manual_mean_nm = self.manual.mean_nm(px_nm)?;
        let auto_mean_nm = self.auto.mean_nm(px_nm)?;
        Ok(ManualDir {
            dir,
            runs: usize::try_from(self.manual.runs).map_err(|_| MeasureError::CountOverflow)?,
            total_length_px: self.manual.length_px,
            total_length_nm: self.manual.length_nm(px_nm),
            manual_boundaries: self.manual.boundaries,
            auto_boundaries: self.auto.boundaries,
            manual_weighted: self.manual.weighted()?,
            auto_weighted: self.auto.weighted()?,
            manual_mean_nm,
            auto_mean_nm,
            ratio: ratio(auto_mean_nm, manual_mean_nm),
        })
    }
}

/// 자동 / 수동. 둘 다 있고 수동 값이 0보다 클 때만 낸다.
fn ratio(auto: Option<f64>, manual: Option<f64>) -> Option<f64> {
    match (auto, manual) {
        (Some(a), Some(m)) if m > 0.0 => Some(a / m),
        _ => None,
    }
}

/// 사람이 센 경계 수로 수동 평균 절편 길이를 내고, 같은 구간만으로 낸 자동 값과 견준다.
///
/// 받는 것
/// - `auto`: 수동으로 센 시험선을 넣어 [`intercepts`](crate::intercepts)로 얻은 자동 결과.
/// - `manual`: 구간별 수동 경계 수. `line`·`run`은 `auto.lines`와 그 안의 `runs`를 가리키는 색인이다.
///   순서는 상관없고, 세지 않은 구간은 넣지 않으면 된다.
///
/// 계산
/// - 수동 값이 들어온 구간만 쓴다. 구간 길이와 끝 종류는 자동 기록의 것을 그대로 쓴다.
/// - 수동 가중 절편 수 = `(수동 k + 1) - 0.5 x (잘린 끝의 수)`, 자동은 같은 식에 자동 `k`를 넣는다.
/// - 방향별 평균 절편 길이 = (그 구간들의 길이 합) / (가중 절편 수 합). 합친 값은 가로와 세로의 산술평균이다.
/// - 비 = 자동 / 수동.
///
/// 돌려주는 것: 방향별 값과 합친 값, 교차점 수 합계를 담은 [`ManualComparison`].
/// `manual`이 비어 있으면 모든 평균과 비가 `None`인 결과를 돌려준다.
///
/// 오류: 없는 시험선·구간을 가리킬 때, 같은 구간이 두 번 들어 있을 때, 개수 합이 넘칠 때,
/// `auto`에 든 화소 크기가 올바르지 않을 때.
pub fn compare_manual(
    auto: &InterceptResult,
    manual: &[ManualCount],
) -> Result<ManualComparison, MeasureError> {
    auto.scale.validate()?;

    let mut keys: Vec<(usize, usize)> = manual.iter().map(|m| (m.line, m.run)).collect();
    keys.sort_unstable();
    for pair in keys.windows(2) {
        if pair[0] == pair[1] {
            return Err(MeasureError::ManualDuplicate {
                line: pair[0].0,
                run: pair[0].1,
            });
        }
    }

    let mut acc_h = Acc::default();
    let mut acc_v = Acc::default();
    for m in manual {
        let out_of_range = MeasureError::ManualIndexOutOfRange {
            line: m.line,
            run: m.run,
        };
        let Some(line) = auto.lines.get(m.line) else {
            return Err(out_of_range);
        };
        let Some(run) = line.runs.get(m.run) else {
            return Err(out_of_range);
        };
        let acc = match line.line.dir {
            Dir::Horizontal => &mut acc_h,
            Dir::Vertical => &mut acc_v,
        };
        acc.manual.add(m.k, run.cut_ends(), run.length_px)?;
        acc.auto.add(run.k, run.cut_ends(), run.length_px)?;
    }

    let horizontal = acc_h.finish(Dir::Horizontal, auto.scale.px_w_nm)?;
    let vertical = acc_v.finish(Dir::Vertical, auto.scale.px_h_nm)?;
    let (manual_mean_nm, _) = combine(horizontal.manual_mean_nm, vertical.manual_mean_nm);
    let (auto_mean_nm, _) = combine(horizontal.auto_mean_nm, vertical.auto_mean_nm);
    let manual_boundaries = horizontal
        .manual_boundaries
        .checked_add(vertical.manual_boundaries)
        .ok_or(MeasureError::CountOverflow)?;
    let auto_boundaries = horizontal
        .auto_boundaries
        .checked_add(vertical.auto_boundaries)
        .ok_or(MeasureError::CountOverflow)?;
    Ok(ManualComparison {
        ratio: ratio(auto_mean_nm, manual_mean_nm),
        horizontal,
        vertical,
        manual_mean_nm,
        auto_mean_nm,
        manual_boundaries,
        auto_boundaries,
    })
}
