//! 분석 한 번의 진단 값과, 그 값으로 만드는 설정 안내.
//!
//! 진단 값은 모두 영상에서 잰 양이다: 잡음, 밝기 퍼짐, 실제로 쓴 잡음 제거 세기와 문턱 단위, 그리고 Canny 경계와
//! 최종 grain 경계가 서로 얼마나 맞는지. 화면은 이 값을 보여 주고, [`Diagnostics::hints`]의 안내 문장을 함께 보인다.
//!
//! # 경계 진단을 grain 크기와 무관하게 재는 법
//!
//! "분석 영역에서 Canny 경계 화소가 차지하는 비율"은 grain이 화소로 얼마나 크게 찍혔는지에 비례해 달라지므로
//! (grain이 두 배 크면 절반) 고정 문턱(예: 2 %)과 견줄 수 없다. 대신 Canny 경계와 최종 경계의 길이를 서로 견준다.
//! 두 비율 모두 길이 대 길이라서 grain 크기와 화소 크기가 약분된다.
//!
//! - 받침 비율([`EdgeDiagnostics::support_ratio`]): 최종 grain 경계 화소 가운데 Canny 경계가 [`MATCH_TOL_PX`]화소 안에
//!   있는 것의 비율. 받침이 없는 경계는 합치기에서 지워지므로 보통 0.94~1.0에 머문다(합성 이미지로 잰 값).
//!   그래서 안내에는 쓰지 않고 값만 보인다.
//! - 섞인 넓이 비율([`EdgeDiagnostics::mixed_share`]): grain 속 화소 가운데, 밝기 표준편차가 문턱
//!   ([`MIX_STD_DN`] x 문턱 단위) 이상인 영역에 든 것의 비율. 밝기가 다른 grain이 한 영역으로 남아 있으면 커진다.
//! - 남는 비율([`EdgeDiagnostics::unused_ratio`]): Canny 경계 화소 가운데 최종 grain 경계가 [`MATCH_TOL_PX`]화소 안에
//!   없는 것의 비율. 높으면 Canny가 찾은 선의 많은 부분이 grain 경계로 쓰이지 않았다(잡음·얼룩·커튼 줄을
//!   경계로 잡았다가 합치기에서 지워졌다). 잡음이 큰 영상에서는 제대로 나뉘어도 0.6~0.85라서 이 값만으로는
//!   "더 나뉨"을 가리지 못한다.
//! - 세로 줄 비율([`EdgeDiagnostics::vertical_share`]): Canny 경계 화소 가운데 같은 열에서 세로로
//!   [`VERTICAL_RUN_MIN_PX`]화소 이상 곧게 이어진 것의 비율. 커튼 줄무늬는 정확히 세로로 곧고 길어서 이 값이 커진다.
//!
//! 영역 윤곽에서 [`CORE_MARGIN_PX`]화소 안쪽만 센다(윤곽을 따라 생기는 선은 일부러 쓰지 않으므로).

use pg_img::{Gray8, Labels, Mask};
use pg_segment::{SegmentError, dilate, erode};

use crate::contrast::CONTRAST_MIN_SNR;
use crate::noise::NOISE_NEAR_RATIO_REF;
use crate::settings::Settings;

/// Canny 경계와 최종 경계를 "같은 자리"로 보는 거리(화소, 정사각형 창의 반지름).
pub const MATCH_TOL_PX: u32 = 2;

/// 경계 진단에서 빼는 영역 가장자리의 폭(화소).
pub const CORE_MARGIN_PX: u32 = 6;

/// 밝기가 섞였는지 볼 수 있는 영역의 최소 속 화소 수.
pub const MIX_MIN_PX: u64 = 30;

/// "밝기가 섞인 영역"으로 보는 속 화소 밝기 표준편차의 문턱(DN, 문턱 단위를 곱해 쓴다).
/// 밝기 차가 d인 두 grain이 반씩 섞이면 표준편차는 d / 2다.
pub const MIX_STD_DN: f64 = 4.0;

/// 세로 줄로 세는 가장 짧은 길이(화소): 같은 열에서 위아래로 이어진 Canny 경계 화소의 수.
pub const VERTICAL_RUN_MIN_PX: usize = 16;

/// Canny 경계와 최종 grain 경계의 화소 수(영역 안쪽만).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct EdgeDiagnostics {
    /// 센 영역(윤곽에서 [`CORE_MARGIN_PX`] 안쪽)의 화소 수.
    pub core_px: u64,
    /// Canny 경계 화소 수.
    pub edge_px: u64,
    /// 최종 grain 경계 화소 수(grain 사이 경계만).
    pub boundary_px: u64,
    /// 최종 경계 화소 가운데 Canny 경계가 가까이 있는 것.
    pub supported_boundary_px: u64,
    /// Canny 경계 화소 가운데 최종 경계가 가까이 없는 것.
    pub unused_edge_px: u64,
    /// Canny 경계 화소 가운데 세로로 곧게 길게 이어진 것.
    pub vertical_edge_px: u64,
    /// grain 속 화소 수: 센 영역 가운데 최종 경계에서 [`MATCH_TOL_PX`]화소 넘게 떨어진 화소.
    pub interior_px: u64,
    /// grain 속 화소 가운데 "밝기가 섞인 영역"에 든 것: 속 화소의 밝기 표준편차가 호출자가 준 문턱 이상인 영역.
    pub mixed_px: u64,
}

fn ratio(a: u64, b: u64) -> Option<f64> {
    (b > 0).then(|| a as f64 / b as f64)
}

impl EdgeDiagnostics {
    /// 센 영역에서 Canny 경계 화소가 차지하는 비율. grain 크기에 따라 달라지므로 그대로 문턱과 견주지 않는다.
    pub fn edge_fraction(&self) -> Option<f64> {
        ratio(self.edge_px, self.core_px)
    }
    /// 받침 비율: 최종 경계 가운데 Canny 경계가 받치는 비율(0~1). 최종 경계가 없으면 `None`.
    pub fn support_ratio(&self) -> Option<f64> {
        ratio(self.supported_boundary_px, self.boundary_px)
    }
    /// 남는 비율: Canny 경계 가운데 최종 경계로 쓰이지 않은 비율(0~1). Canny 경계가 없으면 `None`.
    pub fn unused_ratio(&self) -> Option<f64> {
        ratio(self.unused_edge_px, self.edge_px)
    }
    /// 섞인 넓이 비율: grain 속 화소 가운데 밝기가 섞인 영역에 든 비율(0~1). 속 화소가 없으면 `None`.
    /// 밝기가 다른 두 grain이 한 영역으로 합쳐져 있으면 그 영역의 밝기 표준편차가 커진다(밝기 차의 절반쯤).
    pub fn mixed_share(&self) -> Option<f64> {
        ratio(self.mixed_px, self.interior_px)
    }
    /// 세로 줄 비율: Canny 경계 가운데 세로로 곧게 길게 이어진 비율(0~1). Canny 경계가 없으면 `None`.
    pub fn vertical_share(&self) -> Option<f64> {
        ratio(self.vertical_edge_px, self.edge_px)
    }
}

/// Canny 경계(`edges`), 분석 영역(`region`), 최종 grain 경계(`boundaries`)에서 경계 진단 값을 센다.
///
/// `mix`를 주면 `(번호 지도, 밝기 영상, 표준편차 문턱 DN)`으로 "밝기가 섞인 영역"의 넓이도 센다:
/// 영역마다 속 화소(최종 경계에서 [`MATCH_TOL_PX`]화소 넘게 떨어진 화소)의 밝기 표준편차를 구해 문턱 이상이면
/// 그 영역의 속 화소를 모두 섞인 화소로 센다. 속 화소가 [`MIX_MIN_PX`]개보다 적은 영역은 섞였다고 보지 않는다.
///
/// 오류: 영상 크기가 0이거나 서로 다르거나 너무 클 때.
pub fn edge_diagnostics(
    edges: &Mask,
    region: &Mask,
    boundaries: &Mask,
    mix: Option<(&Labels, &Gray8, f64)>,
) -> Result<EdgeDiagnostics, SegmentError> {
    let (w, h) = (region.w, region.h);
    let mix_ok = mix.is_none_or(|(l, g, _)| {
        l.w == w && l.h == h && g.w == w && g.h == h && g.data.len() == l.data.len()
    });
    if edges.w != w || edges.h != h || boundaries.w != w || boundaries.h != h || !mix_ok {
        return Err(SegmentError::SizeMismatch {
            what: "경계 진단의 마스크",
            expected: (w, h),
            actual: (edges.w, edges.h),
        });
    }
    let core = erode(region, CORE_MARGIN_PX)?;
    let near_edge = dilate(edges, MATCH_TOL_PX)?;
    let near_boundary = dilate(boundaries, MATCH_TOL_PX)?;
    let mut d = EdgeDiagnostics::default();
    for i in 0..core.data.len() {
        if core.data[i] == 0 {
            continue;
        }
        d.core_px += 1;
        let (e, b) = (edges.data[i] != 0, boundaries.data[i] != 0);
        if e {
            d.edge_px += 1;
            if near_boundary.data[i] == 0 {
                d.unused_edge_px += 1;
            }
        }
        if b {
            d.boundary_px += 1;
            if near_edge.data[i] != 0 {
                d.supported_boundary_px += 1;
            }
        }
    }
    // 밝기가 섞인 영역: 영역마다 속 화소의 (수, 합, 제곱합).
    if let Some((labels, gray, limit)) = mix {
        let max = labels.data.iter().copied().max().unwrap_or(0) as usize;
        // 번호는 화소 수 이하라고 본다(1부터 빈틈없이 매긴 번호). 그보다 크면 세지 않는다.
        if max <= labels.data.len() {
            let mut acc = vec![(0u64, 0u64, 0u64); max + 1];
            for i in 0..core.data.len() {
                let l = labels.data[i] as usize;
                if l == 0 || core.data[i] == 0 || near_boundary.data[i] != 0 {
                    continue;
                }
                let v = u64::from(gray.data[i]);
                let a = &mut acc[l];
                a.0 += 1;
                a.1 += v;
                a.2 += v * v;
            }
            for &(n, sum, sq) in &acc {
                d.interior_px += n;
                if n < MIX_MIN_PX {
                    continue;
                }
                let var = (sq as f64 - (sum as f64) * (sum as f64) / n as f64) / n as f64;
                if limit.is_finite() && var.max(0.0).sqrt() >= limit {
                    d.mixed_px += n;
                }
            }
        }
    }
    // 세로 줄: 열마다 위에서 아래로 이어진 Canny 경계 화소(영역 안쪽)의 길이를 잰다.
    for x in 0..w {
        let mut run = 0usize;
        for y in 0..=h {
            let on = y < h && edges.data[y * w + x] != 0 && core.data[y * w + x] != 0;
            if on {
                run += 1;
            } else {
                if run >= VERTICAL_RUN_MIN_PX {
                    d.vertical_edge_px += run as u64;
                }
                run = 0;
            }
        }
    }
    Ok(d)
}

/// 분석 한 번의 진단 값.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Diagnostics {
    /// 원본 영상의 분석 영역에서 잰 잡음 σ(DN). 재지 않았거나 잴 수 없었으면 `None`.
    pub noise_dn: Option<f64>,
    /// 분석 영역의 grain 밝기 퍼짐(DN, [`crate::estimate_contrast_dn`]). 재지 않았거나 잴 수 없었으면 `None`.
    pub contrast_dn: Option<f64>,
    /// 실제로 쓴 잡음 제거 세기(DN).
    pub denoise_h: f64,
    /// 대비 배수([`crate::contrast_factor`]). CLAHE 앞에서 `1 / 배수`배로 늘렸다. 1이면 늘리지 않았다.
    pub contrast_factor: f64,
    /// 영역 나누기의 DN 문턱에 곱한 문턱 단위([`crate::threshold_unit`]).
    pub threshold_unit: f64,
    /// Canny 경계와 최종 경계의 진단.
    pub edges: EdgeDiagnostics,
    /// 대비를 늘릴 때의 하한에 쓴 잡음(DN): `noise_dn`에 굵은 잡음 배수를 곱한 값
    /// ([`crate::NoiseEstimate::effective_dn`]). 키우거나 흐려진 그림이 아니면 `noise_dn`과 같다.
    pub noise_stretch_dn: Option<f64>,
    /// 모든 화소 쌍으로 잰 잡음(DN, grain 경계에 걸친 쌍을 덜어 내기 전). `noise_dn`보다 뚜렷이 크면
    /// grain이 화소로 작게 찍힌 영상이다.
    pub noise_all_pairs_dn: Option<f64>,
    /// 이웃 닮음 비([`crate::NoiseEstimate::near_ratio`]): 1화소 거리로 잰 잡음 / 4화소 거리로 잰 잡음.
    /// 낮으면 키우거나 흐려진 그림으로 보고 대비 늘리기와 문턱 낮추기를 줄였다
    /// ([`crate::NoiseEstimate::enlarged_weight`]).
    pub noise_near_ratio: Option<f64>,
    /// 화소 단위 평균 절편(가로·세로, 모든 부위. [`crate::Measurements::mean_intercept_px`]).
    pub mean_intercept_px: Option<f64>,
}

/// 안내의 종류.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HintKind {
    /// 밝기가 섞인 영역이 많고 남는 경계선은 적다: 경계 민감도를 올리거나 잡음 제거 세기를 낮춘다.
    RaiseSensitivity,
    /// 세로로 곧은 긴 선이 많다: 커튼 줄무늬 제거를 켠다.
    TryDestripe,
    /// 대비에 견주어 잡음이 크다: 결과를 눈으로 확인한다.
    LowSignalToNoise,
    /// grain이 화소로 너무 작게 찍혔다: 값이 크게 나올 수 있다. 배율이나 화소 수를 늘려 다시 찍는다.
    LowResolution,
    /// 키우거나 흐려진 그림이다(이웃 화소끼리 지나치게 닮았다): 원본 해상도의 영상을 쓴다.
    Enlarged,
}

impl HintKind {
    /// 영문 식별자.
    pub fn key(self) -> &'static str {
        match self {
            HintKind::RaiseSensitivity => "raise_sensitivity",
            HintKind::TryDestripe => "try_destripe",
            HintKind::LowSignalToNoise => "low_snr",
            HintKind::LowResolution => "low_resolution",
            HintKind::Enlarged => "enlarged",
        }
    }
}

/// 설정 안내 하나.
#[derive(Debug, Clone, PartialEq)]
pub struct Hint {
    /// 종류.
    pub kind: HintKind,
    /// 화면에 보일 문장.
    pub message: String,
}

/// "덜 나뉨" 안내의 기준: 섞인 넓이 비율 > `HINT_MIXED_SLOPE x 남는 비율 + HINT_MIXED_OFFSET`.
///
/// 섞인 넓이 비율은 밝기가 다른 grain이 한 영역으로 합쳐진 정도이고, 남는 비율은 Canny가 찾았지만 쓰이지 않은
/// 선의 정도다. 섞인 영역이 많은데 남는 선이 적으면 Canny가 경계를 찾지 못한 것이므로 민감도를 올릴 여지가 있다.
/// 남는 선이 많으면(잡음이 큰 영상) 섞여 보이는 것이 grain 안의 얼룩·잡음일 가능성이 커서 안내하지 않는다.
/// 합성 이미지로 잰 결과는 `pg_eval`의 `grain_table --brief`(안내 열)로 다시 볼 수 있다.
pub const HINT_MIXED_SLOPE: f64 = 2.0;
/// [`HINT_MIXED_SLOPE`]와 함께 쓰는 덧값.
pub const HINT_MIXED_OFFSET: f64 = 0.05;
/// 세로 줄 비율이 이보다 높고 줄무늬 제거가 다 켜져 있지 않으면 커튼 줄무늬 제거를 안내한다.
pub const HINT_VERTICAL_MAX: f64 = 0.20;
/// 화소 단위 평균 절편이 이보다 작으면 "해상도가 모자란다"고 안내한다.
///
/// 경계 찾기는 화소 기준의 창을 쓴다(잡음 제거의 비교 창 7화소, 경계선과 틈 메우기로 덮이는 폭 3화소,
/// 최소 grain 넓이 20화소). 평균 절편이 12화소보다 작으면 폭 3~4화소의 쌍정 띠와 작은 grain이 이웃에 붙어
/// 값이 크게 나온다(`pg_eval`의 `grain_linearity` 예제로 잰다).
pub const HINT_MIN_INTERCEPT_PX: f64 = 12.0;

impl Diagnostics {
    /// 신호 대 잡음비: 밝기 퍼짐 / 잡음 σ. 둘 다 잰 경우에만 값이 있다.
    pub fn snr(&self) -> Option<f64> {
        match (self.contrast_dn, self.noise_dn) {
            (Some(c), Some(n)) if n > 0.0 => Some(c / n),
            _ => None,
        }
    }

    /// 진단 값으로 설정 안내를 만든다(없으면 빈 목록). 기준은 상수 `HINT_*`와 [`CONTRAST_MIN_SNR`]이다.
    ///
    /// 안내는 "이렇게 해 보라"는 제안일 뿐 결과를 바꾸지 않는다. 크게 덜 나뉜 경우만 잡아낸다: 조금 덜 나뉜 것과
    /// 더 나뉜 것(잡음을 경계로 잡은 것)은 이 값들로 가려지지 않았다. 겹쳐 그린 그림으로 확인해야 한다.
    pub fn hints(&self, settings: &Settings) -> Vec<Hint> {
        let mut out = Vec::new();
        let pct = |v: f64| format!("{:.0} %", 100.0 * v);
        if let (Some(m), Some(u)) = (self.edges.mixed_share(), self.edges.unused_ratio())
            && m > HINT_MIXED_SLOPE * u + HINT_MIXED_OFFSET
        {
            out.push(Hint {
                kind: HintKind::RaiseSensitivity,
                message: format!(
                    "넓이의 {}가 밝기가 고르지 않은 영역이고, 찾은 경계선 가운데 쓰이지 않은 것은 {}뿐입니다. 밝기가 다른 grain이 한 덩어리로 남았을 수 있습니다. '경계 민감도'를 올리거나 '잡음 제거 세기'를 낮춰 보세요.",
                    pct(m),
                    pct(u)
                ),
            });
        }
        if let Some(v) = self.edges.vertical_share()
            && v > HINT_VERTICAL_MAX
            && settings.destripe_strength < 1.0
        {
            out.push(Hint {
                kind: HintKind::TryDestripe,
                message: format!(
                    "찾은 경계선의 {}가 세로로 곧고 긴 선입니다(기준 {} 이하). 커튼 줄무늬일 수 있습니다. '커튼 줄무늬 제거'를 1로 올려 보세요. 세로로 긴 grain이 많은 이미지라면 그대로 두세요.",
                    pct(v),
                    pct(HINT_VERTICAL_MAX)
                ),
            });
        }
        if let Some(snr) = self.snr()
            && snr < CONTRAST_MIN_SNR
        {
            out.push(Hint {
                kind: HintKind::LowSignalToNoise,
                message: format!(
                    "grain 밝기 퍼짐이 잡음의 {snr:.0}배뿐입니다(기준 {CONTRAST_MIN_SNR:.0}배 이상). 밝기 차가 작은 경계는 잡음에 묻혀 놓치거나 잡음이 경계로 잡힐 수 있습니다. 결과를 겹쳐 보고 확인하세요. 더 천천히 주사하거나 대비를 높여 다시 찍으면 나아집니다."
                ),
            });
        }
        let low_res = self
            .mean_intercept_px
            .filter(|l| *l < HINT_MIN_INTERCEPT_PX);
        if let Some(l) = low_res {
            out.push(Hint {
                kind: HintKind::LowResolution,
                message: format!(
                    "grain 평균 절편이 {l:.0}화소뿐입니다(기준 {HINT_MIN_INTERCEPT_PX:.0}화소 이상). 해상도가 모자라 값이 크게 나올 수 있습니다: 작은 grain과 얇은 쌍정이 이웃 grain에 붙습니다. 배율을 높이거나 화소 수를 늘려 다시 찍으면 나아집니다. 조건끼리 견줄 때는 이 이미지의 값이 실제보다 크다고 보세요."
                ),
            });
        }
        // grain이 화소로 아주 작으면 고른 곳이 거의 없어 닮음 비도 낮게 나오므로, 해상도 안내가 나갈 때는 내지 않는다.
        if let Some(r) = self.noise_near_ratio
            && r < NOISE_NEAR_RATIO_REF
            && low_res.is_none()
        {
            out.push(Hint {
                kind: HintKind::Enlarged,
                message: format!(
                    "이웃 화소끼리 밝기가 지나치게 닮았습니다(닮음 비 {r:.2}, 기준 {NOISE_NEAR_RATIO_REF:.2} 이상). 키우거나 흐려진 그림, 굵게 압축된 그림으로 보입니다. 화소보다 굵은 얼룩이 경계로 잡힐 수 있어 대비 늘리기와 문턱 낮추기를 줄였습니다. 그래도 grain 안이 잘게 나뉘어 값이 작게 나올 수 있으니 겹쳐 보고 확인하세요. 장비에서 저장한 원본 TIFF를 쓰면 더 정확합니다."
                ),
            });
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use pg_img::Image;

    fn mask(w: usize, h: usize, f: impl Fn(usize, usize) -> bool) -> Mask {
        Image {
            w,
            h,
            data: (0..w * h).map(|i| u8::from(f(i % w, i / w))).collect(),
        }
    }

    #[test]
    fn counts_support_unused_and_vertical_runs_by_hand() {
        // 영역은 영상 테두리에서 한 화소 안쪽까지다(58x58). 센 영역은 거기서 6화소 더 안쪽인 46x46이다.
        let (w, h) = (60, 60);
        let region = mask(w, h, |x, y| (1..59).contains(&x) && (1..59).contains(&y));
        // 최종 경계: x = 30인 세로선.
        let boundaries = mask(w, h, |x, _| x == 30);
        // Canny: x = 31인 세로선(위쪽 절반만) + x = 45인 세로선(전체. 최종 경계와 멀다).
        let edges = mask(w, h, |x, y| (x == 31 && y < 30) || x == 45);
        let d = edge_diagnostics(&edges, &region, &boundaries, None).unwrap();
        // 센 영역의 행은 y = 7..=52(46행).
        assert_eq!(d.core_px, 46 * 46);
        assert_eq!(d.boundary_px, 46);
        // 받침: Canny 선(y < 30)에서 2화소 안인 y <= 31의 경계 화소 = y 7..=31(25개).
        assert_eq!(d.supported_boundary_px, 25);
        // Canny: x = 31은 y 7..=29(23개), x = 45는 46개.
        assert_eq!(d.edge_px, 23 + 46);
        assert_eq!(d.unused_edge_px, 46);
        // 두 선 모두 세로로 16화소 이상 이어진다.
        assert_eq!(d.vertical_edge_px, d.edge_px);
        assert!((d.support_ratio().unwrap() - 25.0 / 46.0).abs() < 1e-12);
        assert!((d.unused_ratio().unwrap() - 46.0 / 69.0).abs() < 1e-12);
        // 밝기가 섞인 영역: 왼쪽 영역(1번)은 위아래 밝기가 40 DN 다르고 오른쪽(2번)은 고르다.
        let labels: Labels = Image {
            w,
            h,
            data: (0..w * h)
                .map(|i| if i % w <= 30 { 1 } else { 2 })
                .collect(),
        };
        let gray: Gray8 = Image {
            w,
            h,
            data: (0..w * h)
                .map(|i| if i % w <= 30 && i / w < 30 { 100 } else { 140 })
                .collect(),
        };
        let m =
            edge_diagnostics(&edges, &region, &boundaries, Some((&labels, &gray, 4.0))).unwrap();
        // 속 화소: 경계(x = 30)에서 2화소 넘게 떨어진 x 7..=27(21열)과 x 33..=52(20열), 46행.
        assert_eq!(m.interior_px, (21 + 20) * 46);
        assert_eq!(m.mixed_px, 21 * 46);
        let none =
            edge_diagnostics(&edges, &region, &boundaries, Some((&labels, &gray, 30.0))).unwrap();
        assert_eq!(none.mixed_px, 0);
        // 가로선은 세로 줄이 아니다.
        let flat = mask(w, h, |_, y| y == 20);
        let d2 = edge_diagnostics(&flat, &region, &boundaries, None).unwrap();
        assert_eq!(d2.vertical_edge_px, 0);
        assert!(edge_diagnostics(&Mask::new(5, 5), &region, &boundaries, None).is_err());
    }

    #[test]
    fn ratios_do_not_depend_on_magnification() {
        // 같은 그림을 2배로 키워도(grain이 화소로 2배) 받침 비율과 남는 비율은 거의 같다.
        // Canny 화소 비율은 절반쯤이 된다.
        let make = |k: usize| {
            let (w, h) = (100 * k, 100 * k);
            let region = mask(w, h, |_, _| true);
            let boundaries = mask(w, h, |x, y| x % (20 * k) == 0 || y % (20 * k) == 0);
            // Canny는 세로 경계만 찾았고, 칸 가운데에 쓰이지 않는 가로선이 하나씩 있다.
            let edges = mask(w, h, |x, y| x % (20 * k) == 0 || y % (20 * k) == 10 * k);
            edge_diagnostics(&edges, &region, &boundaries, None).unwrap()
        };
        let (a, b) = (make(1), make(3));
        assert!((a.support_ratio().unwrap() - b.support_ratio().unwrap()).abs() < 0.12);
        assert!((a.unused_ratio().unwrap() - b.unused_ratio().unwrap()).abs() < 0.12);
        assert!(a.edge_fraction().unwrap() > 2.0 * b.edge_fraction().unwrap());
    }

    #[test]
    fn hints_follow_the_documented_limits() {
        let s = Settings::default();
        let good = Diagnostics {
            noise_dn: Some(4.0),
            contrast_dn: Some(120.0),
            denoise_h: 9.0,
            contrast_factor: 1.0,
            threshold_unit: 1.0,
            edges: EdgeDiagnostics {
                core_px: 10_000,
                edge_px: 500,
                boundary_px: 400,
                supported_boundary_px: 380,
                unused_edge_px: 100,
                vertical_edge_px: 10,
                interior_px: 8000,
                mixed_px: 400,
            },
            noise_stretch_dn: Some(4.0),
            noise_all_pairs_dn: Some(4.0),
            noise_near_ratio: Some(0.7),
            mean_intercept_px: Some(40.0),
        };
        assert!(good.hints(&s).is_empty());
        assert_eq!(good.snr(), Some(30.0));
        // 섞인 영역이 많고(60 %) 남는 선이 적으면(20 %) 민감도를 올리라고 안내한다.
        let mut d = good;
        d.edges.mixed_px = 4800;
        assert_eq!(d.hints(&s)[0].kind, HintKind::RaiseSensitivity);
        // 남는 선이 많으면(60 %) 같은 섞임에도 안내하지 않는다.
        d.edges.unused_edge_px = 300;
        assert!(d.hints(&s).is_empty());
        // 세로 줄 안내는 줄무늬 제거가 다 켜져 있으면 내지 않는다.
        let mut d = good;
        d.edges.vertical_edge_px = 200;
        assert!(d.hints(&s).is_empty());
        let off = Settings {
            destripe_strength: 0.0,
            ..Settings::default()
        };
        assert_eq!(d.hints(&off)[0].kind, HintKind::TryDestripe);
        let mut d = good;
        d.noise_dn = Some(12.0);
        let h = d.hints(&s);
        assert_eq!(h.len(), 1);
        assert_eq!(h[0].kind, HintKind::LowSignalToNoise);
        assert!(h[0].message.contains("10배"));
        // grain이 화소로 작으면 해상도 안내, 이웃 화소끼리 지나치게 닮았으면 키운 그림 안내.
        let mut d = good;
        d.mean_intercept_px = Some(9.4);
        let h = d.hints(&s);
        assert_eq!(h.len(), 1);
        assert_eq!(h[0].kind, HintKind::LowResolution);
        assert!(h[0].message.contains("9화소") && h[0].message.contains("크게"));
        d.mean_intercept_px = Some(HINT_MIN_INTERCEPT_PX);
        assert!(d.hints(&s).is_empty());
        let mut d = good;
        d.noise_near_ratio = Some(0.25);
        let h = d.hints(&s);
        assert_eq!(h.len(), 1);
        assert_eq!(h[0].kind, HintKind::Enlarged);
        assert!(h[0].message.contains("0.25") && h[0].message.contains("원본 TIFF"));
        // 잰 값이 없으면 안내도 없다.
        assert!(Diagnostics::default().hints(&s).is_empty());
    }
}
