//! 다음 단계가 쓸 순서대로 이어서 불러 본다: 16비트 합성 영상 → 8비트 → 마스크 → 가장 큰 덩어리 →
//! 외곽선 → 단순화 → 옆벽 직선 맞춤 → 접합선으로 가르기 → 칠하기·절편·통계.
//! 합성 영상은 고정 시드로 만든다(회사 영상은 쓰지 않는다).

mod common;

use common::{Rng, count};
use pg_img::convert::gray16_to_gray8;
use pg_img::geom::{FitAxis, LineY, Polygon, Pt, RobustFitOptions, fit_line_robust};
use pg_img::ops::{
    Rect, col_sums, crop, flip_vertical, integral, largest_component, mask_and, mask_bbox, mask_or,
    percentile, rect_sum, resize_box, row_sums, simplify_polygon, split_mask_by_line, stats,
    trace_outline,
};
use pg_img::{Gray16, Image, Mask};

const W: usize = 640;
const H: usize = 400;
/// 아래 20행은 데이터 바(글자가 찍힌 띠)라고 치고 분석에서 뺀다.
const BAR_TOP: usize = 380;

/// 참 pad 영역: 옆벽이 조금 기운 사다리꼴(화면에서 시계 방향).
fn true_pad() -> Polygon {
    Polygon::from_xy(&[(100.3, 80.6), (540.7, 82.2), (520.4, 330.5), (120.9, 328.1)])
}

/// pad 안은 밝고(30000 ± 1500) 밖은 어두운(8000 ± 1500) 16비트 영상. 튄 화소와 데이터 바도 넣는다.
fn synthetic_image(pad: &Mask) -> Gray16 {
    let mut rng = Rng::new(0xCAD_2026);
    let mut img: Gray16 = Image::new(W, H);
    for y in 0..H {
        for x in 0..W {
            let base = if pad.get(x, y) != 0 { 30000.0 } else { 8000.0 };
            img.set(x, y, (base + rng.range(-1500.0, 1500.0)) as u16);
        }
    }
    // 바탕의 밝은 튄 화소(작은 덩어리)와 pad 안의 어두운 튄 화소(구멍).
    for (x, y) in [(30, 30), (31, 30), (600, 350), (50, 300)] {
        img.set(x, y, 60000);
    }
    for (x, y) in [(300, 200), (301, 200), (250, 150)] {
        img.set(x, y, 0);
    }
    // 데이터 바: 흰 글자와 검은 바탕이 섞인 띠.
    for y in BAR_TOP..H {
        for x in 0..W {
            img.set(x, y, if (x / 3 + y) % 2 == 0 { 65535 } else { 0 });
        }
    }
    img
}

#[test]
fn synthetic_pad_goes_through_the_whole_chain() {
    let pad = true_pad();
    assert!(pad.is_simple() && pad.is_clockwise());
    let pad_mask = pad.rasterize(W, H).unwrap();
    let pad_pixels = count(&pad_mask);
    // 화소 수는 참 넓이와 1% 안에서 같다.
    assert!(
        (pad_pixels as f64 - pad.area()).abs() < 0.01 * pad.area(),
        "{pad_pixels} vs {}",
        pad.area()
    );
    let img16 = synthetic_image(&pad_mask);

    // 1. 16비트 → 8비트. 창은 데이터 바를 뺀 영역의 백분위 0.5~99.5로 잡는다.
    let mut no_bar: Mask = Image::filled(W, H, 1);
    for y in BAR_TOP..H {
        no_bar.row_mut(y).fill(0);
    }
    let (img8, win) = gray16_to_gray8(&img16, 0.5, 99.5, Some(&no_bar)).unwrap();
    assert!(
        win.lo > 6400.0 && win.lo < 6700.0 && win.hi > 31300.0 && win.hi < 31500.0,
        "{win:?}"
    );
    assert!(!win.is_degenerate());
    // 데이터 바를 빼지 않으면 창이 0~65535 쪽으로 벌어진다(그래서 뺀다).
    let (_, wide) = gray16_to_gray8(&img16, 0.5, 99.5, None).unwrap();
    assert!(wide.lo == 0.0 && wide.hi == 65535.0, "{wide:?}");

    // 2. 문턱값으로 마스크를 만든다(문턱값 고르기는 다른 crate의 일이라 여기서는 가운데 값을 쓴다).
    let mut mask: Mask = Image::new(W, H);
    for (m, &v) in mask.data.iter_mut().zip(&img8.data) {
        *m = u8::from(v >= 128);
    }
    let mask = mask_and(&mask, &no_bar).unwrap();
    assert_eq!(
        count(&mask),
        pad_pixels - 3 + 4,
        "pad에서 구멍 3화소가 빠지고 튄 화소 4개가 더해집니다"
    );

    // 3. 가장 큰 덩어리 = pad(구멍 3화소 제외). 튄 화소 덩어리는 버려진다.
    let comp = largest_component(&mask).unwrap().unwrap();
    assert_eq!(count(&comp), pad_pixels - 3);
    let bbox = mask_bbox(&comp).unwrap().unwrap();
    assert_eq!(bbox, Rect::new(100, 81, 441, 249));
    assert_eq!(mask_bbox(&pad_mask).unwrap(), Some(bbox));

    // 4. 외곽선: 칠하면 구멍이 메워져 참 pad 마스크와 똑같다.
    let outline = trace_outline(&mask).unwrap().unwrap();
    assert_eq!(outline.rasterize(W, H).unwrap(), pad_mask);
    assert_eq!(outline.signed_area(), pad_pixels as f64);
    assert!(outline.is_simple());
    assert_eq!(mask_or(&comp, &pad_mask).unwrap(), pad_mask);

    // 5. 단순화: 계단 모양 윤곽이 몇 개의 꼭짓점으로 줄고, 참 사다리꼴과 2화소 안에서 겹친다.
    let simp = simplify_polygon(&outline, 1.5).unwrap();
    assert!(outline.len() > 60, "윤곽 꼭짓점 {}개", outline.len());
    assert!(
        simp.len() >= 4 && simp.len() <= 12,
        "단순화 뒤 꼭짓점 {}개",
        simp.len()
    );
    assert!(simp.is_simple() && simp.is_clockwise());
    assert!(
        (simp.area() - pad.area()).abs() < 0.01 * pad.area(),
        "{} vs {}",
        simp.area(),
        pad.area()
    );
    for (i, v) in simp.pts.iter().enumerate() {
        let (_, _, dist) = pad.nearest_edge(*v).unwrap();
        assert!(
            dist <= 2.0,
            "단순화한 꼭짓점 {i} {v:?}가 참 윤곽에서 {dist}만큼 떨어져 있습니다"
        );
    }
    for (i, corner) in pad.pts.iter().enumerate() {
        let (_, dist) = simp.nearest_vertex(*corner).unwrap();
        assert!(
            dist <= 2.5,
            "참 모서리 {i} 근처에 꼭짓점이 없습니다(가장 가까운 것이 {dist})"
        );
    }

    // 6. 옆벽 직선 맞춤: 행마다 덩어리의 맨 왼쪽 화소의 왼쪽 가장자리를 벽 위치로 본다.
    //    다섯 행에 하나는 다른 경계를 잡은 것처럼 안쪽으로 튀게 한다(이상점 20%).
    let mut wall_pts: Vec<Pt> = Vec::new();
    let mut clean = 0usize;
    for (k, y) in (90..320).enumerate() {
        let x_left = comp.row(y).iter().position(|&v| v != 0).unwrap() as f64;
        if k % 5 == 2 {
            wall_pts.push(Pt::new(x_left + 7.0 + (k % 11) as f64, y as f64 + 0.5));
        } else {
            wall_pts.push(Pt::new(x_left, y as f64 + 0.5));
            clean += 1;
        }
    }
    assert_eq!(FitAxis::for_points(&wall_pts), Some(FitAxis::XofY));
    let wall = fit_line_robust(&wall_pts, FitAxis::XofY, &RobustFitOptions::default()).unwrap();
    // 참 왼쪽 벽: (100.3, 80.6)과 (120.9, 328.1)을 지나는 x = a + b*y.
    let b_true = (120.9 - 100.3) / (328.1 - 80.6);
    let a_true = 100.3 - b_true * 80.6;
    assert!(
        (wall.slope - b_true).abs() < 1e-3,
        "기울기 {} (참값 {b_true})",
        wall.slope
    );
    assert!(
        (wall.intercept - a_true).abs() < 0.3,
        "절편 {} (참값 {a_true})",
        wall.intercept
    );
    assert_eq!((wall.n_total, wall.n_used), (230, clean));
    assert!(
        wall.converged && wall.max_abs <= 0.75 && wall.rms < 0.4,
        "{} {}",
        wall.max_abs,
        wall.rms
    );
    // 맞춘 벽은 참 모서리 두 곳을 0.3화소 안에서 지난다.
    assert!(wall.distance(pad.pts[0]) < 0.3 && wall.distance(pad.pts[3]) < 0.3);

    // 7. 접합선으로 가르기: 위 조각과 아래 조각 하나씩, 넓이의 합은 그대로, 칠한 화소는 겹치지 않고 빠짐없다.
    let bond = LineY::new(205.3, 0.0041);
    let (above, below) = simp.split_by_line(&bond).unwrap();
    assert_eq!((above.len(), below.len()), (1, 1));
    let (top, bottom) = (&above[0], &below[0]);
    assert!((top.area() + bottom.area() - simp.area()).abs() < 1e-6 * simp.area());
    assert!(top.is_clockwise() && bottom.is_clockwise() && top.is_simple() && bottom.is_simple());
    let simp_mask = simp.rasterize(W, H).unwrap();
    let (top_mask, bottom_mask) = (
        top.rasterize(W, H).unwrap(),
        bottom.rasterize(W, H).unwrap(),
    );
    assert_eq!(count(&mask_and(&top_mask, &bottom_mask).unwrap()), 0);
    assert_eq!(mask_or(&top_mask, &bottom_mask).unwrap(), simp_mask);
    // 마스크를 같은 선으로 나눈 것과 화소 단위로 같다.
    let (mask_top, mask_bottom) = split_mask_by_line(&simp_mask, &bond).unwrap();
    assert_eq!((&top_mask, &bottom_mask), (&mask_top, &mask_bottom));
    // 위 조각의 모든 꼭짓점은 선 위쪽(또는 선 위)에, 아래 조각은 아래쪽에 있다.
    assert!(top.pts.iter().all(|p| bond.offset(*p) <= 1e-9));
    assert!(bottom.pts.iter().all(|p| bond.offset(*p) >= -1e-9));
    // 선이 pad를 지나지 않으면 한쪽이 비어 있다.
    let (none_above, all_below) = simp.split_by_line(&LineY::horizontal(10.0)).unwrap();
    assert!(none_above.is_empty() && all_below.len() == 1 && all_below[0] == simp);

    // 8. 절편: 가로 시험선과 세로 시험선이 pad와 겹치는 구간.
    let spans = simp.row_spans(150.5);
    assert_eq!(spans.len(), 1);
    let right_true = 540.7 + (520.4 - 540.7) / (330.5 - 82.2) * (150.5 - 82.2);
    let left_true = a_true + b_true * 150.5;
    assert!(
        (spans[0].lo - left_true).abs() < 2.0 && (spans[0].hi - right_true).abs() < 2.0,
        "{:?}",
        spans[0]
    );
    assert!((spans[0].length() - (right_true - left_true)).abs() < 3.0);
    let col = simp.col_spans(300.5);
    assert_eq!(col.len(), 1);
    assert!((col[0].length() - 247.85).abs() < 3.0, "{:?}", col[0]);
    assert!(simp.row_spans(20.0).is_empty() && simp.col_spans(600.5).is_empty());

    // 9. 마스크 안 통계와 투영.
    let st = stats(&img8, Some(&comp)).unwrap();
    assert_eq!(st.count, (pad_pixels - 3) as u64);
    assert!(
        (st.mean - 240.0).abs() < 3.0 && (st.std - 8.8).abs() < 1.0,
        "{st:?}"
    );
    let median = percentile(&img8, Some(&comp), 50.0).unwrap();
    assert!((median - 240.0).abs() < 3.0, "{median}");
    let ii = integral(&comp).unwrap();
    assert_eq!(rect_sum(&ii, bbox), Ok((pad_pixels - 3) as u64));
    assert_eq!(
        rect_sum(&ii, Rect::new(0, 0, W, H)),
        Ok((pad_pixels - 3) as u64)
    );
    let rows = row_sums(&comp).unwrap();
    let cols = col_sums(&comp).unwrap();
    assert_eq!((rows.len(), cols.len()), (H, W));
    assert_eq!(rows.iter().sum::<u64>(), (pad_pixels - 3) as u64);
    assert_eq!(cols.iter().sum::<u64>(), (pad_pixels - 3) as u64);
    assert!(rows[..81].iter().all(|&s| s == 0) && rows[330..].iter().all(|&s| s == 0));
    // pad의 폭은 위에서 437화소쯤이고 아래로 갈수록 좁아져 300행 근처에서 404화소쯤이다.
    assert!(
        rows[100..300].iter().all(|&s| (400..=440).contains(&s)),
        "pad를 지나는 행의 폭"
    );
    // 구멍(어두운 튄 화소)이 있는 두 행만 참 pad 마스크의 행 합보다 작다.
    let pad_rows = row_sums(&pad_mask).unwrap();
    for y in 0..H {
        let holes = match y {
            200 => 2,
            150 => 1,
            _ => 0,
        };
        assert_eq!(rows[y] + holes, pad_rows[y], "행 {y}");
    }

    // 10. 자르기·줄이기·뒤집기.
    let cut = crop(&img8, bbox).unwrap();
    assert_eq!((cut.w, cut.h), (441, 249));
    assert_eq!(cut.get(0, 0), img8.get(100, 81));
    let small = resize_box(&img8, 4).unwrap();
    assert_eq!((small.w, small.h), (160, 100));
    let mean_of = |data: &[u8]| data.iter().map(|&v| f64::from(v)).sum::<f64>() / data.len() as f64;
    assert!((mean_of(&small.data) - mean_of(&img8.data)).abs() < 0.5);
    let flipped = flip_vertical(&comp).unwrap();
    let flipped_outline = trace_outline(&flipped).unwrap().unwrap();
    assert_eq!(flipped_outline.signed_area(), outline.signed_area());
    assert_eq!(
        mask_bbox(&flipped).unwrap(),
        Some(Rect::new(100, H - 330, 441, 249))
    );
}

#[test]
fn whole_chain_is_repeatable() {
    // 같은 입력으로 두 번 돌리면 모든 결과가 비트까지 같다.
    let run = || {
        let pad_mask = true_pad().rasterize(W, H).unwrap();
        let img16 = synthetic_image(&pad_mask);
        let (img8, win) = gray16_to_gray8(&img16, 0.5, 99.5, None).unwrap();
        let mut mask: Mask = Image::new(W, H);
        for (m, &v) in mask.data.iter_mut().zip(&img8.data) {
            *m = u8::from(v >= 100);
        }
        let outline = trace_outline(&mask).unwrap().unwrap();
        let simp = simplify_polygon(&outline, 1.5).unwrap();
        let (above, below) = simp.split_by_line(&LineY::new(205.3, 0.0041)).unwrap();
        let pts: Vec<Pt> = outline
            .pts
            .iter()
            .copied()
            .filter(|p| p.x < 200.0 && p.y > 90.0 && p.y < 320.0)
            .collect();
        let fit = fit_line_robust(&pts, FitAxis::XofY, &RobustFitOptions::default()).unwrap();
        let coords = |polys: &[Polygon]| -> Vec<(u64, u64)> {
            polys
                .iter()
                .flat_map(|p| p.pts.iter().map(|q| (q.x.to_bits(), q.y.to_bits())))
                .collect()
        };
        (
            img8.data,
            (win.lo.to_bits(), win.hi.to_bits()),
            coords(&[outline, simp]),
            coords(&above),
            coords(&below),
            (
                fit.intercept.to_bits(),
                fit.slope.to_bits(),
                fit.rms.to_bits(),
                fit.used,
            ),
        )
    };
    let first = run();
    assert!(first == run(), "두 번째 실행의 결과가 다릅니다");
}
