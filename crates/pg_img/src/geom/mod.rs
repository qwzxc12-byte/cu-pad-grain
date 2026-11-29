//! 기하: 점, 선, 선분, 다각형, 직선 맞춤.
//!
//! # 좌표 약속
//! 화소 `(x, y)`는 정사각형 `[x, x+1) x [y, y+1)`를 차지하고 중심은 `(x+0.5, y+0.5)`다.
//! `x`는 오른쪽으로, `y`는 **아래로** 커진다. 다각형 꼭짓점과 선의 계수는 이 연속 좌표계의 실수다.
//! 그래서 "위쪽"은 `y`가 작은 쪽이고, 넓이의 부호는 화면에서 시계 방향일 때 양수다.
//!
//! # 경계 위의 점
//! 화소가 반열린 정사각형인 것과 똑같이, 다각형도 **왼쪽·위쪽 경계는 안, 오른쪽·아래쪽 경계는 밖**으로 친다
//! (자세한 규칙은 [`Polygon::contains`]). [`Polygon::contains`], [`Polygon::rasterize`],
//! [`Polygon::pixel_runs`], [`Polygon::row_spans`]는 모두 같은 식으로 교점을 계산하므로 서로 어긋나지 않는다.
//!
//! # 결정성
//! 모든 계산은 한 스레드에서 꼭짓점 순서대로 한다. 같은 입력이면 비트까지 같은 결과가 나온다.
//! 삼각함수 같은 초월함수는 결과에 쓰지 않는다(방향각은 [`Edge::angle`]처럼 따로 부를 때만 계산한다).

mod fit;
mod line;
mod polygon;
mod split;

pub use fit::{FitAxis, LineFit, RobustFitOptions, fit_line, fit_line_robust};
pub use line::{LineY, SegHit, Segment};
pub use polygon::{BBox, Edge, Polygon, Run, Span};

use std::fmt;

/// 연속 좌표계의 점.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Pt {
    /// 가로 좌표(오른쪽이 양수).
    pub x: f64,
    /// 세로 좌표(아래쪽이 양수).
    pub y: f64,
}

impl Pt {
    /// 좌표로 점을 만든다.
    pub const fn new(x: f64, y: f64) -> Pt {
        Pt { x, y }
    }

    /// 화소 `(x, y)`의 중심 `(x+0.5, y+0.5)`.
    pub fn pixel_center(x: usize, y: usize) -> Pt {
        Pt {
            x: x as f64 + 0.5,
            y: y as f64 + 0.5,
        }
    }

    /// 두 좌표가 모두 유한한 수인지(NaN·무한대가 아닌지).
    pub fn is_finite(self) -> bool {
        self.x.is_finite() && self.y.is_finite()
    }

    /// 다른 점까지의 거리. 차이를 제곱해 더하므로 좌표 차이가 1e150을 넘으면 무한대가 될 수 있다.
    pub fn dist(self, other: Pt) -> f64 {
        let dx = self.x - other.x;
        let dy = self.y - other.y;
        (dx * dx + dy * dy).sqrt()
    }
}

/// 기하 계산을 할 수 없는 이유.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum GeomError {
    /// 점이 모자란다.
    TooFewPoints {
        /// 필요한 최소 개수.
        needed: usize,
        /// 실제 개수.
        got: usize,
    },
    /// 좌표나 계수에 NaN·무한대가 있거나, 계산하다가 넘쳤다.
    NonFinite,
    /// 다각형이 자기 자신과 만난다(단순 다각형이 아니다).
    NotSimple,
    /// 꼭짓점 번호가 범위를 벗어났다.
    IndexOutOfRange {
        /// 요청한 번호.
        index: usize,
        /// 꼭짓점 수.
        len: usize,
    },
    /// 만들 영상의 폭이나 높이가 0이다.
    ZeroSize,
    /// 만들 영상이 너무 크다.
    TooLarge,
    /// 영상 버퍼의 길이가 `w * h`와 다르다.
    Malformed,
    /// 매개변수가 허용 범위를 벗어났다. 무엇이 틀렸는지 담는다.
    BadParam(&'static str),
    /// 답을 정할 수 없는 입력이다. 이유를 담는다.
    Degenerate(&'static str),
    /// 내부 오류(일어나지 않아야 하는 상태).
    Internal(&'static str),
}

impl fmt::Display for GeomError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            GeomError::TooFewPoints { needed, got } => {
                write!(f, "점이 모자랍니다(필요 {needed}개, 실제 {got}개).")
            }
            GeomError::NonFinite => {
                write!(
                    f,
                    "좌표에 숫자가 아닌 값(NaN·무한대)이 있거나 계산 중에 값이 넘쳤습니다."
                )
            }
            GeomError::NotSimple => {
                write!(
                    f,
                    "윤곽선이 자기 자신과 만납니다. 꼭짓점을 옮겨 선이 겹치지 않게 해 주세요."
                )
            }
            GeomError::IndexOutOfRange { index, len } => {
                write!(
                    f,
                    "꼭짓점 번호가 범위를 벗어났습니다(번호 {index}, 꼭짓점 {len}개)."
                )
            }
            GeomError::ZeroSize => write!(f, "영상의 폭이나 높이가 0입니다."),
            GeomError::TooLarge => write!(f, "영상 크기가 너무 큽니다."),
            GeomError::Malformed => write!(f, "영상 자료의 길이가 폭 x 높이와 맞지 않습니다."),
            GeomError::BadParam(why) => write!(f, "설정값이 허용 범위를 벗어났습니다: {why}"),
            GeomError::Degenerate(why) => write!(f, "계산할 수 없는 입력입니다: {why}"),
            GeomError::Internal(why) => write!(f, "내부 오류입니다: {why}"),
        }
    }
}

impl std::error::Error for GeomError {}

/// 세 점의 방향(외적). 화면에서 `a → b → c`가 시계 방향으로 돌면 양수, 일직선이면 0.
#[inline]
pub(crate) fn orient(a: Pt, b: Pt, c: Pt) -> f64 {
    (b.x - a.x) * (c.y - a.y) - (b.y - a.y) * (c.x - a.x)
}

/// 부호(-1, 0, 1). NaN은 0으로 친다.
#[inline]
pub(crate) fn sign(v: f64) -> i8 {
    if v > 0.0 {
        1
    } else if v < 0.0 {
        -1
    } else {
        0
    }
}

/// `p`가 `a`, `b`를 모서리로 하는 축에 나란한 상자 안(경계 포함)에 있는지.
#[inline]
pub(crate) fn in_box(a: Pt, b: Pt, p: Pt) -> bool {
    p.x >= a.x.min(b.x) && p.x <= a.x.max(b.x) && p.y >= a.y.min(b.y) && p.y <= a.y.max(b.y)
}

/// 닫힌 두 선분 `a-b`, `c-d`가 한 점이라도 함께 갖는지(끝점이 닿는 것, 겹치는 것 포함).
pub(crate) fn segments_touch(a: Pt, b: Pt, c: Pt, d: Pt) -> bool {
    let o1 = sign(orient(a, b, c));
    let o2 = sign(orient(a, b, d));
    let o3 = sign(orient(c, d, a));
    let o4 = sign(orient(c, d, b));
    if o1 * o2 < 0 && o3 * o4 < 0 {
        return true;
    }
    (o1 == 0 && in_box(a, b, c))
        || (o2 == 0 && in_box(a, b, d))
        || (o3 == 0 && in_box(c, d, a))
        || (o4 == 0 && in_box(c, d, b))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn point_basics() {
        let p = Pt::new(3.0, 4.0);
        assert_eq!(p.dist(Pt::new(0.0, 0.0)), 5.0);
        assert_eq!(Pt::pixel_center(2, 7), Pt::new(2.5, 7.5));
        assert!(p.is_finite());
        assert!(!Pt::new(f64::NAN, 0.0).is_finite());
        assert!(!Pt::new(0.0, f64::INFINITY).is_finite());
    }

    #[test]
    fn orientation_sign_follows_screen_clockwise() {
        // 오른쪽으로 갔다가 아래로 꺾으면 화면에서 시계 방향이다.
        let (a, b, c) = (Pt::new(0.0, 0.0), Pt::new(1.0, 0.0), Pt::new(1.0, 1.0));
        assert!(orient(a, b, c) > 0.0);
        assert!(orient(c, b, a) < 0.0);
        assert_eq!(orient(a, b, Pt::new(2.0, 0.0)), 0.0);
    }

    #[test]
    fn segments_touch_cases() {
        let p = Pt::new;
        // 가운데서 엇갈림
        assert!(segments_touch(
            p(0.0, 0.0),
            p(2.0, 2.0),
            p(0.0, 2.0),
            p(2.0, 0.0)
        ));
        // 떨어져 있음
        assert!(!segments_touch(
            p(0.0, 0.0),
            p(1.0, 0.0),
            p(0.0, 1.0),
            p(1.0, 1.0)
        ));
        // 끝점이 닿음
        assert!(segments_touch(
            p(0.0, 0.0),
            p(1.0, 0.0),
            p(1.0, 0.0),
            p(1.0, 5.0)
        ));
        // 끝점이 다른 선분 가운데에 닿음(T자)
        assert!(segments_touch(
            p(0.0, 0.0),
            p(4.0, 0.0),
            p(2.0, 0.0),
            p(2.0, 3.0)
        ));
        // 한 줄에 있고 겹침
        assert!(segments_touch(
            p(0.0, 0.0),
            p(3.0, 0.0),
            p(2.0, 0.0),
            p(5.0, 0.0)
        ));
        // 한 줄에 있지만 떨어짐
        assert!(!segments_touch(
            p(0.0, 0.0),
            p(1.0, 0.0),
            p(2.0, 0.0),
            p(3.0, 0.0)
        ));
        // 선은 만나지만 선분 밖
        assert!(!segments_touch(
            p(0.0, 0.0),
            p(1.0, 1.0),
            p(3.0, 0.0),
            p(2.0, 1.5)
        ));
    }

    #[test]
    fn error_messages_are_korean_sentences() {
        let all = [
            GeomError::TooFewPoints { needed: 3, got: 2 },
            GeomError::NonFinite,
            GeomError::NotSimple,
            GeomError::IndexOutOfRange { index: 9, len: 4 },
            GeomError::ZeroSize,
            GeomError::TooLarge,
            GeomError::Malformed,
            GeomError::BadParam("k"),
            GeomError::Degenerate("x"),
            GeomError::Internal("y"),
        ];
        for e in all {
            let s = e.to_string();
            assert!(s.ends_with('.') || s.contains(": "), "{s}");
            assert!(!s.is_empty());
        }
    }
}
