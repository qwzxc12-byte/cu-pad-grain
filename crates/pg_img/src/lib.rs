//! 영상 버퍼 기본 타입. 영상 처리·측정 crate가 모두 이 타입을 주고받는다.
//!
//! 좌표 약속: 화소 `(x, y)`는 정사각형 `[x, x+1) x [y, y+1)`를 차지하고 중심은 `(x+0.5, y+0.5)`다.
//! `x`는 오른쪽으로, `y`는 아래로 커진다. 자료는 행 우선(`data[y * w + x]`)으로 둔다.
//!
//! `Image<T>`의 필드와 아래 메서드의 시그니처는 여러 crate가 쓰고 있으니 바꾸지 않는다.
//!
//! 모듈:
//! - [`geom`]: 점·다각형·선. 넓이, 포함 판정, 칠하기(다각형 → 마스크), 시험선과 겹치는 구간, 선으로 가르기,
//!   꼭짓점 편집, 선분 교차, 직선 맞춤(최소제곱과 이상점을 버리는 강건한 맞춤).
//! - [`ops`]: 자르기·붙이기·뒤집기·박스 평균 축소, 적분 영상, 마스크 안 통계(평균·표준편차·백분위·히스토그램),
//!   마스크 연산(and·or·not·침식·팽창·감싸는 상자·가장 큰 덩어리), 외곽선 추적과 단순화, 행 합·열 합.
//! - [`convert`]: 16비트 → 8비트(백분위 창), 8비트 ↔ 실수.
//!
//! 세 모듈의 함수는 모두 한 스레드에서 정해진 순서로 계산하므로 같은 입력이면 비트까지 같은 결과가 나온다.
//! 크기가 0이거나 서로 맞지 않는 입력, 범위를 벗어난 설정값에는 panic하지 않고 `Result` 오류를 돌려준다
//! ([`geom::GeomError`], [`ops::OpError`]).

pub mod convert;
pub mod geom;
pub mod ops;
mod util;

use std::fmt;

/// 한 채널 영상. `data.len() == w * h`가 항상 성립해야 한다.
#[derive(Debug, Clone, PartialEq)]
pub struct Image<T> {
    /// 폭(화소 수).
    pub w: usize,
    /// 높이(화소 수).
    pub h: usize,
    /// 행 우선 화소 값.
    pub data: Vec<T>,
}

/// 8비트 회색 영상.
pub type Gray8 = Image<u8>;
/// 16비트 회색 영상.
pub type Gray16 = Image<u16>;
/// 실수 영상(거리 지도, 기울기 크기 등).
pub type GrayF32 = Image<f32>;
/// 영역 번호 지도. 0은 "분석 영역 밖" 또는 "아직 번호 없음"이고 grain 번호는 1부터다.
pub type Labels = Image<u32>;
/// 0 또는 1만 담는 마스크.
pub type Mask = Image<u8>;

/// 영상 버퍼를 만들 수 없는 이유.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ImgError {
    /// `w * h`가 `usize`를 넘는다.
    TooLarge,
    /// 준 자료의 길이가 `w * h`와 다르다.
    LengthMismatch { expected: usize, actual: usize },
}

impl fmt::Display for ImgError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            ImgError::TooLarge => write!(f, "영상 크기가 너무 큽니다."),
            ImgError::LengthMismatch { expected, actual } => {
                write!(
                    f,
                    "화소 수가 맞지 않습니다(기대 {expected}, 실제 {actual})."
                )
            }
        }
    }
}

impl std::error::Error for ImgError {}

impl<T: Copy> Image<T> {
    /// 모든 화소가 `value`인 영상. `w * h`가 넘치면 `None`.
    pub fn try_filled(w: usize, h: usize, value: T) -> Option<Self> {
        let n = w.checked_mul(h)?;
        Some(Image {
            w,
            h,
            data: vec![value; n],
        })
    }

    /// 모든 화소가 `value`인 영상. 크기는 이미 검증된 값이어야 한다(넘치면 panic).
    pub fn filled(w: usize, h: usize, value: T) -> Self {
        Self::try_filled(w, h, value).expect("영상 크기(w*h)가 usize를 넘습니다")
    }

    /// 이미 있는 자료로 영상을 만든다. 길이가 `w * h`가 아니면 오류.
    pub fn from_vec(w: usize, h: usize, data: Vec<T>) -> Result<Self, ImgError> {
        let n = w.checked_mul(h).ok_or(ImgError::TooLarge)?;
        if data.len() != n {
            return Err(ImgError::LengthMismatch {
                expected: n,
                actual: data.len(),
            });
        }
        Ok(Image { w, h, data })
    }

    /// `(x, y)`의 자료 위치. 범위 검사는 하지 않는다.
    #[inline]
    pub fn idx(&self, x: usize, y: usize) -> usize {
        y * self.w + x
    }

    /// `(x, y)`의 값. 범위를 벗어나면 `None`.
    #[inline]
    pub fn at(&self, x: usize, y: usize) -> Option<T> {
        if x < self.w && y < self.h {
            self.data.get(y * self.w + x).copied()
        } else {
            None
        }
    }

    /// `(x, y)`의 값. 범위를 벗어나면 panic(안쪽 반복문용).
    #[inline]
    pub fn get(&self, x: usize, y: usize) -> T {
        self.data[y * self.w + x]
    }

    /// `(x, y)`에 값을 쓴다. 범위를 벗어나면 panic.
    #[inline]
    pub fn set(&mut self, x: usize, y: usize, value: T) {
        let i = y * self.w + x;
        self.data[i] = value;
    }

    /// `y`번째 행.
    #[inline]
    pub fn row(&self, y: usize) -> &[T] {
        &self.data[y * self.w..(y + 1) * self.w]
    }

    /// `y`번째 행(쓰기용).
    #[inline]
    pub fn row_mut(&mut self, y: usize) -> &mut [T] {
        let w = self.w;
        &mut self.data[y * w..(y + 1) * w]
    }

    /// 다른 영상과 크기가 같은지.
    #[inline]
    pub fn same_size<U>(&self, other: &Image<U>) -> bool {
        self.w == other.w && self.h == other.h
    }

    /// 화소 수.
    #[inline]
    pub fn len(&self) -> usize {
        self.data.len()
    }

    /// 화소가 하나도 없는지.
    #[inline]
    pub fn is_empty(&self) -> bool {
        self.data.is_empty()
    }
}

impl<T: Copy + Default> Image<T> {
    /// 기본값(숫자는 0)으로 채운 영상. 크기는 이미 검증된 값이어야 한다(넘치면 panic).
    pub fn new(w: usize, h: usize) -> Self {
        Self::filled(w, h, T::default())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn construct_and_access() {
        let mut im: Gray8 = Image::new(3, 2);
        assert_eq!((im.w, im.h, im.len()), (3, 2, 6));
        im.set(2, 1, 7);
        assert_eq!(im.get(2, 1), 7);
        assert_eq!(im.at(3, 1), None);
        assert_eq!(im.at(2, 2), None);
        assert_eq!(im.row(1), &[0, 0, 7]);
        im.row_mut(0)[1] = 9;
        assert_eq!(im.data, vec![0, 9, 0, 0, 0, 7]);
    }

    #[test]
    fn from_vec_checks_length() {
        assert!(Gray8::from_vec(2, 2, vec![1, 2, 3, 4]).is_ok());
        assert_eq!(
            Gray8::from_vec(2, 2, vec![1, 2, 3]),
            Err(ImgError::LengthMismatch {
                expected: 4,
                actual: 3
            })
        );
        assert_eq!(
            Gray8::from_vec(usize::MAX, 2, vec![]),
            Err(ImgError::TooLarge)
        );
        assert!(Gray8::try_filled(usize::MAX, 2, 0).is_none());
    }
}
