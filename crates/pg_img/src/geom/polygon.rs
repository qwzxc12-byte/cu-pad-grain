//! 다각형: 넓이, 안팎 판정, 화소로 칠하기, 가로·세로 단면, 꼭짓점 고치기.

use super::{GeomError, LineY, Pt, Segment, orient, segments_touch};
use crate::util::{centers_below, try_vec};
use crate::{Image, Mask};

/// 닫힌 다각형. 꼭짓점을 차례로 잇고 마지막 꼭짓점에서 첫 꼭짓점으로 돌아와 닫힌다
/// (첫 점을 끝에 다시 적지 않는다).
///
/// 필드가 공개돼 있어 어떤 점 목록이든 담을 수 있다. 그래서 모든 메서드는 점이 3개보다 적거나,
/// 넓이가 0이거나, 좌표가 NaN·무한대이거나, 자기 자신과 만나는 다각형을 받아도 panic하지 않는다.
/// 이런 입력에서 무엇을 돌려주는지는 메서드마다 적어 두었다.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Polygon {
    /// 꼭짓점(연속 좌표). 화면에서 시계 방향이든 반시계 방향이든 된다.
    pub pts: Vec<Pt>,
}

/// 축에 나란한 상자(경계 포함). `x0 <= x1`, `y0 <= y1`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct BBox {
    /// 왼쪽 끝.
    pub x0: f64,
    /// 위쪽 끝.
    pub y0: f64,
    /// 오른쪽 끝.
    pub x1: f64,
    /// 아래쪽 끝.
    pub y1: f64,
}

impl BBox {
    /// 폭(`x1 - x0`).
    pub fn width(&self) -> f64 {
        self.x1 - self.x0
    }

    /// 높이(`y1 - y0`).
    pub fn height(&self) -> f64 {
        self.y1 - self.y0
    }
}

/// 한 줄 위에서 다각형 안에 드는 구간 `[lo, hi]` (`lo < hi`).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Span {
    /// 구간이 시작하는 좌표.
    pub lo: f64,
    /// 구간이 끝나는 좌표.
    pub hi: f64,
}

impl Span {
    /// 구간의 길이(`hi - lo`).
    pub fn length(&self) -> f64 {
        self.hi - self.lo
    }
}

/// 한 행에서 이어진 화소 묶음: 행 `y`의 화소 `x0 ..x1`(`x1`은 포함하지 않는다).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Run {
    /// 행 번호.
    pub y: usize,
    /// 첫 화소의 열 번호.
    pub x0: usize,
    /// 마지막 화소 다음 열 번호.
    pub x1: usize,
}

impl Run {
    /// 화소 수(`x1 - x0`).
    pub fn pixels(&self) -> usize {
        self.x1 - self.x0
    }
}

/// 다각형의 변 하나.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Edge {
    /// 변 번호. 꼭짓점 `index`에서 꼭짓점 `index + 1`(마지막 변은 0)로 간다.
    pub index: usize,
    /// 시작 꼭짓점.
    pub a: Pt,
    /// 끝 꼭짓점.
    pub b: Pt,
    /// 길이.
    pub length: f64,
    /// 방향의 단위 벡터 가로 성분(길이가 0이면 0).
    pub dir_x: f64,
    /// 방향의 단위 벡터 세로 성분(길이가 0이면 0). 양수면 화면 아래쪽.
    pub dir_y: f64,
}

impl Edge {
    /// 방향각(라디안, `-π ..= π`). 0은 오른쪽, `+π/2`는 화면 아래쪽이다.
    /// 표준 라이브러리의 `atan2`를 쓰므로 표시용으로만 쓰고, 다른 계산의 입력으로 쓰지 않는다.
    pub fn angle(&self) -> f64 {
        self.dir_y.atan2(self.dir_x)
    }

    /// 이 변을 선분으로.
    pub fn segment(&self) -> Segment {
        Segment {
            a: self.a,
            b: self.b,
        }
    }
}

/// 변 `a-b`가 가로선 `y`와 만나는 곳의 `x`.
///
/// 부르기 전에 `min(a.y, b.y) <= y < max(a.y, b.y)`임을 확인해야 한다. 변을 어느 방향으로 돌든
/// 같은 값이 나오도록 `y`가 작은 끝점에서 출발해 계산하고, 결과를 변의 `x` 범위 안으로 자른다.
/// 그래서 변을 함께 쓰는 두 다각형은 그 변에서 똑같은 교점을 얻어 화소가 겹치거나 비지 않는다.
#[inline]
fn cross_at(a: Pt, b: Pt, y: f64) -> f64 {
    let (p, q) = if a.y <= b.y { (a, b) } else { (b, a) };
    let t = (y - p.y) / (q.y - p.y);
    let x = p.x + t * (q.x - p.x);
    let (lo, hi) = if p.x <= q.x { (p.x, q.x) } else { (q.x, p.x) };
    // f64::max/min은 NaN이 아닌 쪽을 돌려주므로, 넘침으로 x가 NaN이 돼도 lo가 나온다.
    x.max(lo).min(hi)
}

impl Polygon {
    /// 꼭짓점 목록으로 다각형을 만든다(검사하지 않는다).
    pub fn new(pts: Vec<Pt>) -> Polygon {
        Polygon { pts }
    }

    /// `(x, y)` 쌍 목록으로 다각형을 만든다(검사하지 않는다).
    pub fn from_xy(xy: &[(f64, f64)]) -> Polygon {
        Polygon {
            pts: xy.iter().map(|&(x, y)| Pt::new(x, y)).collect(),
        }
    }

    /// 두 모서리 `(x0, y0)`, `(x1, y1)`로 축에 나란한 직사각형을 만든다.
    /// 꼭짓점 순서는 `(x0,y0) → (x1,y0) → (x1,y1) → (x0,y1)`이다(`x0<x1`, `y0<y1`이면 화면에서 시계 방향).
    pub fn rect(x0: f64, y0: f64, x1: f64, y1: f64) -> Polygon {
        Polygon::from_xy(&[(x0, y0), (x1, y0), (x1, y1), (x0, y1)])
    }

    /// 꼭짓점 수.
    pub fn len(&self) -> usize {
        self.pts.len()
    }

    /// 꼭짓점이 하나도 없는지.
    pub fn is_empty(&self) -> bool {
        self.pts.is_empty()
    }

    /// 모든 좌표가 유한한 수인지(NaN·무한대가 없는지). 빈 다각형은 `true`.
    pub fn is_finite(&self) -> bool {
        self.pts.iter().all(|p| p.is_finite())
    }

    /// 꼭짓점이 3개 이상이고 좌표가 모두 유한한지 확인한다.
    /// 아니면 [`GeomError::TooFewPoints`]나 [`GeomError::NonFinite`].
    pub fn validate(&self) -> Result<(), GeomError> {
        if self.pts.len() < 3 {
            return Err(GeomError::TooFewPoints {
                needed: 3,
                got: self.pts.len(),
            });
        }
        if !self.is_finite() {
            return Err(GeomError::NonFinite);
        }
        Ok(())
    }

    /// 부호 있는 넓이(신발끈 공식). **화면에서 시계 방향이면 양수**, 반시계 방향이면 음수다.
    ///
    /// 꼭짓점이 3개보다 적으면 0. 좌표에 NaN·무한대가 있거나 계산이 넘치면 NaN이나 무한대가 나온다.
    /// 첫 꼭짓점을 원점으로 옮겨 계산하므로 좌표가 원점에서 멀어도 자릿수를 잃지 않는다.
    /// 좌표가 절댓값 2^25보다 작은 정수(또는 그 절반)면 결과가 정확하다.
    pub fn signed_area(&self) -> f64 {
        let n = self.pts.len();
        if n < 3 {
            return 0.0;
        }
        let o = self.pts[0];
        let mut twice = 0.0;
        for i in 1..n - 1 {
            let a = self.pts[i];
            let b = self.pts[i + 1];
            twice += (a.x - o.x) * (b.y - o.y) - (b.x - o.x) * (a.y - o.y);
        }
        twice / 2.0
    }

    /// 넓이(부호 없는 값). 자기 자신과 만나는 다각형에서는 겹친 부분이 서로 깎여 실제 칠해지는 넓이와 다를 수 있다.
    pub fn area(&self) -> f64 {
        self.signed_area().abs()
    }

    /// 화면에서 시계 방향으로 도는지(부호 있는 넓이가 양수인지).
    pub fn is_clockwise(&self) -> bool {
        self.signed_area() > 0.0
    }

    /// 둘레(변 길이의 합, 꼭짓점 순서대로 더한다).
    pub fn perimeter(&self) -> f64 {
        let n = self.pts.len();
        if n < 2 {
            return 0.0;
        }
        let mut sum = 0.0;
        for i in 0..n {
            sum += self.pts[i].dist(self.pts[(i + 1) % n]);
        }
        sum
    }

    /// 꼭짓점을 모두 담는 가장 작은 상자. 꼭짓점이 없거나 유한하지 않은 좌표가 있으면 `None`.
    pub fn bbox(&self) -> Option<BBox> {
        let first = *self.pts.first()?;
        if !self.is_finite() {
            return None;
        }
        let mut b = BBox {
            x0: first.x,
            y0: first.y,
            x1: first.x,
            y1: first.y,
        };
        for p in &self.pts[1..] {
            b.x0 = b.x0.min(p.x);
            b.y0 = b.y0.min(p.y);
            b.x1 = b.x1.max(p.x);
            b.y1 = b.y1.max(p.y);
        }
        Some(b)
    }

    /// 변 `i`의 두 끝점(꼭짓점 `i`와 그다음 꼭짓점).
    #[inline]
    fn edge_pts(&self, i: usize) -> (Pt, Pt) {
        let n = self.pts.len();
        (self.pts[i], self.pts[if i + 1 == n { 0 } else { i + 1 }])
    }

    /// 변마다 길이와 방향을 돌려준다(꼭짓점 순서대로, 변 수 = 꼭짓점 수). 꼭짓점이 2개보다 적으면 빈 목록.
    pub fn edges(&self) -> Vec<Edge> {
        let n = self.pts.len();
        if n < 2 {
            return Vec::new();
        }
        (0..n)
            .map(|index| {
                let (a, b) = self.edge_pts(index);
                let (dx, dy) = (b.x - a.x, b.y - a.y);
                let length = (dx * dx + dy * dy).sqrt();
                let (dir_x, dir_y) = if length > 0.0 && length.is_finite() {
                    (dx / length, dy / length)
                } else {
                    (0.0, 0.0)
                };
                Edge {
                    index,
                    a,
                    b,
                    length,
                    dir_x,
                    dir_y,
                }
            })
            .collect()
    }

    /// 자기 자신과 만나지 않는 단순 다각형인지 검사한다.
    ///
    /// `true`가 되려면: 꼭짓점이 3개 이상이고, 좌표가 모두 유한하고, 길이가 0인 변이 없고,
    /// 이웃한 두 변은 함께 쓰는 꼭짓점에서만 만나고(되돌아가 겹치지 않고), 이웃하지 않은 두 변은
    /// 한 점도 함께 갖지 않아야 한다. 그래서 한 꼭짓점을 두 번 지나는 윤곽(대각으로만 닿는 화소 덩어리의
    /// 외곽선 등)이나 넓이가 0인 다각형은 `false`다.
    ///
    /// 방향 판정은 `f64` 외적의 부호로 한다. 좌표가 절댓값 2^25보다 작은 정수(또는 그 절반)면 판정이 정확하고,
    /// 그 밖에는 변이 서로 스치듯 가까울 때 반올림 때문에 판정이 달라질 수 있다.
    /// 변을 `x` 범위로 줄 세워 겹칠 수 있는 쌍만 비교한다(보통 `O(n log n)`, 최악 `O(n^2)`).
    pub fn is_simple(&self) -> bool {
        let n = self.pts.len();
        if n < 3 || !self.is_finite() {
            return false;
        }
        for i in 0..n {
            let (a, b) = self.edge_pts(i);
            if a == b {
                return false;
            }
        }
        // 변마다 x 범위.
        let mut order: Vec<usize> = (0..n).collect();
        let min_x = |i: usize| {
            let (a, b) = self.edge_pts(i);
            a.x.min(b.x)
        };
        let max_x = |i: usize| {
            let (a, b) = self.edge_pts(i);
            a.x.max(b.x)
        };
        order.sort_by(|&i, &j| min_x(i).total_cmp(&min_x(j)).then(i.cmp(&j)));
        for (pos, &i) in order.iter().enumerate() {
            let (a, b) = self.edge_pts(i);
            let hi_x = max_x(i);
            let (lo_y, hi_y) = (a.y.min(b.y), a.y.max(b.y));
            for &j in &order[pos + 1..] {
                if min_x(j) > hi_x {
                    break;
                }
                let (c, d) = self.edge_pts(j);
                if c.y.min(d.y) > hi_y || c.y.max(d.y) < lo_y {
                    continue;
                }
                let (lo, hi) = if i < j { (i, j) } else { (j, i) };
                // 이웃한 두 변이면 함께 쓰는 꼭짓점 v와 양쪽 바깥 끝점 p, q를 고른다.
                let shared = if hi == lo + 1 {
                    // 변 lo: pts[lo] → pts[hi], 변 hi: pts[hi] → 그다음 꼭짓점
                    Some((self.pts[lo], self.pts[hi], self.edge_pts(hi).1))
                } else if lo == 0 && hi == n - 1 {
                    // 변 n-1: pts[n-1] → pts[0], 변 0: pts[0] → pts[1]
                    Some((self.pts[n - 1], self.pts[0], self.pts[1]))
                } else {
                    None
                };
                match shared {
                    Some((p, v, q)) => {
                        // 이웃한 변은 v에서만 만나야 한다. 한 줄 위에서 같은 쪽으로 뻗으면 되돌아가 겹친 것이다.
                        let folded = orient(v, p, q) == 0.0
                            && (p.x - v.x) * (q.x - v.x) + (p.y - v.y) * (q.y - v.y) > 0.0;
                        if folded {
                            return false;
                        }
                    }
                    None => {
                        if segments_touch(a, b, c, d) {
                            return false;
                        }
                    }
                }
            }
        }
        true
    }

    /// 점이 다각형 안에 있는지(even-odd 규칙).
    ///
    /// 점에서 오른쪽으로 뻗은 반직선이 변을 홀수 번 지나면 안이다. 변은 세로로 반열린 구간
    /// `min(a.y, b.y) <= y < max(a.y, b.y)`에서만 세고(가로 변은 세지 않는다), 교점의 `x`가 점의 `x`보다
    /// **클 때만** 지난 것으로 친다. 이 규칙에서 경계 위의 점은 다음과 같이 갈린다.
    ///
    /// - 왼쪽 경계와 위쪽 경계 위의 점은 **안**이다.
    /// - 오른쪽 경계와 아래쪽 경계 위의 점은 **밖**이다.
    /// - 기울어진 변에서는 왼쪽·오른쪽으로만 가린다: 다각형 안쪽이 그 변의 오른쪽에 있으면(왼쪽 경계) 안,
    ///   왼쪽에 있으면(오른쪽 경계) 밖이다. 위쪽·아래쪽 규칙은 가로 변에만 쓴다.
    /// - 꼭짓점 위의 점은 거기서 아주 조금 아래로, 그보다 조금 더 오른쪽으로 옮긴 점과 같게 가린다.
    ///
    /// 화소가 `[x, x+1) x [y, y+1)`인 것과 같은 약속이어서, 꼭짓점이 정수인 직사각형
    /// `(x0,y0)-(x1,y1)`은 정확히 `x0 <= x < x1`, `y0 <= y < y1`인 점을 안으로 친다.
    /// 나란히 붙은 두 다각형의 공통 변 위에 있는 점은 한쪽에만 들어간다.
    ///
    /// 꼭짓점이 3개보다 적으면 항상 `false`. 점이나 꼭짓점에 유한하지 않은 좌표가 있어도 `false`.
    pub fn contains(&self, p: Pt) -> bool {
        let n = self.pts.len();
        if n < 3 || !p.is_finite() || !self.is_finite() {
            return false;
        }
        let mut inside = false;
        for i in 0..n {
            let (a, b) = self.edge_pts(i);
            if (a.y > p.y) != (b.y > p.y) && p.x < cross_at(a, b, p.y) {
                inside = !inside;
            }
        }
        inside
    }

    /// 주사선으로 행마다 다각형 안에 드는 화소 묶음을 `emit(y, x0, x1)`로 넘긴다.
    fn scan_rows<F>(&self, w: usize, h: usize, mut emit: F) -> Result<(), GeomError>
    where
        F: FnMut(usize, usize, usize),
    {
        if w == 0 || h == 0 {
            return Err(GeomError::ZeroSize);
        }
        if !self.is_finite() {
            return Err(GeomError::NonFinite);
        }
        let n = self.pts.len();
        if n < 3 {
            return Ok(());
        }
        // 변마다 "화소 중심 행이 이 변의 반열린 세로 구간에 드는" 행 범위 [r0, r1).
        struct Active {
            r0: usize,
            r1: usize,
            a: Pt,
            b: Pt,
        }
        let mut edges: Vec<Active> = Vec::with_capacity(n);
        for i in 0..n {
            let (a, b) = self.edge_pts(i);
            let (y_lo, y_hi) = if a.y <= b.y { (a.y, b.y) } else { (b.y, a.y) };
            let r0 = centers_below(y_lo, h);
            let r1 = centers_below(y_hi, h);
            if r0 < r1 {
                edges.push(Active { r0, r1, a, b });
            }
        }
        edges.sort_by_key(|e| e.r0);
        let Some(first) = edges.first() else {
            return Ok(());
        };
        let row_begin = first.r0;
        let row_end = edges.iter().map(|e| e.r1).max().unwrap_or(row_begin);
        let mut next = 0;
        let mut active: Vec<usize> = Vec::new();
        let mut cuts: Vec<usize> = Vec::new();
        for y in row_begin..row_end {
            while next < edges.len() && edges[next].r0 <= y {
                active.push(next);
                next += 1;
            }
            active.retain(|&k| edges[k].r1 > y);
            // 교점마다 "중심이 교점보다 왼쪽인 화소 수"를 구한다. contains()의 `p.x < 교점`과 같은 비교다.
            cuts.clear();
            let yc = y as f64 + 0.5;
            for &k in &active {
                let e = &edges[k];
                cuts.push(centers_below(cross_at(e.a, e.b, yc), w));
            }
            cuts.sort_unstable();
            // 정렬한 값을 둘씩 짝지으면 그 사이 화소가 안이다. 맞닿은 묶음은 하나로 잇는다.
            let mut run: Option<(usize, usize)> = None;
            for &[x0, x1] in cuts.as_chunks::<2>().0 {
                if x0 >= x1 {
                    continue;
                }
                run = match run {
                    Some((s, e)) if e == x0 => Some((s, x1)),
                    Some((s, e)) => {
                        emit(y, s, e);
                        Some((x0, x1))
                    }
                    None => Some((x0, x1)),
                };
            }
            if let Some((s, e)) = run {
                emit(y, s, e);
            }
        }
        Ok(())
    }

    /// `w x h` 영상에서 **화소 중심이 다각형 안**에 있는 화소를 행마다 이어진 묶음으로 돌려준다.
    ///
    /// 안팎 규칙은 [`Polygon::contains`]와 똑같다(같은 식으로 교점을 계산한다). 묶음은 행 번호,
    /// 그다음 열 번호 순서로 정렬돼 있고 서로 겹치거나 맞닿지 않는다. 영상 밖으로 나간 부분은 잘린다.
    ///
    /// 오류: `w`나 `h`가 0이면 [`GeomError::ZeroSize`], 유한하지 않은 좌표가 있으면 [`GeomError::NonFinite`].
    /// 꼭짓점이 3개보다 적거나 넓이가 0이면 빈 목록.
    pub fn pixel_runs(&self, w: usize, h: usize) -> Result<Vec<Run>, GeomError> {
        let mut runs = Vec::new();
        self.scan_rows(w, h, |y, x0, x1| runs.push(Run { y, x0, x1 }))?;
        Ok(runs)
    }

    /// `w x h` 마스크로 칠한다. **화소 중심이 다각형 안**에 있으면 1, 아니면 0이다(주사선 방식).
    ///
    /// 경계 규칙은 [`Polygon::contains`]와 같다: 화소 중심이 왼쪽·위쪽 경계 위에 있으면 칠하고,
    /// 오른쪽·아래쪽 경계 위에 있으면 칠하지 않는다. 그래서 `마스크(x, y) == contains(화소 중심)`이
    /// 모든 화소에서 성립하고, 꼭짓점이 정수인 직사각형은 정확히 넓이만큼의 화소가 칠해진다.
    ///
    /// 오류: `w`나 `h`가 0이면 [`GeomError::ZeroSize`], `w * h`가 너무 크면 [`GeomError::TooLarge`],
    /// 유한하지 않은 좌표가 있으면 [`GeomError::NonFinite`]. 꼭짓점이 3개보다 적거나 넓이가 0이면 모두 0인 마스크.
    pub fn rasterize(&self, w: usize, h: usize) -> Result<Mask, GeomError> {
        if w == 0 || h == 0 {
            return Err(GeomError::ZeroSize);
        }
        if !self.is_finite() {
            return Err(GeomError::NonFinite);
        }
        let n = w.checked_mul(h).ok_or(GeomError::TooLarge)?;
        let data = try_vec(n, 0u8).ok_or(GeomError::TooLarge)?;
        let mut mask = Image { w, h, data };
        self.scan_rows(w, h, |y, x0, x1| mask.data[y * w + x0..y * w + x1].fill(1))?;
        Ok(mask)
    }

    /// 이미 있는 영상에서 화소 중심이 다각형 안에 있는 화소를 `value`로 바꾼다. 바꾼 화소 수를 돌려준다.
    ///
    /// 규칙은 [`Polygon::rasterize`]와 같다. 번호 지도에 영역을 칠하거나 합성 영상을 만들 때 쓴다.
    /// 오류: 영상 크기가 0이면 [`GeomError::ZeroSize`], 자료 길이가 `w * h`와 다르면 [`GeomError::Malformed`],
    /// 유한하지 않은 좌표가 있으면 [`GeomError::NonFinite`].
    pub fn fill<T: Copy>(&self, img: &mut Image<T>, value: T) -> Result<usize, GeomError> {
        let (w, h) = (img.w, img.h);
        if w.checked_mul(h) != Some(img.data.len()) {
            return Err(GeomError::Malformed);
        }
        let mut painted = 0usize;
        self.scan_rows(w, h, |y, x0, x1| {
            img.data[y * w + x0..y * w + x1].fill(value);
            painted += x1 - x0;
        })?;
        Ok(painted)
    }

    /// 가로선 `y`에서 다각형 안에 드는 `x` 구간을 왼쪽부터 차례로 돌려준다.
    ///
    /// 구간은 서로 겹치거나 맞닿지 않고 길이가 0보다 크다. 교점은 [`Polygon::contains`]와 같은 식으로
    /// 구하므로, 점 `(x, y)`가 안인 것과 `lo <= x < hi`인 구간이 있는 것이 같다.
    /// `y`가 꼭짓점이나 가로 변과 정확히 겹치면 **바로 아래쪽**(`y`보다 아주 조금 큰 쪽)의 단면을 돌려준다.
    /// 그래서 다각형의 맨 위 변에서는 구간이 나오고 맨 아래 변에서는 나오지 않는다.
    ///
    /// `y`나 꼭짓점이 유한하지 않거나 꼭짓점이 3개보다 적으면 빈 목록.
    pub fn row_spans(&self, y: f64) -> Vec<Span> {
        spans_at(&self.pts, y, false)
    }

    /// 세로선 `x`에서 다각형 안에 드는 `y` 구간을 위부터 차례로 돌려준다.
    ///
    /// [`Polygon::row_spans`]를 가로·세로만 바꾼 것이다. `x`가 꼭짓점이나 세로 변과 정확히 겹치면
    /// **바로 오른쪽**의 단면을 돌려준다. 경계에서 멀리 떨어진 점에서는 [`Polygon::contains`]와 일치한다.
    pub fn col_spans(&self, x: f64) -> Vec<Span> {
        spans_at(&self.pts, x, true)
    }

    /// 선 하나로 다각형을 가른다. `(선 위쪽 조각들, 선 아래쪽 조각들)`을 돌려준다.
    ///
    /// 위쪽은 `y`가 작은 쪽이다. 오목한 다각형을 선이 여러 조각으로 가르면 조각을 모두 돌려준다.
    /// 조각은 자기 자신과 만나지 않는 다각형이고, 넓이가 큰 것부터 놓이며(넓이가 같으면 왼쪽, 그다음 위쪽이 먼저),
    /// 도는 방향은 원래 다각형과 같다. 다각형이 선의 한쪽에만 있으면(선에 닿기만 하는 경우 포함) 그쪽 목록에
    /// 다각형 하나가 그대로 들어가고 반대쪽 목록은 비어 있다.
    ///
    /// 세부 규칙:
    /// - 꼭짓점이나 변이 선 위에 정확히 놓여 선에 닿기만 하는 곳에서는 조각이 생기지 않는다(넓이가 0인 조각은
    ///   만들지 않는다). 한 점이나 선 위의 변으로만 이어진 부분은 서로 다른 조각으로 나온다. 예를 들어 아래에서
    ///   V자로 파인 끝이 선에 닿으면 선 아래쪽은 그 점에서 맞닿은 조각 둘이다.
    /// - 잘린 자리의 새 꼭짓점은 `y = line.y_at(x)`로 맞춘다. 위·아래 조각이 이 꼭짓점을 그대로 함께 쓰므로
    ///   두 조각을 [`Polygon::rasterize`]로 칠하면 잘린 선을 따라 화소가 겹치거나 비지 않는다. 화소 중심이 선 위에
    ///   정확히 놓이면 [`Polygon::contains`]의 경계 규칙에 따라 한 조각에만 들어간다(가로선이면 아래 조각).
    /// - 선 위에 놓여 있던 원래 꼭짓점은 조각의 모서리가 되는 것만 남는다.
    /// - 선에서 세로로 `1e-9 x 좌표 크기` 이내에 있는 꼭짓점은 선 위에 놓인 것으로 본다(좌표가 3000쯤이면
    ///   0.000003화소). 좌표를 늘리거나 옮기는 계산의 반올림 오차로 선에서 살짝 벗어난 꼭짓점 때문에 넓이가
    ///   거의 0인 조각이 생기지 않게 하려는 것이다. 꼭짓점 자체는 옮기지 않는다.
    /// - 그보다 멀리 선을 지나친 꼭짓점이 만드는 조각은 넓이가 아주 작아도 돌려준다. 필요하면 부르는 쪽에서
    ///   넓이로 걸러 낸다.
    ///
    /// 오류: 연달아 같은 점을 지운 뒤 꼭짓점이 3개보다 적으면 [`GeomError::TooFewPoints`], 좌표나 선의 계수가
    /// 유한하지 않거나 계산이 넘치면 [`GeomError::NonFinite`], 자기 자신과 만나는 다각형이면
    /// [`GeomError::NotSimple`]([`Polygon::is_simple`] 기준). 선이 꼭짓점을 반올림 오차 크기만큼 가깝게 스쳐
    /// 교점의 순서를 믿을 수 없을 때는 틀린 조각을 내는 대신 [`GeomError::Degenerate`]를 돌려준다(아주 드물다).
    pub fn split_by_line(&self, line: &LineY) -> Result<(Vec<Polygon>, Vec<Polygon>), GeomError> {
        super::split::split_by_line(self, line)
    }

    /// 모든 꼭짓점을 `(dx, dy)`만큼 옮긴 다각형.
    pub fn translate(&self, dx: f64, dy: f64) -> Polygon {
        Polygon {
            pts: self
                .pts
                .iter()
                .map(|p| Pt::new(p.x + dx, p.y + dy))
                .collect(),
        }
    }

    /// 원점을 기준으로 가로를 `sx`배, 세로를 `sy`배 한 다각형(`x' = sx * x`, `y' = sy * y`).
    /// 한쪽 배율만 음수면 도는 방향이 뒤집힌다. CASE 2처럼 세로만 늘일 때는 `scale_xy(1.0, k)`로 쓴다.
    pub fn scale_xy(&self, sx: f64, sy: f64) -> Polygon {
        Polygon {
            pts: self
                .pts
                .iter()
                .map(|p| Pt::new(p.x * sx, p.y * sy))
                .collect(),
        }
    }

    /// 꼭짓점 순서를 거꾸로 한 다각형(같은 모양, 도는 방향만 반대).
    pub fn reversed(&self) -> Polygon {
        Polygon {
            pts: self.pts.iter().rev().copied().collect(),
        }
    }

    /// 연달아 놓인 같은 점을 하나로 줄인 다각형(마지막 점이 첫 점과 같으면 마지막 점도 지운다).
    pub fn cleaned(&self) -> Polygon {
        let mut pts: Vec<Pt> = Vec::with_capacity(self.pts.len());
        for &p in &self.pts {
            if pts.last() != Some(&p) {
                pts.push(p);
            }
        }
        while pts.len() > 1 && pts.first() == pts.last() {
            pts.pop();
        }
        Polygon { pts }
    }

    /// `index`번째 자리에 꼭짓점을 끼워 넣는다(`index == len()`이면 맨 뒤).
    ///
    /// 변 `i`(꼭짓점 `i` → `i+1`) 위에 새 꼭짓점을 넣으려면 `index = i + 1`로 부른다.
    /// 오류: `index > len()`이면 [`GeomError::IndexOutOfRange`], 좌표가 유한하지 않으면 [`GeomError::NonFinite`].
    /// 오류가 나면 다각형은 그대로다.
    pub fn insert_vertex(&mut self, index: usize, pt: Pt) -> Result<(), GeomError> {
        if index > self.pts.len() {
            return Err(GeomError::IndexOutOfRange {
                index,
                len: self.pts.len(),
            });
        }
        if !pt.is_finite() {
            return Err(GeomError::NonFinite);
        }
        self.pts.insert(index, pt);
        Ok(())
    }

    /// `index`번째 꼭짓점을 지우고 지운 점을 돌려준다.
    ///
    /// 오류: 번호가 범위를 벗어나면 [`GeomError::IndexOutOfRange`], 지우면 꼭짓점이 3개보다 적어지면
    /// [`GeomError::TooFewPoints`]. 오류가 나면 다각형은 그대로다.
    pub fn remove_vertex(&mut self, index: usize) -> Result<Pt, GeomError> {
        let len = self.pts.len();
        if index >= len {
            return Err(GeomError::IndexOutOfRange { index, len });
        }
        if len <= 3 {
            return Err(GeomError::TooFewPoints {
                needed: 4,
                got: len,
            });
        }
        Ok(self.pts.remove(index))
    }

    /// `index`번째 꼭짓점을 `to`로 옮기고 옮기기 전 좌표를 돌려준다. 자기 교차는 검사하지 않는다
    /// (검사하려면 [`Polygon::try_move_vertex`]를 쓰거나 옮긴 뒤 [`Polygon::is_simple`]을 부른다).
    ///
    /// 오류: 번호가 범위를 벗어나면 [`GeomError::IndexOutOfRange`], 좌표가 유한하지 않으면 [`GeomError::NonFinite`].
    pub fn move_vertex(&mut self, index: usize, to: Pt) -> Result<Pt, GeomError> {
        let len = self.pts.len();
        if index >= len {
            return Err(GeomError::IndexOutOfRange { index, len });
        }
        if !to.is_finite() {
            return Err(GeomError::NonFinite);
        }
        Ok(std::mem::replace(&mut self.pts[index], to))
    }

    /// `index`번째 꼭짓점을 `to`로 옮겨도 단순 다각형으로 남는지 미리 본다(다각형은 바꾸지 않는다).
    /// `false`면 옮긴 뒤 자기 교차(또는 길이 0인 변)가 생긴다. 오류는 [`Polygon::move_vertex`]와 같다.
    pub fn move_keeps_simple(&self, index: usize, to: Pt) -> Result<bool, GeomError> {
        let mut moved = self.clone();
        moved.move_vertex(index, to)?;
        Ok(moved.is_simple())
    }

    /// 옮긴 뒤에도 단순 다각형이면 꼭짓점을 옮기고 `true`를, 자기 교차가 생기면 그대로 두고 `false`를 돌려준다.
    /// 오류는 [`Polygon::move_vertex`]와 같다.
    pub fn try_move_vertex(&mut self, index: usize, to: Pt) -> Result<bool, GeomError> {
        let old = self.move_vertex(index, to)?;
        if self.is_simple() {
            Ok(true)
        } else {
            self.pts[index] = old;
            Ok(false)
        }
    }

    /// 점 `p`에 가장 가까운 꼭짓점의 번호와 거리. 거리가 같으면 번호가 작은 쪽. 꼭짓점이 없으면 `None`.
    pub fn nearest_vertex(&self, p: Pt) -> Option<(usize, f64)> {
        let mut best: Option<(usize, f64)> = None;
        for (i, q) in self.pts.iter().enumerate() {
            let d = q.dist(p);
            if d.is_nan() {
                continue;
            }
            if best.is_none_or(|(_, bd)| d < bd) {
                best = Some((i, d));
            }
        }
        best
    }

    /// 점 `p`에 가장 가까운 변의 번호, 그 변 위의 가장 가까운 점, 거리. 거리가 같으면 번호가 작은 쪽.
    /// 꼭짓점이 2개보다 적으면 `None`. 변 `i` 위에 꼭짓점을 넣으려면 `insert_vertex(i + 1, 점)`으로 잇는다.
    pub fn nearest_edge(&self, p: Pt) -> Option<(usize, Pt, f64)> {
        let n = self.pts.len();
        if n < 2 {
            return None;
        }
        let mut best: Option<(usize, Pt, f64)> = None;
        for i in 0..n {
            let (a, b) = self.edge_pts(i);
            let q = Segment { a, b }.closest_point(p);
            let d = q.dist(p);
            if d.is_nan() {
                continue;
            }
            if best.is_none_or(|(_, _, bd)| d < bd) {
                best = Some((i, q, d));
            }
        }
        best
    }
}

/// 한 줄(`swap`이 거짓이면 가로선 `y = t`, 참이면 세로선 `x = t`)에서 다각형 안에 드는 구간.
fn spans_at(pts: &[Pt], t: f64, swap: bool) -> Vec<Span> {
    let n = pts.len();
    if n < 3 || !t.is_finite() || !pts.iter().all(|p| p.is_finite()) {
        return Vec::new();
    }
    let get = |i: usize| {
        let p = pts[i];
        if swap { Pt::new(p.y, p.x) } else { p }
    };
    let mut cuts: Vec<f64> = Vec::new();
    for i in 0..n {
        let a = get(i);
        let b = get(if i + 1 == n { 0 } else { i + 1 });
        if (a.y > t) != (b.y > t) {
            cuts.push(cross_at(a, b, t));
        }
    }
    cuts.sort_by(|a, b| a.total_cmp(b));
    let mut spans: Vec<Span> = Vec::with_capacity(cuts.len() / 2);
    for &[lo, hi] in cuts.as_chunks::<2>().0 {
        if lo >= hi {
            continue;
        }
        match spans.last_mut() {
            Some(last) if last.hi == lo => last.hi = hi,
            _ => spans.push(Span { lo, hi }),
        }
    }
    spans
}

#[cfg(test)]
mod tests {
    use super::*;

    fn p(x: f64, y: f64) -> Pt {
        Pt::new(x, y)
    }

    #[test]
    fn cross_at_is_direction_independent_and_clamped() {
        let (a, b) = (p(0.1, 0.3), p(0.7, 5.9));
        for k in 0..50 {
            let y = 0.3 + 5.6 * (k as f64) / 50.0;
            let x1 = cross_at(a, b, y);
            let x2 = cross_at(b, a, y);
            assert_eq!(x1.to_bits(), x2.to_bits());
            assert!((0.1..=0.7).contains(&x1));
        }
        // 세로 변은 정확히 그 x.
        assert_eq!(cross_at(p(0.1, 0.0), p(0.1, 9.0), 4.321), 0.1);
        // 넘쳐도 NaN이 아니라 변의 x 범위 안.
        let x = cross_at(p(-1e308, -1e308), p(1e308, 1e308), 0.0);
        assert!((-1e308..=1e308).contains(&x));
    }

    #[test]
    fn rect_area_and_orientation() {
        let r = Polygon::rect(1.0, 2.0, 5.0, 4.0);
        assert_eq!(r.signed_area(), 8.0);
        assert!(r.is_clockwise());
        assert_eq!(r.reversed().signed_area(), -8.0);
        assert_eq!(r.area(), 8.0);
        assert_eq!(r.perimeter(), 12.0);
        assert_eq!(
            r.bbox(),
            Some(BBox {
                x0: 1.0,
                y0: 2.0,
                x1: 5.0,
                y1: 4.0
            })
        );
        assert_eq!(r.bbox().unwrap().width(), 4.0);
        assert_eq!(r.bbox().unwrap().height(), 2.0);
        assert!(r.is_simple());
        assert!(r.validate().is_ok());
    }

    #[test]
    fn edges_report_length_and_direction() {
        let r = Polygon::rect(0.0, 0.0, 3.0, 4.0);
        let e = r.edges();
        assert_eq!(e.len(), 4);
        assert_eq!((e[0].length, e[0].dir_x, e[0].dir_y), (3.0, 1.0, 0.0));
        assert_eq!((e[1].length, e[1].dir_x, e[1].dir_y), (4.0, 0.0, 1.0));
        assert_eq!((e[2].length, e[2].dir_x, e[2].dir_y), (3.0, -1.0, 0.0));
        assert_eq!((e[3].length, e[3].dir_x, e[3].dir_y), (4.0, 0.0, -1.0));
        assert_eq!(e[3].a, p(0.0, 4.0));
        assert_eq!(e[3].b, p(0.0, 0.0));
        assert_eq!(e[0].angle(), 0.0);
        assert!((e[1].angle() - std::f64::consts::FRAC_PI_2).abs() < 1e-15);
        assert_eq!(e[1].segment(), Segment::new(p(3.0, 0.0), p(3.0, 4.0)));
        // 3-4-5 삼각형의 빗변
        let t = Polygon::from_xy(&[(0.0, 0.0), (3.0, 0.0), (0.0, 4.0)]);
        let e = t.edges();
        assert_eq!(e[1].length, 5.0);
        assert_eq!((e[1].dir_x, e[1].dir_y), (-0.6, 0.8));
        // 길이 0인 변
        let z = Polygon::from_xy(&[(1.0, 1.0), (1.0, 1.0)]);
        assert_eq!(
            (z.edges()[0].length, z.edges()[0].dir_x, z.edges()[0].dir_y),
            (0.0, 0.0, 0.0)
        );
        assert!(Polygon::from_xy(&[(1.0, 1.0)]).edges().is_empty());
    }

    #[test]
    fn simple_and_not_simple() {
        // 나비넥타이(가운데서 엇갈림)
        assert!(!Polygon::from_xy(&[(0.0, 0.0), (4.0, 4.0), (4.0, 0.0), (0.0, 4.0)]).is_simple());
        // 일직선 세 점
        assert!(!Polygon::from_xy(&[(0.0, 0.0), (1.0, 1.0), (2.0, 2.0)]).is_simple());
        // 되돌아가는 가시
        assert!(!Polygon::from_xy(&[(0.0, 0.0), (4.0, 0.0), (2.0, 0.0), (2.0, 3.0)]).is_simple());
        // 같은 점이 연달아
        assert!(!Polygon::from_xy(&[(0.0, 0.0), (4.0, 0.0), (4.0, 0.0), (2.0, 3.0)]).is_simple());
        // 한 꼭짓점을 두 번 지남(꼭짓점끼리 닿음)
        assert!(
            !Polygon::from_xy(&[
                (0.0, 0.0),
                (2.0, 2.0),
                (4.0, 0.0),
                (4.0, 4.0),
                (2.0, 2.0),
                (0.0, 4.0)
            ])
            .is_simple()
        );
        // 꼭짓점이 다른 변 가운데에 닿음
        assert!(
            !Polygon::from_xy(&[(0.0, 0.0), (4.0, 0.0), (4.0, 4.0), (2.0, 0.0), (0.0, 4.0)])
                .is_simple()
        );
        // 점 2개, NaN
        assert!(!Polygon::from_xy(&[(0.0, 0.0), (4.0, 0.0)]).is_simple());
        assert!(!Polygon::from_xy(&[(0.0, 0.0), (4.0, 0.0), (f64::NAN, 3.0)]).is_simple());
        // 멀쩡한 것들
        assert!(Polygon::from_xy(&[(0.0, 0.0), (4.0, 0.0), (2.0, 3.0)]).is_simple());
        assert!(
            Polygon::from_xy(&[(0.0, 0.0), (4.0, 0.0), (2.0, 3.0)])
                .reversed()
                .is_simple()
        );
        // ㄷ자(오목)
        let c = Polygon::from_xy(&[
            (0.0, 0.0),
            (6.0, 0.0),
            (6.0, 2.0),
            (2.0, 2.0),
            (2.0, 4.0),
            (6.0, 4.0),
            (6.0, 6.0),
            (0.0, 6.0),
        ]);
        assert!(c.is_simple());
        assert!(c.reversed().is_simple());
        // 변 위에 일직선으로 놓인 꼭짓점은 괜찮다.
        assert!(
            Polygon::from_xy(&[(0.0, 0.0), (2.0, 0.0), (4.0, 0.0), (4.0, 4.0), (0.0, 4.0)])
                .is_simple()
        );
    }

    #[test]
    fn contains_boundary_rule() {
        // 정수 직사각형 (1,1)-(4,3): 왼쪽·위쪽 경계는 안, 오른쪽·아래쪽 경계는 밖.
        let r = Polygon::rect(1.0, 1.0, 4.0, 3.0);
        assert!(r.contains(p(2.0, 2.0)));
        assert!(r.contains(p(1.0, 2.0)), "왼쪽 경계는 안");
        assert!(!r.contains(p(4.0, 2.0)), "오른쪽 경계는 밖");
        assert!(r.contains(p(2.0, 1.0)), "위쪽 경계는 안");
        assert!(!r.contains(p(2.0, 3.0)), "아래쪽 경계는 밖");
        assert!(r.contains(p(1.0, 1.0)), "왼쪽 위 모서리는 안");
        assert!(!r.contains(p(4.0, 1.0)), "오른쪽 위 모서리는 밖");
        assert!(!r.contains(p(1.0, 3.0)), "왼쪽 아래 모서리는 밖");
        assert!(!r.contains(p(4.0, 3.0)), "오른쪽 아래 모서리는 밖");
        assert!(!r.contains(p(0.999, 2.0)));
        assert!(!r.contains(p(2.0, 0.999)));
        // 도는 방향을 바꿔도 같다.
        let q = r.reversed();
        assert!(q.contains(p(1.0, 1.0)));
        assert!(!q.contains(p(4.0, 3.0)));
        // 유한하지 않은 점
        assert!(!r.contains(p(f64::NAN, 2.0)));
        assert!(!r.contains(p(2.0, f64::INFINITY)));
    }

    #[test]
    fn rasterize_half_integer_rect_keeps_left_top_centers() {
        // 꼭짓점이 화소 중심과 겹치는 직사각형 (0.5,0.5)-(2.5,2.5):
        // 중심 0.5와 1.5는 안(왼쪽·위쪽 경계 포함), 2.5는 밖(오른쪽·아래쪽 경계 제외) → 2x2 화소.
        let r = Polygon::rect(0.5, 0.5, 2.5, 2.5);
        let m = r.rasterize(4, 4).unwrap();
        #[rustfmt::skip]
        let want = vec![
            1, 1, 0, 0,
            1, 1, 0, 0,
            0, 0, 0, 0,
            0, 0, 0, 0,
        ];
        assert_eq!(m.data, want);
    }

    #[test]
    fn row_and_col_spans_on_rect() {
        let r = Polygon::rect(1.0, 2.0, 5.0, 4.0);
        assert_eq!(r.row_spans(3.0), vec![Span { lo: 1.0, hi: 5.0 }]);
        assert_eq!(
            r.row_spans(2.0),
            vec![Span { lo: 1.0, hi: 5.0 }],
            "맨 위 변에서는 구간이 나온다"
        );
        assert_eq!(r.row_spans(4.0), vec![], "맨 아래 변에서는 나오지 않는다");
        assert_eq!(r.row_spans(1.9), vec![]);
        assert_eq!(r.col_spans(3.0), vec![Span { lo: 2.0, hi: 4.0 }]);
        assert_eq!(r.col_spans(1.0), vec![Span { lo: 2.0, hi: 4.0 }]);
        assert_eq!(r.col_spans(5.0), vec![]);
        assert_eq!(r.row_spans(3.0)[0].length(), 4.0);
        assert_eq!(r.row_spans(f64::NAN), vec![]);
    }

    #[test]
    fn edit_helpers() {
        let mut r = Polygon::rect(0.0, 0.0, 4.0, 4.0);
        // 변 0(위쪽 변) 가운데에 꼭짓점을 넣는다.
        r.insert_vertex(1, p(2.0, 0.0)).unwrap();
        assert_eq!(r.len(), 5);
        assert_eq!(r.pts[1], p(2.0, 0.0));
        assert_eq!(r.area(), 16.0);
        // 그 점을 위로 끌면 넓이가 는다(밑변 4, 높이 1인 삼각형만큼).
        assert_eq!(r.move_vertex(1, p(2.0, -1.0)), Ok(p(2.0, 0.0)));
        assert_eq!(r.area(), 18.0);
        // 아래쪽 변을 지나도록 끌면 자기 교차가 생긴다: 미리 보기는 false, 시도는 되돌린다.
        assert_eq!(r.move_keeps_simple(1, p(2.0, 6.0)), Ok(false));
        assert_eq!(r.try_move_vertex(1, p(2.0, 6.0)), Ok(false));
        assert_eq!(r.pts[1], p(2.0, -1.0));
        assert_eq!(r.try_move_vertex(1, p(2.0, 1.0)), Ok(true));
        assert_eq!(r.pts[1], p(2.0, 1.0));
        // 지우기
        assert_eq!(r.remove_vertex(1), Ok(p(2.0, 1.0)));
        assert_eq!(r, Polygon::rect(0.0, 0.0, 4.0, 4.0));
        // 맨 뒤에 넣기
        r.insert_vertex(4, p(-1.0, 2.0)).unwrap();
        assert_eq!(r.pts[4], p(-1.0, 2.0));
        // 오류들
        assert_eq!(
            r.insert_vertex(9, p(0.0, 0.0)),
            Err(GeomError::IndexOutOfRange { index: 9, len: 5 })
        );
        assert_eq!(
            r.insert_vertex(0, p(f64::NAN, 0.0)),
            Err(GeomError::NonFinite)
        );
        assert_eq!(
            r.move_vertex(5, p(0.0, 0.0)),
            Err(GeomError::IndexOutOfRange { index: 5, len: 5 })
        );
        assert_eq!(
            r.move_vertex(0, p(0.0, f64::INFINITY)),
            Err(GeomError::NonFinite)
        );
        assert_eq!(
            r.remove_vertex(5),
            Err(GeomError::IndexOutOfRange { index: 5, len: 5 })
        );
        let mut t = Polygon::from_xy(&[(0.0, 0.0), (4.0, 0.0), (2.0, 3.0)]);
        assert_eq!(
            t.remove_vertex(0),
            Err(GeomError::TooFewPoints { needed: 4, got: 3 })
        );
        assert_eq!(t.len(), 3);
    }

    #[test]
    fn nearest_vertex_and_edge() {
        let r = Polygon::rect(0.0, 0.0, 4.0, 4.0);
        assert_eq!(r.nearest_vertex(p(3.5, 0.5)), Some((1, 0.5f64.sqrt())));
        assert_eq!(r.nearest_edge(p(2.0, -1.0)), Some((0, p(2.0, 0.0), 1.0)));
        assert_eq!(r.nearest_edge(p(5.0, 3.0)), Some((1, p(4.0, 3.0), 1.0)));
        assert_eq!(r.nearest_edge(p(-2.0, 1.0)), Some((3, p(0.0, 1.0), 2.0)));
        assert_eq!(Polygon::default().nearest_vertex(p(0.0, 0.0)), None);
        assert_eq!(
            Polygon::from_xy(&[(1.0, 1.0)]).nearest_edge(p(0.0, 0.0)),
            None
        );
    }

    #[test]
    fn translate_scale_clean() {
        let r = Polygon::rect(1.0, 2.0, 5.0, 4.0);
        assert_eq!(r.translate(10.0, -2.0), Polygon::rect(11.0, 0.0, 15.0, 2.0));
        assert_eq!(r.scale_xy(1.0, 2.0), Polygon::rect(1.0, 4.0, 5.0, 8.0));
        assert_eq!(r.scale_xy(1.0, 2.0).area(), 16.0);
        assert_eq!(r.scale_xy(-1.0, 1.0).signed_area(), -8.0);
        let dup = Polygon::from_xy(&[
            (0.0, 0.0),
            (0.0, 0.0),
            (4.0, 0.0),
            (4.0, 3.0),
            (4.0, 3.0),
            (0.0, 0.0),
        ]);
        assert_eq!(
            dup.cleaned(),
            Polygon::from_xy(&[(0.0, 0.0), (4.0, 0.0), (4.0, 3.0)])
        );
        assert_eq!(
            Polygon::from_xy(&[(1.0, 1.0), (1.0, 1.0)]).cleaned().len(),
            1
        );
    }
}
