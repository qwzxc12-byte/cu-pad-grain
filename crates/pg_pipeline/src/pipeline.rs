//! 이미지 한 장을 설정대로 분석하는 흐름과 단계별 캐시.
//!
//! 단계(계획서 "경계 찾는 순서"):
//! (S1) 커튼 줄무늬 줄이기(켜져 있을 때, 분석 영역 마스크 안만) -> (S2) non-local means 잡음 제거
//! -> (S3) CLAHE 대비 보정 -> (S4) Canny 경계 -> (S5) 영역 나누기(`pg_segment::segment_grains`, 분석 영역 전체를
//! 이온 영상만으로 한 번. 접합 쌍이어도 접합선은 쓰지 않는다) -> (S6) 측정(접합선은 여기서 위·아래 자르기와
//! BIF·GPD에만 쓴다).
//!
//! S1~S4는 영상 전체에 한다. 분석 영역을 조금 고쳐도 경계가 달라지지 않게 하려는 것이다.
//! 다만 S1이 켜져 있으면 S1이 영역 마스크를 쓰므로, 영역이 바뀌면 S1부터 다시 한다.
//!
//! 잡음 맞춤(`denoise_adapt` > 0)이 켜져 있으면 S2의 `h`는 원본 영상의 분석 영역에서 잰 잡음
//! ([`crate::estimate_noise`]: grain 경계에 걸친 화소 쌍을 덜어 낸 값)으로 정한다([`Settings::effective_denoise_h`], 0.5 DN 단위). 영역을 고쳐
//! 잰 잡음이 달라지고 `h`가 0.5 DN 넘게 바뀌면 S2부터 다시 한다.
//!
//! 대비 맞춤(`contrast_adapt`)이 켜져 있으면 원본 영상의 분석 영역에서 grain 밝기 퍼짐을 재고
//! ([`crate::estimate_contrast`]), (1) 대비가 기준보다 낮은 영상은 S3 앞에서 잡음 제거 결과를 기준 대비로 늘려
//! CLAHE에 넣고([`crate::contrast_factor`], [`crate::stretch_about`]. 늘림의 하한은 잡음이 정하는데, 키우거나 흐려져
//! 화소 잡음이 작게 재지는 그림에서는 굵은 잡음 배수를 곱한 잡음을 쓰고([`crate::NoiseEstimate::effective_dn`]),
//! 그런 그림으로 보는 정도([`crate::NoiseEstimate::enlarged_weight`])만큼 대비 늘리기와 문턱 낮추기를 줄인다), (2) S5의 DN 문턱에 잡음과 퍼짐으로 정한
//! 문턱 단위를 곱한다([`crate::threshold_unit`]). 흐린 조각 정리(`faint_area_factor` > 1)의 밝기 차 문턱은 잰 잡음 σ다.
//! S2의 결과(화면에 보이는 잡음 제거 영상)와 S5가 보는 밝기 영상은 늘리지 않은 것이다.
//! 잰 값과 실제로 쓴 값은 결과의 [`ImageAnalysis::diagnostics`]에 남는다.
//!
//! # 단계 캐시
//!
//! 단계마다 "그 단계 결과를 정하는 입력들의 지문"(열쇠)을 계산한다. 열쇠는 앞 단계의 열쇠와 그 단계의 설정값,
//! 그 단계가 직접 읽는 입력(영상·마스크·화소 크기)으로 만든다. [`StageCache`]에 같은 열쇠의 결과가 있으면 다시 쓴다.
//!
//! | 단계 | 열쇠에 들어가는 것 |
//! |---|---|
//! | S1 | 영상, (켜져 있으면) 전체 영역 마스크·세기·줄무늬 폭·길이 |
//! | S2 | S1 열쇠, 실제로 쓰는 `h`, template·search 창 |
//! | S3 | S2 열쇠, clip limit, 타일 수, 대비 늘림 값, 약한 단차 강조 때 전체 ROI 마스크 |
//! | S4 | S3 열쇠, 경계 검출 방법, 두 문턱, L2 |
//! | S5 | S4 열쇠, S2 열쇠, 전체 영역 마스크, 영역 나누기 설정(문턱 단위와 흐린 조각 문턱 포함) |
//! | S6 | S5 열쇠, 영역·접합선·cut 마스크, 화소 크기, 시험선 수, 최소 구간 길이, 실제 최소 다리 폭, 걸친 grain 최소 깊이 |
//!
//! 열쇠는 결과가 아니라 입력으로 정하므로, 앞 단계가 다시 계산되면(결과가 우연히 같아도) 뒤 단계도 다시 계산한다.
//! 같은 열쇠면 결과는 비트까지 같다(모든 단계가 결정적이다).

use pg_filter::{nl_means, reduce_vertical_stripes};
use pg_img::{Gray8, Labels, Mask};
use pg_measure::{BondLine, Scale};
use pg_segment::{BasinObserver, SegmentStats, boundary_mask, segment_grains_with_piece_recovery};
use crate::ProcessPreviews;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use crate::contrast::{estimate_contrast, prepare_image, stretch_parameters, threshold_unit};
use crate::diagnostics::{Diagnostics, EdgeDiagnostics, MIX_STD_DN, edge_diagnostics};
use crate::error::PipelineError;
use crate::fingerprint::Fingerprinter;
use crate::measure::{
    Measurements, PartResult, effective_min_bridge_nm, make_scale, measure_resolved,
};
use crate::noise::estimate_noise;
use crate::regions::{PadPart, Regions, resolve};
use crate::rle::RleImage;
use crate::settings::Settings;

/// 열쇠 계산 규칙의 버전. 단계의 계산 방식을 바꾸면 올린다.
const KEY_VERSION: u64 = 4;

/// 분석 단계.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Stage {
    /// S1 커튼 줄무늬 줄이기.
    Destripe,
    /// S2 non-local means 잡음 제거.
    Denoise,
    /// S3 CLAHE 대비 보정.
    Contrast,
    /// S4 Canny 경계.
    Edges,
    /// S5 영역 나누기.
    Segment,
    /// S6 측정.
    Measure,
}

impl Stage {
    /// 모든 단계(실행 순서).
    pub const ALL: [Stage; 6] = [
        Stage::Destripe,
        Stage::Denoise,
        Stage::Contrast,
        Stage::Edges,
        Stage::Segment,
        Stage::Measure,
    ];

    /// 0부터 센 순서(S1 = 0).
    pub fn index(self) -> usize {
        match self {
            Stage::Destripe => 0,
            Stage::Denoise => 1,
            Stage::Contrast => 2,
            Stage::Edges => 3,
            Stage::Segment => 4,
            Stage::Measure => 5,
        }
    }

    /// 영문 식별자.
    pub fn key(self) -> &'static str {
        match self {
            Stage::Destripe => "destripe",
            Stage::Denoise => "denoise",
            Stage::Contrast => "contrast",
            Stage::Edges => "edges",
            Stage::Segment => "segment",
            Stage::Measure => "measure",
        }
    }

    /// 화면에 보이는 한국어 이름.
    pub fn name(self) -> &'static str {
        match self {
            Stage::Destripe => "커튼 줄무늬 줄이기",
            Stage::Denoise => "잡음 제거",
            Stage::Contrast => "대비 보정(CLAHE)",
            Stage::Edges => "경계 찾기",
            Stage::Segment => "영역 나누기",
            Stage::Measure => "측정",
        }
    }
}

/// 단계가 이번 분석에서 어떻게 처리됐는지.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StageStatus {
    /// 새로 계산했다.
    Computed,
    /// 저장해 둔 결과를 다시 썼다.
    Reused,
    /// 설정으로 꺼져 있다(S1 세기 0).
    Off,
    /// 뒤 단계를 다시 써서 이 단계는 필요 없었다.
    NotNeeded,
}

impl StageStatus {
    /// 한국어 이름.
    pub fn name(self) -> &'static str {
        match self {
            StageStatus::Computed => "계산함",
            StageStatus::Reused => "저장한 결과 사용",
            StageStatus::Off => "꺼짐",
            StageStatus::NotNeeded => "필요 없음",
        }
    }
}

/// 단계 하나의 보고. 진행 알림과 결과에 쓴다.
#[derive(Debug, Clone, PartialEq)]
pub struct StageReport {
    /// 단계.
    pub stage: Stage,
    /// 이 단계 결과를 정하는 입력들의 지문(열쇠).
    pub fingerprint: String,
    /// 처리 방식.
    pub status: StageStatus,
    /// 걸린 시간(새로 계산하지 않았으면 0에 가깝다). 결과 수치와 달리 실행마다 다르다.
    pub elapsed: Duration,
}

/// 캐시에 무엇을 들고 있을지.
///
/// 잡음 제거 결과(S2), 번호 지도(S5, run-length 압축), 측정 결과(S6)는 늘 보관한다.
/// 나머지는 다시 계산하는 시간이 짧아(3072x2048에서 CLAHE 약 20 ms, Canny 약 20~50 ms) 기본으로 버린다.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CachePolicy {
    /// 줄무늬를 줄인 영상(S1)을 보관할지. 잡음 제거 설정만 바꿀 때 S1을 다시 하지 않는다. 기본 켬.
    pub keep_destriped: bool,
    /// 대비 보정 결과(S3)를 보관할지. 기본 끔.
    pub keep_contrast: bool,
    /// Canny 경계(S4, run-length 압축)를 보관할지. 기본 끔.
    pub keep_edges: bool,
}

impl Default for CachePolicy {
    fn default() -> Self {
        CachePolicy {
            keep_destriped: true,
            keep_contrast: false,
            keep_edges: false,
        }
    }
}

impl CachePolicy {
    /// 모든 단계를 보관한다(메모리를 더 쓰고 다시 계산을 가장 적게 한다).
    pub fn keep_all() -> CachePolicy {
        CachePolicy {
            keep_destriped: true,
            keep_contrast: true,
            keep_edges: true,
        }
    }
}

/// 영역 나누기 결과(압축 보관).
#[derive(Debug, Clone)]
struct SegCached {
    previews: Option<ProcessPreviews>,
    labels: RleImage,
    boundaries: RleImage,
    n_regions: u32,
    stats: SegmentStats,
    edge_diag: EdgeDiagnostics,
}

/// 이미지 한 장의 단계별 캐시. 호출자가 이미지마다 하나씩 들고 있다가 [`analyze`]에 넘긴다.
///
/// 단계마다 가장 최근 결과 하나만 보관한다(열쇠가 바뀌면 덮어쓴다).
#[derive(Debug, Clone, Default)]
pub struct StageCache {
    capture_previews: bool,
    policy: CachePolicy,
    destriped: Option<(String, Gray8)>,
    denoised: Option<(String, Gray8)>,
    contrast: Option<(String, Gray8)>,
    edges: Option<(String, RleImage)>,
    segmented: Option<(String, SegCached)>,
    measured: Option<(String, Measurements)>,
    runs: [u32; 6],
}

impl StageCache {
    /// 화면에서 분석한 이미지의 중간 상태를 다음 분할 때까지 보관한다.
    pub fn for_results_view() -> Self {
        Self { capture_previews: true, ..Self::default() }
    }

    pub fn previews_for(&self, analysis: &ImageAnalysis) -> Option<&ProcessPreviews> {
        let (key, seg) = self.segmented.as_ref()?;
        if key != &analysis.stage(Stage::Segment)?.fingerprint {
            return None;
        }
        seg.previews.as_ref()
    }

    /// 빈 캐시.
    pub fn new(policy: CachePolicy) -> StageCache {
        StageCache {
            policy,
            ..StageCache::default()
        }
    }

    /// 보관 방침.
    pub fn policy(&self) -> CachePolicy {
        self.policy
    }

    /// 단계별로 실제 계산한 횟수(S1부터). 시험과 화면의 "다시 계산한 단계" 표시에 쓴다.
    pub fn run_counts(&self) -> [u32; 6] {
        self.runs
    }

    /// 한 단계를 실제 계산한 횟수.
    pub fn run_count(&self, stage: Stage) -> u32 {
        self.runs[stage.index()]
    }

    /// 보관한 결과를 모두 버린다(계산 횟수는 남긴다).
    pub fn clear(&mut self) {
        self.destriped = None;
        self.denoised = None;
        self.contrast = None;
        self.edges = None;
        self.segmented = None;
        self.measured = None;
    }

    /// 잡음 제거 결과(있으면). 화면에서 겹쳐 볼 바탕으로 쓸 수 있다.
    pub fn denoised(&self) -> Option<&Gray8> {
        self.denoised.as_ref().map(|(_, g)| g)
    }

    /// Full-resolution contrast image from the most recent cached analysis, if retained.
    pub fn contrast_image(&self) -> Option<&Gray8> {
        self.contrast.as_ref().map(|(_, image)| image)
    }

    /// Detector output before watershed from the most recent cached analysis, if retained.
    pub fn detected_edges(&self) -> Option<Mask> {
        self.edges.as_ref().map(|(_, edges)| edges.to_mask())
    }

    /// 보관한 자료의 대략의 바이트 수.
    pub fn approx_bytes(&self) -> usize {
        let g = |o: &Option<(String, Gray8)>| o.as_ref().map_or(0, |(_, g)| g.data.len());
        g(&self.destriped)
            + g(&self.denoised)
            + g(&self.contrast)
            + self.edges.as_ref().map_or(0, |(_, r)| r.approx_bytes())
            + self.segmented.as_ref().map_or(0, |(_, s)| {
                s.labels.approx_bytes() + s.boundaries.approx_bytes()
                    + s.previews.as_ref().map_or(0, ProcessPreviews::bytes)
            })
            + self.measured.as_ref().map_or(0, |(_, m)| {
                m.cut_labels.as_ref().map_or(0, RleImage::approx_bytes)
            })
    }
}

/// 단계 계산 횟수를 하나 늘린다.
fn bump(runs: &mut [u32; 6], stage: Stage) {
    let c = &mut runs[stage.index()];
    *c = c.saturating_add(1);
}

/// 분석 입력.
#[derive(Debug, Clone, Copy)]
pub struct AnalysisInput<'a> {
    /// 8비트 영상(데이터 바를 잘라 낸 것).
    pub image: &'a Gray8,
    /// 분석 영역.
    pub regions: &'a Regions,
    /// 접합선(있으면 접합 쌍, 없으면 단독 pad).
    pub bond_line: Option<BondLine>,
    /// 화소 폭(nm).
    pub px_w_nm: f64,
    /// 화소 높이(nm). CASE 2의 세로 보정(1/sin 52°)이 이미 들어간 값. 이 crate는 보정을 더하지 않는다.
    pub px_h_nm: f64,
    /// 분석 설정.
    pub settings: &'a Settings,
    /// 비교 묶음에서 가장 큰 화소 크기(nm). 최소 다리 폭을 `max(설정값, 3 x 이 값)`으로 올리는 데 쓴다.
    /// 없으면 이 이미지의 가로 화소 크기.
    pub group_max_px_nm: Option<f64>,
}

/// 실행 방법: 스레드 수, 취소 깃발, 진행 알림. 기본값은 스레드 자동(0), 취소·알림 없음.
#[derive(Default)]
pub struct RunOptions<'a> {
    /// 잡음 제거에 쓸 스레드 수. 0이면 이 PC의 논리 코어 수. 몇을 주든 결과는 같다.
    pub threads: usize,
    /// 켜지면(참) 다음 단계를 시작하기 전에 [`PipelineError::Cancelled`]로 멈춘다. 계산 중인 단계는 끝까지 간다.
    /// 멈추기 전에 끝난 단계의 결과는 캐시에 남아 다음 분석에서 다시 쓴다.
    pub cancel: Option<&'a AtomicBool>,
    /// 단계가 끝날 때마다(다시 쓰거나 건너뛴 단계 포함, S1부터 차례로) 불린다.
    pub progress: Option<&'a mut dyn FnMut(&StageReport)>,
}

impl RunOptions<'_> {
    /// 스레드 수만 정한 실행 방법.
    pub fn with_threads(threads: usize) -> Self {
        RunOptions {
            threads,
            ..RunOptions::default()
        }
    }
}

/// 이미지 한 장의 분석 결과.
#[derive(Debug, Clone, PartialEq)]
pub struct ImageAnalysis {
    /// 쓴 설정의 지문.
    pub settings_fingerprint: String,
    /// 입력 영상의 지문.
    pub image_fingerprint: String,
    /// 분석 영역과 접합선의 지문([`Regions::fingerprint`]).
    pub regions_fingerprint: String,
    /// 단계별 보고(S1부터 6개): 지문, 처리 방식, 걸린 시간.
    pub stages: Vec<StageReport>,
    /// 화소 크기.
    pub scale: Scale,
    /// 접합선(접합 쌍만).
    pub bond_line: Option<BondLine>,
    /// Canny에 쓴 `(낮은 문턱, 높은 문턱)`.
    pub canny_thresholds: (f64, f64),
    /// CLAHE에 쓴 타일 수 `(가로, 세로)`.
    pub clahe_tiles: (u32, u32),
    /// 영역 나누기로 나온 영역 수(접합선으로 자르기 전).
    pub n_regions: u32,
    /// 영역 나누기의 단계별 통계.
    pub segment_stats: SegmentStats,
    /// 번호 지도(접합선으로 자르기 전, run-length 압축). [`ImageAnalysis::labels`]로 푼다.
    pub labels_rle: RleImage,
    /// grain 경계 마스크(겹쳐 그리기용, 압축). 한 가지 색으로 그린다. [`ImageAnalysis::boundary_mask`]로 푼다.
    pub boundaries_rle: RleImage,
    /// 측정 결과(부위별 절편·ECD, 접합면 지표).
    pub measurements: Measurements,
    /// 진단 값(잡음, 밝기 퍼짐, 실제로 쓴 세기·문턱 단위, 경계 진단). 설정 안내는 [`Diagnostics::hints`].
    pub diagnostics: Diagnostics,
}

impl ImageAnalysis {
    /// 부위 결과.
    pub fn part(&self, part: PadPart) -> Option<&PartResult> {
        self.measurements.part(part)
    }

    /// 번호 지도(자르기 전)를 푼다.
    pub fn labels(&self) -> Labels {
        self.labels_rle.to_labels()
    }

    /// 경계 마스크를 푼다(경계 화소 1).
    pub fn boundary_mask(&self) -> Mask {
        self.boundaries_rle.to_mask()
    }

    /// 단계 보고.
    pub fn stage(&self, stage: Stage) -> Option<&StageReport> {
        self.stages.iter().find(|r| r.stage == stage)
    }

    /// 모든 단계에 걸린 시간의 합.
    pub fn total_elapsed(&self) -> Duration {
        self.stages.iter().map(|r| r.elapsed).sum()
    }

    /// 시간을 뺀 결과가 같은지(결정성 시험용). 걸린 시간과 처리 방식(계산함/다시 씀)만 무시한다.
    pub fn same_result(&self, other: &ImageAnalysis) -> bool {
        let strip = |a: &ImageAnalysis| {
            let mut c = a.clone();
            for r in &mut c.stages {
                r.elapsed = Duration::ZERO;
                r.status = StageStatus::Computed;
            }
            c
        };
        strip(self) == strip(other)
    }
}

fn check_image(img: &Gray8) -> Result<(), PipelineError> {
    if img.w == 0 || img.h == 0 {
        return Err(PipelineError::EmptyImage);
    }
    if img.w.checked_mul(img.h) != Some(img.data.len()) {
        return Err(PipelineError::BadImage {
            w: img.w,
            h: img.h,
            len: img.data.len(),
        });
    }
    Ok(())
}

/// 단계 열쇠들.
struct Keys {
    k: [String; 6],
}

/// 영상에서 재어 정한 값들(열쇠에 들어간다).
#[derive(Debug, Clone, Copy)]
struct Derived {
    /// CLAHE 타일 수.
    tiles: (u32, u32),
    /// Canny 두 문턱.
    thresholds: (f64, f64),
    /// 실제 최소 다리 폭(nm).
    min_bridge_nm: f64,
    /// 실제로 쓰는 잡음 제거 세기.
    denoise_h: f64,
    /// CLAHE 앞에서 늘릴 때의 (가운데 밝기, 늘림 배수).
    stretch: Option<(f64, f64)>,
    /// 영역 나누기의 DN 문턱에 곱하는 단위.
    unit: f64,
    /// 흐린 조각 정리의 밝기 차 문턱(잰 잡음).
    faint_noise: Option<f64>,
}

fn compute_keys(
    input: &AnalysisInput<'_>,
    image_fp: &str,
    regions_fp: &str,
    derived: &Derived,
    edge_mask: Option<&Mask>,
) -> Keys {
    let Derived {
        tiles,
        thresholds,
        min_bridge_nm,
        denoise_h,
        stretch,
        unit,
        faint_noise,
    } = *derived;
    let s = input.settings;
    let mut full_fp = Fingerprinter::new();
    full_fp.mask(&input.regions.full);
    let full_fp = full_fp.finish();

    let mut f = Fingerprinter::new();
    f.str("S1").u64(KEY_VERSION).child(image_fp);
    match s.destripe_params() {
        None => {
            f.bool(false);
        }
        Some(p) => {
            f.bool(true)
                .child(&full_fp)
                .f32(p.strength)
                .u64(u64::from(p.max_stripe_width))
                .u64(u64::from(p.min_stripe_length))
                .str("median");
        }
    }
    let k1 = f.finish();

    let mut f = Fingerprinter::new();
    f.str("S2")
        .u64(KEY_VERSION)
        .child(&k1)
        .f32(denoise_h as f32)
        .u64(u64::from(s.nlm_template_window))
        .u64(u64::from(s.nlm_search_window));
    let k2 = f.finish();

    let mut f = Fingerprinter::new();
    f.str("S3")
        .u64(KEY_VERSION)
        .child(&k2)
        .f64(s.clahe_clip_limit)
        .u64(u64::from(tiles.0))
        .u64(u64::from(tiles.1));
    // 대비 맞춤으로 CLAHE 앞에서 늘릴 때의 (가운데 밝기, 늘림 배수).
    match stretch {
        None => {
            f.bool(false);
        }
        Some((center, gain)) => {
            f.bool(true).f64(center).f64(gain);
        }
    }
    if s.enhance_weak_steps {
        f.str("weak_steps_v1").child(&full_fp);
    }
    let k3 = f.finish();

    let mut f = Fingerprinter::new();
    f.str("S4")
        .u64(KEY_VERSION)
        .child(&k3)
        .f64(thresholds.0)
        .f64(thresholds.1)
        .bool(s.canny_l2);
    if let Some(mask) = edge_mask {
        f.str("external_edge_mask");
        f.mask(mask);
    } else if s.edge_method != crate::EdgeMethod::Canny {
        f.str(s.edge_method.id());
        if let Some(id) = &s.checkpoint_sha256 {
            f.str(id);
        }
        if let Some(cutoff) = s.edge_method.ds_threshold(s.edge_sensitivity) {
            f.f64(cutoff).child(&full_fp);
        } else if s.edge_method == crate::EdgeMethod::R3DsPair {
            f.str("r3_ds_pair_0.4").child(&full_fp);
        }
    }
    let k4 = f.finish();

    let p = s.segment_params_scaled(unit, faint_noise);
    let mut f = Fingerprinter::new();
    f.str("S5")
        .u64(KEY_VERSION)
        .child(&k4)
        .child(&k2)
        .child(&full_fp)
        .u64(u64::from(p.edge_dilate))
        .f32(p.seed_h)
        .bool(s.restore_enclosed_pieces)
        .u64(u64::from(p.min_area_px))
        .bool(p.merge_weak)
        .f32(p.weak_contrast)
        .f32(p.weak_support)
        .bool(p.keep_twin_bands)
        .f32(p.twin_min_contrast)
        .u64(u64::from(p.tiny_area_px))
        .u64(u64::from(p.edge_margin))
        .f32(p.flat_contrast)
        .f32(p.rough_factor)
        .f32(p.min_area_rel)
        .f32(p.contrast_scale)
        .f32(p.faint_area_factor)
        .f32(p.faint_contrast);
    // 접합선은 영역 나누기에 쓰지 않으므로 S5 열쇠에 넣지 않는다(접합선만 옮기면 S5를 다시 쓴다).
    let k5 = f.finish();

    let mut f = Fingerprinter::new();
    f.str("S6")
        .u64(KEY_VERSION)
        .child(&k5)
        .child(regions_fp)
        .f64(input.px_w_nm)
        .f64(input.px_h_nm)
        .u64(u64::from(s.lines_per_dir))
        .u64(u64::from(s.min_run_px))
        .f64(min_bridge_nm)
        .u64(u64::from(s.bridge_min_depth_px));
    let k6 = f.finish();

    Keys {
        k: [k1, k2, k3, k4, k5, k6],
    }
}

/// 진행 알림과 보고 목록을 함께 다룬다.
struct Reporter<'o, 'a> {
    opts: &'o mut RunOptions<'a>,
    reports: Vec<StageReport>,
}

impl Reporter<'_, '_> {
    fn check_cancel(&self) -> Result<(), PipelineError> {
        if self.opts.cancel.is_some_and(|c| c.load(Ordering::Relaxed)) {
            Err(PipelineError::Cancelled)
        } else {
            Ok(())
        }
    }

    fn report(&mut self, stage: Stage, key: &str, status: StageStatus, elapsed: Duration) {
        let r = StageReport {
            stage,
            fingerprint: key.to_string(),
            status,
            elapsed,
        };
        if let Some(cb) = self.opts.progress.as_mut() {
            cb(&r);
        }
        self.reports.push(r);
    }
}

/// 이미지 한 장을 설정대로 분석한다. 같은 열쇠의 단계 결과가 `cache`에 있으면 다시 쓴다.
///
/// 받는 것: 입력([`AnalysisInput`]), 이 이미지의 캐시, 실행 방법(스레드 수, 취소 깃발, 진행 알림).
///
/// 돌려주는 것: [`ImageAnalysis`]. 같은 입력·설정이면 스레드 수, 캐시 상태, 실행 순서와 상관없이 같은 값이다
/// (걸린 시간과 처리 방식만 다르다. [`ImageAnalysis::same_result`]).
///
/// 오류: 영상이 비었거나 마스크 크기가 영상과 다를 때, 영역이 비었거나 너무 작을 때, 설정값이 범위 밖일 때,
/// 화소 크기가 올바르지 않을 때, 취소됐을 때([`PipelineError::Cancelled`]). 오류가 나도 캐시는 망가지지 않는다.
pub fn analyze(
    input: &AnalysisInput<'_>,
    cache: &mut StageCache,
    opts: &mut RunOptions<'_>,
) -> Result<ImageAnalysis, PipelineError> {
    analyze_inner(input, cache, opts, Detector::Builtin)
}

/// The model receives the contrast image, full ROI and score cutoff, and returns one mask byte per pixel.
pub type DsDetector = dyn Fn(crate::EdgeMethod, &Gray8, &Mask, f64) -> Result<Vec<u8>, String> + Send + Sync;

/// Receives the original field, its S3 contrast image, and the full ROI in identical coordinates.
pub type PairSegmenter = dyn Fn(&Gray8, &Gray8, &Mask) -> Result<Vec<u32>, String> + Send + Sync;

#[derive(Clone, Copy)]
enum Detector<'a> {
    Builtin,
    Mask(&'a Mask),
    Ds(&'a DsDetector),
    Pair(&'a PairSegmenter),
}

pub fn analyze_with_pair_segmenter(
    input: &AnalysisInput<'_>,
    cache: &mut StageCache,
    opts: &mut RunOptions<'_>,
    segmenter: &PairSegmenter,
) -> Result<ImageAnalysis, PipelineError> {
    analyze_inner(input, cache, opts, Detector::Pair(segmenter))
}

fn pair_labels(ids: Vec<u32>, roi: &Mask) -> Result<(Labels, u32), PipelineError> {
    let labels = Labels::from_vec(roi.w, roi.h, ids)
        .map_err(|_| PipelineError::DsInference("R3 영역 지도의 크기가 ROI와 다릅니다.".into()))?;
    let mut max_id = 0;
    let mut area = 0usize;
    for (&id, &inside) in labels.data.iter().zip(&roi.data) {
        if (id != 0) != (inside != 0) {
            return Err(PipelineError::DsInference("R3 영역 지도가 ROI와 일치하지 않습니다.".into()));
        }
        max_id = max_id.max(id);
        area += usize::from(inside != 0);
    }
    if max_id == 0 || max_id as usize > area {
        return Err(PipelineError::DsInference("R3 영역 번호가 ROI 화소 수 범위를 벗어났습니다.".into()));
    }
    // Merged basins can leave gaps. Count distinct IDs while retaining the
    // worker's exact labels for the cache, measurements and training exports.
    let mut seen = vec![false; max_id as usize];
    for &id in &labels.data {
        if id > 0 { seen[(id - 1) as usize] = true; }
    }
    let count = seen.into_iter().filter(|&used| used).count() as u32;
    Ok((labels, count))
}

pub fn analyze_with_ds_detector(
    input: &AnalysisInput<'_>,
    cache: &mut StageCache,
    opts: &mut RunOptions<'_>,
    detector: &DsDetector,
) -> Result<ImageAnalysis, PipelineError> {
    analyze_inner(input, cache, opts, Detector::Ds(detector))
}

/// Run the same watershed and measurements using a full-resolution detector mask.
/// Nonzero pixels mark boundaries. The cache key includes the supplied mask.
pub fn analyze_with_edge_mask(
    input: &AnalysisInput<'_>,
    edge_mask: &Mask,
    cache: &mut StageCache,
    opts: &mut RunOptions<'_>,
) -> Result<ImageAnalysis, PipelineError> {
    analyze_inner(input, cache, opts, Detector::Mask(edge_mask))
}

fn analyze_inner(
    input: &AnalysisInput<'_>,
    cache: &mut StageCache,
    opts: &mut RunOptions<'_>,
    detector: Detector<'_>,
) -> Result<ImageAnalysis, PipelineError> {
    // ---- 검사(무거운 계산 전에 모두) ----
    let settings = input.settings;
    settings.validate()?;
    let pair = settings.edge_method == crate::EdgeMethod::R3DsPair;
    if pair != matches!(detector, Detector::Pair(_)) {
        return Err(PipelineError::DsInference("R3 분석에는 영역 분할 모델이 필요합니다.".into()));
    }
    let image = input.image;
    check_image(image)?;
    let (w, h) = (image.w, image.h);
    if let Detector::Mask(mask) = detector {
        if !image.same_size(mask) {
            return Err(PipelineError::SizeMismatch {
                what: "external edge mask",
                expected: (w, h),
                actual: (mask.w, mask.h),
            });
        }
        check_image(mask)?;
    }
    let scale = make_scale(input.px_w_nm, input.px_h_nm)?;
    let parts = resolve(input.regions, input.bond_line.as_ref(), w, h)?;
    let min_bridge = effective_min_bridge_nm(settings, &scale, input.group_max_px_nm)?;
    let thresholds = settings.canny_thresholds()?;
    let tiles = settings.clahe_tiles(w, h);

    let mut img_fp = Fingerprinter::new();
    img_fp.gray8(image);
    let image_fp = img_fp.finish();
    let regions_fp = input.regions.fingerprint(input.bond_line.as_ref());
    // 잡음 맞춤이 켜져 있으면 원본 영상의 분석 영역에서 잡음을 재어 잡음 제거 세기를 정한다
    // (세로 방향 차로 재므로 커튼 줄무늬를 줄이기 전에 재도 된다).
    let noise_est = if settings.denoise_adapt > 0.0
        || settings.contrast_adapt
        || settings.faint_area_factor > 1.0
    {
        estimate_noise(image, &input.regions.full)
    } else {
        None
    };
    let noise = noise_est.map(|e| e.sigma_dn);
    // 대비를 늘릴 때의 하한에 쓰는 잡음: 이웃 화소끼리 지나치게 닮은 영상(키우거나 흐려진 그림)에서는 화소 잡음이
    // 작게 재지므로 굵은 잡음 배수를 곱한 값을 쓴다([`crate::NoiseEstimate::effective_dn`]).
    let stretch_noise = noise_est.map(|e| e.effective_dn());
    let denoise_h = settings.effective_denoise_h(noise);
    // 대비 맞춤이 켜져 있으면 원본 영상의 분석 영역에서 밝기 퍼짐을 재어 대비 배수를 정한다.
    let contrast = if settings.contrast_adapt {
        estimate_contrast(image, &input.regions.full)
    } else {
        None
    };
    let enlarged_w = noise_est.map_or(0.0, |e| e.enlarged_weight());
    let (contrast_f, stretch) = stretch_parameters(contrast, stretch_noise, enlarged_w);
    // 흐린 조각 정리의 문턱은 잰 잡음 σ를 0.5 DN 단위로 맞춘 값이다(영역을 조금 고쳐도 그대로이게).
    let faint_noise = if settings.faint_area_factor > 1.0 {
        noise.map(|v| (v * 2.0).round() / 2.0)
    } else {
        None
    };
    // 영역 나누기의 DN 문턱에 곱하는 단위(잡음과 퍼짐의 기하 평균 꼴).
    let unit = if settings.contrast_adapt {
        threshold_unit(contrast.map(|(spread, _)| spread), noise)
    } else {
        1.0
    };
    // 키우거나 흐려진 그림에서는 문턱도 낮추지 않는다(낮추는 쪽 단위만 1 쪽으로 당긴다. 0.05 단위).
    let unit = if unit < 1.0 && enlarged_w > 0.0 {
        ((unit + enlarged_w * (1.0 - unit)) * 20.0).round() / 20.0
    } else {
        unit
    };
    let seg_params = settings.segment_params_scaled(unit, faint_noise);
    let keys = compute_keys(
        input,
        &image_fp,
        &regions_fp,
        &Derived {
            tiles,
            thresholds,
            min_bridge_nm: min_bridge,
            denoise_h,
            stretch,
            unit,
            faint_noise,
        },
        match detector { Detector::Mask(mask) => Some(mask), _ => None },
    );
    let [k1, k2, k3, k4, k5, k6] = &keys.k;

    // ---- 무엇을 계산할지 ----
    let hit = |slot: Option<&String>, key: &String| slot.is_some_and(|k| k == key);
    let need6 = !hit(cache.measured.as_ref().map(|(k, _)| k), k6);
    let need5 = !hit(cache.segmented.as_ref().map(|(k, _)| k), k5);
    // A cached edge preview cannot reconstruct the pair segmenter's region identities.
    let need4 = need5 && (pair || cache.capture_previews || !hit(cache.edges.as_ref().map(|(k, _)| k), k4));
    let need3 = need4 && !hit(cache.contrast.as_ref().map(|(k, _)| k), k3);
    let have2 = hit(cache.denoised.as_ref().map(|(k, _)| k), k2);
    // S2 결과는 S3(대비 보정)과 S5(영역 나누기의 밝기 영상)가 쓴다.
    let use2 = need3 || need5;
    let need2 = use2 && !have2;
    let destripe = settings.destripe_params();
    let need1 = need2 && destripe.is_some() && !hit(cache.destriped.as_ref().map(|(k, _)| k), k1);

    let mut rep = Reporter {
        opts,
        reports: Vec::with_capacity(6),
    };
    let threads = rep.opts.threads;

    // ---- S1 ----
    let mut destriped_local: Option<Gray8> = None;
    match &destripe {
        None => rep.report(Stage::Destripe, k1, StageStatus::Off, Duration::ZERO),
        Some(params) => {
            if need1 {
                rep.check_cancel()?;
                let t = Instant::now();
                let out = reduce_vertical_stripes(image, Some(&input.regions.full), params)?;
                bump(&mut cache.runs, Stage::Destripe);
                if cache.policy.keep_destriped {
                    cache.destriped = Some((k1.clone(), out));
                } else {
                    cache.destriped = None;
                    destriped_local = Some(out);
                }
                rep.report(Stage::Destripe, k1, StageStatus::Computed, t.elapsed());
            } else if need2 {
                rep.report(Stage::Destripe, k1, StageStatus::Reused, Duration::ZERO);
            } else {
                rep.report(Stage::Destripe, k1, StageStatus::NotNeeded, Duration::ZERO);
            }
        }
    }

    // ---- S2 ----
    if need2 {
        rep.check_cancel()?;
        let t = Instant::now();
        let src: &Gray8 = if destripe.is_none() {
            image
        } else if let Some(local) = destriped_local.as_ref() {
            local
        } else {
            match cache.destriped.as_ref() {
                Some((k, g)) if k == k1 => g,
                _ => {
                    return Err(PipelineError::CacheCorrupt {
                        stage: "줄무늬 줄이기",
                    });
                }
            }
        };
        let out = nl_means(
            src,
            denoise_h as f32,
            settings.nlm_template_window,
            settings.nlm_search_window,
            threads,
        )?;
        drop(destriped_local);
        bump(&mut cache.runs, Stage::Denoise);
        cache.denoised = Some((k2.clone(), out));
        rep.report(Stage::Denoise, k2, StageStatus::Computed, t.elapsed());
    } else if use2 {
        rep.report(Stage::Denoise, k2, StageStatus::Reused, Duration::ZERO);
    } else {
        rep.report(Stage::Denoise, k2, StageStatus::NotNeeded, Duration::ZERO);
    }

    // S2 결과의 참조(S3·S5에서 쓴다).
    let denoised: Option<&Gray8> = if use2 {
        match cache.denoised.as_ref() {
            Some((k, g)) if k == k2 => Some(g),
            _ => {
                return Err(PipelineError::CacheCorrupt {
                    stage: "잡음 제거"
                });
            }
        }
    } else {
        None
    };

    // ---- S3 ----
    // 아래에서는 `denoised`가 `cache.denoised`를 빌리고 있으므로 캐시의 다른 필드만 직접 고친다.
    let mut contrast_local: Option<Gray8> = None;
    if need3 {
        rep.check_cancel()?;
        let t = Instant::now();
        let src = denoised.ok_or(PipelineError::CacheCorrupt {
            stage: "잡음 제거"
        })?;
        let out = prepare_image(src, &input.regions.full, settings, stretch)?;
        bump(&mut cache.runs, Stage::Contrast);
        if cache.policy.keep_contrast {
            cache.contrast = Some((k3.clone(), out));
        } else {
            cache.contrast = None;
            contrast_local = Some(out);
        }
        rep.report(Stage::Contrast, k3, StageStatus::Computed, t.elapsed());
    } else if need4 {
        rep.report(Stage::Contrast, k3, StageStatus::Reused, Duration::ZERO);
    } else {
        rep.report(Stage::Contrast, k3, StageStatus::NotNeeded, Duration::ZERO);
    }

    // ---- S4 ----
    let mut edges_local: Option<Mask> = None;
    let mut pair_regions = None;
    let mut previews = None;
    if need4 {
        rep.check_cancel()?;
        let t = Instant::now();
        let src: &Gray8 = if let Some(g) = contrast_local.as_ref() {
            g
        } else {
            match cache.contrast.as_ref() {
                Some((k, g)) if k == k3 => g,
                _ => {
                    return Err(PipelineError::CacheCorrupt {
                        stage: "대비 보정"
                    });
                }
            }
        };
        let out = match (detector, settings.edge_method.ds_threshold(settings.edge_sensitivity)) {
            (Detector::Mask(mask), _) => mask.clone(),
            (Detector::Pair(segment), _) => {
                let roi = &input.regions.full;
                let ids = segment(image, src, roi).map_err(PipelineError::DsInference)?;
                let regions = pair_labels(ids, roi)?;
                let edges = boundary_mask(&regions.0, false)?;
                pair_regions = Some(regions);
                edges
            }
            (Detector::Ds(detect), Some(cutoff)) => {
                let bytes = detect(settings.edge_method, src, &input.regions.full, cutoff)
                    .map_err(PipelineError::DsInference)?;
                if bytes.iter().any(|&v| v > 1) {
                    return Err(PipelineError::DsInference("경계 마스크에 0과 1 이외의 값이 있습니다.".into()));
                }
                Mask::from_vec(w, h, bytes)
                    .map_err(|_| PipelineError::DsInference("경계 마스크의 크기가 영상과 다릅니다.".into()))?
            }
            _ => settings.edge_method.detect(src, thresholds.0, thresholds.1, settings.canny_l2)?,
        };
        // The native process viewer requires the watershed seeds and basins.
        if cache.capture_previews && !pair {
            previews = Some(ProcessPreviews::capture(src, &out));
        }
        bump(&mut cache.runs, Stage::Edges);
        if cache.policy.keep_edges {
            let r = RleImage::from_mask(&out).ok_or(PipelineError::CacheCorrupt {
                stage: "경계 찾기",
            })?;
            cache.edges = Some((k4.clone(), r));
        } else {
            cache.edges = None;
        }
        edges_local = Some(out);
        rep.report(Stage::Edges, k4, StageStatus::Computed, t.elapsed());
    } else if need5 {
        let decoded = match cache.edges.as_ref() {
            Some((k, r)) if k == k4 => r.to_mask(),
            _ => {
                return Err(PipelineError::CacheCorrupt {
                    stage: "경계 찾기"
                });
            }
        };
        edges_local = Some(decoded);
        rep.report(Stage::Edges, k4, StageStatus::Reused, Duration::ZERO);
    } else {
        rep.report(Stage::Edges, k4, StageStatus::NotNeeded, Duration::ZERO);
    }
    drop(contrast_local);

    // ---- S5 ----
    let labels: Labels;
    if need5 {
        rep.check_cancel()?;
        let t = Instant::now();
        let intensity = denoised.ok_or(PipelineError::CacheCorrupt {
            stage: "잡음 제거"
        })?;
        let edges = edges_local.as_ref().ok_or(PipelineError::CacheCorrupt {
            stage: "경계 찾기",
        })?;
        // 분석 영역 전체를 이온 영상만으로 한 번 나눈다. 접합 쌍이어도 접합선은 씨앗·번호·합치기에 쓰지 않는다
        // (Kumar 2026 §2.3: grain은 이온 영상에서, 접합선은 측정에만). 접합선은 S6에서 위·아래 자르기와
        // BIF·GPD에만 쓴다. 그래서 접합선만 옮기면 grain 지도는 그대로다.
        let native_boundary;
        let (region_labels, n_regions, stats, bmask) = if pair {
            let (labels, count) = pair_regions.ok_or(PipelineError::CacheCorrupt { stage: "R3 영역 나누기" })?;
            (labels, count, SegmentStats::default(), edges)
        } else {
            let seg = segment_grains_with_piece_recovery(
                intensity, edges, &input.regions.full, &seg_params, settings.restore_enclosed_pieces,
                previews.as_mut().map(|view| view as &mut dyn BasinObserver),
            )?;
            native_boundary = boundary_mask(&seg.labels, false)?;
            (seg.labels, seg.n_regions, seg.stats, &native_boundary)
        };
        let corrupt = PipelineError::CacheCorrupt {
            stage: "영역 나누기",
        };
        let cached = SegCached {
            previews,
            labels: RleImage::from_labels(&region_labels).ok_or(corrupt.clone())?,
            boundaries: RleImage::from_mask(bmask).ok_or(corrupt)?,
            n_regions,
            stats,
            // The worker returns regions only. Comparing their derived outlines with
            // themselves would falsely report perfect independent edge support.
            edge_diag: if pair {
                EdgeDiagnostics::default()
            } else {
                edge_diagnostics(edges, &input.regions.full, bmask, Some((&region_labels, intensity, MIX_STD_DN * unit)))?
            },
        };
        labels = region_labels;
        bump(&mut cache.runs, Stage::Segment);
        cache.segmented = Some((k5.clone(), cached));
        rep.report(Stage::Segment, k5, StageStatus::Computed, t.elapsed());
    } else {
        labels = match cache.segmented.as_ref() {
            Some((k, s)) if k == k5 => s.labels.to_labels(),
            _ => {
                return Err(PipelineError::CacheCorrupt {
                    stage: "영역 나누기",
                });
            }
        };
        rep.report(Stage::Segment, k5, StageStatus::Reused, Duration::ZERO);
    }
    drop(edges_local);

    // ---- S6 ----
    let measurements = if need6 {
        rep.check_cancel()?;
        let t = Instant::now();
        let m = measure_resolved(
            &labels,
            &parts,
            input.regions,
            input.bond_line.as_ref(),
            &scale,
            settings,
            min_bridge,
        )?;
        bump(&mut cache.runs, Stage::Measure);
        cache.measured = Some((k6.clone(), m.clone()));
        rep.report(Stage::Measure, k6, StageStatus::Computed, t.elapsed());
        m
    } else {
        let m = match cache.measured.as_ref() {
            Some((k, m)) if k == k6 => m.clone(),
            _ => return Err(PipelineError::CacheCorrupt { stage: "측정" }),
        };
        rep.report(Stage::Measure, k6, StageStatus::Reused, Duration::ZERO);
        m
    };

    let seg = match cache.segmented.as_ref() {
        Some((k, s)) if k == k5 => s,
        _ => {
            return Err(PipelineError::CacheCorrupt {
                stage: "영역 나누기",
            });
        }
    };
    let mean_intercept_px = measurements.mean_intercept_px();
    Ok(ImageAnalysis {
        settings_fingerprint: settings.fingerprint(),
        image_fingerprint: image_fp,
        regions_fingerprint: regions_fp,
        stages: rep.reports,
        scale,
        bond_line: input.bond_line,
        canny_thresholds: thresholds,
        clahe_tiles: tiles,
        n_regions: seg.n_regions,
        segment_stats: seg.stats,
        labels_rle: seg.labels.clone(),
        boundaries_rle: seg.boundaries.clone(),
        measurements,
        diagnostics: Diagnostics {
            noise_dn: noise,
            contrast_dn: contrast.map(|(spread, _)| spread),
            denoise_h,
            contrast_factor: contrast_f,
            threshold_unit: unit,
            edges: seg.edge_diag,
            noise_stretch_dn: stretch_noise,
            noise_all_pairs_dn: noise_est.map(|e| e.plain_dn),
            noise_near_ratio: noise_est.and_then(|e| e.near_ratio),
            mean_intercept_px,
        },
    })
}

/// 캐시 없이 처음부터 분석한다(새 캐시를 만들어 [`analyze`]를 부른다).
pub fn analyze_fresh(
    input: &AnalysisInput<'_>,
    opts: &mut RunOptions<'_>,
) -> Result<ImageAnalysis, PipelineError> {
    let mut cache = StageCache::new(CachePolicy::default());
    analyze(input, &mut cache, opts)
}
