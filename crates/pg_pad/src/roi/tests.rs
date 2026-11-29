//! ROI 모듈의 안쪽 함수 시험.

use super::*;

fn mask(rows: &[&str]) -> Mask {
    Mask {
        w: rows[0].len(),
        h: rows.len(),
        data: rows
            .iter()
            .flat_map(|r| r.bytes().map(|c| u8::from(c == b'#')))
            .collect(),
    }
}

#[test]
fn work_scale_keeps_width_and_pixel_count_in_bounds() {
    assert_eq!(work_scale(640, 480), 1);
    assert_eq!(work_scale(1024, 768), 1);
    assert_eq!(work_scale(1536, 1024), 2);
    assert_eq!(work_scale(3072, 2048), 3);
    // 좁고 아주 긴 영상은 화소 수 한도로 줄인다.
    let s = work_scale(1000, 100_000);
    assert!(1000usize.div_ceil(s) * 100_000usize.div_ceil(s) <= WORK_MAX_PX);
    assert!(1000usize.div_ceil(s - 1) * 100_000usize.div_ceil(s - 1) > WORK_MAX_PX);
}

#[test]
fn ortho_fill_keeps_stepped_shapes_and_fills_notches() {
    // T자와 십자형은 가로줄·세로줄마다 한 토막이라 그대로다.
    let t = mask(&["######", "######", "..##..", "..##.."]);
    assert_eq!(ortho_filled_px(&t), Some(count(&t)));
    let cross = mask(&["..##..", "######", "######", "..##.."]);
    assert_eq!(ortho_filled_px(&cross), Some(count(&cross)));
    // 위가 파인 모양(U자)은 홈이 메워진다.
    let u = mask(&["##..##", "##..##", "######"]);
    assert_eq!(ortho_filled_px(&u), Some(18));
    // 대각으로 놓인 조각들은 가로·세로 메우기를 되풀이해도 그대로다(이미 줄마다 한 토막).
    let z = mask(&["##...", "..#..", "...##"]);
    assert_eq!(ortho_filled_px(&z), Some(count(&z)));
    assert_eq!(ortho_filled_px(&mask(&["....", "...."])), Some(0));
}

/// 다각형을 칠한 마스크의 가장자리를 화소 하나씩 들쭉날쭉하게 만든다(시험 전용).
fn ragged(poly: &Polygon, w: usize, h: usize, seed: u64) -> Mask {
    let src = poly.rasterize(w, h).unwrap();
    let mut m = src.clone();
    let mut state = seed;
    for y in 1..h - 1 {
        for x in 1..w - 1 {
            let i = y * w + x;
            let edge = src.data[i] != 0
                && (src.data[i - 1] == 0
                    || src.data[i + 1] == 0
                    || src.data[i - w] == 0
                    || src.data[i + w] == 0);
            if edge && rnd(&mut state, 3) == 0 {
                m.data[i] = 0;
            }
        }
    }
    m
}

/// 꼭짓점마다 답의 꼭짓점까지의 거리 가운데 가장 큰 값.
fn corner_error(fit: &Polygon, truth: &Polygon) -> f64 {
    fit.pts
        .iter()
        .map(|p| {
            truth
                .pts
                .iter()
                .map(|q| q.dist(*p))
                .fold(f64::INFINITY, f64::min)
        })
        .fold(0.0, f64::max)
}

#[test]
fn straight_outline_of_a_ragged_cross_has_twelve_corners() {
    // 십자형: 가운데 띠 200x80, 위아래로 폭 80·높이 50의 stem.
    let truth = Polygon::from_xy(&[
        (110.0, 20.0),
        (190.0, 20.0),
        (190.0, 70.0),
        (250.0, 70.0),
        (250.0, 150.0),
        (190.0, 150.0),
        (190.0, 200.0),
        (110.0, 200.0),
        (110.0, 150.0),
        (50.0, 150.0),
        (50.0, 70.0),
        (110.0, 70.0),
    ]);
    let m = ragged(&truth, 300, 220, 5);
    let raw = trace_outline(&m).unwrap().unwrap();
    assert!(raw.len() > 100, "들쭉날쭉한 윤곽의 꼭짓점 {}", raw.len());
    let fit = straight_outline(&raw, 2.0, 2.0, (16 * 520, 4.0)).expect("맞춤");
    assert_eq!(fit.len(), 12, "{:?}", fit.pts);
    assert!(corner_error(&fit, &truth) <= 3.0, "{:?}", fit.pts);
    // 다각형은 답 밖으로 나가지 않고 넓이를 거의 지킨다.
    let inside = truth.rasterize(300, 220).unwrap();
    let fit_mask = fit.rasterize(300, 220).unwrap();
    let outside = (0..300 * 220)
        .filter(|&i| fit_mask.data[i] != 0 && inside.data[i] == 0)
        .count();
    assert_eq!(outside, 0);
    assert!(fit.area() >= 0.93 * truth.area(), "넓이 {}", fit.area());
}

#[test]
fn straight_outline_follows_slanted_walls() {
    // 사다리꼴(윗변이 넓다): 꼭짓점 넷, 옆벽의 기울기를 따라간다.
    let truth = Polygon::from_xy(&[(40.0, 30.0), (260.0, 30.0), (230.0, 110.0), (70.0, 110.0)]);
    let m = ragged(&truth, 300, 140, 9);
    let raw = trace_outline(&m).unwrap().unwrap();
    let fit = straight_outline(&raw, 2.0, 2.0, (16 * 440, 4.0)).expect("맞춤");
    assert_eq!(fit.len(), 4, "{:?}", fit.pts);
    assert!(corner_error(&fit, &truth) <= 4.0, "{:?}", fit.pts);
}

#[test]
fn straight_outline_gives_up_on_tiny_or_overlong_outlines() {
    let square = Polygon::rect(0.0, 0.0, 40.0, 40.0);
    // 둘레가 한도를 넘으면 맞추지 않는다.
    assert!(straight_outline(&square, 2.0, 2.0, (100, 4.0)).is_none());
    let fit = straight_outline(&square, 2.0, 2.0, (1000, 4.0)).expect("맞춤");
    assert_eq!(fit.len(), 4);
    assert!(corner_error(&fit, &square) < 1e-9, "{:?}", fit.pts);
    // 꼭짓점이 셋뿐인 윤곽.
    let tri = Polygon::from_xy(&[(0.0, 0.0), (9.0, 0.0), (0.0, 9.0)]);
    assert!(straight_outline(&tri, 2.0, 2.0, (1000, 4.0)).is_none());
}

#[test]
fn blobs_are_labeled_in_raster_order_with_texture_counts() {
    let m = mask(&["##..#", "#...#", "....#", ".##.."]);
    // 배경 상태: 0이면 grain 무늬가 있는 화소. 오른쪽 세로 막대는 모두 고른 곳(2)으로 둔다.
    let mut bg = vec![0u8; 20];
    for y in 0..3 {
        bg[y * 5 + 4] = 2;
    }
    let (labels, blobs) = label_blobs(&m, &bg).unwrap();
    assert_eq!(blobs.len(), 3);
    assert_eq!((blobs[0].area, blobs[0].textured), (3, 3));
    assert_eq!((blobs[1].area, blobs[1].textured), (3, 0));
    assert_eq!((blobs[2].area, blobs[2].textured), (2, 2));
    assert_eq!(labels[0], 1);
    assert_eq!(labels[4], 2);
    assert_eq!(labels[16], 3);
    assert_eq!(labels[2], 0);
}

#[test]
fn bridge_line_fills_only_short_gaps() {
    let line = |s: &str| -> String {
        let mut on: Vec<u8> = s.bytes().map(|c| u8::from(c == b'#')).collect();
        let n = on.len();
        bridge_line(&mut on, (0, 1, n), 0.5);
        on.iter().map(|&v| if v != 0 { '#' } else { '.' }).collect()
    };
    // 끊긴 길이가 양쪽을 더한 길이의 절반 이하면 잇는다.
    assert_eq!(line(".###..#.."), ".######..");
    assert_eq!(line("##...##."), "##...##.");
    assert_eq!(line("##..##."), "######.");
    // 이은 토막은 다음 끊긴 자리의 앞 토막이 된다.
    assert_eq!(line("####..#...##"), "############");
    // 한쪽에만 Cu가 있으면(모서리) 잇지 않는다.
    assert_eq!(line("....###."), "....###.");
    assert_eq!(line("........"), "........");
}

/// 배경 밝기 30(1/16 DN으로 480)에 잡음이 조금 있고, `cu`가 Cu인 작업 영상(시험 전용). `dent`는 배경으로 잘못
/// 잡힌 Cu이고 밝기가 배경보다 `extra` DN 밝다.
fn dent_field(cu: &Mask, dent: &Mask, extra: f64) -> Field {
    let (w, h) = (cu.w, cu.h);
    let mut state = 3u64;
    let t = (0..w * h)
        .map(|i| {
            let base = if cu.data[i] != 0 {
                120.0
            } else if dent.data[i] != 0 {
                30.0 + extra
            } else {
                30.0
            };
            ((base + rnd(&mut state, 5) as f64 * 0.5 - 1.0) * 16.0) as u16
        })
        .collect();
    Field {
        w,
        h,
        t,
        bg: cu.data.iter().map(|&v| u8::from(v == 0)).collect(),
        lo: vec![0; w * h],
        hi: vec![4080; w * h],
    }
}

#[test]
fn dents_in_a_side_are_bridged_and_asked_when_not_told_from_background() {
    let (w, h) = (400usize, 200usize);
    let whole = Polygon::rect(100.0, 50.0, 300.0, 150.0)
        .rasterize(w, h)
        .unwrap();
    // 왼쪽 변 가운데의 어두운 grain(폭 30, 높이 30)이 배경으로 잡혔다.
    let dent = Polygon::rect(100.0, 85.0, 130.0, 115.0)
        .rasterize(w, h)
        .unwrap();
    let mut seen = whole.clone();
    for (s, &d) in seen.data.iter_mut().zip(&dent.data) {
        *s = u8::from(*s != 0 && d == 0);
    }
    for (extra, ask) in [(8.0, false), (0.0, true)] {
        let f = dent_field(&seen, &dent, extra);
        let (filled, unsure) = bridge_dents(&seen, &f, 0.5)
            .unwrap()
            .expect("이을 곳이 있다");
        assert_eq!(filled.data, whole.data, "밝기 차 {extra}");
        assert_eq!(unsure, ask, "밝기 차 {extra}");
    }
}

#[test]
fn steps_and_missing_corners_are_not_bridged() {
    let (w, h) = (300usize, 220usize);
    let none = Mask::filled(w, h, 0);
    // 십자형과 T자의 계단, 모서리가 빠진 사각형은 줄을 끊지 않으므로 그대로다.
    for pts in [
        vec![
            (110.0, 20.0),
            (190.0, 20.0),
            (190.0, 70.0),
            (250.0, 70.0),
            (250.0, 150.0),
            (190.0, 150.0),
            (190.0, 200.0),
            (110.0, 200.0),
            (110.0, 150.0),
            (50.0, 150.0),
            (50.0, 70.0),
            (110.0, 70.0),
        ],
        vec![
            (50.0, 20.0),
            (250.0, 20.0),
            (250.0, 80.0),
            (180.0, 80.0),
            (180.0, 200.0),
            (120.0, 200.0),
            (120.0, 80.0),
            (50.0, 80.0),
        ],
        vec![
            (50.0, 20.0),
            (220.0, 20.0),
            (220.0, 60.0),
            (250.0, 60.0),
            (250.0, 200.0),
            (50.0, 200.0),
        ],
    ] {
        let m = Polygon::from_xy(&pts).rasterize(w, h).unwrap();
        let f = dent_field(&m, &none, 0.0);
        assert!(bridge_dents(&m, &f, 0.5).unwrap().is_none(), "{pts:?}");
    }
    // 양옆 Cu에 견주어 넓게 끊긴 곳(떨어진 두 기둥 사이)은 잇지 않는다.
    let u = Polygon::from_xy(&[
        (50.0, 20.0),
        (90.0, 20.0),
        (90.0, 180.0),
        (210.0, 180.0),
        (210.0, 20.0),
        (250.0, 20.0),
        (250.0, 200.0),
        (50.0, 200.0),
    ])
    .rasterize(w, h)
    .unwrap();
    let f = dent_field(&u, &none, 0.0);
    assert!(bridge_dents(&u, &f, 0.5).unwrap().is_none());
}

#[test]
fn only_long_diagonal_sides_count_as_slanted() {
    let wall = Polygon::from_xy(&[(40.0, 30.0), (260.0, 30.0), (230.0, 110.0), (70.0, 110.0)]);
    assert!(!has_slanted_side(&wall, 12.0));
    let cut = Polygon::from_xy(&[
        (40.0, 70.0),
        (80.0, 30.0),
        (260.0, 30.0),
        (260.0, 110.0),
        (40.0, 110.0),
    ]);
    assert!(has_slanted_side(&cut, 12.0));
    assert!(!has_slanted_side(&cut, 80.0));
    // 모서리가 조금 뭉개진 것은 세지 않는다.
    let nick = Polygon::from_xy(&[
        (40.0, 40.0),
        (50.0, 30.0),
        (260.0, 30.0),
        (260.0, 110.0),
        (40.0, 110.0),
    ]);
    assert!(!has_slanted_side(&nick, 12.0));
}

/// 시드가 정해진 작은 난수(시험 전용): 0 이상 `n` 미만.
fn rnd(state: &mut u64, n: u64) -> u64 {
    *state = state
        .wrapping_mul(6364136223846793005)
        .wrapping_add(1442695040888963407);
    (*state >> 33) % n
}

#[test]
fn box_sum_matches_direct_sums() {
    let (w, h, r) = (7usize, 5usize, 2usize);
    let src: Vec<f32> = (0..w * h).map(|i| ((i * 37) % 11) as f32).collect();
    let mut buf = src.clone();
    let (mut tmp, mut acc) = (vec![0f32; w * h], vec![0f64; w]);
    box_sum(&mut buf, &mut tmp, &mut acc, (w, h), r);
    for y in 0..h {
        for x in 0..w {
            let mut sum = 0f32;
            for yy in y.saturating_sub(r)..=(y + r).min(h - 1) {
                for xx in x.saturating_sub(r)..=(x + r).min(w - 1) {
                    sum += src[yy * w + xx];
                }
            }
            assert_eq!(buf[y * w + x], sum, "({x}, {y})");
        }
    }
    // 창이 영상보다 커도 된다.
    let mut one = vec![3f32];
    box_sum(&mut one, &mut [0f32], &mut [0f64], (1, 1), 9);
    assert_eq!(one, [3.0]);
}

#[test]
fn grain_texture_tells_mosaic_from_stripes() {
    // 왼쪽 절반: 세로 줄무늬(열 묶음마다 밝기가 다르고 세로로는 그대로). 오른쪽 절반: 조각마다 밝기가 다른 모자이크.
    let (w, h) = (256usize, 192usize);
    let mut state = 11u64;
    let stripes: Vec<u64> = (0..w / 6 + 1).map(|_| 60 + rnd(&mut state, 120)).collect();
    let cols = w / 12 + 1;
    let tiles: Vec<u64> = (0..cols * (h / 12 + 1))
        .map(|_| 60 + rnd(&mut state, 120))
        .collect();
    let mut t = Vec::with_capacity(w * h);
    for y in 0..h {
        for x in 0..w {
            let base = if x < w / 2 {
                stripes[x / 6]
            } else {
                tiles[(y / 12) * cols + x / 12]
            };
            // 잡음 -2..=2 DN.
            let v = base as f64 + rnd(&mut state, 5) as f64 - 2.0;
            t.push((v * 16.0) as u16);
        }
    }
    let f = Field {
        w,
        h,
        t,
        bg: vec![0; w * h],
        lo: vec![0; w * h],
        hi: vec![0; w * h],
    };
    let m = grain_texture(&f, 2.0, TEXTURE_R).unwrap();
    // 두 무늬가 만나는 곳과 영상 테두리에서 창 하나만큼은 빼고 센다.
    let share = |x0: usize, x1: usize| {
        let mut on = 0usize;
        for y in TEXTURE_R..h - TEXTURE_R {
            on += (x0..x1).filter(|&x| m.data[y * w + x] != 0).count();
        }
        on as f64 / ((x1 - x0) * (h - 2 * TEXTURE_R)) as f64
    };
    let (left, right) = (
        share(TEXTURE_R, w / 2 - 2 * TEXTURE_R),
        share(w / 2 + 2 * TEXTURE_R, w - TEXTURE_R),
    );
    assert!(left < 0.02, "줄무늬 쪽에서 무늬로 본 비율 {left}");
    assert!(right > 0.95, "모자이크 쪽에서 무늬로 본 비율 {right}");
}

#[test]
fn noise_curve_measures_uniform_noise() {
    // 밝기 100 둘레의 고른 잡음만 있는 영상.
    let (w, h) = (256usize, 64usize);
    let mut state = 7u64;
    let mut t = Vec::with_capacity(w * h);
    for _ in 0..w * h {
        state = state
            .wrapping_mul(6364136223846793005)
            .wrapping_add(1442695040888963407);
        // 균등 분포 [-3, 3] DN: 시그마 = 6 / sqrt(12) = 1.73 DN.
        let r = ((state >> 33) % 97) as f64 / 96.0 * 6.0 - 3.0;
        t.push(((100.0 + r) * 16.0).round() as u16);
    }
    let f = Field {
        w,
        h,
        t,
        bg: vec![0; w * h],
        lo: vec![0; w * h],
        hi: vec![0; w * h],
    };
    let curve = NoiseCurve::measure(&f).unwrap();
    let sigma = curve.sigma(100.0);
    assert!((1.2..2.4).contains(&sigma), "시그마 {sigma}");
}
