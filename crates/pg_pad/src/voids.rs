//! 접합면 void 자동 검출(분석 2: joint void + 결정 size).
//!
//! 접합 쌍(CASE 1)의 Cu ROI 안에서 접합선 둘레의 void를 찾아, `pg_measure::bond_metrics_with_voids`가 받는
//! 화소별 void 등급 영상을 만든다. 등급 숫자는 `pg_measure::void_class`와 같다:
//! 0 = 보지 않음, 1 = 보았고 void 아님, 2 = void 의심, 3 = void 확정.
//!
//! # 원리
//!
//! 이온 채널링 영상에서 Cu grain은 방위에 따라 밝기가 다르지만 어느 grain이든 신호가 나온다. void는 재료가
//! 없어 신호가 거의 없으므로 **영상의 검정 수준**에 놓인다. 그리고 grain은 넓은 덩어리인데, 접합면의 void는
//! 접합선 둘레에 놓인 작은(납작한) 덩어리다. 이 두 가지만 쓴다.
//!
//! 1. **볼 곳**: ROI 안에서 접합선 위아래 띠(반폭은 ROI 높이의 15 %, 대략 grain 하나 높이). 띠 안의 화소는
//!    모두 등급 1 이상을 받는다(접합선에 닿은 열은 빠짐없이 '본 곳'이 된다).
//! 2. **Cu의 어두운 끝**: 띠 밖 ROI(가장자리의 번진 재질 경계는 뺀다)에서 3x3 평균 밝기의 어두운 쪽 1 %.
//!    3x3 평균을 쓰므로 가는 쌍정 띠처럼 좁고 어두운 Cu도 들어가고, 화소 잡음에는 끌려가지 않는다.
//!    그 어두운 Cu에서 화소가 3x3 평균과 벗어난 크기가 그 밝기에서의 잡음이다.
//!    접합면 void는 띠 안에 있으므로 이 값을 더럽히지 않는다.
//! 3. **검정 수준**: ROI가 걸친 행 전체(절연막 포함)에서 가장 어두운 0.1 % 밝기.
//! 4. **void 밝기**: 검정과 "Cu의 어두운 끝" 사이를 재서, 가운데보다 어두운(검정에 더 가까운) 화소를 void의
//!    범위로 본다(가장 어두운 Cu보다 잡음의 4배 넘게 어두워야 한다). 검정이 가장 어두운 Cu와 구별되지 않는
//!    영상(grain이 검정만큼 어두운 영상)은 밝기로 가릴 수 없으므로 띠를 '보지 않음'으로 남기고 `NotFound`로 알린다.
//! 5. **덩어리의 크기와 속**: 띠 안의 어두운 화소에서 출발해 이어진 어두운 화소(띠 밖 ROI 포함)를 한 덩어리로 묶고
//!    - 가로나 두께가 3화소에 못 미치거나 두께가 가로의 2배를 넘으면(세로 줄) 분해되지 않은 가는 선·커튼 줄로
//!      보고 void로 치지 않는다. 접합면 void는 접합면을 따라 납작하거나 둥글다. 다만 접합선과 나란히 누워 가로가
//!      6화소 이상이고 아래의 '크다' 기준(띠 반폭의 1/3) 이하인 작은 덩어리는 두께 2화소도 받는다(납작한 void는
//!      두께 방향으로만 번져 한 화소쯤 얇게 잡힌다).
//!      그때는 남은 화소가 모두 속이므로 아래의 속 기준을 덩어리의 3/4에 건다.
//!    - 접합선에 수직인 두께가 띠 반폭의 1/3을 넘으면 void치고는 크다(검정에 가까운 grain일 수 있고, 그 안의
//!      void는 가릴 수 없다). **의심(2)** 으로 두고 확인을 청한다.
//!    - 덩어리의 속(어두운 쪽 1/4)이 검정 쪽 1/4 안까지 내려가지 않으면 void가 아니다. 어두운 grain이나
//!      쌍정 띠가 잡음 때문에 조각조각 걸린 것은 속이 검정이 아니다.
//!    - 그 밖의 작은 덩어리는 **확정(3)** 이다.
//!
//! # 한계
//!
//! - 검정만큼 어두운 grain 안이나 바로 옆의 void는 보이지 않는다(영상에 정보가 없다). 그런 grain이 넓으면
//!   의심으로 알리지만, 좁거나 세로로 길면 알리지 못한다.
//! - 덩어리의 가장자리는 "검정과 Cu의 어두운 끝의 가운데 밝기"에서 끊으므로, 밝은 grain 속 void는 실제보다
//!   한 화소쯤 작게 잡힌다. 두께가 2화소에 못 미치거나, 2화소이면서 가로가 6화소에 못 미치거나 띠 반폭의 1/3보다
//!   긴 void와
//!   흐려서 검정까지 내려가지 않는 작은 void는 잡지 못한다.
//! - 띠 안에 있는 작은 pore도 void로 잡는다(접합선에 닿지 않으면 BIF에는 영향이 없다).
//! - 띠 밖에 pore가 아주 많으면(ROI 넓이의 1 % 가까이) "Cu의 어두운 끝"이 검정 쪽으로 끌려가 덜 잡는다.
//! - 검정 수준은 ROI와 같은 높이에 있는 가장 어두운 것으로 정한다. void보다 훨씬 어두운 것이 그 높이에
//!   넓게 있으면 void의 속이 검정에 못 미친다고 보아 놓칠 수 있다.
//! - 아주 어두운 grain 위에 놓인 폭 3화소 이상의 짧은 커튼 줄, 어두운 grain 사이 접합면의 굵은 어두운 선은
//!   void로 잘못 잡을 수 있다.
//!
//! 합성 이미지와, 합성 이미지의 접합면에 그려 넣은 렌즈 모양 void로만 검증했다. 회사 이미지로 확인해야 한다.

use pg_img::geom::{LineY, Polygon};
use pg_img::{Gray8, Mask};

use crate::types::OutlineStatus;

/// void 등급(= `pg_measure::void_class`).
pub mod void_grade {
    /// 보지 않음.
    pub const UNREVIEWED: u8 = 0;
    /// 보았고 void 아님.
    pub const NONE: u8 = 1;
    /// void 의심.
    pub const SUSPECTED: u8 = 2;
    /// void 확정.
    pub const CONFIRMED: u8 = 3;
}

/// 띠 반폭을 스스로 정할 때 ROI 높이에 곱하는 비율(위아래 pad를 합친 높이의 15 %, 대략 grain 하나 높이).
const BAND_FRAC: f64 = 0.15;
/// 띠 반폭의 하한(화소).
const MIN_BAND_HALF: usize = 4;
/// 기준 화소(띠 밖 ROI)가 이보다 적으면 띠 안도 함께 쓰고, 그래도 모자라면 찾지 않는다.
const REF_PIXELS_MIN: u64 = 400;
/// "Cu의 어두운 끝"으로 삼는 3x3 평균 밝기의 순위(어두운 쪽에서 이 비율).
const DARK_FRAC: f64 = 0.01;
/// 잡음을 재는 어두운 Cu의 범위(어두운 쪽에서 이 비율까지).
const NOISE_FRAC: f64 = 0.05;
/// void는 가장 어두운 Cu보다 잡음의 이 배수 넘게 어두워야 한다.
const NOISE_K: f64 = 4.0;
/// 잡음 시그마의 하한(DN, 8비트 반올림).
const NOISE_FLOOR_DN: f64 = 0.5;
/// 검정 수준으로 삼는 밝기 순위(어두운 쪽에서 이 비율).
const BLACK_FRAC: f64 = 0.001;
/// 덩어리의 가장자리로 보는 밝기: 검정에서 "Cu의 어두운 끝"까지의 이 비율(가운데).
const EDGE_FRAC: f64 = 0.5;
/// 덩어리의 속(어두운 쪽 1/4)이 닿아야 하는 밝기: 검정에서 "Cu의 어두운 끝"까지의 이 비율.
const CORE_FRAC: f64 = 0.25;
/// 덩어리의 가로·두께가 이 화소 수에 못 미치면 분해되지 않은 가는 선으로 본다.
const MIN_RESOLVED_PX: usize = 3;
/// 접합선을 따라 누운 얇은(두께 2화소) 덩어리는 화소의 이 비율이 속 기준 안이어야 한다(남은 화소가 모두 속이다).
const THIN_CORE_SHARE: f64 = 0.75;
/// 확정 void가 접합선 열의 이 비율을 넘게 덮으면 확인을 청한다.
const WIDE_VOID_FRAC: f64 = 0.3;

/// 등급을 매기는 동안만 쓰는 표시: 지금 묶고 있는 덩어리.
const MARK_BUSY: u8 = 255;
/// 등급을 매기는 동안만 쓰는 표시: 어둡지만 void가 아닌 가는 선.
const MARK_LINE: u8 = 254;

const REASON_BAD_INPUT: &str = "영상이나 접합선 값이 올바르지 않아 void를 찾지 못했습니다.";
const REASON_NO_BAND: &str = "접합선이 분석 영역을 지나지 않아 void를 찾지 못했습니다.";
const REASON_TOO_SMALL: &str = "분석 영역이 너무 작아 void를 찾지 못했습니다.";
const REASON_NOT_SEPARABLE: &str = "이 영상은 가장 어두운 grain이 검정만큼 어두워 void를 자동으로 가려내지 못했습니다. \
     접합면을 직접 확인해 주세요.";
const REASON_LARGE_DARK: &str =
    "접합면 근처에 넓고 아주 어두운 곳이 있습니다. void인지 어두운 grain인지 확인해 주세요.";
const REASON_WIDE_VOID: &str =
    "접합면의 많은 부분이 void로 보입니다. 접합선 위치와 void 표시가 맞는지 확인해 주세요.";

/// void 검출 설정.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct BondVoidParams {
    /// 접합선 위아래로 볼 띠의 반폭(화소). 0이면 영상 크기에 맞춰 스스로 정한다.
    pub band_half_px: u32,
}

/// void 검출 결과.
#[derive(Debug, Clone, PartialEq)]
pub struct BondVoidDetection {
    /// 화소별 void 등급(영상과 같은 크기, 값은 [`void_grade`]).
    pub grades: Gray8,
    /// 찾은 void 덩어리 수(확정 기준).
    pub void_count: usize,
    /// `Auto`: 자기 점검 통과(등급을 그대로 써도 됨). `NeedsConfirm`: 눈으로 확인이 필요. `NotFound`: 보지 못함.
    pub status: OutlineStatus,
    /// 상태의 사유(한국어 한 줄씩). `Auto`면 비어 있다.
    pub reasons: Vec<String>,
    /// 의심(2)으로 둔 덩어리 수.
    pub suspected_count: usize,
    /// 실제로 본 띠의 반폭(화소). 보지 못했으면 0.
    pub band_half_px: u32,
}

/// 보지 못한 결과(등급은 모두 0).
fn not_found(mut grades: Gray8, reason: &str) -> BondVoidDetection {
    grades.data.fill(void_grade::UNREVIEWED);
    BondVoidDetection {
        grades,
        void_count: 0,
        status: OutlineStatus::NotFound,
        reasons: vec![reason.to_string()],
        suspected_count: 0,
        band_half_px: 0,
    }
}

/// 실수 행 좌표를 `0..=h`의 행 번호로 바꾼다(NaN과 음수는 0).
fn to_row(v: f64, h: usize) -> usize {
    if v.is_nan() || v <= 0.0 {
        0
    } else if v >= h as f64 {
        h
    } else {
        v as usize
    }
}

/// 어두운 쪽에서 `frac` 비율에 해당하는 밝기(적어도 가장 어두운 화소 하나는 센다). `total`은 0보다 커야 한다.
fn hist_level(hist: &[u64; 256], total: u64, frac: f64) -> u8 {
    let target = ((frac * total as f64).ceil() as u64).clamp(1, total);
    let mut cum = 0u64;
    for (v, &c) in hist.iter().enumerate() {
        cum += c;
        if cum >= target {
            return v as u8;
        }
    }
    255
}

/// ROI와 띠의 기하: ROI가 걸친 범위와, 열마다 띠의 행 범위(`lo[x] ..hi[x]`).
struct Band {
    x0: usize,
    x1: usize,
    y0: usize,
    y1: usize,
    lo: Vec<usize>,
    hi: Vec<usize>,
}

impl Band {
    #[inline]
    fn has(&self, x: usize, y: usize) -> bool {
        y >= self.lo[x] && y < self.hi[x]
    }
}

/// 기준 화소(ROI 가장자리에서 `inset`화소 넘게 안쪽, `with_band`가 거짓이면 띠 밖)마다 `f(화소 위치, 3x3 평균)`을 부른다.
///
/// 안쪽인지는 `inset`만큼 떨어진 8방향의 점이 모두 ROI 안인지로 본다(다각형 ROI를 그만큼 줄인 것의 근사).
fn for_each_reference(
    gray: &Gray8,
    mask: &Mask,
    band: &Band,
    inset: usize,
    with_band: bool,
    mut f: impl FnMut(usize, u8),
) {
    let (w, h) = (gray.w, gray.h);
    let e = inset.max(1);
    if w <= 2 * e || h <= 2 * e {
        return;
    }
    for y in band.y0.max(e)..=band.y1.min(h - 1 - e) {
        for x in band.x0.max(e)..=band.x1.min(w - 1 - e) {
            if !with_band && band.has(x, y) {
                continue;
            }
            let i = y * w + x;
            let inside = mask.data[i] != 0
                && mask.data[i - e] != 0
                && mask.data[i + e] != 0
                && mask.data[i - e * w] != 0
                && mask.data[i + e * w] != 0
                && mask.data[i - e * w - e] != 0
                && mask.data[i - e * w + e] != 0
                && mask.data[i + e * w - e] != 0
                && mask.data[i + e * w + e] != 0;
            if !inside {
                continue;
            }
            let mut sum = 0u32;
            for r in [i - w, i, i + w] {
                sum += u32::from(gray.data[r - 1])
                    + u32::from(gray.data[r])
                    + u32::from(gray.data[r + 1]);
            }
            f(i, ((sum + 4) / 9) as u8);
        }
    }
}

/// "Cu의 어두운 끝" 밝기와 그 밝기에서의 화소 잡음 시그마. 기준 화소가 모자라면 `None`.
fn dark_reference(
    gray: &Gray8,
    mask: &Mask,
    band: &Band,
    inset: usize,
    with_band: bool,
) -> Option<(f64, f64)> {
    let mut hist = [0u64; 256];
    let mut total = 0u64;
    for_each_reference(gray, mask, band, inset, with_band, |_, m| {
        hist[m as usize] += 1;
        total += 1;
    });
    if total < REF_PIXELS_MIN {
        return None;
    }
    let floor = hist_level(&hist, total, DARK_FRAC);
    let dark_top = hist_level(&hist, total, NOISE_FRAC);
    // 어두운 Cu에서 화소가 3x3 평균과 벗어난 크기의 중앙값 -> 시그마.
    let mut dev = [0u64; 256];
    let mut n = 0u64;
    for_each_reference(gray, mask, band, inset, with_band, |i, m| {
        if m <= dark_top {
            dev[gray.data[i].abs_diff(m) as usize] += 1;
            n += 1;
        }
    });
    if n == 0 {
        return None;
    }
    let sigma = (1.4826 * f64::from(hist_level(&dev, n, 0.5))).max(NOISE_FLOOR_DN);
    Some((f64::from(floor), sigma))
}

/// void로 보는 밝기 기준.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct VoidLevels {
    /// 덩어리의 가장자리 기준: 이보다 어두운 화소가 void의 범위다.
    pub limit: f64,
    /// 덩어리의 속(어두운 쪽 1/4)이 닿아야 하는 밝기.
    pub core_limit: f64,
}

/// 띠의 반폭 `half`에 맞춘 기준 화소의 안쪽 거리.
fn reference_inset(half: usize) -> usize {
    (half / 4).clamp(2, 16)
}

/// "Cu의 어두운 끝"(띠 밖 ROI, 모자라면 띠 포함)과 검정 수준(ROI가 걸친 행 전체)에서 void 밝기 기준을 정한다.
/// 검정이 가장 어두운 Cu와 구별되지 않으면 사유를 돌려준다.
fn void_levels(
    gray: &Gray8,
    mask: &Mask,
    band: &Band,
    half: usize,
) -> Result<VoidLevels, &'static str> {
    let w = gray.w;
    // Cu의 어두운 끝과 그 밝기에서의 잡음.
    let inset = reference_inset(half);
    let Some((cu_floor, sigma)) = dark_reference(gray, mask, band, inset, false)
        .or_else(|| dark_reference(gray, mask, band, inset, true))
    else {
        return Err(REASON_TOO_SMALL);
    };
    // 검정 수준: ROI가 걸친 행 전체에서 가장 어두운 쪽.
    let mut hist = [0u64; 256];
    for row in gray.data.chunks_exact(w).take(band.y1 + 1).skip(band.y0) {
        for &v in row {
            hist[v as usize] += 1;
        }
    }
    let roi_h = band.y1 + 1 - band.y0;
    let total = (roi_h as u64).saturating_mul(w as u64).max(1);
    let black = f64::from(hist_level(&hist, total, BLACK_FRAC));
    let below_noise = cu_floor - NOISE_K * sigma;
    if black >= below_noise {
        return Err(REASON_NOT_SEPARABLE);
    }
    // 가장자리 기준(덩어리의 범위)과 속 기준(덩어리의 어두운 쪽 1/4이 닿아야 하는 밝기).
    Ok(VoidLevels {
        limit: below_noise.min(black + EDGE_FRAC * (cu_floor - black)),
        core_limit: black + CORE_FRAC * (cu_floor - black),
    })
}

/// 접합선을 아직 모를 때(접합선 찾기의 void 줄 단서) ROI 전체를 기준으로 잰 void 밝기 기준.
/// [`detect_bond_voids`]와 같은 규칙이다. 다만 접합선 둘레 띠를 뺄 수 없으므로 ROI 전체에서 "Cu의 어두운 끝"을 잰다
/// (void는 ROI 넓이의 아주 작은 부분이라 어두운 쪽 1 % 순위를 거의 움직이지 않는다).
/// `half`는 기준 화소를 ROI 가장자리에서 얼마나 안쪽에서 고를지 정하는 길이(화소)다. 잴 수 없으면 `None`.
pub(crate) fn roi_void_levels(gray: &Gray8, mask: &Mask, half: usize) -> Option<VoidLevels> {
    let (w, h) = (gray.w, gray.h);
    if w.checked_mul(h) != Some(gray.data.len()) || mask.w != w || mask.h != h {
        return None;
    }
    let (mut x0, mut x1, mut y0, mut y1) = (usize::MAX, 0usize, usize::MAX, 0usize);
    for (y, row) in mask.data.chunks_exact(w).enumerate() {
        if let Some(first) = row.iter().position(|&m| m != 0) {
            let last = row.iter().rposition(|&m| m != 0).unwrap_or(first);
            x0 = x0.min(first);
            x1 = x1.max(last);
            y0 = y0.min(y);
            y1 = y1.max(y);
        }
    }
    if x0 > x1 || y0 > y1 {
        return None;
    }
    // 띠가 없는 기하(모든 열에서 띠가 비어 있다).
    let band = Band {
        x0,
        x1,
        y0,
        y1,
        lo: vec![0; w],
        hi: vec![0; w],
    };
    void_levels(gray, mask, &band, half).ok()
}

/// Cu ROI(`roi`)와 접합선(`bond`)을 받아 접합선 둘레의 void를 찾는다. 같은 입력이면 늘 같은 결과다.
///
/// 받는 것: 8비트 영상, Cu ROI 다각형(화소 가장자리 좌표), 접합선, 설정.
/// 돌려주는 것: 영상과 같은 크기의 등급 영상과 상태. 띠 안의 ROI 화소는 모두 1 이상이고, 띠 밖은 띠 안에서
/// 이어진 void 덩어리(2 또는 3)만 값을 갖는다. 영상·다각형·접합선이 올바르지 않거나 띠를 잡을 수 없으면
/// panic하지 않고 등급이 모두 0인 `NotFound`를 돌려준다(영상의 `w * h`와 자료 길이가 다르면 등급 영상은 0x0이다).
pub fn detect_bond_voids(
    gray: &Gray8,
    roi: &Polygon,
    bond: &LineY,
    params: &BondVoidParams,
) -> BondVoidDetection {
    let (w, h) = (gray.w, gray.h);
    if w.checked_mul(h) != Some(gray.data.len()) {
        let empty = Gray8 {
            w: 0,
            h: 0,
            data: Vec::new(),
        };
        return not_found(empty, REASON_BAD_INPUT);
    }
    let mut grades = Gray8 {
        w,
        h,
        data: vec![void_grade::UNREVIEWED; gray.data.len()],
    };
    if w == 0 || h == 0 || !bond.is_finite() {
        return not_found(grades, REASON_BAD_INPUT);
    }
    let mask = match roi.rasterize(w, h) {
        Ok(m) if m.w == w && m.h == h && m.data.len() == gray.data.len() => m,
        _ => return not_found(grades, REASON_BAD_INPUT),
    };

    // ROI가 걸친 범위.
    let (mut x0, mut x1, mut y0, mut y1) = (usize::MAX, 0usize, usize::MAX, 0usize);
    for (y, row) in mask.data.chunks_exact(w).enumerate() {
        for (x, &m) in row.iter().enumerate() {
            if m != 0 {
                x0 = x0.min(x);
                x1 = x1.max(x);
                y0 = y0.min(y);
                y1 = y1.max(y);
            }
        }
    }
    if x0 > x1 || y0 > y1 {
        return not_found(grades, REASON_NO_BAND);
    }

    // 띠: 화소 중심이 접합선에서 반폭 안에 있는 행.
    let roi_h = y1 - y0 + 1;
    let half = if params.band_half_px > 0 {
        params.band_half_px as usize
    } else {
        (BAND_FRAC * roi_h as f64).round() as usize
    };
    let half = half.clamp(MIN_BAND_HALF, h.max(MIN_BAND_HALF));
    let mut band = Band {
        x0,
        x1,
        y0,
        y1,
        lo: vec![0; w],
        hi: vec![0; w],
    };
    let mut band_cols = 0usize;
    for x in x0..=x1 {
        let yc = bond.y_at(x as f64 + 0.5);
        let lo = to_row((yc - half as f64 - 0.5).ceil(), h);
        let hi = to_row((yc + half as f64 - 0.5).floor() + 1.0, h).max(lo);
        band.lo[x] = lo;
        band.hi[x] = hi;
        let mut any = false;
        for y in lo..hi {
            let i = y * w + x;
            if mask.data[i] != 0 {
                grades.data[i] = void_grade::NONE;
                any = true;
            }
        }
        band_cols += usize::from(any);
    }
    if band_cols == 0 {
        return not_found(grades, REASON_NO_BAND);
    }

    let levels = match void_levels(gray, &mask, &band, half) {
        Ok(l) => l,
        Err(reason) => return not_found(grades, reason),
    };
    let (limit, core_limit) = (levels.limit, levels.core_limit);
    let is_dark = |i: usize| f64::from(gray.data[i]) < limit;

    // 띠 안의 어두운 화소에서 출발해 덩어리(8-이웃, 띠 밖 ROI로도 이어 간다)를 묶고 크기로 등급을 매긴다.
    // 훑는 순서가 정해져 있어 결과가 늘 같다.
    let tall = (half / 3).max(2 * MIN_RESOLVED_PX) as f64;
    let (mut void_count, mut suspected_count) = (0usize, 0usize);
    let mut stack: Vec<usize> = Vec::new();
    let mut comp: Vec<usize> = Vec::new();
    for y in y0..=y1 {
        for x in x0..=x1 {
            let start = y * w + x;
            if grades.data[start] != void_grade::NONE || !is_dark(start) {
                continue;
            }
            comp.clear();
            stack.push(start);
            grades.data[start] = MARK_BUSY;
            let (mut cx0, mut cx1) = (x, x);
            let (mut d_min, mut d_max) = (f64::INFINITY, f64::NEG_INFINITY);
            let mut levels = [0u64; 256];
            while let Some(i) = stack.pop() {
                comp.push(i);
                levels[gray.data[i] as usize] += 1;
                let (px, py) = (i % w, i / w);
                cx0 = cx0.min(px);
                cx1 = cx1.max(px);
                let d = py as f64 + 0.5 - bond.y_at(px as f64 + 0.5);
                d_min = d_min.min(d);
                d_max = d_max.max(d);
                for ny in py.saturating_sub(1)..=(py + 1).min(h - 1) {
                    for nx in px.saturating_sub(1)..=(px + 1).min(w - 1) {
                        let j = ny * w + nx;
                        // 아직 등급이 없는 ROI 화소(띠 안은 1, 띠 밖은 0)만 잇는다.
                        if grades.data[j] <= void_grade::NONE && mask.data[j] != 0 && is_dark(j) {
                            grades.data[j] = MARK_BUSY;
                            stack.push(j);
                        }
                    }
                }
            }
            let width = cx1 - cx0 + 1;
            let thick = d_max - d_min + 1.0;
            let core = f64::from(hist_level(&levels, comp.len() as u64, 0.25));
            // 접합선과 나란히 누운 덩어리는 두께가 한 화소 모자라도 분해된 것으로 본다. 접합면 void는 접합선을 따라
            // 납작한 렌즈라 두께 방향으로만 얇고, 가장자리를 "가운데 밝기"에서 끊으면 번진 위아래 화소가 한 줄씩
            // 빠져 실제(3화소)보다 얇게(2화소) 잡힌다. 가로로는 분해 기준의 2배 넘게 이어져 있어야 한다(잡음 점이
            // 아니다). 1화소 두께는 여전히 분해되지 않은 가는 선이다. 속이 검정까지 내려가는지는 아래에서 따로 본다.
            // 이렇게 받는 것은 작은 void뿐이다(가로가 "void치고는 크다"로 보는 두께 기준 `tall` 이하). 렌즈 모양의 틈은
            // 길수록 더 벌어지므로 긴 void는 3화소 기준을 넘고, 접합선을 따라 길게 이어진 2화소 선은 void보다 접합면의
            // 어두운 경계선일 수 있다.
            // 그렇게 얇게 잡힌 덩어리는 번진 위아래 줄이 이미 빠져 남은 화소가 모두 속이다. 그래서 속 기준을 덩어리의
            // 어두운 1/4이 아니라 3/4에 건다: 비어 있는 틈은 거의 모든 화소가 검정이고, 어두운 grain 위를 지나는
            // 접합면의 어두운 선은 검정 근처와 그보다 밝은 화소가 섞여 있다.
            let thick_enough = thick >= MIN_RESOLVED_PX as f64;
            let flat_along_bond = !thick_enough
                && width >= 2 * MIN_RESOLVED_PX
                && width as f64 <= tall
                && thick >= (MIN_RESOLVED_PX - 1) as f64;
            let resolved = thick_enough || flat_along_bond;
            let core = if flat_along_bond {
                f64::from(hist_level(&levels, comp.len() as u64, THIN_CORE_SHARE))
            } else {
                core
            };
            let grade = if width < MIN_RESOLVED_PX || !resolved || thick > 2.0 * width as f64 {
                // 분해되지 않은 가는 선이거나 세로로 긴 줄(커튼).
                void_grade::NONE
            } else if thick > tall {
                // void치고는 크다. 속이 검정이면 큰 void나 검정에 가까운 grain이고, 아니면 가장자리 기준에
                // 걸칠 만큼 어두운 grain이다. 어느 쪽이든 그 안의 void는 가릴 수 없으니 확인을 청한다.
                suspected_count += 1;
                void_grade::SUSPECTED
            } else if core > core_limit {
                // 속이 검정까지 내려가지 않는다(어두운 grain이나 쌍정 띠의 조각).
                void_grade::NONE
            } else {
                void_count += 1;
                void_grade::CONFIRMED
            };
            for &i in &comp {
                // void가 아닌 가는 선은 다시 묶지 않게 표시해 두었다가 끝에서 띠 안만 '본 곳'으로 돌린다.
                grades.data[i] = if grade == void_grade::NONE {
                    MARK_LINE
                } else {
                    grade
                };
            }
        }
    }
    for y in y0..=y1 {
        for x in x0..=x1 {
            let i = y * w + x;
            if grades.data[i] == MARK_LINE {
                grades.data[i] = if band.has(x, y) {
                    void_grade::NONE
                } else {
                    void_grade::UNREVIEWED
                };
            }
        }
    }

    // 자기 점검.
    let mut reasons = Vec::new();
    if suspected_count > 0 {
        reasons.push(REASON_LARGE_DARK.to_string());
    }
    if void_count > 0 {
        let void_cols = (x0..=x1)
            .filter(|&x| {
                (band.lo[x]..band.hi[x]).any(|y| grades.data[y * w + x] == void_grade::CONFIRMED)
            })
            .count();
        if void_cols as f64 > WIDE_VOID_FRAC * band_cols as f64 {
            reasons.push(REASON_WIDE_VOID.to_string());
        }
    }
    let status = if reasons.is_empty() {
        OutlineStatus::Auto
    } else {
        OutlineStatus::NeedsConfirm
    };
    BondVoidDetection {
        grades,
        void_count,
        status,
        reasons,
        suspected_count,
        band_half_px: u32::try_from(half).unwrap_or(u32::MAX),
    }
}
