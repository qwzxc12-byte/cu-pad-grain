//! S6 측정: 번호 지도와 분석 영역에서 부위별 절편·ECD와 접합면 지표를 낸다.
//!
//! 계산은 모두 `pg_measure`가 한다. 이 모듈은 계획서의 규칙대로 부르는 순서와 입력만 정한다.
//! - 단독 pad: 전체 영역에서 절편(가로선 다음 세로선, 정해진 순서)과 ECD.
//! - 접합 쌍: 자르기 전 번호 지도로 BIF·GPD를 내고, 번호 지도를 접합선에서 잘라 위 pad와 아래 pad 각각에서
//!   절편과 ECD를 낸다. 접합면에서 끝나는 시험선은 실제 끝(온전한 절편)이다. 영역이 접합면에서 그냥 끝나기 때문이다.
//! - 잘린 끝(1/2 절편)과 잘린 grain은 영상 테두리와 cut 마스크에만 적용된다.

use pg_img::{Labels, Mask};
use pg_measure::{
    BondLine, BondMetrics, Bridge, CutPiece, Dir, InterceptResult, Scale, StraddleGrain, TestLine,
    VoidBlob, bond_metrics_with_voids, cut_labels_at_line, ecd, intercepts, min_bridge_width_nm,
    test_lines, void_blobs,
};

use crate::error::PipelineError;
use crate::regions::{PadPart, Regions, ResolvedParts, resolve};
use crate::rle::RleImage;
use crate::settings::Settings;

/// 값이 미산출인 이유.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Missing {
    /// 영역이 얇아 그 방향의 시험선을 그을 수 없다.
    NoTestLines,
    /// 시험선은 있지만 최소 길이 이상인 Cu 구간이 하나도 없다.
    NoCuRuns,
    /// 잘리지 않은 grain이 없다(평균 ECD).
    NoUncutGrains,
    /// 위아래 pad의 Cu가 접합선에서 겹치는 구간이 없다(BIF).
    NoOverlap,
    /// 접합선을 넘은 grain이 없다(GPD, 평균 깊이).
    NoStraddlers,
    /// 정규화에 쓸 위아래 평균 ECD가 없다(GPD).
    NoNormalizer,
}

impl Missing {
    /// 화면·보고서에 쓰는 한국어 설명.
    pub fn message(self) -> &'static str {
        match self {
            Missing::NoTestLines => "영역이 너무 얇아 시험선을 그을 수 없습니다.",
            Missing::NoCuRuns => "시험선 위에 셀 수 있는 Cu 구간이 없습니다.",
            Missing::NoUncutGrains => "잘리지 않은 grain이 없습니다.",
            Missing::NoOverlap => "위아래 pad의 Cu가 접합선에서 맞닿는 구간이 없습니다.",
            Missing::NoStraddlers => "접합선을 넘은 grain이 없습니다.",
            Missing::NoNormalizer => "정규화에 쓸 위아래 평균 ECD가 없습니다.",
        }
    }

    /// 영문 식별자.
    pub fn key(self) -> &'static str {
        match self {
            Missing::NoTestLines => "no_test_lines",
            Missing::NoCuRuns => "no_cu_runs",
            Missing::NoUncutGrains => "no_uncut_grains",
            Missing::NoOverlap => "no_overlap",
            Missing::NoStraddlers => "no_straddlers",
            Missing::NoNormalizer => "no_normalizer",
        }
    }
}

/// 값 하나와, 값이 없을 때의 이유. 둘 중 하나만 있다.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Metric {
    /// 값.
    pub value: Option<f64>,
    /// 미산출 이유(값이 있으면 `None`).
    pub missing: Option<Missing>,
}

impl Metric {
    /// 값이 있으면 그 값, 없으면 주어진 이유.
    pub fn new(value: Option<f64>, missing: Missing) -> Metric {
        match value {
            Some(v) => Metric {
                value: Some(v),
                missing: None,
            },
            None => Metric {
                value: None,
                missing: Some(missing),
            },
        }
    }
}

/// grain(접합 쌍이면 접합선에서 자른 조각) 하나.
#[derive(Debug, Clone, PartialEq)]
pub struct GrainInfo {
    /// 번호. 단독 pad는 번호 지도의 번호, 접합 쌍은 자른 번호 지도([`Measurements::cut_labels`])의 번호.
    pub label: u32,
    /// 자르기 전 번호 지도의 번호(단독 pad는 `label`과 같다).
    pub source_label: u32,
    /// 넓이(화소 수).
    pub area_px: u64,
    /// 넓이(nm^2).
    pub area_nm2: f64,
    /// ECD(nm).
    pub ecd_nm: f64,
    /// 무게중심 x(화소 가장자리 좌표).
    pub centroid_x: f64,
    /// 무게중심 y(화소 가장자리 좌표).
    pub centroid_y: f64,
    /// 잘린 grain인지(영상 테두리나 cut 마스크에 닿음). 잘린 grain은 ECD 분포와 평균에서 빠진다.
    pub cut: bool,
}

/// 부위(단독/위/아래) 하나의 결과.
#[derive(Debug, Clone, PartialEq)]
pub struct PartResult {
    /// 부위.
    pub part: PadPart,
    /// 부위 영역의 화소 수.
    pub area_px: u64,
    /// 절편 결과 전체(방향별 구간 길이 합·가중 절편 수·경계 수·시험선 수, 절편 길이 목록, 시험선별 기록).
    pub intercepts: InterceptResult,
    /// 가로 평균 절편 길이(nm).
    pub mean_horizontal_nm: Metric,
    /// 세로 평균 절편 길이(nm).
    pub mean_vertical_nm: Metric,
    /// 합친 평균 절편 길이(nm) = 가로와 세로 평균의 산술평균. 주 결과.
    pub mean_intercept_nm: Metric,
    /// 세로 대 가로 비.
    pub v_over_h: Metric,
    /// grain 목록(번호 오름차순, 잘린 grain 포함).
    pub grains: Vec<GrainInfo>,
    /// grain 수(잘린 grain 포함).
    pub grain_count: usize,
    /// 잘리지 않은 grain 수(평균 ECD에 들어간 수).
    pub uncut_grain_count: usize,
    /// 잘리지 않은 grain의 ECD 합(nm).
    pub ecd_sum_nm: f64,
    /// 평균 ECD(nm).
    pub mean_ecd_nm: Metric,
    /// 평균 ECD에 쓴 결정립의 면적 합(nm²).
    pub uncut_area_nm2: f64,
    /// 결정립 면적을 가중치로 쓴 평균 ECD(nm).
    pub area_weighted_ecd_nm: Metric,
}

impl PartResult {
    /// ECD 분포(nm): 잘리지 않은 grain의 ECD(번호 오름차순).
    pub fn uncut_ecds_nm(&self) -> Vec<f64> {
        self.grains
            .iter()
            .filter(|g| !g.cut)
            .map(|g| g.ecd_nm)
            .collect()
    }

    /// 방향별 결과.
    pub fn dir(&self, dir: Dir) -> &pg_measure::DirIntercepts {
        self.intercepts.dir(dir)
    }
}

/// 접합면 결과(접합 쌍만).
#[derive(Debug, Clone, PartialEq)]
pub struct BondResult {
    /// 쓴 접합선.
    pub line: BondLine,
    /// 실제로 쓴 최소 다리 폭(nm) = max(설정값, 3 x 비교 묶음의 가장 큰 화소 크기).
    pub min_bridge_nm: f64,
    /// 쓴 "걸친 grain 최소 깊이"(화소 행 수, 설정 `bridge_min_depth_px`). 0이면 거르지 않았다.
    pub min_depth_px: u32,
    /// 넘어간 깊이가 `min_depth_px`행 이하라서 걸친 grain에서 뺀 grain과 그 다리(빈 목록이면 뺀 것이 없다).
    pub shallow: Vec<ShallowStraddler>,
    /// `pg_measure`의 결과 전체: BIF 분자(`bridge_length_nm`)·분모(`overlap_length_nm`), 다리 목록,
    /// 걸친 grain의 깊이 목록(`straddlers`), 위·아래 평균 ECD의 합과 개수, `D_max`, GPD.
    /// `min_depth_px`가 1 이상이면 얕은 grain과 그 다리를 뺀 뒤 같은 식으로 다시 낸 값이다.
    pub metrics: BondMetrics,
    /// BIF.
    pub bif: Metric,
    /// 걸친 grain의 평균 깊이(nm).
    pub mean_depth_nm: Metric,
    /// 이미지 하나의 GPD.
    pub gpd: Metric,
    /// BIF·GPD가 잠정인 까닭(빈 목록이면 잠정 아님). void 검토 범위가 겹침 구간 전체가 아니거나 의심 void가
    /// 있으면 든다. 접합선을 사람이 확인했는지는 이 층에서 모르므로 세션이 따로 붙인다.
    pub provisional_reasons: Vec<&'static str>,
    /// void 덩어리 목록(확정·의심, 접합선을 따라 왼쪽부터). void 등급 지도가 없으면 비어 있다.
    /// IVL과 그 잠정 여부는 `metrics`(`ivl`, `ivl_with_suspected`, `ivl_provisional()`)에 있다.
    pub voids: Vec<VoidBlob>,
}

/// void 검토 범위가 겹침 구간 전체가 아님.
pub const PROVISIONAL_VOID_UNREVIEWED: &str = "접합선 둘레의 void를 검토하지 않은 구간이 있어 BIF·GPD는 잠정입니다(void가 다리로 세어졌을 수 있음).";
/// 의심 void가 접합선에 닿음.
pub const PROVISIONAL_VOID_SUSPECTED: &str =
    "접합선에 void로 의심되는 곳이 있어 BIF·GPD는 잠정입니다.";

fn provisional_reasons(m: &BondMetrics) -> Vec<&'static str> {
    let mut out = Vec::new();
    if m.overlap_cols > 0 && m.reviewed_cols < m.overlap_cols {
        out.push(PROVISIONAL_VOID_UNREVIEWED);
    }
    if m.suspected_void_cols > 0 {
        out.push(PROVISIONAL_VOID_SUSPECTED);
    }
    out
}

/// 넘어간 깊이가 얕아 걸친 grain에서 뺀 grain 하나.
#[derive(Debug, Clone, PartialEq)]
pub struct ShallowStraddler {
    /// grain 정보(번호, 반대쪽, 깊이, 위·아래 넓이).
    pub grain: StraddleGrain,
    /// 그 grain의 다리들(BIF 분자에서 뺐다).
    pub bridges: Vec<Bridge>,
}

/// 얕게 넘은 grain을 걸친 grain에서 빼고 BIF·평균 깊이·GPD를 `pg_measure`와 같은 식으로 다시 낸다.
///
/// 깊이가 `min_depth_px`행 이하(`깊이 <= min_depth_px x 한 행의 수직 깊이`, 상대 오차 1e-9 봐줌)인 grain을 뺀다.
/// 영역 나누기의 경계가 접합선에서 1~2화소 어긋나기만 해도 위 grain이 아래 pad로 1~2행 "넘은" 것처럼 보이는데,
/// 그런 grain을 다리로 세지 않으려는 것이다. 0이면 아무것도 빼지 않는다(계획서 정의 그대로).
fn drop_shallow_straddlers(
    m: BondMetrics,
    scale: &Scale,
    min_depth_px: u32,
) -> (BondMetrics, Vec<ShallowStraddler>) {
    if min_depth_px == 0 || m.straddlers.is_empty() {
        return (m, Vec::new());
    }
    // pg_measure와 같은 식: 접합선에서 세로로 1화소 떨어진 점까지의 수직 거리.
    let per_row = if m.col_length_nm > 0.0 {
        scale.px_h_nm * (scale.px_w_nm / m.col_length_nm)
    } else {
        scale.px_h_nm
    };
    let limit = f64::from(min_depth_px) * per_row * (1.0 + 1e-9);
    let mut m = m;
    let (keep, drop): (Vec<StraddleGrain>, Vec<StraddleGrain>) =
        m.straddlers.drain(..).partition(|s| s.depth_nm > limit);
    let dropped: Vec<u32> = drop.iter().map(|s| s.label).collect();
    let (kept_bridges, gone): (Vec<Bridge>, Vec<Bridge>) = m
        .bridges
        .drain(..)
        .partition(|b| !dropped.contains(&b.label));
    let shallow = drop
        .into_iter()
        .map(|grain| ShallowStraddler {
            bridges: gone
                .iter()
                .filter(|b| b.label == grain.label)
                .cloned()
                .collect(),
            grain,
        })
        .collect();
    m.bridge_cols = kept_bridges.iter().map(|b| b.x_end - b.x_start).sum();
    m.bridge_length_nm = m.bridge_cols as f64 * m.col_length_nm;
    m.bif = if m.overlap_cols > 0 {
        Some(m.bridge_cols as f64 / m.overlap_cols as f64)
    } else {
        None
    };
    m.bridges = kept_bridges;
    m.depth_sum_nm = 0.0;
    for s in &keep {
        m.depth_sum_nm += s.depth_nm;
    }
    m.depth_count = keep.len();
    m.mean_depth_nm = if m.depth_count > 0 {
        Some(m.depth_sum_nm / m.depth_count as f64)
    } else {
        None
    };
    m.gpd = match (m.mean_depth_nm, m.d_max_nm) {
        (Some(depth), Some(d_max)) if d_max > 0.0 => Some(depth / d_max),
        _ => None,
    };
    m.straddlers = keep;
    (m, shallow)
}

/// S6 측정 결과.
#[derive(Debug, Clone, PartialEq)]
pub struct Measurements {
    /// 부위별 결과. 단독이면 `[Single]`, 접합 쌍이면 `[Upper, Lower]`.
    pub parts: Vec<PartResult>,
    /// 접합면 결과(접합 쌍만).
    pub bond: Option<BondResult>,
    /// 접합선에서 자른 번호 지도(접합 쌍만, 압축). 부위별 grain 번호가 이 지도의 번호다.
    pub cut_labels: Option<RleImage>,
    /// 자른 번호의 출처(`cut_pieces[n - 1]`이 번호 `n`). 접합 쌍만.
    pub cut_pieces: Vec<CutPiece>,
    /// 화소 크기.
    pub scale: Scale,
    /// 방향별 시험선 수(설정값).
    pub lines_per_dir: usize,
    /// 최소 구간 길이(화소).
    pub min_run_px: usize,
    /// 위·아래 마스크에서 접합선 반대쪽이라 버린 화소 수.
    pub clipped_part_px: u64,
}

impl Measurements {
    /// 화소 단위 평균 절편: 모든 부위의 가로·세로 Cu 구간 길이 합(화소) / 가중 절편 수 합.
    /// grain이 화소로 얼마나 크게 찍혔는지(해상도가 넉넉한지)를 보는 값이다. 절편이 하나도 없으면 `None`.
    pub fn mean_intercept_px(&self) -> Option<f64> {
        let (mut len, mut count) = (0u64, 0.0f64);
        for p in &self.parts {
            for d in [Dir::Horizontal, Dir::Vertical] {
                let i = p.dir(d);
                len = len.saturating_add(i.total_length_px);
                count += i.weighted_count;
            }
        }
        (count > 0.0 && count.is_finite()).then(|| len as f64 / count)
    }

    /// 부위의 결과. 없으면 `None`.
    pub fn part(&self, part: PadPart) -> Option<&PartResult> {
        self.parts.iter().find(|p| p.part == part)
    }
}

/// 영역 마스크에 그을 시험선: 가로선 `n`개 다음 세로선 `n`개(각각 정해진 순서).
pub fn part_lines(region: &Mask, n: usize) -> Vec<TestLine> {
    let mut lines = test_lines(region, Dir::Horizontal, n);
    lines.extend(test_lines(region, Dir::Vertical, n));
    lines
}

fn dir_metric(d: &pg_measure::DirIntercepts) -> Metric {
    let why = if d.lines == 0 {
        Missing::NoTestLines
    } else {
        Missing::NoCuRuns
    };
    Metric::new(d.mean_nm, why)
}

/// 부위 하나를 잰다.
fn measure_part(
    part: PadPart,
    labels: &Labels,
    region: &Mask,
    cut: Option<&Mask>,
    scale: &Scale,
    settings: &Settings,
    source: impl Fn(u32) -> u32,
) -> Result<PartResult, PipelineError> {
    let lines = part_lines(region, settings.lines_per_dir as usize);
    let ir = intercepts(
        labels,
        region,
        cut,
        scale,
        &lines,
        settings.min_run_px as usize,
    )?;
    let e = ecd(labels, region, cut, scale)?;
    let mean_h = dir_metric(&ir.horizontal);
    let mean_v = dir_metric(&ir.vertical);
    let first_missing = mean_h
        .missing
        .or(mean_v.missing)
        .unwrap_or(Missing::NoCuRuns);
    let grains: Vec<GrainInfo> = e
        .grains
        .iter()
        .map(|g| GrainInfo {
            label: g.label,
            source_label: source(g.label),
            area_px: g.area_px,
            area_nm2: g.area_nm2,
            ecd_nm: g.ecd_nm,
            centroid_x: g.centroid_x,
            centroid_y: g.centroid_y,
            cut: g.cut,
        })
        .collect();
    Ok(PartResult {
        part,
        area_px: region.data.iter().filter(|&&v| v != 0).count() as u64,
        mean_horizontal_nm: mean_h,
        mean_vertical_nm: mean_v,
        mean_intercept_nm: Metric::new(ir.mean_nm, first_missing),
        v_over_h: Metric::new(ir.v_over_h, first_missing),
        intercepts: ir,
        grain_count: grains.len(),
        uncut_grain_count: e.uncut_count,
        ecd_sum_nm: e.uncut_ecd_sum_nm,
        mean_ecd_nm: Metric::new(e.mean_ecd_nm, Missing::NoUncutGrains),
        uncut_area_nm2: e.uncut_area_nm2,
        area_weighted_ecd_nm: Metric::new(e.area_weighted_ecd_nm, Missing::NoUncutGrains),
        grains,
    })
}

/// 실제로 쓸 최소 다리 폭(nm)을 정한다. `group_max_px_nm`이 없으면 이 이미지의 가로 화소 크기를 쓴다
/// (다리 폭은 접합선을 따라 가로로 재기 때문이다).
pub fn effective_min_bridge_nm(
    settings: &Settings,
    scale: &Scale,
    group_max_px_nm: Option<f64>,
) -> Result<f64, PipelineError> {
    let largest = group_max_px_nm.unwrap_or(scale.px_w_nm);
    if !(largest.is_finite() && largest > 0.0) {
        return Err(PipelineError::BadGroupPixelSize { value_nm: largest });
    }
    let v = min_bridge_width_nm(settings.min_bridge_nm, largest);
    if !v.is_finite() {
        return Err(PipelineError::BadGroupPixelSize { value_nm: largest });
    }
    Ok(v)
}

/// 화소 크기를 검사한 `Scale`.
pub(crate) fn make_scale(px_w_nm: f64, px_h_nm: f64) -> Result<Scale, PipelineError> {
    Scale::new(px_w_nm, px_h_nm).map_err(|_| PipelineError::BadScale { px_w_nm, px_h_nm })
}

/// 검사를 마친 영역으로 S6을 계산한다(분석 흐름 안에서 쓴다).
pub(crate) fn measure_resolved(
    labels: &Labels,
    parts: &ResolvedParts,
    regions: &Regions,
    bond_line: Option<&BondLine>,
    scale: &Scale,
    settings: &Settings,
    min_bridge_nm: f64,
) -> Result<Measurements, PipelineError> {
    let cut = regions.cut.as_ref();
    let voids = regions.voids.as_ref();
    let mut out = Measurements {
        parts: Vec::with_capacity(parts.parts.len()),
        bond: None,
        cut_labels: None,
        cut_pieces: Vec::new(),
        scale: *scale,
        lines_per_dir: settings.lines_per_dir as usize,
        min_run_px: settings.min_run_px as usize,
        clipped_part_px: parts.clipped_px,
    };
    match bond_line {
        None => {
            for (part, mask) in &parts.parts {
                out.parts.push(measure_part(
                    *part,
                    labels,
                    mask,
                    cut,
                    scale,
                    settings,
                    |l| l,
                )?);
            }
        }
        Some(line) => {
            let (upper, lower) = match parts.parts.as_slice() {
                [(PadPart::Upper, u), (PadPart::Lower, l)] => (u, l),
                _ => return Err(PipelineError::NoSuchPart),
            };
            // 접합면 지표는 자르기 전의 번호 지도로 계산한다. void 등급이 있으면 함께 넣는다.
            let raw = bond_metrics_with_voids(
                labels,
                upper,
                lower,
                cut,
                voids,
                line,
                scale,
                min_bridge_nm,
            )?;
            let (metrics, shallow) =
                drop_shallow_straddlers(raw, scale, settings.bridge_min_depth_px);
            let bif = Metric::new(metrics.bif, Missing::NoOverlap);
            let mean_depth_nm = Metric::new(metrics.mean_depth_nm, Missing::NoStraddlers);
            let gpd_why = if metrics.depth_count == 0 {
                Missing::NoStraddlers
            } else {
                Missing::NoNormalizer
            };
            let gpd = Metric::new(metrics.gpd, gpd_why);
            let provisional_reasons = provisional_reasons(&metrics);
            let void_list = match voids {
                Some(v) => void_blobs(v, line, scale)?,
                None => Vec::new(),
            };
            out.bond = Some(BondResult {
                provisional_reasons,
                voids: void_list,
                line: *line,
                min_bridge_nm,
                min_depth_px: settings.bridge_min_depth_px,
                shallow,
                metrics,
                bif,
                mean_depth_nm,
                gpd,
            });
            // 위아래 pad는 접합선에서 자른 번호 지도로 잰다.
            let cut_map = cut_labels_at_line(labels, line)?;
            let pieces = cut_map.pieces.clone();
            let source = |l: u32| -> u32 {
                (l as usize)
                    .checked_sub(1)
                    .and_then(|i| pieces.get(i))
                    .map_or(0, |p| p.source)
            };
            for (part, mask) in &parts.parts {
                out.parts.push(measure_part(
                    *part,
                    &cut_map.labels,
                    mask,
                    cut,
                    scale,
                    settings,
                    source,
                )?);
            }
            out.cut_labels = Some(
                RleImage::from_labels(&cut_map.labels)
                    .ok_or(PipelineError::CacheCorrupt { stage: "측정" })?,
            );
            out.cut_pieces = cut_map.pieces;
        }
    }
    Ok(out)
}

/// 번호 지도 하나를 분석 흐름의 S6과 똑같이 잰다(S1~S5를 건너뛴다).
///
/// 합성 이미지의 답 번호 지도로 "참값"을 낼 때 쓴다: 답의 번호 지도와 답의 영역에 이 함수를 쓰면
/// 자동 분석과 같은 시험선·끝 규칙·최소 다리 폭으로 잰 값이 나온다.
///
/// 받는 것
/// - `labels`: 번호 지도(접합 쌍이면 자르기 전). 분석 영역 안의 번호는 1 이상이어야 한다.
/// - `regions`, `bond_line`: 분석 영역과 접합선(있으면 접합 쌍).
/// - `px_w_nm`, `px_h_nm`: 화소 크기(nm). CASE 2의 세로 보정은 `px_h_nm`에 이미 들어 있어야 한다.
/// - `settings`: 시험선 수, 최소 구간 길이, 최소 다리 폭만 쓴다.
/// - `group_max_px_nm`: 비교 묶음에서 가장 큰 화소 크기(nm). 없으면 이 이미지의 가로 화소 크기.
///
/// 오류: 크기가 맞지 않거나 영역이 비었거나 너무 작을 때, 영역 안에 번호 0이 있을 때, 값이 범위 밖일 때.
pub fn measure_labels(
    labels: &Labels,
    regions: &Regions,
    bond_line: Option<&BondLine>,
    px_w_nm: f64,
    px_h_nm: f64,
    settings: &Settings,
    group_max_px_nm: Option<f64>,
) -> Result<Measurements, PipelineError> {
    settings.validate()?;
    if labels.w == 0 || labels.h == 0 {
        return Err(PipelineError::EmptyImage);
    }
    if labels.w.checked_mul(labels.h) != Some(labels.data.len()) {
        return Err(PipelineError::BadImage {
            w: labels.w,
            h: labels.h,
            len: labels.data.len(),
        });
    }
    let scale = make_scale(px_w_nm, px_h_nm)?;
    let parts = resolve(regions, bond_line, labels.w, labels.h)?;
    let min_bridge = effective_min_bridge_nm(settings, &scale, group_max_px_nm)?;
    measure_resolved(
        labels, &parts, regions, bond_line, &scale, settings, min_bridge,
    )
}
