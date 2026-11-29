//! 잡음 제거와 줄무늬 줄이기: OpenCV 4.13의 fastNlMeansDenoising(8비트)과 같은 결과를 내는 non-local means, 커튼 줄무늬 줄이기, 박스 흐림.
//!
//! 외부 crate 없이 표준 라이브러리만 쓴다.
//!
//! - [`nlm`]: non-local means 잡음 제거. `cv2.fastNlMeansDenoising`(8비트 한 채널)과 화소 단위로 같은 값을 낸다.
//! - [`destripe`]: FIB 단면의 세로 커튼 줄무늬 줄이기.
//! - [`blur`]: 박스 평균과 가우시안 흐림(정수 반올림 규칙이 정해져 있다).
//!
//! 공통 약속
//! - 영상은 `pg_img`의 [`Gray8`](pg_img::Gray8)·[`Mask`](pg_img::Mask)를 쓴다. `Mask`는 0이 아닌 값을 모두 "안"으로 본다.
//! - 모든 계산은 정수(고정소수) 연산이라 같은 입력이면 스레드 수와 상관없이 비트까지 같은 결과가 나온다.
//! - 잘못된 입력(빈 영상, 크기가 맞지 않는 자료, 범위를 벗어난 매개변수)에는 panic하지 않고 [`FilterError`]를 돌려준다.

pub mod blur;
pub mod destripe;
mod exact_exp;
pub mod nlm;

pub use blur::{box_mean, box_mean_masked, gaussian_blur};
pub use destripe::{DestripeMethod, DestripeParams, reduce_vertical_stripes};
pub use nlm::{nl_means, nl_means_cancellable, nl_means_tiled};

use pg_img::Image;
use std::fmt;

/// 필터가 일을 하지 못한 이유.
#[derive(Debug, Clone, PartialEq)]
pub enum FilterError {
    /// 영상의 폭이나 높이가 0이다.
    EmptyImage,
    /// 영상의 `data` 길이가 `w * h`와 다르다.
    BadImage { w: usize, h: usize, len: usize },
    /// 함께 준 두 영상(예: 원본과 mask)의 크기가 다르다.
    SizeMismatch {
        w: usize,
        h: usize,
        other_w: usize,
        other_h: usize,
    },
    /// 매개변수가 허용 범위를 벗어났다. `name`은 매개변수 이름, `reason`은 허용 범위 설명이다.
    BadParam { name: &'static str, reason: String },
    /// 계산에 필요한 버퍼 크기가 `usize`를 넘거나 메모리를 얻지 못했다.
    TooLarge,
    /// 취소 깃발이 켜져 계산을 멈췄다([`nlm::nl_means_cancellable`]).
    Cancelled,
}

impl fmt::Display for FilterError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            FilterError::EmptyImage => write!(f, "영상이 비어 있습니다(폭이나 높이가 0)."),
            FilterError::BadImage { w, h, len } => {
                write!(
                    f,
                    "영상 자료의 길이가 맞지 않습니다(폭 {w}, 높이 {h}, 화소 수 {len})."
                )
            }
            FilterError::SizeMismatch {
                w,
                h,
                other_w,
                other_h,
            } => {
                write!(
                    f,
                    "두 영상의 크기가 다릅니다({w}x{h}와 {other_w}x{other_h})."
                )
            }
            FilterError::BadParam { name, reason } => {
                write!(f, "설정값 {name}이(가) 허용 범위를 벗어났습니다: {reason}")
            }
            FilterError::TooLarge => write!(
                f,
                "영상이 너무 커서 계산에 필요한 메모리를 잡을 수 없습니다."
            ),
            FilterError::Cancelled => write!(f, "취소해서 계산을 멈췄습니다."),
        }
    }
}

impl std::error::Error for FilterError {}

/// 영상이 비어 있지 않고 `data` 길이가 `w * h`와 같은지 확인한다.
pub(crate) fn check_image<T>(img: &Image<T>) -> Result<(), FilterError> {
    if img.w == 0 || img.h == 0 {
        return Err(FilterError::EmptyImage);
    }
    match img.w.checked_mul(img.h) {
        Some(n) if n == img.data.len() => Ok(()),
        _ => Err(FilterError::BadImage {
            w: img.w,
            h: img.h,
            len: img.data.len(),
        }),
    }
}

/// 두 영상의 크기가 같은지 확인한다(둘 다 `check_image`를 통과한 뒤에 부른다).
pub(crate) fn check_same_size<T, U>(a: &Image<T>, b: &Image<U>) -> Result<(), FilterError> {
    if a.w == b.w && a.h == b.h {
        Ok(())
    } else {
        Err(FilterError::SizeMismatch {
            w: a.w,
            h: a.h,
            other_w: b.w,
            other_h: b.h,
        })
    }
}

/// 값이 `value`인 길이 `len`의 버퍼를 만든다. 메모리를 얻지 못하면 panic 대신 오류를 돌려준다.
pub(crate) fn try_vec<T: Clone>(len: usize, value: T) -> Result<Vec<T>, FilterError> {
    let mut v = Vec::new();
    v.try_reserve_exact(len)
        .map_err(|_| FilterError::TooLarge)?;
    v.resize(len, value);
    Ok(v)
}

/// OpenCV의 `BORDER_REFLECT_101` 색인 규칙: `... 2 1 | 0 1 2 ... n-1 | n-2 n-3 ...`.
/// 길이가 1이면 0, 범위를 여러 번 벗어나면 안에 들어올 때까지 되풀이해 접는다.
pub(crate) fn reflect101(p: isize, len: usize) -> usize {
    if len <= 1 {
        return 0;
    }
    let n = len as isize;
    let mut p = p;
    loop {
        if p < 0 {
            p = -p;
        } else if p >= n {
            p = 2 * n - 2 - p;
        } else {
            return p as usize;
        }
    }
}

/// 스레드 수 요청을 실제로 쓸 수로 바꾼다. 0은 "자동"(이 PC의 논리 코어 수)이다.
pub(crate) fn resolve_threads(requested: usize, work_items: usize) -> usize {
    /// 스레드 수 상한. 그보다 많이 요청해도 결과는 같고 이득이 없다.
    const MAX_THREADS: usize = 256;
    let n = if requested == 0 {
        std::thread::available_parallelism()
            .map(|n| n.get())
            .unwrap_or(1)
    } else {
        requested
    };
    n.clamp(1, MAX_THREADS).min(work_items.max(1))
}
