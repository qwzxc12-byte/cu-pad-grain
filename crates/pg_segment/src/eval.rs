//! 경계 일치도 평가(시험과 설정 조정에서 쓴다).

use crate::boundaries::boundary_mask;
use crate::common::{SegmentError, check_image, check_same, max_label_checked};
use crate::edt::edt_squared;
use pg_img::{Image, Labels, Mask};

/// 두 경계 마스크의 일치도.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct BoundaryScore {
    /// 정밀도: 찾은 경계 화소 가운데 참 경계에서 허용 거리 안에 있는 비율.
    pub precision: f64,
    /// 재현율: 참 경계 화소 가운데 찾은 경계에서 허용 거리 안에 있는 비율.
    pub recall: f64,
    /// 정밀도와 재현율의 조화 평균.
    pub f1: f64,
    /// 찾은 경계 화소 수.
    pub n_pred: u64,
    /// 참 경계 화소 수.
    pub n_truth: u64,
    /// 찾은 경계 화소 가운데 맞은 수.
    pub matched_pred: u64,
    /// 참 경계 화소 가운데 맞은 수.
    pub matched_truth: u64,
}

/// 두 번호 지도의 일치도.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct LabelScore {
    /// 경계 일치도(grain 사이 경계만 본다. 번호 0과 맞닿은 곳은 빼고 견준다).
    pub boundary: BoundaryScore,
    /// 찾은 지도의 영역 수(0을 뺀 서로 다른 번호의 수).
    pub n_pred_regions: u32,
    /// 참 지도의 영역 수.
    pub n_truth_regions: u32,
    /// 영역 수 차이(찾은 것 - 참).
    pub region_diff: i64,
}

/// 두 경계 마스크의 일치도를 잰다.
///
/// - `pred`: 찾은 경계, `truth`: 참 경계. 0이 아닌 값은 모두 1로 본다.
/// - `tol`: 허용 거리(화소, 0 이상의 유한한 값). 화소 중심 사이의 유클리드 거리가 이 값 이하면 맞은 것으로 본다.
///
/// 거리는 거리 변환으로 정확히 구한다(제곱 거리를 정수로 견준다).
/// 한쪽에 경계 화소가 하나도 없을 때: 둘 다 없으면 정밀도·재현율·F1이 모두 1이고, 한쪽만 없으면 모두 0이다.
///
/// 오류: 영상 크기가 0이거나 서로 다르거나 너무 클 때, `tol`이 음수이거나 유한하지 않을 때.
pub fn match_boundaries(
    pred: &Mask,
    truth: &Mask,
    tol: f32,
) -> Result<BoundaryScore, SegmentError> {
    check_image(pred, "찾은 경계 마스크")?;
    check_same(pred, truth, "참 경계 마스크")?;
    if !tol.is_finite() || tol < 0.0 {
        return Err(SegmentError::BadParam {
            name: "tol",
            reason: "0 이상의 유한한 값이어야 합니다.",
        });
    }
    let tol2 = (tol as f64) * (tol as f64);
    // 경계 화소를 0으로 둔 마스크의 거리 변환 = 가장 가까운 경계 화소까지의 거리.
    let invert = |m: &Mask| -> Mask {
        Image {
            w: m.w,
            h: m.h,
            data: m.data.iter().map(|&v| u8::from(v == 0)).collect(),
        }
    };
    let to_truth = edt_squared(&invert(truth), false)?;
    let to_pred = edt_squared(&invert(pred), false)?;
    let count = |from: &Mask, dist: &Image<u32>| -> (u64, u64) {
        let (mut n, mut hit) = (0u64, 0u64);
        for (&v, &d) in from.data.iter().zip(&dist.data) {
            if v != 0 {
                n += 1;
                // 상대 마스크가 비어 있으면 거리가 EDT_INF라서 맞지 않는다.
                if d as f64 <= tol2 && d != crate::edt::EDT_INF {
                    hit += 1;
                }
            }
        }
        (n, hit)
    };
    let (n_pred, matched_pred) = count(pred, &to_truth);
    let (n_truth, matched_truth) = count(truth, &to_pred);
    let (precision, recall) = if n_pred == 0 && n_truth == 0 {
        (1.0, 1.0)
    } else if n_pred == 0 || n_truth == 0 {
        (0.0, 0.0)
    } else {
        (
            matched_pred as f64 / n_pred as f64,
            matched_truth as f64 / n_truth as f64,
        )
    };
    let f1 = if precision + recall > 0.0 {
        2.0 * precision * recall / (precision + recall)
    } else {
        0.0
    };
    Ok(BoundaryScore {
        precision,
        recall,
        f1,
        n_pred,
        n_truth,
        matched_pred,
        matched_truth,
    })
}

/// 두 번호 지도의 경계 일치도와 영역 수 차이를 잰다.
///
/// - `pred`: 찾은 번호 지도, `truth`: 참 번호 지도. 번호는 화소 수 이하여야 한다.
/// - `tol`: 경계 허용 거리(화소). [`match_boundaries`]와 같다.
///
/// 경계는 [`boundary_mask`]`(…, false)`로 만든다(번호 0과 맞닿은 곳은 경계로 보지 않는다).
///
/// 오류: 영상 크기가 0이거나 서로 다르거나 너무 클 때, 번호가 화소 수보다 클 때, `tol`이 범위를 벗어날 때.
pub fn compare_label_maps(
    pred: &Labels,
    truth: &Labels,
    tol: f32,
) -> Result<LabelScore, SegmentError> {
    check_image(pred, "찾은 번호 지도")?;
    check_same(pred, truth, "참 번호 지도")?;
    let n_pred_regions = count_labels(pred, "찾은 번호 지도")?;
    let n_truth_regions = count_labels(truth, "참 번호 지도")?;
    let boundary = match_boundaries(
        &boundary_mask(pred, false)?,
        &boundary_mask(truth, false)?,
        tol,
    )?;
    Ok(LabelScore {
        boundary,
        n_pred_regions,
        n_truth_regions,
        region_diff: n_pred_regions as i64 - n_truth_regions as i64,
    })
}

/// 0을 뺀 서로 다른 번호의 수.
fn count_labels(labels: &Labels, what: &'static str) -> Result<u32, SegmentError> {
    let max = max_label_checked(labels, what)?;
    let mut seen = vec![false; max as usize + 1];
    let mut count = 0u32;
    for &v in &labels.data {
        if v != 0 && !seen[v as usize] {
            seen[v as usize] = true;
            count += 1;
        }
    }
    Ok(count)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testutil::{labels_from, mask_from};

    #[test]
    fn identical_masks_score_one() {
        let m = mask_from(&[
            "..#..", //
            "..#..", //
            "###..", //
        ]);
        let s = match_boundaries(&m, &m, 0.0).unwrap();
        assert_eq!((s.precision, s.recall, s.f1), (1.0, 1.0, 1.0));
        assert_eq!(
            (s.n_pred, s.n_truth, s.matched_pred, s.matched_truth),
            (5, 5, 5, 5)
        );
    }

    #[test]
    fn tolerance_is_euclidean_and_inclusive() {
        // 참 경계는 x=2 세로선, 찾은 경계는 x=3 세로선과 멀리 떨어진 점 하나(x=7).
        let truth = mask_from(&[
            "..#.....", //
            "..#.....", //
            "..#.....", //
        ]);
        let pred = mask_from(&[
            "...#....", //
            "...#...#", //
            "...#....", //
        ]);
        // 허용 0: 겹치는 화소가 없다.
        let s = match_boundaries(&pred, &truth, 0.0).unwrap();
        assert_eq!((s.matched_pred, s.matched_truth, s.f1), (0, 0, 0.0));
        // 허용 1: 한 칸 옆의 선은 모두 맞고, 다섯 칸 떨어진 점은 틀린다.
        let s = match_boundaries(&pred, &truth, 1.0).unwrap();
        assert_eq!((s.n_pred, s.matched_pred), (4, 3));
        assert_eq!((s.n_truth, s.matched_truth), (3, 3));
        assert_eq!(s.precision, 0.75);
        assert_eq!(s.recall, 1.0);
        assert!((s.f1 - 2.0 * 0.75 / 1.75).abs() < 1e-12);
        // 허용 0.99: 거리 1은 넘는다.
        let s = match_boundaries(&pred, &truth, 0.99).unwrap();
        assert_eq!(s.matched_pred, 0);
        // 허용 5: 떨어진 점까지의 거리가 정확히 5라서 맞는다.
        let s = match_boundaries(&pred, &truth, 5.0).unwrap();
        assert_eq!(s.matched_pred, 4);
    }

    #[test]
    fn diagonal_distance_uses_exact_squares() {
        let truth = mask_from(&["#..", "...", "..."]);
        let pred = mask_from(&["...", ".#.", "..."]);
        // 대각선 거리 sqrt(2) = 1.41421356…
        assert_eq!(
            match_boundaries(&pred, &truth, 1.41).unwrap().matched_pred,
            0
        );
        assert_eq!(
            match_boundaries(&pred, &truth, 1.42).unwrap().matched_pred,
            1
        );
    }

    #[test]
    fn empty_sides() {
        let none = Mask::new(4, 3);
        let some = mask_from(&["....", ".##.", "...."]);
        let s = match_boundaries(&none, &none, 1.0).unwrap();
        assert_eq!((s.precision, s.recall, s.f1), (1.0, 1.0, 1.0));
        let s = match_boundaries(&none, &some, 1.0).unwrap();
        assert_eq!((s.precision, s.recall, s.f1), (0.0, 0.0, 0.0));
        let s = match_boundaries(&some, &none, 100.0).unwrap();
        assert_eq!((s.precision, s.recall, s.f1), (0.0, 0.0, 0.0));
        assert_eq!((s.n_pred, s.matched_pred), (2, 0));
    }

    #[test]
    fn label_maps_compare_boundaries_and_counts() {
        let truth = labels_from(&[
            "111222", //
            "111222", //
            "111222", //
        ]);
        // 경계가 한 칸 오른쪽으로 밀리고, 오른쪽 아래에 조각 하나가 더 생겼다.
        let pred = labels_from(&[
            "111122", //
            "111122", //
            "111133", //
        ]);
        let s = compare_label_maps(&pred, &truth, 1.0).unwrap();
        assert_eq!(
            (s.n_pred_regions, s.n_truth_regions, s.region_diff),
            (3, 2, 1)
        );
        // 찾은 경계: x=3 세로 세 칸 + (4,1), (5,1). 참 경계: x=2 세로 세 칸.
        assert_eq!(s.boundary.n_pred, 5);
        assert_eq!(s.boundary.n_truth, 3);
        assert_eq!(s.boundary.matched_pred, 3);
        assert_eq!(s.boundary.matched_truth, 3);
        let same = compare_label_maps(&truth, &truth, 0.0).unwrap();
        assert_eq!((same.boundary.f1, same.region_diff), (1.0, 0));
    }

    #[test]
    fn zero_label_borders_are_ignored_and_counts_skip_zero() {
        let a = labels_from(&[
            ".11.", //
            ".11.", //
        ]);
        let s = compare_label_maps(&a, &a, 0.0).unwrap();
        assert_eq!(s.n_pred_regions, 1);
        assert_eq!(s.boundary.n_pred, 0);
        assert_eq!(s.boundary.f1, 1.0);
    }

    #[test]
    fn rejects_bad_input() {
        let m = Mask::new(3, 2);
        assert!(match_boundaries(&m, &Mask::new(2, 3), 1.0).is_err());
        assert!(match_boundaries(&m, &m, -0.5).is_err());
        assert!(match_boundaries(&m, &m, f32::NAN).is_err());
        let l = Labels::new(3, 2);
        let mut big = l.clone();
        big.data[2] = 99;
        assert!(compare_label_maps(&big, &l, 1.0).is_err());
        assert!(compare_label_maps(&l, &big, 1.0).is_err());
        assert!(compare_label_maps(&l, &Labels::new(2, 2), 1.0).is_err());
    }
}
