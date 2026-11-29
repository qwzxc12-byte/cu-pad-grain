//! 행 단위 run-length 압축: 번호 지도와 마스크를 메모리를 덜 쓰게 보관한다.
//!
//! 행마다 "같은 값이 이어진 구간(값, 길이)"을 왼쪽부터 적는다. 행 경계에서는 구간을 반드시 끊으므로
//! 행 하나만 풀 수도 있다. grain 지도는 한 행에 구간이 수십 개뿐이라 `u32` 지도의 수십분의 일로 준다.

use pg_img::{Image, Labels, Mask};

/// 행 단위 run-length로 압축한 `u32` 영상(번호 지도 또는 마스크).
///
/// 만들 때 검사하므로 안의 자료는 늘 올바르다(행마다 구간 길이의 합이 `w`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RleImage {
    w: usize,
    h: usize,
    /// `row_start[y]..row_start[y + 1]`이 `y`행의 구간이다. 길이는 `h + 1`.
    row_start: Vec<usize>,
    /// `(값, 길이)` 구간. 길이는 1 이상.
    runs: Vec<(u32, u32)>,
}

impl RleImage {
    /// `u32` 영상을 압축한다. 자료 길이가 `w * h`와 다르면 `None`.
    pub fn from_u32(img: &Image<u32>) -> Option<RleImage> {
        Self::encode(img.w, img.h, &img.data, |v| v)
    }

    /// 번호 지도를 압축한다. 자료 길이가 `w * h`와 다르면 `None`.
    pub fn from_labels(labels: &Labels) -> Option<RleImage> {
        Self::from_u32(labels)
    }

    /// 마스크를 압축한다. 0이 아닌 값은 1로 적는다. 자료 길이가 `w * h`와 다르면 `None`.
    pub fn from_mask(mask: &Mask) -> Option<RleImage> {
        Self::encode(mask.w, mask.h, &mask.data, |v| u32::from(v != 0))
    }

    fn encode<T: Copy>(w: usize, h: usize, data: &[T], f: impl Fn(T) -> u32) -> Option<RleImage> {
        if w.checked_mul(h)? != data.len() || u32::try_from(w).is_err() {
            return None;
        }
        let mut row_start = Vec::with_capacity(h + 1);
        let mut runs: Vec<(u32, u32)> = Vec::new();
        row_start.push(0);
        if w > 0 {
            for row in data.chunks_exact(w) {
                let mut cur = f(row[0]);
                let mut len = 0u32;
                for &v in row {
                    let v = f(v);
                    if v == cur {
                        len += 1;
                    } else {
                        runs.push((cur, len));
                        cur = v;
                        len = 1;
                    }
                }
                runs.push((cur, len));
                row_start.push(runs.len());
            }
        } else {
            row_start.resize(h + 1, 0);
        }
        runs.shrink_to_fit();
        Some(RleImage {
            w,
            h,
            row_start,
            runs,
        })
    }

    /// 폭(화소).
    pub fn width(&self) -> usize {
        self.w
    }

    /// 높이(화소).
    pub fn height(&self) -> usize {
        self.h
    }

    /// 구간 수(압축률 확인용).
    pub fn run_count(&self) -> usize {
        self.runs.len()
    }

    /// 보관에 쓰는 대략의 바이트 수.
    pub fn approx_bytes(&self) -> usize {
        self.runs.len() * 8 + self.row_start.len() * std::mem::size_of::<usize>()
    }

    /// `y`행의 구간 `(값, 길이)`. `y`가 범위 밖이면 빈 목록.
    pub fn row_runs(&self, y: usize) -> &[(u32, u32)] {
        match (self.row_start.get(y), self.row_start.get(y + 1)) {
            (Some(&a), Some(&b)) => self.runs.get(a..b).unwrap_or(&[]),
            _ => &[],
        }
    }

    /// `u32` 영상으로 푼다.
    pub fn to_u32(&self) -> Image<u32> {
        self.decode(|v| v)
    }

    /// 번호 지도로 푼다.
    pub fn to_labels(&self) -> Labels {
        self.to_u32()
    }

    /// 마스크로 푼다(0이 아니면 1).
    pub fn to_mask(&self) -> Mask {
        self.decode(|v| u8::from(v != 0))
    }

    fn decode<T: Copy + Default>(&self, f: impl Fn(u32) -> T) -> Image<T> {
        let mut data = Vec::with_capacity(self.w * self.h);
        for y in 0..self.h {
            for &(v, len) in self.row_runs(y) {
                let t = f(v);
                data.extend(std::iter::repeat_n(t, len as usize));
            }
        }
        Image {
            w: self.w,
            h: self.h,
            data,
        }
    }

    /// 가장 큰 값(빈 영상이면 0). 번호 지도면 가장 큰 번호다.
    pub fn max_value(&self) -> u32 {
        self.runs.iter().map(|&(v, _)| v).max().unwrap_or(0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trip_labels_and_mask() {
        let labels =
            Labels::from_vec(5, 3, vec![0, 1, 1, 2, 2, 3, 3, 3, 3, 3, 0, 0, 4, 0, 0]).unwrap();
        let r = RleImage::from_labels(&labels).unwrap();
        assert_eq!(r.to_labels(), labels);
        assert_eq!(r.row_runs(1), &[(3, 5)]);
        assert_eq!(r.run_count(), 3 + 1 + 3);
        assert_eq!(r.max_value(), 4);
        assert!(r.row_runs(3).is_empty());

        let mask = Mask::from_vec(3, 2, vec![0, 7, 1, 1, 0, 0]).unwrap();
        let m = RleImage::from_mask(&mask).unwrap();
        assert_eq!(m.to_mask().data, vec![0, 1, 1, 1, 0, 0]);
    }

    #[test]
    fn rejects_bad_buffers_and_handles_empty() {
        let bad = Labels {
            w: 3,
            h: 2,
            data: vec![0; 5],
        };
        assert!(RleImage::from_labels(&bad).is_none());
        let empty = Labels {
            w: 0,
            h: 4,
            data: Vec::new(),
        };
        let r = RleImage::from_labels(&empty).unwrap();
        assert_eq!(r.to_labels(), empty);
    }
}
