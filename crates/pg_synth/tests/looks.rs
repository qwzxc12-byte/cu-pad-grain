//! 실제 이미지의 생김새를 흉내 내는 설정(얼룩, 상관 잡음, 가는 커튼, pore, 층, 접합면 물결, 노출,
//! 쌍정 방향)이 설정대로 들어가고, 답(번호 지도·Cu 마스크·재료 지도·넘김)을 흐트러뜨리지 않는지 본다.

mod common;

use common::{measured_bif, quiet, spec_with};
use pg_synth::{
    BarrierLook, Case, DielectricLine, Layout, Look, Preset, Stratum, SynthImage, SynthSpec,
    TwinOrientation, VoidKind, generate, material,
};

/// 보통 사전 설정(접합 쌍, 작은 영상).
fn normal(seed: u64) -> SynthSpec {
    SynthSpec::preset(Preset::Normal, Layout::Bonded, Case::Case1, seed, 640, 420)
}

/// 영상만 바꾸는 효과(얼룩, 기울기, 잡음, 커튼, pore, 재질 경계 흐림, 접합면 선)를 모두 끈다.
fn without_render_effects(s: &mut SynthSpec) {
    quiet(s);
    s.tone.blotch_dn = 0.0;
    s.tone.tilt_dn = 0.0;
    s.degrade.noise_corr_fraction = 0.0;
    s.degrade.line_noise_dn = 0.0;
    s.degrade.thin_curtain_count = 0;
    s.pores.density_per_um2 = 0.0;
    s.edges.transition_sigma_px = 0.0;
    s.bond.cu_line_dn = 0.0;
    s.bond.step_void = false;
}

/// 두 결과의 답 지도와 기록이 같은지 본다(밝기·커튼·구멍 목록은 빼고).
fn assert_same_truth(a: &SynthImage, b: &SynthImage, what: &str) {
    let (ta, tb) = (&a.truth, &b.truth);
    assert_eq!(ta.labels, tb.labels, "{what}: 번호 지도");
    assert_eq!(ta.cu_mask, tb.cu_mask, "{what}: Cu 마스크");
    assert_eq!(ta.material, tb.material, "{what}: 재료 지도");
    assert_eq!(ta.barrier_mask, tb.barrier_mask, "{what}: barrier 마스크");
    assert_eq!(ta.upper_mask, tb.upper_mask, "{what}: 위 pad 마스크");
    assert_eq!(ta.grains, tb.grains, "{what}: grain 기록");
    assert_eq!(ta.neighbor_pairs, tb.neighbor_pairs, "{what}: 이웃 쌍");
    assert_eq!(ta.bridges, tb.bridges, "{what}: 넘김");
    assert_eq!(ta.cu_outline, tb.cu_outline, "{what}: 윤곽");
    assert_eq!(ta.bond_interface_px, tb.bond_interface_px, "{what}: 접합면");
}

#[test]
fn render_only_effects_keep_the_truth() {
    let full = normal(3);
    let mut bare = full.clone();
    without_render_effects(&mut bare);
    let a = generate(&full).expect("생성");
    let b = generate(&bare).expect("생성");
    assert_ne!(a.gray8, b.gray8);
    assert_same_truth(&a, &b, "모든 효과");
    assert!(b.truth.voids.is_empty() && b.truth.void_mask.data.iter().all(|&v| v == 0));
    assert!(b.truth.curtains.is_empty());
    // 효과를 하나씩 켜도 답은 그대로다.
    type Toggle = fn(&mut SynthSpec);
    let toggles: [(&str, Toggle); 10] = [
        ("얼룩", |s| s.tone.blotch_dn = 8.0),
        ("기울기", |s| s.tone.tilt_dn = 6.0),
        ("상관 잡음", |s| {
            s.degrade.noise_sigma_dn = 9.0;
            s.degrade.noise_corr_fraction = 0.7;
        }),
        ("줄 잡음", |s| s.degrade.line_noise_dn = 3.0),
        ("가는 커튼", |s| {
            s.degrade.thin_curtain_count = 20;
            s.degrade.thin_curtain_strength_dn = 40.0;
        }),
        ("넓은 줄무늬", |s| {
            s.degrade.curtain_count = 5;
            s.degrade.curtain_strength_dn = 12.0;
        }),
        ("pore", |s| s.pores.density_per_um2 = 20.0),
        ("재질 경계 흐림", |s| {
            s.edges.transition_sigma_px = 3.0
        }),
        ("접합면 선", |s| s.bond.cu_line_dn = -20.0),
        ("턱 모서리 틈", |s| s.bond.step_void = true),
    ];
    for (name, toggle) in toggles {
        let mut s = bare.clone();
        toggle(&mut s);
        let c = generate(&s).expect("생성");
        assert_ne!(c.gray8, b.gray8, "{name}: 영상이 바뀌어야 한다");
        assert_same_truth(&b, &c, name);
    }
}

#[test]
fn pores_sit_inside_copper_and_keep_labels() {
    for layout in [Layout::Bonded, Layout::Single] {
        let mut s = SynthSpec::preset(Preset::Degraded, layout, Case::Case2, 8, 800, 520);
        s.pores.density_per_um2 = 25.0;
        s.pores.radius_nm = (10.0, 30.0);
        let out = generate(&s).expect("생성");
        let mut none = s.clone();
        none.pores.density_per_um2 = 0.0;
        let base = generate(&none).expect("생성");
        assert_same_truth(&out, &base, "pore");
        let t = &out.truth;
        let pores: Vec<_> = t
            .voids
            .iter()
            .filter(|v| v.kind == VoidKind::Pore)
            .collect();
        assert!(pores.len() > 20, "pore {}개", pores.len());
        let w = t.width;
        let mut inside = 0usize;
        for (i, &v) in t.void_mask.data.iter().enumerate() {
            if v == 0 {
                continue;
            }
            let (x, y) = ((i % w) as f64 + 0.5, (i / w) as f64 + 0.5);
            let is_pore = pores.iter().any(|p| {
                ((x - p.center_px.0) / (p.radius_px.0 + 1.0)).powi(2)
                    + ((y - p.center_px.1) / (p.radius_px.1 + 1.0)).powi(2)
                    < 1.0
            });
            if is_pore {
                // pore 자리도 둘레 grain의 번호다.
                assert_ne!(t.labels.data[i], 0, "pore 화소 ({x}, {y})가 Cu 밖이다");
                inside += 1;
            }
        }
        assert!(inside > 50, "pore 화소 {inside}개");
        // 구멍 안은 어둡다(테를 뺀 가운데 화소).
        let mut dark = 0;
        for p in &pores {
            let (cx, cy) = (
                p.center_px.0.floor() as usize,
                p.center_px.1.floor() as usize,
            );
            if p.radius_px.0 >= 2.0 && out.gray8.data[cy * w + cx] < 90 {
                dark += 1;
            }
        }
        assert!(dark * 2 >= pores.iter().filter(|p| p.radius_px.0 >= 2.0).count());
    }
}

#[test]
fn step_corner_voids_sit_outside_copper() {
    let mut s = normal(5);
    without_render_effects(&mut s);
    // 사전 설정은 위아래 pad 폭을 씨앗마다 따로 뽑으므로 여기서는 같게 맞춘다. 밝기 비교를 위해 노출도 끈다.
    s.upper = s.lower;
    s.exposure = Default::default();
    s.misalign_nm = 400.0;
    s.bond.step_void = true;
    s.bond.step_void_width_nm = 80.0;
    s.bond.step_void_height_nm = 40.0;
    let out = generate(&s).expect("생성");
    let t = &out.truth;
    let corners: Vec<_> = t
        .voids
        .iter()
        .filter(|v| v.kind == VoidKind::StepCorner)
        .collect();
    assert_eq!(corners.len(), 2, "어긋난 양 끝에 틈이 하나씩");
    let n: usize = t.void_mask.data.iter().map(|&v| v as usize).sum();
    assert!(n > 20);
    let w = t.width;
    let mut dark = 0usize;
    for (i, &v) in t.void_mask.data.iter().enumerate() {
        if v != 0 {
            assert_eq!(t.cu_mask.data[i], 0);
            // 접합면이 화소 경계에 놓이지 않으면 Cu와 반씩 걸친 화소가 있으므로, 둘레에 Cu가 없는
            // 화소만 밝기를 본다.
            let (x, y) = (i % w, i / w);
            let near_cu = (y.saturating_sub(1)..=y + 1)
                .any(|yy| (x.saturating_sub(1)..=x + 1).any(|xx| t.cu_mask.data[yy * w + xx] != 0));
            if !near_cu {
                assert!(
                    out.gray8.data[i] <= 30,
                    "틈 화소 밝기 {}",
                    out.gray8.data[i]
                );
                dark += 1;
            }
        }
    }
    assert!(dark > 10, "둘레에 Cu가 없는 틈 화소 {dark}개");
    // 어긋남이 없으면 틈도 없다.
    s.misalign_nm = 0.0;
    assert!(generate(&s).expect("생성").truth.voids.is_empty());
}

#[test]
fn layers_lines_and_face_lines_stay_outside_copper() {
    let s = spec_with(|s| {
        quiet(s);
        s.seed = 4;
        s.dielectric.brightness = 25.0;
        s.barrier.look = BarrierLook::Unresolved;
        s.tone.range = (60.0, 230.0);
        s.dielectric.bond_line.visible = false;
        // 층 밝기는 grain 밝기 범위(60~230)보다 밝게 해서 경계에 걸친 화소와 헷갈리지 않게 한다.
        s.strata.push(Stratum {
            top_nm: 1000.0,
            thickness_nm: 1.0e6,
            brightness: 250.0,
            edge_dn: 0.0,
            edge_nm: 80.0,
        });
        s.strata.push(Stratum {
            top_nm: -1.0e6 - 1050.0,
            thickness_nm: 1.0e6,
            brightness: 240.0,
            edge_dn: 0.0,
            edge_nm: 80.0,
        });
        s.dielectric.extra_lines.push(DielectricLine {
            y_nm: 800.0,
            thickness_nm: 8.0,
            delta_dn: 52.0,
        });
        s.edges.face_line = true;
        s.edges.face_line_thickness_nm = 12.0;
        s.edges.face_line_brightness = 3.0;
    });
    let out = generate(&s).expect("생성");
    let t = &out.truth;
    let (w, h) = (t.width, t.scan_height);
    let mut layer = 0usize;
    let mut face = 0usize;
    let mut line = 0usize;
    for y in 0..h {
        for x in 0..w {
            let i = y * w + x;
            let v = out.gray8.data[i];
            let m = t.material.data[i];
            if m == material::LAYER {
                layer += 1;
                assert_eq!(t.cu_mask.data[i], 0);
            }
            match v {
                250 | 240 => {
                    assert_eq!(m, material::LAYER, "({x}, {y})");
                }
                3 => {
                    // 면 선(가장 어두운 값)은 통째로 덮인 화소에서만 3이다.
                    face += 1;
                    assert_eq!(t.cu_mask.data[i], 0, "면 선 화소 ({x}, {y})가 Cu다");
                    assert_ne!(m, material::CU);
                }
                _ => {}
            }
        }
    }
    // 가는 가로선(y = 800 nm, 화소 행 711~712): pad 밖에서는 절연막이고 25 + 52 DN이다.
    for y in [711usize, 712] {
        for x in (20..300).chain(1240..w - 20) {
            let i = y * w + x;
            assert_eq!(t.material.data[i], material::DIELECTRIC, "({x}, {y})");
            assert_eq!(out.gray8.data[i], 77, "({x}, {y})");
            line += 1;
        }
    }
    assert!(layer > 10_000, "층 화소 {layer}개");
    assert!(face > 500, "면 선 화소 {face}개");
    assert!(line > 500, "가로선 화소 {line}개");
    // 층과 면 선을 넣어도 grain 지도와 Cu 마스크는 그대로다.
    let mut plain = s.clone();
    plain.strata.clear();
    plain.edges.face_line = false;
    plain.dielectric.extra_lines.clear();
    let p = generate(&plain).expect("생성");
    assert_eq!(p.truth.labels, t.labels);
    assert_eq!(p.truth.cu_mask, t.cu_mask);
    assert_eq!(p.truth.barrier_mask, t.barrier_mask);
}

#[test]
fn wave_moves_the_interface_but_not_the_bridges() {
    for (look, seed) in [
        (Look::Equiaxed, 11u64),
        (Look::Nanotwin, 12),
        (Look::Columnar, 13),
    ] {
        let mut s = SynthSpec::preset_with_look(
            Preset::Clean,
            look,
            Layout::Bonded,
            Case::Case1,
            seed,
            900,
            600,
        );
        s.bridge.target_bif = 0.4;
        s.bond.wave_amplitude_px = 3.0;
        s.bond.wave_wavelength_nm = 500.0;
        let out = generate(&s).expect("생성");
        let t = &out.truth;
        let line = t.bond_line.expect("접합선");
        let iface = t.bond_interface_px.as_ref().expect("접합면");
        let dev = (0..t.width)
            .map(|x| (iface[x] - line.y_at(x as f64 + 0.5)).abs())
            .fold(0.0f64, f64::max);
        assert!(dev > 1.5 && dev <= 3.0 + 1e-9, "{look:?}: 물결 {dev}px");
        // 넘은 grain = 넘김 목록.
        let mut listed: Vec<u32> = t.bridges.iter().map(|b| b.label).collect();
        listed.sort_unstable();
        listed.dedup();
        let spanning: Vec<u32> = t
            .grains
            .iter()
            .filter(|g| g.spans_bond)
            .map(|g| g.label)
            .collect();
        assert_eq!(spanning, listed, "{look:?}");
        // 물결 때문에 접합선 직선 양쪽에 화소가 생긴 grain은 넘김보다 많다(얇은 조각).
        let up = t.upper_mask.as_ref().expect("위 pad");
        let low = t.lower_mask.as_ref().expect("아래 pad");
        let n = t.grains.len();
        let (mut in_up, mut in_low) = (vec![false; n + 1], vec![false; n + 1]);
        for (i, &l) in t.labels.data.iter().enumerate() {
            in_up[l as usize] |= up.data[i] == 1;
            in_low[l as usize] |= low.data[i] == 1;
        }
        let straddle = (1..=n).filter(|&k| in_up[k] && in_low[k]).count();
        assert!(
            straddle > listed.len(),
            "{look:?}: 직선 양쪽 grain {straddle}, 넘김 {}",
            listed.len()
        );
        // 실제 접합면으로 잰 BIF는 목표에 가깝다.
        let (bif, _) = measured_bif(t);
        assert!((bif - 0.4).abs() <= 0.1, "{look:?}: BIF {bif}");
        // 물결이 없을 때와 grain 수·넘김 수가 거의 같다(구조를 찢지 않고 휘었을 뿐이다).
        let mut flat = s.clone();
        flat.bond.wave_amplitude_px = 0.0;
        let f = generate(&flat).expect("생성").truth;
        assert_eq!(f.bridges.len(), t.bridges.len(), "{look:?}");
        let dn = (f.grains.len() as i64 - n as i64).abs();
        assert!(
            dn * 50 <= n as i64,
            "{look:?}: grain {} vs {n}",
            f.grains.len()
        );
    }
}

#[test]
fn exposure_shifts_all_brightness_by_one_line() {
    let mut s = spec_with(|s| {
        quiet(s);
        s.seed = 21;
        s.dielectric.bond_line.visible = false;
        s.exposure.gain_jitter = 0.1;
        s.exposure.offset_jitter_dn = 10.0;
    });
    s.tone.range = (60.0, 200.0);
    let out = generate(&s).expect("생성");
    let t = &out.truth;
    let (g, o) = (t.exposure_gain, t.exposure_offset_dn);
    assert!((g - 1.0).abs() <= 0.1 && o.abs() <= 10.0 && (g != 1.0 || o != 0.0));
    let map = |v: f64| (g * v + o).clamp(0.0, 255.0);
    assert!((t.tone_range.0 - map(60.0)).abs() < 1e-9);
    assert!((t.tone_range.1 - map(200.0)).abs() < 1e-9);
    for gr in &t.grains {
        let v = gr.tone as f64;
        assert!(v >= t.tone_range.0 - 1e-3 && v <= t.tone_range.1 + 1e-3);
    }
    // 노출을 바꿔도 이웃 최소 밝기 차는 지킨다.
    assert!(t.tone_guarantee_met);
    assert!(t.min_visible_diff_dn as f64 >= s.tone.min_neighbor_diff_dn);
    // 절연막 구석의 밝기는 gain * 72 + offset이다.
    let w = t.width;
    let v = out.gray8.data[(t.scan_height - 20) * w + 20] as f64;
    assert!(
        (v - map(72.0)).abs() <= 0.5,
        "절연막 {v}, 기대 {}",
        map(72.0)
    );
    // grain 지도는 노출과 상관없다.
    let mut flat = s.clone();
    flat.exposure.gain_jitter = 0.0;
    flat.exposure.offset_jitter_dn = 0.0;
    assert_eq!(generate(&flat).expect("생성").truth.labels, t.labels);
}

#[test]
fn nanotwin_bands_are_nearly_horizontal() {
    let s = SynthSpec::preset_with_look(
        Preset::Clean,
        Look::Nanotwin,
        Layout::Single,
        Case::Case1,
        2,
        900,
        600,
    );
    let TwinOrientation::NearHorizontal { spread_deg } = s.grain.twin_orientation else {
        panic!("나노쌍정은 거의 가로");
    };
    let out = generate(&s).expect("생성");
    let bands: Vec<_> = out.truth.grains.iter().filter_map(|g| g.band).collect();
    assert!(bands.len() > 50, "띠 {}개", bands.len());
    let limit = spread_deg.to_radians().sin() + 1e-9;
    for b in bands {
        // 가로 띠의 법선은 거의 세로다.
        assert!(b.normal_px.0.abs() <= limit, "법선 {:?}", b.normal_px);
    }
}

#[test]
fn mid_weight_gathers_tones_toward_the_middle() {
    let sd_of = |weight: f64| {
        let mut s = spec_with(|s| {
            quiet(s);
            s.seed = 31;
            s.grain.mean_size_nm = 140.0;
            s.tone.range = (20.0, 230.0);
            s.tone.min_neighbor_diff_dn = 12.0;
        });
        s.tone.mid_weight = weight;
        s.tone.mid_peak = 0.5;
        let t = generate(&s).expect("생성").truth;
        assert!(t.tone_guarantee_met);
        let v: Vec<f64> = t.grains.iter().map(|g| g.tone as f64).collect();
        let m = v.iter().sum::<f64>() / v.len() as f64;
        (v.iter().map(|x| (x - m) * (x - m)).sum::<f64>() / v.len() as f64).sqrt()
    };
    let (flat, peaked) = (sd_of(0.0), sd_of(1.0));
    assert!(
        peaked < 0.85 * flat,
        "가운데 가중 {peaked:.1}, 고르게 {flat:.1}"
    );
}

#[test]
fn correlated_noise_shows_up_as_neighbour_correlation() {
    let mut s = normal(9);
    without_render_effects(&mut s);
    s.degrade.noise_sigma_dn = 8.0;
    // 밝기와 상관없는 고른 잡음(예전 방식)으로 잰다.
    s.degrade.noise_level_ref_dn = 0.0;
    s.degrade.noise_corr_aspect = 1.0;
    // 절연막이 두껍게 보이도록 위쪽 층을 위 pad 먼 쪽 면에서 300 nm 위에 둔다.
    let up_h = s.upper.height_nm + s.barrier.thickness_nm;
    s.strata[0].top_nm = -(up_h + 300.0) - 1.0e6;
    // 왼쪽 위, 위쪽 층과 위 pad 사이의 절연막 24행(재료 지도에서 찾는다).
    let probe = generate(&s).expect("생성").truth;
    let w = probe.width;
    let diel_row =
        |y: usize| (10..100).all(|x| probe.material.data[y * w + x] == material::DIELECTRIC);
    let mut y0 = None;
    let mut run = 0;
    for y in 0..probe.scan_height {
        run = if diel_row(y) { run + 1 } else { 0 };
        if run == 30 {
            y0 = Some(y + 1 - 27);
            break;
        }
    }
    let y0 = y0.expect("절연막 띠를 찾지 못했다");
    let rows = y0..y0 + 24;
    let rho = |fraction: f64| {
        let mut q = s.clone();
        q.degrade.noise_corr_fraction = fraction;
        q.degrade.noise_corr_sigma_px = 1.2;
        let out = generate(&q).expect("생성");
        let t = &out.truth;
        let w = t.width;
        let (mut s0, mut s1, mut n, mut sum) = (0.0, 0.0, 0.0, 0.0);
        for y in rows.clone() {
            for x in 10..100 {
                assert_eq!(
                    t.material.data[y * w + x],
                    material::DIELECTRIC,
                    "({x}, {y})"
                );
                sum += out.gray8.data[y * w + x] as f64;
                n += 1.0;
            }
        }
        let m = sum / n;
        for y in rows.clone() {
            for x in 10..99 {
                let a = out.gray8.data[y * w + x] as f64 - m;
                let b = out.gray8.data[y * w + x + 1] as f64 - m;
                s1 += a * b;
                s0 += a * a;
            }
        }
        s1 / s0
    };
    let (white, mixed, corr) = (rho(0.0), rho(0.5), rho(1.0));
    assert!(white.abs() < 0.08, "흰 잡음 상관 {white}");
    assert!(mixed > 0.3 && mixed < 0.55, "섞은 잡음 상관 {mixed}");
    assert!(corr > 0.7, "상관 잡음 상관 {corr}");
}
