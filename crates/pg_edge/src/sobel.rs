//! 3x3 Sobel 기울기와 기울기 크기.
//!
//! `dx`, `dy`는 OpenCV `cv::Sobel(src, CV_16S, 1, 0, 3, 1, 0, BORDER_REPLICATE)`와
//! `cv::Sobel(src, CV_16S, 0, 1, 3, 1, 0, BORDER_REPLICATE)`가 내는 값과 같다.
//! Canny([`crate::canny::canny`])는 이 모듈의 행 계산을 그대로 불러 쓰므로 두 곳의 값이 항상 같다.
//!
//! 정의(`p(x, y)`는 입력 화소, `x`는 오른쪽, `y`는 아래로 커진다)
//!
//! ```text
//! dx(x, y) = [p(x+1, y-1) + 2 p(x+1, y) + p(x+1, y+1)] - [p(x-1, y-1) + 2 p(x-1, y) + p(x-1, y+1)]
//! dy(x, y) = [p(x-1, y+1) + 2 p(x, y+1) + p(x+1, y+1)] - [p(x-1, y-1) + 2 p(x, y-1) + p(x+1, y-1)]
//! ```
//!
//! 테두리 방식은 **복제**(BORDER_REPLICATE)다. 영상 밖의 좌표는 가장 가까운 안쪽 화소의 값으로 본다.
//! 그래서 폭이 1이면 `dx`가, 높이가 1이면 `dy`가 모두 0이다.
//! 8비트 입력에서 `dx`, `dy`의 범위는 -1020 ~ 1020이다. 모두 정수 연산이라 결과는 정확하다.

use crate::{EdgeError, check_image};
use pg_img::{Gray8, GrayF32, Image};

/// [`sobel_row`]가 행마다 다시 쓰는 임시 버퍼.
pub(crate) struct SobelScratch {
    /// 세로 평활 `위 + 2*가운데 + 아래`. 양 끝에 복제 화소를 하나씩 붙여 길이가 `w + 2`다.
    smooth: Vec<i16>,
    /// 세로 차분 `아래 - 위`. 길이 `w + 2`.
    diff: Vec<i16>,
}

impl SobelScratch {
    /// 폭 `w`인 행을 계산할 버퍼를 만든다. `w + 2`가 넘치지 않는다는 것은 부르는 쪽이 확인한다.
    pub(crate) fn new(w: usize) -> Self {
        SobelScratch {
            smooth: vec![0; w + 2],
            diff: vec![0; w + 2],
        }
    }
}

/// 한 행의 `dx`, `dy`를 계산한다.
///
/// `prev`, `cur`, `next`는 위·가운데·아래 행이다(맨 위·맨 아래에서는 부르는 쪽이 가운데 행을 다시 넘겨
/// 복제 테두리를 만든다). 좌우 끝의 복제는 여기서 처리한다.
/// 다섯 조각의 길이는 모두 같아야 하고, `scratch`는 그 길이로 만든 것이어야 한다.
pub(crate) fn sobel_row(
    prev: &[u8],
    cur: &[u8],
    next: &[u8],
    scratch: &mut SobelScratch,
    dx: &mut [i16],
    dy: &mut [i16],
) {
    let w = cur.len();
    debug_assert!(w > 0 && prev.len() == w && next.len() == w && dx.len() == w && dy.len() == w);
    let smooth = &mut scratch.smooth[..w + 2];
    let diff = &mut scratch.diff[..w + 2];

    let rows = prev.iter().zip(cur).zip(next);
    let outs = smooth[1..=w].iter_mut().zip(diff[1..=w].iter_mut());
    for ((s, d), ((&p, &c), &n)) in outs.zip(rows) {
        let (p, c, n) = (i16::from(p), i16::from(c), i16::from(n));
        *s = p + 2 * c + n;
        *d = n - p;
    }
    smooth[0] = smooth[1];
    smooth[w + 1] = smooth[w];
    diff[0] = diff[1];
    diff[w + 1] = diff[w];

    for (o, s) in dx.iter_mut().zip(smooth.windows(3)) {
        *o = s[2] - s[0];
    }
    for (o, d) in dy.iter_mut().zip(diff.windows(3)) {
        *o = d[0] + 2 * d[1] + d[2];
    }
}

/// 한 행의 L1 크기 `|dx| + |dy|`. Canny의 `L2gradient = false`가 쓰는 값이다.
pub(crate) fn magnitude_l1_row(dx: &[i16], dy: &[i16], out: &mut [i32]) {
    for ((o, &x), &y) in out.iter_mut().zip(dx).zip(dy) {
        *o = i32::from(x).abs() + i32::from(y).abs();
    }
}

/// 한 행의 L2 크기의 제곱 `dx² + dy²`. Canny의 `L2gradient = true`가 쓰는 값이다.
///
/// 두 값이 모두 -32768일 때만 `i32`를 넘으며, 그때는 `i32::MAX`로 자른다(8비트 영상의 Sobel에서는 생기지 않는다).
pub(crate) fn magnitude_l2_squared_row(dx: &[i16], dy: &[i16], out: &mut [i32]) {
    for ((o, &x), &y) in out.iter_mut().zip(dx).zip(dy) {
        let (x, y) = (i32::from(x), i32::from(y));
        *o = (x * x).saturating_add(y * y);
    }
}

/// 3x3 Sobel 기울기 `(dx, dy)`를 구한다. 테두리는 복제한다.
///
/// 받는 것: 8비트 회색 영상 `src`.
/// 돌려주는 것: `src`와 크기가 같은 16비트 부호 있는 정수 영상 두 장 `(dx, dy)`. 값의 범위는 -1020 ~ 1020이고
/// `cv2.Sobel(src, cv2.CV_16S, 1, 0, ksize=3, borderType=cv2.BORDER_REPLICATE)`(dx),
/// `cv2.Sobel(src, cv2.CV_16S, 0, 1, ...)`(dy)와 같다.
///
/// 오류: 폭이나 높이가 0이면 [`EdgeError::EmptyImage`], 자료 길이가 `w * h`와 다르면
/// [`EdgeError::BadBuffer`], 폭이 `usize` 끝에 닿을 만큼 크면 [`EdgeError::TooLarge`].
pub fn sobel_3x3(src: &Gray8) -> Result<(Image<i16>, Image<i16>), EdgeError> {
    check_image(src)?;
    let (w, h) = (src.w, src.h);
    if w.checked_add(2).is_none() {
        return Err(EdgeError::TooLarge);
    }
    let mut dx = vec![0i16; src.data.len()];
    let mut dy = vec![0i16; src.data.len()];
    let mut scratch = SobelScratch::new(w);
    let rows = dx.chunks_exact_mut(w).zip(dy.chunks_exact_mut(w));
    for (y, (dx_row, dy_row)) in rows.enumerate() {
        let prev = src.row(y.saturating_sub(1));
        let next = src.row((y + 1).min(h - 1));
        sobel_row(prev, src.row(y), next, &mut scratch, dx_row, dy_row);
    }
    Ok((Image { w, h, data: dx }, Image { w, h, data: dy }))
}

/// `dx`, `dy` 두 장이 쓸 수 있는 영상이고 크기가 같은지 확인한다.
fn check_pair(dx: &Image<i16>, dy: &Image<i16>) -> Result<(), EdgeError> {
    check_image(dx)?;
    check_image(dy)?;
    if !dx.same_size(dy) {
        return Err(EdgeError::SizeMismatch {
            first: (dx.w, dx.h),
            second: (dy.w, dy.h),
        });
    }
    Ok(())
}

/// L1 기울기 크기 `|dx| + |dy|`. Canny가 `l2_gradient = false`일 때 문턱과 견주는 값이다.
///
/// 받는 것: 크기가 같은 `dx`, `dy`([`sobel_3x3`]의 결과).
/// 돌려주는 것: 같은 크기의 32비트 정수 영상. 8비트 영상의 Sobel이면 0 ~ 2040 범위다.
///
/// 오류: 영상이 비었거나 자료 길이가 맞지 않으면 [`EdgeError::EmptyImage`]·[`EdgeError::BadBuffer`],
/// 두 장의 크기가 다르면 [`EdgeError::SizeMismatch`].
pub fn magnitude_l1(dx: &Image<i16>, dy: &Image<i16>) -> Result<Image<i32>, EdgeError> {
    check_pair(dx, dy)?;
    let mut out = vec![0i32; dx.data.len()];
    magnitude_l1_row(&dx.data, &dy.data, &mut out);
    Ok(Image {
        w: dx.w,
        h: dx.h,
        data: out,
    })
}

/// L2 기울기 크기의 제곱 `dx² + dy²`. Canny가 `l2_gradient = true`일 때 (제곱한) 문턱과 견주는 값이다.
///
/// 받는 것: 크기가 같은 `dx`, `dy`([`sobel_3x3`]의 결과).
/// 돌려주는 것: 같은 크기의 32비트 정수 영상. 8비트 영상의 Sobel이면 0 ~ 2,080,800 범위다.
/// `dx`와 `dy`가 모두 -32768인 화소만 `i32`를 넘으며 그때는 `i32::MAX`로 자른다.
///
/// 오류: [`magnitude_l1`]과 같다.
pub fn magnitude_l2_squared(dx: &Image<i16>, dy: &Image<i16>) -> Result<Image<i32>, EdgeError> {
    check_pair(dx, dy)?;
    let mut out = vec![0i32; dx.data.len()];
    magnitude_l2_squared_row(&dx.data, &dy.data, &mut out);
    Ok(Image {
        w: dx.w,
        h: dx.h,
        data: out,
    })
}

/// 기울기 크기 `sqrt(dx² + dy²)`를 실수 영상으로 구한다. 경계의 세기를 견줄 때 쓴다.
///
/// 받는 것: 크기가 같은 `dx`, `dy`([`sobel_3x3`]의 결과).
/// 돌려주는 것: 같은 크기의 `f32` 영상. 제곱합을 64비트 실수로 구해 제곱근을 낸 뒤 `f32`로 바꾸므로
/// 같은 입력이면 항상 같은 비트가 나온다. 8비트 영상의 Sobel이면 0 ~ 약 1442.5 범위다.
///
/// 오류: [`magnitude_l1`]과 같다.
pub fn magnitude(dx: &Image<i16>, dy: &Image<i16>) -> Result<GrayF32, EdgeError> {
    check_pair(dx, dy)?;
    let data = dx
        .data
        .iter()
        .zip(&dy.data)
        .map(|(&x, &y)| {
            let (x, y) = (f64::from(x), f64::from(y));
            (x * x + y * y).sqrt() as f32
        })
        .collect();
    Ok(Image {
        w: dx.w,
        h: dx.h,
        data,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 정의를 그대로 옮긴 느린 계산(좌표를 잘라 복제 테두리를 만든다).
    fn sobel_slow(src: &Gray8) -> (Vec<i16>, Vec<i16>) {
        let (w, h) = (src.w as i64, src.h as i64);
        let p = |x: i64, y: i64| -> i16 {
            let (cx, cy) = (x.clamp(0, w - 1) as usize, y.clamp(0, h - 1) as usize);
            i16::from(src.get(cx, cy))
        };
        let mut dx = Vec::new();
        let mut dy = Vec::new();
        for y in 0..h {
            for x in 0..w {
                let right = p(x + 1, y - 1) + 2 * p(x + 1, y) + p(x + 1, y + 1);
                let left = p(x - 1, y - 1) + 2 * p(x - 1, y) + p(x - 1, y + 1);
                let down = p(x - 1, y + 1) + 2 * p(x, y + 1) + p(x + 1, y + 1);
                let up = p(x - 1, y - 1) + 2 * p(x, y - 1) + p(x + 1, y - 1);
                dx.push(right - left);
                dy.push(down - up);
            }
        }
        (dx, dy)
    }

    /// 테스트용 고정 시드 난수(xorshift64).
    fn test_bytes(seed: u64, n: usize) -> Vec<u8> {
        let mut s = seed | 1;
        (0..n)
            .map(|_| {
                s ^= s << 13;
                s ^= s >> 7;
                s ^= s << 17;
                (s >> 32) as u8
            })
            .collect()
    }

    #[test]
    fn hand_computed_3x3() {
        // 1 2 3
        // 4 5 6
        // 7 8 9
        let src = Gray8::from_vec(3, 3, vec![1, 2, 3, 4, 5, 6, 7, 8, 9]).unwrap();
        let (dx, dy) = sobel_3x3(&src).unwrap();
        // 가운데: dx = (3 + 12 + 9) - (1 + 8 + 7) = 8, dy = (7 + 16 + 9) - (1 + 4 + 3) = 24
        assert_eq!(dx.get(1, 1), 8);
        assert_eq!(dy.get(1, 1), 24);
        // 왼쪽 위 모서리(복제): dx = (2 + 4 + 5) - (1 + 2 + 4) = 4, dy = (4 + 8 + 5) - (1 + 2 + 2) = 12
        assert_eq!(dx.get(0, 0), 4);
        assert_eq!(dy.get(0, 0), 12);
        // 오른쪽 아래 모서리: dx = (6 + 18 + 9) - (5 + 16 + 8) = 4, dy = (8 + 18 + 9) - (5 + 12 + 6) = 12
        assert_eq!(dx.get(2, 2), 4);
        assert_eq!(dy.get(2, 2), 12);
        assert_eq!(dx.data, vec![4, 8, 4, 4, 8, 4, 4, 8, 4]);
        assert_eq!(dy.data, vec![12, 12, 12, 24, 24, 24, 12, 12, 12]);
    }

    #[test]
    fn vertical_step_gives_full_scale_dx() {
        // 왼쪽 8열은 0, 오른쪽 8열은 255.
        let mut src: Gray8 = Image::new(16, 5);
        for y in 0..5 {
            for x in 8..16 {
                src.set(x, y, 255);
            }
        }
        let (dx, dy) = sobel_3x3(&src).unwrap();
        for y in 0..5 {
            for x in 0..16 {
                let want = if x == 7 || x == 8 { 1020 } else { 0 };
                assert_eq!(dx.get(x, y), want, "dx({x}, {y})");
                assert_eq!(dy.get(x, y), 0, "dy({x}, {y})");
            }
        }
    }

    #[test]
    fn one_pixel_wide_or_high_images() {
        let column = Gray8::from_vec(1, 4, vec![10, 20, 40, 80]).unwrap();
        let (dx, dy) = sobel_3x3(&column).unwrap();
        assert_eq!(dx.data, vec![0, 0, 0, 0]);
        // 폭 1에서는 가로 평활이 4배: dy = 4 * (아래 - 위)
        assert_eq!(dy.data, vec![40, 120, 240, 160]);

        let row = Gray8::from_vec(4, 1, vec![10, 20, 40, 80]).unwrap();
        let (dx, dy) = sobel_3x3(&row).unwrap();
        assert_eq!(dx.data, vec![40, 120, 240, 160]);
        assert_eq!(dy.data, vec![0, 0, 0, 0]);

        let single = Gray8::from_vec(1, 1, vec![200]).unwrap();
        let (dx, dy) = sobel_3x3(&single).unwrap();
        assert_eq!((dx.data, dy.data), (vec![0], vec![0]));
    }

    #[test]
    fn matches_slow_definition_on_random_images() {
        for (i, &(w, h)) in [
            (1, 1),
            (2, 1),
            (1, 2),
            (2, 2),
            (3, 3),
            (7, 5),
            (16, 9),
            (33, 17),
        ]
        .iter()
        .enumerate()
        {
            let src = Gray8::from_vec(w, h, test_bytes(0x5EED + i as u64, w * h)).unwrap();
            let (dx, dy) = sobel_3x3(&src).unwrap();
            let (sx, sy) = sobel_slow(&src);
            assert_eq!(dx.data, sx, "dx {w}x{h}");
            assert_eq!(dy.data, sy, "dy {w}x{h}");
        }
    }

    #[test]
    fn magnitudes() {
        let dx = Image::from_vec(3, 1, vec![3i16, -4, 0]).unwrap();
        let dy = Image::from_vec(3, 1, vec![-4i16, 3, -7]).unwrap();
        assert_eq!(magnitude_l1(&dx, &dy).unwrap().data, vec![7, 7, 7]);
        assert_eq!(
            magnitude_l2_squared(&dx, &dy).unwrap().data,
            vec![25, 25, 49]
        );
        assert_eq!(magnitude(&dx, &dy).unwrap().data, vec![5.0f32, 5.0, 7.0]);

        // i16 끝값에서도 넘치지 않는다.
        let lo = Image::from_vec(1, 1, vec![i16::MIN]).unwrap();
        assert_eq!(magnitude_l1(&lo, &lo).unwrap().data, vec![65536]);
        assert_eq!(magnitude_l2_squared(&lo, &lo).unwrap().data, vec![i32::MAX]);
        let m = magnitude(&lo, &lo).unwrap().data[0];
        assert!((m - 46340.95).abs() < 0.01, "{m}");
    }

    #[test]
    fn rejects_bad_inputs() {
        let empty = Gray8 {
            w: 0,
            h: 0,
            data: Vec::new(),
        };
        assert_eq!(sobel_3x3(&empty).err(), Some(EdgeError::EmptyImage));
        let short = Gray8 {
            w: 4,
            h: 4,
            data: vec![0; 15],
        };
        assert_eq!(
            sobel_3x3(&short).err(),
            Some(EdgeError::BadBuffer {
                w: 4,
                h: 4,
                len: 15
            })
        );

        let a: Image<i16> = Image::new(3, 2);
        let b: Image<i16> = Image::new(2, 3);
        let mismatch = Some(EdgeError::SizeMismatch {
            first: (3, 2),
            second: (2, 3),
        });
        assert_eq!(magnitude_l1(&a, &b).err(), mismatch);
        assert_eq!(magnitude_l2_squared(&a, &b).err(), mismatch);
        assert_eq!(magnitude(&a, &b).err(), mismatch);
        let none: Image<i16> = Image {
            w: 0,
            h: 3,
            data: Vec::new(),
        };
        assert_eq!(magnitude(&none, &none).err(), Some(EdgeError::EmptyImage));
    }
}
