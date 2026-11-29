//! 박스 평균과 가우시안 흐림.
//!
//! 모두 정수(고정소수) 연산이고 반올림은 마지막에 한 번만 한다. 그래서 같은 입력이면 어느 PC에서나 같은 값이 나온다.
//!
//! - [`box_mean`], [`box_mean_masked`]: 창 안 화소의 평균. 가로 합과 세로 합을 굴려 구하지만(분리형) 값은
//!   2차원 창의 합을 한 번 나눈 것과 정확히 같다. 반올림은 `floor((2 * 합 + 개수) / (2 * 개수))`,
//!   곧 소수 0.5 이상을 올리는 반올림이다. 창이 영상 밖으로 나가면 영상 안에 있는 화소만으로 평균을 낸다.
//! - [`gaussian_blur`]: 합이 2^15인 정수 kernel을 가로·세로로 적용하고 2^30으로 나누며 0.5 이상을 올린다.
//!   테두리는 가장자리 화소를 되풀이하지 않는 거울 반사(OpenCV의 `BORDER_REFLECT_101`)다.

use crate::exact_exp::exp_neg;
use crate::{FilterError, check_image, check_same_size, try_vec};
use pg_img::{Gray8, Mask};

/// [`gaussian_blur`]에 줄 수 있는 가장 큰 `sigma`.
pub const MAX_GAUSSIAN_SIGMA: f32 = 64.0;

/// 가우시안 kernel 정수 가중치의 합(2^15).
const GAUSS_ONE: u32 = 1 << 15;

/// 박스 평균을 돌려준다.
///
/// 받는 것
/// - `src`: 8비트 회색 영상.
/// - `radius_x`, `radius_y`: 창의 반 크기(화소). 창은 `(2 * radius_x + 1) x (2 * radius_y + 1)`이다.
///   0이면 그 방향으로는 흐리지 않는다. 영상보다 커도 된다(영상 전체 평균이 된다).
///
/// 돌려주는 것
/// - `src`와 크기가 같은 영상. 화소마다 창과 영상이 겹치는 부분의 평균을 `floor((2 * 합 + 개수) / (2 * 개수))`로
///   반올림한 값이다.
/// - 영상이 비었거나 `data` 길이가 맞지 않으면 [`FilterError`].
pub fn box_mean(src: &Gray8, radius_x: usize, radius_y: usize) -> Result<Gray8, FilterError> {
    check_image(src)?;
    box_mean_impl(src, None, radius_x, radius_y)
}

/// mask 안 화소만으로 낸 박스 평균을 돌려준다.
///
/// 받는 것
/// - `src`: 8비트 회색 영상.
/// - `mask`: `src`와 크기가 같은 마스크. 0이 아닌 화소만 평균에 넣는다.
/// - `radius_x`, `radius_y`: 창의 반 크기(화소). [`box_mean`]과 같다.
///
/// 돌려주는 것
/// - `src`와 크기가 같은 영상. 화소마다 창 안에 있는 mask 화소들의 평균(반올림은 [`box_mean`]과 같다)이고,
///   창 안에 mask 화소가 하나도 없으면 `src` 값을 그대로 둔다. mask 밖 화소도 창 안에 mask 화소가 있으면 평균값을 받는다.
/// - 영상이 비었거나 크기가 서로 다르면 [`FilterError`].
pub fn box_mean_masked(
    src: &Gray8,
    mask: &Mask,
    radius_x: usize,
    radius_y: usize,
) -> Result<Gray8, FilterError> {
    check_image(src)?;
    check_image(mask)?;
    check_same_size(src, mask)?;
    box_mean_impl(src, Some(mask), radius_x, radius_y)
}

/// 한 행의 가로 창 합(`sum`)과 창 안 화소 수(`cnt`)를 구한다. mask가 있으면 mask 안 화소만 센다.
fn row_window_sums(
    src: &[u8],
    mask: Option<&[u8]>,
    radius: usize,
    sum: &mut [u32],
    cnt: &mut [u32],
) {
    let w = src.len();
    let value = |i: usize| -> (u32, u32) {
        match mask {
            Some(m) if m[i] == 0 => (0, 0),
            _ => (u32::from(src[i]), 1),
        }
    };
    // x = 0의 창 [0, min(radius, w - 1)]에서 시작해 한 칸씩 굴린다.
    let mut s = 0u32;
    let mut c = 0u32;
    for i in 0..w.min(radius.saturating_add(1)) {
        let (v, n) = value(i);
        s += v;
        c += n;
    }
    for x in 0..w {
        if x > 0 {
            if let Some(add) = x.checked_add(radius).filter(|&i| i < w) {
                let (v, n) = value(add);
                s += v;
                c += n;
            }
            if x > radius {
                let (v, n) = value(x - radius - 1);
                s -= v;
                c -= n;
            }
        }
        sum[x] = s;
        cnt[x] = c;
    }
}

fn box_mean_impl(
    src: &Gray8,
    mask: Option<&Mask>,
    radius_x: usize,
    radius_y: usize,
) -> Result<Gray8, FilterError> {
    let (w, h) = (src.w, src.h);
    let mut out = try_vec(src.data.len(), 0u8)?;
    // 세로로 굴리는 열 합. 한 행의 가로 합은 그때그때 다시 구한다.
    let mut col_sum = try_vec(w, 0u64)?;
    let mut col_cnt = try_vec(w, 0u64)?;
    let mut row_sum = try_vec(w, 0u32)?;
    let mut row_cnt = try_vec(w, 0u32)?;
    let mask_row = |y: usize| mask.map(|m| &m.data[y * w..(y + 1) * w]);
    let mut apply = |y: usize, add: bool, col_sum: &mut [u64], col_cnt: &mut [u64]| {
        row_window_sums(
            &src.data[y * w..(y + 1) * w],
            mask_row(y),
            radius_x,
            &mut row_sum,
            &mut row_cnt,
        );
        for (((cs, cc), &rs), &rc) in col_sum
            .iter_mut()
            .zip(col_cnt.iter_mut())
            .zip(&row_sum)
            .zip(&row_cnt)
        {
            if add {
                *cs += u64::from(rs);
                *cc += u64::from(rc);
            } else {
                *cs -= u64::from(rs);
                *cc -= u64::from(rc);
            }
        }
    };
    for y in 0..h.min(radius_y.saturating_add(1)) {
        apply(y, true, &mut col_sum, &mut col_cnt);
    }
    for y in 0..h {
        if y > 0 {
            if let Some(add) = y.checked_add(radius_y).filter(|&i| i < h) {
                apply(add, true, &mut col_sum, &mut col_cnt);
            }
            if y > radius_y {
                apply(y - radius_y - 1, false, &mut col_sum, &mut col_cnt);
            }
        }
        let src_row = &src.data[y * w..(y + 1) * w];
        let out_row = &mut out[y * w..(y + 1) * w];
        for (((o, &v), &s), &n) in out_row.iter_mut().zip(src_row).zip(&col_sum).zip(&col_cnt) {
            *o = if n == 0 {
                v
            } else {
                ((2 * s + n) / (2 * n)).min(255) as u8
            };
        }
    }
    Ok(Gray8 { w, h, data: out })
}

/// 가우시안 kernel의 반 크기와 정수 가중치(가운데부터 바깥으로, 길이 `반 크기 + 1`)를 만든다.
///
/// 반 크기는 `ceil(3 * sigma)`(최소 1)이다. 가중치는 `exp(-i^2 / (2 sigma^2))`를 합이 2^15가 되게 나눈 값을
/// 내림한 정수이고, 내림으로 모자란 만큼은 소수 부분이 큰 칸부터 1씩 올려 합을 정확히 2^15로 맞춘다.
fn gaussian_kernel(sigma: f32) -> Vec<u32> {
    let s = f64::from(sigma);
    let radius = ((3.0 * s).ceil() as usize).max(1);
    let raw: Vec<f64> = (0..=radius)
        .map(|i| exp_neg(-((i * i) as f64) / (2.0 * s * s)))
        .collect();
    // 더하는 순서를 고정한다: 바깥에서 가운데로.
    let total = raw.iter().skip(1).rev().fold(0.0, |acc, &v| acc + 2.0 * v) + raw[0];
    let ideal: Vec<f64> = raw
        .iter()
        .map(|&v| v / total * f64::from(GAUSS_ONE))
        .collect();
    // 먼저 모두 내림하고, 모자란 만큼을 소수 부분이 큰 칸부터 1씩 올린다(같으면 가운데에 가까운 칸 먼저).
    let mut kernel: Vec<u32> = ideal.iter().map(|&v| v.floor() as u32).collect();
    let used = kernel[0] + kernel.iter().skip(1).map(|&v| 2 * v).sum::<u32>();
    let mut missing = GAUSS_ONE.saturating_sub(used);
    let mut order: Vec<usize> = (1..=radius).collect();
    order.sort_by(|&a, &b| {
        let (fa, fb) = (ideal[a] - ideal[a].floor(), ideal[b] - ideal[b].floor());
        fb.total_cmp(&fa).then(a.cmp(&b))
    });
    // 옆 칸은 좌우 두 번 쓰이므로 하나를 올릴 때마다 합이 2 늘어난다. 홀수로 남는 1은 가운데에 넣는다.
    for &i in &order {
        if missing < 2 {
            break;
        }
        kernel[i] += 1;
        missing -= 2;
    }
    kernel[0] += missing;
    kernel
}

/// 가우시안 흐림을 돌려준다.
///
/// 받는 것
/// - `src`: 8비트 회색 영상.
/// - `sigma`: 표준편차(화소). 0보다 크고 [`MAX_GAUSSIAN_SIGMA`] 이하.
///
/// 돌려주는 것
/// - `src`와 크기가 같은 영상. kernel 반 크기는 `ceil(3 * sigma)`이고 테두리는 거울 반사(`BORDER_REFLECT_101`)다.
///   합이 2^15인 정수 kernel을 가로·세로로 곱해 더한 뒤 `floor((합 + 2^29) / 2^30)`으로 한 번만 반올림한다.
/// - 영상이 비었거나 `sigma`가 범위를 벗어나면 [`FilterError`].
pub fn gaussian_blur(src: &Gray8, sigma: f32) -> Result<Gray8, FilterError> {
    check_image(src)?;
    if !(sigma.is_finite() && sigma > 0.0 && sigma <= MAX_GAUSSIAN_SIGMA) {
        return Err(FilterError::BadParam {
            name: "sigma",
            reason: format!("0보다 크고 {MAX_GAUSSIAN_SIGMA} 이하여야 합니다(받은 값 {sigma})."),
        });
    }
    let (w, h) = (src.w, src.h);
    let kernel = gaussian_kernel(sigma);
    let radius = kernel.len() - 1;
    // 반사한 색인을 미리 구해 둔다: taps_x[x * (2r+1) + k]는 x - r + k를 접은 열 번호.
    let reflect_table = |len: usize| -> Vec<usize> {
        (0..len + 2 * radius)
            .map(|i| crate::reflect101(i as isize - radius as isize, len))
            .collect()
    };
    let cols = reflect_table(w);
    let rows = reflect_table(h);
    let weight = |k: usize| -> u32 { kernel[k.abs_diff(radius)] };

    // 가로: 화소값 * 가중치의 합(최대 255 * 2^15).
    let mut horiz = try_vec(src.data.len(), 0u32)?;
    for (src_row, dst_row) in src.data.chunks_exact(w).zip(horiz.chunks_exact_mut(w)) {
        for (x, d) in dst_row.iter_mut().enumerate() {
            let mut acc = 0u32;
            for (k, &c) in cols[x..x + 2 * radius + 1].iter().enumerate() {
                acc += weight(k) * u32::from(src_row[c]);
            }
            *d = acc;
        }
    }
    // 세로: 가로 합 * 가중치의 합(최대 255 * 2^30)을 2^30으로 나눈다.
    let mut out = try_vec(src.data.len(), 0u8)?;
    let mut acc_row = try_vec(w, 0u64)?;
    for (y, out_row) in out.chunks_exact_mut(w).enumerate() {
        acc_row.fill(0);
        for (k, &r) in rows[y..y + 2 * radius + 1].iter().enumerate() {
            let wk = u64::from(weight(k));
            for (a, &v) in acc_row.iter_mut().zip(&horiz[r * w..(r + 1) * w]) {
                *a += wk * u64::from(v);
            }
        }
        for (o, &a) in out_row.iter_mut().zip(&acc_row) {
            *o = ((a + (1u64 << 29)) >> 30).min(255) as u8;
        }
    }
    Ok(Gray8 { w, h, data: out })
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Rng(u64);

    impl Rng {
        fn next(&mut self) -> u64 {
            self.0 ^= self.0 >> 12;
            self.0 ^= self.0 << 25;
            self.0 ^= self.0 >> 27;
            self.0.wrapping_mul(0x2545_F491_4F6C_DD1D)
        }
        fn byte(&mut self) -> u8 {
            (self.next() >> 40) as u8
        }
    }

    fn random_image(rng: &mut Rng, w: usize, h: usize) -> Gray8 {
        Gray8 {
            w,
            h,
            data: (0..w * h).map(|_| rng.byte()).collect(),
        }
    }

    fn random_mask(rng: &mut Rng, w: usize, h: usize, zero_one_in: u64) -> Mask {
        Mask {
            w,
            h,
            data: (0..w * h)
                .map(|_| u8::from(!rng.next().is_multiple_of(zero_one_in)))
                .collect(),
        }
    }

    /// 정의 그대로 계산한 박스 평균.
    fn box_mean_naive(src: &Gray8, mask: Option<&Mask>, rx: usize, ry: usize) -> Gray8 {
        let mut out = src.clone();
        for y in 0..src.h {
            for x in 0..src.w {
                let (mut s, mut n) = (0u64, 0u64);
                for yy in y.saturating_sub(ry)..=(y + ry).min(src.h - 1) {
                    for xx in x.saturating_sub(rx)..=(x + rx).min(src.w - 1) {
                        if mask.is_none_or(|m| m.data[yy * src.w + xx] != 0) {
                            s += u64::from(src.data[yy * src.w + xx]);
                            n += 1;
                        }
                    }
                }
                if n > 0 {
                    out.data[y * src.w + x] = ((2 * s + n) / (2 * n)) as u8;
                }
            }
        }
        out
    }

    #[test]
    fn box_mean_matches_definition() {
        let mut rng = Rng(11);
        for &(w, h, rx, ry) in &[
            (1, 1, 3, 3),
            (7, 5, 1, 1),
            (16, 9, 2, 0),
            (9, 16, 0, 3),
            (20, 13, 4, 6),
            (5, 4, 40, 40),
            (31, 2, 3, 1),
        ] {
            let src = random_image(&mut rng, w, h);
            assert_eq!(
                box_mean(&src, rx, ry).unwrap(),
                box_mean_naive(&src, None, rx, ry),
                "{w}x{h} r=({rx},{ry})"
            );
        }
    }

    #[test]
    fn box_mean_rounds_half_up_and_keeps_identity() {
        // 창 [0, 1]의 평균 0.5는 1로 올라간다.
        let src = Gray8 {
            w: 2,
            h: 1,
            data: vec![0, 1],
        };
        assert_eq!(box_mean(&src, 1, 0).unwrap().data, vec![1, 1]);
        let mut rng = Rng(5);
        let img = random_image(&mut rng, 12, 7);
        assert_eq!(box_mean(&img, 0, 0).unwrap(), img);
        // 반 크기가 영상보다 훨씬 커도 넘치지 않고 전체 평균이 된다.
        let all = box_mean(&img, usize::MAX, usize::MAX).unwrap();
        assert!(all.data.iter().all(|&v| v == all.data[0]));
    }

    #[test]
    fn masked_box_mean_matches_definition() {
        let mut rng = Rng(23);
        for &(w, h, rx, ry, zero_one_in) in &[
            (9, 7, 1, 1, 3),
            (18, 11, 3, 2, 2),
            (6, 20, 2, 5, 5),
            (10, 10, 30, 30, 2),
        ] {
            let src = random_image(&mut rng, w, h);
            let mask = random_mask(&mut rng, w, h, zero_one_in);
            assert_eq!(
                box_mean_masked(&src, &mask, rx, ry).unwrap(),
                box_mean_naive(&src, Some(&mask), rx, ry),
                "{w}x{h} r=({rx},{ry})"
            );
        }
    }

    #[test]
    fn masked_box_mean_special_masks() {
        let mut rng = Rng(31);
        let src = random_image(&mut rng, 14, 9);
        let ones = Mask {
            w: 14,
            h: 9,
            data: vec![1; 14 * 9],
        };
        assert_eq!(
            box_mean_masked(&src, &ones, 2, 3).unwrap(),
            box_mean(&src, 2, 3).unwrap()
        );
        // mask가 비어 있으면 아무것도 바뀌지 않는다.
        let zeros = Mask {
            w: 14,
            h: 9,
            data: vec![0; 14 * 9],
        };
        assert_eq!(box_mean_masked(&src, &zeros, 2, 3).unwrap(), src);
        // 0이 아닌 값은 모두 "안"이다.
        let twos = Mask {
            w: 14,
            h: 9,
            data: vec![2; 14 * 9],
        };
        assert_eq!(
            box_mean_masked(&src, &twos, 2, 3).unwrap(),
            box_mean(&src, 2, 3).unwrap()
        );
    }

    #[test]
    fn gaussian_kernel_sums_to_one() {
        for sigma in [0.3f32, 0.5, 1.0, 1.4, 2.0, 5.5, 20.0, MAX_GAUSSIAN_SIGMA] {
            let kernel = gaussian_kernel(sigma);
            assert_eq!(
                kernel.len(),
                ((3.0 * f64::from(sigma)).ceil() as usize).max(1) + 1
            );
            let total: u32 = kernel[0] + kernel.iter().skip(1).map(|&v| 2 * v).sum::<u32>();
            assert_eq!(total, GAUSS_ONE, "sigma={sigma}");
            // 올림 때문에 이웃 칸과 1까지 뒤집힐 수 있지만 그 이상은 아니다.
            assert!(kernel.windows(2).all(|p| p[0] + 1 >= p[1]), "sigma={sigma}");
        }
    }

    #[test]
    fn gaussian_blur_is_close_to_float_reference() {
        let mut rng = Rng(77);
        for &(w, h, sigma) in &[
            (17usize, 12usize, 1.0f32),
            (9, 20, 1.4),
            (30, 8, 2.5),
            (3, 3, 2.0),
            (1, 5, 1.0),
        ] {
            let src = random_image(&mut rng, w, h);
            let got = gaussian_blur(&src, sigma).unwrap();
            let s = f64::from(sigma);
            let r = (3.0 * s).ceil() as isize;
            let g: Vec<f64> = (-r..=r)
                .map(|i| (-((i * i) as f64) / (2.0 * s * s)).exp())
                .collect();
            let total: f64 = g.iter().sum();
            for y in 0..h {
                for x in 0..w {
                    let mut acc = 0.0;
                    for (j, gy) in g.iter().enumerate() {
                        let yy = crate::reflect101(y as isize + j as isize - r, h);
                        for (i, gx) in g.iter().enumerate() {
                            let xx = crate::reflect101(x as isize + i as isize - r, w);
                            acc += gy * gx * f64::from(src.data[yy * w + xx]);
                        }
                    }
                    let expected = acc / (total * total);
                    let diff = (f64::from(got.data[y * w + x]) - expected).abs();
                    assert!(diff <= 0.75, "{w}x{h} sigma={sigma} ({x},{y}): {diff}");
                }
            }
        }
    }

    #[test]
    fn gaussian_blur_keeps_constant_image() {
        let src = Gray8 {
            w: 13,
            h: 6,
            data: vec![201; 13 * 6],
        };
        assert_eq!(gaussian_blur(&src, 3.0).unwrap(), src);
    }

    #[test]
    fn rejects_bad_input_without_panicking() {
        let ok = Gray8 {
            w: 3,
            h: 3,
            data: vec![9; 9],
        };
        let empty = Gray8 {
            w: 0,
            h: 0,
            data: vec![],
        };
        let short = Gray8 {
            w: 3,
            h: 3,
            data: vec![9; 8],
        };
        assert_eq!(box_mean(&empty, 1, 1), Err(FilterError::EmptyImage));
        assert_eq!(
            box_mean(&short, 1, 1),
            Err(FilterError::BadImage { w: 3, h: 3, len: 8 })
        );
        assert_eq!(gaussian_blur(&empty, 1.0), Err(FilterError::EmptyImage));
        let other = Mask {
            w: 3,
            h: 2,
            data: vec![1; 6],
        };
        assert_eq!(
            box_mean_masked(&ok, &other, 1, 1),
            Err(FilterError::SizeMismatch {
                w: 3,
                h: 3,
                other_w: 3,
                other_h: 2
            })
        );
        let bad_mask = Mask {
            w: 3,
            h: 3,
            data: vec![1; 5],
        };
        assert!(matches!(
            box_mean_masked(&ok, &bad_mask, 1, 1),
            Err(FilterError::BadImage { .. })
        ));
        for sigma in [0.0, -1.0, f32::NAN, f32::INFINITY, MAX_GAUSSIAN_SIGMA * 2.0] {
            assert!(matches!(
                gaussian_blur(&ok, sigma),
                Err(FilterError::BadParam { name: "sigma", .. })
            ));
        }
    }
}
