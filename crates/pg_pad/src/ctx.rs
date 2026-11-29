//! 영상과 적분 영상을 묶은 작업 문맥. 상자 평균과 부화소 표본을 빠르게 구한다.

use pg_img::Gray8;

/// 다룰 수 있는 최대 화소 수. 이보다 크면 찾지 않고 "찾지 못함"으로 돌려준다(적분 영상 할당의 상한).
pub(crate) const MAX_PIXELS: usize = 200_000_000;

/// 영상과 그 적분 영상.
pub(crate) struct Ctx<'a> {
    /// 원본 영상.
    pub img: &'a Gray8,
    /// 폭.
    pub w: usize,
    /// 높이.
    pub h: usize,
    /// 적분 영상. 크기는 `(w + 1) * (h + 1)`, `ii[y * (w + 1) + x]`는 `[0, x) x [0, y)`의 합이다.
    ii: Vec<u64>,
}

impl<'a> Ctx<'a> {
    /// 적분 영상을 만든다. 영상이 비었거나, 자료 길이가 맞지 않거나, 너무 크면 `None`.
    pub fn new(img: &'a Gray8) -> Option<Ctx<'a>> {
        let (w, h) = (img.w, img.h);
        let n = w.checked_mul(h)?;
        if n == 0 || n != img.data.len() || n > MAX_PIXELS {
            return None;
        }
        let stride = w + 1;
        let total = stride.checked_mul(h + 1)?;
        let mut ii = vec![0u64; total];
        for y in 0..h {
            let mut acc = 0u64;
            let src = &img.data[y * w..(y + 1) * w];
            let (prev, cur) = ii.split_at_mut((y + 1) * stride);
            let prev = &prev[y * stride..];
            for x in 0..w {
                acc += u64::from(src[x]);
                cur[x + 1] = prev[x + 1] + acc;
            }
        }
        Some(Ctx { img, w, h, ii })
    }

    /// `[x0, x1) x [y0, y1)`의 합. 범위는 영상 안이고 `x0 <= x1`, `y0 <= y1`이어야 한다.
    #[inline]
    fn sum(&self, x0: usize, y0: usize, x1: usize, y1: usize) -> u64 {
        let s = self.w + 1;
        self.ii[y1 * s + x1] + self.ii[y0 * s + x0] - self.ii[y0 * s + x1] - self.ii[y1 * s + x0]
    }

    /// `[x0, x1) x [y0, y1)`의 평균. 범위를 영상 안으로 잘라 계산하고, 남는 화소가 없으면 `None`.
    #[inline]
    pub fn mean(&self, x0: isize, y0: isize, x1: isize, y1: isize) -> Option<f64> {
        let cx0 = x0.clamp(0, self.w as isize) as usize;
        let cx1 = x1.clamp(0, self.w as isize) as usize;
        let cy0 = y0.clamp(0, self.h as isize) as usize;
        let cy1 = y1.clamp(0, self.h as isize) as usize;
        if cx1 <= cx0 || cy1 <= cy0 {
            return None;
        }
        let n = ((cx1 - cx0) * (cy1 - cy0)) as f64;
        Some(self.sum(cx0, cy0, cx1, cy1) as f64 / n)
    }

    /// 행 `y`에서 연속 좌표 `x`의 밝기(이웃한 두 화소 중심 사이를 선형 보간, 테두리 밖은 끝 화소 값).
    #[inline]
    pub fn sample_h(&self, x: f64, y: usize) -> f32 {
        let row = &self.img.data[y * self.w..(y + 1) * self.w];
        let f = x - 0.5;
        if f.is_nan() || f <= 0.0 {
            return f32::from(row[0]);
        }
        let last = self.w - 1;
        if f >= last as f64 {
            return f32::from(row[last]);
        }
        let i = f as usize;
        let t = (f - i as f64) as f32;
        let a = f32::from(row[i]);
        let b = f32::from(row[i + 1]);
        a + (b - a) * t
    }

    /// 열 `x`에서 연속 좌표 `y`의 밝기(선형 보간, 테두리 밖은 끝 화소 값).
    #[inline]
    pub fn sample_v(&self, x: usize, y: f64) -> f32 {
        let f = y - 0.5;
        if f.is_nan() || f <= 0.0 {
            return f32::from(self.img.data[x]);
        }
        let last = self.h - 1;
        if f >= last as f64 {
            return f32::from(self.img.data[last * self.w + x]);
        }
        let i = f as usize;
        let t = (f - i as f64) as f32;
        let a = f32::from(self.img.data[i * self.w + x]);
        let b = f32::from(self.img.data[(i + 1) * self.w + x]);
        a + (b - a) * t
    }

    /// 밝기 분포의 `lo`, `hi` 분위(0~1)에 해당하는 값.
    pub fn percentiles(&self, lo: f64, hi: f64) -> (f64, f64) {
        let mut hist = [0u64; 256];
        for &v in &self.img.data {
            hist[v as usize] += 1;
        }
        let n = self.img.data.len() as f64;
        let pick = |q: f64| -> f64 {
            let target = (q.clamp(0.0, 1.0) * n).ceil().max(1.0) as u64;
            let mut acc = 0u64;
            for (v, &c) in hist.iter().enumerate() {
                acc += c;
                if acc >= target {
                    return v as f64;
                }
            }
            255.0
        };
        (pick(lo), pick(hi))
    }
}

/// 중앙값. 빈 목록이면 0. 순서를 바꾼다.
pub(crate) fn median(v: &mut [f64]) -> f64 {
    quantile(v, 0.5)
}

/// 분위수(0~1, 가장 가까운 순위). 빈 목록이면 0. 순서를 바꾼다. NaN은 없어야 한다.
pub(crate) fn quantile(v: &mut [f64], q: f64) -> f64 {
    if v.is_empty() {
        return 0.0;
    }
    v.sort_by(|a, b| a.total_cmp(b));
    let idx = ((v.len() - 1) as f64 * q.clamp(0.0, 1.0)).round() as usize;
    v[idx.min(v.len() - 1)]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn integral_means_match_direct_sums() {
        let (w, h) = (7usize, 5usize);
        let data: Vec<u8> = (0..w * h).map(|i| (i * 37 % 251) as u8).collect();
        let img = Gray8::from_vec(w, h, data.clone()).unwrap();
        let ctx = Ctx::new(&img).unwrap();
        let mut direct = 0u64;
        for y in 1..4 {
            for x in 2..6 {
                direct += u64::from(data[y * w + x]);
            }
        }
        assert_eq!(ctx.mean(2, 1, 6, 4), Some(direct as f64 / 12.0));
        assert_eq!(ctx.mean(3, 3, 3, 4), None);
        // 영상 밖으로 나간 범위는 잘라서 계산한다.
        assert_eq!(ctx.mean(-5, -5, 1, 1), Some(f64::from(data[0])));
    }

    #[test]
    fn samples_interpolate_between_pixel_centers() {
        let img = Gray8::from_vec(3, 2, vec![0, 10, 20, 100, 110, 120]).unwrap();
        let ctx = Ctx::new(&img).unwrap();
        assert_eq!(ctx.sample_h(0.5, 0), 0.0);
        assert_eq!(ctx.sample_h(1.0, 0), 5.0);
        assert_eq!(ctx.sample_h(-3.0, 0), 0.0);
        assert_eq!(ctx.sample_h(99.0, 1), 120.0);
        assert_eq!(ctx.sample_v(1, 1.0), 60.0);
        assert_eq!(ctx.sample_v(1, f64::NAN), 10.0);
    }

    #[test]
    fn rejects_bad_images() {
        let empty = Gray8 {
            w: 0,
            h: 0,
            data: vec![],
        };
        assert!(Ctx::new(&empty).is_none());
        let broken = Gray8 {
            w: 4,
            h: 4,
            data: vec![0; 3],
        };
        assert!(Ctx::new(&broken).is_none());
    }
}
