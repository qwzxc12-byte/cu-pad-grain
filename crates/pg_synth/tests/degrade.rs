//! 화질 저하(잡음·커튼·흐림·밝기 기울기)와 데이터 바가 설정대로 들어가는지 본다.

mod common;

use common::{quiet, spec_with};
use pg_synth::{Case, Layout, SynthImage, SynthSpec, generate, material};

/// 화질 저하가 없는 기준 설정.
fn base(seed: u64) -> SynthSpec {
    spec_with(|s| {
        s.seed = seed;
        quiet(s);
    })
}

/// 절연막이면서 기준 영상의 밝기가 절연막 바탕 밝기 그대로인 화소(평탄 영역)의 표시.
fn flat_dielectric(clean: &SynthImage, spec: &SynthSpec) -> Vec<bool> {
    let want = spec.dielectric.brightness.round() as u8;
    let t = &clean.truth;
    let (w, h) = (t.width, t.scan_height);
    let mut flat = vec![false; w * h];
    for y in 1..h - 1 {
        for x in 1..w - 1 {
            let i = y * w + x;
            // 둘레 3x3이 모두 같은 절연막 밝기인 곳만 쓴다.
            let mut ok = true;
            for dy in 0..3 {
                for dx in 0..3 {
                    let j = (y + dy - 1) * w + (x + dx - 1);
                    ok &= t.material.data[j] == material::DIELECTRIC && clean.gray8.data[j] == want;
                }
            }
            flat[i] = ok;
        }
    }
    flat
}

/// 표시한 화소에서 `noisy - clean`의 평균과 표준편차, 화소 수.
fn diff_stats(noisy: &SynthImage, clean: &SynthImage, sel: &[bool]) -> (f64, f64, usize) {
    let mut n = 0usize;
    let mut s1 = 0.0;
    let mut s2 = 0.0;
    for (i, &on) in sel.iter().enumerate() {
        if on {
            let d = noisy.gray8.data[i] as f64 - clean.gray8.data[i] as f64;
            n += 1;
            s1 += d;
            s2 += d * d;
        }
    }
    let mean = s1 / n as f64;
    (mean, (s2 / n as f64 - mean * mean).max(0.0).sqrt(), n)
}

#[test]
fn noise_sigma_matches_setting_in_flat_region() {
    let spec0 = base(3);
    let clean = generate(&spec0).expect("생성");
    let flat = flat_dielectric(&clean, &spec0);
    for &sigma in &[2.0, 5.0, 8.0, 16.0] {
        let mut s = spec0.clone();
        s.degrade.noise_sigma_dn = sigma;
        let noisy = generate(&s).expect("생성");
        // 잡음은 답을 바꾸지 않는다.
        assert_eq!(noisy.truth.labels, clean.truth.labels);
        let (mean, sd, n) = diff_stats(&noisy, &clean, &flat);
        assert!(n >= 100_000, "평탄 영역이 {n}화소뿐이다");
        eprintln!("잡음 설정 {sigma}: 잰 값 {sd:.3}, 평균 {mean:.3}, 화소 {n}");
        assert!(
            (sd - sigma).abs() <= 0.15 * sigma,
            "잡음 설정 {sigma}, 평탄 영역에서 잰 값 {sd:.3}"
        );
        assert!(mean.abs() <= 0.05 * sigma + 0.05, "잡음 평균 {mean:.3}");
    }
}

#[test]
fn noise_is_measurable_in_one_fixed_window() {
    // 기준 영상 없이, 잡음 영상의 한 창에서 바로 잰다(분석 쪽에서 쓰는 방법과 같다).
    let mut s = base(4);
    s.degrade.noise_sigma_dn = 6.0;
    let out = generate(&s).expect("생성");
    let t = &out.truth;
    let (w, h) = (t.width, t.scan_height);
    // 영상 왼쪽 아래 구석은 절연막이다.
    let (x0, y0, x1, y1) = (8, h - 128, 136, h - 8);
    for y in y0..y1 {
        for x in x0..x1 {
            assert_eq!(t.material.data[y * w + x], material::DIELECTRIC);
        }
    }
    let (mean, sd) = common::region_stats(&out.gray8.data, w, x0, y0, x1, y1);
    assert!(
        (mean - s.dielectric.brightness).abs() <= 0.5,
        "평균 {mean:.2}"
    );
    assert!((sd - 6.0).abs() <= 0.15 * 6.0, "표준편차 {sd:.3}");
}

#[test]
fn signal_dependent_noise_grows_with_brightness() {
    let mut spec0 = base(5);
    spec0.layout = Layout::Single;
    let clean = generate(&spec0).expect("생성");
    let flat = flat_dielectric(&clean, &spec0);
    let mut s = spec0.clone();
    s.degrade.noise_sigma_dn = 1.0;
    s.degrade.noise_signal_ratio = 0.05;
    let noisy = generate(&s).expect("생성");
    // 절연막(밝기 72): sqrt(1 + (0.05 * 72)^2)
    let v = spec0.dielectric.brightness;
    let want = (1.0 + (0.05 * v) * (0.05 * v)).sqrt();
    let (_, sd, n) = diff_stats(&noisy, &clean, &flat);
    assert!(n >= 50_000);
    assert!(
        (sd - want).abs() <= 0.15 * want,
        "절연막: 기대 {want:.3}, 잰 값 {sd:.3}"
    );
    // 보호층 위의 어두운 영역(밝기 20): sqrt(1 + (0.05 * 20)^2)
    let t = &clean.truth;
    let dark = spec0.protective.above_brightness.round() as u8;
    let above: Vec<bool> = (0..t.width * t.scan_height)
        .map(|i| t.material.data[i] == material::ABOVE && clean.gray8.data[i] == dark)
        .collect();
    let va = spec0.protective.above_brightness;
    let want_dark = (1.0 + (0.05 * va) * (0.05 * va)).sqrt();
    let (_, sd_dark, n_dark) = diff_stats(&noisy, &clean, &above);
    assert!(n_dark >= 20_000, "보호층 위 영역이 {n_dark}화소뿐이다");
    assert!(
        (sd_dark - want_dark).abs() <= 0.15 * want_dark,
        "어두운 영역: 기대 {want_dark:.3}, 잰 값 {sd_dark:.3}"
    );
    assert!(sd > 2.0 * sd_dark);
}

#[test]
fn curtains_show_up_in_column_means() {
    let spec0 = base(6);
    let clean = generate(&spec0).expect("생성");
    assert!(clean.truth.curtains.is_empty());
    let mut s = spec0.clone();
    s.degrade.curtain_count = 6;
    s.degrade.curtain_strength_dn = 14.0;
    s.degrade.curtain_width_px = (6.0, 14.0);
    let out = generate(&s).expect("생성");
    let t = &out.truth;
    assert_eq!(t.curtains.len(), 6);
    assert_eq!(t.labels, clean.truth.labels, "커튼은 답을 바꾸지 않는다");
    let (w, h) = (t.width, t.scan_height);

    // 열마다 (커튼 영상 - 기준 영상)의 평균. 줄무늬가 다 올라온 아래쪽 행에서,
    // 0이나 255로 잘리지 않는 화소만 쓴다.
    let y_from = t
        .curtains
        .iter()
        .map(|c| c.y_start_px + 41.0)
        .fold(0.0f64, f64::max)
        .ceil() as usize;
    assert!(y_from + 100 < h);
    let mut col = vec![0.0f64; w];
    for (x, c) in col.iter_mut().enumerate() {
        let mut n = 0.0;
        let mut sum = 0.0;
        for y in y_from..h {
            let i = y * w + x;
            let v0 = clean.gray8.data[i];
            if (30..=225).contains(&v0) {
                sum += out.gray8.data[i] as f64 - v0 as f64;
                n += 1.0;
            }
        }
        *c = if n > 0.0 { sum / n } else { 0.0 };
    }

    let mut checked = 0;
    for (k, c) in t.curtains.iter().enumerate() {
        assert!(c.x_center_px >= 0.0 && c.x_center_px < w as f64);
        assert!(c.width_px >= 6.0 && c.width_px <= 14.0);
        assert!(c.amplitude_dn.abs() >= 7.0 - 1e-9 && c.amplitude_dn.abs() <= 14.0 + 1e-9);
        // 다른 줄무늬와 겹치면 건너뛴다.
        let alone = t.curtains.iter().enumerate().all(|(j, o)| {
            j == k || (o.x_center_px - c.x_center_px).abs() > 1.5 * (o.width_px + c.width_px)
        });
        if !alone {
            continue;
        }
        let xc = (c.x_center_px.floor() as usize).min(w - 1);
        let got = col[xc];
        // 세로 세기 변화 때문에 평균은 진폭의 0.5~1배다.
        assert!(
            got * c.amplitude_dn > 0.0
                && got.abs() >= 0.42 * c.amplitude_dn.abs()
                && got.abs() <= 1.02 * c.amplitude_dn.abs() + 0.3,
            "줄무늬 {k}: 진폭 {:.2}, 중심 열 평균 차 {got:.2}",
            c.amplitude_dn
        );
        checked += 1;
        // 반치폭만큼 떨어진 곳에서는 뚜렷이 약하다(가우스 모양: 중심의 1/16).
        for side in [-1.0, 1.0] {
            let x = c.x_center_px + side * c.width_px;
            if x >= 1.0 && x < w as f64 - 1.0 {
                let far = col[x.floor() as usize];
                assert!(
                    far.abs() <= 0.25 * got.abs() + 0.3,
                    "줄무늬 {k}: 옆 {far:.2}, 중심 {got:.2}"
                );
            }
        }
    }

    assert!(checked >= 4, "따로 떨어진 줄무늬가 {checked}개뿐이다");

    // 모든 줄무늬에서 멀리 떨어진 열은 기준 영상과 똑같다.
    let mut untouched = 0;
    for x in 0..w {
        let far = t
            .curtains
            .iter()
            .all(|c| (x as f64 + 0.5 - c.x_center_px).abs() > 1.5 * c.width_px + 2.0);
        if far {
            untouched += 1;
            for y in 0..h {
                assert_eq!(out.gray8.data[y * w + x], clean.gray8.data[y * w + x]);
            }
        }
    }
    assert!(untouched > w / 2);

    // 기준 영상 없이도 보인다: 아래쪽 절연막 띠(가로로 고른 영역)의 열 평균이 줄무늬 중심에서 튄다.
    let (y0, y1) = (h - 120, h - 8);
    for y in y0..y1 {
        for x in 0..w {
            assert_eq!(t.material.data[y * w + x], material::DIELECTRIC);
        }
    }
    let band: Vec<f64> = (0..w)
        .map(|x| {
            (y0..y1)
                .map(|y| out.gray8.data[y * w + x] as f64)
                .sum::<f64>()
                / (y1 - y0) as f64
        })
        .collect();
    let mut sorted = band.clone();
    sorted.sort_by(|a, b| a.total_cmp(b));
    let median = sorted[w / 2];
    let strongest = t
        .curtains
        .iter()
        .max_by(|a, b| a.amplitude_dn.abs().total_cmp(&b.amplitude_dn.abs()))
        .expect("줄무늬");
    let xc = (strongest.x_center_px.floor() as usize).min(w - 1);
    assert!(
        (band[xc] - median).abs() >= 0.4 * strongest.amplitude_dn.abs(),
        "열 평균 {:.2}, 중앙값 {median:.2}, 진폭 {:.2}",
        band[xc],
        strongest.amplitude_dn
    );
}

#[test]
fn curtain_settings_off_mean_no_curtains() {
    for (count, strength) in [(0u32, 10.0), (5, 0.0)] {
        let mut s = base(7);
        s.degrade.curtain_count = count;
        s.degrade.curtain_strength_dn = strength;
        let out = generate(&s).expect("생성");
        assert!(out.truth.curtains.is_empty());
        assert_eq!(out.gray8, generate(&base(7)).expect("생성").gray8);
    }
}

#[test]
fn blur_softens_edges_and_keeps_mean() {
    let sharp = generate(&base(8)).expect("생성");
    let mut s = base(8);
    s.degrade.blur_sigma_px = 2.0;
    let soft = generate(&s).expect("생성");
    assert_eq!(soft.truth.labels, sharp.truth.labels);
    let (w, h) = (sharp.truth.width, sharp.truth.scan_height);
    let steepest = |img: &SynthImage| {
        let mut best = 0i32;
        for y in 0..h {
            for x in 0..w - 1 {
                let d = img.gray8.data[y * w + x + 1] as i32 - img.gray8.data[y * w + x] as i32;
                best = best.max(d.abs());
            }
        }
        best
    };
    let mean = |img: &SynthImage| {
        img.gray8.data[..w * h]
            .iter()
            .map(|&v| v as f64)
            .sum::<f64>()
            / (w * h) as f64
    };
    let (a, b) = (steepest(&sharp), steepest(&soft));
    // 표준편차 2화소의 가우스 흐림에서 계단의 가장 가파른 곳은 계단 높이의 약 0.2배다.
    assert!(a >= 100, "흐림 없는 영상의 가장 큰 이웃 차 {a}");
    assert!(
        b as f64 <= 0.3 * 255.0 && b * 2 < a,
        "흐림 뒤 가장 큰 이웃 차 {b} (전 {a})"
    );
    assert!((mean(&sharp) - mean(&soft)).abs() <= 0.2);
}

#[test]
fn gradient_tilts_brightness_as_set() {
    let clean = generate(&base(9)).expect("생성");
    let (w, h) = (clean.truth.width, clean.truth.scan_height);
    for (gx, gy) in [(24.0, 0.0), (0.0, -18.0), (-12.0, 30.0)] {
        let mut s = base(9);
        s.degrade.gradient_x_dn = gx;
        s.degrade.gradient_y_dn = gy;
        let out = generate(&s).expect("생성");
        // 잘리지 않는 화소에서 (기울기 영상 - 기준 영상)을 위치의 1차식으로 견준다.
        let mut worst = 0.0f64;
        let mut n = 0usize;
        for y in 0..h {
            for x in 0..w {
                let i = y * w + x;
                let v0 = clean.gray8.data[i];
                if !(40..=215).contains(&v0) {
                    continue;
                }
                let want = gx * ((x as f64 + 0.5) / w as f64 - 0.5)
                    + gy * ((y as f64 + 0.5) / h as f64 - 0.5);
                let got = out.gray8.data[i] as f64 - v0 as f64;
                // 두 영상을 각각 반올림했으므로 1 DN까지 다를 수 있다.
                worst = worst.max((got - want).abs());
                n += 1;
            }
        }
        assert!(n > w * h / 2);
        assert!(worst <= 1.01, "기울기 ({gx}, {gy}): 가장 큰 차 {worst:.3}");
    }
}

#[test]
fn databar_is_appended_below_the_scan_area() {
    let mut s = base(10);
    s.width = 768;
    s.height = 512;
    s.px_nm = 8.0;
    s.databar_px = 40;
    s.degrade.noise_sigma_dn = 4.0;
    s.bits16 = true;
    let out = generate(&s).expect("생성");
    let t = &out.truth;
    assert_eq!(
        (t.width, t.height, t.scan_height, t.databar_px),
        (768, 552, 512, 40)
    );
    assert_eq!((out.gray8.w, out.gray8.h), (768, 552));
    let g16 = out.gray16.as_ref().expect("16비트");
    assert_eq!((g16.w, g16.h), (768, 552));
    let mut white = 0;
    for i in 768 * 512..768 * 552 {
        // 데이터 바는 검은 바탕에 흰 글자이고 잡음이 없다. 답의 지도에서는 바깥이다.
        let v = out.gray8.data[i];
        assert!(v == 0 || v == 255);
        white += (v == 255) as usize;
        assert_eq!(g16.data[i], v as u16 * 257);
        assert_eq!(t.material.data[i], material::DATABAR);
        assert_eq!(t.labels.data[i], 0);
        assert_eq!(t.cu_mask.data[i], 0);
        assert_eq!(t.barrier_mask.data[i], 0);
    }
    assert!(white > 200, "데이터 바에 글자가 없다");
    assert!(
        t.material.data[..768 * 512]
            .iter()
            .all(|&m| m != material::DATABAR)
    );

    // 데이터 바를 붙여도 스캔 영역은 그대로다.
    let mut no_bar = s.clone();
    no_bar.databar_px = 0;
    let plain = generate(&no_bar).expect("생성");
    assert_eq!(plain.gray8.data[..], out.gray8.data[..768 * 512]);
    assert_eq!(plain.truth.labels.data[..], t.labels.data[..768 * 512]);

    // CASE가 달라지면 데이터 바의 기울기 표시가 달라진다.
    let mut case2 = s.clone();
    case2.case = Case::Case2;
    let other = generate(&case2).expect("생성");
    assert_ne!(other.gray8.data[768 * 512..], out.gray8.data[768 * 512..]);
}

#[test]
fn every_degradation_keeps_the_truth_unchanged() {
    let clean = generate(&base(12)).expect("생성");
    let mut s = base(12);
    s.degrade.blur_sigma_px = 1.4;
    s.degrade.noise_sigma_dn = 9.0;
    s.degrade.noise_signal_ratio = 0.03;
    s.degrade.curtain_count = 12;
    s.degrade.curtain_strength_dn = 10.0;
    s.degrade.gradient_x_dn = 15.0;
    s.degrade.gradient_y_dn = -10.0;
    s.tone.mottle_dn = 3.0;
    s.protective.texture_dn = 14.0;
    let rough = generate(&s).expect("생성");
    assert_ne!(rough.gray8, clean.gray8);
    let (a, b) = (&clean.truth, &rough.truth);
    assert_eq!(a.labels, b.labels);
    assert_eq!(a.cu_mask, b.cu_mask);
    assert_eq!(a.material, b.material);
    assert_eq!(a.grains, b.grains);
    assert_eq!(a.neighbor_pairs, b.neighbor_pairs);
    assert_eq!(a.bridges, b.bridges);
    assert_eq!(a.cu_outline, b.cu_outline);
    assert_eq!(b.curtains.len(), 12);
}
