//! 통합 테스트가 함께 쓰는 도우미.
#![allow(dead_code)]

use pg_synth::{LinePx, SynthSpec, Truth};

/// 기본 설정에서 몇 군데만 고친 설정을 만든다.
pub fn spec_with(f: impl FnOnce(&mut SynthSpec)) -> SynthSpec {
    let mut s = SynthSpec::default();
    f(&mut s);
    s
}

/// 잡음·흐림·얼룩·커튼·밝기 기울기·줄 잡음과, Cu 안을 바꾸는 그리기 효과(pore, 재질 경계 흐림,
/// Cu-Cu 접합면 선)를 모두 끈다(그림과 답을 화소 단위로 견줄 때 쓴다).
pub fn quiet(s: &mut SynthSpec) {
    s.pores.density_per_um2 = 0.0;
    s.edges.transition_sigma_px = 0.0;
    s.bond.cu_line_dn = 0.0;
    s.degrade.noise_floor_dn = 0.0;
    s.degrade.blur_vary = 0.0;
    s.degrade.blur_sigma_px = 0.0;
    s.degrade.noise_sigma_dn = 0.0;
    s.degrade.noise_signal_ratio = 0.0;
    s.degrade.curtain_count = 0;
    s.degrade.curtain_strength_dn = 0.0;
    s.degrade.gradient_x_dn = 0.0;
    s.degrade.gradient_y_dn = 0.0;
    s.tone.mottle_dn = 0.0;
    s.protective.texture_dn = 0.0;
    s.tone.blotch_dn = 0.0;
    s.tone.tilt_dn = 0.0;
    s.degrade.line_noise_dn = 0.0;
    s.degrade.thin_curtain_count = 0;
    s.degrade.thin_curtain_strength_dn = 0.0;
}

/// 다각형(화소 가장자리 좌표계)을 화소 중심 기준으로 채운 마스크(짝-홀 규칙).
pub fn fill_polygon(poly: &[(f64, f64)], w: usize, h: usize) -> Vec<u8> {
    let mut out = vec![0u8; w * h];
    let n = poly.len();
    for y in 0..h {
        let py = y as f64 + 0.5;
        for x in 0..w {
            let px = x as f64 + 0.5;
            let mut inside = false;
            for k in 0..n {
                let a = poly[k];
                let b = poly[(k + 1) % n];
                if (a.1 > py) != (b.1 > py) {
                    let xc = a.0 + (b.0 - a.0) * (py - a.1) / (b.1 - a.1);
                    if px < xc {
                        inside = !inside;
                    }
                }
            }
            out[y * w + x] = inside as u8;
        }
    }
    out
}

/// 점에서 다각형의 가장 가까운 변까지의 거리.
pub fn distance_to_polygon(poly: &[(f64, f64)], px: f64, py: f64) -> f64 {
    let n = poly.len();
    let mut best = f64::INFINITY;
    for k in 0..n {
        let a = poly[k];
        let b = poly[(k + 1) % n];
        let (ex, ey) = (b.0 - a.0, b.1 - a.1);
        let len2 = ex * ex + ey * ey;
        let t = if len2 > 0.0 {
            (((px - a.0) * ex + (py - a.1) * ey) / len2).clamp(0.0, 1.0)
        } else {
            0.0
        };
        let (dx, dy) = (px - (a.0 + t * ex), py - (a.1 + t * ey));
        best = best.min((dx * dx + dy * dy).sqrt());
    }
    best
}

/// 마스크와 "다각형을 화소 중심 기준으로 채운 것"을 견준다.
/// `(다른 화소 수, 그 가운데 화소 중심이 다각형의 변에서 1e-6화소보다 멀리 떨어진 것의 수)`를 돌려준다.
/// 화소 중심이 변 위에 정확히 놓이면 어느 쪽으로 쳐도 맞으므로 그런 화소는 뒤의 수에서 뺀다.
pub fn mask_vs_polygon(mask: &[u8], poly: &[(f64, f64)], w: usize, h: usize) -> (usize, usize) {
    let filled = fill_polygon(poly, w, h);
    let mut total = 0;
    let mut real = 0;
    for y in 0..h {
        for x in 0..w {
            let i = y * w + x;
            if mask[i] == filled[i] {
                continue;
            }
            total += 1;
            if distance_to_polygon(poly, x as f64 + 0.5, y as f64 + 0.5) > 1e-6 {
                real += 1;
            }
        }
    }
    (total, real)
}

/// 열 `x`에서 직선 바로 위 화소의 행과 바로 아래 화소의 행(화소 중심 기준).
pub fn rows_about_line(line: &LinePx, x: usize) -> (i64, i64) {
    let y = line.y_at(x as f64 + 0.5);
    // 중심이 y보다 위인 마지막 행: r + 0.5 < y.
    let upper = (y - 0.5).ceil() as i64 - 1;
    (upper, upper + 1)
}

/// 열 `x`에서 높이 `y`(화소 가장자리 좌표) 바로 위 화소의 행과 바로 아래 화소의 행(화소 중심 기준).
pub fn rows_about_y(y: f64) -> (i64, i64) {
    let upper = (y - 0.5).ceil() as i64 - 1;
    (upper, upper + 1)
}

/// 답의 번호 지도에서 직접 잰 BIF: 실제 접합면(물결이 있으면 `bond_interface_px`) 위아래가 모두
/// Cu인 열 가운데 위아래 번호가 같은 열의 비율. `(BIF, 위아래가 모두 Cu인 열 수)`를 돌려준다.
pub fn measured_bif(truth: &Truth) -> (f64, usize) {
    let line = truth.bond_line.expect("접합 쌍이어야 한다");
    let iface = truth.bond_interface_px.as_ref().expect("실제 접합면");
    let (w, h) = (truth.width, truth.scan_height as i64);
    let mut both = 0usize;
    let mut same = 0usize;
    for x in 0..w {
        let (ru, rl) = if iface[x] == line.y_at(x as f64 + 0.5) {
            rows_about_line(&line, x)
        } else {
            rows_about_y(iface[x])
        };
        if ru < 0 || rl >= h {
            continue;
        }
        let a = truth.labels.data[ru as usize * w + x];
        let b = truth.labels.data[rl as usize * w + x];
        if a != 0 && b != 0 {
            both += 1;
            if a == b {
                same += 1;
            }
        }
    }
    (
        if both > 0 {
            same as f64 / both as f64
        } else {
            0.0
        },
        both,
    )
}

/// 번호마다 4-이웃으로 이어진 한 덩어리인지 본다. 두 덩어리로 나뉜 번호가 있으면 그 번호를 돌려준다.
pub fn first_split_label(labels: &[u32], w: usize, h: usize, count: usize) -> Option<u32> {
    let mut seen = vec![false; w * h];
    let mut started = vec![false; count + 1];
    let mut stack = Vec::new();
    for start in 0..w * h {
        let l = labels[start];
        if l == 0 || seen[start] {
            continue;
        }
        if started[l as usize] {
            return Some(l);
        }
        started[l as usize] = true;
        seen[start] = true;
        stack.push(start);
        while let Some(i) = stack.pop() {
            let (x, y) = (i % w, i / w);
            let mut near = [usize::MAX; 4];
            if x > 0 {
                near[0] = i - 1;
            }
            if x + 1 < w {
                near[1] = i + 1;
            }
            if y > 0 {
                near[2] = i - w;
            }
            if y + 1 < h {
                near[3] = i + w;
            }
            for j in near {
                if j != usize::MAX && labels[j] == l && !seen[j] {
                    seen[j] = true;
                    stack.push(j);
                }
            }
        }
    }
    None
}

/// 영상 한 구역의 평균과 표준편차.
pub fn region_stats(
    data: &[u8],
    w: usize,
    x0: usize,
    y0: usize,
    x1: usize,
    y1: usize,
) -> (f64, f64) {
    let mut n = 0.0;
    let mut s1 = 0.0;
    let mut s2 = 0.0;
    for y in y0..y1 {
        for x in x0..x1 {
            let v = data[y * w + x] as f64;
            n += 1.0;
            s1 += v;
            s2 += v * v;
        }
    }
    let mean = s1 / n;
    (mean, (s2 / n - mean * mean).max(0.0).sqrt())
}

/// FNV-1a 64비트 해시(바이트 단위).
pub fn fnv1a(bytes: impl IntoIterator<Item = u8>) -> u64 {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for b in bytes {
        h ^= b as u64;
        h = h.wrapping_mul(0x0000_0100_0000_01b3);
    }
    h
}
