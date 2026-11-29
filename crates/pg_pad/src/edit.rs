//! 사용자 수정 지원: 꼭짓점 이동·삽입·삭제 뒤의 유효성 검사와, 접합선을 옮길 때 꼭짓점 함께 옮기기.

use pg_img::geom::{LineY, Polygon, Pt};

use crate::error::{OutlineIssue, PadError};
use crate::types::{PadPart, VertexRole};

/// 윤곽이 분석에 쓸 수 있는지 검사한다.
///
/// 검사: 꼭짓점 3개 이상, 좌표가 유한, 모든 꼭짓점이 영상 안(`0 <= x <= w`, `0 <= y <= h`),
/// 자기 교차 없음, 넓이가 `min_area_px` 이상. 처음 걸린 문제를 돌려준다.
pub fn check_outline(
    outline: &Polygon,
    w: usize,
    h: usize,
    min_area_px: f64,
) -> Result<(), OutlineIssue> {
    let n = outline.pts.len();
    if n < 3 {
        return Err(OutlineIssue::TooFewVertices { got: n });
    }
    if !outline.is_finite() {
        return Err(OutlineIssue::NonFinite);
    }
    let (wf, hf) = (w as f64, h as f64);
    if let Some(index) = outline
        .pts
        .iter()
        .position(|p| p.x < 0.0 || p.y < 0.0 || p.x > wf || p.y > hf)
    {
        return Err(OutlineIssue::OutsideImage { index });
    }
    if !outline.is_simple() {
        return Err(OutlineIssue::SelfIntersecting);
    }
    let area = outline.area();
    let min_area = if min_area_px.is_finite() {
        min_area_px.max(0.0)
    } else {
        0.0
    };
    if !(area.is_finite() && area > 0.0 && area >= min_area) {
        return Err(OutlineIssue::TooSmall { area, min_area });
    }
    Ok(())
}

/// 꼭짓점과 역할의 수가 같은지 본다.
fn check_roles(outline: &Polygon, roles: &[VertexRole]) -> Result<(), PadError> {
    if outline.pts.len() != roles.len() {
        return Err(OutlineIssue::RoleCountMismatch {
            vertices: outline.pts.len(),
            roles: roles.len(),
        }
        .into());
    }
    Ok(())
}

/// 꼭짓점 `index`를 `to`로 옮긴다. 옮긴 뒤의 윤곽이 [`check_outline`]을 통과할 때만 옮기고,
/// 통과하지 못하면 윤곽을 그대로 두고 그 문제를 오류로 돌려준다.
pub fn move_vertex(
    outline: &mut Polygon,
    index: usize,
    to: Pt,
    w: usize,
    h: usize,
    min_area_px: f64,
) -> Result<(), PadError> {
    let len = outline.pts.len();
    if index >= len {
        return Err(PadError::Index { index, len });
    }
    let mut moved = outline.clone();
    moved.pts[index] = to;
    check_outline(&moved, w, h, min_area_px)?;
    *outline = moved;
    Ok(())
}

/// `index` 자리에 꼭짓점을 끼워 넣는다(`index == 꼭짓점 수`면 맨 뒤). 새 꼭짓점의 역할은 [`VertexRole::Extra`]다.
/// 끼운 뒤의 윤곽이 유효하지 않으면 아무것도 바꾸지 않고 오류를 돌려준다.
pub fn insert_vertex(
    outline: &mut Polygon,
    roles: &mut Vec<VertexRole>,
    index: usize,
    pt: Pt,
    w: usize,
    h: usize,
    min_area_px: f64,
) -> Result<(), PadError> {
    check_roles(outline, roles)?;
    let len = outline.pts.len();
    if index > len {
        return Err(PadError::Index { index, len });
    }
    let mut next = outline.clone();
    next.pts.insert(index, pt);
    check_outline(&next, w, h, min_area_px)?;
    *outline = next;
    roles.insert(index, VertexRole::Extra);
    Ok(())
}

/// 꼭짓점 `index`를 지운다. 지운 뒤의 윤곽이 유효하지 않으면(꼭짓점 3개 미만 포함) 아무것도 바꾸지 않고
/// 오류를 돌려준다.
pub fn remove_vertex(
    outline: &mut Polygon,
    roles: &mut Vec<VertexRole>,
    index: usize,
    w: usize,
    h: usize,
    min_area_px: f64,
) -> Result<(), PadError> {
    check_roles(outline, roles)?;
    let len = outline.pts.len();
    if index >= len {
        return Err(PadError::Index { index, len });
    }
    let mut next = outline.clone();
    next.pts.remove(index);
    check_outline(&next, w, h, min_area_px)?;
    *outline = next;
    roles.remove(index);
    Ok(())
}

/// 접합선을 `new_line`으로 옮겼을 때의 윤곽을 만든다: "접합선 위" 꼭짓점을 새 선 위로 옮긴다.
///
/// 접합선 위 꼭짓점은 자기 pad의 옆벽(같은 pad의, 접합선 위가 아닌 이웃 꼭짓점으로 가는 변)을 따라
/// 미끄러져 새 선과 만나는 곳으로 간다. 그런 이웃이 없거나 옆벽이 접합선과 거의 나란하면 x는 그대로 두고
/// y만 새 선에 맞춘다. 옮긴 윤곽이 [`check_outline`]을 통과하지 못하면 오류를 돌려준다(원래 윤곽은 그대로다).
pub fn move_bond_line(
    outline: &Polygon,
    roles: &[VertexRole],
    new_line: &LineY,
    w: usize,
    h: usize,
    min_area_px: f64,
) -> Result<Polygon, PadError> {
    check_roles(outline, roles)?;
    if !new_line.is_finite() {
        return Err(PadError::Other(
            "접합선의 계수가 숫자가 아닙니다.".to_string(),
        ));
    }
    let n = outline.pts.len();
    let mut next = outline.clone();
    for i in 0..n {
        let VertexRole::Corner {
            pad, on_bond: true, ..
        } = roles[i]
        else {
            continue;
        };
        let v = outline.pts[i];
        // 같은 pad의, 접합선 위가 아닌 이웃을 찾는다. 없으면 접합선 위가 아닌 아무 이웃.
        let neighbors = [(i + n - 1) % n, (i + 1) % n];
        let same_pad = |j: usize| matches!(roles[j], VertexRole::Corner { pad: q, on_bond: false, .. } if q == pad || pad == PadPart::Single);
        let off_bond = |j: usize| !roles[j].is_on_bond();
        let pick = neighbors
            .iter()
            .copied()
            .find(|&j| j != i && same_pad(j))
            .or_else(|| neighbors.iter().copied().find(|&j| j != i && off_bond(j)));
        let vertical = Pt::new(v.x, new_line.y_at(v.x));
        let moved = match pick {
            Some(j) => {
                let q = outline.pts[j];
                let (dx, dy) = (v.x - q.x, v.y - q.y);
                // q + t * (v - q)가 새 선 위에 놓이는 t.
                let den = dy - new_line.slope * dx;
                if den.abs() > 1e-6 * (dx.abs() + dy.abs()).max(1e-12) {
                    let t = (new_line.y_at(q.x) - q.y) / den;
                    let cand = Pt::new(q.x + t * dx, q.y + t * dy);
                    if cand.is_finite() && t > 0.0 {
                        cand
                    } else {
                        vertical
                    }
                } else {
                    vertical
                }
            }
            None => vertical,
        };
        next.pts[i] = moved;
    }
    check_outline(&next, w, h, min_area_px)?;
    Ok(next)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::types::Corner;

    fn corner(pad: PadPart, corner: Corner, on_bond: bool) -> VertexRole {
        VertexRole::Corner {
            pad,
            corner,
            on_bond,
            merged: false,
        }
    }

    fn bonded() -> (Polygon, Vec<VertexRole>) {
        let poly = Polygon::from_xy(&[
            (40.0, 20.0),
            (160.0, 20.0),
            (170.0, 60.0),
            (190.0, 60.0),
            (180.0, 100.0),
            (60.0, 100.0),
            (50.0, 60.0),
            (30.0, 60.0),
        ]);
        let roles = vec![
            corner(PadPart::Upper, Corner::TopLeft, false),
            corner(PadPart::Upper, Corner::TopRight, false),
            corner(PadPart::Upper, Corner::BottomRight, true),
            corner(PadPart::Lower, Corner::TopRight, true),
            corner(PadPart::Lower, Corner::BottomRight, false),
            corner(PadPart::Lower, Corner::BottomLeft, false),
            corner(PadPart::Lower, Corner::TopLeft, true),
            corner(PadPart::Upper, Corner::BottomLeft, true),
        ];
        (poly, roles)
    }

    #[test]
    fn check_reports_each_problem() {
        let ok = Polygon::rect(10.0, 10.0, 50.0, 40.0);
        assert_eq!(check_outline(&ok, 100, 80, 100.0), Ok(()));
        assert_eq!(
            check_outline(&Polygon::from_xy(&[(0.0, 0.0), (1.0, 1.0)]), 100, 80, 0.0),
            Err(OutlineIssue::TooFewVertices { got: 2 })
        );
        let nan = Polygon::from_xy(&[(0.0, 0.0), (f64::NAN, 1.0), (3.0, 4.0)]);
        assert_eq!(
            check_outline(&nan, 100, 80, 0.0),
            Err(OutlineIssue::NonFinite)
        );
        let out = Polygon::rect(10.0, 10.0, 150.0, 40.0);
        assert_eq!(
            check_outline(&out, 100, 80, 0.0),
            Err(OutlineIssue::OutsideImage { index: 1 })
        );
        let bow = Polygon::from_xy(&[(0.0, 0.0), (10.0, 10.0), (10.0, 0.0), (0.0, 10.0)]);
        assert_eq!(
            check_outline(&bow, 100, 80, 0.0),
            Err(OutlineIssue::SelfIntersecting)
        );
        assert!(matches!(
            check_outline(&ok, 100, 80, 5000.0),
            Err(OutlineIssue::TooSmall { .. })
        ));
        // 메시지는 한국어 문장이다.
        assert!(
            OutlineIssue::SelfIntersecting
                .to_string()
                .contains("윤곽선")
        );
    }

    #[test]
    fn vertex_edits_are_applied_only_when_valid() {
        let mut poly = Polygon::rect(10.0, 10.0, 50.0, 40.0);
        let mut roles = vec![VertexRole::Extra; 4];
        // 유효한 이동.
        move_vertex(&mut poly, 0, Pt::new(12.0, 8.0), 100, 80, 10.0).unwrap();
        assert_eq!(poly.pts[0], Pt::new(12.0, 8.0));
        // 꼬이게 만드는 이동은 거부하고 그대로 둔다.
        let before = poly.clone();
        assert!(move_vertex(&mut poly, 0, Pt::new(30.0, 60.0), 100, 80, 10.0).is_err());
        assert_eq!(poly, before);
        assert!(matches!(
            move_vertex(&mut poly, 9, Pt::new(1.0, 1.0), 100, 80, 10.0),
            Err(PadError::Index { .. })
        ));
        // 삽입: 역할은 Extra.
        insert_vertex(&mut poly, &mut roles, 2, Pt::new(55.0, 25.0), 100, 80, 10.0).unwrap();
        assert_eq!(poly.pts.len(), 5);
        assert_eq!(roles[2], VertexRole::Extra);
        // 삭제.
        remove_vertex(&mut poly, &mut roles, 2, 100, 80, 10.0).unwrap();
        assert_eq!((poly.pts.len(), roles.len()), (4, 4));
        // 3개 미만이 되는 삭제는 거부한다.
        remove_vertex(&mut poly, &mut roles, 0, 100, 80, 10.0).unwrap();
        assert!(remove_vertex(&mut poly, &mut roles, 0, 100, 80, 10.0).is_err());
        assert_eq!((poly.pts.len(), roles.len()), (3, 3));
    }

    #[test]
    fn bond_vertices_slide_along_their_walls() {
        let (poly, roles) = bonded();
        let moved =
            move_bond_line(&poly, &roles, &LineY::horizontal(50.0), 220, 120, 10.0).unwrap();
        // 위 pad 오른쪽 벽: (160,20)-(170,60) → y=50에서 x=167.5.
        assert!((moved.pts[2].x - 167.5).abs() < 1e-9 && (moved.pts[2].y - 50.0).abs() < 1e-9);
        // 아래 pad 오른쪽 벽: (180,100)-(190,60) → y=50에서 x=192.5(벽을 늘인다).
        assert!((moved.pts[3].x - 192.5).abs() < 1e-9 && (moved.pts[3].y - 50.0).abs() < 1e-9);
        assert!((moved.pts[6].x - 47.5).abs() < 1e-9);
        assert!((moved.pts[7].x - 32.5).abs() < 1e-9);
        // 접합선 위가 아닌 꼭짓점은 그대로다.
        for i in [0, 1, 4, 5] {
            assert_eq!(moved.pts[i], poly.pts[i]);
        }
        // 기울어진 선.
        let tilted = LineY::new(55.0, 0.05);
        let m2 = move_bond_line(&poly, &roles, &tilted, 220, 120, 10.0).unwrap();
        for i in [2, 3, 6, 7] {
            assert!(tilted.offset(m2.pts[i]).abs() < 1e-9);
        }
        // 영상 밖으로 나가는 선은 거부한다.
        assert!(move_bond_line(&poly, &roles, &LineY::horizontal(300.0), 220, 120, 10.0).is_err());
        assert!(move_bond_line(&poly, &roles[..3], &tilted, 220, 120, 10.0).is_err());
    }
}
