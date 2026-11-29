//! 연결 성분 번호 매기기.

use crate::common::{Connectivity, SegmentError, check_image};
use pg_img::{Image, Labels, Mask};

/// 마스크에서 1인 화소의 연결 성분마다 번호를 매긴다.
///
/// - `mask`: 0이 아닌 값은 모두 1로 본다.
/// - `conn`: 4연결이면 변을 맞댄 화소만, 8연결이면 꼭짓점을 맞댄 화소도 같은 성분으로 본다.
///
/// 돌려주는 것은 `(번호 지도, 성분 수)`다. 번호는 1부터이고, 영상을 위에서 아래로, 왼쪽에서 오른쪽으로
/// 훑을 때 처음 만나는 성분부터 차례로 매긴다. 마스크가 0인 화소는 0이다.
///
/// 오류: 크기가 0이거나 너무 크거나 버퍼 길이가 맞지 않을 때.
pub fn label_components(mask: &Mask, conn: Connectivity) -> Result<(Labels, u32), SegmentError> {
    check_image(mask, "연결 성분 마스크")?;
    let (w, h) = (mask.w, mask.h);
    let mut labels = vec![0u32; w * h];
    let mut stack: Vec<u32> = Vec::new();
    let offsets = conn.offsets();
    let mut count = 0u32;
    for start in 0..w * h {
        if mask.data[start] == 0 || labels[start] != 0 {
            continue;
        }
        // 화소 수가 2^30 이하라서 성분 수가 u32를 넘지 않는다.
        count += 1;
        labels[start] = count;
        stack.push(start as u32);
        while let Some(p) = stack.pop() {
            let p = p as usize;
            let (px, py) = ((p % w) as i32, (p / w) as i32);
            for &(dx, dy) in offsets {
                let (nx, ny) = (px + dx, py + dy);
                if nx < 0 || ny < 0 || nx >= w as i32 || ny >= h as i32 {
                    continue;
                }
                let q = ny as usize * w + nx as usize;
                if mask.data[q] != 0 && labels[q] == 0 {
                    labels[q] = count;
                    stack.push(q as u32);
                }
            }
        }
    }
    Ok((Image { w, h, data: labels }, count))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testutil::{labels_from, mask_from};

    #[test]
    fn four_and_eight_connectivity() {
        let m = mask_from(&[
            "##..#", //
            "#..#.", //
            "..#..", //
            ".#..#", //
        ]);
        let (l4, n4) = label_components(&m, Connectivity::Four).unwrap();
        assert_eq!(n4, 6);
        assert_eq!(
            l4,
            labels_from(&[
                "11..2", //
                "1..3.", //
                "..4..", //
                ".5..6", //
            ])
        );
        let (l8, n8) = label_components(&m, Connectivity::Eight).unwrap();
        assert_eq!(n8, 3);
        assert_eq!(
            l8,
            labels_from(&[
                "11..2", //
                "1..2.", //
                "..2..", //
                ".2..3", //
            ])
        );
    }

    #[test]
    fn numbering_follows_raster_order_of_first_pixel() {
        // 오른쪽 위 성분이 먼저 나오므로 1번, 아래로 길게 내려오는 왼쪽 성분이 2번이다.
        let m = mask_from(&[
            "...#", //
            "#..#", //
            "#...", //
            "##.#", //
        ]);
        let (l, n) = label_components(&m, Connectivity::Four).unwrap();
        assert_eq!(n, 3);
        assert_eq!(
            l,
            labels_from(&[
                "...1", //
                "2..1", //
                "2...", //
                "22.3", //
            ])
        );
    }

    #[test]
    fn u_shape_is_one_component() {
        let m = mask_from(&[
            "#.#", //
            "#.#", //
            "###", //
        ]);
        let (l, n) = label_components(&m, Connectivity::Four).unwrap();
        assert_eq!(n, 1);
        assert_eq!(l.data.iter().filter(|&&v| v == 1).count(), 7);
    }

    #[test]
    fn empty_and_full_masks() {
        let (l, n) = label_components(&Mask::filled(4, 2, 0), Connectivity::Eight).unwrap();
        assert_eq!(n, 0);
        assert!(l.data.iter().all(|&v| v == 0));
        let (l, n) = label_components(&Mask::filled(4, 2, 9), Connectivity::Four).unwrap();
        assert_eq!(n, 1);
        assert!(l.data.iter().all(|&v| v == 1));
    }

    #[test]
    fn rejects_bad_input() {
        let bad = Mask {
            w: 3,
            h: 2,
            data: vec![1; 5],
        };
        assert!(label_components(&bad, Connectivity::Four).is_err());
        let empty = Mask {
            w: 3,
            h: 0,
            data: vec![],
        };
        assert!(label_components(&empty, Connectivity::Four).is_err());
    }
}
