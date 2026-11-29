//! 마스크 팽창·침식(정사각형 구조 요소).

use crate::common::{SegmentError, check_image};
use pg_img::{Image, Mask};

/// 마스크를 한 변이 `2r + 1`인 정사각형으로 팽창한다.
///
/// 결과 화소는 자기를 중심으로 한 정사각형 창 안에 1인 화소가 하나라도 있으면 1이다.
/// 영상 밖은 0으로 본다(OpenCV `dilate`의 기본 테두리 처리와 같다). `r = 0`이면 입력을 0/1로 맞춘 사본이다.
/// 입력의 0이 아닌 값은 모두 1로 본다.
///
/// 오류: 크기가 0이거나 너무 크거나 버퍼 길이가 맞지 않을 때.
pub fn dilate(mask: &Mask, r: u32) -> Result<Mask, SegmentError> {
    check_image(mask, "팽창할 마스크")?;
    Ok(box_filter(mask, r, false))
}

/// 마스크를 한 변이 `2r + 1`인 정사각형으로 침식한다.
///
/// 결과 화소는 자기를 중심으로 한 정사각형 창 안의 화소가 모두 1일 때만 1이다.
/// 영상 밖은 1로 본다(테두리 때문에 깎이지 않는다. OpenCV `erode`의 기본 테두리 처리와 같다).
/// 입력의 0이 아닌 값은 모두 1로 본다.
///
/// 오류: 크기가 0이거나 너무 크거나 버퍼 길이가 맞지 않을 때.
pub fn erode(mask: &Mask, r: u32) -> Result<Mask, SegmentError> {
    check_image(mask, "침식할 마스크")?;
    Ok(box_filter(mask, r, true))
}

/// 가로·세로로 나눠 미끄러지는 창의 합으로 팽창(`erode = false`)이나 침식(`erode = true`)을 구한다.
/// 침식은 "0인 화소를 팽창한 것의 반전"으로 계산한다. 반지름과 상관없이 화소 수에 비례하는 시간이 든다.
fn box_filter(mask: &Mask, r: u32, erode: bool) -> Mask {
    let (w, h) = (mask.w, mask.h);
    // 창이 영상보다 크면 영상 전체를 덮는 것과 같으므로 반지름을 영상 크기로 줄인다.
    let r = (r as usize).min(w.max(h));
    // 침식이면 0인 화소를, 팽창이면 1인 화소를 "표시"로 삼아 퍼뜨린다.
    let hit = |v: u8| -> bool { if erode { v == 0 } else { v != 0 } };

    // 가로: 창 [x - r, x + r] 안의 표시 수.
    let mut hor = vec![0u8; w * h];
    for y in 0..h {
        let src = &mask.data[y * w..(y + 1) * w];
        let dst = &mut hor[y * w..(y + 1) * w];
        let mut count = 0u32;
        for &v in src.iter().take(r.min(w - 1) + 1) {
            count += u32::from(hit(v));
        }
        for x in 0..w {
            dst[x] = u8::from(count > 0);
            // 다음 창으로: 오른쪽에 새로 들어오는 화소를 더하고 왼쪽으로 빠지는 화소를 뺀다.
            if x + r + 1 < w {
                count += u32::from(hit(src[x + r + 1]));
            }
            if x >= r {
                count -= u32::from(hit(src[x - r]));
            }
        }
    }

    // 세로: 열마다 창 [y - r, y + r] 안의 표시 수를 들고 한 행씩 내려간다.
    let mut out = vec![0u8; w * h];
    let mut counts = vec![0u32; w];
    for y in 0..=r.min(h - 1) {
        for x in 0..w {
            counts[x] += u32::from(hor[y * w + x]);
        }
    }
    for y in 0..h {
        for x in 0..w {
            let marked = counts[x] > 0;
            out[y * w + x] = u8::from(marked != erode);
        }
        if y + r + 1 < h {
            let add = &hor[(y + r + 1) * w..(y + r + 2) * w];
            for x in 0..w {
                counts[x] += u32::from(add[x]);
            }
        }
        if y >= r {
            let sub = &hor[(y - r) * w..(y - r + 1) * w];
            for x in 0..w {
                counts[x] -= u32::from(sub[x]);
            }
        }
    }
    Image { w, h, data: out }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testutil::{Rng, mask_from};

    /// 정의 그대로 구한 팽창·침식.
    fn brute(mask: &Mask, r: i64, erode: bool) -> Vec<u8> {
        let (w, h) = (mask.w as i64, mask.h as i64);
        let mut out = vec![0u8; mask.data.len()];
        for y in 0..h {
            for x in 0..w {
                let mut any = false;
                let mut all = true;
                for yy in (y - r).max(0)..=(y + r).min(h - 1) {
                    for xx in (x - r).max(0)..=(x + r).min(w - 1) {
                        if mask.data[(yy * w + xx) as usize] != 0 {
                            any = true;
                        } else {
                            all = false;
                        }
                    }
                }
                out[(y * w + x) as usize] = u8::from(if erode { all } else { any });
            }
        }
        out
    }

    #[test]
    fn dilate_single_pixel() {
        let m = mask_from(&[
            ".....", //
            ".....", //
            "..#..", //
            ".....", //
            ".....", //
        ]);
        assert_eq!(dilate(&m, 0).unwrap(), m);
        assert_eq!(
            dilate(&m, 1).unwrap(),
            mask_from(&[
                ".....", //
                ".###.", //
                ".###.", //
                ".###.", //
                ".....", //
            ])
        );
        assert!(dilate(&m, 2).unwrap().data.iter().all(|&v| v == 1));
        // 영상보다 큰 반지름도 영상 전체를 덮을 뿐이다.
        assert!(dilate(&m, u32::MAX).unwrap().data.iter().all(|&v| v == 1));
    }

    #[test]
    fn erode_keeps_border_and_removes_thin_parts() {
        let m = mask_from(&[
            "#####", //
            "#####", //
            "###.#", //
            "#####", //
        ]);
        // 영상 밖은 1로 보므로 테두리는 깎이지 않고, 0 화소 둘레만 깎인다.
        assert_eq!(
            erode(&m, 1).unwrap(),
            mask_from(&[
                "#####", //
                "##...", //
                "##...", //
                "##...", //
            ])
        );
        assert_eq!(erode(&m, 0).unwrap(), m);
        assert!(erode(&m, 9).unwrap().data.iter().all(|&v| v == 0));
        let full = Mask::filled(4, 3, 1);
        assert_eq!(erode(&full, 100).unwrap(), full);
    }

    #[test]
    fn matches_definition_on_random_masks() {
        let mut rng = Rng::new(0x5EED_0002);
        for &(w, h) in &[(1usize, 1usize), (1, 6), (7, 1), (9, 8), (20, 13)] {
            for &fill in &[5u32, 50, 95] {
                let data = (0..w * h)
                    .map(|_| u8::from(rng.below(100) < fill))
                    .collect();
                let m = Mask { w, h, data };
                for r in 0..=4u32 {
                    assert_eq!(dilate(&m, r).unwrap().data, brute(&m, r as i64, false));
                    assert_eq!(erode(&m, r).unwrap().data, brute(&m, r as i64, true));
                }
            }
        }
    }

    #[test]
    fn nonzero_values_count_as_one_and_output_is_binary() {
        let m = Mask {
            w: 3,
            h: 1,
            data: vec![0, 0, 200],
        };
        assert_eq!(dilate(&m, 1).unwrap().data, vec![0, 1, 1]);
        assert_eq!(dilate(&m, 0).unwrap().data, vec![0, 0, 1]);
        assert_eq!(erode(&m, 0).unwrap().data, vec![0, 0, 1]);
    }

    #[test]
    fn rejects_bad_input() {
        let bad = Mask {
            w: 3,
            h: 2,
            data: vec![1; 7],
        };
        assert!(dilate(&bad, 1).is_err());
        assert!(erode(&bad, 1).is_err());
    }
}
