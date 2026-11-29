//! 적분 영상(누적 합 표).

use super::{OpError, Rect, alloc, check};
use crate::Image;

/// 화소마다 `f(값)`을 누적한 적분 영상을 만든다.
fn integral_with<T, F>(img: &Image<T>, f: F) -> Result<Image<u64>, OpError>
where
    T: Copy,
    F: Fn(T) -> Option<u64>,
{
    check(img)?;
    let (w, h) = (img.w, img.h);
    let iw = w.checked_add(1).ok_or(OpError::TooLarge)?;
    let ih = h.checked_add(1).ok_or(OpError::TooLarge)?;
    let mut out = alloc(iw, ih, 0u64)?;
    for y in 0..h {
        let mut row_sum = 0u64;
        for x in 0..w {
            let v = f(img.data[y * w + x]).ok_or(OpError::TooLarge)?;
            row_sum = row_sum.checked_add(v).ok_or(OpError::TooLarge)?;
            let above = out.data[y * iw + x + 1];
            out.data[(y + 1) * iw + x + 1] = above.checked_add(row_sum).ok_or(OpError::TooLarge)?;
        }
    }
    Ok(out)
}

/// 적분 영상(`u64`)을 만든다.
///
/// 결과의 크기는 `(w+1) x (h+1)`이고, `(x, y)`의 값은 원본에서 열 `0..x`, 행 `0..y`인 화소 값의 합이다
/// (맨 위 행과 맨 왼쪽 열은 0). 직사각형의 합은 [`rect_sum`]으로 덧셈·뺄셈 네 번에 얻는다.
/// `Gray8`, `Gray16`, `Mask`(1의 개수), `Labels`에 쓴다. 합이 `u64`를 넘치면 [`OpError::TooLarge`].
pub fn integral<T: Copy + Into<u64>>(img: &Image<T>) -> Result<Image<u64>, OpError> {
    integral_with(img, |v| Some(v.into()))
}

/// 화소 값의 **제곱**을 누적한 적분 영상(`u64`). 크기와 뜻은 [`integral`]과 같다.
///
/// [`integral`]과 함께 쓰면 직사각형 안의 분산을 바로 구할 수 있다. 제곱이나 합이 `u64`를 넘치면
/// [`OpError::TooLarge`](8비트·16비트 영상에서는 화소가 42억 개를 넘어야 넘친다).
pub fn integral_sq<T: Copy + Into<u64>>(img: &Image<T>) -> Result<Image<u64>, OpError> {
    integral_with(img, |v| {
        let v: u64 = v.into();
        v.checked_mul(v)
    })
}

/// 적분 영상 `ii`에서 원본의 직사각형 `r`(열 `r.x .. r.x+r.w`, 행 `r.y .. r.y+r.h`) 안의 합을 구한다.
///
/// `ii`는 [`integral`]이나 [`integral_sq`]가 만든 `(w+1) x (h+1)` 영상이어야 한다. 폭이나 높이가 0인
/// 직사각형의 합은 0이다. 직사각형이 원본 밖으로 나가면 [`OpError::OutOfBounds`].
pub fn rect_sum(ii: &Image<u64>, r: Rect) -> Result<u64, OpError> {
    check(ii)?;
    let x1 = r.x1().ok_or(OpError::OutOfBounds)?;
    let y1 = r.y1().ok_or(OpError::OutOfBounds)?;
    if x1 >= ii.w || y1 >= ii.h {
        return Err(OpError::OutOfBounds);
    }
    let at = |x: usize, y: usize| ii.data[y * ii.w + x];
    // 누적 합은 줄지 않으므로 아래 순서로 계산하면 중간에 음수가 되지 않는다.
    // 직접 만든 표처럼 그 성질이 깨진 입력이면 넘침을 감싸서 계산한다(panic하지 않는다).
    Ok(at(x1, y1)
        .wrapping_sub(at(r.x, y1))
        .wrapping_sub(at(x1, r.y))
        .wrapping_add(at(r.x, r.y)))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Gray8, Gray16, Mask};

    #[test]
    fn integral_of_small_image() {
        // 1 2 3
        // 4 5 6
        let img = Gray8::from_vec(3, 2, vec![1, 2, 3, 4, 5, 6]).unwrap();
        let ii = integral(&img).unwrap();
        assert_eq!((ii.w, ii.h), (4, 3));
        #[rustfmt::skip]
        let want = vec![
            0, 0,  0,  0,
            0, 1,  3,  6,
            0, 5, 12, 21,
        ];
        assert_eq!(ii.data, want);
        assert_eq!(rect_sum(&ii, Rect::new(0, 0, 3, 2)), Ok(21));
        assert_eq!(rect_sum(&ii, Rect::new(1, 0, 2, 2)), Ok(16));
        assert_eq!(rect_sum(&ii, Rect::new(1, 1, 1, 1)), Ok(5));
        assert_eq!(rect_sum(&ii, Rect::new(2, 1, 0, 1)), Ok(0));
        assert_eq!(rect_sum(&ii, Rect::new(3, 2, 0, 0)), Ok(0));
        assert_eq!(
            rect_sum(&ii, Rect::new(2, 0, 2, 1)),
            Err(OpError::OutOfBounds)
        );
        assert_eq!(
            rect_sum(&ii, Rect::new(0, 2, 1, 1)),
            Err(OpError::OutOfBounds)
        );
        assert_eq!(
            rect_sum(&ii, Rect::new(usize::MAX, 0, 1, 1)),
            Err(OpError::OutOfBounds)
        );

        let sq = integral_sq(&img).unwrap();
        assert_eq!(
            rect_sum(&sq, Rect::new(0, 0, 3, 2)),
            Ok(1 + 4 + 9 + 16 + 25 + 36)
        );
        assert_eq!(rect_sum(&sq, Rect::new(2, 0, 1, 2)), Ok(9 + 36));
    }

    #[test]
    fn rect_sums_match_brute_force() {
        let (w, h) = (13, 9);
        let mut state = 12345u32;
        let mut next = || {
            state = state.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            (state >> 16) as u16
        };
        let img = Gray16::from_vec(w, h, (0..w * h).map(|_| next()).collect()).unwrap();
        let ii = integral(&img).unwrap();
        let sq = integral_sq(&img).unwrap();
        for y0 in 0..=h {
            for y1 in y0..=h {
                for x0 in 0..=w {
                    for x1 in x0..=w {
                        let (mut s, mut s2) = (0u64, 0u64);
                        for y in y0..y1 {
                            for x in x0..x1 {
                                let v = u64::from(img.get(x, y));
                                s += v;
                                s2 += v * v;
                            }
                        }
                        let r = Rect::new(x0, y0, x1 - x0, y1 - y0);
                        assert_eq!(rect_sum(&ii, r), Ok(s));
                        assert_eq!(rect_sum(&sq, r), Ok(s2));
                    }
                }
            }
        }
    }

    #[test]
    fn mask_integral_counts_ones_and_errors() {
        let m = Mask::from_vec(3, 2, vec![1, 0, 1, 1, 1, 0]).unwrap();
        let ii = integral(&m).unwrap();
        assert_eq!(rect_sum(&ii, Rect::new(0, 0, 3, 2)), Ok(4));
        assert_eq!(rect_sum(&ii, Rect::new(0, 1, 2, 1)), Ok(2));
        let empty: Gray8 = Image::new(0, 0);
        assert_eq!(integral(&empty), Err(OpError::Empty));
        assert_eq!(integral_sq(&empty), Err(OpError::Empty));
        // u64 제곱이 넘치면 오류
        let big = Image::<u64>::from_vec(1, 1, vec![u64::MAX]).unwrap();
        assert_eq!(integral(&big).map(|i| i.data[3]), Ok(u64::MAX));
        assert_eq!(integral_sq(&big), Err(OpError::TooLarge));
        let two = Image::<u64>::from_vec(2, 1, vec![u64::MAX, 1]).unwrap();
        assert_eq!(integral(&two), Err(OpError::TooLarge));
    }
}
