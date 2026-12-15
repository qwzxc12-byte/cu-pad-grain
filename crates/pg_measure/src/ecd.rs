//! grain별 넓이와 ECD(등가 원 지름).
//!
//! 계획서: "절편 분포와 ECD에는 잘리지 않은 grain만 넣고, 옆벽에 닿은 grain은 잘리지 않은 grain으로 본다."
//! "접합면에 닿은 grain은 위아래 pad 각각에서 잘리지 않은 grain으로 보고 ECD 분포에 넣는다."

use pg_img::{Labels, Mask};

use crate::check::{
    NAME_CUT, NAME_LABELS, NAME_REGION, check_image, check_no_zero_label, check_same,
};
use crate::error::MeasureError;
use crate::index::LabelIndex;
use crate::scale::Scale;

/// grain 하나의 기록.
#[derive(Debug, Clone, PartialEq)]
pub struct GrainRecord {
    /// grain 번호.
    pub label: u32,
    /// 영역 안에서 이 번호가 차지한 넓이(화소 수).
    pub area_px: u64,
    /// 넓이(nm^2) = `area_px` x `px_w_nm` x `px_h_nm`.
    pub area_nm2: f64,
    /// ECD(nm) = `sqrt(4 x 넓이(nm^2) / pi)`.
    pub ecd_nm: f64,
    /// 무게중심의 `x`(화소 가장자리 좌표. 화소 `(x, y)`의 중심은 `(x + 0.5, y + 0.5)`).
    pub centroid_x: f64,
    /// 무게중심의 `y`(화소 가장자리 좌표).
    pub centroid_y: f64,
    /// 잘린 grain인지: 영상 테두리에 닿았거나 영역 밖의 cut 마스크 화소에 4이웃으로 닿았다.
    pub cut: bool,
}

/// ECD 계산 결과.
#[derive(Debug, Clone, PartialEq)]
pub struct EcdResult {
    /// grain별 기록(번호 오름차순). 잘린 grain도 들어 있다(`cut`으로 구분).
    pub grains: Vec<GrainRecord>,
    /// 잘리지 않은 grain의 수(ECD 분포에 들어가는 grain 수).
    pub uncut_count: usize,
    /// 잘리지 않은 grain의 ECD 합(nm). 번호 오름차순으로 더한 값이다.
    pub uncut_ecd_sum_nm: f64,
    /// 잘리지 않은 grain의 평균 ECD(nm). 잘리지 않은 grain이 없으면 `None`.
    pub mean_ecd_nm: Option<f64>,
    /// 잘리지 않은 결정립들의 실제 면적 합(nm²). 면적 가중 평균의 분모다.
    pub uncut_area_nm2: f64,
    /// 같은 부위 안에서 면적으로 가중한 ECD(nm). 유효한 결정립이 없으면 미산출.
    pub area_weighted_ecd_nm: Option<f64>,
}

impl EcdResult {
    /// ECD 분포(nm): 잘리지 않은 grain의 ECD를 번호 오름차순으로 돌려준다.
    pub fn uncut_ecds_nm(&self) -> Vec<f64> {
        self.grains
            .iter()
            .filter(|g| !g.cut)
            .map(|g| g.ecd_nm)
            .collect()
    }
}

/// 영역 안의 grain마다 넓이·ECD·무게중심·잘림 여부를 내고, 잘리지 않은 grain의 평균 ECD를 돌려준다.
///
/// 받는 것
/// - `labels`: 번호 지도. 영역 안의 번호는 1 이상이어야 한다.
/// - `region`: 영역 마스크(0이 아니면 영역 안). 넓이는 영역 안의 화소만 센다.
///   접합 쌍이면 위 pad 또는 아래 pad의 마스크를 주면 접합면에서 잘린 조각의 넓이가 된다.
/// - `cut`: "Cu가 이어지는데 분석 영역 선이 자른 곳"을 표시한 마스크(선택). 영역 밖 화소만 본다.
/// - `scale`: 화소 크기(nm).
///
/// 규칙
/// - ECD = `sqrt(4 x 넓이(nm^2) / pi)`.
/// - 잘린 grain = 영상 테두리(맨 바깥 행·열)에 화소가 있거나, 영역 밖의 `cut` 화소와 4이웃으로 닿은 grain.
///   옆벽·접합면처럼 영역이 그냥 끝나는 곳에 닿은 grain은 잘리지 않은 것으로 본다.
/// - 평균 ECD와 개수는 잘리지 않은 grain만으로 낸다.
/// - 최소 넓이 기준은 여기서 거르지 않는다(호출자가 이미 적용한 지도를 준다).
///
/// 돌려주는 것: [`EcdResult`]. grain 기록은 번호 오름차순이다.
///
/// 오류: 영상 크기가 0이거나 서로 다를 때, 영역 안에 번호 0이 있을 때, 화소 크기가 올바르지 않을 때.
pub fn ecd(
    labels: &Labels,
    region: &Mask,
    cut: Option<&Mask>,
    scale: &Scale,
) -> Result<EcdResult, MeasureError> {
    check_image(labels, NAME_LABELS)?;
    check_same(labels, region, NAME_REGION)?;
    if let Some(c) = cut {
        check_same(labels, c, NAME_CUT)?;
    }
    scale.validate()?;
    check_no_zero_label(&labels.data, &region.data, labels.w)?;
    Ok(ecd_core(
        &labels.data,
        &region.data,
        cut.map(|c| c.data.as_slice()),
        labels.w,
        labels.h,
        scale,
    ))
}

/// [`ecd`]의 계산 부분. 입력은 이미 검사된 것이어야 한다(크기 일치, 영역 안에 번호 0 없음).
pub(crate) fn ecd_core(
    labels: &[u32],
    region: &[u8],
    cut: Option<&[u8]>,
    w: usize,
    h: usize,
    scale: &Scale,
) -> EcdResult {
    let index = LabelIndex::build(labels, |i| region[i] != 0);
    let n = index.len();
    let mut area = vec![0u64; n];
    // 좌표 합은 넘치지 않게 u128로 더한다(정수 합이라 더하는 순서와 상관없이 같다).
    let mut sum_x = vec![0u128; n];
    let mut sum_y = vec![0u128; n];
    let mut is_cut = vec![false; n];

    for y in 0..h {
        let row = y * w;
        let edge_row = y == 0 || y + 1 == h;
        for x in 0..w {
            let i = row + x;
            if region[i] == 0 {
                continue;
            }
            let Some(g) = index.index_of(labels[i]) else {
                continue;
            };
            area[g] += 1;
            sum_x[g] += x as u128;
            sum_y[g] += y as u128;
            if edge_row || x == 0 || x + 1 == w {
                is_cut[g] = true;
            }
        }
    }

    if let Some(cut) = cut {
        // 영역 밖의 cut 화소마다 네 이웃을 보고, 영역 안 이웃의 grain을 잘린 것으로 표시한다.
        let mut mark = |i: usize| {
            if region[i] != 0
                && let Some(g) = index.index_of(labels[i])
            {
                is_cut[g] = true;
            }
        };
        for y in 0..h {
            let row = y * w;
            for x in 0..w {
                let i = row + x;
                if cut[i] == 0 || region[i] != 0 {
                    continue;
                }
                if x > 0 {
                    mark(i - 1);
                }
                if x + 1 < w {
                    mark(i + 1);
                }
                if y > 0 {
                    mark(i - w);
                }
                if y + 1 < h {
                    mark(i + w);
                }
            }
        }
    }

    let px_area = scale.px_area_nm2();
    let mut grains = Vec::with_capacity(n);
    let mut uncut_count = 0usize;
    let mut uncut_ecd_sum_nm = 0.0f64;
    let mut uncut_pixels = 0u64;
    let mut weighted_sum = 0.0;
    for (g, &label) in index.labels().iter().enumerate() {
        let area_px = area[g];
        let count = area_px as f64;
        let area_nm2 = count * px_area;
        let ecd_nm = (4.0 * area_nm2 / std::f64::consts::PI).sqrt();
        if !is_cut[g] {
            uncut_count += 1;
            uncut_ecd_sum_nm += ecd_nm;
            // 같은 사진에서는 모든 결정립의 보정 화소 면적이 같아 가중치 비율에서 소거된다.
            // ECD 자체에는 가로·세로 화소 크기를 모두 반영한다.
            uncut_pixels += area_px;
            weighted_sum += count * ecd_nm;
        }
        grains.push(GrainRecord {
            label,
            area_px,
            area_nm2,
            ecd_nm,
            centroid_x: sum_x[g] as f64 / count + 0.5,
            centroid_y: sum_y[g] as f64 / count + 0.5,
            cut: is_cut[g],
        });
    }
    let mean_ecd_nm = if uncut_count > 0 {
        Some(uncut_ecd_sum_nm / uncut_count as f64)
    } else {
        None
    };
    EcdResult {
        grains,
        uncut_count,
        uncut_ecd_sum_nm,
        mean_ecd_nm,
        uncut_area_nm2: uncut_pixels as f64 * px_area,
        area_weighted_ecd_nm: (uncut_pixels > 0).then(|| weighted_sum / uncut_pixels as f64),
    }
}
