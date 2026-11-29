//! 7단계: grain 무늬(모든 방향의 경계)와 한 방향 줄무늬를 가른다.

use super::*;

/// 값들을 창(반지름 `r`, 영상 밖은 세지 않는다) 안의 합으로 바꾼다. `tmp`는 같은 길이의 작업 버퍼다.
pub(super) fn box_sum(
    buf: &mut [f32],
    tmp: &mut [f32],
    acc: &mut [f64],
    (w, h): (usize, usize),
    r: usize,
) {
    // 가로: 행마다 굴러가는 합.
    for y in 0..h {
        let row = &buf[y * w..(y + 1) * w];
        let mut acc: f64 = row[..=r.min(w - 1)].iter().map(|&v| f64::from(v)).sum();
        for x in 0..w {
            tmp[y * w + x] = acc as f32;
            if x + r + 1 < w {
                acc += f64::from(row[x + r + 1]);
            }
            if x >= r {
                acc -= f64::from(row[x - r]);
            }
        }
    }
    // 세로: 열마다의 합을 한 행씩 옮겨 가며 고친다.
    acc.fill(0.0);
    for y in 0..=r.min(h - 1) {
        for (a, &v) in acc.iter_mut().zip(&tmp[y * w..(y + 1) * w]) {
            *a += f64::from(v);
        }
    }
    for y in 0..h {
        for (x, &a) in acc.iter().enumerate() {
            buf[y * w + x] = a as f32;
        }
        if y + r + 1 < h {
            for (a, &v) in acc.iter_mut().zip(&tmp[(y + r + 1) * w..(y + r + 2) * w]) {
                *a += f64::from(v);
            }
        }
        if y >= r {
            for (a, &v) in acc.iter_mut().zip(&tmp[(y - r) * w..(y - r + 1) * w]) {
                *a -= f64::from(v);
            }
        }
    }
}

/// grain 무늬가 있는 화소: 둘레(반지름 `TEXTURE_R`)의 밝기 경계가 여러 방향으로 고루 나 있는 곳.
///
/// Cu grain은 조각마다 밝기가 다르고 조각의 경계가 모든 방향으로 나 있다. 밀링 커튼 줄무늬는 빔 방향 한쪽으로만
/// 이어지고, 층의 경계는 가로 한 방향뿐이며, 고른 재질에는 경계가 없다. 그래서 창 안의 밝기 기울기를 모아
/// (structure tensor) 가장 약한 방향의 에너지를 본다. 줄무늬·층 경계·고른 곳에서는 그 값이 잡음뿐이고,
/// grain 무늬에서는 가장 강한 방향과 비슷하다.
///
/// - 무늬가 있다: 가장 약한 방향의 에너지가 그 자리 밝기의 잡음 에너지의 `factor`² 배를 넘는다.
/// - 방향이 고루 퍼졌다: 잡음을 뺀 에너지에서 가장 약한 방향이 가장 강한 방향의 `ISO_RATIO` 이상이다.
pub(super) fn grain_texture(f: &Field, factor: f64, r: usize) -> Option<Mask> {
    let (w, h) = (f.w, f.h);
    let n = w * h;
    let curve = NoiseCurve::measure(f)?;
    // 밝기(DN)마다, 잡음만 있을 때 `NOISE_LAG` 떨어진 두 화소의 차이의 제곱 평균(2 x 시그마²).
    let floor: Vec<f32> = (0..256)
        .map(|v| {
            let s = curve.sigma(f64::from(v));
            (2.0 * s * s) as f32
        })
        .collect();
    let (mut xx, mut yy, mut xy, mut nf) = (
        try_vec(n, 0f32)?,
        try_vec(n, 0f32)?,
        try_vec(n, 0f32)?,
        try_vec(n, 0f32)?,
    );
    let half = NOISE_LAG / 2;
    let at = |x: usize, y: usize| f32::from(f.t[y * w + x]) / 16.0;
    for y in 0..h {
        for x in 0..w {
            let gx = at((x + half).min(w - 1), y) - at(x.saturating_sub(half), y);
            let gy = at(x, (y + half).min(h - 1)) - at(x, y.saturating_sub(half));
            let i = y * w + x;
            xx[i] = gx * gx;
            yy[i] = gy * gy;
            xy[i] = gx * gy;
            nf[i] = floor[usize::from(f.t[i] / 16).min(255)];
        }
    }
    let mut tmp = try_vec(n, 0f32)?;
    let mut acc = try_vec(w, 0f64)?;
    for buf in [&mut xx, &mut yy, &mut xy, &mut nf] {
        box_sum(buf, &mut tmp, &mut acc, (w, h), r);
    }
    drop((tmp, acc));
    let data = (0..n)
        .map(|i| {
            let (a, b, c, noise) = (
                f64::from(xx[i]),
                f64::from(yy[i]),
                f64::from(xy[i]),
                f64::from(nf[i]),
            );
            let mid = (a + b) / 2.0;
            let d = (((a - b) / 2.0).powi(2) + c * c).sqrt();
            let (weak, strong) = (mid - d, mid + d);
            u8::from(weak > factor * factor * noise && weak - noise >= ISO_RATIO * (strong - noise))
        })
        .collect();
    Some(Mask { w, h, data })
}
