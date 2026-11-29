//! 선 하나로 단순 다각형을 가르기.
//!
//! 방법: 다각형 둘레를 돌며 선을 건너는 변마다 교점을 끼워 넣고, 교점을 선을 따라 줄 세운 뒤 둘씩 짝지어
//! (짝 사이의 선 구간이 다각형 안이다) 고리를 다시 잇는다. 그러면 둘레가 조각마다의 고리로 나뉜다.
//!
//! 꼭짓점이나 변이 선 위에 정확히 놓인 경우를 깔끔하게 다루려고 위쪽 조각과 아래쪽 조각을 따로 구한다.
//! - 위쪽 조각을 구할 때는 선 위의 꼭짓점을 "아래쪽"으로 친다(선을 아주 조금 위로 올려 가르는 셈이다).
//! - 아래쪽 조각을 구할 때는 선 위의 꼭짓점을 "위쪽"으로 친다(선을 아주 조금 아래로 내려 가르는 셈이다).
//!
//! 이렇게 하면 구하려는 쪽의 조각은 선에 닿기만 하는 곳에서 서로 떨어지고(한 점이나 한 변으로만 이어진 조각이
//! 생기지 않는다), 교점 수는 늘 짝수이며 짝이 어긋나지 않는다. 한 꼭짓점에서 교점 두 개가 겹칠 때는 옮긴 선
//! 위에서의 순서(변을 따라 구하려는 쪽으로 갈 때 기우는 정도)로 줄을 세운다. 선을 실제로 건너는 변의 교점은
//! 두 번 모두 같은 식으로 계산하므로 위·아래 조각이 비트까지 같은 꼭짓점을 함께 쓴다.
//!
//! 선에서 반올림 오차 크기([`ON_LINE_REL_TOL`])만큼만 벗어난 꼭짓점도 선 위에 놓인 것으로 본다.

use super::{GeomError, LineY, Polygon, Pt};

/// 둘레 고리의 마디(원래 꼭짓점 또는 교점).
#[derive(Clone, Copy)]
struct Node {
    pt: Pt,
    /// 구하려는 쪽에 놓인 원래 꼭짓점인지(선 위의 꼭짓점은 아니다).
    near: bool,
    /// 끼워 넣은 교점인지.
    cut: bool,
    next: usize,
}

/// 교점 하나.
struct Cross {
    node: usize,
    /// 선을 따라 잰 자리.
    x: f64,
    /// 같은 자리에서 겹칠 때의 순서: 변을 따라 구하려는 쪽으로 갈 때 `x`가 느는 비율.
    tilt: f64,
    /// 둘레를 도는 방향으로 구하려는 쪽에서 **나가는** 교점인지(아니면 들어오는 교점).
    exit: bool,
}

/// 꼭짓점이 선에서 세로로 `이 값 x 좌표 크기` 이내에 있으면 선 위에 놓인 것으로 본다.
/// 좌표 크기는 꼭짓점 좌표와 그 자리에서의 선 높이의 절댓값 가운데 가장 큰 값이다
/// (좌표가 3000쯤인 영상에서는 0.000003화소).
const ON_LINE_REL_TOL: f64 = 1e-9;

/// 선이 꼭짓점을 반올림 오차만큼 가깝게 스쳐 교점의 순서를 믿을 수 없을 때 돌려주는 오류.
const TOO_CLOSE: GeomError = GeomError::Degenerate(
    "선이 꼭짓점을 너무 가깝게 스쳐 조각을 나눌 수 없습니다. 선이나 꼭짓점을 조금 옮겨 주세요",
);

pub(super) fn split_by_line(
    poly: &Polygon,
    line: &LineY,
) -> Result<(Vec<Polygon>, Vec<Polygon>), GeomError> {
    if !line.is_finite() {
        return Err(GeomError::NonFinite);
    }
    let poly = poly.cleaned();
    poly.validate()?;
    let mut side: Vec<f64> = poly.pts.iter().map(|p| line.offset(*p)).collect();
    if side.iter().any(|s| !s.is_finite()) {
        return Err(GeomError::NonFinite);
    }
    if !poly.is_simple() {
        return Err(GeomError::NotSimple);
    }
    // 선에서 반올림 오차 크기만큼만 벗어난 꼭짓점은 선 위에 놓인 것으로 본다. 좌표를 늘리고 줄이거나 옮기는
    // 계산을 거치면 선 위에 있던 꼭짓점이 끝자리만큼 어긋나는데, 그대로 두면 넓이가 거의 0인 조각이 생긴다.
    let scale = poly.pts.iter().fold(0.0f64, |m, p| {
        m.max(p.x.abs()).max(p.y.abs()).max(line.y_at(p.x).abs())
    });
    let tol = ON_LINE_REL_TOL * scale;
    for s in side.iter_mut() {
        if s.abs() <= tol {
            *s = 0.0;
        }
    }
    // 선의 한쪽에만 있으면(선에 닿기만 하는 경우 포함) 가르지 않고 그대로 돌려준다.
    if !side.iter().any(|&s| s < 0.0) {
        return Ok((Vec::new(), vec![poly]));
    }
    if !side.iter().any(|&s| s > 0.0) {
        return Ok((vec![poly], Vec::new()));
    }
    let mut above = pieces_on_side(&poly.pts, &side, line, true)?;
    let mut below = pieces_on_side(&poly.pts, &side, line, false)?;
    sort_pieces(&mut above);
    sort_pieces(&mut below);
    Ok((above, below))
}

/// 선을 실제로 건너는 변(한 끝은 선 위쪽, 다른 끝은 선 아래쪽)의 교점.
///
/// 늘 위쪽 끝점에서 출발하는 한 가지 식으로 계산하므로, 위쪽 조각을 구할 때와 아래쪽 조각을 구할 때
/// 비트까지 같은 점이 나온다. `y`는 `line.y_at(x)`로 맞춘다.
fn crossing_point(p: Pt, side_p: f64, q: Pt, side_q: f64, line: &LineY) -> Pt {
    let (a, sa, b, sb) = if side_p < 0.0 {
        (p, side_p, q, side_q)
    } else {
        (q, side_q, p, side_p)
    };
    let t = sa / (sa - sb);
    let (lo, hi) = if a.x <= b.x { (a.x, b.x) } else { (b.x, a.x) };
    let x = (a.x + t * (b.x - a.x)).max(lo).min(hi);
    Pt::new(x, line.y_at(x))
}

/// 선의 한쪽(`want_above`면 위쪽, 아니면 아래쪽)에 놓인 조각들을 구한다.
///
/// `side[i]`는 꼭짓점 `i`가 선에서 세로로 떨어진 정도([`LineY::offset`], 음수면 위쪽)다.
/// 선 위에 정확히 놓인 꼭짓점(`side == 0`)은 구하려는 쪽의 **반대쪽**으로 친다.
fn pieces_on_side(
    pts: &[Pt],
    side: &[f64],
    line: &LineY,
    want_above: bool,
) -> Result<Vec<Polygon>, GeomError> {
    let n = pts.len();
    let is_near = |s: f64| if want_above { s < 0.0 } else { s > 0.0 };

    // 1. 둘레를 돌며 마디를 만든다. 구하려는 쪽 꼭짓점과 그렇지 않은 꼭짓점을 잇는 변에 교점을 넣는다.
    let mut nodes: Vec<Node> = Vec::with_capacity(2 * n);
    let mut crosses: Vec<Cross> = Vec::new();
    for i in 0..n {
        let j = if i + 1 == n { 0 } else { i + 1 };
        let (near_i, near_j) = (is_near(side[i]), is_near(side[j]));
        nodes.push(Node {
            pt: pts[i],
            near: near_i,
            cut: false,
            next: 0,
        });
        if near_i == near_j {
            continue;
        }
        // k_in은 구하려는 쪽 끝점, k_out은 반대쪽(선 위 포함) 끝점.
        let (k_in, k_out) = if near_i { (i, j) } else { (j, i) };
        let pt = if side[k_out] == 0.0 {
            pts[k_out]
        } else {
            crossing_point(pts[i], side[i], pts[j], side[j], line)
        };
        if !pt.is_finite() {
            return Err(GeomError::NonFinite);
        }
        // 선을 구하려는 쪽으로 아주 조금 옮기면 교점은 이 변을 따라 k_in 쪽으로 옮겨 간다.
        // 그때 x가 바뀌는 비율이 겹친 교점들의 순서를 정한다.
        let tilt = (pts[k_in].x - pts[k_out].x) / (side[k_in] - side[k_out]).abs();
        crosses.push(Cross {
            node: nodes.len(),
            x: pt.x,
            tilt,
            exit: near_i,
        });
        nodes.push(Node {
            pt,
            near: false,
            cut: true,
            next: 0,
        });
    }
    let ring_len = nodes.len();
    for (k, node) in nodes.iter_mut().enumerate() {
        node.next = if k + 1 == ring_len { 0 } else { k + 1 };
    }

    // 2. 교점을 선을 따라 줄 세우고 둘씩 짝지어 고리를 다시 잇는다.
    crosses.sort_by(|p, q| {
        p.x.total_cmp(&q.x)
            .then(p.tilt.total_cmp(&q.tilt))
            .then(p.node.cmp(&q.node))
    });
    let (pairs, rest) = crosses.as_chunks::<2>();
    if !rest.is_empty() {
        return Err(GeomError::Internal("교점 수가 홀수입니다"));
    }
    // 짝은 "나가는 교점 하나와 들어오는 교점 하나"여야 한다. 단순 다각형이면 늘 그렇고, 어긋났다면
    // 선이 꼭짓점을 반올림 오차만큼 가깝게 스쳐 교점의 순서가 뒤바뀐 것이다. 틀린 조각을 내느니 오류를 돌려준다.
    if pairs.iter().any(|[p, q]| p.exit == q.exit) {
        return Err(TOO_CLOSE);
    }
    for [first, second] in pairs {
        let (p, q) = (first.node, second.node);
        let (p_next, q_next) = (nodes[p].next, nodes[q].next);
        // p에 닿으면 잘린 선을 따라 q의 복사본으로 건너가 q 다음으로 이어 가고, q에 닿으면 그 반대로 간다.
        let p_copy = nodes.len();
        nodes.push(Node {
            next: p_next,
            ..nodes[p]
        });
        let q_copy = nodes.len();
        nodes.push(Node {
            next: q_next,
            ..nodes[q]
        });
        nodes[p].next = q_copy;
        nodes[q].next = p_copy;
    }

    // 3. 구하려는 쪽 꼭짓점에서 출발하는 고리만 따라가 조각으로 만든다(반대쪽 고리는 쓰지 않는다).
    //    구하려는 쪽 고리는 "그쪽 꼭짓점들 → 나가는 교점 → 짝의 복사본 → 다시 그쪽 꼭짓점들"로만 이루어진다.
    let total = nodes.len();
    let mut seen = vec![false; total];
    let mut pieces: Vec<Polygon> = Vec::new();
    for start in 0..total {
        if seen[start] || !nodes[start].near {
            continue;
        }
        let mut out: Vec<Pt> = Vec::new();
        let mut k = start;
        loop {
            let node = nodes[k];
            if seen[k] || out.len() > total || !(node.near || node.cut) {
                return Err(GeomError::Internal("조각의 둘레를 따라갈 수 없습니다"));
            }
            seen[k] = true;
            out.push(node.pt);
            k = node.next;
            if k == start {
                break;
            }
        }
        // 교점 두 개가 같은 자리에 겹치면(꼭짓점만 선에 닿은 경우) 하나로 줄인다. 넓이가 0인 조각은 버린다.
        let piece = Polygon { pts: out }.cleaned();
        if piece.pts.len() < 3 {
            continue;
        }
        let area = piece.signed_area();
        if area == 0.0 || area.is_nan() {
            continue;
        }
        pieces.push(piece);
    }
    Ok(pieces)
}

/// 넓이가 큰 것부터, 같으면 왼쪽, 그다음 위쪽이 먼저 오게 줄 세운다.
fn sort_pieces(pieces: &mut [Polygon]) {
    let key = |p: &Polygon| {
        let b = p.bbox();
        (p.area(), b.map_or(0.0, |b| b.x0), b.map_or(0.0, |b| b.y0))
    };
    pieces.sort_by(|p, q| {
        let (pa, px, py) = key(p);
        let (qa, qx, qy) = key(q);
        qa.total_cmp(&pa)
            .then(px.total_cmp(&qx))
            .then(py.total_cmp(&qy))
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 꼭짓점 목록이 돌려 맞추면 같은지(시작점만 다른 같은 다각형인지).
    fn same_ring(a: &Polygon, b: &[(f64, f64)]) -> bool {
        let n = a.pts.len();
        if n != b.len() {
            return false;
        }
        (0..n).any(|s| (0..n).all(|i| a.pts[(s + i) % n] == Pt::new(b[i].0, b[i].1)))
    }

    /// 조각 목록에 주어진 고리들이 (순서와 시작점은 달라도) 빠짐없이 하나씩 들어 있는지.
    fn same_rings(pieces: &[Polygon], want: &[&[(f64, f64)]]) -> bool {
        pieces.len() == want.len()
            && want
                .iter()
                .all(|w| pieces.iter().filter(|p| same_ring(p, w)).count() == 1)
    }

    #[test]
    fn rect_cut_in_the_middle() {
        let r = Polygon::rect(0.0, 0.0, 10.0, 6.0);
        let (up, down) = r.split_by_line(&LineY::horizontal(2.0)).unwrap();
        assert_eq!((up.len(), down.len()), (1, 1));
        assert!(
            same_ring(&up[0], &[(0.0, 0.0), (10.0, 0.0), (10.0, 2.0), (0.0, 2.0)]),
            "{:?}",
            up[0]
        );
        assert!(
            same_ring(
                &down[0],
                &[(10.0, 2.0), (10.0, 6.0), (0.0, 6.0), (0.0, 2.0)]
            ),
            "{:?}",
            down[0]
        );
        assert_eq!(up[0].signed_area(), 20.0);
        assert_eq!(down[0].signed_area(), 40.0);
        // 도는 방향을 바꿔도 조각의 방향이 따라 바뀔 뿐 같은 모양이다.
        let (up, down) = r.reversed().split_by_line(&LineY::horizontal(2.0)).unwrap();
        assert_eq!(up[0].signed_area(), -20.0);
        assert_eq!(down[0].signed_area(), -40.0);
    }

    #[test]
    fn line_missing_or_touching_the_polygon() {
        let r = Polygon::rect(0.0, 2.0, 10.0, 6.0);
        // 선이 다각형 위를 지나감: 전부 아래쪽
        let (up, down) = r.split_by_line(&LineY::horizontal(1.0)).unwrap();
        assert!(up.is_empty());
        assert_eq!(down, vec![r.clone()]);
        // 선이 다각형 아래를 지나감: 전부 위쪽
        let (up, down) = r.split_by_line(&LineY::horizontal(7.0)).unwrap();
        assert_eq!(up, vec![r.clone()]);
        assert!(down.is_empty());
        // 선이 맨 위 변과 겹침: 전부 아래쪽, 넓이 0인 조각은 없다
        let (up, down) = r.split_by_line(&LineY::horizontal(2.0)).unwrap();
        assert!(up.is_empty());
        assert_eq!(down, vec![r.clone()]);
        // 선이 맨 아래 변과 겹침: 전부 위쪽
        let (up, down) = r.split_by_line(&LineY::horizontal(6.0)).unwrap();
        assert_eq!(up, vec![r.clone()]);
        assert!(down.is_empty());
    }

    #[test]
    fn vertex_touching_the_line_does_not_split() {
        // 아래로 뾰족한 삼각형의 끝이 선에 닿음: 전부 위쪽.
        let t = Polygon::from_xy(&[(0.0, 0.0), (8.0, 0.0), (4.0, 5.0)]);
        let (up, down) = t.split_by_line(&LineY::horizontal(5.0)).unwrap();
        assert_eq!(up, vec![t.clone()]);
        assert!(down.is_empty());
        // 위로 뾰족한 삼각형의 끝이 선에 닿음: 전부 아래쪽.
        let t = Polygon::from_xy(&[(4.0, 5.0), (8.0, 9.0), (0.0, 9.0)]);
        let (up, down) = t.split_by_line(&LineY::horizontal(5.0)).unwrap();
        assert!(up.is_empty());
        assert_eq!(down, vec![t.clone()]);
        // 마름모의 왼쪽·오른쪽 끝이 선 위에 놓임: 위 삼각형과 아래 삼각형으로 갈린다.
        let d = Polygon::from_xy(&[(4.0, 0.0), (8.0, 4.0), (4.0, 8.0), (0.0, 4.0)]);
        let (up, down) = d.split_by_line(&LineY::horizontal(4.0)).unwrap();
        assert!(
            same_rings(&up, &[&[(4.0, 0.0), (8.0, 4.0), (0.0, 4.0)]]),
            "{up:?}"
        );
        assert!(
            same_rings(&down, &[&[(8.0, 4.0), (4.0, 8.0), (0.0, 4.0)]]),
            "{down:?}"
        );
        // 위쪽 판(y 0..2)에 아래로 뾰족한 이(끝이 (2,5))와 다리(x 5..8, y 9까지)가 달린 모양.
        // 이의 끝은 선에 닿기만 하고 다리는 선을 건넌다: 닿은 끝에서는 조각이 생기지 않는다.
        let w = Polygon::from_xy(&[
            (0.0, 0.0),
            (8.0, 0.0),
            (8.0, 9.0),
            (5.0, 9.0),
            (5.0, 2.0),
            (3.0, 2.0),
            (2.0, 5.0),
            (1.0, 2.0),
            (0.0, 2.0),
        ]);
        assert!(w.is_simple());
        assert_eq!(w.signed_area(), 40.0);
        let (up, down) = w.split_by_line(&LineY::horizontal(5.0)).unwrap();
        assert_eq!((up.len(), down.len()), (1, 1), "{up:?} {down:?}");
        assert!(
            same_ring(&down[0], &[(8.0, 5.0), (8.0, 9.0), (5.0, 9.0), (5.0, 5.0)]),
            "{:?}",
            down[0]
        );
        assert_eq!((up[0].signed_area(), down[0].signed_area()), (28.0, 12.0));
        assert!(up[0].is_simple() && up[0].len() == 9, "{:?}", up[0]);
    }

    #[test]
    fn notch_vertex_on_the_line_in_both_directions() {
        // 위에서 V자로 파인 사각형. 파인 끝 (5,5)가 선 위에 놓인다(오목 꼭짓점에서 교점 두 개가 겹친다).
        let xy = [
            (0.0, 0.0),
            (4.0, 0.0),
            (5.0, 5.0),
            (6.0, 0.0),
            (10.0, 0.0),
            (10.0, 10.0),
            (0.0, 10.0),
        ];
        for poly in [Polygon::from_xy(&xy), Polygon::from_xy(&xy).reversed()] {
            let (up, down) = poly.split_by_line(&LineY::horizontal(5.0)).unwrap();
            assert_eq!((up.len(), down.len()), (2, 1), "{up:?} {down:?}");
            assert_eq!(up[0].area(), 22.5);
            assert_eq!(up[1].area(), 22.5);
            assert_eq!(down[0].area(), 50.0);
            // 넓이가 같으면 왼쪽 조각이 먼저.
            assert_eq!(up[0].bbox().unwrap().x0, 0.0);
            assert_eq!(up[1].bbox().unwrap().x0, 5.0);
            assert_eq!(
                down[0].len(),
                4,
                "선에 닿기만 한 꼭짓점은 아래 조각에 남지 않는다: {:?}",
                down[0]
            );
            assert_eq!(down[0].signed_area().signum(), poly.signed_area().signum());
            assert!(up.iter().chain(&down).all(Polygon::is_simple));
        }
    }

    #[test]
    fn pieces_touching_at_a_point_on_the_line_come_out_separately() {
        // 아래에서 V자로 파인 오각형: 파인 끝 (4,0)이 선 위에 놓인다. 선 아래쪽은 그 점에서만 닿는 삼각형 둘이다.
        let xy = [(0.0, -4.0), (8.0, -4.0), (8.0, 2.0), (4.0, 0.0), (0.0, 2.0)];
        for poly in [Polygon::from_xy(&xy), Polygon::from_xy(&xy).reversed()] {
            let (up, down) = poly.split_by_line(&LineY::horizontal(0.0)).unwrap();
            assert!(
                same_rings(&up, &[&[(0.0, -4.0), (8.0, -4.0), (8.0, 0.0), (0.0, 0.0)]])
                    || same_rings(&up, &[&[(0.0, 0.0), (8.0, 0.0), (8.0, -4.0), (0.0, -4.0)]]),
                "{up:?}"
            );
            assert_eq!(down.len(), 2, "{down:?}");
            assert!(
                down.iter()
                    .all(|p| p.is_simple() && p.len() == 3 && p.area() == 4.0),
                "{down:?}"
            );
            assert_eq!(down[0].bbox().unwrap().x0, 0.0);
            assert_eq!(down[1].bbox().unwrap().x0, 4.0);
            assert_eq!(down[0].signed_area().signum(), poly.signed_area().signum());
        }
        // 위아래를 뒤집은 모양: 이번에는 선 위쪽이 한 점에서만 닿는 삼각형 둘이다.
        let flipped: Vec<(f64, f64)> = xy.iter().map(|&(x, y)| (x, -y)).collect();
        for poly in [
            Polygon::from_xy(&flipped),
            Polygon::from_xy(&flipped).reversed(),
        ] {
            let (up, down) = poly.split_by_line(&LineY::horizontal(0.0)).unwrap();
            assert_eq!((up.len(), down.len()), (2, 1), "{up:?} {down:?}");
            assert!(
                up.iter()
                    .all(|p| p.is_simple() && p.len() == 3 && p.area() == 4.0),
                "{up:?}"
            );
            assert!(down[0].is_simple() && down[0].len() == 4 && down[0].area() == 32.0);
        }
    }

    #[test]
    fn pieces_joined_only_by_an_edge_on_the_line_come_out_separately() {
        // 위쪽 판(y -4..0)에 아래로 다리 둘(x 0..3, 7..10)이 달린 모양. 다리 사이의 변 (7,0)-(3,0)이 선 위에 놓인다.
        let xy = [
            (0.0, -4.0),
            (10.0, -4.0),
            (10.0, 3.0),
            (7.0, 3.0),
            (7.0, 0.0),
            (3.0, 0.0),
            (3.0, 3.0),
            (0.0, 3.0),
        ];
        for poly in [Polygon::from_xy(&xy), Polygon::from_xy(&xy).reversed()] {
            let (up, down) = poly.split_by_line(&LineY::horizontal(0.0)).unwrap();
            assert_eq!((up.len(), down.len()), (1, 2), "{up:?} {down:?}");
            assert!(
                up[0].is_simple() && up[0].len() == 4 && up[0].area() == 40.0,
                "{:?}",
                up[0]
            );
            assert!(
                down.iter()
                    .all(|p| p.is_simple() && p.len() == 4 && p.area() == 9.0),
                "{down:?}"
            );
            assert_eq!(down[0].bbox().unwrap().x0, 0.0);
            assert_eq!(down[1].bbox().unwrap().x0, 7.0);
        }
        // 위아래를 뒤집으면 위쪽이 둘로 나온다.
        let flipped: Vec<(f64, f64)> = xy.iter().map(|&(x, y)| (x, -y)).collect();
        let (up, down) = Polygon::from_xy(&flipped)
            .split_by_line(&LineY::horizontal(0.0))
            .unwrap();
        assert_eq!((up.len(), down.len()), (2, 1), "{up:?} {down:?}");
        assert!(up.iter().all(|p| p.is_simple() && p.area() == 9.0));
        assert!(down[0].is_simple() && down[0].area() == 40.0);
    }

    #[test]
    fn slanted_line_through_vertices() {
        // 선 y = x가 정사각형의 두 모서리를 지난다: 삼각형 둘.
        let sq = Polygon::rect(0.0, 0.0, 6.0, 6.0);
        let (up, down) = sq.split_by_line(&LineY::new(0.0, 1.0)).unwrap();
        assert!(
            same_rings(&up, &[&[(0.0, 0.0), (6.0, 0.0), (6.0, 6.0)]]),
            "{up:?}"
        );
        assert!(
            same_rings(&down, &[&[(6.0, 6.0), (0.0, 6.0), (0.0, 0.0)]]),
            "{down:?}"
        );
        // 선 y = x가 한 모서리만 스친다(나머지는 모두 위쪽): 갈리지 않는다.
        let tri = Polygon::from_xy(&[(2.0, 2.0), (6.0, 0.0), (6.0, 5.0)]);
        let (up, down) = tri.split_by_line(&LineY::new(0.0, 1.0)).unwrap();
        assert_eq!(up, vec![tri.clone()]);
        assert!(down.is_empty());
    }

    #[test]
    fn vertices_within_rounding_error_of_the_line_count_as_on_the_line() {
        // 아래로 뾰족한 삼각형의 끝이 선을 끝자리 하나만큼 넘었다: 선에 닿은 것으로 보고 가르지 않는다.
        let tip = 5.0 + 4.0 * f64::EPSILON;
        assert!(tip > 5.0);
        let t = Polygon::from_xy(&[(0.0, 0.0), (8.0, 0.0), (4.0, tip)]);
        let (up, down) = t.split_by_line(&LineY::horizontal(5.0)).unwrap();
        assert_eq!(up, vec![t.clone()]);
        assert!(down.is_empty());
        // 눈에 띄게 넘으면(0.000001) 작은 조각이 나온다: 밑변 1.6e-6, 높이 1e-6인 삼각형.
        let t = Polygon::from_xy(&[(0.0, 0.0), (8.0, 0.0), (4.0, 5.000001)]);
        let (up, down) = t.split_by_line(&LineY::horizontal(5.0)).unwrap();
        assert_eq!((up.len(), down.len()), (1, 1));
        assert!((down[0].area() - 8e-13).abs() < 1e-14, "{}", down[0].area());
        // V자로 파인 끝이 선에서 끝자리만큼 모자라거나 넘쳐도 정확히 닿은 것과 같은 조각이 나온다.
        for dy in [-3.0 * f64::EPSILON, 0.0, 3.0 * f64::EPSILON] {
            let notch = Polygon::from_xy(&[
                (0.0, 0.0),
                (4.0, 0.0),
                (5.0, 5.0 + dy),
                (6.0, 0.0),
                (10.0, 0.0),
                (10.0, 10.0),
                (0.0, 10.0),
            ]);
            let (up, down) = notch.split_by_line(&LineY::horizontal(5.0)).unwrap();
            assert_eq!((up.len(), down.len()), (2, 1), "dy = {dy:e}");
            assert!(
                up.iter().chain(&down).all(Polygon::is_simple),
                "dy = {dy:e}"
            );
            assert_eq!(down[0].len(), 4, "dy = {dy:e}");
            let total: f64 = up.iter().chain(&down).map(Polygon::area).sum();
            assert!((total - notch.area()).abs() < 1e-12, "dy = {dy:e}");
        }
    }

    #[test]
    fn offset_rectangles_share_part_of_the_line() {
        // 위 사각형 x 0..10, 아래 사각형 x 2..12가 y = 5에서 붙은 계단 모양.
        let z = Polygon::from_xy(&[
            (0.0, 0.0),
            (10.0, 0.0),
            (10.0, 5.0),
            (12.0, 5.0),
            (12.0, 10.0),
            (2.0, 10.0),
            (2.0, 5.0),
            (0.0, 5.0),
        ]);
        let (up, down) = z.split_by_line(&LineY::horizontal(5.0)).unwrap();
        assert_eq!((up.len(), down.len()), (1, 1));
        assert!(
            same_ring(&up[0], &[(0.0, 0.0), (10.0, 0.0), (10.0, 5.0), (0.0, 5.0)]),
            "{:?}",
            up[0]
        );
        assert!(
            same_ring(
                &down[0],
                &[(12.0, 5.0), (12.0, 10.0), (2.0, 10.0), (2.0, 5.0)]
            ),
            "{:?}",
            down[0]
        );
    }

    #[test]
    fn errors() {
        let r = Polygon::rect(0.0, 0.0, 10.0, 6.0);
        assert_eq!(
            r.split_by_line(&LineY::new(f64::NAN, 0.0)),
            Err(GeomError::NonFinite)
        );
        assert_eq!(
            r.split_by_line(&LineY::new(0.0, f64::INFINITY)),
            Err(GeomError::NonFinite)
        );
        let two = Polygon::from_xy(&[(0.0, 0.0), (4.0, 0.0)]);
        assert_eq!(
            two.split_by_line(&LineY::horizontal(1.0)),
            Err(GeomError::TooFewPoints { needed: 3, got: 2 })
        );
        let bow = Polygon::from_xy(&[(0.0, 0.0), (4.0, 4.0), (4.0, 0.0), (0.0, 4.0)]);
        assert_eq!(
            bow.split_by_line(&LineY::horizontal(1.0)),
            Err(GeomError::NotSimple)
        );
        let nan = Polygon::from_xy(&[(0.0, 0.0), (4.0, f64::NAN), (4.0, 0.0)]);
        assert_eq!(
            nan.split_by_line(&LineY::horizontal(1.0)),
            Err(GeomError::NonFinite)
        );
        // 아주 큰 좌표: 선에서의 높이를 계산하다 넘치면 오류로 돌려준다.
        let huge = Polygon::from_xy(&[(-1e308, -1e308), (1e308, -1e308), (0.0, 1e308)]);
        assert_eq!(
            huge.split_by_line(&LineY::new(1e308, 1e10)),
            Err(GeomError::NonFinite)
        );
    }
}
