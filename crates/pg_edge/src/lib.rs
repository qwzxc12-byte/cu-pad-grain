//! 대비 보정과 경계 찾기: OpenCV 4.13과 같은 결과를 내는 CLAHE(8비트)와 Canny, 3x3 Sobel.
//!
//! 외부 crate 없이 표준 라이브러리만 쓴다. 영상 타입과 좌표 약속은 `pg_img`를 따른다.
//!
//! - [`clahe::clahe`]: `cv2.createCLAHE(clipLimit, tileGridSize=(tx, ty)).apply(src)`와 같은 대비 보정.
//! - [`canny::canny`]: `cv2.Canny(src, t1, t2, apertureSize=3, L2gradient=...)`와 같은 경계 검출.
//! - [`sobel`]: Canny가 쓰는 것과 같은 3x3 Sobel 기울기와 기울기 크기.
//! - [`thresholds_from_sensitivity`]: 경계 민감도 하나로 Canny의 두 문턱을 정한다.
//!
//! 공통 약속
//! - 잘못된 입력(크기 0, 화소 수가 `w * h`와 다름, 범위를 벗어난 매개변수)에는 panic하지 않고
//!   [`EdgeError`]를 돌려준다.
//! - 모든 함수는 부른 스레드 하나에서 계산하고 전역 상태를 쓰지 않는다. 그래서 같은 입력이면
//!   몇 개의 스레드에서 동시에 불러도 비트까지 같은 결과가 나온다.
//! - CLAHE의 실수 계산은 OpenCV와 같은 순서의 32비트 연산이고, 나머지는 모두 정수 연산이다.
//!
//! `clahe.rs`와 `canny.rs`는 OpenCV(Apache License 2.0)의 동작을 따라 다시 쓴 것이다.
//! 고지는 crate의 `NOTICE.md`에 있다.

pub mod canny;
pub mod clahe;
pub mod sobel;
mod thresholds;

pub use canny::canny;
pub use clahe::clahe;
pub use sobel::{magnitude, magnitude_l1, magnitude_l2_squared, sobel_3x3};
pub use thresholds::{
    SENSITIVITY_HIGH_AT_ZERO, SENSITIVITY_HIGH_MIN, SENSITIVITY_LOW_RATIO, SENSITIVITY_MAX,
    SENSITIVITY_MIN, thresholds_from_sensitivity,
};

use pg_img::Image;
use std::fmt;

/// 이 crate의 함수가 계산을 하지 못한 이유.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum EdgeError {
    /// 폭이나 높이가 0인 영상.
    EmptyImage,
    /// 화소 자료의 길이가 `w * h`와 다르다(`w * h`가 `usize`를 넘는 경우 포함).
    BadBuffer {
        /// 영상이 말하는 폭.
        w: usize,
        /// 영상이 말하는 높이.
        h: usize,
        /// 실제 자료 길이.
        len: usize,
    },
    /// 함께 준 두 영상의 크기가 서로 다르다. 각각 `(폭, 높이)`.
    SizeMismatch {
        /// 첫 번째 영상의 크기.
        first: (usize, usize),
        /// 두 번째 영상의 크기.
        second: (usize, usize),
    },
    /// 영상이 너무 커서 계산에 필요한 크기를 다룰 수 없다.
    TooLarge,
    /// Canny 문턱값이 0 이상의 유한한 수가 아니다.
    BadThreshold,
    /// CLAHE clip limit이 0 이상의 유한한 수가 아니다.
    BadClipLimit,
    /// CLAHE 타일 수가 허용 범위를 벗어났다.
    BadTileGrid {
        /// 가로 타일 수.
        tiles_x: u32,
        /// 세로 타일 수.
        tiles_y: u32,
    },
    /// 경계 민감도가 0~100 범위의 수가 아니다.
    BadSensitivity,
}

impl fmt::Display for EdgeError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            EdgeError::EmptyImage => write!(f, "영상의 폭이나 높이가 0입니다."),
            EdgeError::BadBuffer { w, h, len } => {
                write!(
                    f,
                    "화소 수가 맞지 않습니다(폭 {w}, 높이 {h}인데 화소가 {len}개)."
                )
            }
            EdgeError::SizeMismatch { first, second } => write!(
                f,
                "두 영상의 크기가 다릅니다({}x{}와 {}x{}).",
                first.0, first.1, second.0, second.1
            ),
            EdgeError::TooLarge => write!(f, "영상이 너무 커서 처리할 수 없습니다."),
            EdgeError::BadThreshold => {
                write!(f, "Canny 문턱값은 0 이상의 수여야 합니다.")
            }
            EdgeError::BadClipLimit => {
                write!(f, "CLAHE clip limit은 0 이상의 수여야 합니다.")
            }
            EdgeError::BadTileGrid { tiles_x, tiles_y } => write!(
                f,
                "CLAHE 타일 수({tiles_x}x{tiles_y})가 범위를 벗어났습니다. 가로·세로 모두 1 이상이고 곱이 {} 이하여야 합니다.",
                clahe::MAX_TILES
            ),
            EdgeError::BadSensitivity => write!(
                f,
                "경계 민감도는 {SENSITIVITY_MIN}에서 {SENSITIVITY_MAX} 사이의 수여야 합니다."
            ),
        }
    }
}

impl std::error::Error for EdgeError {}

/// 영상이 비어 있지 않고 자료 길이가 `w * h`와 같은지 확인한다.
pub(crate) fn check_image<T>(img: &Image<T>) -> Result<(), EdgeError> {
    if img.w == 0 || img.h == 0 {
        return Err(EdgeError::EmptyImage);
    }
    match img.w.checked_mul(img.h) {
        Some(n) if n == img.data.len() => Ok(()),
        _ => Err(EdgeError::BadBuffer {
            w: img.w,
            h: img.h,
            len: img.data.len(),
        }),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use pg_img::Gray8;

    #[test]
    fn check_image_rejects_bad_buffers() {
        let ok: Gray8 = Image::new(3, 2);
        assert_eq!(check_image(&ok), Ok(()));
        let empty_w = Gray8 {
            w: 0,
            h: 4,
            data: Vec::new(),
        };
        assert_eq!(check_image(&empty_w), Err(EdgeError::EmptyImage));
        let empty_h = Gray8 {
            w: 4,
            h: 0,
            data: Vec::new(),
        };
        assert_eq!(check_image(&empty_h), Err(EdgeError::EmptyImage));
        let short = Gray8 {
            w: 3,
            h: 2,
            data: vec![0; 5],
        };
        assert_eq!(
            check_image(&short),
            Err(EdgeError::BadBuffer { w: 3, h: 2, len: 5 })
        );
        let overflow = Gray8 {
            w: usize::MAX,
            h: 2,
            data: vec![0; 4],
        };
        assert_eq!(
            check_image(&overflow),
            Err(EdgeError::BadBuffer {
                w: usize::MAX,
                h: 2,
                len: 4
            })
        );
    }

    #[test]
    fn error_messages_are_korean_sentences() {
        let all = [
            EdgeError::EmptyImage,
            EdgeError::BadBuffer { w: 3, h: 2, len: 5 },
            EdgeError::SizeMismatch {
                first: (3, 2),
                second: (4, 2),
            },
            EdgeError::TooLarge,
            EdgeError::BadThreshold,
            EdgeError::BadClipLimit,
            EdgeError::BadTileGrid {
                tiles_x: 0,
                tiles_y: 8,
            },
            EdgeError::BadSensitivity,
        ];
        for e in all {
            let text = e.to_string();
            assert!(text.ends_with('.'), "마침표로 끝나야 한다: {text}");
            assert!(
                text.chars().any(|c| ('가'..='힣').contains(&c)),
                "한국어여야 한다: {text}"
            );
        }
    }
}
