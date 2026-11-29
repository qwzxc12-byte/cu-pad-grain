//! 커튼 줄무늬 줄이기를 합성 영상으로 잰다.
//!
//! 합성 영상 = 밝기가 다른 다각형 grain + 세로 줄무늬(폭 2~12 px, 진폭 5~25 DN, 세로로 천천히 변함) + 잡음.
//! 재는 것
//! - (a) 줄무늬 잔류량: 줄무늬만 뺀 영상(grain + 같은 잡음)과의 RMS 차이. 제거 전 값에 대한 비율로 본다.
//! - (b) grain 경계 대비 보존율: 경계를 사이에 둔 화소 쌍의 밝기 차가 줄무늬 없는 영상의 몇 배로 남는지.
//!   "바로 옆"은 경계에 붙은 두 화소, "3 px 밖"은 경계에서 양쪽으로 3 px 떨어진 두 화소다.
//!   "세로 경계"는 가로로 이웃한 화소 쌍이 서로 다른 grain인 곳, "가로 경계"는 세로로 이웃한 쌍이 다른 곳이다.
//!
//! 값은 `cargo test -p pg_filter --test destripe_synthetic -- --nocapture --test-threads=1`로 볼 수 있다.
//! `destripe.rs` 머리의 표와 결과 보고의 숫자는 이 시험이 출력한 것이다.

use pg_filter::{DestripeMethod, DestripeParams, reduce_vertical_stripes};
use pg_img::{Gray8, Mask};

/// 고정 시드 난수(xorshift64*).
struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 >> 12;
        self.0 ^= self.0 << 25;
        self.0 ^= self.0 >> 27;
        self.0.wrapping_mul(0x2545_F491_4F6C_DD1D)
    }
    /// [0, n) 정수.
    fn below(&mut self, n: u64) -> u64 {
        (self.next() >> 11) % n
    }
    /// [0, 1) 실수.
    fn unit(&mut self) -> f64 {
        (self.next() >> 11) as f64 / (1u64 << 53) as f64
    }
    /// 표준 정규 분포에 가까운 값(고른 난수 12개의 합).
    fn normal(&mut self) -> f64 {
        (0..12).map(|_| self.unit()).sum::<f64>() - 6.0
    }
}

/// 합성 장면: grain 번호 지도와 grain별 밝기, 줄무늬 값, 잡음.
struct Scene {
    w: usize,
    h: usize,
    label: Vec<u32>,
    level: Vec<f64>,
    stripe: Vec<f64>,
    noise: Vec<f64>,
}

impl Scene {
    /// 줄무늬가 있는 영상(입력).
    fn striped(&self) -> Gray8 {
        self.render(true)
    }
    /// 줄무늬만 뺀 영상(같은 grain, 같은 잡음).
    fn clean(&self) -> Gray8 {
        self.render(false)
    }
    fn render(&self, with_stripes: bool) -> Gray8 {
        let data = (0..self.w * self.h)
            .map(|i| {
                let s = if with_stripes { self.stripe[i] } else { 0.0 };
                (self.level[self.label[i] as usize] + s + self.noise[i])
                    .round()
                    .clamp(0.0, 255.0) as u8
            })
            .collect();
        Gray8 {
            w: self.w,
            h: self.h,
            data,
        }
    }
    /// 참 밝기(잡음·줄무늬 없음).
    fn truth(&self, i: usize) -> f64 {
        self.level[self.label[i] as usize]
    }
}

/// 가장 가까운 씨앗으로 나눈 다각형 grain 지도(씨앗은 격자 칸마다 하나씩 흩어 놓는다).
fn voronoi_labels(rng: &mut Rng, w: usize, h: usize, cell: usize) -> (Vec<u32>, usize) {
    let (gw, gh) = (w.div_ceil(cell), h.div_ceil(cell));
    let seeds: Vec<(f64, f64)> = (0..gw * gh)
        .map(|i| {
            let (cx, cy) = (i % gw, i / gw);
            (
                (cx as f64 + rng.unit()) * cell as f64,
                (cy as f64 + rng.unit()) * cell as f64,
            )
        })
        .collect();
    let mut label = vec![0u32; w * h];
    for y in 0..h {
        for x in 0..w {
            let (cx, cy) = (x / cell, y / cell);
            let mut best = (f64::INFINITY, 0u32);
            for ny in cy.saturating_sub(2)..=(cy + 2).min(gh - 1) {
                for nx in cx.saturating_sub(2)..=(cx + 2).min(gw - 1) {
                    let (sx, sy) = seeds[ny * gw + nx];
                    let d = (sx - x as f64).powi(2) + (sy - y as f64).powi(2);
                    if d < best.0 {
                        best = (d, (ny * gw + nx) as u32);
                    }
                }
            }
            label[y * w + x] = best.1;
        }
    }
    (label, gw * gh)
}

/// 줄무늬를 놓는 방법.
#[derive(Clone, Copy)]
enum Placement<'a> {
    /// 줄무늬끼리, 그리고 `keep_out` 열에서 적어도 `gap`열을 띄운다(줄무늬가 서로 떨어져 있는 보통의 경우).
    Apart { gap: usize, keep_out: &'a [usize] },
    /// 아무 데나 놓는다. 겹치거나 붙을 수 있다.
    Anywhere,
}

/// 세로 줄무늬: 폭 2~12 px, 진폭 5~25 DN(밝거나 어둡게), 세로로 천천히(주기 600~1500행) 30%까지 변한다.
/// 절반은 단면이 네모, 절반은 가운데가 볼록하다.
fn stripe_field(rng: &mut Rng, w: usize, h: usize, count: usize, placement: Placement) -> Vec<f64> {
    let mut field = vec![0.0; w * h];
    let mut used = vec![false; w];
    if let Placement::Apart { keep_out, .. } = placement {
        for &x in keep_out {
            used[x] = true;
        }
    }
    let mut placed = 0;
    for _ in 0..100_000 {
        if placed == count {
            break;
        }
        let width = 2 + rng.below(11) as usize;
        let left = rng.below((w - width) as u64) as usize;
        if let Placement::Apart { gap, .. } = placement
            && used[left.saturating_sub(gap)..(left + width + gap).min(w)]
                .iter()
                .any(|&u| u)
        {
            continue;
        }
        for u in &mut used[left..left + width] {
            *u = true;
        }
        let amplitude = (5.0 + 20.0 * rng.unit()) * if rng.below(2) == 0 { 1.0 } else { -1.0 };
        let period = 600.0 + 900.0 * rng.unit();
        let phase = rng.unit();
        for y in 0..h {
            let slow = 1.0 + 0.3 * (std::f64::consts::TAU * (y as f64 / period + phase)).sin();
            for i in 0..width {
                let profile = if placed % 2 == 0 {
                    1.0
                } else {
                    // 볼록한 단면: 가장자리 0.5, 가운데 1.
                    0.5 + 0.5 * (std::f64::consts::PI * (i as f64 + 0.5) / width as f64).sin()
                };
                field[y * w + left + i] += amplitude * slow * profile;
            }
        }
        placed += 1;
    }
    assert_eq!(placed, count, "줄무늬를 다 놓지 못했습니다");
    field
}

fn noise_field(rng: &mut Rng, n: usize, sigma: f64) -> Vec<f64> {
    (0..n).map(|_| sigma * rng.normal()).collect()
}

/// 다각형 grain + 줄무늬 + 잡음.
fn polygon_scene(
    seed: u64,
    w: usize,
    h: usize,
    cell: usize,
    stripes: usize,
    placement: Placement,
    sigma: f64,
) -> Scene {
    let mut rng = Rng(seed);
    let (label, grains) = voronoi_labels(&mut rng, w, h, cell);
    let level = (0..grains).map(|_| 70.0 + 120.0 * rng.unit()).collect();
    let stripe = stripe_field(&mut rng, w, h, stripes, placement);
    let noise = noise_field(&mut rng, w * h, sigma);
    Scene {
        w,
        h,
        label,
        level,
        stripe,
        noise,
    }
}

/// 세로로 영상 높이 전체에 걸친 경계를 가진 640x400 장면. 경계 x 좌표는 행마다 `slope * y`만큼 기운다.
fn slab_scene(
    seed: u64,
    levels: &[f64],
    slope: f64,
    stripes: usize,
    placement: Placement,
    sigma: f64,
) -> Scene {
    let (w, h) = (640usize, 400usize);
    let mut rng = Rng(seed);
    let slab = w as f64 / levels.len() as f64;
    let mut label = vec![0u32; w * h];
    for y in 0..h {
        for x in 0..w {
            let shifted = x as f64 - slope * (y as f64 - h as f64 / 2.0);
            label[y * w + x] =
                ((shifted / slab).floor().max(0.0) as usize).min(levels.len() - 1) as u32;
        }
    }
    let stripe = stripe_field(&mut rng, w, h, stripes, placement);
    let noise = noise_field(&mut rng, w * h, sigma);
    Scene {
        w,
        h,
        label,
        level: levels.to_vec(),
        stripe,
        noise,
    }
}

/// mask 안에서 두 영상의 RMS 차이(DN).
fn rms_diff(img: &Gray8, other: &Gray8, mask: Option<&Mask>) -> f64 {
    let (mut sum, mut n) = (0.0, 0usize);
    for i in 0..img.data.len() {
        if mask.is_none_or(|m| m.data[i] != 0) {
            sum += (f64::from(img.data[i]) - f64::from(other.data[i])).powi(2);
            n += 1;
        }
    }
    (sum / n.max(1) as f64).sqrt()
}

/// 경계 대비: 번호가 다른 이웃 화소 쌍에서 `부호 맞춘 밝기 차의 합 / 참 밝기 차의 합`. 그런 쌍이 없으면 `None`.
/// `step`은 쌍을 잡는 방향(가로 쌍이면 (1, 0)), `reach`는 경계에서 떨어진 거리(0이면 경계에 붙은 두 화소)다.
/// 떨어진 화소가 같은 grain 안에 있을 때만 센다.
fn boundary_contrast(
    scene: &Scene,
    img: &Gray8,
    mask: Option<&Mask>,
    step: (usize, usize),
    reach: usize,
) -> Option<f64> {
    let (w, h) = (scene.w, scene.h);
    let (mut num, mut den) = (0.0, 0.0);
    for y in reach * step.1..h - (reach + 1) * step.1 {
        for x in reach * step.0..w - (reach + 1) * step.0 {
            let a = y * w + x;
            let b = (y + step.1) * w + x + step.0;
            if scene.label[a] == scene.label[b] {
                continue;
            }
            let far_a = (y - reach * step.1) * w + x - reach * step.0;
            let far_b = (y + (reach + 1) * step.1) * w + x + (reach + 1) * step.0;
            if scene.label[far_a] != scene.label[a] || scene.label[far_b] != scene.label[b] {
                continue;
            }
            if mask.is_some_and(|m| m.data[far_a] == 0 || m.data[far_b] == 0) {
                continue;
            }
            let truth = scene.truth(b) - scene.truth(a);
            num += truth.signum() * (f64::from(img.data[far_b]) - f64::from(img.data[far_a]));
            den += truth.abs();
        }
    }
    (den > 0.0).then(|| num / den)
}

/// 한 방법의 측정값. 보존율은 그런 경계가 없으면 1로 둔다.
struct Measured {
    /// 제거 전·후의 줄무늬 잔류 RMS(DN).
    before: f64,
    after: f64,
    /// 세로 경계(가로로 이웃한 쌍) 대비 보존율: 바로 옆, 3 px 밖.
    vertical_near: f64,
    vertical_far: f64,
    /// 가로 경계(세로로 이웃한 쌍) 대비 보존율: 바로 옆.
    horizontal_near: f64,
}

impl Measured {
    /// 줄무늬 잔류량(제거 전 RMS에 대한 비율).
    fn residual_ratio(&self) -> f64 {
        self.after / self.before
    }
}

fn percent(v: Option<f64>) -> String {
    v.map_or_else(|| "해당 없음".to_string(), |v| format!("{:.1}%", 100.0 * v))
}

fn measure(scene: &Scene, mask: Option<&Mask>, method: DestripeMethod, label: &str) -> Measured {
    let params = DestripeParams {
        method,
        ..DestripeParams::default()
    };
    let input = scene.striped();
    let clean = scene.clean();
    let out = reduce_vertical_stripes(&input, mask, &params).expect("줄무늬 줄이기 실패");
    let before = rms_diff(&input, &clean, mask);
    let after = rms_diff(&out, &clean, mask);
    // 보존율은 줄무늬 없는 영상에서 잰 대비를 1로 본다(잡음 때문에 참값과 조금 다르다).
    let ratio = |step: (usize, usize), reach: usize| {
        let reference = boundary_contrast(scene, &clean, mask, step, reach)?;
        Some(boundary_contrast(scene, &out, mask, step, reach)? / reference)
    };
    let (vn, vf, hn) = (ratio((1, 0), 0), ratio((1, 0), 3), ratio((0, 1), 0));
    let residual = if before > 0.0 {
        format!(" (잔류 {:.0}%)", 100.0 * after / before)
    } else {
        String::new()
    };
    println!(
        "{label} [{method:?}]: 줄무늬 없는 영상과의 RMS 차 {before:.2} -> {after:.2} DN{residual}, 세로 경계 대비 보존 바로 옆 {} / 3px 밖 {}, 가로 경계 대비 보존 {}",
        percent(vn),
        percent(vf),
        percent(hn)
    );
    Measured {
        before,
        after,
        vertical_near: vn.unwrap_or(1.0),
        vertical_far: vf.unwrap_or(1.0),
        horizontal_near: hn.unwrap_or(1.0),
    }
}

/// 줄무늬가 서로 13열 넘게 떨어진 배치(가로 창 25열 안에서 줄무늬가 과반이 되지 않는다).
const APART: Placement = Placement::Apart {
    gap: 13,
    keep_out: &[],
};

#[test]
fn polygon_grains_with_stripes() {
    // 640x400, grain 한 변 약 70 px, 서로 떨어진 줄무늬 16개.
    for (label, sigma) in [
        ("다각형 grain + 줄무늬 16개, 잡음 6 DN", 6.0),
        ("다각형 grain + 줄무늬 16개, 잡음 2 DN", 2.0),
    ] {
        let scene = polygon_scene(20261127, 640, 400, 70, 16, APART, sigma);
        let median = measure(&scene, None, DestripeMethod::Median, label);
        let mean = measure(&scene, None, DestripeMethod::BoxMean, label);
        // 중앙값 방식: 줄무늬를 3분의 1 아래로 줄이고 경계 대비는 거의 그대로 둔다.
        assert!(
            median.residual_ratio() < 0.3,
            "{label}: 잔류 {:.3}",
            median.residual_ratio()
        );
        assert!(
            (0.97..1.03).contains(&median.vertical_near),
            "{label}: 세로 경계 {:.3}",
            median.vertical_near
        );
        assert!(
            (0.96..1.03).contains(&median.vertical_far),
            "{label}: 세로 경계(3px) {:.3}",
            median.vertical_far
        );
        assert!(
            (0.98..1.02).contains(&median.horizontal_near),
            "{label}: 가로 경계 {:.3}",
            median.horizontal_near
        );
        // 박스 평균 방식은 중앙값 방식보다 줄무늬를 많이 남긴다.
        assert!(median.residual_ratio() < mean.residual_ratio(), "{label}");
    }
}

#[test]
fn stripe_free_image_is_barely_changed() {
    // 줄무늬가 없는 영상에 걸었을 때 생기는 변화(부작용).
    let scene = polygon_scene(20261127, 640, 400, 70, 0, APART, 6.0);
    let median = measure(
        &scene,
        None,
        DestripeMethod::Median,
        "다각형 grain, 줄무늬 없음",
    );
    let mean = measure(
        &scene,
        None,
        DestripeMethod::BoxMean,
        "다각형 grain, 줄무늬 없음",
    );
    assert!(
        median.after < 0.9,
        "중앙값 방식이 바꾼 양 {:.2} DN",
        median.after
    );
    assert!(
        (0.98..1.02).contains(&median.vertical_near),
        "세로 경계 {:.3}",
        median.vertical_near
    );
    assert!(median.after < mean.after);
}

#[test]
fn crowded_stripes_are_the_known_limit() {
    // 줄무늬가 겹치거나 붙어 가로 창의 절반 넘게 차지하면 덜 지워진다.
    for (label, count) in [
        ("다각형 grain + 아무 데나 놓은 줄무늬 16개", 16),
        ("다각형 grain + 아무 데나 놓은 줄무늬 60개", 60),
    ] {
        let scene = polygon_scene(20261127, 640, 400, 70, count, Placement::Anywhere, 6.0);
        let median = measure(&scene, None, DestripeMethod::Median, label);
        let mean = measure(&scene, None, DestripeMethod::BoxMean, label);
        // 그래도 제거 전보다는 줄고, 경계 대비는 지킨다.
        assert!(
            median.residual_ratio() < 0.75,
            "{label}: 잔류 {:.3}",
            median.residual_ratio()
        );
        assert!(
            (0.95..1.05).contains(&median.vertical_near),
            "{label}: 세로 경계 {:.3}",
            median.vertical_near
        );
        assert!(mean.residual_ratio() < 1.0, "{label}");
    }
}

#[test]
fn full_height_vertical_boundaries() {
    // pad 높이 전체에 걸친 곧은 세로 경계 3개(밝기 90 | 150 | 110 | 170). 세로로 긴 것을 고르는 필터라서
    // 부작용이 가장 크게 드러날 수 있는 경우다. 줄무늬는 경계에서 13열 넘게 떨어뜨린다.
    let levels = [90.0, 150.0, 110.0, 170.0];
    let apart = Placement::Apart {
        gap: 13,
        keep_out: &[159, 160, 319, 320, 479, 480],
    };
    for (label, stripes) in [
        ("높이 전체의 곧은 세로 경계, 줄무늬 없음", 0),
        ("높이 전체의 곧은 세로 경계 + 줄무늬 12개", 12),
    ] {
        let scene = slab_scene(77, &levels, 0.0, stripes, apart, 6.0);
        let median = measure(&scene, None, DestripeMethod::Median, label);
        let mean = measure(&scene, None, DestripeMethod::BoxMean, label);
        // 중앙값 방식은 곧은 세로 경계의 대비를 거의 그대로 둔다.
        assert!(
            (0.9..1.03).contains(&median.vertical_near),
            "{label}: 바로 옆 {:.3}",
            median.vertical_near
        );
        assert!(
            (0.97..1.03).contains(&median.vertical_far),
            "{label}: 3px 밖 {:.3}",
            median.vertical_far
        );
        if stripes > 0 {
            assert!(
                median.residual_ratio() < 0.3,
                "{label}: 잔류 {:.3}",
                median.residual_ratio()
            );
        } else {
            assert!(
                median.after < 0.9,
                "{label}: 바꾼 양 {:.2} DN",
                median.after
            );
        }
        // 박스 평균 방식은 경계를 창 폭만큼 뭉갠다(알려진 부작용).
        assert!(
            mean.vertical_near < 0.5,
            "{label}: 박스 평균 바로 옆 {:.3}",
            mean.vertical_near
        );
    }
    // 밝기 차가 작은 경계(100 | 112 | 104 | 118). 깎이는 양(DN)은 잡음 크기를 따르므로 비율로는 더 크게 줄어든다.
    for (label, sigma) in [
        (
            "높이 전체의 곧은 세로 경계(밝기 차 8~14 DN), 잡음 6 DN",
            6.0,
        ),
        (
            "높이 전체의 곧은 세로 경계(밝기 차 8~14 DN), 잡음 2 DN",
            2.0,
        ),
    ] {
        let scene = slab_scene(77, &[100.0, 112.0, 104.0, 118.0], 0.0, 0, apart, sigma);
        let median = measure(&scene, None, DestripeMethod::Median, label);
        let mean = measure(&scene, None, DestripeMethod::BoxMean, label);
        assert!(
            (0.65..1.03).contains(&median.vertical_near),
            "{label}: 바로 옆 {:.3}",
            median.vertical_near
        );
        assert!(
            (0.9..1.03).contains(&median.vertical_far),
            "{label}: 3px 밖 {:.3}",
            median.vertical_far
        );
        assert!(
            mean.vertical_near < 0.5,
            "{label}: 박스 평균 바로 옆 {:.3}",
            mean.vertical_near
        );
    }
}

#[test]
fn stripe_touching_a_straight_boundary_is_the_known_limit() {
    // 곧은 세로 경계(90 | 150) 왼쪽에 3열 띄우고 놓은 폭 8, +20 DN 줄무늬: 밝기가 두 grain 사이라 덜 지워진다.
    // 같은 줄무늬를 경계에서 40열 떨어뜨리면 지워진다.
    let (w, h) = (320usize, 400usize);
    let mut rng = Rng(11);
    let noise = noise_field(&mut rng, w * h, 6.0);
    let residual = |left: usize| -> f64 {
        let label: Vec<u32> = (0..w * h).map(|i| u32::from(i % w >= 160)).collect();
        let mut stripe = vec![0.0; w * h];
        for y in 0..h {
            for x in left..left + 8 {
                stripe[y * w + x] = 20.0;
            }
        }
        let scene = Scene {
            w,
            h,
            label,
            level: vec![90.0, 150.0],
            stripe,
            noise: noise.clone(),
        };
        measure(
            &scene,
            None,
            DestripeMethod::Median,
            &format!("경계(x=160) 왼쪽 {}열 떨어진 줄무늬", 160 - (left + 8)),
        )
        .residual_ratio()
    };
    let (near, far) = (residual(149), residual(112));
    assert!(far < 0.3, "떨어진 줄무늬 잔류 {far:.3}");
    assert!(near > 0.5, "붙은 줄무늬 잔류 {near:.3}");
}

#[test]
fn slanted_long_boundaries() {
    // 세로에서 약 3도(100행에 5 px) 기운 긴 경계. 줄무늬는 경계 가까이 놓이거나 경계를 가로지를 수 있다.
    let levels = [90.0, 150.0, 110.0, 170.0];
    for (label, stripes) in [
        ("3도 기운 긴 경계, 줄무늬 없음", 0),
        ("3도 기운 긴 경계 + 줄무늬 12개", 12),
    ] {
        let scene = slab_scene(78, &levels, 0.05, stripes, APART, 6.0);
        let median = measure(&scene, None, DestripeMethod::Median, label);
        let mean = measure(&scene, None, DestripeMethod::BoxMean, label);
        if stripes > 0 {
            // 경계 가까이 놓인 줄무늬는 덜 지워진다(알려진 한계). 그래도 제거 전보다 줄어야 한다.
            assert!(
                median.residual_ratio() < 0.65,
                "{label}: 잔류 {:.3}",
                median.residual_ratio()
            );
            assert!(
                (0.93..1.03).contains(&median.vertical_near),
                "{label}: 바로 옆 {:.3}",
                median.vertical_near
            );
            assert!(
                (0.88..1.03).contains(&median.vertical_far),
                "{label}: 3px 밖 {:.3}",
                median.vertical_far
            );
        } else {
            assert!(
                median.after < 0.9,
                "{label}: 바꾼 양 {:.2} DN",
                median.after
            );
            assert!(
                (0.95..1.03).contains(&median.vertical_near),
                "{label}: 바로 옆 {:.3}",
                median.vertical_near
            );
            assert!(
                (0.97..1.03).contains(&median.vertical_far),
                "{label}: 3px 밖 {:.3}",
                median.vertical_far
            );
        }
        assert!(mean.vertical_far < median.vertical_far, "{label}");
    }
}

#[test]
fn thin_vertical_bands_are_the_known_limit() {
    // 폭 6 px의 세로 띠(얇은 쌍정을 흉내 낸 것, 대비 +40). 길면 줄무늬와 구분할 수 없고, 짧으면 남는다.
    let (w, h) = (300usize, 400usize);
    let mut rng = Rng(5);
    let noise = noise_field(&mut rng, w * h, 6.0);
    let build = |from: usize, to: usize| -> (Gray8, Vec<usize>) {
        let mut data = Vec::with_capacity(w * h);
        let mut inside = Vec::new();
        for y in 0..h {
            for x in 0..w {
                let band = (147..153).contains(&x) && (from..to).contains(&y);
                if band {
                    inside.push(y * w + x);
                }
                let v = 110.0 + if band { 40.0 } else { 0.0 } + noise[y * w + x];
                data.push(v.round().clamp(0.0, 255.0) as u8);
            }
        }
        (Gray8 { w, h, data }, inside)
    };
    let band_contrast = |img: &Gray8, inside: &[usize]| -> f64 {
        let band: f64 =
            inside.iter().map(|&i| f64::from(img.data[i])).sum::<f64>() / inside.len() as f64;
        // 띠에서 20 px 떨어진 같은 행의 바탕과 비교한다.
        let base: f64 = inside
            .iter()
            .map(|&i| f64::from(img.data[i + 20]))
            .sum::<f64>()
            / inside.len() as f64;
        band - base
    };
    for method in [DestripeMethod::Median, DestripeMethod::BoxMean] {
        let p = DestripeParams {
            method,
            ..DestripeParams::default()
        };
        let mut left = Vec::new();
        // 띠가 없는 행(띠의 위아래)에서 띠와 같은 열이 평균 몇 DN 바뀌었는지.
        let mut halo = Vec::new();
        // 길이 400행(높이 전체), 200행, 100행, 50행. 문턱은 128행이다.
        for (from, to) in [(0, 400), (100, 300), (150, 250), (175, 225)] {
            let (img, px) = build(from, to);
            let out = reduce_vertical_stripes(&img, None, &p).unwrap();
            left.push(band_contrast(&out, &px) / band_contrast(&img, &px));
            let (mut sum, mut n) = (0.0, 0usize);
            for y in (0..from).chain(to..h) {
                for x in 147..153 {
                    sum += f64::from(out.data[y * w + x]) - f64::from(img.data[y * w + x]);
                    n += 1;
                }
            }
            halo.push(if n > 0 { sum / n as f64 } else { 0.0 });
        }
        println!(
            "폭 6 px 세로 띠(+40 DN) [{method:?}]: 남은 대비 = 길이 400행 {:.1}%, 200행 {:.1}%, 100행 {:.1}%, 50행 {:.1}%",
            100.0 * left[0],
            100.0 * left[1],
            100.0 * left[2],
            100.0 * left[3]
        );
        println!(
            "폭 6 px 세로 띠(+40 DN) [{method:?}]: 띠 위아래 같은 열의 평균 변화 = 길이 200행 {:+.2} DN, 100행 {:+.2} DN, 50행 {:+.2} DN",
            halo[1], halo[2], halo[3]
        );
        if method == DestripeMethod::Median {
            // 문턱(128행)보다 긴 띠는 거의 다 지워지고, 짧은 띠는 거의 그대로 남는다.
            assert!(left[0].abs() < 0.1, "길이 400행 띠 {:.3}", left[0]);
            assert!(left[1].abs() < 0.15, "길이 200행 띠 {:.3}", left[1]);
            assert!(left[2] > 0.88, "길이 100행 띠 {:.3}", left[2]);
            assert!(left[3] > 0.9, "길이 50행 띠 {:.3}", left[3]);
            // 짧은 띠의 위아래 같은 열에 생기는 가짜 변화는 평균 3 DN을 넘지 않는다.
            assert!(
                halo[2].abs() < 3.0,
                "길이 100행 띠 위아래 {:.2} DN",
                halo[2]
            );
            assert!(halo[3].abs() < 3.0, "길이 50행 띠 위아래 {:.2} DN", halo[3]);
        }
    }
}

#[test]
fn pad_mask_keeps_the_outside_untouched() {
    // 가운데 pad(다각형 grain) + 바깥 절연막(어둡고 평평함). 줄무늬는 pad와 절연막을 모두 지난다.
    let (w, h) = (640usize, 400usize);
    let mut scene = polygon_scene(4242, w, h, 70, 16, APART, 6.0);
    let mut mask = Mask {
        w,
        h,
        data: vec![0; w * h],
    };
    let outside = scene.level.len() as u32;
    scene.level.push(45.0);
    for y in 0..h {
        for x in 0..w {
            // 옆벽이 살짝 기운 사다리꼴 pad: 위쪽이 넓다.
            let inset = 60 + (y.saturating_sub(40)) / 20;
            let in_pad = (40..360).contains(&y) && x >= inset && x < w - inset;
            if in_pad {
                mask.data[y * w + x] = 1;
            } else {
                scene.label[y * w + x] = outside;
            }
        }
    }
    let input = scene.striped();
    let clean = scene.clean();
    for method in [DestripeMethod::Median, DestripeMethod::BoxMean] {
        let p = DestripeParams {
            method,
            ..DestripeParams::default()
        };
        let out = reduce_vertical_stripes(&input, Some(&mask), &p).unwrap();
        let changed_outside = (0..w * h)
            .filter(|&i| mask.data[i] == 0 && out.data[i] != input.data[i])
            .count();
        assert_eq!(
            changed_outside, 0,
            "{method:?}: mask 밖 화소가 바뀌었습니다"
        );
        // mask 없이 돌리면 pad 밖 절연막과 pad 옆벽이 추정에 섞인다.
        let unmasked = reduce_vertical_stripes(&input, None, &p).unwrap();
        println!(
            "pad 안 줄무늬 잔류 RMS [{method:?}]: mask 사용 {:.2} DN, mask 없음 {:.2} DN (제거 전 {:.2} DN)",
            rms_diff(&out, &clean, Some(&mask)),
            rms_diff(&unmasked, &clean, Some(&mask)),
            rms_diff(&input, &clean, Some(&mask))
        );
    }
    let median = measure(
        &scene,
        Some(&mask),
        DestripeMethod::Median,
        "pad mask 안(높이 320행)",
    );
    let mean = measure(
        &scene,
        Some(&mask),
        DestripeMethod::BoxMean,
        "pad mask 안(높이 320행)",
    );
    assert!(
        median.residual_ratio() < 0.35,
        "잔류 {:.3}",
        median.residual_ratio()
    );
    assert!(
        (0.97..1.03).contains(&median.vertical_near),
        "세로 경계 {:.3}",
        median.vertical_near
    );
    assert!(median.residual_ratio() < mean.residual_ratio());
}

#[test]
fn result_is_reproducible() {
    let scene = polygon_scene(99, 320, 240, 60, 8, APART, 6.0);
    let input = scene.striped();
    for method in [DestripeMethod::Median, DestripeMethod::BoxMean] {
        let p = DestripeParams {
            method,
            ..DestripeParams::default()
        };
        let first = reduce_vertical_stripes(&input, None, &p).unwrap();
        for _ in 0..2 {
            assert_eq!(reduce_vertical_stripes(&input, None, &p).unwrap(), first);
        }
    }
}
