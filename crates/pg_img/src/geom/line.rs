//! 선과 선분: 거의 가로인 선([`LineY`]), 선분([`Segment`]), 거리와 교차.

use super::{Pt, in_box, orient, sign};

/// `y = y0 + slope * x` 꼴의 선. 거의 가로인 선(접합선)에 쓴다.
///
/// 세로선은 이 꼴로 나타낼 수 없다. 옆벽처럼 거의 세로인 선은 [`super::FitAxis::XofY`]로 맞춘다.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct LineY {
    /// `x = 0`에서의 `y`.
    pub y0: f64,
    /// 기울기(`x`가 1 늘 때 `y`가 느는 양). 양수면 오른쪽으로 갈수록 화면 아래로 내려간다.
    pub slope: f64,
}

impl LineY {
    /// 계수로 선을 만든다.
    pub const fn new(y0: f64, slope: f64) -> LineY {
        LineY { y0, slope }
    }

    /// 높이 `y`의 가로선.
    pub const fn horizontal(y: f64) -> LineY {
        LineY { y0: y, slope: 0.0 }
    }

    /// 두 점을 지나는 선. 두 점의 `x`가 같거나(세로선) 좌표가 유한하지 않으면 `None`.
    pub fn through(a: Pt, b: Pt) -> Option<LineY> {
        if !a.is_finite() || !b.is_finite() || a.x == b.x {
            return None;
        }
        let slope = (b.y - a.y) / (b.x - a.x);
        let line = LineY {
            y0: a.y - slope * a.x,
            slope,
        };
        if line.is_finite() { Some(line) } else { None }
    }

    /// 두 계수가 모두 유한한 수인지.
    pub fn is_finite(&self) -> bool {
        self.y0.is_finite() && self.slope.is_finite()
    }

    /// `x`에서 선의 `y`.
    #[inline]
    pub fn y_at(&self, x: f64) -> f64 {
        self.y0 + self.slope * x
    }

    /// 점이 선에서 세로로 얼마나 떨어졌는지(`p.y - y_at(p.x)`). **양수면 선 아래쪽**(y가 큰 쪽), 음수면 위쪽.
    #[inline]
    pub fn offset(&self, p: Pt) -> f64 {
        p.y - self.y_at(p.x)
    }

    /// 점과 선 사이의 부호 있는 수직 거리. **양수면 선 아래쪽**, 음수면 위쪽이다.
    pub fn signed_distance(&self, p: Pt) -> f64 {
        self.offset(p) / (1.0 + self.slope * self.slope).sqrt()
    }

    /// 점이 선보다 위쪽(y가 작은 쪽)에 있는지. 선 위의 점은 위쪽이 아니다.
    #[inline]
    pub fn is_above(&self, p: Pt) -> bool {
        self.offset(p) < 0.0
    }

    /// `x0`에서 `x1`까지의 선분.
    pub fn segment(&self, x0: f64, x1: f64) -> Segment {
        Segment {
            a: Pt::new(x0, self.y_at(x0)),
            b: Pt::new(x1, self.y_at(x1)),
        }
    }

    /// 좌표를 `(dx, dy)`만큼 옮긴 뒤의 같은 선.
    pub fn translate(&self, dx: f64, dy: f64) -> LineY {
        LineY {
            y0: self.y0 + dy - self.slope * dx,
            slope: self.slope,
        }
    }

    /// 좌표를 `x' = sx * x`, `y' = sy * y`로 늘인 뒤의 같은 선. `sx`가 0이거나 결과가 유한하지 않으면 `None`.
    ///
    /// CASE 2처럼 세로만 늘일 때는 `scale_xy(1.0, k)`로 쓴다.
    pub fn scale_xy(&self, sx: f64, sy: f64) -> Option<LineY> {
        if sx == 0.0 {
            return None;
        }
        let line = LineY {
            y0: self.y0 * sy,
            slope: self.slope * sy / sx,
        };
        if line.is_finite() { Some(line) } else { None }
    }

    /// 선이 가로축과 이루는 각(라디안). 양수면 오른쪽으로 갈수록 화면 아래로 내려간다.
    /// 표준 라이브러리의 `atan`을 쓰므로 표시용으로만 쓰고, 다른 계산의 입력으로 쓰지 않는다.
    pub fn angle(&self) -> f64 {
        self.slope.atan()
    }
}

/// 두 점을 잇는 선분.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Segment {
    /// 시작점.
    pub a: Pt,
    /// 끝점.
    pub b: Pt,
}

/// 두 선분이 만나는 모양.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum SegHit {
    /// 만나지 않는다.
    None,
    /// 한 점에서 만난다(엇갈리거나 끝점이 닿는다).
    Point(Pt),
    /// 한 줄 위에서 겹친다. 겹친 구간을 담는다.
    Overlap(Segment),
}

impl Segment {
    /// 두 점으로 선분을 만든다.
    pub const fn new(a: Pt, b: Pt) -> Segment {
        Segment { a, b }
    }

    /// 두 끝점의 좌표가 모두 유한한지.
    pub fn is_finite(&self) -> bool {
        self.a.is_finite() && self.b.is_finite()
    }

    /// 길이.
    pub fn length(&self) -> f64 {
        self.a.dist(self.b)
    }

    /// 가운데 점.
    pub fn midpoint(&self) -> Pt {
        Pt::new(
            self.a.x + (self.b.x - self.a.x) / 2.0,
            self.a.y + (self.b.y - self.a.y) / 2.0,
        )
    }

    /// `a + t * (b - a)`. `t`가 0이면 `a`, 1이면 `b` 근처다.
    pub fn point_at(&self, t: f64) -> Pt {
        Pt::new(
            self.a.x + t * (self.b.x - self.a.x),
            self.a.y + t * (self.b.y - self.a.y),
        )
    }

    /// 점에서 이 선분을 **늘인 직선**까지의 부호 있는 거리.
    ///
    /// `a`에서 `b`를 바라볼 때 화면에서 오른쪽에 있는 점이 양수다. 곧 왼쪽에서 오른쪽으로 가는
    /// 가로 선분이면 **아래쪽이 양수**여서 [`LineY::signed_distance`]와 부호가 같다.
    /// 선분의 길이가 0이거나 값이 유한하지 않으면 `None`.
    pub fn signed_distance_to_line(&self, p: Pt) -> Option<f64> {
        let len = self.length();
        if len.is_nan() || len <= 0.0 || !len.is_finite() || !p.is_finite() {
            return None;
        }
        let d = orient(self.a, self.b, p) / len;
        if d.is_finite() { Some(d) } else { None }
    }

    /// 선분 위에서 점 `p`에 가장 가까운 점(끝점 포함).
    pub fn closest_point(&self, p: Pt) -> Pt {
        let dx = self.b.x - self.a.x;
        let dy = self.b.y - self.a.y;
        let len2 = dx * dx + dy * dy;
        if len2.is_nan() || len2 <= 0.0 {
            return self.a;
        }
        let t = ((p.x - self.a.x) * dx + (p.y - self.a.y) * dy) / len2;
        if t.is_nan() || t <= 0.0 {
            self.a
        } else if t >= 1.0 {
            self.b
        } else {
            Pt::new(self.a.x + t * dx, self.a.y + t * dy)
        }
    }

    /// 점에서 선분까지의 거리(끝점 포함, 항상 0 이상).
    pub fn distance(&self, p: Pt) -> f64 {
        self.closest_point(p).dist(p)
    }

    /// 두 선분이 한 점이라도 함께 갖는지(끝점이 닿는 것과 겹치는 것 포함). 유한하지 않은 좌표가 있으면 `false`.
    pub fn intersects(&self, other: &Segment) -> bool {
        self.is_finite()
            && other.is_finite()
            && super::segments_touch(self.a, self.b, other.a, other.b)
    }

    /// 두 선분이 만나는 곳을 구한다.
    ///
    /// - 엇갈리면 교점을, 끝점이 닿으면 그 끝점을 [`SegHit::Point`]로 돌려준다.
    /// - 한 줄 위에서 겹치면 겹친 구간을 [`SegHit::Overlap`]으로 돌려준다(한 점만 겹치면 `Point`).
    /// - 유한하지 않은 좌표가 있으면 [`SegHit::None`].
    ///
    /// 방향 판정은 `f64` 외적의 부호로 한다. 좌표가 절댓값 2^25보다 작은 정수면 판정이 정확하다.
    pub fn intersect(&self, other: &Segment) -> SegHit {
        if !self.is_finite() || !other.is_finite() {
            return SegHit::None;
        }
        let (a, b, c, d) = (self.a, self.b, other.a, other.b);
        let d1 = orient(a, b, c);
        let d2 = orient(a, b, d);
        let (o1, o2) = (sign(d1), sign(d2));
        let o3 = sign(orient(c, d, a));
        let o4 = sign(orient(c, d, b));
        if o1 * o2 < 0 && o3 * o4 < 0 {
            // c와 d가 직선 a-b의 서로 다른 쪽에 있다. c에서 d로 가며 d1 : -d2로 나눈 점이 교점이다.
            let u = d1 / (d1 - d2);
            let x = (c.x + u * (d.x - c.x)).max(c.x.min(d.x)).min(c.x.max(d.x));
            let y = (c.y + u * (d.y - c.y)).max(c.y.min(d.y)).min(c.y.max(d.y));
            return SegHit::Point(Pt::new(x, y));
        }
        if o1 == 0 && o2 == 0 && o3 == 0 && o4 == 0 {
            return collinear_overlap(a, b, c, d);
        }
        if o1 == 0 && in_box(a, b, c) {
            return SegHit::Point(c);
        }
        if o2 == 0 && in_box(a, b, d) {
            return SegHit::Point(d);
        }
        if o3 == 0 && in_box(c, d, a) {
            return SegHit::Point(a);
        }
        if o4 == 0 && in_box(c, d, b) {
            return SegHit::Point(b);
        }
        SegHit::None
    }

    /// 선분이 [`LineY`]와 만나는 점. 만나지 않으면 `None`.
    ///
    /// 선분이 선 위에 통째로 놓이면 시작점 `a`를 돌려준다. 돌려주는 점의 `y`는 `line.y_at(x)`로 맞춘다.
    pub fn cross_line_y(&self, line: &LineY) -> Option<Pt> {
        if !self.is_finite() || !line.is_finite() {
            return None;
        }
        let sa = line.offset(self.a);
        let sb = line.offset(self.b);
        if !sa.is_finite() || !sb.is_finite() {
            return None;
        }
        if sa == 0.0 {
            return Some(self.a);
        }
        if sb == 0.0 {
            return Some(self.b);
        }
        if (sa < 0.0) == (sb < 0.0) {
            return None;
        }
        let t = sa / (sa - sb);
        let (lo, hi) = (self.a.x.min(self.b.x), self.a.x.max(self.b.x));
        let x = (self.a.x + t * (self.b.x - self.a.x)).max(lo).min(hi);
        Some(Pt::new(x, line.y_at(x)))
    }
}

/// 한 줄 위에 있는 두 선분의 겹친 부분.
fn collinear_overlap(a: Pt, b: Pt, c: Pt, d: Pt) -> SegHit {
    // 더 길게 뻗은 축을 따라 줄을 세운다.
    let span_x = (b.x - a.x).abs() + (d.x - c.x).abs();
    let span_y = (b.y - a.y).abs() + (d.y - c.y).abs();
    let key = |p: Pt| if span_x >= span_y { p.x } else { p.y };
    let order = |p: Pt, q: Pt| if key(p) <= key(q) { (p, q) } else { (q, p) };
    let (a_lo, a_hi) = order(a, b);
    let (c_lo, c_hi) = order(c, d);
    let lo = if key(a_lo) >= key(c_lo) { a_lo } else { c_lo };
    let hi = if key(a_hi) <= key(c_hi) { a_hi } else { c_hi };
    if key(lo) > key(hi) {
        return SegHit::None;
    }
    if key(lo) == key(hi) {
        // 두 선분이 모두 한 점으로 줄어든 경우에는 같은 점일 때만 만난다.
        if span_x == 0.0 && span_y == 0.0 && a != c {
            return SegHit::None;
        }
        return SegHit::Point(lo);
    }
    SegHit::Overlap(Segment { a: lo, b: hi })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn p(x: f64, y: f64) -> Pt {
        Pt::new(x, y)
    }

    #[test]
    fn line_y_basics() {
        let l = LineY::new(10.0, 0.5);
        assert_eq!(l.y_at(4.0), 12.0);
        assert_eq!(l.offset(p(4.0, 15.0)), 3.0);
        assert!(l.is_above(p(4.0, 11.0)));
        assert!(!l.is_above(p(4.0, 12.0)));
        assert!(!l.is_above(p(4.0, 13.0)));
        // 수직 거리 = 세로 차이 / sqrt(1 + 기울기^2)
        let d = l.signed_distance(p(4.0, 15.0));
        assert!((d - 3.0 / 1.25f64.sqrt()).abs() < 1e-15);
        assert!(l.signed_distance(p(4.0, 0.0)) < 0.0);

        let h = LineY::horizontal(7.0);
        assert_eq!(h.signed_distance(p(100.0, 9.5)), 2.5);
        assert_eq!(h.signed_distance(p(-3.0, 4.0)), -3.0);
        assert_eq!(h.segment(1.0, 5.0), Segment::new(p(1.0, 7.0), p(5.0, 7.0)));
    }

    #[test]
    fn line_y_through_and_transforms() {
        let l = LineY::through(p(2.0, 5.0), p(6.0, 7.0)).unwrap();
        assert_eq!(l, LineY::new(4.0, 0.5));
        assert_eq!(LineY::through(p(2.0, 5.0), p(2.0, 7.0)), None);
        assert_eq!(LineY::through(p(f64::NAN, 5.0), p(2.0, 7.0)), None);

        // 옮긴 선은 옮긴 점을 지난다.
        let t = l.translate(10.0, -3.0);
        assert_eq!(t.y_at(12.0), 5.0 - 3.0);
        assert_eq!(t.y_at(16.0), 7.0 - 3.0);

        // 세로만 2배로 늘이면 절편과 기울기가 모두 2배.
        assert_eq!(l.scale_xy(1.0, 2.0), Some(LineY::new(8.0, 1.0)));
        // 가로만 2배로 늘이면 기울기가 절반.
        assert_eq!(l.scale_xy(2.0, 1.0), Some(LineY::new(4.0, 0.25)));
        assert_eq!(l.scale_xy(0.0, 1.0), None);
        assert_eq!(l.scale_xy(1e-320, 1e300), None);
        assert!((LineY::new(0.0, 1.0).angle() - std::f64::consts::FRAC_PI_4).abs() < 1e-15);
    }

    #[test]
    fn segment_distances() {
        let s = Segment::new(p(0.0, 0.0), p(10.0, 0.0));
        assert_eq!(s.length(), 10.0);
        assert_eq!(s.midpoint(), p(5.0, 0.0));
        assert_eq!(s.point_at(0.25), p(2.5, 0.0));
        // 왼쪽에서 오른쪽으로 가는 가로 선분: 아래쪽(y가 큰 쪽)이 양수.
        assert_eq!(s.signed_distance_to_line(p(3.0, 2.0)), Some(2.0));
        assert_eq!(s.signed_distance_to_line(p(3.0, -2.0)), Some(-2.0));
        // 직선까지의 거리는 선분 밖에서도 잰다.
        assert_eq!(s.signed_distance_to_line(p(30.0, 4.0)), Some(4.0));
        // 선분까지의 거리는 끝점에서 막힌다.
        assert_eq!(s.distance(p(13.0, 4.0)), 5.0);
        assert_eq!(s.distance(p(-3.0, -4.0)), 5.0);
        assert_eq!(s.distance(p(4.0, -4.0)), 4.0);
        assert_eq!(s.closest_point(p(4.0, -4.0)), p(4.0, 0.0));

        // 아래로 내려가는 세로 선분: 바라보는 방향의 오른쪽은 화면 왼쪽(x가 작은 쪽).
        let v = Segment::new(p(5.0, 0.0), p(5.0, 10.0));
        assert_eq!(v.signed_distance_to_line(p(2.0, 3.0)), Some(3.0));
        assert_eq!(v.signed_distance_to_line(p(9.0, 3.0)), Some(-4.0));

        // 길이 0
        let z = Segment::new(p(1.0, 1.0), p(1.0, 1.0));
        assert_eq!(z.signed_distance_to_line(p(2.0, 2.0)), None);
        assert_eq!(z.distance(p(4.0, 5.0)), 5.0);
    }

    #[test]
    fn segment_intersections() {
        let s = Segment::new(p(0.0, 0.0), p(4.0, 4.0));
        assert_eq!(
            s.intersect(&Segment::new(p(0.0, 4.0), p(4.0, 0.0))),
            SegHit::Point(p(2.0, 2.0))
        );
        assert_eq!(
            s.intersect(&Segment::new(p(0.0, 1.0), p(3.0, 4.0))),
            SegHit::None
        );
        // 끝점이 닿음
        assert_eq!(
            s.intersect(&Segment::new(p(4.0, 4.0), p(9.0, 4.0))),
            SegHit::Point(p(4.0, 4.0))
        );
        // T자
        assert_eq!(
            s.intersect(&Segment::new(p(1.0, 1.0), p(1.0, -5.0))),
            SegHit::Point(p(1.0, 1.0))
        );
        // 한 줄에서 겹침
        assert_eq!(
            s.intersect(&Segment::new(p(3.0, 3.0), p(6.0, 6.0))),
            SegHit::Overlap(Segment::new(p(3.0, 3.0), p(4.0, 4.0)))
        );
        // 한 줄에서 한 점만 닿음
        assert_eq!(
            s.intersect(&Segment::new(p(6.0, 6.0), p(4.0, 4.0))),
            SegHit::Point(p(4.0, 4.0))
        );
        // 한 줄에서 떨어짐
        assert_eq!(
            s.intersect(&Segment::new(p(5.0, 5.0), p(6.0, 6.0))),
            SegHit::None
        );
        // 세로로 겹침
        let v = Segment::new(p(2.0, 0.0), p(2.0, 10.0));
        assert_eq!(
            v.intersect(&Segment::new(p(2.0, 12.0), p(2.0, 7.0))),
            SegHit::Overlap(Segment::new(p(2.0, 7.0), p(2.0, 10.0)))
        );
        // 점과 점
        let z = Segment::new(p(1.0, 1.0), p(1.0, 1.0));
        assert_eq!(z.intersect(&z), SegHit::Point(p(1.0, 1.0)));
        assert_eq!(
            z.intersect(&Segment::new(p(2.0, 1.0), p(2.0, 1.0))),
            SegHit::None
        );
        // NaN
        let bad = Segment::new(p(f64::NAN, 0.0), p(1.0, 1.0));
        assert_eq!(s.intersect(&bad), SegHit::None);
        assert!(!s.intersects(&bad));
        assert!(s.intersects(&Segment::new(p(0.0, 4.0), p(4.0, 0.0))));
    }

    #[test]
    fn segment_crosses_line_y() {
        let l = LineY::new(5.0, 0.5);
        // (2,0)→(2,10): x=2에서 선의 y는 6
        let v = Segment::new(p(2.0, 0.0), p(2.0, 10.0));
        assert_eq!(v.cross_line_y(&l), Some(p(2.0, 6.0)));
        // 선 위쪽에만 있는 선분
        assert_eq!(
            Segment::new(p(0.0, 0.0), p(4.0, 1.0)).cross_line_y(&l),
            None
        );
        // 끝점이 선 위
        assert_eq!(
            Segment::new(p(4.0, 7.0), p(4.0, 0.0)).cross_line_y(&l),
            Some(p(4.0, 7.0))
        );
        // 비스듬한 선분: (0,0)→(10,20), y=2x 와 y=5+0.5x 의 교점은 x=10/3
        let s = Segment::new(p(0.0, 0.0), p(10.0, 20.0));
        let hit = s.cross_line_y(&l).unwrap();
        assert!((hit.x - 10.0 / 3.0).abs() < 1e-12);
        assert_eq!(hit.y, l.y_at(hit.x));
        assert_eq!(s.cross_line_y(&LineY::new(f64::NAN, 0.0)), None);
    }
}
