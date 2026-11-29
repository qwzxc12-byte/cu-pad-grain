//! 속도 재기(검사가 아니다). 평소에는 건너뛰고, 필요할 때 아래처럼 돌려서 출력된 표를 본다:
//!
//! `cargo test -p pg_img --release --test speed -- --ignored --nocapture`
//!
//! 3072 x 2048 합성 영상(고정 시드)에서 주요 함수를 여러 번 돌려 가장 빠른 값을 ms로 적는다.
//! 시간에 대한 단정은 없다(다른 작업이 함께 돌면 값이 흔들리기 때문이다). 결과가 맞는지만 가볍게 확인한다.

mod common;

use common::{Rng, count, star_polygon};
use pg_img::convert::gray16_to_gray8;
use pg_img::geom::{FitAxis, LineY, Polygon, Pt, RobustFitOptions, fit_line, fit_line_robust};
use pg_img::ops::{
    Outside, Rect, col_sums, crop, flip_horizontal, histogram, integral, integral_sq,
    largest_component, mask_and, mask_dilate, mask_erode, percentile, resize_box, row_sums,
    simplify_polygon, split_mask_by_line, stats, trace_outline,
};
use pg_img::{Gray16, Image, Labels, Mask};
use std::hint::black_box;
use std::time::Instant;

const W: usize = 3072;
const H: usize = 2048;

/// `f`를 `reps`번 돌려 가장 빠른 시간(ms)과 마지막 결과를 돌려준다.
fn best_ms<R>(reps: usize, mut f: impl FnMut() -> R) -> (f64, R) {
    let mut best = f64::INFINITY;
    let mut last = None;
    for _ in 0..reps {
        let start = Instant::now();
        let r = black_box(f());
        best = best.min(start.elapsed().as_secs_f64() * 1e3);
        last = Some(r);
    }
    (best, last.expect("한 번 이상 돌려야 합니다"))
}

/// 덩어리 안의 구멍을 메운다: 영상 테두리에서 8방향으로 닿을 수 없는 배경 화소를 켠다(확인용, 단순한 번지기).
fn fill_holes(m: &Mask) -> Mask {
    let (w, h) = (m.w as i64, m.h as i64);
    let mut reached = vec![false; m.data.len()];
    let mut stack: Vec<(i64, i64)> = Vec::new();
    let visit = |x: i64, y: i64, reached: &mut Vec<bool>, stack: &mut Vec<(i64, i64)>| {
        if x < 0 || y < 0 || x >= w || y >= h {
            return;
        }
        let i = (y * w + x) as usize;
        if m.data[i] == 0 && !reached[i] {
            reached[i] = true;
            stack.push((x, y));
        }
    };
    for x in 0..w {
        visit(x, 0, &mut reached, &mut stack);
        visit(x, h - 1, &mut reached, &mut stack);
    }
    for y in 0..h {
        visit(0, y, &mut reached, &mut stack);
        visit(w - 1, y, &mut reached, &mut stack);
    }
    while let Some((x, y)) = stack.pop() {
        for dy in -1..=1 {
            for dx in -1..=1 {
                visit(x + dx, y + dy, &mut reached, &mut stack);
            }
        }
    }
    let mut out = m.clone();
    for (o, &r) in out.data.iter_mut().zip(&reached) {
        *o = u8::from(!r);
    }
    out
}

fn report(name: &str, ms: f64, note: &str) {
    println!("{name:<44} {ms:>10.3} ms   {note}");
}

#[test]
#[ignore = "속도 재기: --ignored --nocapture 로 돌린다"]
fn measure_speed_on_3072x2048() {
    let reps = 7;
    let mut rng = Rng::new(0x5EED_0001);
    println!("\n영상 {W} x {H}, 함수마다 {reps}번 돌린 것 가운데 가장 빠른 값");

    // 재료: 꼭짓점 240개짜리 큰 다각형(pad 대신)과 그 마스크, 16비트 잡음 영상.
    let big = star_polygon(&mut rng, 1536.0, 1024.0, 240, 700.0, 980.0);
    let mut img16: Gray16 = Image::new(W, H);
    for v in img16.data.iter_mut() {
        *v = (rng.next_u64() >> 48) as u16;
    }

    let (ms, pad_mask) = best_ms(reps, || big.rasterize(W, H).unwrap());
    let pad_pixels = count(&pad_mask);
    report(
        "Polygon::rasterize (꼭짓점 240개)",
        ms,
        &format!("{pad_pixels}화소"),
    );
    let (ms, runs) = best_ms(reps, || big.pixel_runs(W, H).unwrap());
    report("Polygon::pixel_runs", ms, &format!("묶음 {}개", runs.len()));
    let mut labels: Labels = Image::new(W, H);
    let (ms, filled) = best_ms(reps, || big.fill(&mut labels, 7).unwrap());
    assert_eq!(filled, pad_pixels);
    report("Polygon::fill (Labels)", ms, "");

    let (ms, (img8, win)) = best_ms(reps, || gray16_to_gray8(&img16, 0.1, 99.9, None).unwrap());
    report(
        "gray16_to_gray8 (창 0.1~99.9)",
        ms,
        &format!("창 {:.1}~{:.1}", win.lo, win.hi),
    );
    let (ms, _) = best_ms(reps, || {
        gray16_to_gray8(&img16, 0.1, 99.9, Some(&pad_mask)).unwrap()
    });
    report("gray16_to_gray8 (마스크로 창 잡기)", ms, "");

    let (ms, hist) = best_ms(reps, || histogram(&img8, Some(&pad_mask)).unwrap());
    assert_eq!(hist.iter().sum::<u64>(), pad_pixels as u64);
    report("histogram (마스크 안)", ms, "");
    let (ms, st) = best_ms(reps, || stats(&img8, Some(&pad_mask)).unwrap());
    report("stats (마스크 안)", ms, &format!("평균 {:.2}", st.mean));
    let (ms, p) = best_ms(reps, || percentile(&img8, None, 50.0).unwrap());
    report("percentile 50 (전체)", ms, &format!("{p}"));

    let (ms, ii) = best_ms(reps, || integral(&img8).unwrap());
    report("integral (u64)", ms, &format!("{} x {}", ii.w, ii.h));
    let (ms, _) = best_ms(reps, || integral_sq(&img8).unwrap());
    report("integral_sq (u64)", ms, "");
    let (ms, small) = best_ms(reps, || resize_box(&img8, 2).unwrap());
    report("resize_box x2", ms, &format!("{} x {}", small.w, small.h));
    let (ms, small) = best_ms(reps, || resize_box(&img8, 4).unwrap());
    report("resize_box x4", ms, &format!("{} x {}", small.w, small.h));
    let (ms, _) = best_ms(reps, || resize_box(&img16, 4).unwrap());
    report("resize_box x4 (16비트)", ms, "");
    let (ms, _) = best_ms(reps, || {
        crop(&img8, Rect::new(500, 300, 2000, 1400)).unwrap()
    });
    report("crop 2000 x 1400", ms, "");
    let (ms, _) = best_ms(reps, || flip_horizontal(&img8).unwrap());
    report("flip_horizontal", ms, "");
    let (ms, _) = best_ms(reps, || {
        (row_sums(&img8).unwrap(), col_sums(&img8).unwrap())
    });
    report("row_sums + col_sums", ms, "");

    for r in [1usize, 2, 10, 50] {
        let (ms, eroded) = best_ms(reps, || mask_erode(&pad_mask, r, Outside::Zero).unwrap());
        report(
            &format!("mask_erode r={r}"),
            ms,
            &format!("{}화소 남음", count(&eroded)),
        );
    }
    let (ms, _) = best_ms(reps, || mask_dilate(&pad_mask, 10).unwrap());
    report("mask_dilate r=10", ms, "");
    let (ms, _) = best_ms(reps, || mask_and(&pad_mask, &pad_mask).unwrap());
    report("mask_and", ms, "");
    let bond = LineY::new(1000.3, 0.0123);
    let (ms, _) = best_ms(reps, || split_mask_by_line(&pad_mask, &bond).unwrap());
    report("split_mask_by_line", ms, "");

    // 잡음이 섞인 마스크: pad 위에 작은 덩어리와 구멍이 흩어져 있다.
    let mut noisy = pad_mask.clone();
    for v in noisy.data.iter_mut() {
        let roll = rng.below(1000);
        if roll < 5 {
            *v = 1;
        } else if roll < 10 {
            *v = 0;
        }
    }
    let (ms, comp) = best_ms(reps, || largest_component(&noisy).unwrap().unwrap());
    report(
        "largest_component (잡음 섞인 마스크)",
        ms,
        &format!("{}화소", count(&comp)),
    );
    let (ms, outline) = best_ms(reps, || trace_outline(&noisy).unwrap().unwrap());
    report(
        "trace_outline (잡음 섞인 마스크)",
        ms,
        &format!("꼭짓점 {}개", outline.len()),
    );
    let (ms, clean_outline) = best_ms(reps, || trace_outline(&pad_mask).unwrap().unwrap());
    report(
        "trace_outline (깨끗한 마스크)",
        ms,
        &format!("꼭짓점 {}개", clean_outline.len()),
    );
    let (ms, back) = best_ms(reps, || clean_outline.rasterize(W, H).unwrap());
    // 뾰족한 끝이 화소 하나보다 가늘면 끝 조각이 본체에서 떨어져 나간다. 윤곽은 가장 큰 덩어리의 것이다.
    let main_part = largest_component(&pad_mask).unwrap().unwrap();
    println!(
        "    (칠한 마스크 {}화소, 가장 큰 덩어리 {}화소, 윤곽을 다시 칠한 것 {}화소)",
        count(&pad_mask),
        count(&main_part),
        count(&back)
    );
    // 다시 칠하면 덩어리 안의 구멍(바깥과 8방향으로 이어지지 않은 배경)이 메워진다. 따로 구한 것과 견준다.
    assert!(
        back == fill_holes(&main_part),
        "추적한 윤곽을 다시 칠한 결과가 '가장 큰 덩어리 + 구멍 메움'과 다릅니다"
    );
    report(
        "Polygon::rasterize (추적한 윤곽)",
        ms,
        &format!("꼭짓점 {}개", clean_outline.len()),
    );
    let (ms, simple) = best_ms(reps, || clean_outline.is_simple());
    report("Polygon::is_simple (추적한 윤곽)", ms, &format!("{simple}"));
    let (ms, simple) = best_ms(reps, || outline.is_simple());
    report(
        "Polygon::is_simple (잡음 섞인 윤곽)",
        ms,
        &format!("{simple}"),
    );
    let (ms, simp) = best_ms(reps, || simplify_polygon(&clean_outline, 1.5).unwrap());
    report(
        "simplify_polygon eps=1.5 (추적한 윤곽)",
        ms,
        &format!("꼭짓점 {}개", simp.len()),
    );
    let (ms, simp_noisy) = best_ms(reps, || simplify_polygon(&outline, 1.5).unwrap());
    report(
        "simplify_polygon eps=1.5 (잡음 섞인 윤곽)",
        ms,
        &format!("꼭짓점 {}개", simp_noisy.len()),
    );

    let (ms, simple) = best_ms(reps, || big.is_simple());
    assert!(simple);
    report("Polygon::is_simple (꼭짓점 240개)", ms, "");
    let (ms, (above, below)) = best_ms(reps, || big.split_by_line(&bond).unwrap());
    report(
        "Polygon::split_by_line (꼭짓점 240개)",
        ms,
        &format!("위 {}조각, 아래 {}조각", above.len(), below.len()),
    );
    let many = star_polygon(&mut rng, 1536.0, 1024.0, 5000, 600.0, 1000.0);
    let (ms, simple) = best_ms(reps, || many.is_simple());
    report(
        "Polygon::is_simple (꼭짓점 5000개)",
        ms,
        &format!("{simple}"),
    );
    if simple {
        let (ms, (above, below)) = best_ms(reps, || many.split_by_line(&bond).unwrap());
        report(
            "Polygon::split_by_line (꼭짓점 5000개)",
            ms,
            &format!("위 {}조각, 아래 {}조각", above.len(), below.len()),
        );
    }
    if clean_outline.is_simple() {
        let (ms, (above, below)) = best_ms(reps, || clean_outline.split_by_line(&bond).unwrap());
        report(
            "Polygon::split_by_line (추적한 윤곽)",
            ms,
            &format!(
                "꼭짓점 {}개 → 위 {}조각, 아래 {}조각",
                clean_outline.len(),
                above.len(),
                below.len()
            ),
        );
    }
    let (ms, spans) = best_ms(reps, || {
        (0..H)
            .map(|y| big.row_spans(y as f64 + 0.5).len())
            .sum::<usize>()
    });
    report(
        "Polygon::row_spans x 2048행 (꼭짓점 240개)",
        ms,
        &format!("구간 {spans}개"),
    );
    let (ms, inside) = best_ms(reps, || {
        let mut n = 0usize;
        for y in (0..H).step_by(8) {
            for x in (0..W).step_by(8) {
                n += usize::from(big.contains(Pt::pixel_center(x, y)));
            }
        }
        n
    });
    report(
        "Polygon::contains x 98304점 (꼭짓점 240개)",
        ms,
        &format!("안쪽 {inside}점"),
    );

    // 직선 맞춤: 점 3000개(옆벽 한 줄의 행 수 정도), 이상점 20%.
    let pts: Vec<Pt> = (0..3000)
        .map(|i| {
            let y = i as f64 + 0.5;
            let jump = if i % 5 == 0 {
                15.0 + rng.range(0.0, 30.0)
            } else {
                0.0
            };
            Pt::new(412.7 + 0.0213 * y + rng.range(-0.5, 0.5) + jump, y)
        })
        .collect();
    let (ms, plain) = best_ms(reps, || fit_line(&pts, FitAxis::XofY).unwrap());
    report(
        "fit_line (점 3000개)",
        ms,
        &format!("기울기 {:.5}", plain.slope),
    );
    let (ms, robust) = best_ms(reps, || {
        fit_line_robust(&pts, FitAxis::XofY, &RobustFitOptions::default()).unwrap()
    });
    report(
        "fit_line_robust (점 3000개, 이상점 20%)",
        ms,
        &format!(
            "기울기 {:.5}, 쓴 점 {}개, 반복 {}회",
            robust.slope, robust.n_used, robust.iterations
        ),
    );
    assert_eq!(robust.n_used, 2400);
    let few: Vec<Pt> = pts.iter().copied().take(300).collect();
    let (ms, _) = best_ms(reps, || {
        fit_line_robust(&few, FitAxis::XofY, &RobustFitOptions::default()).unwrap()
    });
    report("fit_line_robust (점 300개)", ms, "");

    // 작은 다각형을 많이 칠하기(grain 하나하나를 칠하는 경우).
    let grains: Vec<Polygon> = (0..2000)
        .map(|_| {
            let (cx, cy) = (
                rng.range(50.0, W as f64 - 50.0),
                rng.range(50.0, H as f64 - 50.0),
            );
            star_polygon(&mut rng, cx, cy, 12, 10.0, 40.0)
        })
        .collect();
    let mut canvas: Labels = Image::new(W, H);
    let (ms, total) = best_ms(reps, || {
        let mut total = 0usize;
        for (k, g) in grains.iter().enumerate() {
            total += g.fill(&mut canvas, k as u32 + 1).unwrap();
        }
        total
    });
    report(
        "Polygon::fill x 2000개 (꼭짓점 12개씩)",
        ms,
        &format!("모두 {total}화소"),
    );
}
