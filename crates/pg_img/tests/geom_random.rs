//! 고정 시드 무작위 다각형으로 보는 성질들:
//! - rasterize와 contains가 모든 화소 중심에서 일치한다(단순 다각형, 격자에 맞춘 다각형, 자기 교차 다각형 모두).
//! - 정수 산술로 따로 계산한 정확한 안팎 판정과 일치한다.
//! - 변을 함께 쓰는 다각형들은 화소를 겹치거나 비우지 않는다.
//! - 선으로 가른 조각들은 넓이와 화소가 원래 다각형과 맞는다.
//! - 퇴화 입력(점 2개, 넓이 0, NaN, 화면 밖, 아주 큰 좌표)에서 panic하지 않는다.

mod common;

use common::{Rng, art, count, mask_by_contains, star_polygon};
use pg_img::geom::{GeomError, LineY, Polygon, Pt, Segment};
use pg_img::{Image, Labels, Mask};

/// pixel_runs가 마스크와 같은 화소를, 정렬된 채로, 겹치거나 맞닿지 않게 내는지.
fn assert_runs_match(poly: &Polygon, mask: &Mask) {
    let runs = poly.pixel_runs(mask.w, mask.h).unwrap();
    let mut from_runs = Mask::new(mask.w, mask.h);
    let mut prev: Option<(usize, usize)> = None;
    for r in &runs {
        assert!(r.x0 < r.x1 && r.x1 <= mask.w && r.y < mask.h, "{r:?}");
        if let Some((py, px1)) = prev {
            assert!(
                r.y > py || (r.y == py && r.x0 > px1),
                "묶음이 정렬돼 있지 않거나 맞닿았습니다: {r:?}"
            );
        }
        prev = Some((r.y, r.x1));
        for x in r.x0..r.x1 {
            from_runs.set(x, r.y, 1);
        }
    }
    assert_eq!(&from_runs, mask);
}

/// row_spans가 마스크의 각 행과 같은 화소를 고르는지(중심이 lo <= x < hi 인 화소).
fn assert_row_spans_match(poly: &Polygon, mask: &Mask) {
    for y in 0..mask.h {
        let spans = poly.row_spans(y as f64 + 0.5);
        for pair in spans.windows(2) {
            assert!(
                pair[0].hi < pair[1].lo,
                "구간이 정렬돼 있지 않거나 맞닿았습니다: {pair:?}"
            );
        }
        for x in 0..mask.w {
            let c = x as f64 + 0.5;
            let inside = spans.iter().any(|s| s.lo <= c && c < s.hi);
            assert_eq!(inside, mask.get(x, y) != 0, "화소 ({x}, {y})");
        }
    }
}

#[test]
fn random_simple_polygons_rasterize_equals_contains_at_every_pixel_center() {
    let mut rng = Rng::new(0x5EED_0001);
    let mut total_inside = 0usize;
    for case in 0..300 {
        let (w, h) = (8 + rng.below(56), 8 + rng.below(48));
        let n = 3 + rng.below(30);
        // 일부는 영상 밖으로 크게 나가게 한다.
        let reach = if case % 4 == 0 { 1.5 } else { 0.6 };
        let cx = rng.range(-0.2, 1.2) * w as f64;
        let cy = rng.range(-0.2, 1.2) * h as f64;
        let r_hi = reach * (w.max(h) as f64);
        let mut poly = star_polygon(&mut rng, cx, cy, n, 0.05 * r_hi, r_hi);
        if case % 2 == 1 {
            poly = poly.reversed();
        }
        assert!(
            poly.is_simple(),
            "시험 {case}: 별 모양 다각형은 단순해야 합니다"
        );
        let mask = poly.rasterize(w, h).unwrap();
        let want = mask_by_contains(&poly, w, h);
        assert_eq!(
            mask,
            want,
            "시험 {case} ({w}x{h}, 꼭짓점 {n}개)\n{}\n{}",
            art(&mask),
            art(&want)
        );
        assert_runs_match(&poly, &mask);
        assert_row_spans_match(&poly, &mask);
        // 방향을 뒤집어도 같은 화소가 칠해진다.
        assert_eq!(
            poly.reversed().rasterize(w, h).unwrap(),
            mask,
            "시험 {case}: 방향을 뒤집으면 달라집니다"
        );
        total_inside += count(&mask);
    }
    assert!(
        total_inside > 50_000,
        "시험이 의미 있으려면 안인 화소가 충분해야 합니다: {total_inside}"
    );
}

#[test]
fn col_spans_agree_with_contains_away_from_the_boundary() {
    let mut rng = Rng::new(0x5EED_0002);
    for case in 0..80 {
        let (w, h) = (40usize, 36usize);
        let n = 3 + rng.below(20);
        let poly = star_polygon(&mut rng, 20.0, 18.0, n, 2.0, 17.0);
        let mask = poly.rasterize(w, h).unwrap();
        for x in 0..w {
            let spans = poly.col_spans(x as f64 + 0.5);
            for pair in spans.windows(2) {
                assert!(pair[0].hi < pair[1].lo);
            }
            for y in 0..h {
                let c = y as f64 + 0.5;
                // 구간 끝에서 1e-9 안쪽인 중심은 건너뛴다(가로 주사와 세로 주사의 반올림이 다를 수 있다).
                if spans
                    .iter()
                    .any(|s| (c - s.lo).abs() < 1e-9 || (c - s.hi).abs() < 1e-9)
                {
                    continue;
                }
                let inside = spans.iter().any(|s| s.lo <= c && c < s.hi);
                assert_eq!(inside, mask.get(x, y) != 0, "시험 {case} 화소 ({x}, {y})");
            }
        }
        // 세로 구간 길이의 합(열마다 중심선에서)은 넓이에 가깝다.
        let strip_sum: f64 = (0..w)
            .map(|x| {
                poly.col_spans(x as f64 + 0.5)
                    .iter()
                    .map(|s| s.length())
                    .sum::<f64>()
            })
            .sum();
        assert!(
            (strip_sum - poly.area()).abs() < 0.2 * poly.area() + 4.0,
            "시험 {case}: {strip_sum} vs {}",
            poly.area()
        );
    }
}

/// 정수 산술로 계산한 정확한 안팎 판정. 좌표는 모두 `1/scale`의 배수여야 한다.
/// 돌려주는 값: (안인가, 비스듬한 변 위에 정확히 놓였는가).
fn exact_inside(pts: &[(i64, i64)], px: i64, py: i64) -> (bool, bool) {
    let n = pts.len();
    let mut inside = false;
    let mut on_slanted_edge = false;
    for i in 0..n {
        let (a, b) = (pts[i], pts[(i + 1) % n]);
        let (p, q) = if a.1 <= b.1 { (a, b) } else { (b, a) };
        // 반열린 규칙: p.y <= py < q.y 인 변만 센다(가로 변은 세지 않는다).
        if !(p.1 <= py && py < q.1) {
            continue;
        }
        // 교점 x = p.x + (py - p.y)(q.x - p.x)/(q.y - p.y). px < 교점 ⟺ (px - p.x)(q.y - p.y) < (py - p.y)(q.x - p.x)
        let lhs = (px - p.0) as i128 * (q.1 - p.1) as i128;
        let rhs = (py - p.1) as i128 * (q.0 - p.0) as i128;
        if lhs < rhs {
            inside = !inside;
        }
        if lhs == rhs && p.0 != q.0 {
            on_slanted_edge = true;
        }
    }
    (inside, on_slanted_edge)
}

#[test]
fn grid_snapped_polygons_match_exact_integer_reference() {
    // 꼭짓점을 1/4 격자에 맞추면 화소 중심(1/2 격자)이 변이나 꼭짓점 위에 정확히 놓이는 일이 자주 생긴다.
    // 좌표를 4배 해 정수로 만들고 정수 산술로 판정한 결과와 견준다. 자기 교차 다각형도 섞는다(even-odd 규칙).
    let mut rng = Rng::new(0x5EED_0003);
    let scale = 4i64;
    let (mut ties_axis, mut ties_slanted, mut checked) = (0usize, 0usize, 0usize);
    for case in 0..400 {
        let (w, h) = (6 + rng.below(20), 6 + rng.below(20));
        let n = 3 + rng.below(9);
        let grid: Vec<(i64, i64)> = (0..n)
            .map(|_| {
                (
                    rng.below((w + 4) * scale as usize) as i64 - 2 * scale,
                    rng.below((h + 4) * scale as usize) as i64 - 2 * scale,
                )
            })
            .collect();
        let poly = Polygon::from_xy(
            &grid
                .iter()
                .map(|&(x, y)| (x as f64 / scale as f64, y as f64 / scale as f64))
                .collect::<Vec<_>>(),
        );
        let mask = poly.rasterize(w, h).unwrap();
        // 1) 같은 crate 안의 두 구현은 경계 위에서도 항상 일치해야 한다.
        assert_eq!(mask, mask_by_contains(&poly, w, h), "시험 {case}");
        assert_runs_match(&poly, &mask);
        assert_row_spans_match(&poly, &mask);
        // 2) 정확한 판정과 견준다.
        for y in 0..h {
            for x in 0..w {
                let (px, py) = (x as i64 * scale + scale / 2, y as i64 * scale + scale / 2);
                let (want, slanted_tie) = exact_inside(&grid, px, py);
                if slanted_tie {
                    // 비스듬한 변 위에 정확히 놓인 중심은 교점 계산의 반올림(1e-15 수준)에 따라 갈릴 수 있다.
                    ties_slanted += 1;
                    continue;
                }
                // 가로·세로 변 위에 놓인 중심(왼쪽·위쪽은 안, 오른쪽·아래쪽은 밖)도 여기서 함께 확인된다.
                let on_axis_edge = (0..n).any(|i| {
                    let (a, b) = (grid[i], grid[(i + 1) % n]);
                    (a.0 == b.0 && a.0 == px && py >= a.1.min(b.1) && py <= a.1.max(b.1))
                        || (a.1 == b.1 && a.1 == py && px >= a.0.min(b.0) && px <= a.0.max(b.0))
                });
                ties_axis += usize::from(on_axis_edge);
                checked += 1;
                assert_eq!(
                    mask.get(x, y) != 0,
                    want,
                    "시험 {case} 화소 ({x}, {y}) 다각형 {grid:?}"
                );
            }
        }
    }
    assert!(
        checked > 50_000 && ties_slanted > 100,
        "{checked} {ties_slanted}"
    );
    // 격자 위 다각형에서는 변에 정확히 걸린 중심이 실제로 나와야 시험이 뜻이 있다.
    let _ = ties_axis;
}

#[test]
fn slanted_ties_also_follow_the_rule_when_the_arithmetic_is_exact() {
    // 기울기가 1인 변은 교점 계산이 정확하다: 중심이 변 위에 놓이면 왼쪽·위쪽 경계는 안, 오른쪽·아래쪽은 밖.
    // 마름모 |x - 5| + |y - 5| <= 4 (꼭짓점이 정수): 중심 (i+0.5, j+0.5)가 변 위에 놓인다(|..|+|..| = 4인 중심이 있다).
    let d = Polygon::from_xy(&[(5.0, 1.0), (9.0, 5.0), (5.0, 9.0), (1.0, 5.0)]);
    let m = d.rasterize(10, 10).unwrap();
    let grid = [(10i64, 2i64), (18, 10), (10, 18), (2, 10)];
    let mut on_edge = 0;
    for y in 0..10usize {
        for x in 0..10usize {
            let (px, py) = (2 * x as i64 + 1, 2 * y as i64 + 1);
            let (want, tie) = exact_inside(&grid, px, py);
            on_edge += usize::from(tie);
            assert_eq!(m.get(x, y) != 0, want, "화소 ({x}, {y})");
        }
    }
    assert_eq!(on_edge, 16, "변 위에 놓인 중심은 변마다 4개씩 16개");
    // 넓이는 32. 변 위의 16개 가운데 왼쪽(위·아래) 두 변의 8개만 안으로 들어가 딱 32개가 칠해진다.
    assert_eq!(d.signed_area(), 32.0);
    assert_eq!(count(&m), 32);
}

#[test]
fn integer_rectilinear_polygons_fill_exactly_their_area_and_translate_exactly() {
    // 높이가 제각각인 기둥을 나란히 세운 계단 모양(꼭짓점이 모두 정수): 칠한 화소 수 = 넓이.
    let mut rng = Rng::new(0x5EED_0004);
    for case in 0..200 {
        let cols = 1 + rng.below(8);
        let widths: Vec<usize> = (0..cols).map(|_| 1 + rng.below(4)).collect();
        let heights: Vec<usize> = (0..cols).map(|_| 1 + rng.below(9)).collect();
        // 바닥 y = 10에서 위로 솟은 기둥들: 왼쪽 아래에서 시작해 위쪽 윤곽을 따라 오른쪽으로, 바닥으로 돌아온다.
        let mut xy: Vec<(f64, f64)> = vec![(2.0, 10.0)];
        let mut x = 2usize;
        for (wd, ht) in widths.iter().zip(&heights) {
            xy.push((x as f64, 10.0 - *ht as f64));
            x += wd;
            xy.push((x as f64, 10.0 - *ht as f64));
        }
        xy.push((x as f64, 10.0));
        let poly = Polygon::from_xy(&xy).cleaned();
        let area: usize = widths.iter().zip(&heights).map(|(a, b)| a * b).sum();
        assert_eq!(poly.signed_area(), area as f64, "시험 {case}");
        let (w, h) = (x + 3, 12);
        let mask = poly.rasterize(w, h).unwrap();
        assert_eq!(count(&mask), area, "시험 {case}\n{}", art(&mask));
        // 기둥마다 화소가 정확히 그 자리에 있는지.
        let mut x0 = 2usize;
        for (wd, ht) in widths.iter().zip(&heights) {
            for xx in x0..x0 + wd {
                for yy in 0..h {
                    assert_eq!(
                        mask.get(xx, yy) != 0,
                        yy >= 10 - ht && yy < 10,
                        "시험 {case} ({xx},{yy})"
                    );
                }
            }
            x0 += wd;
        }
        // 정수만큼 옮기면 마스크도 정확히 그만큼 옮겨진다.
        let (dx, dy) = (1 + rng.below(5), 1 + rng.below(4));
        let moved = poly
            .translate(dx as f64, dy as f64)
            .rasterize(w + dx, h + dy)
            .unwrap();
        for yy in 0..h {
            for xx in 0..w {
                assert_eq!(moved.get(xx + dx, yy + dy), mask.get(xx, yy), "시험 {case}");
            }
        }
        assert_eq!(count(&moved), area);
        // 좌표를 2배로 늘이면 화소 수는 4배.
        assert_eq!(
            count(&poly.scale_xy(2.0, 2.0).rasterize(2 * w, 2 * h).unwrap()),
            4 * area
        );
        assert_eq!(
            count(&poly.scale_xy(1.0, 3.0).rasterize(w, 3 * h).unwrap()),
            3 * area
        );
    }
}

#[test]
fn polygons_sharing_edges_cover_each_pixel_exactly_once() {
    // 별 모양 다각형을 중심에서 꼭짓점으로 부채꼴 삼각형으로 나눈다. 삼각형끼리는 변을 함께 쓰므로
    // 삼각형 마스크를 모두 더하면 다각형 마스크와 정확히 같아야 한다(겹치거나 빈 화소가 없다).
    let mut rng = Rng::new(0x5EED_0005);
    let mut used = 0usize;
    for case in 0..120 {
        let (w, h) = (48usize, 40usize);
        let (cx, cy) = (rng.range(18.0, 30.0), rng.range(15.0, 25.0));
        let n = 3 + rng.below(24);
        let mut poly = star_polygon(&mut rng, cx, cy, n, 3.0, 26.0);
        if case % 3 == 0 {
            // 일부는 꼭짓점을 1/2 격자에 맞춰 중심이 변 위에 놓이는 경우를 만든다.
            for p in &mut poly.pts {
                *p = Pt::new((p.x * 2.0).round() / 2.0, (p.y * 2.0).round() / 2.0);
            }
            poly = poly.cleaned();
            if !poly.is_simple() {
                continue;
            }
        }
        // 격자에 맞춘 경우에는 중심도 화소 중심에 놓아, 삼각형들이 함께 쓰는 변과 꼭짓점 위에 화소 중심이 오게 한다.
        let center = if case % 3 == 0 {
            Pt::new(cx.round() + 0.5, cy.round() + 0.5)
        } else {
            Pt::new(cx, cy)
        };
        let k = poly.len();
        let tris: Vec<Polygon> = (0..k)
            .map(|i| Polygon::new(vec![center, poly.pts[i], poly.pts[(i + 1) % k]]))
            .collect();
        // 삼각형이 모두 같은 방향으로 돌아야 겹치지 않고 다각형을 덮는다(꼭짓점을 격자에 맞추다 깨지면 건너뛴다).
        let turn = poly.signed_area().signum();
        if !tris.iter().all(|t| t.signed_area() * turn > 0.0) {
            assert_eq!(
                case % 3,
                0,
                "시험 {case}: 격자에 맞추지 않은 별 모양은 항상 부채꼴로 나뉘어야 합니다"
            );
            continue;
        }
        used += 1;
        let whole = poly.rasterize(w, h).unwrap();
        let mut hits: Labels = Image::new(w, h);
        let mut tri_area = 0.0;
        for tri in &tris {
            // 이웃 삼각형과 함께 쓰는 변은 서로 반대 방향으로 지난다(한쪽은 a→b, 다른 쪽은 b→a).
            tri_area += tri.signed_area();
            for r in tri.pixel_runs(w, h).unwrap() {
                for x in r.x0..r.x1 {
                    hits.set(x, r.y, hits.get(x, r.y) + 1);
                }
            }
        }
        assert!(
            (tri_area - poly.signed_area()).abs() < 1e-9 * poly.area().max(1.0),
            "시험 {case}"
        );
        for i in 0..whole.data.len() {
            assert_eq!(
                hits.data[i],
                u32::from(whole.data[i]),
                "시험 {case} 화소 {i}: 삼각형이 겹치거나 비었습니다"
            );
        }
    }
    assert!(
        used > 90,
        "부채꼴로 나눌 수 있는 다각형이 충분해야 합니다: {used}"
    );
}

#[test]
fn fill_paints_labels_like_rasterize() {
    let mut rng = Rng::new(0x5EED_0006);
    let (w, h) = (40usize, 30usize);
    let mut labels: Labels = Image::new(w, h);
    let mut expect: Labels = Image::new(w, h);
    for id in 1..=12u32 {
        let (cx, cy, n) = (rng.range(0.0, 40.0), rng.range(0.0, 30.0), 3 + rng.below(8));
        let poly = star_polygon(&mut rng, cx, cy, n, 2.0, 12.0);
        let mask = poly.rasterize(w, h).unwrap();
        let painted = poly.fill(&mut labels, id).unwrap();
        assert_eq!(painted, count(&mask));
        for i in 0..mask.data.len() {
            if mask.data[i] != 0 {
                expect.data[i] = id;
            }
        }
    }
    assert_eq!(labels, expect);
    // 오류: 크기 0, 길이가 안 맞는 영상
    let poly = Polygon::rect(0.0, 0.0, 2.0, 2.0);
    let mut empty: Labels = Image::new(0, 4);
    assert_eq!(poly.fill(&mut empty, 1), Err(GeomError::ZeroSize));
    let mut broken = Labels {
        w: 4,
        h: 4,
        data: vec![0; 15],
    };
    assert_eq!(poly.fill(&mut broken, 1), Err(GeomError::Malformed));
}

#[test]
fn split_pieces_add_up_to_the_polygon() {
    let mut rng = Rng::new(0x5EED_0007);
    let (mut multi, mut total) = (0usize, 0usize);
    for case in 0..400 {
        let (w, h) = (64usize, 56usize);
        let n = 3 + rng.below(36);
        let spiky = case % 2 == 0;
        let mut poly = star_polygon(
            &mut rng,
            32.0,
            28.0,
            n,
            if spiky { 1.5 } else { 10.0 },
            27.0,
        );
        if case % 3 == 1 {
            poly = poly.reversed();
        }
        let slope = if case % 5 == 0 {
            0.0
        } else {
            rng.range(-0.5, 0.5)
        };
        let line = LineY::new(rng.range(10.0, 46.0) - slope * 32.0, slope);
        let (up, down) = poly.split_by_line(&line).unwrap();
        total += 1;
        if up.len() + down.len() > 2 {
            multi += 1;
        }
        // 넓이의 합, 방향, 선의 어느 쪽인지
        let sum: f64 = up.iter().chain(&down).map(|p| p.signed_area()).sum();
        assert!(
            (sum - poly.signed_area()).abs() < 1e-9 * poly.area(),
            "시험 {case}: {sum} vs {}",
            poly.signed_area()
        );
        for (pieces, sign) in [(&up, -1.0), (&down, 1.0)] {
            for pair in pieces.windows(2) {
                assert!(
                    pair[0].area() >= pair[1].area(),
                    "시험 {case}: 큰 조각부터 놓여야 합니다"
                );
            }
            for piece in pieces.iter() {
                assert!(piece.len() >= 3 && piece.area() > 0.0);
                assert_eq!(
                    piece.signed_area() > 0.0,
                    poly.signed_area() > 0.0,
                    "시험 {case}: 도는 방향"
                );
                assert!(
                    piece.is_simple(),
                    "시험 {case}: 조각이 자기 자신과 만납니다 {piece:?}"
                );
                for p in &piece.pts {
                    // 조각의 꼭짓점은 선의 제 쪽에 있거나 선 위(반올림 한도 안)에 있다.
                    assert!(
                        line.offset(*p) * sign >= -1e-9,
                        "시험 {case}: {p:?}가 선의 반대쪽에 있습니다"
                    );
                }
            }
        }
        // 화소: 조각들을 칠한 것의 합 == 다각형을 칠한 것, 그리고 마스크를 선으로 나눈 것과도 같다.
        let whole = poly.rasterize(w, h).unwrap();
        let mut hits: Labels = Image::new(w, h);
        let mut up_mask = Mask::new(w, h);
        for (k, piece) in up.iter().chain(&down).enumerate() {
            for r in piece.pixel_runs(w, h).unwrap() {
                for x in r.x0..r.x1 {
                    hits.set(x, r.y, hits.get(x, r.y) + 1);
                    if k < up.len() {
                        up_mask.set(x, r.y, 1);
                    }
                }
            }
        }
        for i in 0..whole.data.len() {
            assert_eq!(
                hits.data[i],
                u32::from(whole.data[i]),
                "시험 {case} 화소 {i}"
            );
        }
        let (mask_up, _mask_down) = pg_img::ops::split_mask_by_line(&whole, &line).unwrap();
        assert_eq!(
            up_mask, mask_up,
            "시험 {case}: 다각형을 가른 것과 마스크를 가른 것이 다릅니다"
        );
    }
    assert!(
        multi > 40,
        "여러 조각으로 갈리는 경우가 충분해야 합니다: {multi}/{total}"
    );
}

#[test]
fn split_is_deterministic_and_independent_of_start_vertex() {
    let mut rng = Rng::new(0x5EED_0008);
    for _ in 0..60 {
        let n = 5 + rng.below(20);
        let poly = star_polygon(&mut rng, 30.0, 30.0, n, 2.0, 25.0);
        let line = LineY::new(rng.range(20.0, 40.0), rng.range(-0.3, 0.3));
        let first = poly.split_by_line(&line).unwrap();
        assert_eq!(
            poly.split_by_line(&line).unwrap(),
            first,
            "같은 입력이면 같은 결과"
        );
        // 시작 꼭짓점을 돌려도 조각의 수와 넓이는 같다.
        let mut rotated = poly.clone();
        rotated.pts.rotate_left(1 + rng.below(poly.len() - 1));
        let second = rotated.split_by_line(&line).unwrap();
        assert_eq!(
            (first.0.len(), first.1.len()),
            (second.0.len(), second.1.len())
        );
        for (a, b) in first
            .0
            .iter()
            .chain(&first.1)
            .zip(second.0.iter().chain(&second.1))
        {
            assert!((a.signed_area() - b.signed_area()).abs() < 1e-9 * a.area().max(1.0));
        }
    }
}

#[test]
fn degenerate_inputs_never_panic() {
    let nan = f64::NAN;
    let inf = f64::INFINITY;
    let weird: Vec<Polygon> = vec![
        Polygon::default(),
        Polygon::from_xy(&[(1.0, 1.0)]),
        // 점 2개
        Polygon::from_xy(&[(1.0, 1.0), (5.0, 4.0)]),
        // 넓이 0: 일직선, 같은 점 반복, 되돌아가는 선
        Polygon::from_xy(&[(0.0, 0.0), (3.0, 3.0), (6.0, 6.0)]),
        Polygon::from_xy(&[(2.0, 2.0), (2.0, 2.0), (2.0, 2.0), (2.0, 2.0)]),
        Polygon::from_xy(&[(0.0, 0.0), (5.0, 0.0), (0.0, 0.0), (5.0, 0.0)]),
        Polygon::from_xy(&[(1.0, 3.0), (7.0, 3.0), (4.0, 3.0)]),
        // NaN·무한대
        Polygon::from_xy(&[(0.0, 0.0), (nan, 4.0), (4.0, 4.0)]),
        Polygon::from_xy(&[(nan, nan), (nan, nan), (nan, nan)]),
        Polygon::from_xy(&[(0.0, 0.0), (inf, 4.0), (4.0, -inf)]),
        // 화면 밖
        Polygon::from_xy(&[(-50.0, -50.0), (-10.0, -50.0), (-30.0, -20.0)]),
        Polygon::from_xy(&[(1000.0, 1000.0), (2000.0, 1000.0), (1500.0, 3000.0)]),
        Polygon::from_xy(&[(-1e6, -1e6), (1e6, -1e6), (1e6, 1e6), (-1e6, 1e6)]),
        // 아주 큰 좌표(중간 계산이 넘친다)
        Polygon::from_xy(&[
            (-1e308, -1e308),
            (1e308, -1e308),
            (1e308, 1e308),
            (-1e308, 1e308),
        ]),
        Polygon::from_xy(&[(0.0, 0.0), (1.7e308, 1.0), (-1.7e308, 1.7e308)]),
        Polygon::from_xy(&[(f64::MAX, f64::MAX), (f64::MIN, f64::MAX), (0.0, f64::MIN)]),
        // 아주 작은 좌표
        Polygon::from_xy(&[(0.0, 0.0), (5e-324, 0.0), (0.0, 5e-324)]),
        Polygon::from_xy(&[(1e-300, 1e-300), (3.0, 1e-300), (1e-300, 3.0)]),
        // 자기 교차
        Polygon::from_xy(&[(0.0, 0.0), (6.0, 6.0), (6.0, 0.0), (0.0, 6.0)]),
        Polygon::from_xy(&[
            (0.0, 0.0),
            (9.0, 1.0),
            (1.0, 8.0),
            (8.0, 9.0),
            (2.0, 0.5),
            (5.0, 9.5),
        ]),
    ];
    let lines = [
        LineY::horizontal(3.0),
        LineY::new(1.0, 0.5),
        LineY::new(nan, 0.0),
        LineY::new(0.0, inf),
        LineY::new(1e308, 1e308),
        LineY::new(-1e308, -1e300),
        LineY::new(0.0, 0.0),
    ];
    let probes = [
        Pt::new(1.0, 1.0),
        Pt::new(nan, 1.0),
        Pt::new(inf, -inf),
        Pt::new(1e308, -1e308),
        Pt::new(0.0, 0.0),
    ];
    for (k, poly) in weird.iter().enumerate() {
        // 값을 돌려주는 메서드들: 무엇이 나오든 panic만 없으면 된다.
        let _ = (
            poly.signed_area(),
            poly.area(),
            poly.perimeter(),
            poly.is_clockwise(),
            poly.bbox(),
        );
        let _ = (
            poly.len(),
            poly.is_empty(),
            poly.is_finite(),
            poly.validate(),
            poly.is_simple(),
        );
        let _ = (
            poly.edges(),
            poly.cleaned(),
            poly.reversed(),
            poly.translate(1e308, -1e308),
            poly.scale_xy(1e308, 0.0),
        );
        for &p in &probes {
            let _ = (
                poly.contains(p),
                poly.nearest_vertex(p),
                poly.nearest_edge(p),
            );
            let mut edited = poly.clone();
            let _ = edited.move_vertex(0, p);
            let _ = edited.try_move_vertex(1, p);
            let _ = edited.move_keeps_simple(2, p);
            let _ = edited.insert_vertex(1, p);
            let _ = edited.insert_vertex(usize::MAX, p);
            let _ = edited.remove_vertex(0);
            let _ = edited.remove_vertex(usize::MAX);
        }
        for t in [0.5, 3.0, -1e308, 1e308, nan, inf, 5e-324] {
            let _ = (poly.row_spans(t), poly.col_spans(t));
        }
        for line in &lines {
            let _ = poly.split_by_line(line);
        }
        for (w, h) in [(0usize, 0usize), (0, 5), (5, 0), (1, 1), (7, 5), (64, 3)] {
            let mask = poly.rasterize(w, h);
            let runs = poly.pixel_runs(w, h);
            let mut canvas: Labels = Image::new(w, h);
            let filled = poly.fill(&mut canvas, 7);
            if w == 0 || h == 0 {
                assert_eq!(mask, Err(GeomError::ZeroSize), "다각형 {k}");
                assert_eq!(runs, Err(GeomError::ZeroSize), "다각형 {k}");
                assert_eq!(filled, Err(GeomError::ZeroSize), "다각형 {k}");
            } else if !poly.is_finite() {
                assert_eq!(mask, Err(GeomError::NonFinite), "다각형 {k}");
                assert_eq!(runs, Err(GeomError::NonFinite), "다각형 {k}");
                assert_eq!(filled, Err(GeomError::NonFinite), "다각형 {k}");
            } else {
                // 유한한 좌표면 아무리 이상한 다각형이어도 칠할 수 있고, contains와 일치한다.
                let mask = mask.unwrap();
                assert_eq!(mask, mask_by_contains(poly, w, h), "다각형 {k} ({w}x{h})");
                assert_eq!(filled, Ok(count(&mask)), "다각형 {k}");
                assert_runs_match(poly, &mask);
            }
        }
        // 너무 큰 영상은 메모리를 잡기 전에 오류로 돌려준다.
        if poly.is_finite() {
            assert_eq!(
                poly.rasterize(usize::MAX, 2),
                Err(GeomError::TooLarge),
                "다각형 {k}"
            );
            assert_eq!(
                poly.rasterize(usize::MAX / 2, usize::MAX / 2),
                Err(GeomError::TooLarge),
                "다각형 {k}"
            );
        }
    }
    // 점이 2개인 다각형과 넓이가 0인 다각형은 아무 화소도 칠하지 않는다.
    for k in [2usize, 3, 4, 5, 6] {
        assert_eq!(count(&weird[k].rasterize(16, 16).unwrap()), 0, "다각형 {k}");
        assert_eq!(weird[k].area(), 0.0, "다각형 {k}");
        assert!(!weird[k].is_simple(), "다각형 {k}");
        assert!(!weird[k].contains(Pt::new(2.0, 2.0)), "다각형 {k}");
    }
    // 화면을 통째로 덮는 큰 다각형은 모든 화소를 칠한다(아주 큰 좌표 포함).
    for k in [12usize, 13] {
        assert_eq!(count(&weird[k].rasterize(9, 7).unwrap()), 63, "다각형 {k}");
    }
    // 화면 밖 다각형은 아무것도 칠하지 않는다.
    for k in [10usize, 11] {
        assert_eq!(count(&weird[k].rasterize(9, 7).unwrap()), 0, "다각형 {k}");
    }
    // 선분·선의 도우미들도 이상한 값에서 panic하지 않는다.
    let segs = [
        Segment::new(Pt::new(nan, 0.0), Pt::new(1.0, 1.0)),
        Segment::new(Pt::new(-1e308, -1e308), Pt::new(1e308, 1e308)),
        Segment::new(Pt::new(0.0, 0.0), Pt::new(0.0, 0.0)),
        Segment::new(Pt::new(inf, inf), Pt::new(-inf, -inf)),
    ];
    for a in &segs {
        for b in &segs {
            let _ = (a.intersect(b), a.intersects(b));
        }
        for &p in &probes {
            let _ = (
                a.distance(p),
                a.closest_point(p),
                a.signed_distance_to_line(p),
                a.length(),
                a.midpoint(),
            );
        }
        for line in &lines {
            let _ = (
                a.cross_line_y(line),
                line.signed_distance(a.a),
                line.translate(1e308, 1e308),
                line.scale_xy(0.0, nan),
            );
        }
    }
}
