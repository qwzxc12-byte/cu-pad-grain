//! 접합면 지표 BIF·GPD와 접합선으로 마스크·번호 지도를 가르는 도우미.
//!
//! 계획서 "접합면 지표"를 화소 격자 위의 계산으로 옮긴다.
//! - BIF: 위아래 pad의 Cu가 접합선에서 겹치는 길이 가운데 양쪽 pad에 걸친 grain이 차지하는 길이의 비율.
//!   Cu가 절연막과 맞닿은 구간은 분모에서 빠지고, 걸친 폭이 최소 폭보다 좁으면 다리로 세지 않는다.
//! - GPD: 걸친 grain마다 반대쪽(넓이가 작은 쪽) pad로 넘어간 최대 깊이를 물리 좌표에서 접합선에 수직으로 재고,
//!   그 평균을 위아래 pad 평균 ECD 중 큰 값으로 나눈다.
//!
//! 접합선과 화소의 관계: 화소 `(x, y)`는 중심 `(x + 0.5, y + 0.5)`이 접합선보다 위에 있으면 위쪽,
//! 그렇지 않으면 아래쪽이다. 그래서 열마다 "위쪽 화소 수" `s(x)`가 하나 정해지고,
//! 접합선 바로 위 화소는 `(x, s(x) - 1)`, 바로 아래 화소는 `(x, s(x))`다.
//!
//! void(Kumar 2026 §2.3, 식 (1)·(3)): 다리는 "같은 grain의 고체 Cu가 접합선을 끊김 없이 넘는 것"이다.
//! 확인된 void가 접합선에 닿은 열은 겹침 길이(분모)에는 남기고 다리에서는 끊는다. 끊은 뒤 남은 조각마다
//! 최소 폭을 따진다. 깊이(GPD)도 확인된 void 화소는 고체 Cu가 아니므로 재지 않는다.
//! void 표시는 화소마다 [`void_class`]의 값 하나다(검토 안 함 / 검토했고 없음 / 의심 / 확인).
//!
//! IVL(Interface Void Loading): 겹침 구간(BIF 분모)의 열 가운데 계면 확정 void(접합선과의 틈이 자기 두께 이하인
//! 덩어리)가 가로로 걸친 열의 비율이다. 찾은 접합선이 void 크기 정도 어긋나도 계면 void를 빠뜨리지 않게 하려고
//! 다리를 끊는 열(선 바로 위아래 화소)보다 넓게 본다. 계획서는 IVL을 1차 뒤로 미뤘고 논문의 IVL
//! 정의를 이 저장소 문서로 확인하지 못했으므로, 이 정의는 이 프로그램의 정의다.

use pg_img::{Image, Labels, Mask};

/// void 표시 지도의 화소 값. 접합선 둘레를 사람이 보거나 SE 영상으로 확인한 정도다.
pub mod void_class {
    /// 검토하지 않음(기본). 이 열은 void 검토 범위에 들지 않는다.
    pub const UNREVIEWED: u8 = 0;
    /// 검토했고 void가 없음.
    pub const NONE: u8 = 1;
    /// void로 의심됨. 다리를 끊지는 않지만 결과를 '잠정'으로 만든다.
    pub const SUSPECTED: u8 = 2;
    /// void로 확인됨. 고체 Cu가 아니므로 다리를 끊고 깊이에서 뺀다.
    pub const CONFIRMED: u8 = 3;
}

use crate::check::{
    NAME_CUT, NAME_LABELS, NAME_LOWER, NAME_MASK, NAME_UPPER, NAME_VOIDS, check_image, check_same,
};
use crate::ecd::ecd_core;
use crate::error::MeasureError;
use crate::index::LabelIndex;
use crate::scale::Scale;

/// 최소 다리 폭의 기본값(nm). 계획서: "기본 40 nm, Kumar의 3픽셀".
/// 비교 묶음의 화소 크기에 맞춰 올리는 일은 [`min_bridge_width_nm`]으로 호출자가 한다.
pub const DEFAULT_MIN_BRIDGE_NM: f64 = 40.0;

/// 최소 다리 폭이 화소 몇 개보다 좁아지지 않게 하는지(계획서의 "가장 큰 픽셀 크기의 3배").
pub const MIN_BRIDGE_PX: f64 = 3.0;

/// 비교 묶음에 실제로 쓸 최소 다리 폭(nm)을 정한다.
///
/// - `setting_nm`: 전체 설정의 최소 다리 폭(nm). 기본값은 [`DEFAULT_MIN_BRIDGE_NM`].
/// - `largest_px_nm`: 비교 묶음에서 가장 큰 화소 크기(nm).
///
/// 계획서: "최소 폭은 nm 단위 전체 설정으로 두고, 비교 묶음에서 가장 큰 픽셀 크기의 3배보다 작으면
/// 그 값으로 올린다." 그래서 `max(setting_nm, 3 x largest_px_nm)`을 돌려준다.
/// 묶음의 모든 이미지에 이 값을 [`bond_metrics`]의 `min_bridge_nm`으로 넣는다.
/// 수가 아닌 값(NaN)이 들어오면 그대로 NaN이 나오고, `bond_metrics`가 오류로 걸러 낸다.
pub fn min_bridge_width_nm(setting_nm: f64, largest_px_nm: f64) -> f64 {
    let floor = MIN_BRIDGE_PX * largest_px_nm;
    if setting_nm.is_nan() || floor.is_nan() {
        f64::NAN
    } else if setting_nm < floor {
        floor
    } else {
        setting_nm
    }
}

/// 다리 폭을 최소 폭과 견줄 때 봐주는 상대 오차. 단위 환산의 반올림 때문에
/// "정확히 최소 폭"인 다리가 빠지지 않게 한다.
const BRIDGE_WIDTH_REL_TOL: f64 = 1e-9;

/// 접합선의 어느 쪽인지.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Side {
    /// 위 pad 쪽(영상에서 접합선보다 위).
    Upper,
    /// 아래 pad 쪽(영상에서 접합선보다 아래).
    Lower,
}

/// 접합선. 화소 가장자리 좌표계에서 `y = y0 + slope * x`인 직선이다.
///
/// 예: `y0 = 100`, `slope = 0`이면 99번 행과 100번 행 사이의 가로선이다.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct BondLine {
    /// `x = 0`에서의 `y`(화소 가장자리 좌표).
    pub y0: f64,
    /// 기울기(`x`가 1화소 늘 때 `y`가 느는 화소 수). 절댓값이 [`BondLine::MAX_ABS_SLOPE`] 이하여야 한다.
    pub slope: f64,
}

impl BondLine {
    /// 받아들이는 기울기 절댓값의 상한. 접합선은 거의 가로선이라고 보고 열 단위로 계산하기 때문이다.
    pub const MAX_ABS_SLOPE: f64 = 1.0;

    /// 기울기가 없는 가로 접합선.
    pub fn horizontal(y0: f64) -> BondLine {
        BondLine { y0, slope: 0.0 }
    }

    /// 값이 유한하고 기울기가 허용 범위 안인지 본다. 아니면 `MeasureError::BadBondLine`.
    pub fn validate(&self) -> Result<(), MeasureError> {
        if self.y0.is_finite()
            && self.slope.is_finite()
            && self.slope.abs() <= BondLine::MAX_ABS_SLOPE
        {
            Ok(())
        } else {
            Err(MeasureError::BadBondLine {
                y0: self.y0,
                slope: self.slope,
            })
        }
    }

    /// 가로 좌표 `x`(화소 가장자리 좌표)에서 접합선의 `y`.
    pub fn y_at(&self, x: f64) -> f64 {
        self.y0 + self.slope * x
    }

    /// 열 `x`에서 접합선보다 위에 있는 화소 수 `s`(0 이상 `h` 이하).
    ///
    /// 화소 `(x, y)`는 `y < s`이면 위쪽, `y >= s`이면 아래쪽이다. 화소 중심이 접합선보다 위에 있으면
    /// (`y + 0.5 < y_at(x + 0.5)`) 위쪽으로 친다.
    pub fn split_row(&self, x: usize, h: usize) -> usize {
        let t = (self.y_at(x as f64 + 0.5) - 0.5).ceil();
        if t.is_nan() || t <= 0.0 {
            0
        } else if t >= h as f64 {
            h
        } else {
            t as usize
        }
    }

    /// 접합선이 열 하나를 지나는 길이(nm) = `sqrt(px_w_nm^2 + (slope x px_h_nm)^2)`.
    /// 기울기가 0이면 정확히 `px_w_nm`이다.
    pub fn col_length_nm(&self, scale: &Scale) -> f64 {
        if self.slope == 0.0 {
            return scale.px_w_nm;
        }
        let dy = self.slope * scale.px_h_nm;
        (scale.px_w_nm * scale.px_w_nm + dy * dy).sqrt()
    }

    /// 접합선에서 세로로 1화소 떨어진 점까지의 수직 거리(nm) = `px_h_nm x px_w_nm / col_length_nm`.
    /// 기울기가 0이면 정확히 `px_h_nm`이다.
    fn depth_per_row_nm(&self, scale: &Scale) -> f64 {
        if self.slope == 0.0 {
            return scale.px_h_nm;
        }
        scale.px_h_nm * (scale.px_w_nm / self.col_length_nm(scale))
    }

    /// 모든 열의 [`split_row`](BondLine::split_row).
    fn split_rows(&self, w: usize, h: usize) -> Vec<usize> {
        (0..w).map(|x| self.split_row(x, h)).collect()
    }
}

/// 접합선을 넘은 grain의 다리(또는 다리 후보) 하나. 같은 번호가 접합선 위아래에 이어지는 열 묶음이다.
#[derive(Debug, Clone, PartialEq)]
pub struct Bridge {
    /// grain 번호.
    pub label: u32,
    /// 시작 열(포함).
    pub x_start: usize,
    /// 끝 열(제외). 열 수는 `x_end - x_start`.
    pub x_end: usize,
    /// 폭(nm) = 열 수 x 접합선이 열 하나를 지나는 길이.
    pub width_nm: f64,
}

/// 접합선에 걸친 grain(다리가 하나 이상 있는 grain) 하나.
#[derive(Debug, Clone, PartialEq)]
pub struct StraddleGrain {
    /// grain 번호.
    pub label: u32,
    /// 반대쪽: 이 grain의 넓이가 작은 쪽(같으면 아래쪽). 깊이는 이쪽으로 넘어간 깊이다.
    pub opposite: Side,
    /// 반대쪽으로 넘어간 최대 깊이(nm). 접합선에 수직으로, 화소의 먼 쪽 모서리까지 잰다.
    pub depth_nm: f64,
    /// 위 pad 마스크 안의 넓이(화소 수).
    pub upper_area_px: u64,
    /// 아래 pad 마스크 안의 넓이(화소 수).
    pub lower_area_px: u64,
}

/// 접합면 지표 결과.
#[derive(Debug, Clone, PartialEq)]
pub struct BondMetrics {
    /// 접합선이 열 하나를 지나는 길이(nm). 기울기가 0이면 `px_w_nm`.
    pub col_length_nm: f64,
    /// 겹침 구간의 열 수: 접합선 바로 위 화소가 위 pad, 바로 아래 화소가 아래 pad 안인 열.
    pub overlap_cols: usize,
    /// 겹침 길이(nm) = `overlap_cols x col_length_nm`. BIF의 분모.
    pub overlap_length_nm: f64,
    /// 다리 목록(왼쪽부터). 폭이 최소 다리 폭 이상인 것만 든다.
    pub bridges: Vec<Bridge>,
    /// 폭이 최소 다리 폭보다 좁아 다리로 세지 않은 후보(왼쪽부터).
    pub narrow_candidates: Vec<Bridge>,
    /// 다리 열 수의 합.
    pub bridge_cols: usize,
    /// 다리 폭의 합(nm) = `bridge_cols x col_length_nm`. BIF의 분자.
    pub bridge_length_nm: f64,
    /// BIF = 다리 폭의 합 / 겹침 길이(0~1). 겹침 구간이 없으면 `None`.
    pub bif: Option<f64>,
    /// 걸친 grain 목록(번호 오름차순). 다리를 여러 개 가진 grain도 한 번만 든다.
    pub straddlers: Vec<StraddleGrain>,
    /// 걸친 grain의 깊이 합(nm). 번호 오름차순으로 더한 값이다.
    pub depth_sum_nm: f64,
    /// 걸친 grain 수.
    pub depth_count: usize,
    /// 깊이의 평균(nm). 걸친 grain이 없으면 `None`.
    pub mean_depth_nm: Option<f64>,
    /// 위 pad의 평균 ECD(nm): 접합선에서 자른 조각으로, 잘리지 않은 grain만. 없으면 `None`.
    pub upper_mean_ecd_nm: Option<f64>,
    /// 아래 pad의 평균 ECD(nm).
    pub lower_mean_ecd_nm: Option<f64>,
    /// 위 pad 평균 ECD에 들어간 grain 수.
    pub upper_ecd_count: usize,
    /// 아래 pad 평균 ECD에 들어간 grain 수.
    pub lower_ecd_count: usize,
    /// 위 pad에서 평균에 들어간 grain의 ECD 합(nm). 조건 단위로 평균 ECD를 다시 낼 때 쓴다.
    pub upper_ecd_sum_nm: f64,
    /// 아래 pad에서 평균에 들어간 grain의 ECD 합(nm).
    pub lower_ecd_sum_nm: f64,
    /// 정규화 분모 `D_max` = 위아래 pad 평균 ECD 중 큰 값(nm). 둘 다 없으면 `None`.
    pub d_max_nm: Option<f64>,
    /// 이미지 하나의 GPD = 깊이의 평균 / `D_max`. 걸친 grain이 없거나 `D_max`가 없으면 `None`.
    pub gpd: Option<f64>,
    /// 겹침 구간 가운데 접합선 바로 위나 아래 화소가 확인된 void인 열 수. 분모에는 들고 다리에서는 끊었다.
    pub void_cols: usize,
    /// 겹침 구간 가운데 의심 void가 접합선에 닿은 열 수(다리는 끊지 않음).
    pub suspected_void_cols: usize,
    /// 겹침 구간 가운데 접합선 바로 위아래 화소가 둘 다 검토된 열 수(void 검토 범위).
    pub reviewed_cols: usize,
    /// void 검토 범위 = `reviewed_cols / overlap_cols`. 겹침 구간이 없으면 `None`. 1보다 작거나 의심 void가
    /// 있으면 BIF·GPD는 잠정이다(호출자가 표시한다).
    pub void_coverage: Option<f64>,
    /// 겹침 구간 가운데 확정이나 의심 void가 접합선 바로 위나 아래 화소에 놓인 열 수.
    pub any_void_cols: usize,
    /// 계면 확정 void가 걸친 접합선 길이(nm) = (겹침 구간 가운데 계면 확정 void가 걸친 열 수) x `col_length_nm`. IVL의 분자.
    /// 계면 void는 접합선과의 틈이 자기 두께 이하인 덩어리다([`crate::VoidBlob::touches_interface`]).
    pub void_length_nm: f64,
    /// 계면 확정·의심 void가 걸친 접합선 길이(nm).
    pub any_void_length_nm: f64,
    /// IVL(Interface Void Loading)(0~1): BIF 분모와 같은 겹침 구간의 열 가운데 계면 확정 void가 가로로 걸친 열의 비율.
    /// void 표시 지도가 없거나 겹침 구간이 없으면 `None`.
    pub ivl: Option<f64>,
    /// 의심 void까지 넣은 IVL. `None`인 경우는 [`BondMetrics::ivl`]과 같다.
    pub ivl_with_suspected: Option<f64>,
}

impl BondMetrics {
    /// IVL이 잠정인지: 겹침 구간에 void를 보지 않은 열이 있다(`reviewed_cols < overlap_cols`).
    /// 그 열의 void는 IVL 분자에 들지 못했을 수 있다. 겹침 구간이 없으면 `false`(IVL 자체가 없다).
    pub fn ivl_provisional(&self) -> bool {
        self.overlap_cols > 0 && self.reviewed_cols < self.overlap_cols
    }
}

/// pad 마스크를 접합선에서 위·아래로 가른다.
///
/// - `mask`: 위아래 pad를 합친 마스크(0이 아니면 안).
/// - `line`: 접합선.
///
/// 돌려주는 것: `(위 마스크, 아래 마스크)`. 값은 0 또는 1이고 크기는 `mask`와 같다.
/// 화소 중심이 접합선보다 위에 있는 화소가 위 마스크로 간다([`BondLine::split_row`]).
/// 이렇게 만든 두 마스크는 [`bond_metrics`]에 그대로 넣을 수 있다.
///
/// 오류: 영상 크기가 0이거나 자료 길이가 맞지 않을 때, 접합선 값이 올바르지 않을 때.
pub fn split_mask_at_line(mask: &Mask, line: &BondLine) -> Result<(Mask, Mask), MeasureError> {
    check_image(mask, NAME_MASK)?;
    line.validate()?;
    let (w, h) = (mask.w, mask.h);
    let split = line.split_rows(w, h);
    let mut upper = vec![0u8; mask.data.len()];
    let mut lower = vec![0u8; mask.data.len()];
    for (y, ((src, up), lo)) in mask
        .data
        .chunks_exact(w)
        .zip(upper.chunks_exact_mut(w))
        .zip(lower.chunks_exact_mut(w))
        .enumerate()
    {
        for (x, &v) in src.iter().enumerate() {
            if v == 0 {
                continue;
            }
            if y < split[x] {
                up[x] = 1;
            } else {
                lo[x] = 1;
            }
        }
    }
    Ok((Mask { w, h, data: upper }, Mask { w, h, data: lower }))
}

/// 접합선에서 자른 번호 지도의 조각 하나가 어디서 왔는지.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct CutPiece {
    /// 자르기 전의 grain 번호.
    pub source: u32,
    /// 접합선의 어느 쪽 조각인지.
    pub side: Side,
}

/// 접합선에서 자른 번호 지도.
#[derive(Debug, Clone, PartialEq)]
pub struct CutLabels {
    /// 새 번호 지도. 0은 그대로 0이고, 새 번호는 1부터 빈 번호 없이 이어진다.
    pub labels: Labels,
    /// 새 번호의 출처. `pieces[n - 1]`이 새 번호 `n`의 원래 번호와 쪽이다.
    pub pieces: Vec<CutPiece>,
}

/// 번호 지도를 접합선에서 잘라, 접합선에 걸친 grain의 위 조각과 아래 조각이 서로 다른 번호가 되게 한다.
///
/// - `labels`: 자르기 전의 번호 지도(0은 영역 밖).
/// - `line`: 접합선.
///
/// 새 번호는 결정적으로 다시 매긴다: (원래 번호 오름차순, 위 조각 먼저)의 순서로 1부터.
/// 같은 번호의 화소는 접합선의 같은 쪽에 있으면 한 조각으로 본다
/// (계획서: "접합면을 넘어 자란 grain은 위아래 두 조각으로 세고").
/// 한쪽에만 있는 grain은 조각 하나가 된다. 0인 화소는 0으로 남는다.
///
/// 돌려주는 것: 새 번호 지도와 새 번호의 출처 목록([`CutLabels`]).
///
/// 오류: 영상 크기가 0이거나 자료 길이가 맞지 않을 때, 접합선 값이 올바르지 않을 때,
/// 조각 수가 `u32`를 넘을 때.
pub fn cut_labels_at_line(labels: &Labels, line: &BondLine) -> Result<CutLabels, MeasureError> {
    check_image(labels, NAME_LABELS)?;
    line.validate()?;
    let (w, h) = (labels.w, labels.h);
    let lab = &labels.data;
    let split = line.split_rows(w, h);
    let index = LabelIndex::build(lab, |i| lab[i] != 0);
    let n = index.len();

    // 번호마다 위·아래 조각이 있는지 본다.
    let mut has_upper = vec![false; n];
    let mut has_lower = vec![false; n];
    for (y, row) in lab.chunks_exact(w).enumerate() {
        for (x, &label) in row.iter().enumerate() {
            if label == 0 {
                continue;
            }
            let Some(g) = index.index_of(label) else {
                continue;
            };
            if y < split[x] {
                has_upper[g] = true;
            } else {
                has_lower[g] = true;
            }
        }
    }

    // (원래 번호 오름차순, 위 먼저)로 새 번호를 준다.
    let mut new_upper = vec![0u32; n];
    let mut new_lower = vec![0u32; n];
    let mut pieces = Vec::new();
    let mut next = |source: u32, side: Side| -> Result<u32, MeasureError> {
        pieces.push(CutPiece { source, side });
        u32::try_from(pieces.len()).map_err(|_| MeasureError::TooManyLabels)
    };
    for (g, &source) in index.labels().iter().enumerate() {
        if has_upper[g] {
            new_upper[g] = next(source, Side::Upper)?;
        }
        if has_lower[g] {
            new_lower[g] = next(source, Side::Lower)?;
        }
    }

    let mut out = vec![0u32; lab.len()];
    for (y, (row, dst)) in lab.chunks_exact(w).zip(out.chunks_exact_mut(w)).enumerate() {
        for (x, &label) in row.iter().enumerate() {
            if label == 0 {
                continue;
            }
            let Some(g) = index.index_of(label) else {
                continue;
            };
            dst[x] = if y < split[x] {
                new_upper[g]
            } else {
                new_lower[g]
            };
        }
    }
    Ok(CutLabels {
        labels: Labels { w, h, data: out },
        pieces,
    })
}

/// 접합 쌍의 접합면 지표 BIF와 GPD를 계산한다.
///
/// 받는 것
/// - `labels`: 접합선으로 자르기 **전**의 번호 지도. 두 pad 마스크 안의 번호는 1 이상이어야 한다.
/// - `upper`, `lower`: 위 pad와 아래 pad의 마스크(0이 아니면 안). 접합선을 사이에 두고 맞닿아야 하며
///   접합선을 넘으면 오류다. [`split_mask_at_line`]으로 만들면 이 조건이 맞는다. 두 pad의 윤곽을 따로
///   칠해 만든 마스크라면 각각을 [`split_mask_at_line`]에 넣어 위 pad는 위쪽 결과만, 아래 pad는 아래쪽
///   결과만 쓰면 된다.
/// - `cut`: "Cu가 이어지는데 분석 영역 선이 자른 곳"을 표시한 마스크(선택). pad별 평균 ECD에서
///   잘린 grain을 빼는 데만 쓴다([`ecd`](crate::ecd)와 같은 규칙).
/// - `line`: 접합선(화소 가장자리 좌표계의 `y = y0 + slope * x`).
/// - `scale`: 화소 크기(nm).
/// - `min_bridge_nm`: 최소 다리 폭(nm). 기본값은 [`DEFAULT_MIN_BRIDGE_NM`]이고, 비교 묶음의 화소 크기에
///   맞춰 올린 값은 [`min_bridge_width_nm`]으로 구한다. 0이면 넘은 곳을 모두 다리로 센다.
///   반올림 오차로 "정확히 최소 폭"인 다리가 빠지지 않게 상대 오차 1e-9만큼은 봐준다.
///
/// 계산
/// - 열마다 접합선 바로 위 화소와 바로 아래 화소를 본다. 위 화소가 `upper`, 아래 화소가 `lower` 안이면
///   그 열은 겹침 구간이다(Cu가 절연막과 맞닿은 열은 빠지고, 겹침 구간 안의 void는 마스크 안이면 들어간다).
/// - 겹침 구간의 열에서 위아래 화소의 번호가 같으면 그 grain이 접합선을 넘은 것이다. 같은 번호가 이어지는
///   열 묶음 하나가 다리 후보이고, 폭(열 수 x 접합선이 열 하나를 지나는 길이)이 `min_bridge_nm` 이상이면 다리다.
/// - BIF = 다리 폭의 합 / 겹침 길이. 조건값을 합의 비로 낼 수 있게 분자(`bridge_length_nm`)와
///   분모(`overlap_length_nm`)를 따로 돌려준다.
/// - GPD: 다리가 있는 grain마다 위 pad 쪽 넓이와 아래 pad 쪽 넓이 중 작은 쪽을 반대쪽으로 한다(같으면 아래쪽).
///   깊이는 반대쪽에 있는 그 grain 화소들의 접합선까지 수직 거리의 최댓값이다. 물리 좌표(`x`에 `px_w_nm`,
///   `y`에 `px_h_nm`)에서 화소의 먼 쪽 모서리까지 잰다. 가로 접합선(`y0`이 정수)에서 `n`행 넘어갔으면
///   정확히 `n x px_h_nm`이다. grain 하나가 다리를 여러 개 가져도 깊이는 하나다.
/// - `D_max` = 위 pad 평균 ECD와 아래 pad 평균 ECD 중 큰 값. 평균 ECD는 접합선에서 자른 조각으로
///   [`ecd`](crate::ecd)와 같은 규칙으로 구한다(접합면에 닿은 조각은 잘리지 않은 grain).
/// - 이미지 하나의 GPD = 깊이의 평균 / `D_max`. 걸친 grain이 없으면 미산출(`None`).
///
/// 돌려주는 것: [`BondMetrics`].
///
/// 오류: 영상 크기가 0이거나 서로 다를 때, pad 마스크 안에 번호 0이 있을 때, pad 마스크가 접합선을 넘을 때,
/// 접합선·화소 크기·최소 다리 폭이 올바르지 않을 때.
///
/// void 표시 없이 계산한다(모든 열이 '검토 안 함'). void를 넣으려면 [`bond_metrics_with_voids`].
pub fn bond_metrics(
    labels: &Labels,
    upper: &Mask,
    lower: &Mask,
    cut: Option<&Mask>,
    line: &BondLine,
    scale: &Scale,
    min_bridge_nm: f64,
) -> Result<BondMetrics, MeasureError> {
    bond_metrics_with_voids(labels, upper, lower, cut, None, line, scale, min_bridge_nm)
}

/// [`bond_metrics`]와 같되 void 표시 지도(`voids`, 화소마다 [`void_class`]의 값)를 함께 받는다.
///
/// - 확인된 void([`void_class::CONFIRMED`])가 접합선 바로 위나 아래 화소에 있는 열은 겹침 구간(분모)에는 남고,
///   다리 후보를 거기서 끊는다. 끊긴 조각마다 최소 폭을 따진다.
/// - 걸친 grain의 넓이와 깊이에서 확인된 void 화소는 뺀다(고체 Cu만 잰다).
/// - 의심 void는 계산을 바꾸지 않고 `suspected_void_cols`로만 센다.
/// - `reviewed_cols`/`void_coverage`: 접합선 바로 위아래 화소가 둘 다 검토된(값이 0이 아닌) 열의 비율.
/// - IVL = 겹침 구간 열 가운데 계면 확정 void(접합선과의 틈이 자기 두께 이하인 덩어리)가 가로로 걸친 열의 비율.
///   다리를 끊는 열(선 바로 위아래 화소의 확정 void)보다 넓게 본다. `ivl_with_suspected`는 의심 void까지 넣는다.
///   `voids`가 없으면 둘 다 `None`.
///
/// 오류: [`bond_metrics`]의 오류에 더해, `voids` 크기가 번호 지도와 다를 때.
#[allow(clippy::too_many_arguments)]
pub fn bond_metrics_with_voids(
    labels: &Labels,
    upper: &Mask,
    lower: &Mask,
    cut: Option<&Mask>,
    voids: Option<&Image<u8>>,
    line: &BondLine,
    scale: &Scale,
    min_bridge_nm: f64,
) -> Result<BondMetrics, MeasureError> {
    check_image(labels, NAME_LABELS)?;
    check_same(labels, upper, NAME_UPPER)?;
    check_same(labels, lower, NAME_LOWER)?;
    if let Some(c) = cut {
        check_same(labels, c, NAME_CUT)?;
    }
    if let Some(v) = voids {
        check_same(labels, v, NAME_VOIDS)?;
    }
    let vd = voids.map(|v| v.data.as_slice());
    let void_at = |i: usize| vd.map_or(void_class::UNREVIEWED, |d| d[i]);
    let solid = |i: usize| void_at(i) != void_class::CONFIRMED;
    scale.validate()?;
    line.validate()?;
    if !(min_bridge_nm.is_finite() && min_bridge_nm >= 0.0) {
        return Err(MeasureError::BadMinBridge {
            value_nm: min_bridge_nm,
        });
    }

    let (w, h) = (labels.w, labels.h);
    let lab = labels.data.as_slice();
    let up = upper.data.as_slice();
    let lo = lower.data.as_slice();
    let cut_data = cut.map(|c| c.data.as_slice());
    let split = line.split_rows(w, h);

    // 1) pad 마스크가 접합선을 넘지 않는지, 마스크 안에 번호 0이 없는지 본다.
    for y in 0..h {
        let row = y * w;
        for (x, &s) in split.iter().enumerate() {
            let i = row + x;
            let in_up = up[i] != 0;
            let in_lo = lo[i] != 0;
            if in_up && y >= s {
                return Err(MeasureError::MaskCrossesLine {
                    side: Side::Upper,
                    x,
                    y,
                });
            }
            if in_lo && y < s {
                return Err(MeasureError::MaskCrossesLine {
                    side: Side::Lower,
                    x,
                    y,
                });
            }
            if (in_up || in_lo) && lab[i] == 0 {
                return Err(MeasureError::ZeroLabelInRegion { x, y });
            }
        }
    }

    // 2) 번호마다 위 pad 쪽 넓이와 아래 pad 쪽 넓이.
    let index = LabelIndex::build(lab, |i| up[i] != 0 || lo[i] != 0);
    let n = index.len();
    let mut upper_area = vec![0u64; n];
    let mut lower_area = vec![0u64; n];
    for (i, &label) in lab.iter().enumerate() {
        let in_up = up[i] != 0;
        if (!in_up && lo[i] == 0) || !solid(i) {
            continue;
        }
        let Some(g) = index.index_of(label) else {
            continue;
        };
        if in_up {
            upper_area[g] += 1;
        } else {
            lower_area[g] += 1;
        }
    }

    // 3) 겹침 구간과 다리 후보(같은 번호가 접합선 위아래에 이어지는 열 묶음).
    let col_length_nm = line.col_length_nm(scale);
    let mut overlap_cols = 0usize;
    let mut void_cols = 0usize;
    let mut suspected_void_cols = 0usize;
    let mut any_void_cols = 0usize;
    let mut reviewed_cols = 0usize;
    let mut candidates: Vec<(u32, usize, usize)> = Vec::new();
    let mut open: Option<(u32, usize)> = None;
    // IVL을 셀 때 쓰는 겹침 구간 열 표시.
    let mut overlap_at = vec![false; w];
    for (x, &s) in split.iter().enumerate() {
        let mut crossing: Option<u32> = None;
        if s >= 1 && s < h {
            let above = (s - 1) * w + x;
            let below = s * w + x;
            if up[above] != 0 && lo[below] != 0 {
                overlap_cols += 1;
                overlap_at[x] = true;
                let (va, vb) = (void_at(above), void_at(below));
                if va != void_class::UNREVIEWED && vb != void_class::UNREVIEWED {
                    reviewed_cols += 1;
                }
                if va == void_class::SUSPECTED || vb == void_class::SUSPECTED {
                    suspected_void_cols += 1;
                }
                let is_void = |v: u8| v == void_class::SUSPECTED || v == void_class::CONFIRMED;
                if is_void(va) || is_void(vb) {
                    any_void_cols += 1;
                }
                if va == void_class::CONFIRMED || vb == void_class::CONFIRMED {
                    // 확인된 void: 분모에는 남고 다리는 여기서 끊긴다.
                    void_cols += 1;
                } else if lab[above] == lab[below] {
                    crossing = Some(lab[above]);
                }
            }
        }
        match (open, crossing) {
            (Some((label, _)), Some(c)) if label == c => {}
            (Some((label, x_start)), _) => {
                candidates.push((label, x_start, x));
                open = crossing.map(|c| (c, x));
            }
            (None, Some(c)) => open = Some((c, x)),
            (None, None) => {}
        }
    }
    if let Some((label, x_start)) = open {
        candidates.push((label, x_start, w));
    }

    let mut bridges = Vec::new();
    let mut narrow_candidates = Vec::new();
    let mut bridge_cols = 0usize;
    // 0 = 걸치지 않음, 1 = 반대쪽이 아래, 2 = 반대쪽이 위.
    let mut straddle = vec![0u8; n];
    let min_width = min_bridge_nm * (1.0 - BRIDGE_WIDTH_REL_TOL);
    for (label, x_start, x_end) in candidates {
        let cols = x_end - x_start;
        let bridge = Bridge {
            label,
            x_start,
            x_end,
            width_nm: cols as f64 * col_length_nm,
        };
        if bridge.width_nm >= min_width {
            bridge_cols += cols;
            if let Some(g) = index.index_of(label) {
                // 넓이가 작은 쪽이 반대쪽이고, 같으면 아래쪽이다.
                straddle[g] = if lower_area[g] <= upper_area[g] { 1 } else { 2 };
            }
            bridges.push(bridge);
        } else {
            narrow_candidates.push(bridge);
        }
    }

    // 4) 걸친 grain마다 반대쪽 화소의 먼 쪽 모서리까지의 세로 어긋남(화소 단위)의 최댓값.
    //    수직 거리는 여기에 `depth_per_row_nm`을 곱한 값이다.
    let mut offset = vec![0.0f64; n];
    if !bridges.is_empty() {
        let rising = line.slope >= 0.0;
        for y in 0..h {
            let row = y * w;
            let yf = y as f64;
            for x in 0..w {
                let i = row + x;
                let in_up = up[i] != 0;
                if (!in_up && lo[i] == 0) || !solid(i) {
                    continue;
                }
                let Some(g) = index.index_of(lab[i]) else {
                    continue;
                };
                let xf = x as f64;
                let d = match (straddle[g], in_up) {
                    // 아래쪽으로 넘어간 화소: 아래 가장자리의, 접합선에서 더 먼 모서리.
                    (1, false) => {
                        let xc = if rising { xf } else { xf + 1.0 };
                        (yf + 1.0) - line.y_at(xc)
                    }
                    // 위쪽으로 넘어간 화소: 위 가장자리의, 접합선에서 더 먼 모서리.
                    (2, true) => {
                        let xc = if rising { xf + 1.0 } else { xf };
                        line.y_at(xc) - yf
                    }
                    _ => continue,
                };
                if d > offset[g] {
                    offset[g] = d;
                }
            }
        }
    }

    let depth_per_row_nm = line.depth_per_row_nm(scale);
    let mut straddlers = Vec::new();
    let mut depth_sum_nm = 0.0f64;
    for (g, &label) in index.labels().iter().enumerate() {
        if straddle[g] == 0 {
            continue;
        }
        let depth_nm = offset[g] * depth_per_row_nm;
        depth_sum_nm += depth_nm;
        straddlers.push(StraddleGrain {
            label,
            opposite: if straddle[g] == 1 {
                Side::Lower
            } else {
                Side::Upper
            },
            depth_nm,
            upper_area_px: upper_area[g],
            lower_area_px: lower_area[g],
        });
    }
    let depth_count = straddlers.len();
    let mean_depth_nm = if depth_count > 0 {
        Some(depth_sum_nm / depth_count as f64)
    } else {
        None
    };

    // 5) pad별 평균 ECD. 영역을 pad 마스크로 주면 넓이가 접합선에서 자른 조각의 넓이가 된다.
    let upper_ecd = ecd_core(lab, up, cut_data, w, h, scale);
    let lower_ecd = ecd_core(lab, lo, cut_data, w, h, scale);
    let d_max_nm = match (upper_ecd.mean_ecd_nm, lower_ecd.mean_ecd_nm) {
        (Some(a), Some(b)) => Some(a.max(b)),
        (Some(a), None) => Some(a),
        (None, Some(b)) => Some(b),
        (None, None) => None,
    };
    let gpd = match (mean_depth_nm, d_max_nm) {
        (Some(depth), Some(d_max)) if d_max > 0.0 => Some(depth / d_max),
        _ => None,
    };

    let bif = if overlap_cols > 0 {
        Some(bridge_cols as f64 / overlap_cols as f64)
    } else {
        None
    };
    // IVL: 계면 void(접합선과의 틈이 자기 두께 이하인 덩어리, [`VoidBlob::touches_interface`])가
    // 가로로 걸친 열 가운데 겹침 구간 열의 수. 다리를 끊는 열(`void_cols`, 선 바로 위아래 화소)보다 넓게 본다.
    let (ivl_cols, ivl_any_cols) = match voids {
        Some(v) => {
            let mut confirmed_at = vec![false; w];
            let mut any_at = vec![false; w];
            for b in crate::voids::void_blobs(v, line, scale)? {
                if !b.touches_interface() {
                    continue;
                }
                let x1 = b.x_max.min(w.saturating_sub(1));
                for x in b.x_min.min(x1)..=x1 {
                    any_at[x] = true;
                    if b.grade == crate::voids::VoidGrade::Confirmed {
                        confirmed_at[x] = true;
                    }
                }
            }
            let count = |m: &[bool]| (0..w).filter(|&x| overlap_at[x] && m[x]).count();
            (count(&confirmed_at), count(&any_at))
        }
        None => (0, 0),
    };
    // IVL은 void를 본 결과가 있을 때만 낸다(지도가 없으면 0 %가 아니라 미산출).
    let ivl_of = |cols: usize| {
        (voids.is_some() && overlap_cols > 0).then(|| cols as f64 / overlap_cols as f64)
    };
    Ok(BondMetrics {
        col_length_nm,
        overlap_cols,
        overlap_length_nm: overlap_cols as f64 * col_length_nm,
        bridges,
        narrow_candidates,
        bridge_cols,
        bridge_length_nm: bridge_cols as f64 * col_length_nm,
        bif,
        straddlers,
        depth_sum_nm,
        depth_count,
        mean_depth_nm,
        upper_mean_ecd_nm: upper_ecd.mean_ecd_nm,
        lower_mean_ecd_nm: lower_ecd.mean_ecd_nm,
        upper_ecd_count: upper_ecd.uncut_count,
        lower_ecd_count: lower_ecd.uncut_count,
        upper_ecd_sum_nm: upper_ecd.uncut_ecd_sum_nm,
        lower_ecd_sum_nm: lower_ecd.uncut_ecd_sum_nm,
        d_max_nm,
        gpd,
        void_cols,
        suspected_void_cols,
        reviewed_cols,
        void_coverage: if overlap_cols > 0 {
            Some(reviewed_cols as f64 / overlap_cols as f64)
        } else {
            None
        },
        any_void_cols,
        void_length_nm: ivl_cols as f64 * col_length_nm,
        any_void_length_nm: ivl_any_cols as f64 * col_length_nm,
        ivl: ivl_of(ivl_cols),
        ivl_with_suspected: ivl_of(ivl_any_cols),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn split_row_uses_pixel_centres() {
        // 가로선 y = 3: 0~2행이 위, 3행부터 아래.
        let line = BondLine::horizontal(3.0);
        assert_eq!(line.split_row(0, 10), 3);
        assert_eq!(line.split_row(7, 10), 3);
        // y = 3.5는 3행의 중심을 지난다. 중심이 선 "위"가 아니므로 3행은 아래쪽이다.
        assert_eq!(BondLine::horizontal(3.5).split_row(0, 10), 3);
        // 조금만 내려가면 3행도 위쪽이 된다.
        assert_eq!(BondLine::horizontal(3.51).split_row(0, 10), 4);
        assert_eq!(BondLine::horizontal(3.49).split_row(0, 10), 3);
        // 영상 밖은 0과 h로 묶인다.
        assert_eq!(BondLine::horizontal(-5.0).split_row(0, 10), 0);
        assert_eq!(BondLine::horizontal(1e300).split_row(0, 10), 10);
        // 기울기 0.5, y0 = 2: 열 x의 중심에서 y = 2 + 0.5(x + 0.5).
        // x=0: 2.25 -> ceil(1.75) = 2, x=1: 2.75 -> ceil(2.25) = 3, x=2: 3.25 -> 3, x=3: 3.75 -> 4
        let line = BondLine {
            y0: 2.0,
            slope: 0.5,
        };
        let rows: Vec<usize> = (0..4).map(|x| line.split_row(x, 10)).collect();
        assert_eq!(rows, vec![2, 3, 3, 4]);
    }

    #[test]
    fn col_length_and_depth_factor_are_exact_for_horizontal_line() {
        let scale = Scale {
            px_w_nm: 3.3,
            px_h_nm: 4.7,
        };
        let line = BondLine::horizontal(12.0);
        assert_eq!(line.col_length_nm(&scale), 3.3);
        assert_eq!(line.depth_per_row_nm(&scale), 4.7);
    }

    #[test]
    fn min_bridge_width_is_raised_to_three_pixels() {
        // 화소 5 nm: 3화소 = 15 nm < 40 nm -> 설정값 40 nm 그대로.
        assert_eq!(min_bridge_width_nm(DEFAULT_MIN_BRIDGE_NM, 5.0), 40.0);
        // 화소 13.5 nm: 3화소 = 40.5 nm > 40 nm -> 40.5 nm로 올린다.
        assert_eq!(min_bridge_width_nm(DEFAULT_MIN_BRIDGE_NM, 13.5), 40.5);
        // 화소 20 nm: 60 nm.
        assert_eq!(min_bridge_width_nm(40.0, 20.0), 60.0);
        // 수가 아닌 값은 그대로 NaN으로 나와 bond_metrics에서 오류가 된다.
        assert!(min_bridge_width_nm(f64::NAN, 5.0).is_nan());
        assert!(min_bridge_width_nm(40.0, f64::NAN).is_nan());
    }

    #[test]
    fn bad_lines_are_rejected() {
        assert!(
            BondLine {
                y0: f64::NAN,
                slope: 0.0
            }
            .validate()
            .is_err()
        );
        assert!(
            BondLine {
                y0: 0.0,
                slope: f64::INFINITY
            }
            .validate()
            .is_err()
        );
        assert!(
            BondLine {
                y0: 0.0,
                slope: 1.01
            }
            .validate()
            .is_err()
        );
        assert!(
            BondLine {
                y0: 0.0,
                slope: -1.0
            }
            .validate()
            .is_ok()
        );
    }
}
