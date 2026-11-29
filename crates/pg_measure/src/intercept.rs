//! 절편 세기(ASTM E112·E1382 절편법을 화소 행·열 위에서 센다).
//!
//! 계획서 "절편 세는 방법"을 그대로 옮긴다.
//! - 시험선 위에서 영역이 이어진 구간 하나가 "Cu 구간"이다. 구간 안에서 이웃한 두 화소의 번호가
//!   다르면 경계 하나이고, 경계가 `k`개면 조각(절편)은 `k + 1`개다.
//! - 옆벽·pad 윗면·아랫면·접합면처럼 Cu가 실제로 끝나는 곳("실제 끝")에 닿은 마지막 조각은
//!   온전한 절편 하나로 센다.
//! - 영상 테두리나 분석 영역 선이 Cu를 자른 곳("잘린 끝")의 조각은 E112처럼 절편 1/2개로 센다.
//!   그래서 가중 절편 수는 `N = (k + 1) - 0.5 x (잘린 끝의 수)`다.

use pg_img::{Labels, Mask};

use crate::check::{
    NAME_CUT, NAME_LABELS, NAME_REGION, check_image, check_no_zero_label, check_same,
};
use crate::error::MeasureError;
use crate::lines::{Dir, TestLine};
use crate::scale::Scale;

/// 이보다 짧은 Cu 구간은 버린다는 기준의 기본값(화소).
pub const DEFAULT_MIN_RUN_PX: usize = 4;

/// Cu 구간 끝의 종류.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum EndKind {
    /// 실제 끝: Cu가 실제로 끝나는 곳(옆벽, pad 윗면·아랫면, 접합면). 끝 조각을 온전한 절편으로 센다.
    Real,
    /// 잘린 끝: 구간이 영상 테두리에 닿았거나 구간 바로 바깥 화소가 cut 마스크에 든 곳. 끝 조각을 1/2로 센다.
    Cut,
}

/// Cu 구간을 경계에서 나눈 조각(절편) 하나. 좌표는 시험선을 따라 잰 화소 가장자리 좌표다.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Piece {
    /// 조각이 시작하는 가장자리.
    pub start: usize,
    /// 조각이 끝나는 가장자리. 길이는 `end - start` 화소.
    pub end: usize,
    /// 양 끝이 모두 잘리지 않았는지. 참인 조각만 절편 길이 분포에 넣는다.
    pub complete: bool,
}

/// 시험선 위의 Cu 구간 하나.
///
/// 좌표는 시험선을 따라 잰 화소 가장자리 좌표다(가로선이면 `x`, 세로선이면 `y`).
/// 구간은 화소 `start..end`를 차지하고, 경계 `b`는 화소 `b - 1`과 `b` 사이에 있다.
#[derive(Debug, Clone, PartialEq)]
pub struct RunRecord {
    /// 구간의 첫 화소(= 시작 가장자리).
    pub start: usize,
    /// 구간의 마지막 화소 다음(= 끝 가장자리).
    pub end: usize,
    /// 구간 안의 경계 수.
    pub k: usize,
    /// 시작 쪽 끝의 종류.
    pub start_kind: EndKind,
    /// 끝 쪽 끝의 종류.
    pub end_kind: EndKind,
    /// 구간 길이(화소) = `end - start`.
    pub length_px: usize,
    /// 구간 길이(nm) = `length_px` x 그 방향의 화소 크기.
    pub length_nm: f64,
    /// 경계 위치 목록(오름차순, `k`개).
    pub boundaries: Vec<usize>,
}

impl RunRecord {
    /// 잘린 끝의 수(0, 1, 2).
    pub fn cut_ends(&self) -> usize {
        usize::from(self.start_kind == EndKind::Cut) + usize::from(self.end_kind == EndKind::Cut)
    }

    /// 가중 절편 수 `N = (k + 1) - 0.5 x (잘린 끝의 수)`.
    pub fn weighted_count(&self) -> f64 {
        (self.k as f64 + 1.0) - 0.5 * self.cut_ends() as f64
    }

    /// 구간을 경계에서 나눈 조각 `k + 1`개를 시작 쪽부터 돌려준다.
    /// 잘린 끝에 닿은 조각은 `complete`가 거짓이다.
    pub fn pieces(&self) -> Vec<Piece> {
        let last = self.boundaries.len();
        let mut out = Vec::with_capacity(last + 1);
        let mut start = self.start;
        for (i, &end) in self
            .boundaries
            .iter()
            .chain(std::iter::once(&self.end))
            .enumerate()
        {
            let cut_here = (i == 0 && self.start_kind == EndKind::Cut)
                || (i == last && self.end_kind == EndKind::Cut);
            out.push(Piece {
                start,
                end,
                complete: !cut_here,
            });
            start = end;
        }
        out
    }
}

/// 시험선 하나의 기록.
///
/// 화면에 그릴 때: 가로선(`pos` = 행 `y`)의 구간은 `(start, y + 0.5)`에서 `(end, y + 0.5)`까지이고
/// 경계 `b`는 `(b, y + 0.5)`에 있다. 세로선(`pos` = 열 `x`)은 `(x + 0.5, start)`에서 `(x + 0.5, end)`까지다.
#[derive(Debug, Clone, PartialEq)]
pub struct LineRecord {
    /// 어느 시험선인지(방향, 위치, 순서).
    pub line: TestLine,
    /// 이 선 위의 Cu 구간(시작 좌표 오름차순). 하나도 없으면 유효 시험선이 아니다.
    pub runs: Vec<RunRecord>,
    /// 최소 길이보다 짧아 버린 구간 수.
    pub short_runs: usize,
}

impl LineRecord {
    /// 시험선을 따라 잰 좌표 `along`(화소 가장자리 좌표)이 들어 있는 Cu 구간의 색인.
    /// 수동 세기에서 사용자가 누른 자리가 어느 구간인지 찾을 때 쓴다. 어느 구간에도 없으면 `None`.
    /// 구간의 양 끝 가장자리(`start`, `end`)도 그 구간으로 친다.
    pub fn run_index_at(&self, along: f64) -> Option<usize> {
        self.runs
            .iter()
            .position(|run| along >= run.start as f64 && along <= run.end as f64)
    }
}

/// 한 방향(가로 또는 세로)의 절편 결과.
#[derive(Debug, Clone, PartialEq)]
pub struct DirIntercepts {
    /// 방향.
    pub dir: Dir,
    /// 받은 시험선 수.
    pub lines: usize,
    /// 유효 시험선 수(쓸 수 있는 Cu 구간이 하나 이상 있는 선).
    pub valid_lines: usize,
    /// Cu 구간 수.
    pub runs: usize,
    /// 경계 수 `k`의 합(교차점 수).
    pub boundaries: u64,
    /// 잘린 끝의 수의 합.
    pub cut_ends: u64,
    /// 가중 절편 수의 합 = `boundaries + runs - 0.5 x cut_ends`.
    pub weighted_count: f64,
    /// Cu 구간 길이의 합(화소).
    pub total_length_px: u64,
    /// Cu 구간 길이의 합(nm).
    pub total_length_nm: f64,
    /// 평균 절편 길이(nm) = `total_length_nm / weighted_count`. 가중 절편 수 합이 0이면 미산출(`None`).
    pub mean_nm: Option<f64>,
    /// 절편 길이 분포(nm): 양 끝이 모두 잘리지 않은 조각의 길이. 시험선 입력 순서, 구간 순서, 조각 순서대로다.
    pub complete_lengths_nm: Vec<f64>,
}

/// 절편 세기 결과.
#[derive(Debug, Clone, PartialEq)]
pub struct InterceptResult {
    /// 계산에 쓴 화소 크기.
    pub scale: Scale,
    /// 계산에 쓴 최소 구간 길이(화소).
    pub min_run_px: usize,
    /// 시험선별 기록. 입력으로 준 시험선과 같은 순서, 같은 개수다.
    pub lines: Vec<LineRecord>,
    /// 가로선 결과.
    pub horizontal: DirIntercepts,
    /// 세로선 결과.
    pub vertical: DirIntercepts,
    /// 합친 평균 절편 길이(nm) = 가로와 세로 평균 절편 길이의 산술평균. 한 방향이라도 미산출이면 `None`.
    pub mean_nm: Option<f64>,
    /// 세로 대 가로 비 = 세로 평균 절편 길이 / 가로 평균 절편 길이. 한 방향이라도 미산출이면 `None`.
    pub v_over_h: Option<f64>,
}

impl InterceptResult {
    /// 주어진 방향의 결과.
    pub fn dir(&self, dir: Dir) -> &DirIntercepts {
        match dir {
            Dir::Horizontal => &self.horizontal,
            Dir::Vertical => &self.vertical,
        }
    }
}

/// 한 방향의 개수 합(정수로만 더한다).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct Counts {
    /// Cu 구간 수.
    pub(crate) runs: u64,
    /// 경계 수의 합.
    pub(crate) boundaries: u64,
    /// 잘린 끝 수의 합.
    pub(crate) cut_ends: u64,
    /// 구간 길이의 합(화소).
    pub(crate) length_px: u64,
}

impl Counts {
    /// 구간 하나를 더한다. 합이 `u64`를 넘으면 오류.
    pub(crate) fn add(
        &mut self,
        k: usize,
        cut_ends: usize,
        length_px: usize,
    ) -> Result<(), MeasureError> {
        let add = |acc: u64, v: usize| -> Result<u64, MeasureError> {
            let v = u64::try_from(v).map_err(|_| MeasureError::CountOverflow)?;
            acc.checked_add(v).ok_or(MeasureError::CountOverflow)
        };
        self.runs = self
            .runs
            .checked_add(1)
            .ok_or(MeasureError::CountOverflow)?;
        self.boundaries = add(self.boundaries, k)?;
        self.cut_ends = add(self.cut_ends, cut_ends)?;
        self.length_px = add(self.length_px, length_px)?;
        Ok(())
    }

    /// 가중 절편 수의 합 `경계 수 + 구간 수 - 0.5 x 잘린 끝 수`. 정수(2배 값)로 계산해 반올림 오차가 없다.
    pub(crate) fn weighted(&self) -> Result<f64, MeasureError> {
        let pieces = self
            .boundaries
            .checked_add(self.runs)
            .ok_or(MeasureError::CountOverflow)?;
        let doubled = pieces.checked_mul(2).ok_or(MeasureError::CountOverflow)?;
        // 구간마다 잘린 끝은 2개 이하이므로 `2 x 조각 수`보다 크지 않다.
        let halves = doubled.saturating_sub(self.cut_ends);
        Ok(halves as f64 * 0.5)
    }

    /// 구간 길이의 합(nm).
    pub(crate) fn length_nm(&self, px_nm: f64) -> f64 {
        self.length_px as f64 * px_nm
    }

    /// 평균 절편 길이(nm) = 길이 합 / 가중 절편 수 합. 가중 절편 수 합이 0이면 `None`.
    pub(crate) fn mean_nm(&self, px_nm: f64) -> Result<Option<f64>, MeasureError> {
        let weighted = self.weighted()?;
        if weighted > 0.0 {
            Ok(Some(self.length_nm(px_nm) / weighted))
        } else {
            Ok(None)
        }
    }
}

/// 가로·세로 평균 절편 길이를 합친 값(산술평균)과 세로 대 가로 비. 한쪽이라도 없으면 둘 다 `None`.
pub(crate) fn combine(
    horizontal: Option<f64>,
    vertical: Option<f64>,
) -> (Option<f64>, Option<f64>) {
    match (horizontal, vertical) {
        (Some(h), Some(v)) if h > 0.0 => (Some((h + v) / 2.0), Some(v / h)),
        _ => (None, None),
    }
}

/// 시험선 위의 화소 `i`가 자료에서 어디인지: `base + i * step`, 화소 수는 `n`.
#[derive(Clone, Copy)]
struct LineGeom {
    base: usize,
    step: usize,
    n: usize,
}

/// 시험선 하나를 훑어 Cu 구간 기록과 "짧아서 버린 구간 수"를 돌려준다.
fn scan_line(
    labels: &[u32],
    region: &[u8],
    cut: Option<&[u8]>,
    geom: LineGeom,
    min_run_px: usize,
    px_nm: f64,
) -> (Vec<RunRecord>, usize) {
    let at = |i: usize| geom.base + i * geom.step;
    let in_cut = |i: usize| cut.is_some_and(|c| c[at(i)] != 0);
    let mut runs = Vec::new();
    let mut short_runs = 0usize;
    let mut i = 0usize;
    while i < geom.n {
        if region[at(i)] == 0 {
            i += 1;
            continue;
        }
        let start = i;
        let mut prev = labels[at(i)];
        let mut boundaries = Vec::new();
        i += 1;
        while i < geom.n && region[at(i)] != 0 {
            let cur = labels[at(i)];
            if cur != prev {
                boundaries.push(i);
                prev = cur;
            }
            i += 1;
        }
        let end = i;
        let length_px = end - start;
        if length_px < min_run_px {
            short_runs += 1;
            continue;
        }
        // 구간이 영상 테두리에 닿았거나 바로 바깥 화소가 cut 마스크에 들었으면 잘린 끝이다.
        let start_kind = if start == 0 || in_cut(start - 1) {
            EndKind::Cut
        } else {
            EndKind::Real
        };
        let end_kind = if end == geom.n || in_cut(end) {
            EndKind::Cut
        } else {
            EndKind::Real
        };
        runs.push(RunRecord {
            start,
            end,
            k: boundaries.len(),
            start_kind,
            end_kind,
            length_px,
            length_nm: length_px as f64 * px_nm,
            boundaries,
        });
    }
    (runs, short_runs)
}

/// 한 방향의 누적값.
#[derive(Default)]
struct DirAcc {
    lines: usize,
    valid_lines: usize,
    counts: Counts,
    complete_lengths_nm: Vec<f64>,
}

impl DirAcc {
    fn finish(self, dir: Dir, px_nm: f64) -> Result<DirIntercepts, MeasureError> {
        Ok(DirIntercepts {
            dir,
            lines: self.lines,
            valid_lines: self.valid_lines,
            runs: usize::try_from(self.counts.runs).map_err(|_| MeasureError::CountOverflow)?,
            boundaries: self.counts.boundaries,
            cut_ends: self.counts.cut_ends,
            weighted_count: self.counts.weighted()?,
            total_length_px: self.counts.length_px,
            total_length_nm: self.counts.length_nm(px_nm),
            mean_nm: self.counts.mean_nm(px_nm)?,
            complete_lengths_nm: self.complete_lengths_nm,
        })
    }
}

/// 시험선 위치가 영상 안인지, 같은 선이 두 번 들어 있지 않은지 본다.
fn check_lines(lines: &[TestLine], w: usize, h: usize) -> Result<(), MeasureError> {
    for line in lines {
        let limit = match line.dir {
            Dir::Horizontal => h,
            Dir::Vertical => w,
        };
        if line.pos >= limit {
            return Err(MeasureError::LineOutOfRange {
                dir: line.dir,
                pos: line.pos,
                limit,
            });
        }
    }
    let mut keys: Vec<(Dir, usize)> = lines.iter().map(|l| (l.dir, l.pos)).collect();
    keys.sort_unstable();
    for pair in keys.windows(2) {
        if pair[0] == pair[1] {
            return Err(MeasureError::DuplicateLine {
                dir: pair[0].0,
                pos: pair[0].1,
            });
        }
    }
    Ok(())
}

/// 시험선 위에서 절편을 세어 방향별·합친 평균 절편 길이와 시험선별 기록을 돌려준다.
///
/// 받는 것
/// - `labels`: 번호 지도. 영역 안의 번호는 1 이상이어야 한다.
/// - `region`: 영역 마스크(0이 아니면 영역 안). 접합 쌍이면 위 pad 또는 아래 pad의 마스크를 준다.
/// - `cut`: "Cu가 이어지는데 분석 영역 선이 자른 곳"을 표시한 마스크(선택). 영역 밖 화소에 표시한다.
///   구간 바로 바깥 화소가 이 마스크에 들어 있으면 그 끝은 잘린 끝이다.
/// - `scale`: 화소 크기(nm). CASE 2의 세로 보정은 `px_h_nm`에 이미 들어 있어야 한다.
/// - `lines`: 시험선 목록(가로선과 세로선을 섞어 줘도 된다). 보통 [`test_lines`](crate::test_lines)의 결과.
/// - `min_run_px`: 이보다 짧은 Cu 구간은 버린다. 기본값은 [`DEFAULT_MIN_RUN_PX`]. 0과 1은 "버리지 않음"이다.
///
/// 세는 방법
/// - 시험선 위에서 영역이 이어진 구간 하나가 Cu 구간이다. 구간 안에서 이웃한 두 화소의 번호가 다르면 경계 하나다.
/// - 구간 끝은 영상 테두리에 닿았거나 바로 바깥 화소가 `cut`에 들었으면 잘린 끝, 그 밖에는 모두 실제 끝이다
///   (옆벽, pad 윗면·아랫면, 접합면에서 끝나는 것은 실제 끝).
/// - 가중 절편 수 `N = (k + 1) - 0.5 x (잘린 끝의 수)`. 실제 끝에 닿은 마지막 조각은 온전한 절편 하나다.
/// - 방향별 평균 절편 길이 = (Cu 구간 길이 합) / (가중 절편 수 합). 합친 값은 두 방향의 산술평균이다.
/// - 절편 길이 분포에는 양 끝이 모두 잘리지 않은 조각만 넣는다.
///
/// 돌려주는 것: [`InterceptResult`]. 시험선별 기록은 `lines`와 같은 순서다.
///
/// 오류: 영상 크기가 0이거나 서로 다를 때, 영역 안에 번호 0이 있을 때, 화소 크기가 올바르지 않을 때,
/// 시험선 위치가 영상 밖이거나 같은 선이 두 번 들어 있을 때.
pub fn intercepts(
    labels: &Labels,
    region: &Mask,
    cut: Option<&Mask>,
    scale: &Scale,
    lines: &[TestLine],
    min_run_px: usize,
) -> Result<InterceptResult, MeasureError> {
    check_image(labels, NAME_LABELS)?;
    check_same(labels, region, NAME_REGION)?;
    if let Some(c) = cut {
        check_same(labels, c, NAME_CUT)?;
    }
    scale.validate()?;
    let (w, h) = (labels.w, labels.h);
    check_no_zero_label(&labels.data, &region.data, w)?;
    check_lines(lines, w, h)?;

    let cut_data = cut.map(|c| c.data.as_slice());
    let mut acc_h = DirAcc::default();
    let mut acc_v = DirAcc::default();
    let mut records = Vec::with_capacity(lines.len());
    for line in lines {
        let (geom, acc) = match line.dir {
            Dir::Horizontal => (
                LineGeom {
                    base: line.pos * w,
                    step: 1,
                    n: w,
                },
                &mut acc_h,
            ),
            Dir::Vertical => (
                LineGeom {
                    base: line.pos,
                    step: w,
                    n: h,
                },
                &mut acc_v,
            ),
        };
        let px_nm = scale.px_nm(line.dir);
        let (runs, short_runs) = scan_line(
            &labels.data,
            &region.data,
            cut_data,
            geom,
            min_run_px,
            px_nm,
        );
        acc.lines += 1;
        if !runs.is_empty() {
            acc.valid_lines += 1;
        }
        for run in &runs {
            acc.counts.add(run.k, run.cut_ends(), run.length_px)?;
            for piece in run.pieces() {
                if piece.complete {
                    acc.complete_lengths_nm
                        .push((piece.end - piece.start) as f64 * px_nm);
                }
            }
        }
        records.push(LineRecord {
            line: *line,
            runs,
            short_runs,
        });
    }

    let horizontal = acc_h.finish(Dir::Horizontal, scale.px_w_nm)?;
    let vertical = acc_v.finish(Dir::Vertical, scale.px_h_nm)?;
    let (mean_nm, v_over_h) = combine(horizontal.mean_nm, vertical.mean_nm);
    Ok(InterceptResult {
        scale: *scale,
        min_run_px,
        lines: records,
        horizontal,
        vertical,
        mean_nm,
        v_over_h,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn counts_weighted_is_exact_half_steps() {
        let mut c = Counts::default();
        // 구간 3개: k = 2(잘린 끝 0), k = 0(잘린 끝 2), k = 5(잘린 끝 1)
        c.add(2, 0, 10).unwrap();
        c.add(0, 2, 7).unwrap();
        c.add(5, 1, 30).unwrap();
        // N = (3) + (1 - 1) + (6 - 0.5) = 8.5
        assert_eq!(c.weighted().unwrap(), 8.5);
        assert_eq!(c.length_px, 47);
        assert_eq!(c.mean_nm(2.0).unwrap(), Some(94.0 / 8.5));
    }

    #[test]
    fn counts_zero_weight_gives_none() {
        let mut c = Counts::default();
        assert_eq!(c.mean_nm(1.0).unwrap(), None);
        // 경계가 없고 양 끝이 모두 잘린 구간: N = 0
        c.add(0, 2, 12).unwrap();
        assert_eq!(c.weighted().unwrap(), 0.0);
        assert_eq!(c.mean_nm(1.0).unwrap(), None);
    }

    #[test]
    fn counts_overflow_is_an_error() {
        let mut c = Counts {
            runs: 1,
            boundaries: u64::MAX,
            cut_ends: 0,
            length_px: 1,
        };
        assert_eq!(c.add(1, 0, 1), Err(MeasureError::CountOverflow));
        assert_eq!(c.weighted(), Err(MeasureError::CountOverflow));
    }

    #[test]
    fn combine_needs_both_directions() {
        assert_eq!(combine(Some(4.0), Some(6.0)), (Some(5.0), Some(1.5)));
        assert_eq!(combine(None, Some(6.0)), (None, None));
        assert_eq!(combine(Some(4.0), None), (None, None));
    }

    #[test]
    fn run_index_at_finds_the_run_under_a_position() {
        let run = |start: usize, end: usize| RunRecord {
            start,
            end,
            k: 0,
            start_kind: EndKind::Real,
            end_kind: EndKind::Real,
            length_px: end - start,
            length_nm: (end - start) as f64,
            boundaries: Vec::new(),
        };
        let rec = LineRecord {
            line: TestLine {
                dir: Dir::Horizontal,
                pos: 3,
                order: 0,
            },
            runs: vec![run(2, 10), run(14, 20)],
            short_runs: 0,
        };
        assert_eq!(rec.run_index_at(2.0), Some(0));
        assert_eq!(rec.run_index_at(7.25), Some(0));
        assert_eq!(rec.run_index_at(10.0), Some(0));
        assert_eq!(rec.run_index_at(12.0), None);
        assert_eq!(rec.run_index_at(19.9), Some(1));
        assert_eq!(rec.run_index_at(20.5), None);
        assert_eq!(rec.run_index_at(f64::NAN), None);
    }
}
