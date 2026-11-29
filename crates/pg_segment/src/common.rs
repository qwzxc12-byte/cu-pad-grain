//! 공통 부품: 오류 타입, 연결성, 입력 검사.

use pg_img::Image;
use std::fmt;

/// 이 crate가 받는 영상의 한 변 최대 화소 수.
///
/// 이 한도 안에서는 화소 수(`w * h <= 2^30`)와 제곱 거리(`w^2 + h^2 <= 2^31`)가 모두 `u32`에
/// 들어가므로, 안쪽 계산에서 넘침을 따로 검사하지 않아도 된다. 한도를 넘는 영상은 오류로 돌려준다.
pub const MAX_SIDE: usize = 32_768;

/// 화소 이웃 관계.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Connectivity {
    /// 변을 맞댄 4이웃.
    Four,
    /// 변이나 꼭짓점을 맞댄 8이웃.
    Eight,
}

/// 4이웃 오프셋 `(dx, dy)`: 위, 왼쪽, 오른쪽, 아래(래스터 순서).
const OFFSETS4: [(i32, i32); 4] = [(0, -1), (-1, 0), (1, 0), (0, 1)];
/// 8이웃 오프셋: 4이웃 다음에 대각선(왼쪽 위, 오른쪽 위, 왼쪽 아래, 오른쪽 아래).
const OFFSETS8: [(i32, i32); 8] = [
    (0, -1),
    (-1, 0),
    (1, 0),
    (0, 1),
    (-1, -1),
    (1, -1),
    (-1, 1),
    (1, 1),
];

impl Connectivity {
    /// 이웃을 살피는 고정 순서. 결과가 이 순서에 기대는 곳(watershed의 동률 처리)이 있으므로 바꾸지 않는다.
    /// 4이웃은 위·왼쪽·오른쪽·아래, 8이웃은 그 뒤에 대각선 넷(왼쪽 위, 오른쪽 위, 왼쪽 아래, 오른쪽 아래)이다.
    pub(crate) fn offsets(self) -> &'static [(i32, i32)] {
        match self {
            Connectivity::Four => &OFFSETS4,
            Connectivity::Eight => &OFFSETS8,
        }
    }
}

/// 영역 나누기 부품이 돌려주는 오류.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SegmentError {
    /// 폭이나 높이가 0이다.
    Empty { what: &'static str },
    /// 한 변이 [`MAX_SIDE`]를 넘는다.
    TooLarge {
        what: &'static str,
        w: usize,
        h: usize,
    },
    /// `data.len()`이 `w * h`와 다르다.
    BadBuffer {
        what: &'static str,
        expected: usize,
        actual: usize,
    },
    /// 함께 준 두 영상의 크기가 다르다.
    SizeMismatch {
        what: &'static str,
        expected: (usize, usize),
        actual: (usize, usize),
    },
    /// 매개변수가 허용 범위를 벗어났다.
    BadParam {
        name: &'static str,
        reason: &'static str,
    },
    /// 실수 영상에 NaN이나 무한대가 들어 있다.
    NonFinite {
        what: &'static str,
        x: usize,
        y: usize,
    },
    /// 번호 지도의 번호가 화소 수보다 크다(1부터 빈틈없이 매긴 번호가 아니다).
    LabelOutOfRange {
        what: &'static str,
        label: u32,
        max: u32,
    },
}

impl fmt::Display for SegmentError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            SegmentError::Empty { what } => write!(f, "{what}: 폭이나 높이가 0입니다."),
            SegmentError::TooLarge { what, w, h } => write!(
                f,
                "{what}: 영상이 너무 큽니다({w}x{h}). 한 변은 {MAX_SIDE} 화소까지 받습니다."
            ),
            SegmentError::BadBuffer {
                what,
                expected,
                actual,
            } => write!(
                f,
                "{what}: 화소 수가 폭x높이와 맞지 않습니다(기대 {expected}, 실제 {actual})."
            ),
            SegmentError::SizeMismatch {
                what,
                expected,
                actual,
            } => write!(
                f,
                "{what}: 영상 크기가 서로 다릅니다(기대 {}x{}, 실제 {}x{}).",
                expected.0, expected.1, actual.0, actual.1
            ),
            SegmentError::BadParam { name, reason } => {
                write!(f, "설정값 {name}이(가) 범위를 벗어났습니다: {reason}")
            }
            SegmentError::NonFinite { what, x, y } => {
                write!(f, "{what}: ({x}, {y}) 화소 값이 유한한 수가 아닙니다.")
            }
            SegmentError::LabelOutOfRange { what, label, max } => write!(
                f,
                "{what}: 번호 {label}이(가) 허용 범위(1~{max})를 벗어났습니다. 번호는 1부터 빈틈없이 매겨야 합니다."
            ),
        }
    }
}

impl std::error::Error for SegmentError {}

/// 영상의 크기와 버퍼 길이를 검사하고 화소 수를 돌려준다.
pub(crate) fn check_image<T>(img: &Image<T>, what: &'static str) -> Result<usize, SegmentError> {
    if img.w == 0 || img.h == 0 {
        return Err(SegmentError::Empty { what });
    }
    if img.w > MAX_SIDE || img.h > MAX_SIDE {
        return Err(SegmentError::TooLarge {
            what,
            w: img.w,
            h: img.h,
        });
    }
    let n = img.w * img.h;
    if img.data.len() != n {
        return Err(SegmentError::BadBuffer {
            what,
            expected: n,
            actual: img.data.len(),
        });
    }
    Ok(n)
}

/// `other`가 `base`와 같은 크기이고 버퍼 길이도 맞는지 검사한다.
pub(crate) fn check_same<A, B>(
    base: &Image<A>,
    other: &Image<B>,
    what: &'static str,
) -> Result<(), SegmentError> {
    if base.w != other.w || base.h != other.h {
        return Err(SegmentError::SizeMismatch {
            what,
            expected: (base.w, base.h),
            actual: (other.w, other.h),
        });
    }
    let n = base.w * base.h;
    if other.data.len() != n {
        return Err(SegmentError::BadBuffer {
            what,
            expected: n,
            actual: other.data.len(),
        });
    }
    Ok(())
}

/// 번호 지도의 가장 큰 번호를 구하고, 화소 수를 넘으면 오류를 돌려준다.
///
/// 번호를 색인으로 쓰는 표의 크기가 입력 화소 수에 비례하는 범위를 넘지 않게 하려는 검사다.
pub(crate) fn max_label_checked(
    labels: &Image<u32>,
    what: &'static str,
) -> Result<u32, SegmentError> {
    let n = labels.data.len();
    let limit = u32::try_from(n).unwrap_or(u32::MAX);
    let mut max = 0u32;
    for &v in &labels.data {
        if v > max {
            max = v;
        }
    }
    if max > limit {
        return Err(SegmentError::LabelOutOfRange {
            what,
            label: max,
            max: limit,
        });
    }
    Ok(max)
}

#[cfg(test)]
mod tests {
    use super::*;
    use pg_img::{Gray8, Labels};

    #[test]
    fn check_image_rejects_bad_shapes() {
        let empty = Gray8 {
            w: 0,
            h: 3,
            data: vec![],
        };
        assert_eq!(
            check_image(&empty, "a"),
            Err(SegmentError::Empty { what: "a" })
        );
        let short = Gray8 {
            w: 2,
            h: 2,
            data: vec![0; 3],
        };
        assert_eq!(
            check_image(&short, "a"),
            Err(SegmentError::BadBuffer {
                what: "a",
                expected: 4,
                actual: 3
            })
        );
        let huge = Gray8 {
            w: MAX_SIDE + 1,
            h: 1,
            data: vec![],
        };
        assert!(matches!(
            check_image(&huge, "a"),
            Err(SegmentError::TooLarge { .. })
        ));
        let ok = Gray8::new(3, 2);
        assert_eq!(check_image(&ok, "a"), Ok(6));
    }

    #[test]
    fn check_same_and_labels() {
        let a = Gray8::new(3, 2);
        let b = Gray8::new(2, 3);
        assert!(matches!(
            check_same(&a, &b, "b"),
            Err(SegmentError::SizeMismatch { .. })
        ));
        let c = Gray8 {
            w: 3,
            h: 2,
            data: vec![0; 5],
        };
        assert!(matches!(
            check_same(&a, &c, "c"),
            Err(SegmentError::BadBuffer { .. })
        ));
        let mut l = Labels::new(2, 2);
        l.data[3] = 4;
        assert_eq!(max_label_checked(&l, "l"), Ok(4));
        l.data[0] = 5;
        assert!(matches!(
            max_label_checked(&l, "l"),
            Err(SegmentError::LabelOutOfRange { .. })
        ));
    }

    #[test]
    fn messages_are_korean_and_nonempty() {
        let e = SegmentError::BadParam {
            name: "edge_dilate",
            reason: "0~3만 됩니다.",
        };
        assert!(e.to_string().contains("edge_dilate"));
        let e = SegmentError::NonFinite {
            what: "거리 지도",
            x: 1,
            y: 2,
        };
        assert!(e.to_string().contains("유한"));
    }
}
