//! 수동 비교 지원: 사람이 셀 시험선 목록과, 사람이 누른 경계 위치로 낸 수동 평균 절편 길이.
//!
//! 계획서: "프로그램이 띄운 시험선 위의 경계를 사용자가 눌러서 세고, 같은 시험선에서 프로그램이 낸 값과 비교한다."
//! "시험선 배치와 추가 순서를 고정하고 자동과 수동에 같은 선과 끝점 규칙을 적용한다."
//!
//! 쓰는 순서
//! 1. [`manual_plan`]: 부위 하나에서 자동과 같은 고정 순서의 앞에서부터 방향마다 `n`개의 시험선과, 그 선 위의
//!    Cu 구간(시작·끝, 끝 종류)을 받는다. 자동 경계 위치는 화면에 보이지 않게 따로 둔다(`auto`).
//!    교차점이 50개 넘게 나오도록 `n`을 늘릴 때는 [`ManualPlan::auto_crossings`]를 참고한다.
//! 2. 사람이 선마다 경계를 누른다. 누른 자리는 시험선을 따라 잰 화소 가장자리 좌표다
//!    (가로선이면 `x`, 세로선이면 `y`. 화면 좌표 그대로).
//! 3. [`manual_compare`]: 누른 위치로 수동 평균 절편 길이를 내고, 같은 구간만으로 낸 자동 값과 견준다.

use pg_measure::{
    EndKind, InterceptResult, ManualComparison, ManualCount, TestLine, compare_manual, intercepts,
};

use crate::error::PipelineError;
use crate::measure::part_lines;
use crate::pipeline::ImageAnalysis;
use crate::regions::{PadPart, Regions, resolve};

/// 수동으로 셀 시험선 위의 Cu 구간 하나(자동 경계 위치는 담지 않는다).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ManualRun {
    /// 그 시험선 안에서 몇 번째 구간인지(0부터).
    pub run: usize,
    /// 구간 시작(시험선을 따라 잰 화소 가장자리 좌표).
    pub start: usize,
    /// 구간 끝(제외).
    pub end: usize,
    /// 시작 쪽 끝의 종류(실제 끝이면 온전한 절편, 잘린 끝이면 1/2).
    pub start_kind: EndKind,
    /// 끝 쪽 끝의 종류.
    pub end_kind: EndKind,
    /// 구간 길이(화소).
    pub length_px: usize,
}

/// 수동으로 셀 시험선 하나.
#[derive(Debug, Clone, PartialEq)]
pub struct ManualLine {
    /// 이 계획 안에서의 번호(0부터, [`LineClicks::line`]에 쓴다).
    pub index: usize,
    /// 시험선(방향, 위치, 고정 순서 번호).
    pub line: TestLine,
    /// 선 위의 Cu 구간. 비어 있으면 이 선은 셀 것이 없다.
    pub runs: Vec<ManualRun>,
}

/// 부위 하나의 수동 세기 계획.
#[derive(Debug, Clone, PartialEq)]
pub struct ManualPlan {
    /// 부위.
    pub part: PadPart,
    /// 방향별로 요청한 시험선 수.
    pub lines_per_dir: usize,
    /// 셀 시험선(가로선 다음 세로선, 각각 고정 순서). 부위가 작으면 요청보다 적을 수 있다.
    pub lines: Vec<ManualLine>,
    /// 같은 시험선의 자동 결과(비교용. 화면에 경계 위치를 보이지 않는다).
    pub auto: InterceptResult,
    /// 분석 결과의 지문(설정·영상·영역). 비교할 때 같은 분석인지 확인한다.
    pub analysis_key: String,
}

impl ManualPlan {
    /// 이 시험선들에서 자동으로 센 교차점(경계) 수. "교차점 50개 넘게"가 되도록 선 수를 정할 때 참고한다.
    pub fn auto_crossings(&self) -> u64 {
        self.auto
            .horizontal
            .boundaries
            .saturating_add(self.auto.vertical.boundaries)
    }
}

/// 시험선 하나에서 사람이 누른 경계 위치.
#[derive(Debug, Clone, PartialEq)]
pub struct LineClicks {
    /// [`ManualLine::index`].
    pub line: usize,
    /// 누른 위치(시험선을 따라 잰 화소 가장자리 좌표). 순서는 상관없다. 빈 목록이면 "경계 없음"으로 센 것이다.
    pub positions: Vec<f64>,
}

/// 수동 비교 결과.
#[derive(Debug, Clone, PartialEq)]
pub struct ManualResult {
    /// 방향별·합친 수동 평균 절편 길이와 같은 구간의 자동 값, 자동/수동 비(`pg_measure`).
    pub comparison: ManualComparison,
    /// 센 시험선 수.
    pub counted_lines: usize,
    /// 센 Cu 구간 수.
    pub counted_runs: usize,
    /// 어느 Cu 구간에도 들지 않아 버린 누름 수(절연막 위를 누른 것 등).
    pub ignored_clicks: usize,
}

fn analysis_key(a: &ImageAnalysis) -> String {
    format!(
        "{}:{}:{}",
        a.settings_fingerprint, a.image_fingerprint, a.regions_fingerprint
    )
}

/// 부위 하나에서 수동으로 셀 시험선 목록과 그 선들의 구간 정보를 만든다.
///
/// 받는 것
/// - `analysis`: 그 이미지의 자동 분석 결과.
/// - `regions`: 분석할 때 준 영역(바뀌었으면 [`PipelineError::RegionsChanged`]).
/// - `part`: 부위(단독 / 위 / 아래).
/// - `lines_per_dir`: 방향별 시험선 수. 자동과 같은 고정 순서의 앞에서부터 고른다(자동 분석의 시험선 수보다 많아도 된다).
///
/// 자동 값은 같은 번호 지도(접합 쌍이면 접합선에서 자른 지도)와 같은 끝 규칙으로 이 시험선들만 다시 센 것이다.
pub fn manual_plan(
    analysis: &ImageAnalysis,
    regions: &Regions,
    part: PadPart,
    lines_per_dir: usize,
) -> Result<ManualPlan, PipelineError> {
    if regions.fingerprint(analysis.bond_line.as_ref()) != analysis.regions_fingerprint {
        return Err(PipelineError::RegionsChanged);
    }
    let labels = match (&analysis.measurements.cut_labels, analysis.bond_line) {
        (Some(cut), Some(_)) => cut.to_labels(),
        (None, None) => analysis.labels(),
        _ => return Err(PipelineError::CacheCorrupt { stage: "측정" }),
    };
    let resolved = resolve(regions, analysis.bond_line.as_ref(), labels.w, labels.h)?;
    let mask = resolved
        .parts
        .iter()
        .find(|(p, _)| *p == part)
        .map(|(_, m)| m)
        .ok_or(PipelineError::NoSuchPart)?;
    let lines = part_lines(mask, lines_per_dir);
    let auto = intercepts(
        &labels,
        mask,
        regions.cut.as_ref(),
        &analysis.scale,
        &lines,
        analysis.measurements.min_run_px,
    )?;
    let manual_lines = auto
        .lines
        .iter()
        .enumerate()
        .map(|(index, rec)| ManualLine {
            index,
            line: rec.line,
            runs: rec
                .runs
                .iter()
                .enumerate()
                .map(|(run, r)| ManualRun {
                    run,
                    start: r.start,
                    end: r.end,
                    start_kind: r.start_kind,
                    end_kind: r.end_kind,
                    length_px: r.length_px,
                })
                .collect(),
        })
        .collect();
    Ok(ManualPlan {
        part,
        lines_per_dir,
        lines: manual_lines,
        auto,
        analysis_key: analysis_key(analysis),
    })
}

/// 사람이 누른 경계 위치로 수동 평균 절편 길이를 내고, 같은 시험선·구간의 자동 값과 견준다.
///
/// - `clicks`에 들어 있는 시험선만 센 것으로 본다. 그 선의 모든 Cu 구간이 비교에 들어가고,
///   누른 위치가 없는 구간은 "경계 0개"로 센다. 같은 선이 두 번 들어 있으면 오류.
/// - 누른 위치는 그 위치가 든 구간의 경계 하나로 센다([`pg_measure::LineRecord::run_index_at`]: 구간의 양 끝 가장자리도
///   그 구간으로 친다). 어느 구간에도 들지 않으면 버리고 `ignored_clicks`에 센다.
/// - 계산은 `pg_measure::compare_manual`: 구간 길이와 끝 종류는 자동 기록의 것을 쓰고, 비 = 자동 / 수동.
pub fn manual_compare(
    plan: &ManualPlan,
    clicks: &[LineClicks],
) -> Result<ManualResult, PipelineError> {
    let count = plan.auto.lines.len();
    let mut seen = vec![false; count];
    let mut counts: Vec<ManualCount> = Vec::new();
    let mut ignored = 0usize;
    let mut counted_lines = 0usize;
    // 선 번호 순서로 처리해 결과가 입력 순서와 무관하게 한다.
    let mut order: Vec<&LineClicks> = clicks.iter().collect();
    order.sort_by_key(|c| c.line);
    for c in order {
        let Some(slot) = seen.get_mut(c.line) else {
            return Err(PipelineError::ManualLineOutOfRange {
                line: c.line,
                count,
            });
        };
        if *slot {
            return Err(PipelineError::ManualDuplicateLine { line: c.line });
        }
        *slot = true;
        counted_lines += 1;
        let rec = &plan.auto.lines[c.line];
        let mut k = vec![0usize; rec.runs.len()];
        for &p in &c.positions {
            if !p.is_finite() {
                return Err(PipelineError::ManualBadPosition { line: c.line });
            }
            match rec.run_index_at(p) {
                Some(i) => k[i] += 1,
                None => ignored += 1,
            }
        }
        for (run, &k) in k.iter().enumerate() {
            counts.push(ManualCount {
                line: c.line,
                run,
                k,
            });
        }
    }
    let comparison = compare_manual(&plan.auto, &counts)?;
    Ok(ManualResult {
        comparison,
        counted_lines,
        counted_runs: counts.len(),
        ignored_clicks: ignored,
    })
}
