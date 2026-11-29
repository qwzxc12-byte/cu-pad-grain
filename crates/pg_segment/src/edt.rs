//! 정확한 유클리드 거리 변환.
//!
//! 마스크에서 1인 화소마다 가장 가까운 0 화소까지의 거리를 구한다. 거리는 화소 중심 사이의 거리다
//! (바로 옆 화소가 0이면 1). 제곱 거리는 정수 계산만으로 정확히 구한다(Meijster 외 2000의 두 번 훑기:
//! 세로로 1차원 거리를 구한 뒤, 가로로 포물선들의 아래 포락선을 정수 나눗셈으로 구한다).
//! 화소 수에 비례하는 시간이 들고, 결과는 실행 환경과 상관없이 같다.

use crate::common::{SegmentError, check_image};
use pg_img::{GrayF32, Image, Mask};

/// 제곱 거리 지도에서 "0 화소가 어디에도 없다"를 뜻하는 값.
pub const EDT_INF: u32 = u32::MAX;

/// 마스크의 제곱 유클리드 거리 변환(정수, 정확).
///
/// - `mask`: 0이 아닌 값은 모두 1로 본다.
/// - `outside_is_zero`: 참이면 영상 밖을 0 화소로 본다(테두리 화소의 거리는 1부터 시작한다).
///   거짓이면 영상 안의 0 화소만 센다.
///
/// 돌려주는 영상의 각 화소는 가장 가까운 0 화소까지 거리의 제곱이다. 0인 화소는 0이다.
/// `outside_is_zero`가 거짓이고 영상에 0 화소가 하나도 없으면 모든 화소가 [`EDT_INF`]다.
///
/// 오류: 크기가 0이거나 한 변이 [`crate::MAX_SIDE`]를 넘거나 버퍼 길이가 맞지 않을 때.
pub fn edt_squared(mask: &Mask, outside_is_zero: bool) -> Result<Image<u32>, SegmentError> {
    check_image(mask, "거리 변환 마스크")?;
    let (w, h) = (mask.w, mask.h);
    // 세로 방향으로 "0 화소 없음"을 나타내는 값. 실제 세로 거리는 h 이하라서 겹치지 않는다.
    let inf = (w + h) as u32;
    let mut g = vec![0u32; w * h];

    // 1단계: 열마다 가장 가까운 0 화소까지의 세로 거리.
    for y in 0..h {
        for x in 0..w {
            let i = y * w + x;
            if mask.data[i] == 0 {
                g[i] = 0;
                continue;
            }
            let prev = if y == 0 {
                if outside_is_zero { 0 } else { inf }
            } else {
                g[i - w]
            };
            g[i] = if prev >= inf { inf } else { prev + 1 };
        }
    }
    for y in (0..h).rev() {
        for x in 0..w {
            let i = y * w + x;
            if g[i] == 0 {
                continue;
            }
            let next = if y + 1 == h {
                if outside_is_zero { 0 } else { inf }
            } else {
                g[i + w]
            };
            if next < inf && next + 1 < g[i] {
                g[i] = next + 1;
            }
        }
    }

    // 2단계: 행마다 f(x, i) = (x - i)^2 + g(i)^2 의 최솟값(아래 포락선).
    let inf2 = (inf as i64) * (inf as i64);
    let mut out = vec![0u32; w * h];
    let mut s = vec![0usize; w];
    let mut t = vec![0i64; w];
    let mut row = vec![0i64; w];
    for y in 0..h {
        let gr = &g[y * w..(y + 1) * w];
        row_envelope(gr, &mut row, &mut s, &mut t);
        let o = &mut out[y * w..(y + 1) * w];
        for x in 0..w {
            let mut d = row[x];
            if outside_is_zero {
                // 영상 밖(x = -1, x = w)의 0 화소까지의 가로 거리.
                let left = (x as i64 + 1) * (x as i64 + 1);
                let right = ((w - x) as i64) * ((w - x) as i64);
                d = d.min(left).min(right);
            }
            o[x] = if d >= inf2 { EDT_INF } else { d as u32 };
        }
    }
    Ok(Image { w, h, data: out })
}

/// 한 행의 아래 포락선. `g[i]`는 열 `i`의 세로 거리, `out[x]`는 `min_i (x-i)^2 + g[i]^2`.
fn row_envelope(g: &[u32], out: &mut [i64], s: &mut [usize], t: &mut [i64]) {
    let m = g.len();
    let f = |x: i64, i: usize| -> i64 {
        let d = x - i as i64;
        let gi = g[i] as i64;
        d * d + gi * gi
    };
    // s[k]: 포락선의 k번째 포물선이 놓인 열, t[k]: 그 포물선이 가장 낮아지기 시작하는 x.
    let mut q: usize = 0;
    s[0] = 0;
    t[0] = 0;
    for u in 1..m {
        let mut dropped_all = false;
        loop {
            if f(t[q], s[q]) > f(t[q], u) {
                if q == 0 {
                    dropped_all = true;
                    break;
                }
                q -= 1;
            } else {
                break;
            }
        }
        if dropped_all {
            s[0] = u;
            t[0] = 0;
        } else {
            // 두 포물선(열 i < u)이 만나는 곳: i 쪽이 더 낮거나 같은 가장 큰 x.
            let i = s[q];
            let (ui, ii) = (u as i64, i as i64);
            let (gu, gi) = (g[u] as i64, g[i] as i64);
            let num = ui * ui - ii * ii + gu * gu - gi * gi;
            let sep = num.div_euclid(2 * (ui - ii));
            let start = sep + 1;
            if start < m as i64 {
                q += 1;
                s[q] = u;
                t[q] = start;
            }
        }
    }
    for u in (0..m).rev() {
        out[u] = f(u as i64, s[q]);
        if u as i64 == t[q] && q > 0 {
            q -= 1;
        }
    }
}

/// 제곱 거리 지도를 거리(`f32`) 지도로 바꾼다. [`EDT_INF`]는 `f32::INFINITY`가 된다.
///
/// 제곱근은 `f64`로 구한 뒤 `f32`로 줄인다(IEEE 754가 정한 올림 규칙이라 어디서나 같은 값이 나온다).
///
/// 오류: 크기가 0이거나 너무 크거나 버퍼 길이가 맞지 않을 때.
pub fn sqrt_distance(sq: &Image<u32>) -> Result<GrayF32, SegmentError> {
    check_image(sq, "제곱 거리 지도")?;
    let data = sq
        .data
        .iter()
        .map(|&d| {
            if d == EDT_INF {
                f32::INFINITY
            } else {
                (d as f64).sqrt() as f32
            }
        })
        .collect();
    Ok(Image {
        w: sq.w,
        h: sq.h,
        data,
    })
}

/// 마스크의 유클리드 거리 변환(`f32`). [`edt_squared`]의 제곱근이다.
///
/// 받는 것과 오류는 [`edt_squared`]와 같다. 0 화소가 어디에도 없으면 모든 화소가 `f32::INFINITY`다.
pub fn edt(mask: &Mask, outside_is_zero: bool) -> Result<GrayF32, SegmentError> {
    let sq = edt_squared(mask, outside_is_zero)?;
    sqrt_distance(&sq)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testutil::Rng;

    /// 전수 탐색으로 구한 제곱 거리.
    fn brute(mask: &Mask, outside_is_zero: bool) -> Vec<u32> {
        let (w, h) = (mask.w as i64, mask.h as i64);
        let mut out = vec![0u32; mask.data.len()];
        for y in 0..h {
            for x in 0..w {
                let i = (y * w + x) as usize;
                if mask.data[i] == 0 {
                    continue;
                }
                let mut best: Option<i64> = None;
                // 영상 밖을 0으로 볼 때는 한 화소 바깥 테두리까지 후보에 넣는다.
                let (lo, hi_x, hi_y) = if outside_is_zero {
                    (-1, w + 1, h + 1)
                } else {
                    (0, w, h)
                };
                for yy in lo..hi_y {
                    for xx in lo..hi_x {
                        let inside = xx >= 0 && yy >= 0 && xx < w && yy < h;
                        let zero = if inside {
                            mask.data[(yy * w + xx) as usize] == 0
                        } else {
                            true
                        };
                        if zero {
                            let d = (xx - x) * (xx - x) + (yy - y) * (yy - y);
                            best = Some(best.map_or(d, |b| b.min(d)));
                        }
                    }
                }
                out[i] = best.map_or(EDT_INF, |b| b as u32);
            }
        }
        out
    }

    #[test]
    fn hand_checked_small_map() {
        // 5x3 마스크, 가운데 한 화소만 0.
        let mut m = Mask::filled(5, 3, 1);
        m.set(2, 1, 0);
        let d = edt_squared(&m, false).unwrap();
        #[rustfmt::skip]
        let expect = vec![
            5, 2, 1, 2, 5,
            4, 1, 0, 1, 4,
            5, 2, 1, 2, 5,
        ];
        assert_eq!(d.data, expect);
        // 영상 밖을 0으로 보면 테두리까지의 거리와 견줘 작은 쪽이 된다.
        let d = edt_squared(&m, true).unwrap();
        #[rustfmt::skip]
        let expect = vec![
            1, 1, 1, 1, 1,
            1, 1, 0, 1, 1,
            1, 1, 1, 1, 1,
        ];
        assert_eq!(d.data, expect);
    }

    #[test]
    fn all_ones_without_outside_is_infinite() {
        let m = Mask::filled(4, 3, 1);
        let d = edt_squared(&m, false).unwrap();
        assert!(d.data.iter().all(|&v| v == EDT_INF));
        let f = edt(&m, false).unwrap();
        assert!(f.data.iter().all(|v| v.is_infinite()));
        // 영상 밖을 0으로 보면 테두리까지의 거리다.
        let d = edt_squared(&m, true).unwrap();
        #[rustfmt::skip]
        let expect = vec![
            1, 1, 1, 1,
            1, 4, 4, 1,
            1, 1, 1, 1,
        ];
        assert_eq!(d.data, expect);
    }

    #[test]
    fn all_zero_is_zero() {
        let m = Mask::filled(3, 3, 0);
        assert!(edt_squared(&m, false).unwrap().data.iter().all(|&v| v == 0));
        assert!(edt_squared(&m, true).unwrap().data.iter().all(|&v| v == 0));
    }

    #[test]
    fn matches_brute_force_on_random_masks() {
        let mut rng = Rng::new(0x5EED_0001);
        // 모양과 채움 비율을 바꿔 가며 전수 탐색과 견준다. 한 줄·한 칸짜리 영상도 넣는다.
        let shapes = [(1, 1), (1, 7), (9, 1), (5, 4), (16, 11), (23, 17), (40, 31)];
        for &(w, h) in &shapes {
            for &zero_pct in &[2u32, 10, 40, 90] {
                for &outside in &[false, true] {
                    let data = (0..w * h)
                        .map(|_| if rng.below(100) < zero_pct { 0 } else { 1 })
                        .collect();
                    let m = Mask { w, h, data };
                    let got = edt_squared(&m, outside).unwrap();
                    assert_eq!(
                        got.data,
                        brute(&m, outside),
                        "{w}x{h} {zero_pct}% {outside}"
                    );
                }
            }
        }
    }

    #[test]
    fn nonzero_values_count_as_one() {
        let a = Mask {
            w: 3,
            h: 1,
            data: vec![0, 1, 1],
        };
        let b = Mask {
            w: 3,
            h: 1,
            data: vec![0, 200, 7],
        };
        assert_eq!(
            edt_squared(&a, false).unwrap(),
            edt_squared(&b, false).unwrap()
        );
    }

    #[test]
    fn sqrt_values() {
        let m = Mask {
            w: 4,
            h: 1,
            data: vec![0, 1, 1, 1],
        };
        let f = edt(&m, false).unwrap();
        assert_eq!(f.data, vec![0.0, 1.0, 2.0, 3.0]);
        let mut m = Mask::filled(3, 3, 1);
        m.set(0, 0, 0);
        let f = edt(&m, false).unwrap();
        assert_eq!(f.get(1, 1), (2.0f64).sqrt() as f32);
        assert_eq!(f.get(2, 2), (8.0f64).sqrt() as f32);
    }

    #[test]
    fn rejects_bad_input() {
        let empty = Mask {
            w: 0,
            h: 0,
            data: vec![],
        };
        assert!(edt_squared(&empty, true).is_err());
        let short = Mask {
            w: 2,
            h: 2,
            data: vec![1; 3],
        };
        assert!(edt(&short, true).is_err());
        let sq = Image::<u32> {
            w: 2,
            h: 2,
            data: vec![0; 5],
        };
        assert!(sqrt_distance(&sq).is_err());
    }
}
