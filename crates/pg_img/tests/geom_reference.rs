//! 기준 구현(scikit-image, shapely, numpy)으로 만든 자료와 견준다. 자료는 `tools/gen_img_fixtures.py`가 만든다.

mod common;

use common::{Lines, art, bits, close, fixture, int, mask_by_contains};
use pg_img::geom::{FitAxis, LineY, Polygon, Pt, SegHit, Segment, fit_line};

#[test]
fn rasterize_matches_skimage_reference() {
    let text = fixture("polygon_raster.txt");
    let mut lines = Lines::new(&text);
    let (mut cases, mut inside) = (0usize, 0usize);
    while let Some(head) = lines.next_line() {
        let toks: Vec<&str> = head.split_whitespace().collect();
        assert_eq!(toks[0], "case", "{}번째 줄", lines.line_no);
        let (name, kind) = (toks[1], toks[2]);
        let (w, h, n) = (int(toks[3]), int(toks[4]), int(toks[5]));
        let poly = Polygon::new(lines.points(n));
        let want = lines.mask(w, h);
        let got = poly.rasterize(w, h).unwrap();
        assert_eq!(
            got,
            want,
            "{name}: 기준과 다릅니다\n계산:\n{}\n기준:\n{}",
            art(&got),
            art(&want)
        );
        assert_eq!(
            mask_by_contains(&poly, w, h),
            want,
            "{name}: contains가 기준과 다릅니다"
        );
        assert_eq!(
            poly.reversed().rasterize(w, h).unwrap(),
            want,
            "{name}: 방향을 뒤집으면 달라집니다"
        );
        if kind == "simple" {
            assert!(poly.is_simple(), "{name}");
        }
        cases += 1;
        inside += common::count(&want);
    }
    assert_eq!(cases, 28);
    assert!(inside > 10_000, "{inside}");
}

/// 가르기 기준 자료 한 파일을 읽어 경우마다 조각 수·넓이·단순성·도는 방향·놓인 쪽·빈틈없이 덮는지를 확인한다.
/// 돌려주는 것: (경우 수, 조각이 셋 이상인 경우 수, 다각형의 변이 선 위에 정확히 놓인 경우 수).
fn check_split_fixture(file: &str) -> (usize, usize, usize) {
    let text = fixture(file);
    let mut lines = Lines::new(&text);
    let (mut cases, mut multi, mut edge_on_line) = (0usize, 0usize, 0usize);
    while let Some(head) = lines.next_line() {
        let toks: Vec<&str> = head.split_whitespace().collect();
        assert_eq!(toks[0], "case", "{}번째 줄", lines.line_no);
        let name = toks[1];
        let n = int(toks[2]);
        let line = LineY::new(bits(toks[3]), bits(toks[4]));
        let poly = Polygon::new(lines.points(n));
        let mut read_areas = |key: &str| -> Vec<f64> {
            let k = int(lines.keyed(key)[0]);
            (0..k).map(|_| bits(lines.line())).collect()
        };
        let want_above = read_areas("above");
        let want_below = read_areas("below");

        let (up, down) = poly.split_by_line(&line).unwrap();
        for (label, got, want, sign) in [
            ("위", &up, &want_above, -1.0),
            ("아래", &down, &want_below, 1.0),
        ] {
            let areas: Vec<f64> = got.iter().map(Polygon::area).collect();
            assert_eq!(
                areas.len(),
                want.len(),
                "{name} {label}: 조각 수 (계산 {areas:?}, 기준 {want:?})"
            );
            for (a, b) in areas.iter().zip(want.iter()) {
                assert!(close(*a, *b, 1e-9), "{name} {label}: 넓이 {a} vs 기준 {b}");
            }
            for piece in got.iter() {
                assert!(
                    piece.is_simple(),
                    "{name} {label}: 조각이 자기 자신과 만납니다 {piece:?}"
                );
                assert_eq!(
                    piece.signed_area() > 0.0,
                    poly.signed_area() > 0.0,
                    "{name} {label}: 도는 방향"
                );
                // 조각의 꼭짓점은 모두 제 쪽(선 위 포함)에 있다.
                for p in &piece.pts {
                    assert!(
                        sign * line.offset(*p) >= -1e-9,
                        "{name} {label}: 꼭짓점 {p:?}가 선의 반대쪽에 있습니다"
                    );
                }
            }
        }
        let total: f64 = up.iter().chain(&down).map(Polygon::area).sum();
        assert!(
            close(total, poly.area(), 1e-9),
            "{name}: 조각 넓이의 합 {total} vs {}",
            poly.area()
        );

        // 도는 방향을 뒤집거나 시작 꼭짓점을 바꿔도 같은 조각이 나온다(넓이 목록으로 견준다).
        let mut variants = vec![poly.reversed()];
        for shift in [1, n / 2, n - 1] {
            let mut rotated = poly.clone();
            rotated.pts.rotate_left(shift);
            variants.push(rotated);
        }
        for (k, variant) in variants.iter().enumerate() {
            let (up2, down2) = variant.split_by_line(&line).unwrap();
            for (label, got, base) in [("위", &up2, &up), ("아래", &down2, &down)] {
                assert_eq!(got.len(), base.len(), "{name} {label}: 변형 {k}의 조각 수");
                for (a, b) in got.iter().zip(base.iter()) {
                    assert!(
                        close(a.area(), b.area(), 1e-9),
                        "{name} {label}: 변형 {k}의 넓이"
                    );
                }
            }
        }

        // 좌표를 늘리고 옮기면 선 위에 있던 꼭짓점이 반올림 오차만큼 선에서 벗어난다. 그래도 같은 조각이 나와야 한다
        // (선에 닿기만 하던 곳에서 넓이가 거의 0인 조각이 생기거나 조각 수가 달라지면 안 된다).
        for (k, dx, dy) in [
            (1.0 / 3.0, 0.1, 0.7),
            (7.3, -11.9, 123.456),
            (1234.567, 1.0e5, -2.0e4),
        ] {
            let moved = poly.scale_xy(k, k).translate(dx, dy);
            let moved_line = line.scale_xy(k, k).unwrap().translate(dx, dy);
            let (up2, down2) = moved
                .split_by_line(&moved_line)
                .unwrap_or_else(|e| panic!("{name}: 늘리고 옮긴 다각형({k}, {dx}, {dy}): {e}"));
            for (label, got, want) in [("위", &up2, &want_above), ("아래", &down2, &want_below)]
            {
                let areas: Vec<f64> = got.iter().map(|p| p.area() / (k * k)).collect();
                assert_eq!(
                    areas.len(),
                    want.len(),
                    "{name} {label}: 늘리고 옮긴 다각형({k}, {dx}, {dy})의 조각 수 (계산 {areas:?}, 기준 {want:?})"
                );
                for (a, b) in areas.iter().zip(want.iter()) {
                    assert!(
                        close(*a, *b, 1e-8),
                        "{name} {label}: 늘리고 옮긴 다각형의 넓이 {a} vs 기준 {b}"
                    );
                }
                assert!(
                    got.iter().all(Polygon::is_simple),
                    "{name} {label}: 늘리고 옮긴 다각형의 조각이 자기 자신과 만납니다"
                );
            }
        }

        // 조각들을 칠하면 서로 겹치지 않고 원래 다각형을 빈틈없이 덮는다.
        // 화소 중심이 변 위에 정확히 놓이지 않도록 조각을 구한 뒤에 늘리고 어중간한 값만큼 옮겨서 칠한다.
        let (scale, dx, dy) = (4.0, 3.3137, 2.2718);
        let place = |p: &Polygon| p.scale_xy(scale, scale).translate(dx, dy);
        let big = place(&poly);
        let bbox = big.bbox().unwrap();
        let (w, h) = (bbox.x1.ceil() as usize + 3, bbox.y1.ceil() as usize + 3);
        let whole = big.rasterize(w, h).unwrap();
        let mut covered = vec![0u8; w * h];
        for piece in up.iter().chain(&down) {
            let mask = place(piece).rasterize(w, h).unwrap();
            for (c, &v) in covered.iter_mut().zip(&mask.data) {
                *c += v;
            }
        }
        assert!(
            covered == whole.data,
            "{name}: 조각을 칠한 것이 원래 다각형과 다릅니다(겹치거나 빈 화소가 있습니다)"
        );

        cases += 1;
        multi += usize::from(up.len() + down.len() > 2);
        let on = |i: usize| line.offset(poly.pts[i]) == 0.0;
        edge_on_line += usize::from((0..n).any(|i| on(i) && on((i + 1) % n)));
    }
    (cases, multi, edge_on_line)
}

#[test]
fn split_areas_match_shapely_reference() {
    // 모든 꼭짓점이 선에서 떨어진(일반 위치의) 경우.
    let (cases, multi, edge_on_line) = check_split_fixture("polygon_split.txt");
    assert_eq!((cases, edge_on_line), (84, 0));
    assert!(multi >= 20, "여러 조각으로 갈리는 경우: {multi}");
}

#[test]
fn split_with_vertices_on_the_line_matches_shapely_reference() {
    // 꼭짓점이나 변이 선 위에 정확히 놓인 경우: 닿기만 하는 곳에서는 조각이 생기지 않고,
    // 한 점이나 선 위의 변으로만 이어진 부분은 따로따로 나온다.
    let (cases, multi, edge_on_line) = check_split_fixture("polygon_split_online.txt");
    assert_eq!(cases, 331);
    assert!(multi >= 30, "여러 조각으로 갈리는 경우: {multi}");
    assert!(edge_on_line >= 40, "변이 선 위에 놓인 경우: {edge_on_line}");
}

#[test]
fn simplicity_and_area_match_shapely_reference() {
    let text = fixture("polygon_simple.txt");
    let mut lines = Lines::new(&text);
    let (mut simple_count, mut total) = (0usize, 0usize);
    while let Some(line) = lines.next_line() {
        let toks: Vec<&str> = line.split_whitespace().collect();
        assert_eq!(toks[0], "ring", "{}번째 줄", lines.line_no);
        let want_simple = toks[1] == "1";
        let twice: i64 = toks[2].parse().unwrap();
        let n = int(toks[3]);
        assert_eq!(toks.len(), 4 + 2 * n);
        let pts: Vec<Pt> = (0..n)
            .map(|i| Pt::new(int(toks[4 + 2 * i]) as f64, int(toks[5 + 2 * i]) as f64))
            .collect();
        let poly = Polygon::new(pts);
        assert_eq!(
            poly.is_simple(),
            want_simple,
            "{}번째 줄: {line}",
            lines.line_no
        );
        assert_eq!(
            poly.signed_area() * 2.0,
            twice as f64,
            "{}번째 줄: {line}",
            lines.line_no
        );
        // 뒤집거나 시작점을 돌려도 판정은 같고, 넓이는 부호만 바뀐다.
        assert_eq!(
            poly.reversed().is_simple(),
            want_simple,
            "{}번째 줄(뒤집음): {line}",
            lines.line_no
        );
        assert_eq!(poly.reversed().signed_area() * 2.0, -(twice as f64));
        for shift in 1..n {
            let mut rotated = poly.clone();
            rotated.pts.rotate_left(shift);
            assert_eq!(
                rotated.is_simple(),
                want_simple,
                "{}번째 줄(돌림 {shift}): {line}",
                lines.line_no
            );
            assert_eq!(rotated.signed_area() * 2.0, twice as f64);
        }
        // 단순 다각형이면 넓이가 0이 아니고, 좌표를 옮기거나 늘여도 여전히 단순하다.
        if want_simple {
            assert_ne!(twice, 0);
            assert!(poly.translate(1000.5, -37.25).is_simple());
            assert!(poly.scale_xy(3.0, 0.5).is_simple());
            assert_eq!(poly.is_clockwise(), twice > 0);
        }
        simple_count += usize::from(want_simple);
        total += 1;
    }
    assert_eq!((simple_count, total), (260, 520));
}

#[test]
fn segment_intersections_match_shapely_reference() {
    let text = fixture("segments.txt");
    let mut lines = Lines::new(&text);
    let mut counts = [0usize; 3];
    while let Some(line) = lines.next_line() {
        let toks: Vec<&str> = line.split_whitespace().collect();
        assert_eq!(toks[0], "seg", "{}번째 줄", lines.line_no);
        let v: Vec<f64> = toks[1..9].iter().map(|t| int(t) as f64).collect();
        let s1 = Segment::new(Pt::new(v[0], v[1]), Pt::new(v[2], v[3]));
        let s2 = Segment::new(Pt::new(v[4], v[5]), Pt::new(v[6], v[7]));
        let near = |p: Pt, x: f64, y: f64| (p.x - x).abs() < 1e-12 && (p.y - y).abs() < 1e-12;
        for (a, b) in [(s1, s2), (s2, s1)] {
            let hit = a.intersect(&b);
            match toks[9] {
                "none" => {
                    assert_eq!(hit, SegHit::None, "{}번째 줄: {line}", lines.line_no);
                    assert!(!a.intersects(&b));
                }
                "point" => {
                    let (x, y) = (bits(toks[10]), bits(toks[11]));
                    match hit {
                        SegHit::Point(p) => assert!(
                            near(p, x, y),
                            "{}번째 줄: {p:?} vs ({x}, {y})",
                            lines.line_no
                        ),
                        other => panic!(
                            "{}번째 줄: 점을 기대했는데 {other:?} ({line})",
                            lines.line_no
                        ),
                    }
                    assert!(a.intersects(&b));
                }
                "overlap" => {
                    let (x0, y0, x1, y1) = (
                        bits(toks[10]),
                        bits(toks[11]),
                        bits(toks[12]),
                        bits(toks[13]),
                    );
                    match hit {
                        SegHit::Overlap(s) => assert!(
                            (near(s.a, x0, y0) && near(s.b, x1, y1))
                                || (near(s.a, x1, y1) && near(s.b, x0, y0)),
                            "{}번째 줄: {s:?} vs ({x0}, {y0})-({x1}, {y1})",
                            lines.line_no
                        ),
                        other => panic!(
                            "{}번째 줄: 겹침을 기대했는데 {other:?} ({line})",
                            lines.line_no
                        ),
                    }
                    assert!(a.intersects(&b));
                }
                other => panic!("모르는 종류 {other}"),
            }
        }
        counts[match toks[9] {
            "none" => 0,
            "point" => 1,
            _ => 2,
        }] += 1;
    }
    assert_eq!(counts, [150, 250, 100]);
}

#[test]
fn least_squares_matches_numpy_polyfit() {
    let text = fixture("line_fit.txt");
    let mut lines = Lines::new(&text);
    let mut cases = 0;
    while let Some(head) = lines.next_line() {
        let toks: Vec<&str> = head.split_whitespace().collect();
        assert_eq!(toks[0], "case", "{}번째 줄", lines.line_no);
        let name = toks[1];
        let axis = match toks[2] {
            "yx" => FitAxis::YofX,
            "xy" => FitAxis::XofY,
            other => panic!("모르는 축 {other}"),
        };
        let n = int(toks[3]);
        let (intercept, slope, rms, max_abs) =
            (bits(toks[4]), bits(toks[5]), bits(toks[6]), bits(toks[7]));
        let pts = lines.points(n);
        let fit = fit_line(&pts, axis).unwrap();
        assert!(
            close(fit.intercept, intercept, 1e-9),
            "{name}: 절편 {} vs {intercept}",
            fit.intercept
        );
        assert!(
            (fit.slope - slope).abs() <= 1e-9 * slope.abs().max(1e-3),
            "{name}: 기울기 {} vs {slope}",
            fit.slope
        );
        assert!(
            close(fit.rms, rms, 1e-6),
            "{name}: RMS {} vs {rms}",
            fit.rms
        );
        assert!(
            close(fit.max_abs, max_abs, 1e-6),
            "{name}: 최대 잔차 {} vs {max_abs}",
            fit.max_abs
        );
        assert_eq!((fit.n_total, fit.n_used), (n, n));
        if name == "flat" || name == "bond_line" || name.starts_with("wall") {
            // 한쪽으로 뚜렷이 뻗은 점들에서는 축을 스스로 골라도 같은 축이 나온다.
            assert_eq!(FitAxis::for_points(&pts), Some(axis), "{name}: 축 고르기");
        }
        // 같은 입력이면 비트까지 같은 결과.
        let again = fit_line(&pts, axis).unwrap();
        assert_eq!(
            (fit.intercept.to_bits(), fit.slope.to_bits()),
            (again.intercept.to_bits(), again.slope.to_bits())
        );
        cases += 1;
    }
    assert_eq!(cases, 7);
}
