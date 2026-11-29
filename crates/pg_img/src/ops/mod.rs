//! 영상 연산: 자르기·붙이기·뒤집기·박스 평균 축소·행/열 합, 적분 영상, 마스크 안 통계,
//! 마스크 연산, 외곽선 추적과 단순화.
//!
//! 공통 약속:
//! - 입력 영상의 크기가 0이면 [`OpError::Empty`], 자료 길이가 `w * h`와 다르면 [`OpError::Malformed`],
//!   두 영상의 크기가 다르면 [`OpError::SizeMismatch`]를 돌려준다. panic하지 않는다.
//! - 마스크는 0이 아닌 값을 모두 1로 읽고, 만들어 내는 마스크에는 0과 1만 쓴다.
//! - 모든 함수는 한 스레드에서 정해진 순서로 계산한다. 정수 영상의 통계는 정수 합으로 구하므로
//!   더하는 순서와 무관하게 정확하고, 실수 합은 행 우선 순서로 더한다.

mod basic;
mod integral;
mod mask;
mod outline;
mod stats;

pub use basic::{
    col_sums, col_sums_f32, crop, flip_horizontal, flip_vertical, paste, resize_box, row_sums,
    row_sums_f32,
};
pub use integral::{integral, integral_sq, rect_sum};
pub use mask::{
    Outside, largest_component, mask_and, mask_bbox, mask_count, mask_dilate, mask_erode, mask_not,
    mask_or, split_mask_by_line,
};
pub use outline::{simplify_polygon, simplify_polyline, trace_outline};
pub use stats::{
    Stats, histogram, histogram16, percentile, percentile_from_histogram, percentile16, stats,
    stats_f32, stats_from_histogram, stats16,
};

use crate::Image;
use crate::geom::GeomError;
use std::fmt;

/// 화소 좌표의 직사각형: 왼쪽 위 화소 `(x, y)`에서 폭 `w`, 높이 `h`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Rect {
    /// 왼쪽 끝 열.
    pub x: usize,
    /// 위쪽 끝 행.
    pub y: usize,
    /// 폭(화소 수).
    pub w: usize,
    /// 높이(화소 수).
    pub h: usize,
}

impl Rect {
    /// 왼쪽 위 화소와 크기로 만든다.
    pub const fn new(x: usize, y: usize, w: usize, h: usize) -> Rect {
        Rect { x, y, w, h }
    }

    /// 오른쪽 끝 다음 열(`x + w`). 넘치면 `None`.
    pub fn x1(&self) -> Option<usize> {
        self.x.checked_add(self.w)
    }

    /// 아래쪽 끝 다음 행(`y + h`). 넘치면 `None`.
    pub fn y1(&self) -> Option<usize> {
        self.y.checked_add(self.h)
    }
}

/// 영상 연산을 할 수 없는 이유.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum OpError {
    /// 영상(또는 요청한 영역)의 폭이나 높이가 0이다.
    Empty,
    /// 영상 자료의 길이가 `w * h`와 다르다.
    Malformed {
        /// 폭.
        w: usize,
        /// 높이.
        h: usize,
        /// 실제 자료 길이.
        len: usize,
    },
    /// 두 영상의 크기가 다르다. 각각 `(폭, 높이)`.
    SizeMismatch {
        /// 첫째 영상의 크기.
        a: (usize, usize),
        /// 둘째 영상의 크기.
        b: (usize, usize),
    },
    /// 요청한 영역이 영상 밖으로 나간다.
    OutOfBounds,
    /// 매개변수가 허용 범위를 벗어났다. 무엇이 틀렸는지 담는다.
    BadParam(&'static str),
    /// 결과가 너무 커서 만들 수 없다(크기 계산이 넘치거나 메모리가 모자란다).
    TooLarge,
    /// 마스크 안에 화소가 하나도 없어 값을 정할 수 없다.
    NoPixels,
    /// 실수 영상에 NaN이나 무한대가 있다.
    NonFinite,
    /// 기하 계산에서 난 오류.
    Geom(GeomError),
}

impl fmt::Display for OpError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            OpError::Empty => write!(f, "영상의 폭이나 높이가 0입니다."),
            OpError::Malformed { w, h, len } => {
                write!(
                    f,
                    "영상 자료의 길이({len})가 폭 x 높이({w} x {h})와 맞지 않습니다."
                )
            }
            OpError::SizeMismatch { a, b } => {
                write!(
                    f,
                    "두 영상의 크기가 다릅니다({} x {} 와 {} x {}).",
                    a.0, a.1, b.0, b.1
                )
            }
            OpError::OutOfBounds => write!(f, "요청한 영역이 영상 밖으로 나갑니다."),
            OpError::BadParam(why) => write!(f, "설정값이 허용 범위를 벗어났습니다: {why}"),
            OpError::TooLarge => write!(f, "영상 크기가 너무 큽니다."),
            OpError::NoPixels => write!(f, "선택한 영역에 화소가 하나도 없습니다."),
            OpError::NonFinite => write!(f, "영상에 숫자가 아닌 값(NaN·무한대)이 있습니다."),
            OpError::Geom(e) => write!(f, "{e}"),
        }
    }
}

impl std::error::Error for OpError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            OpError::Geom(e) => Some(e),
            _ => None,
        }
    }
}

impl From<GeomError> for OpError {
    fn from(e: GeomError) -> Self {
        OpError::Geom(e)
    }
}

/// 영상이 쓸 수 있는 상태인지 확인한다: 자료 길이가 `w * h`이고 크기가 0이 아니어야 한다.
pub(crate) fn check<T>(img: &Image<T>) -> Result<(), OpError> {
    let n = img.w.checked_mul(img.h).ok_or(OpError::TooLarge)?;
    if img.data.len() != n {
        return Err(OpError::Malformed {
            w: img.w,
            h: img.h,
            len: img.data.len(),
        });
    }
    if n == 0 {
        return Err(OpError::Empty);
    }
    Ok(())
}

/// 두 영상이 모두 쓸 수 있는 상태이고 크기가 같은지 확인한다.
pub(crate) fn check_pair<T, U>(a: &Image<T>, b: &Image<U>) -> Result<(), OpError> {
    check(a)?;
    check(b)?;
    if a.w != b.w || a.h != b.h {
        return Err(OpError::SizeMismatch {
            a: (a.w, a.h),
            b: (b.w, b.h),
        });
    }
    Ok(())
}

/// `value`로 채운 `w x h` 영상. 크기가 넘치거나 메모리가 모자라면 [`OpError::TooLarge`].
pub(crate) fn alloc<T: Copy>(w: usize, h: usize, value: T) -> Result<Image<T>, OpError> {
    let n = w.checked_mul(h).ok_or(OpError::TooLarge)?;
    let data = crate::util::try_vec(n, value).ok_or(OpError::TooLarge)?;
    Ok(Image { w, h, data })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Gray8;

    #[test]
    fn check_reports_each_problem() {
        let ok: Gray8 = Image::new(3, 2);
        assert_eq!(check(&ok), Ok(()));
        let empty: Gray8 = Image::new(0, 5);
        assert_eq!(check(&empty), Err(OpError::Empty));
        let bad = Gray8 {
            w: 3,
            h: 2,
            data: vec![0; 5],
        };
        assert_eq!(check(&bad), Err(OpError::Malformed { w: 3, h: 2, len: 5 }));
        let huge = Gray8 {
            w: usize::MAX,
            h: 2,
            data: vec![],
        };
        assert_eq!(check(&huge), Err(OpError::TooLarge));
        let other: Gray8 = Image::new(2, 3);
        assert_eq!(
            check_pair(&ok, &other),
            Err(OpError::SizeMismatch {
                a: (3, 2),
                b: (2, 3)
            })
        );
        assert_eq!(check_pair(&ok, &ok), Ok(()));
        assert_eq!(check_pair(&ok, &empty), Err(OpError::Empty));
    }

    #[test]
    fn alloc_refuses_impossible_sizes() {
        assert_eq!(alloc(2, 3, 7u8).map(|m| m.data), Ok(vec![7; 6]));
        assert_eq!(alloc(usize::MAX, 2, 0u8), Err(OpError::TooLarge));
        assert_eq!(alloc(usize::MAX, 1, 0u64), Err(OpError::TooLarge));
    }

    #[test]
    fn rect_and_error_text() {
        let r = Rect::new(2, 3, 4, 5);
        assert_eq!((r.x1(), r.y1()), (Some(6), Some(8)));
        assert_eq!(Rect::new(usize::MAX, 0, 1, 1).x1(), None);
        let all = [
            OpError::Empty,
            OpError::Malformed { w: 1, h: 2, len: 3 },
            OpError::SizeMismatch {
                a: (1, 2),
                b: (3, 4),
            },
            OpError::OutOfBounds,
            OpError::BadParam("p"),
            OpError::TooLarge,
            OpError::NoPixels,
            OpError::NonFinite,
            OpError::Geom(GeomError::NotSimple),
        ];
        for e in all {
            assert!(!e.to_string().is_empty());
        }
        assert_eq!(
            OpError::from(GeomError::ZeroSize),
            OpError::Geom(GeomError::ZeroSize)
        );
    }
}
