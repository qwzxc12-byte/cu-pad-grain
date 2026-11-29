//! 접합면 void 목록: void 표시 지도(화소마다 [`void_class`] 값)에서 확정·의심 void를 덩어리로 묶어 크기를 잰다.
//!
//! - 덩어리: 같은 등급(확정 3 또는 의심 2)의 화소를 8-이웃으로 잇는다. 등급이 다른 화소는 잇지 않는다.
//! - 길이는 물리 좌표(`x`에 `px_w_nm`, `y`에 `px_h_nm`)에서 접합선 방향과 그 수직 방향으로 잰다.
//!   CASE 2의 세로 보정은 호출자가 `px_h_nm`에 이미 곱해 넘긴다(측정 전체와 같은 약속).
//!   - 위치(`x_center_nm`): 접합선을 따라 잰 덩어리 양 끝의 가운데. 접합선이 `x = 0`(영상 왼쪽 끝)을 지나는 점에서 잰다.
//!   - 폭(`width_nm`): 접합선 방향 길이 = 화소 중심의 최대 - 최소 + 화소 하나의 그 방향 폭.
//!   - 두께(`thickness_nm`): 접합선에 수직인 길이(같은 방식).
//!   - 넓이(`area_nm2`): 화소 수 x 화소 넓이.
//!
//!   가로 접합선이면 폭 = 열 수 x `px_w_nm`, 두께 = 행 수 x `px_h_nm`로 정확히 같다.
//! - 순서: 위치 오름차순, 같으면 처음 만난 화소(위에서 아래, 왼쪽에서 오른쪽) 순. 결과는 늘 같다.

use pg_img::Image;

use crate::bond::{BondLine, void_class};
use crate::check::{NAME_VOIDS, check_image};
use crate::error::MeasureError;
use crate::scale::Scale;

/// void 등급(목록에 드는 두 가지).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum VoidGrade {
    /// 확정 void([`void_class::CONFIRMED`]). IVL·void 수·요약에 든다.
    Confirmed,
    /// 의심 void([`void_class::SUSPECTED`]). 목록과 '의심 포함 IVL'에만 든다.
    Suspected,
}

impl VoidGrade {
    /// JSON에 쓰는 영문 코드.
    pub fn code(self) -> &'static str {
        match self {
            VoidGrade::Confirmed => "confirmed",
            VoidGrade::Suspected => "suspected",
        }
    }

    /// 화면·보고서에 쓰는 이름.
    pub fn label(self) -> &'static str {
        match self {
            VoidGrade::Confirmed => "확정",
            VoidGrade::Suspected => "의심",
        }
    }

    /// 영문 코드에서 읽는다.
    pub fn from_code(code: &str) -> Option<VoidGrade> {
        match code {
            "confirmed" => Some(VoidGrade::Confirmed),
            "suspected" => Some(VoidGrade::Suspected),
            _ => None,
        }
    }
}

/// void 덩어리 하나.
#[derive(Debug, Clone, PartialEq)]
pub struct VoidBlob {
    /// 등급.
    pub grade: VoidGrade,
    /// 화소 수.
    pub area_px: u64,
    /// 덩어리를 감싸는 상자(화소, 양 끝 포함): 왼쪽 열.
    pub x_min: usize,
    /// 오른쪽 열.
    pub x_max: usize,
    /// 위 행.
    pub y_min: usize,
    /// 아래 행.
    pub y_max: usize,
    /// 접합선을 따라 잰 위치(nm): 양 끝의 가운데.
    pub x_center_nm: f64,
    /// 접합선 방향 길이(nm).
    pub width_nm: f64,
    /// 접합선에 수직인 두께(nm).
    pub thickness_nm: f64,
    /// 넓이(nm^2).
    pub area_nm2: f64,
    /// 접합선과의 틈(nm). 덩어리가 선을 걸치면 0.
    pub line_gap_nm: f64,
}

impl VoidBlob {
    /// 계면 void인지: 접합선과의 틈이 void 자신의 두께 이하이면 계면에 놓인 것으로 본다(IVL에 센다).
    ///
    /// 근거: 계면 void는 접합면에 놓이지만, 찾은 접합선은 실제 접합면에서 void 크기 정도 어긋날 수 있다.
    /// 그 어긋남 때문에 계면 void를 빠뜨리지 않으면서, 자기 두께보다 멀리 떨어진 덩어리(계면 근처 pore)는 넣지 않는다.
    /// 기준이 그 void의 두께라서 배율·화소 크기에 맞춘 고정값이 없다.
    pub fn touches_interface(&self) -> bool {
        self.line_gap_nm <= self.thickness_nm
    }
}

/// void 목록의 요약. 개수·넓이·폭은 **확정 계면 void**([`VoidBlob::touches_interface`])만 센다(IVL과 같은 기준).
/// 접합선에서 떨어진 확정 void(띠 안의 주변 pore)는 `pore_count`로 따로 센다.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct VoidSummary {
    /// 확정 계면 void 수.
    pub count: usize,
    /// 확정 void 가운데 계면 void가 아닌 것(주변 pore)의 수.
    pub pore_count: usize,
    /// 의심 void 수(계면 여부와 상관없이).
    pub suspected_count: usize,
    /// 확정 계면 void 넓이의 합(nm^2). 목록 순서로 더한다.
    pub area_nm2: f64,
    /// 확정 계면 void 폭의 합(nm). 여러 이미지를 묶어 평균을 다시 낼 때 쓴다.
    pub width_sum_nm: f64,
    /// 확정 계면 void 폭의 평균(nm). 없으면 `None`.
    pub mean_width_nm: Option<f64>,
    /// 확정 계면 void 폭의 최댓값(nm). 없으면 `None`.
    pub max_width_nm: Option<f64>,
}

/// 덩어리 하나를 묶는 동안 모으는 값.
struct Acc {
    grade: VoidGrade,
    first: usize,
    count: u64,
    x_min: usize,
    x_max: usize,
    y_min: usize,
    y_max: usize,
    t_min: f64,
    t_max: f64,
    d_min: f64,
    d_max: f64,
}

/// void 표시 지도에서 확정·의심 void 덩어리를 찾아 크기를 잰다.
///
/// - `voids`: 화소마다 [`void_class`] 값. 2(의심)와 3(확정)만 본다.
/// - `line`: 접합선(위치와 방향의 기준).
/// - `scale`: 화소 크기(nm). CASE 2면 세로 보정을 곱한 값.
///
/// 오류: 영상 크기가 0이거나 자료 길이가 맞지 않을 때, 접합선·화소 크기가 올바르지 않을 때.
pub fn void_blobs(
    voids: &Image<u8>,
    line: &BondLine,
    scale: &Scale,
) -> Result<Vec<VoidBlob>, MeasureError> {
    check_image(voids, NAME_VOIDS)?;
    line.validate()?;
    scale.validate()?;
    let (w, h) = (voids.w, voids.h);
    let data = voids.data.as_slice();

    // 접합선 방향의 단위 벡터 u와 수직 단위 벡터 n(물리 좌표). 열 하나를 가면 (px_w, slope x px_h)만큼 간다.
    let len = line.col_length_nm(scale);
    let (ux, uy) = (scale.px_w_nm / len, line.slope * scale.px_h_nm / len);
    let (nx, ny) = (-uy, ux);
    // 화소 하나(px_w x px_h 직사각형)를 u, n 방향에 비춘 길이.
    let ext_t = scale.px_w_nm * ux.abs() + scale.px_h_nm * uy.abs();
    let ext_d = scale.px_w_nm * nx.abs() + scale.px_h_nm * ny.abs();
    let y_origin = line.y0 * scale.px_h_nm;
    let project = |x: usize, y: usize| -> (f64, f64) {
        let rx = (x as f64 + 0.5) * scale.px_w_nm;
        let ry = (y as f64 + 0.5) * scale.px_h_nm - y_origin;
        (rx * ux + ry * uy, rx * nx + ry * ny)
    };

    let mut seen = vec![false; data.len()];
    let mut stack: Vec<usize> = Vec::new();
    let mut accs: Vec<Acc> = Vec::new();
    for start in 0..data.len() {
        let grade = match data[start] {
            void_class::CONFIRMED => VoidGrade::Confirmed,
            void_class::SUSPECTED => VoidGrade::Suspected,
            _ => continue,
        };
        if seen[start] {
            continue;
        }
        let value = data[start];
        seen[start] = true;
        stack.push(start);
        let mut acc = Acc {
            grade,
            first: start,
            count: 0,
            x_min: usize::MAX,
            x_max: 0,
            y_min: usize::MAX,
            y_max: 0,
            t_min: f64::INFINITY,
            t_max: f64::NEG_INFINITY,
            d_min: f64::INFINITY,
            d_max: f64::NEG_INFINITY,
        };
        while let Some(i) = stack.pop() {
            let (x, y) = (i % w, i / w);
            acc.count += 1;
            acc.x_min = acc.x_min.min(x);
            acc.x_max = acc.x_max.max(x);
            acc.y_min = acc.y_min.min(y);
            acc.y_max = acc.y_max.max(y);
            let (t, d) = project(x, y);
            acc.t_min = acc.t_min.min(t);
            acc.t_max = acc.t_max.max(t);
            acc.d_min = acc.d_min.min(d);
            acc.d_max = acc.d_max.max(d);
            for yy in y.saturating_sub(1)..=(y + 1).min(h - 1) {
                for xx in x.saturating_sub(1)..=(x + 1).min(w - 1) {
                    let j = yy * w + xx;
                    if !seen[j] && data[j] == value {
                        seen[j] = true;
                        stack.push(j);
                    }
                }
            }
        }
        accs.push(acc);
    }

    let px_area = scale.px_area_nm2();
    let mut out: Vec<(usize, VoidBlob)> = accs
        .into_iter()
        .map(|a| {
            (
                a.first,
                VoidBlob {
                    grade: a.grade,
                    area_px: a.count,
                    x_min: a.x_min,
                    x_max: a.x_max,
                    y_min: a.y_min,
                    y_max: a.y_max,
                    x_center_nm: 0.5 * (a.t_min + a.t_max),
                    width_nm: a.t_max - a.t_min + ext_t,
                    thickness_nm: a.d_max - a.d_min + ext_d,
                    area_nm2: a.count as f64 * px_area,
                    // 접합선과의 틈: 덩어리가 선을 걸치면 0, 아니면 선에 가까운 화소 가장자리까지의 수직 거리.
                    line_gap_nm: if a.d_min <= 0.0 && a.d_max >= 0.0 {
                        0.0
                    } else {
                        (a.d_min.abs().min(a.d_max.abs()) - 0.5 * ext_d).max(0.0)
                    },
                },
            )
        })
        .collect();
    out.sort_by(|(fa, a), (fb, b)| {
        a.x_center_nm
            .total_cmp(&b.x_center_nm)
            .then_with(|| fa.cmp(fb))
    });
    Ok(out.into_iter().map(|(_, b)| b).collect())
}

/// void 목록을 요약한다(확정 계면 void만 개수·넓이·폭에 넣고, 확정 주변 pore와 의심 void는 개수만 센다).
pub fn summarize_voids(list: &[VoidBlob]) -> VoidSummary {
    let mut s = VoidSummary::default();
    for v in list {
        match v.grade {
            VoidGrade::Suspected => s.suspected_count += 1,
            VoidGrade::Confirmed if !v.touches_interface() => s.pore_count += 1,
            VoidGrade::Confirmed => {
                s.count += 1;
                s.area_nm2 += v.area_nm2;
                s.width_sum_nm += v.width_nm;
                s.max_width_nm = Some(s.max_width_nm.map_or(v.width_nm, |m| m.max(v.width_nm)));
            }
        }
    }
    if s.count > 0 {
        s.mean_width_nm = Some(s.width_sum_nm / s.count as f64);
    }
    s
}
