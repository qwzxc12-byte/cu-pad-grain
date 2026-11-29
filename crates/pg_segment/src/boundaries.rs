//! 번호 지도에서 경계 마스크 만들기.

use crate::common::{SegmentError, check_image};
use pg_img::{Image, Labels, Mask};

/// 번호 지도의 경계 화소를 표시한 마스크를 만든다. 화면에 겹쳐 그리거나 경계 일치도를 잴 때 쓴다.
///
/// 어떤 화소의 오른쪽 이웃이나 아래 이웃의 번호가 자기와 다르면 그 화소가 경계 화소(1)다.
/// 이렇게 하면 두 영역 사이에 폭 1 화소의 선이 왼쪽·위쪽 영역 쪽에 그려진다. 영상 테두리 자체는 경계가 아니다.
///
/// - `include_outside`: 참이면 번호 0(영역 밖)과 맞닿은 곳도 경계로 표시한다(분석 영역의 윤곽이 함께 그려진다).
///   거짓이면 두 화소가 모두 0이 아닌 번호일 때만 경계로 본다(grain 사이 경계만 남는다).
///
/// 오류: 크기가 0이거나 너무 크거나 버퍼 길이가 맞지 않을 때.
pub fn boundary_mask(labels: &Labels, include_outside: bool) -> Result<Mask, SegmentError> {
    check_image(labels, "번호 지도")?;
    let (w, h) = (labels.w, labels.h);
    let d = &labels.data;
    let differs = |a: u32, b: u32| -> bool { a != b && (include_outside || (a != 0 && b != 0)) };
    let mut out = vec![0u8; w * h];
    for y in 0..h {
        for x in 0..w {
            let i = y * w + x;
            let right = x + 1 < w && differs(d[i], d[i + 1]);
            let down = y + 1 < h && differs(d[i], d[i + w]);
            out[i] = u8::from(right || down);
        }
    }
    Ok(Image { w, h, data: out })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testutil::{labels_from, mask_from};

    #[test]
    fn marks_left_and_upper_side_of_each_boundary() {
        let l = labels_from(&[
            "1122", //
            "1122", //
            "3322", //
            "3322", //
        ]);
        assert_eq!(
            boundary_mask(&l, false).unwrap(),
            mask_from(&[
                ".#..", //
                "##..", //
                ".#..", //
                ".#..", //
            ])
        );
    }

    #[test]
    fn outside_is_optional() {
        let l = labels_from(&[
            "....", //
            ".12.", //
            ".12.", //
            "....", //
        ]);
        assert_eq!(
            boundary_mask(&l, false).unwrap(),
            mask_from(&[
                "....", //
                ".#..", //
                ".#..", //
                "....", //
            ])
        );
        assert_eq!(
            boundary_mask(&l, true).unwrap(),
            mask_from(&[
                ".##.", //
                "###.", //
                "###.", //
                "....", //
            ])
        );
    }

    #[test]
    fn uniform_map_has_no_boundary() {
        let l = Labels::filled(5, 3, 7);
        assert!(
            boundary_mask(&l, true)
                .unwrap()
                .data
                .iter()
                .all(|&v| v == 0)
        );
        let bad = Labels {
            w: 2,
            h: 2,
            data: vec![0; 3],
        };
        assert!(boundary_mask(&bad, true).is_err());
    }
}
