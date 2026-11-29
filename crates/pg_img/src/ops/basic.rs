//! 자르기, 붙이기, 뒤집기, 박스 평균 축소, 행 합·열 합.

use super::{OpError, Rect, alloc, check};
use crate::{GrayF32, Image};

/// 영상에서 직사각형 `r`을 잘라 새 영상으로 돌려준다.
///
/// 오류: `r`의 폭이나 높이가 0이면 [`OpError::Empty`], `r`이 영상 밖으로 나가면 [`OpError::OutOfBounds`].
pub fn crop<T: Copy>(img: &Image<T>, r: Rect) -> Result<Image<T>, OpError> {
    check(img)?;
    if r.w == 0 || r.h == 0 {
        return Err(OpError::Empty);
    }
    let x1 = r.x1().ok_or(OpError::OutOfBounds)?;
    let y1 = r.y1().ok_or(OpError::OutOfBounds)?;
    if x1 > img.w || y1 > img.h {
        return Err(OpError::OutOfBounds);
    }
    let n = r.w.checked_mul(r.h).ok_or(OpError::TooLarge)?;
    let mut data: Vec<T> = Vec::new();
    data.try_reserve_exact(n).map_err(|_| OpError::TooLarge)?;
    for y in r.y..y1 {
        data.extend_from_slice(&img.data[y * img.w + r.x..y * img.w + x1]);
    }
    Ok(Image {
        w: r.w,
        h: r.h,
        data,
    })
}

/// `src`를 `dst`의 `(x, y)` 자리(왼쪽 위 기준)에 덮어쓴다.
///
/// `src`가 `dst` 안에 통째로 들어가야 한다. 한 화소라도 밖으로 나가면 [`OpError::OutOfBounds`]를 돌려주고
/// `dst`는 바꾸지 않는다.
pub fn paste<T: Copy>(
    dst: &mut Image<T>,
    src: &Image<T>,
    x: usize,
    y: usize,
) -> Result<(), OpError> {
    check(dst)?;
    check(src)?;
    let x1 = x.checked_add(src.w).ok_or(OpError::OutOfBounds)?;
    let y1 = y.checked_add(src.h).ok_or(OpError::OutOfBounds)?;
    if x1 > dst.w || y1 > dst.h {
        return Err(OpError::OutOfBounds);
    }
    let dw = dst.w;
    for (sy, row) in src.data.chunks_exact(src.w).enumerate() {
        let at = (y + sy) * dw + x;
        dst.data[at..at + src.w].copy_from_slice(row);
    }
    Ok(())
}

/// 좌우로 뒤집은 영상(왼쪽 열이 오른쪽으로 간다). 화소 `(x, y)`가 `(w-1-x, y)`로 간다.
pub fn flip_horizontal<T: Copy>(img: &Image<T>) -> Result<Image<T>, OpError> {
    check(img)?;
    let mut data: Vec<T> = Vec::new();
    data.try_reserve_exact(img.data.len())
        .map_err(|_| OpError::TooLarge)?;
    for row in img.data.chunks_exact(img.w) {
        data.extend(row.iter().rev().copied());
    }
    Ok(Image {
        w: img.w,
        h: img.h,
        data,
    })
}

/// 상하로 뒤집은 영상(맨 위 행이 맨 아래로 간다). 화소 `(x, y)`가 `(x, h-1-y)`로 간다.
pub fn flip_vertical<T: Copy>(img: &Image<T>) -> Result<Image<T>, OpError> {
    check(img)?;
    let mut data: Vec<T> = Vec::new();
    data.try_reserve_exact(img.data.len())
        .map_err(|_| OpError::TooLarge)?;
    for row in img.data.chunks_exact(img.w).rev() {
        data.extend_from_slice(row);
    }
    Ok(Image {
        w: img.w,
        h: img.h,
        data,
    })
}

/// 정수 배율 `factor`로 줄인다. 결과의 화소 하나는 원본의 `factor x factor` 상자의 평균이다.
///
/// - 결과 크기는 `ceil(w / factor) x ceil(h / factor)`. 결과 화소 `(X, Y)`는 원본의
///   `X*factor .. (X+1)*factor`열, `Y*factor .. (Y+1)*factor`행을 덮는다.
/// - 오른쪽·아래쪽 끝에서 상자가 영상 밖으로 나가면 영상 안에 있는 화소만으로 평균을 낸다.
/// - 반올림: 정수 나눗셈 `(합 + 화소 수 / 2) / 화소 수`. 곧 가장 가까운 정수로, 딱 절반이면 **올린다**.
/// - `factor == 1`이면 그대로 복사한다.
///
/// `Gray8`, `Gray16`에 쓴다. 오류: `factor == 0`이면 [`OpError::BadParam`].
pub fn resize_box<T>(img: &Image<T>, factor: usize) -> Result<Image<T>, OpError>
where
    T: Copy + Into<u64> + TryFrom<u64>,
{
    check(img)?;
    if factor == 0 {
        return Err(OpError::BadParam("축소 배율은 1 이상이어야 합니다"));
    }
    let (w, h) = (img.w, img.h);
    let ow = (w - 1) / factor + 1;
    let oh = (h - 1) / factor + 1;
    let mut out = alloc(ow, oh, img.data[0])?;
    let mut acc: Vec<u64> = vec![0; ow];
    let last_cols = (w - (ow - 1) * factor) as u64;
    for oy in 0..oh {
        let y0 = oy * factor;
        let y1 = y0.saturating_add(factor).min(h);
        acc.fill(0);
        for row in img.data[y0 * w..y1 * w].chunks_exact(w) {
            for (a, block) in acc.iter_mut().zip(row.chunks(factor)) {
                for &v in block {
                    *a = a.checked_add(v.into()).ok_or(OpError::TooLarge)?;
                }
            }
        }
        let rows = (y1 - y0) as u64;
        for (ox, &sum) in acc.iter().enumerate() {
            let cols = if ox + 1 == ow {
                last_cols
            } else {
                factor as u64
            };
            let count = rows * cols;
            let mean = sum.checked_add(count / 2).ok_or(OpError::TooLarge)? / count;
            // 평균은 입력 값의 범위를 넘지 않으므로 변환은 실패하지 않는다.
            out.data[oy * ow + ox] = T::try_from(mean).map_err(|_| OpError::TooLarge)?;
        }
    }
    Ok(out)
}

/// 행마다 화소 값의 합(길이 `h`, 위에서 아래로). 가로 방향으로 눌러 본 세로 프로파일이다.
///
/// 정수 영상(`Gray8`, `Gray16`, `Mask`, `Labels`)에 쓴다. 합이 `u64`를 넘치면 [`OpError::TooLarge`].
pub fn row_sums<T: Copy + Into<u64>>(img: &Image<T>) -> Result<Vec<u64>, OpError> {
    check(img)?;
    let mut sums: Vec<u64> = Vec::with_capacity(img.h);
    for row in img.data.chunks_exact(img.w) {
        let mut s = 0u64;
        for &v in row {
            s = s.checked_add(v.into()).ok_or(OpError::TooLarge)?;
        }
        sums.push(s);
    }
    Ok(sums)
}

/// 열마다 화소 값의 합(길이 `w`, 왼쪽에서 오른쪽으로). 세로 방향으로 눌러 본 가로 프로파일이다.
///
/// 정수 영상에 쓴다. 합이 `u64`를 넘치면 [`OpError::TooLarge`].
pub fn col_sums<T: Copy + Into<u64>>(img: &Image<T>) -> Result<Vec<u64>, OpError> {
    check(img)?;
    let mut sums: Vec<u64> = vec![0; img.w];
    for row in img.data.chunks_exact(img.w) {
        for (s, &v) in sums.iter_mut().zip(row) {
            *s = s.checked_add(v.into()).ok_or(OpError::TooLarge)?;
        }
    }
    Ok(sums)
}

/// 실수 영상의 행 합(길이 `h`). `f64`로, 한 행 안에서 왼쪽부터 차례로 더한다. NaN은 그대로 퍼진다.
pub fn row_sums_f32(img: &GrayF32) -> Result<Vec<f64>, OpError> {
    check(img)?;
    Ok(img
        .data
        .chunks_exact(img.w)
        .map(|row| {
            let mut s = 0.0f64;
            for &v in row {
                s += f64::from(v);
            }
            s
        })
        .collect())
}

/// 실수 영상의 열 합(길이 `w`). `f64`로, 한 열 안에서 위부터 차례로 더한다. NaN은 그대로 퍼진다.
pub fn col_sums_f32(img: &GrayF32) -> Result<Vec<f64>, OpError> {
    check(img)?;
    let mut sums: Vec<f64> = vec![0.0; img.w];
    for row in img.data.chunks_exact(img.w) {
        for (s, &v) in sums.iter_mut().zip(row) {
            *s += f64::from(v);
        }
    }
    Ok(sums)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Gray8, Gray16};

    fn ramp(w: usize, h: usize) -> Gray8 {
        Gray8::from_vec(w, h, (0..w * h).map(|i| i as u8).collect()).unwrap()
    }

    #[test]
    fn crop_and_paste_round_trip() {
        let img = ramp(5, 4);
        let c = crop(&img, Rect::new(1, 2, 3, 2)).unwrap();
        assert_eq!((c.w, c.h), (3, 2));
        assert_eq!(c.data, vec![11, 12, 13, 16, 17, 18]);
        // 전체를 자르면 같은 영상
        assert_eq!(crop(&img, Rect::new(0, 0, 5, 4)).unwrap(), img);
        // 붙이기
        let mut canvas: Gray8 = Image::new(5, 4);
        paste(&mut canvas, &c, 2, 1).unwrap();
        #[rustfmt::skip]
        let want = vec![
            0, 0,  0,  0,  0,
            0, 0, 11, 12, 13,
            0, 0, 16, 17, 18,
            0, 0,  0,  0,  0,
        ];
        assert_eq!(canvas.data, want);
        // 잘랐던 자리에 다시 붙이면 원본 그대로
        let mut back = img.clone();
        paste(&mut back, &c, 1, 2).unwrap();
        assert_eq!(back, img);
    }

    #[test]
    fn crop_and_paste_errors() {
        let img = ramp(5, 4);
        assert_eq!(crop(&img, Rect::new(0, 0, 0, 2)), Err(OpError::Empty));
        assert_eq!(crop(&img, Rect::new(0, 0, 2, 0)), Err(OpError::Empty));
        assert_eq!(crop(&img, Rect::new(3, 0, 3, 1)), Err(OpError::OutOfBounds));
        assert_eq!(crop(&img, Rect::new(0, 3, 1, 2)), Err(OpError::OutOfBounds));
        assert_eq!(
            crop(&img, Rect::new(usize::MAX, 0, 2, 1)),
            Err(OpError::OutOfBounds)
        );
        assert_eq!(
            crop(&img, Rect::new(0, 0, usize::MAX, usize::MAX)),
            Err(OpError::OutOfBounds)
        );
        let empty: Gray8 = Image::new(0, 0);
        assert_eq!(crop(&empty, Rect::new(0, 0, 1, 1)), Err(OpError::Empty));

        let mut canvas: Gray8 = Image::new(5, 4);
        let before = canvas.clone();
        let piece = ramp(3, 2);
        assert_eq!(paste(&mut canvas, &piece, 3, 0), Err(OpError::OutOfBounds));
        assert_eq!(paste(&mut canvas, &piece, 0, 3), Err(OpError::OutOfBounds));
        assert_eq!(
            paste(&mut canvas, &piece, usize::MAX, 0),
            Err(OpError::OutOfBounds)
        );
        assert_eq!(paste(&mut canvas, &empty, 0, 0), Err(OpError::Empty));
        assert_eq!(canvas, before);
        assert_eq!(paste(&mut canvas, &piece, 2, 2), Ok(()));
    }

    #[test]
    fn flips() {
        let img = ramp(3, 2); // 0 1 2 / 3 4 5
        assert_eq!(flip_horizontal(&img).unwrap().data, vec![2, 1, 0, 5, 4, 3]);
        assert_eq!(flip_vertical(&img).unwrap().data, vec![3, 4, 5, 0, 1, 2]);
        assert_eq!(
            flip_horizontal(&flip_horizontal(&img).unwrap()).unwrap(),
            img
        );
        assert_eq!(flip_vertical(&flip_vertical(&img).unwrap()).unwrap(), img);
        let empty: Gray8 = Image::new(3, 0);
        assert_eq!(flip_horizontal(&empty), Err(OpError::Empty));
        assert_eq!(flip_vertical(&empty), Err(OpError::Empty));
    }

    #[test]
    fn resize_box_rounding_and_edges() {
        // 2x2 상자 평균: (1+2+3+4)/4 = 2.5 → 3(절반은 올림), (0+0+0+1)/4 = 0.25 → 0, (0+1+1+0)/4 = 0.5 → 1
        #[rustfmt::skip]
        let img = Gray8::from_vec(6, 2, vec![
            1, 2, 0, 0, 0, 1,
            3, 4, 0, 1, 1, 0,
        ]).unwrap();
        let out = resize_box(&img, 2).unwrap();
        assert_eq!((out.w, out.h), (3, 1));
        assert_eq!(out.data, vec![3, 0, 1]);

        // 나누어떨어지지 않는 크기: 5x3을 2로 줄이면 3x2. 끝 상자는 있는 화소만으로 평균.
        #[rustfmt::skip]
        let img = Gray8::from_vec(5, 3, vec![
            10, 20, 30, 40, 50,
            10, 20, 30, 40, 51,
            90, 91, 70, 71, 255,
        ]).unwrap();
        let out = resize_box(&img, 2).unwrap();
        assert_eq!((out.w, out.h), (3, 2));
        // (10+20+10+20)/4=15, (30+40+30+40)/4=35, (50+51)/2=50.5→51 / (90+91)/2=90.5→91, (70+71)/2=70.5→71, 255
        assert_eq!(out.data, vec![15, 35, 51, 91, 71, 255]);

        // 배율 1은 복사, 영상보다 큰 배율은 전체 평균 한 화소.
        assert_eq!(resize_box(&img, 1).unwrap(), img);
        let one = resize_box(&img, 100).unwrap();
        assert_eq!((one.w, one.h), (1, 1));
        let sum: u64 = img.data.iter().map(|&v| u64::from(v)).sum();
        assert_eq!(u64::from(one.data[0]), (sum + 7) / 15);
        assert_eq!(resize_box(&img, usize::MAX).unwrap().data, one.data);
        assert_eq!(
            resize_box(&img, 0),
            Err(OpError::BadParam("축소 배율은 1 이상이어야 합니다"))
        );

        // 16비트도 같은 규칙.
        let img16 = Gray16::from_vec(2, 2, vec![65535, 65535, 65535, 65534]).unwrap();
        assert_eq!(resize_box(&img16, 2).unwrap().data, vec![65535]); // 65534.75 → 65535
        let img16 = Gray16::from_vec(2, 2, vec![1000, 1001, 1001, 1001]).unwrap();
        assert_eq!(resize_box(&img16, 2).unwrap().data, vec![1001]); // 1000.75 → 1001
    }

    #[test]
    fn resize_box_matches_brute_force() {
        // 고정 시드 난수 영상에서 정의 그대로 계산한 값과 비교한다.
        let (w, h) = (37, 23);
        let mut state = 0x9E37_79B9_7F4A_7C15u64;
        let mut next = || {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            (state >> 32) as u8
        };
        let img = Gray8::from_vec(w, h, (0..w * h).map(|_| next()).collect()).unwrap();
        for f in [1usize, 2, 3, 4, 5, 7, 16, 23, 37, 40] {
            let out = resize_box(&img, f).unwrap();
            assert_eq!((out.w, out.h), (w.div_ceil(f), h.div_ceil(f)));
            for oy in 0..out.h {
                for ox in 0..out.w {
                    let (mut sum, mut count) = (0u64, 0u64);
                    for y in oy * f..((oy + 1) * f).min(h) {
                        for x in ox * f..((ox + 1) * f).min(w) {
                            sum += u64::from(img.get(x, y));
                            count += 1;
                        }
                    }
                    assert_eq!(
                        u64::from(out.get(ox, oy)),
                        (sum + count / 2) / count,
                        "f={f} ({ox},{oy})"
                    );
                }
            }
        }
    }

    #[test]
    fn projections() {
        let img = ramp(3, 2); // 0 1 2 / 3 4 5
        assert_eq!(row_sums(&img).unwrap(), vec![3, 12]);
        assert_eq!(col_sums(&img).unwrap(), vec![3, 5, 7]);
        let f = GrayF32::from_vec(3, 2, vec![0.5, 1.0, 2.0, -1.0, 0.25, 0.25]).unwrap();
        assert_eq!(row_sums_f32(&f).unwrap(), vec![3.5, -0.5]);
        assert_eq!(col_sums_f32(&f).unwrap(), vec![-0.5, 1.25, 2.25]);
        let empty: Gray8 = Image::new(0, 3);
        assert_eq!(row_sums(&empty), Err(OpError::Empty));
        assert_eq!(col_sums(&empty), Err(OpError::Empty));
        // u64가 넘치면 오류
        let big = Image::<u64>::from_vec(2, 1, vec![u64::MAX, 1]).unwrap();
        assert_eq!(row_sums(&big), Err(OpError::TooLarge));
        assert_eq!(col_sums(&big).unwrap(), vec![u64::MAX, 1]);
    }
}
