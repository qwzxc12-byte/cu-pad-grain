//! 경계 인식과 측정(절편, ECD, BIF·GPD) 평가.
//!
//! 합성 이미지 한 장을 분석 흐름(`pg_pipeline::analyze`)에 넣고 답과 견준 수치를 낸다.
//!
//! **참값의 정의.** 합성 이미지의 참값은 언제나 "답의 번호 지도와 답의 영역에 분석 흐름의 측정 단계와
//! 똑같은 계산(`pg_pipeline::measure_labels`: 같은 시험선, 같은 끝 규칙, 같은 최소 다리 폭)을 적용한 값"이다.
//! `pg_synth`의 연속 좌표 값이나 설계값은 참값으로 쓰지 않는다(화소 격자 때문에 0.6~2.3% 다르다).
//! 다만 접합면 지표(BIF·GPD)의 참값은 [`crate::bond_truth`]의 물리적 참값이다: 걸친 grain은 실제 접합면을
//! 넘은 grain(`GrainRecord::spans_bond`)으로 정하고, 길이와 깊이는 같은 직선 접합선 위에서 같은 계산으로 잰다.
//! 답 번호 지도를 직선 접합선에 그대로 댄 예전 값은 '직선 기준 답 지도' 보조 값(`*_truth_straight`)으로 남긴다
//! (접합면 물결 때문에 직선 너머로 1~2행 나온 걸치지 않은 grain의 조각까지 다리로 센 값이다).
//! 설계값(`Truth::bif_designed`)도 함께 적는다.
//!
//! **영역.** 기본은 답의 윤곽과 접합선을 분석 영역으로 준다([`RegionSource::Truth`]: 경계 인식만 잰다).
//! [`RegionSource::AutoPad`]는 `pg_pad::detect_pad`가 찾은 윤곽과 접합선을 쓴다(끝까지 이어 붙인 검사).
//!
//! 쓰는 법:
//!
//! ```no_run
//! use pg_eval::grain_eval::{GrainCase, RegionSource, evaluate_case};
//! use pg_pipeline::Settings;
//! use pg_synth::{Case, Layout, Look, Preset};
//!
//! let case = GrainCase {
//!     preset: Preset::Normal,
//!     look: Look::Equiaxed,
//!     layout: Layout::Bonded,
//!     case: Case::Case1,
//!     seed: 1,
//!     width: 1536,
//!     height: 1024,
//! };
//! let e = evaluate_case(&case, &Settings::default(), RegionSource::Truth, 0).unwrap();
//! println!("{:+.1}%", 100.0 * e.mean_intercept_err());
//! ```

use pg_img::{Gray8, Labels, Mask};
use pg_pipeline::{
    AnalysisInput, BondLine, CachePolicy, ImageAnalysis, Measurements, PadPart, Regions,
    RunOptions, Settings, StageCache, analyze, measure_labels,
};
use pg_segment::{compare_label_maps, edt_squared};
use pg_synth::{Case, Layout, Look, Preset, SynthImage, SynthSpec, generate};
use std::time::Instant;

/// 경계 일치도의 허용 거리(화소).
pub const BOUNDARY_TOLERANCE_PX: f32 = 2.0;
/// 가장자리의 가느다란 영역으로 보는 기준: 영역 바깥까지의 거리가 이 값(화소) 이하인 화소가
/// [`SLIVER_MIN_SHARE`] 이상인 영역.
pub const SLIVER_DEPTH_PX: u32 = 3;
/// 가장자리의 가느다란 영역으로 보는 화소 비율.
pub const SLIVER_MIN_SHARE: f64 = 0.9;
/// 가장자리의 가느다란 영역으로 세는 최소 넓이(화소).
pub const SLIVER_MIN_AREA_PX: u64 = 8;

/// 합성 이미지 한 장의 조건.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct GrainCase {
    /// 열화 정도.
    pub preset: Preset,
    /// grain 모습.
    pub look: Look,
    /// 배치(단독/접합 쌍).
    pub layout: Layout,
    /// 측정 CASE.
    pub case: Case,
    /// 난수 씨앗.
    pub seed: u64,
    /// 스캔 영역 폭(화소).
    pub width: usize,
    /// 스캔 영역 높이(화소).
    pub height: usize,
}

impl GrainCase {
    /// 표에 쓰는 짧은 이름. 예: `normal/bonded/c1/s3/1536x1024`.
    pub fn name(&self) -> String {
        let look = match self.look {
            Look::Equiaxed => String::new(),
            other => format!("{}/", other.name()),
        };
        format!(
            "{}/{}{}/{}/s{}/{}x{}",
            self.preset.name(),
            look,
            layout_name(self.layout),
            case_name(self.case),
            self.seed,
            self.width,
            self.height
        )
    }

    /// 이 조건의 합성 설정(데이터 바 없음).
    pub fn spec(&self) -> SynthSpec {
        let mut spec = SynthSpec::preset_with_look(
            self.preset,
            self.look,
            self.layout,
            self.case,
            self.seed,
            self.width,
            self.height,
        );
        spec.databar_px = 0;
        spec
    }
}

/// 배치의 짧은 이름.
pub fn layout_name(l: Layout) -> &'static str {
    match l {
        Layout::Single => "single",
        Layout::Bonded => "bonded",
    }
}

/// CASE의 짧은 이름.
pub fn case_name(c: Case) -> &'static str {
    match c {
        Case::Case1 => "c1",
        Case::Case2 => "c2",
    }
}

/// 분석 영역을 어디서 가져올지.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RegionSource {
    /// 답의 Cu 마스크와 접합선.
    Truth,
    /// `pg_pad::detect_pad`가 찾은 윤곽과 접합선(기본 설정, 유형 지정 없음).
    AutoPad,
}

/// 평가 준비물: 합성 이미지, 분석 영역, 단계 캐시. 같은 이미지에 설정만 바꿔 여러 번 평가할 때 다시 쓴다.
#[derive(Debug, Clone)]
pub struct Prepared {
    /// 조건.
    pub case: GrainCase,
    /// 합성 이미지와 답.
    pub synth: SynthImage,
    /// 분석에 쓰는 영역.
    pub regions: Regions,
    /// 분석에 쓰는 접합선(접합 쌍만).
    pub bond: Option<BondLine>,
    /// 답의 영역.
    pub truth_regions: Regions,
    /// 답의 접합선(접합 쌍만).
    pub truth_bond: Option<BondLine>,
    /// 영역 출처.
    pub source: RegionSource,
    /// 합성 이미지를 만드는 데 걸린 시간(ms).
    pub synth_ms: f64,
    cache: StageCache,
}

impl Prepared {
    /// 단계 캐시를 비운다(걸린 시간을 처음부터 다시 잴 때).
    pub fn clear_cache(&mut self) {
        self.cache.clear();
    }

    /// 잡음 제거 결과(한 번이라도 분석했으면 있다).
    pub fn denoised(&self) -> Option<&Gray8> {
        self.cache.denoised()
    }
}

fn truth_regions(s: &SynthImage) -> Regions {
    let t = &s.truth;
    let r = Regions::new(t.cu_mask.clone());
    match (&t.upper_mask, &t.lower_mask) {
        (Some(u), Some(l)) => r.with_parts(u.clone(), l.clone()),
        _ => r,
    }
}

/// 합성 이미지를 만들고 분석 영역을 준비한다.
///
/// 오류: 합성 이미지를 만들지 못했을 때, 자동 pad 찾기가 배치와 다른 유형을 냈거나 접합선을 못 찾았을 때
/// (한국어 설명 글자).
pub fn prepare(case: &GrainCase, source: RegionSource) -> Result<Prepared, String> {
    prepare_variant(case, source, "기본")
}

/// 변형 하나를 합성 설정에 적용한다(사전 설정으로 만든 `SynthSpec`의 필드를 조정 때와 다른 값으로 바꾼다).
///
/// - `기본`: 그대로
/// - `pad작음`: pad 폭 0.62배, 높이 0.72배 / `pad넓음`: 폭 1.4배(시야의 80 %까지)
/// - `grain200`, `grain480`, `grain:크기nm`: 평균 grain 크기
/// - `밝기좁음`: grain 밝기 70~165 DN(이웃 최소 차도 같은 비율로 줄임) / `밝기넓음`: 12~245 DN
/// - `밝기:최소:최대`: grain 밝기 범위를 직접 준다(이웃 최소 차도 같은 비율로 바꾼다)
/// - `절연막50`, `절연막10`, `절연막:밝기DN`: 절연막 밝기
///
/// 판정 예제(`judge_table`)의 변형 정의와 같은 뜻이다. 모르는 이름이면 오류.
pub fn apply_variant(name: &str, s: &mut SynthSpec) -> Result<(), String> {
    fn shift_dielectric(s: &mut SynthSpec, new: f64) {
        let old = s.dielectric.brightness;
        s.dielectric.brightness = new;
        for layer in s.dielectric.layers.iter_mut() {
            layer.brightness = (layer.brightness - old + new).clamp(0.0, 255.0);
        }
    }
    fn tone_range(s: &mut SynthSpec, lo: f64, hi: f64, scale_min_diff: bool) {
        let old = s.tone.range.1 - s.tone.range.0;
        s.tone.range = (lo, hi);
        if scale_min_diff && old > 0.0 {
            s.tone.min_neighbor_diff_dn *= (hi - lo) / old;
        }
    }
    match name {
        "기본" => {}
        "pad작음" => {
            for d in [&mut s.upper, &mut s.lower, &mut s.single] {
                d.width_nm *= 0.62;
                d.height_nm *= 0.72;
            }
        }
        "pad넓음" => {
            let cap = 0.8 * s.px_nm * s.width as f64;
            for d in [&mut s.upper, &mut s.lower, &mut s.single] {
                d.width_nm = (d.width_nm * 1.4).min(cap);
            }
        }
        "grain200" => s.grain.mean_size_nm = 200.0,
        "grain480" => s.grain.mean_size_nm = 480.0,
        "밝기좁음" => tone_range(s, 70.0, 165.0, true),
        "밝기넓음" => tone_range(s, 12.0, 245.0, false),
        "절연막50" => shift_dielectric(s, 50.0),
        "절연막10" => shift_dielectric(s, 10.0),
        other => {
            let parts: Vec<&str> = other.split(':').collect();
            let num = |i: usize| -> Result<f64, String> {
                parts
                    .get(i)
                    .and_then(|v| v.parse::<f64>().ok())
                    .filter(|v| v.is_finite())
                    .ok_or_else(|| format!("변형의 값을 읽지 못했다: {other}"))
            };
            match parts.first().copied() {
                Some("절연막") => shift_dielectric(s, num(1)?),
                Some("grain") => s.grain.mean_size_nm = num(1)?,
                Some("밝기") => {
                    let (lo, hi) = (num(1)?, num(2)?);
                    if !(0.0..=255.0).contains(&lo) || !(0.0..=255.0).contains(&hi) || hi <= lo {
                        return Err(format!("밝기 범위가 올바르지 않다: {other}"));
                    }
                    tone_range(s, lo, hi, true);
                }
                _ => return Err(format!("모르는 변형: {other}")),
            }
        }
    }
    Ok(())
}

/// [`prepare`]와 같되 합성 설정에 변형([`apply_variant`])을 적용한다.
pub fn prepare_variant(
    case: &GrainCase,
    source: RegionSource,
    variant: &str,
) -> Result<Prepared, String> {
    let mut spec = case.spec();
    apply_variant(variant, &mut spec)?;
    prepare_spec(case, &spec, source)
}

/// [`prepare`]와 같되 합성 설정을 직접 받는다(사전 설정에 없는 조합을 만들 때: grain 크기 단계, 큰 pad 등).
/// `case`는 표에 쓰는 이름표일 뿐이고 영상은 `spec`대로 만든다.
pub fn prepare_spec(
    case: &GrainCase,
    spec: &SynthSpec,
    source: RegionSource,
) -> Result<Prepared, String> {
    let t0 = Instant::now();
    let synth = generate(spec).map_err(|e| format!("합성 실패: {e}"))?;
    let synth_ms = t0.elapsed().as_secs_f64() * 1e3;
    let truth_reg = truth_regions(&synth);
    let truth_bond = synth.truth.bond_line.map(|l| BondLine {
        y0: l.y0,
        slope: l.slope,
    });
    let (regions, bond) = match source {
        RegionSource::Truth => (truth_reg.clone(), truth_bond),
        RegionSource::AutoPad => auto_regions(&synth, case.layout)?,
    };
    Ok(Prepared {
        case: *case,
        synth,
        regions,
        bond,
        truth_regions: truth_reg,
        truth_bond,
        source,
        synth_ms,
        cache: StageCache::new(CachePolicy::default()),
    })
}

/// `pg_pad`로 찾은 윤곽과 접합선을 분석 영역으로 바꾼다.
fn auto_regions(s: &SynthImage, layout: Layout) -> Result<(Regions, Option<BondLine>), String> {
    let det = pg_pad::detect_pad(&s.gray8, &pg_pad::PadParams::default(), None);
    let want = match layout {
        Layout::Single => pg_pad::PadKind::Single,
        Layout::Bonded => pg_pad::PadKind::Bonded,
    };
    if det.kind != want {
        return Err("pad 찾기: 유형이 답과 다르다".to_string());
    }
    if det.outline_status == pg_pad::OutlineStatus::NotFound {
        return Err("pad 찾기: 윤곽을 찾지 못했다".to_string());
    }
    let line = match layout {
        Layout::Single => None,
        Layout::Bonded => Some(
            det.bond
                .best_line()
                .ok_or_else(|| "pad 찾기: 접합선을 찾지 못했다".to_string())?,
        ),
    };
    let masks = pg_pad::regions(&det.outline, line.as_ref(), s.gray8.w, s.gray8.h)
        .map_err(|e| format!("pad 찾기: 영역 마스크를 만들지 못했다({e})"))?;
    let bond = line.map(|l| BondLine {
        y0: l.y0,
        slope: l.slope,
    });
    Ok((Regions::new(masks.all), bond))
}

/// 부위(단독/위/아래) 하나의 비교.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PartEval {
    /// 부위.
    pub part: PadPart,
    /// 가로 평균 절편(nm): 답.
    pub truth_h_nm: f64,
    /// 가로 평균 절편(nm): 자동.
    pub auto_h_nm: f64,
    /// 세로 평균 절편(nm): 답.
    pub truth_v_nm: f64,
    /// 세로 평균 절편(nm): 자동.
    pub auto_v_nm: f64,
    /// 합친 평균 절편(nm): 답.
    pub truth_mean_nm: f64,
    /// 합친 평균 절편(nm): 자동.
    pub auto_mean_nm: f64,
    /// 평균 ECD(nm): 답.
    pub truth_ecd_nm: f64,
    /// 평균 ECD(nm): 자동.
    pub auto_ecd_nm: f64,
    /// 잘리지 않은 grain 수: 답.
    pub truth_grains: usize,
    /// 잘리지 않은 grain 수: 자동.
    pub auto_grains: usize,
    /// 답의 평균 ECD를 화소로 바꾼 값(`ECD / sqrt(화소 폭 x 화소 높이)`).
    pub truth_ecd_px: f64,
}

impl PartEval {
    /// 가로 평균 절편의 상대 오차(자동/답 - 1).
    pub fn err_h(&self) -> f64 {
        self.auto_h_nm / self.truth_h_nm - 1.0
    }
    /// 세로 평균 절편의 상대 오차.
    pub fn err_v(&self) -> f64 {
        self.auto_v_nm / self.truth_v_nm - 1.0
    }
    /// 합친 평균 절편의 상대 오차.
    pub fn err_mean(&self) -> f64 {
        self.auto_mean_nm / self.truth_mean_nm - 1.0
    }
    /// 평균 ECD의 상대 오차.
    pub fn err_ecd(&self) -> f64 {
        self.auto_ecd_nm / self.truth_ecd_nm - 1.0
    }
    /// grain 수 비(자동/답).
    pub fn count_ratio(&self) -> f64 {
        self.auto_grains as f64 / self.truth_grains as f64
    }
}

/// 합성 이미지 한 장의 평가 결과.
#[derive(Debug, Clone, PartialEq)]
pub struct GrainEval {
    /// 조건.
    pub case: GrainCase,
    /// 부위별 비교(단독은 1개, 접합 쌍은 위·아래 2개).
    pub parts: Vec<PartEval>,
    /// 경계 정밀도(허용 2화소, 자르기 전 번호 지도의 grain 사이 경계).
    pub precision: f64,
    /// 경계 재현율.
    pub recall: f64,
    /// 경계 F1.
    pub f1: f64,
    /// BIF: 물리적 참값(접합 쌍만, [`crate::bond_truth`]: 실제 접합면을 넘은 grain만 다리로 센다).
    pub bif_truth: Option<f64>,
    /// BIF: 자동.
    pub bif_auto: Option<f64>,
    /// BIF: 설계값(넣은 넘김의 폭 합 / 겹침 길이).
    pub bif_designed: Option<f64>,
    /// GPD: 물리적 참값.
    pub gpd_truth: Option<f64>,
    /// GPD: 자동.
    pub gpd_auto: Option<f64>,
    /// 걸친 grain 수: 물리적 참값.
    pub straddlers_truth: usize,
    /// 걸친 grain 수: 자동.
    pub straddlers_auto: usize,
    /// 보조 값: 답 번호 지도를 직선 접합선에 그대로 대고 잰 BIF(예전 참값, 평가 설정 그대로).
    pub bif_truth_straight: Option<f64>,
    /// 보조 값: 직선 기준 답 지도의 GPD.
    pub gpd_truth_straight: Option<f64>,
    /// 보조 값: 직선 기준 답 지도의 걸친 grain 수.
    pub straddlers_truth_straight: usize,
    /// 위아래 중 큰 평균 ECD(화소, 답 기준). 접합면 지표 합격선은 이 값이 64 이상일 때만 적용한다.
    pub d_max_px: Option<f64>,
    /// 영역 가장자리의 가느다란 영역 수: 자동.
    pub slivers_auto: u32,
    /// 영역 가장자리의 가느다란 영역 수: 답(답에도 가장자리에 얇게 걸친 grain이 있다).
    pub slivers_truth: u32,
    /// 화소의 절반 이상이 답의 barrier 위에 놓인 자동 영역 수(barrier를 grain으로 잡은 것).
    pub barrier_regions: u32,
    /// 분석 영역 안에서 답의 barrier 위에 놓인 화소 수.
    pub barrier_px_in_region: u64,
    /// 분석 영역 안 Canny 경계 화소의 비율.
    pub canny_fraction: f64,
    /// 자동 영역 수(자르기 전).
    pub n_regions: u32,
    /// 약한 경계라서 합친 횟수.
    pub merged_weak: u32,
    /// 넓이가 작아서 합친 횟수.
    pub merged_small: u32,
    /// 분석 단계에 걸린 시간의 합(ms). 캐시를 다시 쓴 단계는 0에 가깝다.
    pub elapsed_ms: f64,
    /// 참고: '보이는 경계' 지도(밝기 차 [`VISIBLE_DIFF_DN`] DN 미만인 이웃을 합친 답) 대비 합친 평균 절편의
    /// 상대 오차(부위 평균, 부호 있음). 공식 참값은 답 지도 전체다.
    pub vis_fixed_err: f64,
    /// 참고: 밝기 차가 잰 잡음 σ(1배) 미만인 이웃을 합친 답 지도 대비 합친 평균 절편의 상대 오차.
    pub vis_noise_err: f64,
    /// 분석 영역에서 잰 잡음 σ(DN). 잴 수 없으면 NaN.
    pub noise_dn: f64,
    /// 분석 흐름의 진단 값(받침 비율, 남는 비율, 세로 줄 비율, 문턱 단위 등).
    pub diagnostics: pg_pipeline::Diagnostics,
    /// 분석 흐름이 낸 설정 안내의 종류.
    pub hints: Vec<pg_pipeline::HintKind>,
}

/// '보이는 경계' 참고 지도의 고정 문턱(DN).
pub const VISIBLE_DIFF_DN: f32 = 4.0;

impl GrainEval {
    /// 합친 평균 절편의 상대 오차(부위 평균, 부호 있음).
    pub fn mean_intercept_err(&self) -> f64 {
        avg(self.parts.iter().map(PartEval::err_mean))
    }
    /// 가로 평균 절편의 상대 오차(부위 평균).
    pub fn h_err(&self) -> f64 {
        avg(self.parts.iter().map(PartEval::err_h))
    }
    /// 세로 평균 절편의 상대 오차(부위 평균).
    pub fn v_err(&self) -> f64 {
        avg(self.parts.iter().map(PartEval::err_v))
    }
    /// 평균 ECD의 상대 오차(부위 평균).
    pub fn ecd_err(&self) -> f64 {
        avg(self.parts.iter().map(PartEval::err_ecd))
    }
    /// grain 수 비(부위 평균).
    pub fn count_ratio(&self) -> f64 {
        avg(self.parts.iter().map(PartEval::count_ratio))
    }
    /// BIF 차(자동 - 답, 0~1 단위). 100을 곱하면 %p.
    pub fn bif_diff(&self) -> Option<f64> {
        Some(self.bif_auto? - self.bif_truth?)
    }
    /// GPD 차(자동 - 답).
    pub fn gpd_diff(&self) -> Option<f64> {
        Some(self.gpd_auto? - self.gpd_truth?)
    }
    /// 접합면 지표 합격선을 적용할 이미지인지(위아래 중 큰 평균 ECD가 64화소 이상).
    pub fn bond_criterion_applies(&self) -> bool {
        self.d_max_px.is_some_and(|d| d >= 64.0)
    }
}

fn avg(it: impl Iterator<Item = f64>) -> f64 {
    let (mut s, mut n) = (0.0, 0usize);
    for v in it {
        s += v;
        n += 1;
    }
    if n == 0 { f64::NAN } else { s / n as f64 }
}

/// 조건 하나를 처음부터 평가한다([`prepare`] 다음 [`evaluate`]).
pub fn evaluate_case(
    case: &GrainCase,
    settings: &Settings,
    source: RegionSource,
    threads: usize,
) -> Result<GrainEval, String> {
    let mut p = prepare(case, source)?;
    evaluate(&mut p, settings, threads)
}

/// 준비한 이미지를 설정대로 분석해 답과 견준다. 단계 캐시를 다시 쓰므로 설정만 바꿔 여러 번 불러도 된다.
///
/// 받는 것: 준비물, 설정, 잡음 제거 스레드 수(0이면 자동).
/// 오류: 분석이나 참값 측정이 실패했을 때(한국어 설명 글자).
pub fn evaluate(
    p: &mut Prepared,
    settings: &Settings,
    threads: usize,
) -> Result<GrainEval, String> {
    let (analysis, truth) = analyze_prepared(p, settings, threads)?;
    let t = &p.synth.truth;
    let labels = analysis.labels();
    let auto = &analysis.measurements;

    let px = (t.px_w_nm * t.px_h_nm).sqrt();
    let mut parts = Vec::new();
    for tp in &truth.parts {
        let Some(ap) = auto.part(tp.part) else {
            return Err("자동 결과에 부위가 없다".to_string());
        };
        let v = |m: &pg_pipeline::Metric| m.value.unwrap_or(f64::NAN);
        parts.push(PartEval {
            part: tp.part,
            truth_h_nm: v(&tp.mean_horizontal_nm),
            auto_h_nm: v(&ap.mean_horizontal_nm),
            truth_v_nm: v(&tp.mean_vertical_nm),
            auto_v_nm: v(&ap.mean_vertical_nm),
            truth_mean_nm: v(&tp.mean_intercept_nm),
            auto_mean_nm: v(&ap.mean_intercept_nm),
            truth_ecd_nm: v(&tp.mean_ecd_nm),
            auto_ecd_nm: v(&ap.mean_ecd_nm),
            truth_grains: tp.uncut_grain_count,
            auto_grains: ap.uncut_grain_count,
            truth_ecd_px: v(&tp.mean_ecd_nm) / px,
        });
    }

    let score = compare_label_maps(&labels, &t.labels, BOUNDARY_TOLERANCE_PX)
        .map_err(|e| format!("경계 비교 실패: {e}"))?;

    let (tb, ab) = (truth.bond.as_ref(), auto.bond.as_ref());
    let d_max_px = tb.and_then(|b| b.metrics.d_max_nm).map(|d| d / px);
    // 접합면 지표의 참값: 실제 접합면을 넘은 grain만 다리로 센 물리적 참값.
    let bt = crate::bond_truth::bond_truth(t, &p.truth_regions, settings, None)?;

    let slivers_auto = count_slivers(&labels, &p.regions.full)?;
    let slivers_truth = count_slivers(&t.labels, &p.truth_regions.full)?;
    let (barrier_regions, barrier_px_in_region) = barrier_hits(&labels, &t.barrier_mask);
    let canny_fraction = canny_fraction(p, settings)?;
    let noise_dn =
        pg_pipeline::estimate_noise_dn(&p.synth.gray8, &p.regions.full).unwrap_or(f64::NAN);

    Ok(GrainEval {
        case: p.case,
        parts,
        precision: score.boundary.precision,
        recall: score.boundary.recall,
        f1: score.boundary.f1,
        bif_truth: bt.as_ref().and_then(|b| b.bif),
        bif_auto: ab.and_then(|b| b.bif.value),
        bif_designed: tb.map(|_| t.bif_designed),
        gpd_truth: bt.as_ref().and_then(|b| b.gpd),
        gpd_auto: ab.and_then(|b| b.gpd.value),
        straddlers_truth: bt.as_ref().map_or(0, |b| b.straddlers.len()),
        straddlers_auto: ab.map_or(0, |b| b.metrics.straddlers.len()),
        bif_truth_straight: tb.and_then(|b| b.bif.value),
        gpd_truth_straight: tb.and_then(|b| b.gpd.value),
        straddlers_truth_straight: tb.map_or(0, |b| b.metrics.straddlers.len()),
        d_max_px,
        slivers_auto,
        slivers_truth,
        barrier_regions,
        barrier_px_in_region,
        canny_fraction,
        n_regions: analysis.n_regions,
        merged_weak: analysis.segment_stats.merged_weak,
        merged_small: analysis.segment_stats.merged_small,
        elapsed_ms: analysis.total_elapsed().as_secs_f64() * 1e3,
        vis_fixed_err: visible_err(p, settings, auto, VISIBLE_DIFF_DN)?,
        vis_noise_err: if noise_dn.is_finite() {
            visible_err(p, settings, auto, noise_dn as f32)?
        } else {
            f64::NAN
        },
        noise_dn,
        diagnostics: analysis.diagnostics,
        hints: analysis
            .diagnostics
            .hints(settings)
            .iter()
            .map(|h| h.kind)
            .collect(),
    })
}

/// 밝기 차가 `min_diff_dn` 미만인 이웃 grain을 합친 답 지도를 같은 시험선으로 재고, 자동 결과의 합친 평균 절편과
/// 견준 상대 오차(부위 평균).
fn visible_err(
    p: &Prepared,
    settings: &Settings,
    auto: &Measurements,
    min_diff_dn: f32,
) -> Result<f64, String> {
    let t = &p.synth.truth;
    let (labels, _) = t.visible_labels(min_diff_dn);
    let vis = measure_labels(
        &labels,
        &p.truth_regions,
        p.truth_bond.as_ref(),
        t.px_w_nm,
        t.px_h_nm,
        settings,
        None,
    )
    .map_err(|e| format!("보이는 경계 지도 측정 실패: {e}"))?;
    Ok(avg(vis.parts.iter().filter_map(|vp| {
        let a = auto.part(vp.part)?.mean_intercept_nm.value?;
        let v = vp.mean_intercept_nm.value?;
        Some(a / v - 1.0)
    })))
}

/// 준비한 이미지를 분석하고(자동), 답 번호 지도를 같은 방법으로 잰다(참값).
///
/// 돌려주는 것: `(자동 분석 결과, 참값 측정)`. 겹쳐 그리기 등 [`evaluate`]보다 자세한 자료가 필요할 때 쓴다.
pub fn analyze_prepared(
    p: &mut Prepared,
    settings: &Settings,
    threads: usize,
) -> Result<(ImageAnalysis, Measurements), String> {
    let t = &p.synth.truth;
    let input = AnalysisInput {
        image: &p.synth.gray8,
        regions: &p.regions,
        bond_line: p.bond,
        px_w_nm: t.px_w_nm,
        px_h_nm: t.px_h_nm,
        settings,
        group_max_px_nm: None,
    };
    let mut opts = RunOptions::with_threads(threads);
    let analysis =
        analyze(&input, &mut p.cache, &mut opts).map_err(|e| format!("분석 실패: {e}"))?;
    let truth = measure_labels(
        &t.labels,
        &p.truth_regions,
        p.truth_bond.as_ref(),
        t.px_w_nm,
        t.px_h_nm,
        settings,
        None,
    )
    .map_err(|e| format!("참값 측정 실패: {e}"))?;
    Ok((analysis, truth))
}

/// 영역 가장자리의 가느다란 영역 수를 센다.
///
/// 영역 바깥(영상 테두리 포함)까지의 거리가 [`SLIVER_DEPTH_PX`] 이하인 화소가 그 영역 화소의
/// [`SLIVER_MIN_SHARE`] 이상이고 넓이가 [`SLIVER_MIN_AREA_PX`] 이상인 번호의 수다.
pub fn count_slivers(labels: &Labels, region: &Mask) -> Result<u32, String> {
    let sq = edt_squared(region, true).map_err(|e| format!("거리 변환 실패: {e}"))?;
    let max = labels.data.iter().copied().max().unwrap_or(0) as usize;
    let mut area = vec![0u64; max + 1];
    let mut near = vec![0u64; max + 1];
    let limit = SLIVER_DEPTH_PX * SLIVER_DEPTH_PX;
    for ((&l, &r), &d) in labels.data.iter().zip(&region.data).zip(&sq.data) {
        if l == 0 || r == 0 {
            continue;
        }
        area[l as usize] += 1;
        if d <= limit {
            near[l as usize] += 1;
        }
    }
    let n = area
        .iter()
        .zip(&near)
        .filter(|&(&a, &n)| a >= SLIVER_MIN_AREA_PX && n as f64 >= SLIVER_MIN_SHARE * a as f64)
        .count();
    Ok(n as u32)
}

/// 답의 barrier 위에 놓인 자동 영역: `(화소의 절반 이상이 barrier인 영역 수, barrier 위의 화소 수)`.
fn barrier_hits(labels: &Labels, barrier: &Mask) -> (u32, u64) {
    let max = labels.data.iter().copied().max().unwrap_or(0) as usize;
    let mut area = vec![0u64; max + 1];
    let mut on = vec![0u64; max + 1];
    for (&l, &b) in labels.data.iter().zip(&barrier.data) {
        if l == 0 {
            continue;
        }
        area[l as usize] += 1;
        if b != 0 {
            on[l as usize] += 1;
        }
    }
    let regions = area
        .iter()
        .zip(&on)
        .filter(|&(&a, &o)| a > 0 && 2 * o >= a)
        .count() as u32;
    (regions, on.iter().sum())
}

/// 중간 단계 영상을 다시 만든다: `(대비 보정 결과, Canny 경계)`. 분석 흐름과 같은 CLAHE·Canny를 캐시의
/// 잡음 제거 결과에 적용한다. 아직 분석한 적이 없으면 `None`.
pub fn stage_images(p: &Prepared, settings: &Settings) -> Result<Option<(Gray8, Mask)>, String> {
    let Some(den) = p.cache.denoised() else {
        return Ok(None);
    };
    let stretch = if settings.contrast_adapt {
        let roi = &p.regions.full;
        let raw = &p.synth.gray8;
        let noise = pg_pipeline::estimate_noise(raw, roi);
        pg_pipeline::contrast::stretch_parameters(
            pg_pipeline::estimate_contrast(raw, roi),
            noise.map(|n| n.effective_dn()),
            noise.map_or(0.0, |n| n.enlarged_weight()),
        ).1
    } else {
        None
    };
    let th = settings
        .canny_thresholds()
        .map_err(|e| format!("Canny 문턱: {e}"))?;
    let c = pg_pipeline::contrast::prepare_image(den, &p.regions.full, settings, stretch)
        .map_err(|e| format!("대비 보정: {e}"))?;
    let e = settings.edge_method.detect(&c, th.0, th.1, settings.canny_l2).map_err(|e| format!("경계 검출: {e}"))?;
    Ok(Some((c, e)))
}

/// 분석 영역 안 Canny 경계 화소의 비율(분석 흐름과 같은 CLAHE·Canny를 잡음 제거 결과에 다시 적용한다).
fn canny_fraction(p: &Prepared, settings: &Settings) -> Result<f64, String> {
    let Some((_, e)) = stage_images(p, settings)? else {
        return Ok(f64::NAN);
    };
    let (mut n, mut hit) = (0u64, 0u64);
    for (&r, &v) in p.regions.full.data.iter().zip(&e.data) {
        if r != 0 {
            n += 1;
            if v != 0 {
                hit += 1;
            }
        }
    }
    Ok(if n == 0 {
        f64::NAN
    } else {
        hit as f64 / n as f64
    })
}

/// 여러 이미지의 평가를 모은 요약(같은 사전 설정·배치·CASE끼리 모아 쓴다).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Summary {
    /// 이미지 수.
    pub images: usize,
    /// 합친 평균 절편 오차의 평균(부호 있음 = 치우침).
    pub intercept_bias: f64,
    /// 합친 평균 절편 오차 절댓값의 평균. 합격선과 견주는 값이다.
    pub intercept_mae: f64,
    /// 합친 평균 절편 오차 절댓값의 최댓값.
    pub intercept_max: f64,
    /// 가로 평균 절편 오차의 평균(부호 있음).
    pub h_bias: f64,
    /// 세로 평균 절편 오차의 평균(부호 있음).
    pub v_bias: f64,
    /// 평균 ECD 오차의 평균(부호 있음).
    pub ecd_bias: f64,
    /// 평균 ECD 오차 절댓값의 평균. 합격선과 견주는 값이다.
    pub ecd_mae: f64,
    /// 평균 ECD 오차 절댓값의 최댓값.
    pub ecd_max: f64,
    /// grain 수 비의 평균.
    pub count_ratio: f64,
    /// 경계 정밀도의 평균.
    pub precision: f64,
    /// 경계 재현율의 평균.
    pub recall: f64,
    /// 경계 F1의 평균.
    pub f1: f64,
    /// 접합면 지표를 견준 이미지 수(위아래 중 큰 평균 ECD가 64화소 이상인 접합 쌍).
    pub bond_images: usize,
    /// BIF 차(자동 - 답)의 평균.
    pub bif_bias: f64,
    /// BIF 차 절댓값의 평균. 합격선(0.02)과 견주는 값이다.
    pub bif_mae: f64,
    /// BIF 차 절댓값의 최댓값.
    pub bif_max: f64,
    /// 물리적 참값 BIF - 설계 BIF의 평균(화소 격자 차이).
    pub bif_truth_minus_designed: f64,
    /// 자동 BIF - 설계 BIF의 평균.
    pub bif_auto_minus_designed: f64,
    /// 자동 BIF - 설계 BIF 절댓값의 평균.
    pub bif_vs_designed_mae: f64,
    /// 보조 값: 직선 기준 답 지도 BIF - 설계 BIF의 평균(예전 참값과 설계값의 차이).
    pub bif_straight_minus_designed: f64,
    /// 보조 값: 자동 BIF - 직선 기준 답 지도 BIF 절댓값의 평균(예전 기준의 BIF 오차).
    pub bif_straight_mae: f64,
    /// 보조 값: 자동 GPD - 직선 기준 답 지도 GPD 절댓값의 평균.
    pub gpd_straight_mae: f64,
    /// GPD 차 절댓값의 평균. 합격선(0.05)과 견주는 값이다.
    pub gpd_mae: f64,
    /// GPD 차 절댓값의 최댓값.
    pub gpd_max: f64,
    /// GPD 차의 평균(부호 있음).
    pub gpd_bias: f64,
    /// 가장자리의 가느다란 영역 수의 합: 자동.
    pub slivers_auto: u32,
    /// 가장자리의 가느다란 영역 수의 합: 답.
    pub slivers_truth: u32,
    /// barrier를 grain으로 잡은 영역 수의 합.
    pub barrier_regions: u32,
    /// Canny 경계 화소 비율의 평균.
    pub canny_fraction: f64,
    /// 걸린 시간의 평균(ms).
    pub elapsed_ms: f64,
    /// 참고: '보이는 경계' 지도(고정 문턱) 대비 절편 오차의 평균(부호 있음).
    pub vis_fixed_bias: f64,
    /// 참고: '보이는 경계' 지도(고정 문턱) 대비 절편 오차 절댓값의 평균.
    pub vis_fixed_mae: f64,
    /// 참고: 잰 잡음 σ 미만인 이웃을 합친 지도 대비 절편 오차의 평균(부호 있음).
    pub vis_noise_bias: f64,
    /// 참고: 잰 잡음 σ 미만인 이웃을 합친 지도 대비 절편 오차 절댓값의 평균.
    pub vis_noise_mae: f64,
    /// 진단: 섞인 넓이 비율의 평균(grain 속 화소 가운데 밝기가 섞인 영역에 든 비율).
    pub mixed_share: f64,
    /// 진단: 남는 비율의 평균(Canny 경계 가운데 최종 경계로 쓰이지 않은 비율).
    pub unused_ratio: f64,
    /// 진단: 세로 줄 비율의 평균.
    pub vertical_share: f64,
    /// 진단: 문턱 단위의 평균.
    pub threshold_unit: f64,
    /// 안내가 나온 이미지 수: 민감도 올리기, 줄무늬 제거, 신호 대 잡음비.
    pub hint_counts: [usize; 3],
}

/// 평가 목록을 요약한다. 목록이 비면 수치는 NaN이다.
pub fn summarize(evals: &[GrainEval]) -> Summary {
    let m = |f: &dyn Fn(&GrainEval) -> f64| avg(evals.iter().map(f));
    let mx = |f: &dyn Fn(&GrainEval) -> f64| evals.iter().map(f).fold(f64::NAN, f64::max);
    let bond: Vec<&GrainEval> = evals
        .iter()
        .filter(|e| e.bond_criterion_applies() && e.bif_diff().is_some())
        .collect();
    let bm = |f: &dyn Fn(&GrainEval) -> Option<f64>| avg(bond.iter().filter_map(|e| f(e)));
    let bx = |f: &dyn Fn(&GrainEval) -> Option<f64>| {
        bond.iter().filter_map(|e| f(e)).fold(f64::NAN, f64::max)
    };
    Summary {
        images: evals.len(),
        intercept_bias: m(&|e| e.mean_intercept_err()),
        intercept_mae: m(&|e| e.mean_intercept_err().abs()),
        intercept_max: mx(&|e| e.mean_intercept_err().abs()),
        h_bias: m(&|e| e.h_err()),
        v_bias: m(&|e| e.v_err()),
        ecd_bias: m(&|e| e.ecd_err()),
        ecd_mae: m(&|e| e.ecd_err().abs()),
        ecd_max: mx(&|e| e.ecd_err().abs()),
        count_ratio: m(&|e| e.count_ratio()),
        precision: m(&|e| e.precision),
        recall: m(&|e| e.recall),
        f1: m(&|e| e.f1),
        bond_images: bond.len(),
        bif_bias: bm(&|e| e.bif_diff()),
        bif_mae: bm(&|e| e.bif_diff().map(f64::abs)),
        bif_max: bx(&|e| e.bif_diff().map(f64::abs)),
        bif_truth_minus_designed: bm(&|e| Some(e.bif_truth? - e.bif_designed?)),
        bif_auto_minus_designed: bm(&|e| Some(e.bif_auto? - e.bif_designed?)),
        bif_vs_designed_mae: bm(&|e| Some((e.bif_auto? - e.bif_designed?).abs())),
        bif_straight_minus_designed: bm(&|e| Some(e.bif_truth_straight? - e.bif_designed?)),
        bif_straight_mae: bm(&|e| Some((e.bif_auto? - e.bif_truth_straight?).abs())),
        gpd_straight_mae: bm(&|e| Some((e.gpd_auto? - e.gpd_truth_straight?).abs())),
        gpd_mae: bm(&|e| e.gpd_diff().map(f64::abs)),
        gpd_max: bx(&|e| e.gpd_diff().map(f64::abs)),
        gpd_bias: bm(&|e| e.gpd_diff()),
        slivers_auto: evals.iter().map(|e| e.slivers_auto).sum(),
        slivers_truth: evals.iter().map(|e| e.slivers_truth).sum(),
        barrier_regions: evals.iter().map(|e| e.barrier_regions).sum(),
        canny_fraction: m(&|e| e.canny_fraction),
        elapsed_ms: m(&|e| e.elapsed_ms),
        vis_fixed_bias: m(&|e| e.vis_fixed_err),
        vis_fixed_mae: m(&|e| e.vis_fixed_err.abs()),
        vis_noise_bias: m(&|e| e.vis_noise_err),
        vis_noise_mae: m(&|e| e.vis_noise_err.abs()),
        mixed_share: m(&|e| e.diagnostics.edges.mixed_share().unwrap_or(f64::NAN)),
        unused_ratio: m(&|e| e.diagnostics.edges.unused_ratio().unwrap_or(f64::NAN)),
        vertical_share: m(&|e| e.diagnostics.edges.vertical_share().unwrap_or(f64::NAN)),
        threshold_unit: m(&|e| e.diagnostics.threshold_unit),
        hint_counts: {
            use pg_pipeline::HintKind as K;
            let count = |k: K| evals.iter().filter(|e| e.hints.contains(&k)).count();
            [
                count(K::RaiseSensitivity),
                count(K::TryDestripe),
                count(K::LowSignalToNoise),
            ]
        },
    }
}

/// 답 경계와 찾은 경계를 원본 위에 겹쳐 그린 RGB 그림(행 우선, 화소마다 3바이트)을 만든다.
///
/// 색: 둘이 겹친 경계는 노랑, 찾은 경계만 있는 곳(가짜 경계)은 빨강, 답 경계만 있는 곳(놓친 경계)은 하늘색.
/// `truth`가 없으면 찾은 경계만 빨강으로 그린다. 영역 밖은 어둡게 한다.
pub fn overlay_rgb(
    image: &Gray8,
    found: &Mask,
    truth: Option<&Mask>,
    region: Option<&Mask>,
) -> Vec<u8> {
    let n = image.data.len();
    let mut out = Vec::with_capacity(n * 3);
    for (i, &g) in image.data.iter().enumerate() {
        let f = found.data.get(i).copied().unwrap_or(0) != 0;
        let t = truth.is_some_and(|m| m.data.get(i).copied().unwrap_or(0) != 0);
        let inside = region.is_none_or(|m| m.data.get(i).copied().unwrap_or(0) != 0);
        let px = match (f, t) {
            (true, true) => [255, 230, 0],
            (true, false) => [255, 40, 40],
            (false, true) => [0, 200, 255],
            (false, false) => {
                let v = if inside { g } else { g / 2 };
                [v, v, v]
            }
        };
        out.extend_from_slice(&px);
    }
    out
}

/// RGB 그림을 PPM(P6) 바이트로 만든다(외부 crate 없이 그림을 열어 보기 위한 가장 단순한 형식).
pub fn ppm_bytes(w: usize, h: usize, rgb: &[u8]) -> Vec<u8> {
    let mut out = format!("P6\n{w} {h}\n255\n").into_bytes();
    out.extend_from_slice(rgb);
    out
}

/// PGM(P5, 8비트) 바이트를 읽는다. 주석 줄(`#`)을 건너뛴다.
///
/// 오류: 형식이 P5가 아니거나 최댓값이 255가 아니거나 자료가 모자랄 때.
pub fn parse_pgm(bytes: &[u8]) -> Result<Gray8, String> {
    let mut pos = 0usize;
    let token = |pos: &mut usize| -> Option<String> {
        loop {
            while *pos < bytes.len() && bytes[*pos].is_ascii_whitespace() {
                *pos += 1;
            }
            if *pos < bytes.len() && bytes[*pos] == b'#' {
                while *pos < bytes.len() && bytes[*pos] != b'\n' {
                    *pos += 1;
                }
            } else {
                break;
            }
        }
        let start = *pos;
        while *pos < bytes.len() && !bytes[*pos].is_ascii_whitespace() {
            *pos += 1;
        }
        (start < *pos).then(|| String::from_utf8_lossy(&bytes[start..*pos]).into_owned())
    };
    let bad = || "PGM(P5, 8비트) 파일이 아니다".to_string();
    if token(&mut pos).as_deref() != Some("P5") {
        return Err(bad());
    }
    let w: usize = token(&mut pos)
        .and_then(|s| s.parse().ok())
        .ok_or_else(bad)?;
    let h: usize = token(&mut pos)
        .and_then(|s| s.parse().ok())
        .ok_or_else(bad)?;
    let max: usize = token(&mut pos)
        .and_then(|s| s.parse().ok())
        .ok_or_else(bad)?;
    if max != 255 || w == 0 || h == 0 {
        return Err(bad());
    }
    pos += 1; // 최댓값 뒤의 공백 한 글자.
    let n = w.checked_mul(h).ok_or_else(bad)?;
    let end = pos.checked_add(n).ok_or_else(bad)?;
    let data = bytes.get(pos..end).ok_or_else(bad)?.to_vec();
    Gray8::from_vec(w, h, data).map_err(|_| bad())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn small_case(preset: Preset, layout: Layout) -> GrainCase {
        GrainCase {
            preset,
            look: Look::Equiaxed,
            layout,
            case: Case::Case1,
            seed: 3,
            width: 384,
            height: 256,
        }
    }

    #[test]
    fn evaluation_is_deterministic_and_reuses_cache() {
        let case = small_case(Preset::Clean, Layout::Bonded);
        let s = Settings::default();
        let mut p = prepare(&case, RegionSource::Truth).unwrap();
        let a = evaluate(&mut p, &s, 1).unwrap();
        let b = evaluate(&mut p, &s, 2).unwrap();
        let c = evaluate_case(&case, &s, RegionSource::Truth, 3).unwrap();
        let strip = |mut e: GrainEval| {
            e.elapsed_ms = 0.0;
            e
        };
        assert_eq!(strip(a.clone()), strip(b));
        assert_eq!(strip(a.clone()), strip(c));
        assert_eq!(a.parts.len(), 2);
        assert!(a.bif_truth.is_some() && a.bif_auto.is_some());
        assert!(a.f1 > 0.0 && a.f1 <= 1.0);
    }

    #[test]
    fn truth_labels_score_perfectly_against_themselves() {
        let case = small_case(Preset::Normal, Layout::Single);
        let p = prepare(&case, RegionSource::Truth).unwrap();
        let t = &p.synth.truth;
        let score = compare_label_maps(&t.labels, &t.labels, BOUNDARY_TOLERANCE_PX).unwrap();
        assert_eq!(score.boundary.f1, 1.0);
        assert_eq!(barrier_hits(&t.labels, &t.barrier_mask).0, 0);
    }

    #[test]
    fn slivers_are_counted_only_at_the_region_edge() {
        // 20x12 영역: 왼쪽 2열이 번호 1(가장자리 띠), 나머지가 번호 2.
        let (w, h) = (20, 12);
        let region = Mask::filled(w, h, 1);
        let mut labels = Labels::filled(w, h, 2);
        for y in 0..h {
            labels.set(0, y, 1);
            labels.set(1, y, 1);
        }
        assert_eq!(count_slivers(&labels, &region).unwrap(), 1);
        // 가운데의 얇은 띠는 가장자리 영역이 아니다.
        let mut inner = Labels::filled(w, h, 2);
        for y in 0..h {
            inner.set(10, y, 1);
        }
        assert_eq!(count_slivers(&inner, &region).unwrap(), 0);
    }

    #[test]
    fn summary_of_nothing_is_nan_and_pgm_round_trips() {
        let s = summarize(&[]);
        assert_eq!(s.images, 0);
        assert!(s.intercept_mae.is_nan());
        let mut bytes = b"P5\n# c\n3 2\n255\n".to_vec();
        bytes.extend_from_slice(&[1, 2, 3, 4, 5, 6]);
        let g = parse_pgm(&bytes).unwrap();
        assert_eq!(
            (g.w, g.h, g.data.as_slice()),
            (3, 2, &[1u8, 2, 3, 4, 5, 6][..])
        );
        assert!(parse_pgm(b"P6\n1 1\n255\n\0").is_err());
        assert!(parse_pgm(b"P5\n9 9\n255\n\0").is_err());
        let rgb = overlay_rgb(&g, &g, None, None);
        assert_eq!(ppm_bytes(3, 2, &rgb).len(), 11 + 18);
    }
}
