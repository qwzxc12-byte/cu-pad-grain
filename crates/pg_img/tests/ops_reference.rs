//! 기준 구현(scipy, numpy)으로 만든 자료와 견준다: 마스크 침식·팽창, 가장 큰 덩어리와 외곽선, 8비트 통계.
//! 자료는 `tools/gen_img_fixtures.py`가 만든다.

mod common;

use common::{Lines, art, bits, close, count, fixture, int, mask_by_contains};
use pg_img::geom::{Polygon, Pt};
use pg_img::ops::{
    Outside, Rect, histogram, largest_component, mask_and, mask_bbox, mask_count, mask_dilate,
    mask_erode, mask_not, mask_or, percentile, percentile_from_histogram, simplify_polygon, stats,
    stats_from_histogram, trace_outline,
};
use pg_img::{Gray8, Mask};

/// `a`의 켜진 화소가 모두 `b`에서도 켜져 있는지.
fn subset(a: &Mask, b: &Mask) -> bool {
    a.data.iter().zip(&b.data).all(|(&x, &y)| x == 0 || y != 0)
}

#[test]
fn erode_and_dilate_match_scipy() {
    let text = fixture("mask_morph.txt");
    let mut lines = Lines::new(&text);
    let (mut cases, mut compared) = (0usize, 0usize);
    while let Some(head) = lines.next_line() {
        let toks: Vec<&str> = head.split_whitespace().collect();
        assert_eq!(toks[0], "case", "{}번째 줄", lines.line_no);
        let name = toks[1];
        let (w, h, n_radii) = (int(toks[2]), int(toks[3]), int(toks[4]));
        let input = lines.mask(w, h);
        let inverted = mask_not(&input).unwrap();
        for _ in 0..n_radii {
            let r = int(lines.keyed("r")[0]);
            let want_e0 = lines.mask(w, h);
            let want_e1 = lines.mask(w, h);
            let want_di = lines.mask(w, h);
            let e0 = mask_erode(&input, r, Outside::Zero).unwrap();
            let e1 = mask_erode(&input, r, Outside::One).unwrap();
            let di = mask_dilate(&input, r).unwrap();
            let show = |got: &Mask, want: &Mask| {
                format!(
                    "입력:\n{}계산:\n{}기준:\n{}",
                    art(&input),
                    art(got),
                    art(want)
                )
            };
            assert_eq!(
                e0,
                want_e0,
                "{name} r={r} 침식(밖 0)\n{}",
                show(&e0, &want_e0)
            );
            assert_eq!(
                e1,
                want_e1,
                "{name} r={r} 침식(밖 1)\n{}",
                show(&e1, &want_e1)
            );
            assert_eq!(di, want_di, "{name} r={r} 팽창\n{}", show(&di, &want_di));
            // 결과는 0과 1뿐이다.
            assert!(
                e0.data
                    .iter()
                    .chain(&e1.data)
                    .chain(&di.data)
                    .all(|&v| v <= 1),
                "{name} r={r}"
            );
            // 포함 관계: 침식(밖 0) ⊆ 침식(밖 1) ⊆ 입력 ⊆ 팽창.
            assert!(
                subset(&e0, &e1) && subset(&e1, &input) && subset(&input, &di),
                "{name} r={r}"
            );
            // 쌍대성: 팽창(밖 0) = not(뒤집은 것을 밖 1로 침식), 침식(밖 1) = not(뒤집은 것을 팽창).
            // (뒤집으면 영상 밖도 0과 1이 바뀌므로 짝이 이렇게 맞는다.)
            let dual_dilate = mask_not(&mask_erode(&inverted, r, Outside::One).unwrap()).unwrap();
            assert_eq!(dual_dilate, want_di, "{name} r={r} 쌍대(팽창)");
            let dual_erode = mask_not(&mask_dilate(&inverted, r).unwrap()).unwrap();
            assert_eq!(dual_erode, want_e1, "{name} r={r} 쌍대(침식)");
            // 반지름 0은 그대로.
            if r == 0 {
                assert_eq!((&e0, &e1, &di), (&input, &input, &input), "{name}");
            }
            compared += 3;
        }
        // 반지름이 영상보다 훨씬 커도 멈추지 않는다: 밖 0 침식은 모두 0, 팽창은 켜진 화소가 하나라도 있으면 모두 1.
        let huge = mask_erode(&input, 1000, Outside::Zero).unwrap();
        assert_eq!(count(&huge), 0, "{name}");
        let any = count(&input) > 0;
        assert_eq!(
            count(&mask_dilate(&input, usize::MAX).unwrap()),
            if any { w * h } else { 0 },
            "{name}"
        );
        let all = count(&input) == w * h;
        assert_eq!(
            count(&mask_erode(&input, usize::MAX, Outside::One).unwrap()),
            if all { w * h } else { 0 },
            "{name}"
        );
        // and / or / not / count / bbox의 기본 성질.
        assert_eq!(
            mask_and(&input, &inverted)
                .unwrap()
                .data
                .iter()
                .filter(|&&v| v != 0)
                .count(),
            0,
            "{name}"
        );
        assert_eq!(count(&mask_or(&input, &inverted).unwrap()), w * h, "{name}");
        assert_eq!(mask_count(&input).unwrap(), count(&input) as u64, "{name}");
        let bbox = mask_bbox(&input).unwrap();
        assert_eq!(bbox.is_some(), any, "{name}");
        if let Some(Rect { x, y, w: bw, h: bh }) = bbox {
            for (i, &v) in input.data.iter().enumerate() {
                let (px, py) = (i % w, i / w);
                let inside = px >= x && px < x + bw && py >= y && py < y + bh;
                assert!(
                    v == 0 || inside,
                    "{name}: 켜진 화소 ({px}, {py})가 bbox 밖에 있습니다"
                );
            }
            // 테두리의 네 변마다 켜진 화소가 하나 이상 있다(더 줄일 수 없는 상자).
            let on = |px: usize, py: usize| input.get(px, py) != 0;
            assert!(
                (x..x + bw).any(|px| on(px, y)) && (x..x + bw).any(|px| on(px, y + bh - 1)),
                "{name}"
            );
            assert!(
                (y..y + bh).any(|py| on(x, py)) && (y..y + bh).any(|py| on(x + bw - 1, py)),
                "{name}"
            );
        }
        cases += 1;
    }
    assert_eq!((cases, compared), (11, 11 * 6 * 3));
}

/// 켜진 화소와 꺼진 화소(또는 영상 밖)가 맞닿은 화소 가장자리의 수.
fn boundary_edges(m: &Mask) -> usize {
    let on = |x: i64, y: i64| {
        x >= 0
            && y >= 0
            && (x as usize) < m.w
            && (y as usize) < m.h
            && m.get(x as usize, y as usize) != 0
    };
    let mut n = 0;
    for y in 0..m.h as i64 {
        for x in 0..m.w as i64 {
            if on(x, y) {
                n += [(1, 0), (-1, 0), (0, 1), (0, -1)]
                    .iter()
                    .filter(|&&(dx, dy)| !on(x + dx, y + dy))
                    .count();
            }
        }
    }
    n
}

/// `sub`가 `full`에서 몇 개를 빼고 순서를 유지한 것인지.
fn is_subsequence(sub: &[Pt], full: &[Pt]) -> bool {
    let mut it = full.iter();
    sub.iter().all(|p| it.any(|q| q == p))
}

#[test]
fn largest_component_and_outline_match_scipy() {
    let text = fixture("mask_outline.txt");
    let mut lines = Lines::new(&text);
    let (mut cases, mut with_holes, mut pinched, mut simple) = (0usize, 0usize, 0usize, 0usize);
    while let Some(head) = lines.next_line() {
        let toks: Vec<&str> = head.split_whitespace().collect();
        assert_eq!(toks[0], "case", "{}번째 줄", lines.line_no);
        let name = toks[1];
        let (w, h) = (int(toks[2]), int(toks[3]));
        let input = lines.mask(w, h);
        cases += 1;
        if toks[4] == "0" {
            assert_eq!(largest_component(&input).unwrap(), None, "{name}");
            assert_eq!(trace_outline(&input).unwrap(), None, "{name}");
            continue;
        }
        let want_comp = lines.mask(w, h);
        let want_filled = lines.mask(w, h);

        let comp = largest_component(&input)
            .unwrap()
            .expect("덩어리가 있어야 합니다");
        assert_eq!(
            comp,
            want_comp,
            "{name}: 가장 큰 덩어리\n계산:\n{}기준:\n{}",
            art(&comp),
            art(&want_comp)
        );
        // 가장 큰 덩어리만 남긴 마스크에서 다시 골라도 같다.
        assert_eq!(
            largest_component(&comp).unwrap().as_ref(),
            Some(&comp),
            "{name}"
        );

        let outline = trace_outline(&input)
            .unwrap()
            .expect("윤곽이 있어야 합니다");
        assert_eq!(
            trace_outline(&comp).unwrap().as_ref(),
            Some(&outline),
            "{name}: 덩어리만 남겨도 같은 윤곽"
        );
        // 윤곽을 칠하면 "덩어리 + 구멍 메운 것"이 정확히 나온다.
        let painted = outline.rasterize(w, h).unwrap();
        assert_eq!(
            painted,
            want_filled,
            "{name}: 윤곽을 칠한 결과\n계산:\n{}기준:\n{}",
            art(&painted),
            art(&want_filled)
        );
        assert_eq!(
            mask_by_contains(&outline, w, h),
            want_filled,
            "{name}: contains"
        );
        // 넓이 = 메운 화소 수(시계 방향이라 양수), 둘레 = 메운 마스크의 가장자리 수.
        let filled_count = count(&want_filled);
        assert_eq!(outline.signed_area(), filled_count as f64, "{name}: 넓이");
        assert_eq!(
            outline.perimeter(),
            boundary_edges(&want_filled) as f64,
            "{name}: 둘레"
        );
        // 꼭짓점은 화소 모서리(정수)이고 영상 안에 있으며, 변은 가로와 세로가 번갈아 나온다.
        let n = outline.len();
        assert!(n >= 4 && n.is_multiple_of(2), "{name}: 꼭짓점 {n}개");
        for (i, p) in outline.pts.iter().enumerate() {
            assert!(
                p.x.fract() == 0.0 && p.y.fract() == 0.0,
                "{name}: 꼭짓점 {i} {p:?}"
            );
            assert!(
                p.x >= 0.0 && p.x <= w as f64 && p.y >= 0.0 && p.y <= h as f64,
                "{name}: 꼭짓점 {i} {p:?}"
            );
            let q = outline.pts[(i + 1) % n];
            let horizontal = p.y == q.y && p.x != q.x;
            let vertical = p.x == q.x && p.y != q.y;
            assert!(horizontal != vertical, "{name}: 변 {i} {p:?} → {q:?}");
            // 첫 변은 가로(오른쪽으로)이고 그 뒤로 번갈아 나온다.
            assert_eq!(horizontal, i % 2 == 0, "{name}: 변 {i}");
        }
        // 첫 꼭짓점은 덩어리의 첫 화소(맨 위 행의 맨 왼쪽)의 왼쪽 위 모서리.
        let first = comp.data.iter().position(|&v| v != 0).unwrap();
        assert_eq!(
            outline.pts[0],
            Pt::new((first % w) as f64, (first / w) as f64),
            "{name}"
        );
        assert!(
            outline.pts[1].x > outline.pts[0].x,
            "{name}: 첫 변은 오른쪽으로 갑니다"
        );
        // 같은 꼭짓점을 두 번 지나면(대각으로만 닿은 곳) 단순 다각형이 아니고, 아니면 단순 다각형이다.
        let mut sorted: Vec<(u64, u64)> = outline
            .pts
            .iter()
            .map(|p| (p.x as u64, p.y as u64))
            .collect();
        sorted.sort_unstable();
        let repeated = sorted.windows(2).any(|pair| pair[0] == pair[1]);
        assert_eq!(outline.is_simple(), !repeated, "{name}: is_simple");
        with_holes += usize::from(filled_count > count(&want_comp));
        pinched += usize::from(repeated);
        simple += usize::from(!repeated);

        // Douglas-Peucker: 남은 꼭짓점은 원래 꼭짓점의 일부(순서 유지)이고, 버린 꼭짓점은 결과 윤곽에서 eps 안에 있다.
        let mut prev_len = n;
        for eps in [0.0, 0.5, 1.0, 2.0, 4.0, 1.0e9] {
            let simp = simplify_polygon(&outline, eps).unwrap();
            assert!(
                simp.len() >= 3 && simp.len() <= prev_len,
                "{name} eps={eps}: {}개 (앞 단계 {prev_len}개)",
                simp.len()
            );
            assert_eq!(simp.pts[0], outline.pts[0], "{name} eps={eps}: 시작 꼭짓점");
            assert!(
                is_subsequence(&simp.pts, &outline.pts),
                "{name} eps={eps}: 원래 꼭짓점의 일부가 아닙니다"
            );
            if eps < 1.0e8 {
                for (i, p) in outline.pts.iter().enumerate() {
                    let (_, _, dist) = simp.nearest_edge(*p).unwrap();
                    assert!(
                        dist <= eps + 1e-9,
                        "{name} eps={eps}: 꼭짓점 {i}가 {dist}만큼 떨어져 있습니다"
                    );
                }
            } else {
                assert_eq!(simp.len(), 3, "{name}: 아주 큰 eps에서는 세 점만 남습니다");
            }
            if eps == 0.0 {
                // eps 0은 선분 위에 정확히 놓인 꼭짓점만 버린다. 추적한 윤곽은 꼭짓점마다 직각으로 꺾이므로
                // 버릴 꼭짓점이 없어 그대로 나온다.
                assert_eq!(simp, outline, "{name}: eps 0");
            }
            // 시작 꼭짓점을 돌려 넣어도 같은 결과.
            let mut rotated = outline.clone();
            rotated.pts.rotate_left(n / 3);
            assert_eq!(
                simplify_polygon(&rotated, eps).unwrap(),
                simp,
                "{name} eps={eps}: 시작 꼭짓점을 바꾸면 달라집니다"
            );
            prev_len = simp.len();
        }
    }
    assert_eq!(cases, 16);
    // 자료에 구멍 있는 덩어리, 대각으로만 닿은 곳이 있는 덩어리, 단순한 덩어리가 모두 들어 있어야 한다.
    assert!(
        with_holes >= 4 && pinched >= 4 && simple >= 4,
        "구멍 {with_holes}, 대각 접촉 {pinched}, 단순 {simple}"
    );
}

#[test]
fn outline_of_translated_polygon_round_trips() {
    // 정수 꼭짓점의 직각 다각형을 칠하고 윤곽을 다시 따면 원래 꼭짓점이 그대로 나온다(시작점과 방향을 맞춘 뒤).
    let shapes: [&[(f64, f64)]; 4] = [
        &[(2.0, 1.0), (9.0, 1.0), (9.0, 6.0), (2.0, 6.0)],
        // ㄱ 모양
        &[
            (1.0, 1.0),
            (8.0, 1.0),
            (8.0, 9.0),
            (5.0, 9.0),
            (5.0, 4.0),
            (1.0, 4.0),
        ],
        // 오목한 U
        &[
            (0.0, 0.0),
            (3.0, 0.0),
            (3.0, 5.0),
            (7.0, 5.0),
            (7.0, 0.0),
            (10.0, 0.0),
            (10.0, 8.0),
            (0.0, 8.0),
        ],
        // 계단
        &[
            (0.0, 0.0),
            (2.0, 0.0),
            (2.0, 2.0),
            (4.0, 2.0),
            (4.0, 4.0),
            (6.0, 4.0),
            (6.0, 6.0),
            (0.0, 6.0),
        ],
    ];
    for (k, xy) in shapes.iter().enumerate() {
        for (dx, dy) in [(0.0, 0.0), (3.0, 2.0)] {
            let poly = Polygon::from_xy(xy).translate(dx, dy);
            assert!(poly.is_clockwise(), "모양 {k}");
            let mask = poly.rasterize(16, 14).unwrap();
            assert_eq!(count(&mask) as f64, poly.area(), "모양 {k}");
            let outline = trace_outline(&mask).unwrap().unwrap();
            // 윤곽은 맨 위 행의 맨 왼쪽 모서리에서 시작한다. 원래 다각형도 그 꼭짓점에서 시작하게 돌린다.
            let start = poly
                .pts
                .iter()
                .position(|p| *p == outline.pts[0])
                .expect("시작 꼭짓점이 원래 다각형에 있어야 합니다");
            let mut want = poly.clone();
            want.pts.rotate_left(start);
            assert_eq!(outline, want, "모양 {k} 이동 ({dx}, {dy})");
            // 뒤집힌(반시계) 다각형을 칠해도 같은 마스크이고 윤곽은 늘 시계 방향이다.
            assert_eq!(poly.reversed().rasterize(16, 14).unwrap(), mask, "모양 {k}");
        }
    }
}

#[test]
fn histogram_stats_and_percentiles_match_numpy() {
    let text = fixture("stats8.txt");
    let mut lines = Lines::new(&text);
    let (mut cases, mut pct_checked) = (0usize, 0usize);
    while let Some(head) = lines.next_line() {
        let toks: Vec<&str> = head.split_whitespace().collect();
        assert_eq!(toks[0], "case", "{}번째 줄", lines.line_no);
        let name = toks[1];
        let (w, h) = (int(toks[2]), int(toks[3]));
        let pixels: Vec<u8> = lines
            .hex_pixels(w, h, 2)
            .into_iter()
            .map(|v| v as u8)
            .collect();
        let img = Gray8::from_vec(w, h, pixels).unwrap();
        let mask = if toks[4] == "1" {
            Some(lines.mask(w, h))
        } else {
            None
        };
        let mask = mask.as_ref();

        let want_count = int(lines.keyed("count")[0]) as u64;
        let want_mean = bits(lines.keyed("mean")[0]);
        let want_std = bits(lines.keyed("std")[0]);
        let want_min = int(lines.keyed("min")[0]) as f64;
        let want_max = int(lines.keyed("max")[0]) as f64;
        let mut want_hist = [0u64; 256];
        for _ in 0..int(lines.keyed("hist")[0]) {
            let t: Vec<&str> = lines.line().split_whitespace().collect();
            want_hist[int(t[0])] = int(t[1]) as u64;
        }

        let hist = histogram(&img, mask).unwrap();
        assert_eq!(hist, want_hist, "{name}: 히스토그램");
        let st = stats(&img, mask).unwrap();
        assert_eq!(st.count, want_count, "{name}");
        assert_eq!((st.min, st.max), (want_min, want_max), "{name}");
        // 평균은 정수 합을 개수로 나눈 값이라 numpy와 비트까지 같다. 표준편차는 더하는 순서가 달라 끝자리만 다를 수 있다.
        assert_eq!(
            st.mean.to_bits(),
            want_mean.to_bits(),
            "{name}: 평균 {} vs {want_mean}",
            st.mean
        );
        assert!(
            close(st.std, want_std, 1e-12),
            "{name}: 표준편차 {} vs {want_std}",
            st.std
        );
        assert_eq!(stats_from_histogram(&hist), Some(st), "{name}");

        for _ in 0..int(lines.keyed("pct")[0]) {
            let t: Vec<&str> = lines.line().split_whitespace().collect();
            let (p, want) = (bits(t[0]), bits(t[1]));
            let got = percentile(&img, mask, p).unwrap();
            assert_eq!(
                got.to_bits(),
                want.to_bits(),
                "{name}: 백분위 {p} = {got} (기준 {want})"
            );
            assert_eq!(
                percentile_from_histogram(&hist, p).unwrap().to_bits(),
                got.to_bits(),
                "{name}"
            );
            assert!(got >= want_min && got <= want_max, "{name}");
            pct_checked += 1;
        }
        cases += 1;
    }
    assert_eq!((cases, pct_checked), (7, 7 * 12));
}
