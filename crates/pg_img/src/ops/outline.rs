//! 마스크 외곽선 추적과 Douglas-Peucker 단순화.

use super::mask::largest_component_runs;
use super::{OpError, alloc, check};
use crate::Mask;
use crate::geom::{GeomError, Polygon, Pt, Segment};

/// 마스크에서 가장 큰 덩어리의 **바깥 윤곽**을 화소 가장자리를 따라 추적한다.
///
/// - 덩어리는 4방향으로 이어진 켜진 화소의 묶음이다([`super::largest_component`]와 같은 기준, 같은 선택 규칙).
/// - 돌려주는 꼭짓점은 **화소 가장자리 좌표**(화소 모서리, 정수 값)이고 방향이 바뀌는 모서리만 담는다.
///   화소 `(x, y)` 하나짜리 덩어리면 `(x,y) → (x+1,y) → (x+1,y+1) → (x,y+1)`이다.
/// - 첫 꼭짓점은 덩어리의 맨 위 행에서 맨 왼쪽 화소의 왼쪽 위 모서리이고, 화면에서 **시계 방향**으로 돈다
///   (부호 있는 넓이가 양수).
/// - 덩어리 안의 구멍은 따라가지 않는다. 그래서 이 다각형을 [`Polygon::rasterize`]로 칠하면
///   "덩어리 + 구멍을 메운 것"이 정확히 나온다.
/// - 덩어리의 두 화소가 대각으로만 닿은 곳에서는 윤곽이 그 모서리를 두 번 지난다. 그때는 같은 꼭짓점이
///   두 번 나오고 [`Polygon::is_simple`]이 `false`가 되지만 칠한 결과는 여전히 정확하다.
///
/// 켜진 화소가 없으면 `None`.
pub fn trace_outline(mask: &Mask) -> Result<Option<Polygon>, OpError> {
    check(mask)?;
    let runs = largest_component_runs(mask);
    let Some(first) = runs.first().copied() else {
        return Ok(None);
    };
    let (w, h) = (mask.w, mask.h);
    let mut comp = alloc(w, h, 0u8)?;
    for r in &runs {
        comp.data[r.y * w + r.x0..r.y * w + r.x1].fill(1);
    }
    let (wi, hi) = (
        i64::try_from(w).map_err(|_| OpError::TooLarge)?,
        i64::try_from(h).map_err(|_| OpError::TooLarge)?,
    );
    let on = |x: i64, y: i64| {
        x >= 0 && y >= 0 && x < wi && y < hi && comp.data[(y * wi + x) as usize] != 0
    };

    // 방향: 0 오른쪽, 1 아래, 2 왼쪽, 3 위. 덩어리를 늘 진행 방향의 오른쪽에 두고 모서리에서 모서리로 걷는다.
    const DX: [i64; 4] = [1, 0, -1, 0];
    const DY: [i64; 4] = [0, 1, 0, -1];
    // 모서리 (px, py)에서 방향 d로 볼 때 앞쪽 오른편 화소와 앞쪽 왼편 화소.
    let ahead = |px: i64, py: i64, d: usize| match d {
        0 => ((px, py), (px, py - 1)),
        1 => ((px - 1, py), (px, py)),
        2 => ((px - 1, py - 1), (px - 1, py)),
        _ => ((px, py - 1), (px - 1, py - 1)),
    };
    let (sx, sy) = (first.x0 as i64, first.y as i64);
    let (mut px, mut py, mut d) = (sx, sy, 0usize);
    let mut pts: Vec<Pt> = vec![Pt::new(sx as f64, sy as f64)];
    // 윤곽은 화소 가장자리를 한 번씩만 지나므로 걸음 수는 가장자리 수(2wh + w + h)를 넘지 못한다.
    let limit = (w as u128) * (h as u128) * 2 + (w as u128) + (h as u128) + 4;
    let mut steps: u128 = 0;
    loop {
        px += DX[d];
        py += DY[d];
        if px == sx && py == sy {
            break;
        }
        let (right, left) = ahead(px, py, d);
        // 오른편이 비었으면 오른쪽으로 꺾고, 오른편과 왼편이 모두 찼으면 왼쪽으로 꺾고, 아니면 곧장 간다.
        // 오른편을 먼저 보므로 대각으로만 닿은 화소로는 건너가지 않는다(4방향 연결).
        let nd = if !on(right.0, right.1) {
            (d + 1) % 4
        } else if on(left.0, left.1) {
            (d + 3) % 4
        } else {
            d
        };
        if nd != d {
            pts.push(Pt::new(px as f64, py as f64));
            d = nd;
        }
        steps += 1;
        if steps > limit {
            return Err(OpError::Geom(GeomError::Internal(
                "외곽선이 닫히지 않습니다",
            )));
        }
    }
    Ok(Some(Polygon { pts }))
}

/// 설정값 `eps`가 0 이상의 유한한 수인지 확인한다.
fn check_eps(eps: f64) -> Result<(), OpError> {
    if eps.is_nan() || eps < 0.0 || !eps.is_finite() {
        return Err(OpError::BadParam(
            "허용 오차는 0 이상의 유한한 수여야 합니다",
        ));
    }
    Ok(())
}

/// Douglas-Peucker: `pts[first..=last]` 구간에서 남길 점을 `keep`에 표시한다(양 끝은 부르는 쪽이 표시).
/// 두 끝을 이은 선분에서 가장 먼 점이 `eps`보다 멀면 그 점을 남기고 양쪽을 다시 나눈다.
/// 거리가 같은 점이 여럿이면 번호가 가장 작은 점을 고른다. 깊은 재귀를 피하려고 스택으로 돈다.
fn mark_kept(pts: &[Pt], first: usize, last: usize, eps: f64, keep: &mut [bool]) {
    let mut stack: Vec<(usize, usize)> = vec![(first, last)];
    while let Some((i, j)) = stack.pop() {
        if j <= i + 1 {
            continue;
        }
        let chord = Segment {
            a: pts[i],
            b: pts[j],
        };
        let mut far = i;
        let mut far_dist = -1.0f64;
        for (k, p) in pts.iter().enumerate().take(j).skip(i + 1) {
            let dist = chord.distance(*p);
            if dist > far_dist {
                far = k;
                far_dist = dist;
            }
        }
        if far_dist > eps {
            keep[far] = true;
            stack.push((i, far));
            stack.push((far, j));
        }
    }
}

/// 열린 꺾은선을 Douglas-Peucker 방법으로 줄인다.
///
/// 첫 점과 끝 점은 항상 남는다. 버린 점은 모두, 남은 점을 이은 꺾은선에서 `eps` 이하로 떨어져 있다
/// (거리는 선분까지의 거리로 잰다). 남는 점은 입력의 점 그대로이고 순서도 같다. `eps == 0`이면 선분 위에
/// 정확히 놓인 점만 버린다.
///
/// 오류: `eps`가 음수이거나 유한하지 않으면 [`OpError::BadParam`], 좌표가 유한하지 않으면
/// [`GeomError::NonFinite`]를 담은 [`OpError::Geom`].
pub fn simplify_polyline(pts: &[Pt], eps: f64) -> Result<Vec<Pt>, OpError> {
    check_eps(eps)?;
    if !pts.iter().all(|p| p.is_finite()) {
        return Err(OpError::Geom(GeomError::NonFinite));
    }
    let n = pts.len();
    if n <= 2 {
        return Ok(pts.to_vec());
    }
    let mut keep = vec![false; n];
    keep[0] = true;
    keep[n - 1] = true;
    mark_kept(pts, 0, n - 1, eps, &mut keep);
    Ok(pts
        .iter()
        .zip(&keep)
        .filter(|&(_, &k)| k)
        .map(|(p, _)| *p)
        .collect())
}

/// 닫힌 다각형 윤곽을 Douglas-Peucker 방법으로 줄인다.
///
/// 방법: 맨 위(같으면 맨 왼쪽) 꼭짓점 A와, A에서 가장 먼 꼭짓점 B를 고정점으로 삼아 윤곽을 두 꺾은선
/// (A→B, B→A)으로 나누고 각각 [`simplify_polyline`]처럼 줄인다. 고정점을 좌표로 고르므로 입력의 시작
/// 꼭짓점이 달라도 같은 모양이 나온다.
///
/// - 결과는 A에서 시작하고 도는 방향은 입력과 같다. 남는 꼭짓점은 입력의 꼭짓점 그대로다.
/// - 버린 꼭짓점은 모두 결과 윤곽에서 `eps` 이하로 떨어져 있다.
/// - 연달아 놓인 같은 점은 먼저 하나로 줄인다. 꼭짓점이 3개 이하면 그대로 돌려준다.
/// - 입력의 꼭짓점이 4개 이상이면 결과는 3개 이상을 유지한다(너무 납작해 두 점만 남으면 A-B 선분에서
///   가장 먼 꼭짓점을 하나 더 살린다).
/// - 단순화 때문에 자기 교차가 생길 수 있다(드물다). 필요하면 결과에 [`Polygon::is_simple`]을 부른다.
///
/// 오류: [`simplify_polyline`]과 같다.
pub fn simplify_polygon(poly: &Polygon, eps: f64) -> Result<Polygon, OpError> {
    check_eps(eps)?;
    if !poly.is_finite() {
        return Err(OpError::Geom(GeomError::NonFinite));
    }
    let pts = poly.cleaned().pts;
    let n = pts.len();
    if n <= 3 {
        return Ok(Polygon { pts });
    }
    // 고정점 A: 맨 위, 같으면 맨 왼쪽, 그래도 같으면 번호가 작은 꼭짓점.
    let mut a = 0usize;
    for (i, p) in pts.iter().enumerate() {
        if p.y < pts[a].y || (p.y == pts[a].y && p.x < pts[a].x) {
            a = i;
        }
    }
    // A에서 시작해 한 바퀴 돌아 A로 끝나는 꺾은선(점 n+1개).
    let ring: Vec<Pt> = (0..=n).map(|k| pts[(a + k) % n]).collect();
    // 고정점 B: A에서 가장 먼 꼭짓점(같으면 A에서 돌며 먼저 만나는 것).
    let mut b = 1usize;
    let mut b_dist = -1.0f64;
    for (k, p) in ring.iter().enumerate().take(n).skip(1) {
        let dist = p.dist(ring[0]);
        if dist > b_dist {
            b = k;
            b_dist = dist;
        }
    }
    let mut keep = vec![false; n + 1];
    keep[0] = true;
    keep[b] = true;
    keep[n] = true;
    mark_kept(&ring, 0, b, eps, &mut keep);
    mark_kept(&ring, b, n, eps, &mut keep);
    if keep[..n].iter().filter(|&&k| k).count() < 3 {
        // 두 점만 남았다: A-B 선분에서 가장 먼 꼭짓점을 하나 더 살려 다각형으로 남긴다.
        let chord = Segment {
            a: ring[0],
            b: ring[b],
        };
        let mut far = 0usize;
        let mut far_dist = -1.0f64;
        for (k, p) in ring.iter().enumerate().take(n).skip(1) {
            if k == b {
                continue;
            }
            let dist = chord.distance(*p);
            if dist > far_dist {
                far = k;
                far_dist = dist;
            }
        }
        keep[far] = true;
    }
    let out: Vec<Pt> = ring[..n]
        .iter()
        .zip(&keep[..n])
        .filter(|&(_, &k)| k)
        .map(|(p, _)| *p)
        .collect();
    Ok(Polygon { pts: out })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Image;

    fn mask(rows: &[&str]) -> Mask {
        let w = rows[0].len();
        let data: Vec<u8> = rows
            .iter()
            .flat_map(|r| r.bytes().map(|b| u8::from(b == b'#')))
            .collect();
        Mask::from_vec(w, rows.len(), data).unwrap()
    }

    fn xy(poly: &Polygon) -> Vec<(f64, f64)> {
        poly.pts.iter().map(|p| (p.x, p.y)).collect()
    }

    #[test]
    fn single_pixel_and_rectangle() {
        let one = trace_outline(&mask(&["...", ".#.", "..."]))
            .unwrap()
            .unwrap();
        assert_eq!(
            xy(&one),
            vec![(1.0, 1.0), (2.0, 1.0), (2.0, 2.0), (1.0, 2.0)]
        );
        assert_eq!(one.signed_area(), 1.0);

        let rect = trace_outline(&mask(&[".....", ".###.", ".###.", "....."]))
            .unwrap()
            .unwrap();
        assert_eq!(
            xy(&rect),
            vec![(1.0, 1.0), (4.0, 1.0), (4.0, 3.0), (1.0, 3.0)]
        );
        assert_eq!(rect.signed_area(), 6.0);
        assert!(rect.is_simple());

        // 영상 전체가 켜진 경우: 영상의 네 모서리
        let full = trace_outline(&mask(&["###", "###"])).unwrap().unwrap();
        assert_eq!(
            xy(&full),
            vec![(0.0, 0.0), (3.0, 0.0), (3.0, 2.0), (0.0, 2.0)]
        );
    }

    #[test]
    fn l_shape_and_hole() {
        // ㄴ자
        let m = mask(&["#...", "#...", "###."]);
        let l = trace_outline(&m).unwrap().unwrap();
        assert_eq!(
            xy(&l),
            vec![
                (0.0, 0.0),
                (1.0, 0.0),
                (1.0, 2.0),
                (3.0, 2.0),
                (3.0, 3.0),
                (0.0, 3.0)
            ]
        );
        assert_eq!(l.signed_area(), 5.0);
        assert_eq!(l.rasterize(4, 3).unwrap(), m);

        // 구멍이 있는 고리: 바깥 윤곽만 따라가고, 칠하면 구멍이 메워진다.
        let ring = mask(&["###", "#.#", "###"]);
        let o = trace_outline(&ring).unwrap().unwrap();
        assert_eq!(xy(&o), vec![(0.0, 0.0), (3.0, 0.0), (3.0, 3.0), (0.0, 3.0)]);
        assert_eq!(o.rasterize(3, 3).unwrap(), mask(&["###", "###", "###"]));
    }

    #[test]
    fn picks_largest_component_and_handles_empty() {
        let m = mask(&["##....", "##..#.", "......"]);
        let o = trace_outline(&m).unwrap().unwrap();
        assert_eq!(xy(&o), vec![(0.0, 0.0), (2.0, 0.0), (2.0, 2.0), (0.0, 2.0)]);
        assert_eq!(trace_outline(&mask(&["...", "..."])).unwrap(), None);
        let e: Mask = Image::new(0, 0);
        assert_eq!(trace_outline(&e), Err(OpError::Empty));
    }

    #[test]
    fn diagonal_pinch_visits_the_corner_twice() {
        // (1,1)과 (2,2)가 대각으로만 닿지만 위쪽·오른쪽으로 돌아 이어진 덩어리.
        let m = mask(&[".###", ".#.#", "..##"]);
        let o = trace_outline(&m).unwrap().unwrap();
        assert_eq!(
            xy(&o),
            vec![
                (1.0, 0.0),
                (4.0, 0.0),
                (4.0, 3.0),
                (2.0, 3.0),
                (2.0, 2.0),
                (3.0, 2.0),
                (3.0, 1.0),
                (2.0, 1.0),
                (2.0, 2.0),
                (1.0, 2.0),
            ]
        );
        assert_eq!(o.signed_area(), 7.0);
        assert!(!o.is_simple());
        // 대각 틈 안쪽의 꺼진 화소 (2,1)은 칠해지지 않는다.
        assert_eq!(o.rasterize(4, 3).unwrap(), m);
    }

    #[test]
    fn polyline_simplification() {
        let p = |x: f64, y: f64| Pt::new(x, y);
        // 일직선 위의 점은 eps 0에서도 사라진다.
        let line = [p(0.0, 0.0), p(1.0, 0.0), p(2.0, 0.0), p(5.0, 0.0)];
        assert_eq!(
            simplify_polyline(&line, 0.0).unwrap(),
            vec![p(0.0, 0.0), p(5.0, 0.0)]
        );
        // 높이 1짜리 혹: eps가 1보다 작으면 남고, 1 이상이면 사라진다.
        let bump = [p(0.0, 0.0), p(2.0, 1.0), p(4.0, 0.0)];
        assert_eq!(simplify_polyline(&bump, 0.99).unwrap(), bump.to_vec());
        assert_eq!(
            simplify_polyline(&bump, 1.0).unwrap(),
            vec![p(0.0, 0.0), p(4.0, 0.0)]
        );
        // 교과서 예: 가장 먼 점부터 살린다.
        let zig = [
            p(0.0, 0.0),
            p(1.0, 0.1),
            p(2.0, -0.1),
            p(3.0, 5.0),
            p(4.0, 6.0),
            p(5.0, 7.0),
            p(6.0, 8.1),
            p(7.0, 9.0),
            p(8.0, 9.0),
            p(9.0, 9.0),
        ];
        assert_eq!(
            simplify_polyline(&zig, 1.0).unwrap(),
            vec![
                p(0.0, 0.0),
                p(2.0, -0.1),
                p(3.0, 5.0),
                p(7.0, 9.0),
                p(9.0, 9.0)
            ]
        );
        // 짧은 입력과 오류
        assert_eq!(simplify_polyline(&[], 1.0).unwrap(), vec![]);
        assert_eq!(
            simplify_polyline(&line[..2], 1.0).unwrap(),
            line[..2].to_vec()
        );
        assert!(matches!(
            simplify_polyline(&line, -1.0),
            Err(OpError::BadParam(_))
        ));
        assert!(matches!(
            simplify_polyline(&line, f64::NAN),
            Err(OpError::BadParam(_))
        ));
        assert_eq!(
            simplify_polyline(&[p(0.0, 0.0), p(f64::NAN, 1.0), p(2.0, 0.0)], 1.0),
            Err(OpError::Geom(GeomError::NonFinite))
        );
    }

    #[test]
    fn polygon_simplification() {
        // 변 가운데에 군더더기 꼭짓점이 있는 직사각형: eps 0으로 네 모서리만 남는다.
        let noisy = Polygon::from_xy(&[
            (5.0, 0.0),
            (10.0, 0.0),
            (10.0, 3.0),
            (10.0, 6.0),
            (4.0, 6.0),
            (0.0, 6.0),
            (0.0, 2.0),
            (0.0, 0.0),
        ]);
        let s = simplify_polygon(&noisy, 0.0).unwrap();
        assert_eq!(
            xy(&s),
            vec![(0.0, 0.0), (10.0, 0.0), (10.0, 6.0), (0.0, 6.0)]
        );
        assert_eq!(s.signed_area(), noisy.signed_area());
        // 시작 꼭짓점을 돌려도, 방향을 뒤집어도 같은 네 모서리가 남는다.
        let mut rotated = noisy.clone();
        rotated.pts.rotate_left(3);
        assert_eq!(simplify_polygon(&rotated, 0.0).unwrap(), s);
        let r = simplify_polygon(&noisy.reversed(), 0.0).unwrap();
        assert_eq!(
            xy(&r),
            vec![(0.0, 0.0), (0.0, 6.0), (10.0, 6.0), (10.0, 0.0)]
        );

        // 계단 모양 빗변(화소 윤곽): eps 1이면 직각삼각형 세 꼭짓점으로 줄어든다.
        let stairs = Polygon::from_xy(&[
            (0.0, 0.0),
            (1.0, 0.0),
            (1.0, 1.0),
            (2.0, 1.0),
            (2.0, 2.0),
            (3.0, 2.0),
            (3.0, 3.0),
            (4.0, 3.0),
            (4.0, 4.0),
            (0.0, 4.0),
        ]);
        let s = simplify_polygon(&stairs, 1.0).unwrap();
        assert_eq!(xy(&s), vec![(0.0, 0.0), (4.0, 4.0), (0.0, 4.0)]);
        // eps가 작으면 계단이 그대로 남는다.
        assert_eq!(simplify_polygon(&stairs, 0.1).unwrap(), stairs);

        // 꼭짓점이 3개 이하면 그대로, 연달아 같은 점은 줄인다.
        let tri = Polygon::from_xy(&[(0.0, 0.0), (4.0, 0.0), (0.0, 3.0)]);
        assert_eq!(simplify_polygon(&tri, 100.0).unwrap(), tri);
        let dup = Polygon::from_xy(&[(0.0, 0.0), (0.0, 0.0), (4.0, 0.0), (0.0, 3.0)]);
        assert_eq!(simplify_polygon(&dup, 100.0).unwrap(), tri);
        // eps가 아주 커도 꼭짓점 3개는 남는다.
        let big = simplify_polygon(&stairs, 1000.0).unwrap();
        assert_eq!(big.len(), 3);
        assert!(big.area() > 0.0);
        // 오류
        assert!(matches!(
            simplify_polygon(&tri, -0.5),
            Err(OpError::BadParam(_))
        ));
        assert!(matches!(
            simplify_polygon(&tri, f64::INFINITY),
            Err(OpError::BadParam(_))
        ));
        let nan = Polygon::from_xy(&[(0.0, 0.0), (f64::NAN, 0.0), (0.0, 3.0), (1.0, 1.0)]);
        assert_eq!(
            simplify_polygon(&nan, 1.0),
            Err(OpError::Geom(GeomError::NonFinite))
        );
        assert_eq!(
            simplify_polygon(&Polygon::default(), 1.0).unwrap(),
            Polygon::default()
        );
    }
}
