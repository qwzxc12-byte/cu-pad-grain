//! 이웃 영역 그래프(region adjacency graph).
//!
//! 번호 지도에서 영역마다의 통계와, 맞닿은 영역 쌍마다의 경계 통계를 모은다.
//! 모든 값은 정수 합으로 들고 있어서, 두 영역을 합칠 때 통계를 그대로 더하면 된다.

use crate::common::{SegmentError, check_image, check_same, max_label_checked};
use pg_img::{Gray8, Labels, Mask};

/// 경계 근처 밝기를 볼 때 경계에서 몇 화소까지 들어가는지(경계에 붙은 화소 포함).
pub const NEAR_DEPTH: usize = 3;

/// 경계에서 떨어진 띠("먼 띠")가 시작하는 깊이: 경계에 붙은 화소를 0으로 세어 이 값부터다.
/// 경계에 붙은 두 화소(깊이 0, 1)는 흐려진 경계의 중간 밝기이거나 경계 위에 놓인 가는 선(커튼 줄, 구멍의 테)의
/// 화소일 수 있어서 건너뛴다.
pub const FAR_SKIP: usize = 2;

/// 먼 띠의 두께(화소). 깊이 [`FAR_SKIP`]부터 `FAR_SKIP + FAR_DEPTH - 1`까지를 본다.
pub const FAR_DEPTH: usize = 4;

/// 먼 띠의 통계를 쓰려면 한쪽에 필요한 최소 화소 수(여러 번 센 것 포함). 이보다 적으면 가까운 띠로 대신한다.
pub const FAR_MIN_SAMPLES: u64 = 8;

/// 영역 하나의 통계.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct RegionStat {
    /// 넓이(화소 수). 0이면 그 번호의 화소가 없다.
    pub area: u64,
    /// 밝기 합.
    pub sum: u64,
    /// 화소 좌표의 합과 제곱합(모양을 볼 때 쓴다): Σx, Σy, Σx², Σy², Σxy.
    pub sx: u64,
    pub sy: u64,
    pub sxx: u64,
    pub syy: u64,
    pub sxy: u64,
    /// 영역을 감싸는 상자(양 끝 포함). 넓이가 0이면 뜻이 없다.
    pub x0: u32,
    pub y0: u32,
    pub x1: u32,
    pub y1: u32,
}

impl RegionStat {
    /// 평균 밝기. 넓이가 0이면 0.
    pub fn mean(&self) -> f64 {
        if self.area == 0 {
            0.0
        } else {
            self.sum as f64 / self.area as f64
        }
    }

    /// 다른 영역의 통계를 더한다(두 영역을 합칠 때).
    pub fn absorb(&mut self, other: &RegionStat) {
        if other.area == 0 {
            return;
        }
        if self.area == 0 {
            *self = *other;
            return;
        }
        self.area += other.area;
        self.sum += other.sum;
        self.sx += other.sx;
        self.sy += other.sy;
        self.sxx += other.sxx;
        self.syy += other.syy;
        self.sxy += other.sxy;
        self.x0 = self.x0.min(other.x0);
        self.y0 = self.y0.min(other.y0);
        self.x1 = self.x1.max(other.x1);
        self.y1 = self.y1.max(other.y1);
    }

    /// 넓이와 2차 모멘트가 같은 직사각형의 `(길이, 폭)`(화소). 길이가 긴 쪽이다. 넓이가 0이면 `(0, 0)`.
    ///
    /// 화소 중심 좌표의 공분산 행렬에 화소 자체의 크기(축마다 1/12)를 더한 뒤 고윳값 λ1 ≥ λ2를 구하고
    /// `길이 = sqrt(12 λ1)`, `폭 = sqrt(12 λ2)`로 둔다. 폭 w, 길이 L인 곧은 띠라면 방향과 상관없이
    /// (L, w)에 가까운 값이 나온다. 분자는 정수로 정확히 계산한다.
    pub fn equivalent_rect(&self) -> (f64, f64) {
        if self.area == 0 {
            return (0.0, 0.0);
        }
        let a = self.area as i128;
        let (sx, sy) = (self.sx as i128, self.sy as i128);
        let a2 = (a * a) as f64;
        let vxx = (a * self.sxx as i128 - sx * sx) as f64 / a2 + 1.0 / 12.0;
        let vyy = (a * self.syy as i128 - sy * sy) as f64 / a2 + 1.0 / 12.0;
        let vxy = (a * self.sxy as i128 - sx * sy) as f64 / a2;
        let half_sum = (vxx + vyy) / 2.0;
        let half_gap = ((vxx - vyy) * (vxx - vyy) / 4.0 + vxy * vxy).sqrt();
        let l1 = half_sum + half_gap;
        let l2 = (half_sum - half_gap).max(0.0);
        ((12.0 * l1).sqrt(), (12.0 * l2).sqrt())
    }
}

/// 맞닿은 두 영역 사이 경계의 통계. `a < b`다.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct EdgeStat {
    /// 번호가 작은 쪽 영역.
    pub a: u32,
    /// 번호가 큰 쪽 영역.
    pub b: u32,
    /// 공유 경계 길이: 한쪽은 `a`, 다른 쪽은 `b`인 4이웃 화소 쌍의 수.
    pub len: u64,
    /// 그 가운데 경계 화소(받침 마스크)에 닿은 쌍의 수.
    pub supported: u64,
    /// 경계 근처 `a` 쪽 화소의 밝기 합과 화소 수(같은 화소를 여러 쌍에서 보면 그만큼 여러 번 센다).
    pub near_sum_a: u64,
    pub near_n_a: u64,
    /// 경계 근처 `b` 쪽 화소의 밝기 합과 화소 수.
    pub near_sum_b: u64,
    pub near_n_b: u64,
    /// 먼 띠(경계에서 [`FAR_SKIP`] 화소 건너뛴 [`FAR_DEPTH`] 화소)의 `a` 쪽 밝기 합, 제곱합, 화소 수.
    pub far_sum_a: u64,
    pub far_sq_a: u64,
    pub far_n_a: u64,
    /// 먼 띠의 `b` 쪽 밝기 합, 제곱합, 화소 수.
    pub far_sum_b: u64,
    pub far_sq_b: u64,
    pub far_n_b: u64,
    /// 경계 화소 쌍들을 감싸는 상자(화소 변의 격자 좌표를 2배 한 값, 양 끝 포함). `len`이 0이면 뜻이 없다.
    /// 세로 변(좌우로 이웃한 쌍)은 `(2x + 2, 2y + 1)`, 가로 변(위아래로 이웃한 쌍)은 `(2x + 1, 2y + 2)`에 있다고 본다.
    pub box_x0: u32,
    pub box_y0: u32,
    pub box_x1: u32,
    pub box_y1: u32,
}

impl EdgeStat {
    /// 경계 받침 비율: 공유 경계 화소 쌍 가운데 경계 화소에 닿은 쌍의 비율(0~1). 길이가 0이면 0.
    pub fn support_ratio(&self) -> f64 {
        if self.len == 0 {
            0.0
        } else {
            self.supported as f64 / self.len as f64
        }
    }

    /// 경계 근처 밝기 차: 경계에서 [`NEAR_DEPTH`] 화소 안의 화소만으로 구한 양쪽 평균의 차(절댓값, DN).
    /// 어느 한쪽에 화소가 없으면 0.
    pub fn contrast(&self) -> f64 {
        if self.near_n_a == 0 || self.near_n_b == 0 {
            return 0.0;
        }
        let ma = self.near_sum_a as f64 / self.near_n_a as f64;
        let mb = self.near_sum_b as f64 / self.near_n_b as f64;
        (ma - mb).abs()
    }

    /// 다른 경계 `e`의 통계를 이 경계에 더한다. `e`의 한쪽 영역 `from`이 `into`로 합쳐졌을 때 쓴다:
    /// `e`의 `from` 쪽 값은 이 경계의 `into` 쪽에, 나머지 쪽 값은 이 경계의 나머지 쪽에 더한다.
    /// `into`는 이 경계의 `a`나 `b`여야 한다.
    pub(crate) fn absorb_moved(&mut self, e: &EdgeStat, from: u32, into: u32) {
        // (가까운 띠 합, 수, 먼 띠 합, 제곱합, 수)
        type S = (u64, u64, u64, u64, u64);
        let ea: S = (e.near_sum_a, e.near_n_a, e.far_sum_a, e.far_sq_a, e.far_n_a);
        let eb: S = (e.near_sum_b, e.near_n_b, e.far_sum_b, e.far_sq_b, e.far_n_b);
        let (moved, other) = if e.a == from { (ea, eb) } else { (eb, ea) };
        let (to_a, to_b) = if self.a == into {
            (moved, other)
        } else {
            (other, moved)
        };
        if self.len == 0 {
            (self.box_x0, self.box_y0, self.box_x1, self.box_y1) =
                (e.box_x0, e.box_y0, e.box_x1, e.box_y1);
        } else if e.len > 0 {
            self.box_x0 = self.box_x0.min(e.box_x0);
            self.box_y0 = self.box_y0.min(e.box_y0);
            self.box_x1 = self.box_x1.max(e.box_x1);
            self.box_y1 = self.box_y1.max(e.box_y1);
        }
        self.len += e.len;
        self.supported += e.supported;
        self.near_sum_a += to_a.0;
        self.near_n_a += to_a.1;
        self.far_sum_a += to_a.2;
        self.far_sq_a += to_a.3;
        self.far_n_a += to_a.4;
        self.near_sum_b += to_b.0;
        self.near_n_b += to_b.1;
        self.far_sum_b += to_b.2;
        self.far_sq_b += to_b.3;
        self.far_n_b += to_b.4;
    }

    /// 경계의 구불구불함: 공유 경계 길이를 경계가 놓인 상자의 (폭 + 높이)로 나눈 값. `len`이 0이면 0.
    ///
    /// 화소 변으로 이루어진 경계는 한쪽으로만 나아가는 선(직선, 완만한 곡선, 계단)이면 길이가 정확히 상자의
    /// 폭 + 높이라서 1이다. 왔다 갔다 하는 선은 1보다 크고, 한 영역을 통째로 둘러싼 닫힌 선은 2다.
    /// 잡음이 만든 경계는 밝기가 우연히 높거나 낮은 덩어리의 가장자리를 따라가므로 구불구불하고,
    /// grain 경계는 곧거나 완만하게 휜다.
    pub fn tortuosity(&self) -> f64 {
        if self.len == 0 {
            return 0.0;
        }
        // 상자 좌표는 2배 한 값이다. 변 하나의 길이(1)를 더해 선분 하나짜리 경계가 1이 되게 한다.
        let span = (self.box_x1 - self.box_x0 + self.box_y1 - self.box_y0) as f64 / 2.0 + 1.0;
        self.len as f64 / span
    }

    /// 먼 띠의 통계를 쓸 수 있는지: 양쪽 모두 [`FAR_MIN_SAMPLES`] 화소 이상이다.
    /// 얇은 영역(폭이 [`FAR_SKIP`] 화소 이하)의 경계는 먼 띠가 비어 쓸 수 없다.
    pub fn has_far(&self) -> bool {
        self.far_n_a >= FAR_MIN_SAMPLES && self.far_n_b >= FAR_MIN_SAMPLES
    }

    /// 경계 양쪽의 밝기 차(절댓값, DN): 먼 띠를 쓸 수 있으면 먼 띠 평균의 차, 아니면 [`EdgeStat::contrast`].
    ///
    /// 먼 띠는 경계에 붙은 두 화소를 건너뛰므로, 흐려진 경계의 중간 밝기와 경계 위에 놓인 가는 밝은 선·어두운 선
    /// (커튼 줄무늬, 구멍의 테)에 흔들리지 않는다. 가는 선 하나가 한 grain을 가른 경계라면 이 값은 0에 가깝다.
    pub fn step(&self) -> f64 {
        if !self.has_far() {
            return self.contrast();
        }
        let ma = self.far_sum_a as f64 / self.far_n_a as f64;
        let mb = self.far_sum_b as f64 / self.far_n_b as f64;
        (ma - mb).abs()
    }

    /// 경계 양쪽의 평균 밝기(DN): [`EdgeStat::step`]과 같은 띠에서 구한 두 쪽 평균의 평균. 화소가 없으면 0.
    pub fn level(&self) -> f64 {
        let (sa, na, sb, nb) = if self.has_far() {
            (self.far_sum_a, self.far_n_a, self.far_sum_b, self.far_n_b)
        } else {
            (
                self.near_sum_a,
                self.near_n_a,
                self.near_sum_b,
                self.near_n_b,
            )
        };
        if na == 0 || nb == 0 {
            return 0.0;
        }
        (sa as f64 / na as f64 + sb as f64 / nb as f64) / 2.0
    }

    /// 경계 양쪽 먼 띠 안의 밝기 흩어짐(양쪽을 합친 표준편차, DN). 먼 띠를 쓸 수 없으면 0.
    ///
    /// 잡음 제거 뒤에 남은 잡음과 grain 안의 얼룩이 클수록 크다. 밝기 차가 이 값에 견주어 작으면
    /// 그 차이는 잡음·얼룩과 구별되지 않는다.
    pub fn scatter(&self) -> f64 {
        if !self.has_far() {
            return 0.0;
        }
        let var = |sum: u64, sq: u64, n: u64| -> f64 {
            let (s, q, n) = (sum as f64, sq as f64, n as f64);
            (q - s * s / n).max(0.0)
        };
        let ss = var(self.far_sum_a, self.far_sq_a, self.far_n_a)
            + var(self.far_sum_b, self.far_sq_b, self.far_n_b);
        let dof = (self.far_n_a + self.far_n_b) as f64 - 2.0;
        if dof <= 0.0 { 0.0 } else { (ss / dof).sqrt() }
    }
}

/// 이웃 영역 그래프.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Rag {
    /// 영역별 통계. 색인이 곧 번호다(`regions[0]`은 쓰지 않는다). 길이는 가장 큰 번호 + 1.
    pub regions: Vec<RegionStat>,
    /// 맞닿은 영역 쌍. `(a, b)` 오름차순으로 놓인다.
    pub edges: Vec<EdgeStat>,
}

impl Rag {
    /// 두 영역 사이 경계의 통계. 맞닿지 않았으면 `None`. 번호 순서는 상관없다.
    pub fn edge(&self, p: u32, q: u32) -> Option<&EdgeStat> {
        let key = (p.min(q), p.max(q));
        self.edges
            .binary_search_by(|e| (e.a, e.b).cmp(&key))
            .ok()
            .map(|i| &self.edges[i])
    }

    /// 어떤 영역과 맞닿은 영역의 번호(오름차순).
    pub fn neighbors(&self, p: u32) -> Vec<u32> {
        let mut out: Vec<u32> = self
            .edges
            .iter()
            .filter_map(|e| {
                if e.a == p {
                    Some(e.b)
                } else if e.b == p {
                    Some(e.a)
                } else {
                    None
                }
            })
            .collect();
        out.sort_unstable();
        out
    }
}

/// 번호 지도에서 이웃 영역 그래프를 만든다.
///
/// - `labels`: 번호 지도. 0은 영역 밖이다. 번호는 화소 수 이하여야 한다(1부터 빈틈없이 매긴 번호).
/// - `intensity`: 밝기 영상(잡음 제거 뒤, 대비 보정 전).
/// - `support`: 경계 화소 마스크(Canny 결과). 0이 아닌 값은 모두 1로 본다.
/// - `support_tol`: 받침을 볼 때 경계에 수직인 방향으로 봐 주는 화소 수.
///
/// 계산 규칙:
/// - 공유 경계 길이는 가로·세로로 이웃한 두 화소의 번호가 서로 다르고 둘 다 0이 아닌 쌍의 수다.
/// - 화소 쌍은, 두 화소를 잇는 직선(경계에 수직인 방향) 위에서 두 화소와 그 바깥쪽 `support_tol` 화소까지
///   가운데 하나라도 `support`가 1이면 "경계 화소에 닿았다"고 본다. 경계가 뻗는 방향으로는 봐 주지 않으므로,
///   경계 조각이 끝난 뒤로 이어진 구간은 받침으로 세지 않는다.
/// - 경계 근처 밝기는 화소 쌍마다, 각 화소에서 상대 화소 반대쪽으로 [`NEAR_DEPTH`] 화소까지(같은 번호가
///   이어지는 동안만) 걸어가며 모은다. 영역 전체가 아니라 경계 바로 옆만 보므로 영상 전체의 밝기 기울기나
///   영역 안쪽의 무늬에 덜 흔들린다.
/// - 먼 띠는 같은 걸음을 [`FAR_SKIP`] 화소 건너뛴 뒤 [`FAR_DEPTH`] 화소까지 이어 가며 밝기 합과 제곱합을 모은다.
///
/// 오류: 영상 크기가 0이거나 서로 다르거나 너무 클 때, 번호가 화소 수보다 클 때.
pub fn build_rag(
    labels: &Labels,
    intensity: &Gray8,
    support: &Mask,
    support_tol: u32,
) -> Result<Rag, SegmentError> {
    check_image(labels, "번호 지도")?;
    check_same(labels, intensity, "밝기 영상")?;
    check_same(labels, support, "경계 받침 마스크")?;
    let max_label = max_label_checked(labels, "번호 지도")?;
    let (w, h) = (labels.w, labels.h);
    let lab = &labels.data;
    let img = &intensity.data;
    let sup = &support.data;
    let tol = (support_tol as usize).min(w.max(h));

    let mut regions = vec![RegionStat::default(); max_label as usize + 1];
    for y in 0..h {
        for x in 0..w {
            let i = y * w + x;
            let l = lab[i] as usize;
            if l == 0 {
                continue;
            }
            let r = &mut regions[l];
            let (xu, yu) = (x as u64, y as u64);
            if r.area == 0 {
                r.x0 = x as u32;
                r.y0 = y as u32;
                r.x1 = x as u32;
                r.y1 = y as u32;
            } else {
                r.x0 = r.x0.min(x as u32);
                r.x1 = r.x1.max(x as u32);
                r.y1 = y as u32; // 래스터 순으로 훑으므로 y는 줄지 않는다.
            }
            r.area += 1;
            r.sum += img[i] as u64;
            r.sx += xu;
            r.sy += yu;
            r.sxx += xu * xu;
            r.syy += yu * yu;
            r.sxy += xu * yu;
        }
    }

    // 경계 화소 쌍마다 기록 하나를 만들고, 영역 쌍 키로 정렬한 뒤 묶는다.
    // 같은 키의 기록은 모두 더하기만 하므로 정렬 뒤 순서가 결과에 영향을 주지 않는다.
    let mut records: Vec<Record> = Vec::new();
    // 한쪽 화소에서 바깥쪽으로 걸어가며 가까운 띠와 먼 띠의 통계를 모은다. `step`은 색인 차이, `room`은 남은 칸 수.
    let walk = |start: usize, step: isize, room: usize, label: u32| -> Side {
        let mut side = Side::default();
        let mut p = start as isize;
        for depth in 0..(FAR_SKIP + FAR_DEPTH).min(room + 1) {
            if depth > 0 {
                p += step;
                if lab[p as usize] != label {
                    break;
                }
            }
            let v = img[p as usize] as u32;
            if depth < NEAR_DEPTH {
                side.near_sum += v as u16;
                side.near_n += 1;
            }
            if depth >= FAR_SKIP {
                side.far_sum += v as u16;
                side.far_sq += v * v;
                side.far_n += 1;
            }
        }
        side
    };
    // 두 화소와 그 바깥쪽 `tol` 화소까지 가운데 받침 화소가 있는지.
    let touches = |first: usize, step: usize, room_before: usize, room_after: usize| -> bool {
        let lo = first - step * tol.min(room_before);
        let hi = first + step * (1 + tol.min(room_after));
        let mut p = lo;
        while p <= hi {
            if sup[p] != 0 {
                return true;
            }
            p += step;
        }
        false
    };
    for y in 0..h {
        for x in 0..w {
            let i = y * w + x;
            let la = lab[i];
            if la == 0 {
                continue;
            }
            // 오른쪽 이웃과의 쌍: 경계는 세로로 뻗고, 수직 방향은 가로다.
            if x + 1 < w {
                let lb = lab[i + 1];
                if lb != 0 && lb != la {
                    let supported = touches(i, 1, x, w - 2 - x);
                    let near_first = walk(i, -1, x, la);
                    let near_second = walk(i + 1, 1, w - 2 - x, lb);
                    records.push(Record::new(
                        la,
                        lb,
                        supported,
                        near_first,
                        near_second,
                        (2 * x as u32 + 2, 2 * y as u32 + 1),
                    ));
                }
            }
            // 아래 이웃과의 쌍: 경계는 가로로 뻗고, 수직 방향은 세로다.
            if y + 1 < h {
                let lb = lab[i + w];
                if lb != 0 && lb != la {
                    let supported = touches(i, w, y, h - 2 - y);
                    let near_first = walk(i, -(w as isize), y, la);
                    let near_second = walk(i + w, w as isize, h - 2 - y, lb);
                    records.push(Record::new(
                        la,
                        lb,
                        supported,
                        near_first,
                        near_second,
                        (2 * x as u32 + 1, 2 * y as u32 + 2),
                    ));
                }
            }
        }
    }
    records.sort_unstable_by_key(|r| r.key);
    let mut edges: Vec<EdgeStat> = Vec::new();
    for r in records {
        let (a, b) = ((r.key >> 32) as u32, (r.key & 0xFFFF_FFFF) as u32);
        let same = edges.last().is_some_and(|e| e.a == a && e.b == b);
        if !same {
            edges.push(EdgeStat {
                a,
                b,
                box_x0: r.at.0,
                box_y0: r.at.1,
                box_x1: r.at.0,
                box_y1: r.at.1,
                ..EdgeStat::default()
            });
        }
        if let Some(e) = edges.last_mut() {
            e.box_x0 = e.box_x0.min(r.at.0);
            e.box_y0 = e.box_y0.min(r.at.1);
            e.box_x1 = e.box_x1.max(r.at.0);
            e.box_y1 = e.box_y1.max(r.at.1);
            e.len += 1;
            e.supported += u64::from(r.supported);
            e.near_sum_a += r.a.near_sum as u64;
            e.near_n_a += r.a.near_n as u64;
            e.near_sum_b += r.b.near_sum as u64;
            e.near_n_b += r.b.near_n as u64;
            e.far_sum_a += r.a.far_sum as u64;
            e.far_sq_a += r.a.far_sq as u64;
            e.far_n_a += r.a.far_n as u64;
            e.far_sum_b += r.b.far_sum as u64;
            e.far_sq_b += r.b.far_sq as u64;
            e.far_n_b += r.b.far_n as u64;
        }
    }
    Ok(Rag { regions, edges })
}

// 한 걸음의 합이 16비트에 들어가야 한다: 255 x 깊이.
const _: () = assert!(
    255 * NEAR_DEPTH <= u16::MAX as usize,
    "가까운 띠의 밝기 합이 16비트를 넘는다"
);
const _: () = assert!(
    255 * FAR_DEPTH <= u16::MAX as usize,
    "먼 띠의 밝기 합이 16비트를 넘는다"
);

/// 화소 쌍 하나에서 한쪽으로 걸어가며 모은 통계.
#[derive(Debug, Clone, Copy, Default)]
struct Side {
    near_sum: u16,
    near_n: u8,
    far_sum: u16,
    far_sq: u32,
    far_n: u8,
}

/// 화소 쌍 기록. 키는 `(작은 번호, 큰 번호)`를 64비트에 담은 것이고 `a`가 작은 번호 쪽이다.
#[derive(Debug, Clone, Copy)]
struct Record {
    key: u64,
    supported: bool,
    a: Side,
    b: Side,
    /// 화소 변의 자리(격자 좌표의 2배).
    at: (u32, u32),
}

impl Record {
    fn new(
        first: u32,
        second: u32,
        supported: bool,
        near_first: Side,
        near_second: Side,
        at: (u32, u32),
    ) -> Record {
        let (a, b, sa, sb) = if first < second {
            (first, second, near_first, near_second)
        } else {
            (second, first, near_second, near_first)
        };
        Record {
            key: (a as u64) << 32 | b as u64,
            supported,
            a: sa,
            b: sb,
            at,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testutil::{labels_from, mask_from};
    use pg_img::Image;

    fn gray(w: usize, h: usize, f: impl Fn(usize, usize) -> u8) -> Gray8 {
        let mut g = Gray8::new(w, h);
        for y in 0..h {
            for x in 0..w {
                g.set(x, y, f(x, y));
            }
        }
        g
    }

    #[test]
    fn hand_checked_graph() {
        // 왼쪽 1번(4x4), 오른쪽 2번(4x4 가운데 위 두 줄), 오른쪽 아래 3번.
        let l = labels_from(&[
            "11112222", //
            "11112222", //
            "11113333", //
            "11113333", //
        ]);
        // 밝기: 1번은 x에 따라 10, 20, 30, 40, 2번은 100, 3번은 200.
        let g = gray(8, 4, |x, y| {
            if x < 4 {
                10 * (x as u8 + 1)
            } else if y < 2 {
                100
            } else {
                200
            }
        });
        // 받침: 1|2 경계의 윗줄에만 경계 화소가 있다(x=3, y=0).
        let mut s = Mask::new(8, 4);
        s.set(3, 0, 1);
        let rag = build_rag(&l, &g, &s, 0).unwrap();

        assert_eq!(rag.regions.len(), 4);
        let r1 = rag.regions[1];
        assert_eq!((r1.area, r1.sum), (16, 4 * (10 + 20 + 30 + 40)));
        assert_eq!((r1.x0, r1.y0, r1.x1, r1.y1), (0, 0, 3, 3));
        assert_eq!((r1.sx, r1.sy), (4 * 6, 4 * 6));
        assert_eq!((r1.sxx, r1.syy, r1.sxy), (4 * 14, 4 * 14, 36));
        let r3 = rag.regions[3];
        assert_eq!((r3.area, r3.sum), (8, 1600));
        assert_eq!((r3.x0, r3.y0, r3.x1, r3.y1), (4, 2, 7, 3));
        assert_eq!(r3.mean(), 200.0);

        let pairs: Vec<(u32, u32)> = rag.edges.iter().map(|e| (e.a, e.b)).collect();
        assert_eq!(pairs, vec![(1, 2), (1, 3), (2, 3)]);
        // 1|2: 세로 경계 2쌍. 받침은 윗줄 한 쌍. 1번 쪽은 x=3,2,1(40,30,20), 2번 쪽은 100 세 칸.
        let e = rag.edge(2, 1).unwrap();
        assert_eq!((e.len, e.supported), (2, 1));
        assert_eq!((e.near_sum_a, e.near_n_a), (2 * 90, 6));
        assert_eq!((e.near_sum_b, e.near_n_b), (2 * 300, 6));
        assert_eq!(e.support_ratio(), 0.5);
        assert_eq!(e.contrast(), 70.0);
        // 2|3: 가로 경계 4쌍. 위아래로 2칸씩밖에 없으므로 쪽마다 2화소씩 본다.
        let e = rag.edge(2, 3).unwrap();
        assert_eq!((e.len, e.supported), (4, 0));
        assert_eq!((e.near_sum_a, e.near_n_a), (4 * 200, 8));
        assert_eq!((e.near_sum_b, e.near_n_b), (4 * 400, 8));
        assert_eq!(e.contrast(), 100.0);
        assert_eq!(rag.edge(1, 3).unwrap().len, 2);
        assert!(rag.edge(1, 4).is_none());
        assert_eq!(rag.neighbors(1), vec![2, 3]);
        assert_eq!(rag.neighbors(3), vec![1, 2]);
    }

    #[test]
    fn support_tolerance_is_along_the_normal_only() {
        // 1|2 경계는 x=2와 x=3 사이의 세로선이다.
        let l = labels_from(&[
            "111222", //
            "111222", //
            "111222", //
        ]);
        let g = Gray8::new(6, 3);
        // 윗줄: 경계에서 왼쪽으로 한 칸 떨어진 곳(x=1). 가운뎃줄: 없음. 아랫줄: 오른쪽으로 두 칸 떨어진 곳(x=5).
        let s = mask_from(&[
            ".#....", //
            "......", //
            ".....#", //
        ]);
        let len_sup = |tol: u32| {
            let rag = build_rag(&l, &g, &s, tol).unwrap();
            let e = *rag.edge(1, 2).unwrap();
            (e.len, e.supported)
        };
        assert_eq!(len_sup(0), (3, 0));
        // 수직(가로) 방향으로 한 칸 봐 주면 윗줄만, 두 칸이면 아랫줄도 닿는다.
        // 가운뎃줄은 위아래(경계가 뻗는 방향)로만 가까우므로 끝까지 닿지 않는다.
        assert_eq!(len_sup(1), (3, 1));
        assert_eq!(len_sup(2), (3, 2));
        assert_eq!(len_sup(100), (3, 2));
    }

    #[test]
    fn near_walk_stops_at_a_third_region_and_at_zero() {
        // 2번은 폭 1짜리 띠, 그 오른쪽은 3번, 맨 오른쪽은 영역 밖(0)이다.
        let l = labels_from(&["11123."]);
        let g = Image {
            w: 6,
            h: 1,
            data: vec![10, 20, 30, 100, 200, 250],
        };
        let rag = build_rag(&l, &g, &Mask::new(6, 1), 0).unwrap();
        let e = rag.edge(1, 2).unwrap();
        assert_eq!((e.near_sum_a, e.near_n_a), (60, 3));
        assert_eq!((e.near_sum_b, e.near_n_b), (100, 1));
        let e = rag.edge(2, 3).unwrap();
        assert_eq!((e.near_sum_a, e.near_n_a), (100, 1));
        assert_eq!((e.near_sum_b, e.near_n_b), (200, 1));
        // 0과 맞닿은 곳은 경계로 세지 않는다.
        assert_eq!(rag.edges.len(), 2);
    }

    #[test]
    fn equivalent_rect_of_bands() {
        // 가로 3x12 띠.
        let mut l = Labels::new(20, 20);
        for y in 5..8 {
            for x in 2..14 {
                l.set(x, y, 1);
            }
        }
        // 대각선 띠: 폭 약 3, 길이 약 17(화소 단위로는 조금 다르다).
        for t in 0..12 {
            for k in 0..3 {
                l.set(3 + t + k, 19 - t, 2);
            }
        }
        // 4x4 정사각형.
        for y in 0..4 {
            for x in 16..20 {
                l.set(x, y, 3);
            }
        }
        let rag = build_rag(&l, &Gray8::new(20, 20), &Mask::new(20, 20), 0).unwrap();
        let (len, wid) = rag.regions[1].equivalent_rect();
        assert!(
            (len - 12.0).abs() < 1e-9 && (wid - 3.0).abs() < 1e-9,
            "{len} {wid}"
        );
        let (len, wid) = rag.regions[2].equivalent_rect();
        assert!(len / wid > 5.0, "{len} {wid}");
        assert!(
            (len * wid - 36.0).abs() < 4.0,
            "넓이 36과 비슷해야 한다: {len} {wid}"
        );
        let (len, wid) = rag.regions[3].equivalent_rect();
        assert!((len - 4.0).abs() < 1e-9 && (wid - 4.0).abs() < 1e-9);
        assert_eq!(RegionStat::default().equivalent_rect(), (0.0, 0.0));
    }

    #[test]
    fn absorb_adds_everything() {
        let l = labels_from(&[
            "1122", //
            "1122", //
        ]);
        let g = gray(4, 2, |x, _| x as u8);
        let rag = build_rag(&l, &g, &Mask::new(4, 2), 0).unwrap();
        let mut merged = rag.regions[1];
        merged.absorb(&rag.regions[2]);
        let whole = build_rag(&Labels::filled(4, 2, 1), &g, &Mask::new(4, 2), 0).unwrap();
        assert_eq!(merged, whole.regions[1]);
        let mut empty = RegionStat::default();
        empty.absorb(&rag.regions[2]);
        assert_eq!(empty, rag.regions[2]);
    }

    #[test]
    fn rejects_bad_input() {
        let l = Labels::filled(3, 2, 1);
        let g = Gray8::new(3, 2);
        let s = Mask::new(3, 2);
        assert!(build_rag(&l, &Gray8::new(2, 3), &s, 0).is_err());
        assert!(build_rag(&l, &g, &Mask::new(2, 3), 0).is_err());
        let mut big = l.clone();
        big.data[0] = 7; // 화소 수 6보다 큰 번호.
        assert!(matches!(
            build_rag(&big, &g, &s, 0),
            Err(SegmentError::LabelOutOfRange { .. })
        ));
        // 영역이 하나뿐이면 경계가 없다.
        let rag = build_rag(&l, &g, &s, 0).unwrap();
        assert!(rag.edges.is_empty());
        assert_eq!(rag.regions[1].area, 6);
    }
}
