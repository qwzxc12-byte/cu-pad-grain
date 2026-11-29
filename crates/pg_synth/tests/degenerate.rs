//! 퇴화 입력: 아주 작은 영상, 영상 밖의 pad, pad보다 큰 grain, 0인 치수, 숫자가 아닌 값.
//! 어떤 입력에도 panic하지 않고 오류를 돌려주거나 앞뒤가 맞는 결과를 내야 한다.

mod common;

use common::spec_with;
use pg_synth::rng::Rng;
use pg_synth::{
    Case, DielectricLayer, DielectricLine, Layout, Preset, SynthError, SynthImage, SynthSpec,
    generate, material,
};

/// 결과가 앞뒤가 맞는지 가볍게 본다(크기, 번호, 마스크, 이웃 쌍).
fn check_basic(spec: &SynthSpec, out: &SynthImage) {
    let t = &out.truth;
    let (w, h) = (spec.width, spec.height + spec.databar_px);
    assert_eq!((out.gray8.w, out.gray8.h), (w, h));
    assert_eq!(out.gray8.data.len(), w * h);
    assert_eq!(out.gray16.is_some(), spec.bits16);
    assert_eq!((t.width, t.height, t.scan_height), (w, h, spec.height));
    assert_eq!(t.labels.data.len(), w * h);
    assert!(t.px_w_nm > 0.0 && t.px_h_nm >= t.px_w_nm);
    let n = t.grains.len();
    assert!(n >= 1);
    let mut pixels = vec![0u32; n];
    for (i, &l) in t.labels.data.iter().enumerate() {
        assert!(l as usize <= n, "번호 {l} > grain 수 {n}");
        assert_eq!(t.cu_mask.data[i] != 0, l != 0);
        assert_eq!(t.material.data[i] == material::CU, l != 0);
        if l != 0 {
            pixels[l as usize - 1] += 1;
        }
    }
    for (k, g) in t.grains.iter().enumerate() {
        assert_eq!(g.label as usize, k + 1);
        assert_eq!(g.pixels, pixels[k]);
        assert!(g.pixels >= 1);
        assert!(g.tone.is_finite() && (0.0..=255.0).contains(&g.tone));
    }
    for p in &t.neighbor_pairs {
        assert!(p.a >= 1 && p.a < p.b && p.b as usize <= n);
        assert!(p.edge_px >= 1 && p.diff_dn.is_finite());
    }
    for b in &t.bridges {
        assert!(b.label >= 1 && b.label as usize <= n);
        assert!(b.width_nm.is_finite() && b.depth_nm.is_finite());
    }
    assert!(
        t.cu_outline
            .iter()
            .all(|p| p.0.is_finite() && p.1.is_finite())
    );
    // 밝기 차로 합친 번호 지도도 만들 수 있어야 한다.
    let (same, count) = t.visible_labels(0.0);
    assert_eq!(count as usize, n);
    assert_eq!(same.data, t.labels.data);
    let (merged, merged_count) = t.visible_labels(1.0e6);
    assert!(merged_count >= 1 && merged_count as usize <= n);
    assert_eq!(merged.data.len(), w * h);
}

/// 오류면 메시지가 비어 있지 않은지 보고, 결과면 앞뒤가 맞는지 본다. 결과가 났는지를 돌려준다.
fn run(spec: &SynthSpec) -> bool {
    match generate(spec) {
        Ok(out) => {
            check_basic(spec, &out);
            true
        }
        Err(e) => {
            assert!(!e.to_string().is_empty());
            false
        }
    }
}

#[test]
fn zero_size_is_an_error() {
    for (w, h) in [(0usize, 100usize), (100, 0), (0, 0)] {
        let s = spec_with(|s| {
            s.width = w;
            s.height = h;
        });
        assert_eq!(generate(&s).err(), Some(SynthError::ZeroSize));
    }
}

#[test]
fn huge_sizes_are_refused_before_allocating() {
    for (w, h, bar) in [
        (100_000usize, 100_000usize, 0usize),
        (usize::MAX, 2, 0),
        (2, usize::MAX, 0),
        (usize::MAX, usize::MAX, 0),
        (8, usize::MAX, 4096),
        (6400, 6400, 0),
    ] {
        let s = spec_with(|s| {
            s.width = w;
            s.height = h;
            s.databar_px = bar;
        });
        assert!(
            matches!(generate(&s), Err(SynthError::TooLarge { .. })),
            "{w} x {h} + {bar}"
        );
    }
    // 데이터 바 높이만 터무니없이 커도 오류다.
    let s = spec_with(|s| s.databar_px = usize::MAX);
    assert!(generate(&s).is_err());
}

#[test]
fn too_many_grains_is_an_error() {
    let s = spec_with(|s| {
        s.width = 64;
        s.height = 64;
        s.px_nm = 4.0;
        s.upper.width_nm = 1.0e7;
        s.upper.height_nm = 1.0e6;
        s.lower.width_nm = 1.0e7;
        s.lower.height_nm = 1.0e6;
        s.grain.mean_size_nm = 12.0;
    });
    assert!(matches!(
        generate(&s),
        Err(SynthError::TooManyGrains { .. })
    ));
}

/// 실수 설정 하나를 고치는 함수들(이름, 고치는 함수). 접합 쌍 배치에서 쓰이는 값만 담았다.
type Setter = fn(&mut SynthSpec, f64);

fn float_fields() -> Vec<(&'static str, Setter)> {
    vec![
        ("px_nm", |s, v| s.px_nm = v),
        ("rotation_deg", |s, v| s.rotation_deg = v),
        ("center_frac.0", |s, v| s.center_frac.0 = v),
        ("center_frac.1", |s, v| s.center_frac.1 = v),
        ("upper.width_nm", |s, v| s.upper.width_nm = v),
        ("upper.height_nm", |s, v| s.upper.height_nm = v),
        ("upper.sidewall_deg", |s, v| s.upper.sidewall_deg = v),
        ("lower.width_nm", |s, v| s.lower.width_nm = v),
        ("lower.height_nm", |s, v| s.lower.height_nm = v),
        ("lower.sidewall_deg", |s, v| s.lower.sidewall_deg = v),
        ("misalign_nm", |s, v| s.misalign_nm = v),
        ("barrier.thickness_nm", |s, v| s.barrier.thickness_nm = v),
        ("barrier.brightness", |s, v| s.barrier.brightness = v),
        ("dielectric.brightness", |s, v| s.dielectric.brightness = v),
        ("dielectric.bond_line.thickness_nm", |s, v| {
            s.dielectric.bond_line.thickness_nm = v
        }),
        ("dielectric.bond_line.delta_dn", |s, v| {
            s.dielectric.bond_line.delta_dn = v
        }),
        ("dielectric.layers.top_nm", |s, v| {
            s.dielectric.layers.push(DielectricLayer {
                top_nm: v,
                thickness_nm: 50.0,
                brightness: 90.0,
            })
        }),
        ("dielectric.layers.thickness_nm", |s, v| {
            s.dielectric.layers.push(DielectricLayer {
                top_nm: 100.0,
                thickness_nm: v,
                brightness: 90.0,
            })
        }),
        ("dielectric.layers.brightness", |s, v| {
            s.dielectric.layers.push(DielectricLayer {
                top_nm: 100.0,
                thickness_nm: 50.0,
                brightness: v,
            })
        }),
        ("dielectric.extra_lines.y_nm", |s, v| {
            s.dielectric.extra_lines.push(DielectricLine {
                y_nm: v,
                thickness_nm: 8.0,
                delta_dn: 10.0,
            })
        }),
        ("dielectric.extra_lines.thickness_nm", |s, v| {
            s.dielectric.extra_lines.push(DielectricLine {
                y_nm: 300.0,
                thickness_nm: v,
                delta_dn: 10.0,
            })
        }),
        ("dielectric.extra_lines.delta_dn", |s, v| {
            s.dielectric.extra_lines.push(DielectricLine {
                y_nm: 300.0,
                thickness_nm: 8.0,
                delta_dn: v,
            })
        }),
        ("protective.thickness_nm", |s, v| {
            s.protective.thickness_nm = v
        }),
        ("protective.brightness", |s, v| s.protective.brightness = v),
        ("protective.texture_dn", |s, v| s.protective.texture_dn = v),
        ("protective.texture_scale_nm", |s, v| {
            s.protective.texture_scale_nm = v
        }),
        ("protective.above_brightness", |s, v| {
            s.protective.above_brightness = v
        }),
        ("grain.mean_size_nm", |s, v| s.grain.mean_size_nm = v),
        ("grain.size_spread", |s, v| s.grain.size_spread = v),
        ("grain.aspect", |s, v| s.grain.aspect = v),
        ("grain.twin_fraction", |s, v| s.grain.twin_fraction = v),
        ("grain.twin_width_nm.0", |s, v| s.grain.twin_width_nm.0 = v),
        ("grain.twin_width_nm.1", |s, v| s.grain.twin_width_nm.1 = v),
        ("grain.twin_min_width_px", |s, v| {
            s.grain.twin_min_width_px = v
        }),
        ("tone.range.0", |s, v| s.tone.range.0 = v),
        ("tone.range.1", |s, v| s.tone.range.1 = v),
        ("tone.min_neighbor_diff_dn", |s, v| {
            s.tone.min_neighbor_diff_dn = v
        }),
        ("tone.invisible_fraction", |s, v| {
            s.tone.invisible_fraction = v
        }),
        ("tone.invisible_max_diff_dn", |s, v| {
            s.tone.invisible_max_diff_dn = v
        }),
        ("tone.mottle_dn", |s, v| s.tone.mottle_dn = v),
        ("tone.mottle_scale_nm", |s, v| s.tone.mottle_scale_nm = v),
        ("tone.surround_min_diff_dn", |s, v| {
            s.tone.surround_min_diff_dn = v
        }),
        ("degrade.blur_sigma_px", |s, v| s.degrade.blur_sigma_px = v),
        ("degrade.noise_sigma_dn", |s, v| {
            s.degrade.noise_sigma_dn = v
        }),
        ("degrade.noise_signal_ratio", |s, v| {
            s.degrade.noise_signal_ratio = v
        }),
        ("degrade.curtain_width_px.0", |s, v| {
            s.degrade.curtain_width_px.0 = v
        }),
        ("degrade.curtain_width_px.1", |s, v| {
            s.degrade.curtain_width_px.1 = v
        }),
        ("degrade.curtain_strength_dn", |s, v| {
            s.degrade.curtain_strength_dn = v
        }),
        ("degrade.gradient_x_dn", |s, v| s.degrade.gradient_x_dn = v),
        ("degrade.gradient_y_dn", |s, v| s.degrade.gradient_y_dn = v),
        ("bridge.target_bif", |s, v| s.bridge.target_bif = v),
        ("bridge.width_nm.0", |s, v| s.bridge.width_nm.0 = v),
        ("bridge.width_nm.1", |s, v| s.bridge.width_nm.1 = v),
        ("bridge.depth_nm.0", |s, v| s.bridge.depth_nm.0 = v),
        ("bridge.depth_nm.1", |s, v| s.bridge.depth_nm.1 = v),
        ("bridge.merged_fraction", |s, v| {
            s.bridge.merged_fraction = v
        }),
        ("grain.boundary_warp", |s, v| s.grain.boundary_warp = v),
        ("grain.twin_orientation.spread_deg", |s, v| {
            s.grain.twin_orientation = pg_synth::TwinOrientation::NearHorizontal { spread_deg: v }
        }),
        ("tone.blotch_dn", |s, v| s.tone.blotch_dn = v),
        ("tone.blotch_scale", |s, v| s.tone.blotch_scale = v),
        ("tone.tilt_dn", |s, v| s.tone.tilt_dn = v),
        ("tone.mid_weight", |s, v| s.tone.mid_weight = v),
        ("tone.mid_peak", |s, v| s.tone.mid_peak = v),
        ("exposure.gain_jitter", |s, v| s.exposure.gain_jitter = v),
        ("exposure.offset_jitter_dn", |s, v| {
            s.exposure.offset_jitter_dn = v
        }),
        ("degrade.noise_corr_fraction", |s, v| {
            s.degrade.noise_corr_fraction = v
        }),
        ("degrade.noise_corr_sigma_px", |s, v| {
            s.degrade.noise_corr_sigma_px = v
        }),
        ("degrade.line_noise_dn", |s, v| s.degrade.line_noise_dn = v),
        ("degrade.thin_curtain_width_px.0", |s, v| {
            s.degrade.thin_curtain_width_px.0 = v
        }),
        ("degrade.thin_curtain_strength_dn", |s, v| {
            s.degrade.thin_curtain_strength_dn = v
        }),
        ("degrade.thin_curtain_dark_fraction", |s, v| {
            s.degrade.thin_curtain_dark_fraction = v
        }),
        ("degrade.thin_curtain_length_frac.1", |s, v| {
            s.degrade.thin_curtain_length_frac.1 = v
        }),
        ("degrade.thin_curtain_flank", |s, v| {
            s.degrade.thin_curtain_flank = v
        }),
        ("edges.transition_sigma_px", |s, v| {
            s.edges.transition_sigma_px = v
        }),
        ("edges.face_line_thickness_nm", |s, v| {
            s.edges.face_line_thickness_nm = v
        }),
        ("edges.face_line_brightness", |s, v| {
            s.edges.face_line_brightness = v
        }),
        ("pores.density_per_um2", |s, v| s.pores.density_per_um2 = v),
        ("pores.radius_nm.0", |s, v| s.pores.radius_nm.0 = v),
        ("pores.core_dn", |s, v| s.pores.core_dn = v),
        ("pores.rim_dn", |s, v| s.pores.rim_dn = v),
        ("pores.rim_width_px", |s, v| s.pores.rim_width_px = v),
        ("strata.top_nm", |s, v| {
            s.strata.push(pg_synth::Stratum {
                top_nm: v,
                thickness_nm: 100.0,
                brightness: 150.0,
                edge_dn: 0.0,
                edge_nm: 80.0,
            })
        }),
        ("strata.thickness_nm", |s, v| {
            s.strata.push(pg_synth::Stratum {
                top_nm: 1000.0,
                thickness_nm: v,
                brightness: 150.0,
                edge_dn: 0.0,
                edge_nm: 80.0,
            })
        }),
        ("strata.brightness", |s, v| {
            s.strata.push(pg_synth::Stratum {
                top_nm: 1000.0,
                thickness_nm: 100.0,
                brightness: v,
                edge_dn: 0.0,
                edge_nm: 80.0,
            })
        }),
        ("strata.edge_dn", |s, v| {
            s.strata.push(pg_synth::Stratum {
                top_nm: 1000.0,
                thickness_nm: 100.0,
                brightness: 150.0,
                edge_dn: v,
                edge_nm: 80.0,
            })
        }),
        ("strata.edge_nm", |s, v| {
            s.strata.push(pg_synth::Stratum {
                top_nm: 1000.0,
                thickness_nm: 100.0,
                brightness: 150.0,
                edge_dn: 10.0,
                edge_nm: v,
            })
        }),
        ("protective.bottom_dark_dn", |s, v| {
            s.protective.bottom_dark_dn = v
        }),
        ("protective.bottom_dark_nm", |s, v| {
            s.protective.bottom_dark_nm = v
        }),
        ("grain.twin_end_fraction", |s, v| {
            s.grain.twin_end_fraction = v
        }),
        ("grain.twin_gap_spread", |s, v| s.grain.twin_gap_spread = v),
        ("tone.weak_fraction", |s, v| s.tone.weak_fraction = v),
        ("degrade.thin_curtain_min_strength_frac", |s, v| {
            s.degrade.thin_curtain_min_strength_frac = v
        }),
        ("degrade.thin_curtain_anchor_fraction", |s, v| {
            s.degrade.thin_curtain_anchor_fraction = v
        }),
        ("degrade.blur_vary", |s, v| s.degrade.blur_vary = v),
        ("degrade.thin_curtain_ref_dn", |s, v| {
            s.degrade.thin_curtain_ref_dn = v
        }),
        ("degrade.noise_corr_aspect", |s, v| {
            s.degrade.noise_corr_aspect = v
        }),
        ("degrade.noise_level_ref_dn", |s, v| {
            s.degrade.noise_level_ref_dn = v
        }),
        ("degrade.noise_level_exponent", |s, v| {
            s.degrade.noise_level_exponent = v
        }),
        ("degrade.noise_floor_dn", |s, v| {
            s.degrade.noise_floor_dn = v
        }),
        ("pores.irregularity", |s, v| s.pores.irregularity = v),
        ("pores.rim_crescent", |s, v| s.pores.rim_crescent = v),
        ("pores.boundary_bias", |s, v| s.pores.boundary_bias = v),
        ("bridge.polygon_fraction", |s, v| {
            s.bridge.polygon_fraction = v
        }),
        ("bond.wave_amplitude_px", |s, v| {
            s.bond.wave_amplitude_px = v
        }),
        ("bond.wave_wavelength_nm", |s, v| {
            s.bond.wave_wavelength_nm = v
        }),
        ("bond.step_void_width_nm", |s, v| {
            s.bond.step_void_width_nm = v
        }),
        ("bond.step_void_height_nm", |s, v| {
            s.bond.step_void_height_nm = v
        }),
        ("bond.step_void_dn", |s, v| s.bond.step_void_dn = v),
        ("bond.cu_line_dn", |s, v| s.bond.cu_line_dn = v),
        ("bond.cu_line_thickness_nm", |s, v| {
            s.bond.cu_line_thickness_nm = v
        }),
    ]
}

fn small_bonded() -> SynthSpec {
    spec_with(|s| {
        s.width = 160;
        s.height = 120;
        s.px_nm = 32.0;
        s.bridge.target_bif = 0.3;
        s.degrade.curtain_count = 2;
        s.degrade.curtain_strength_dn = 6.0;
    })
}

#[test]
fn non_finite_parameters_are_errors() {
    assert!(run(&small_bonded()), "기준 설정은 결과가 나야 한다");
    for (name, set) in float_fields() {
        for bad in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY] {
            let mut s = small_bonded();
            set(&mut s, bad);
            match generate(&s) {
                Err(SynthError::NotFinite(field)) => {
                    // 오류가 가리키는 이름은 고친 값의 이름(쌍이면 앞부분)이다.
                    let stem = name.trim_end_matches(".0").trim_end_matches(".1");
                    assert!(
                        field.starts_with(stem) || name.starts_with(field),
                        "{name}에 {bad}: 오류가 {field}를 가리킨다"
                    );
                }
                other => panic!("{name}에 {bad}를 넣었는데 {:?}", other.map(|_| "결과")),
            }
        }
    }
    // 단독 pad의 치수.
    let single_fields: [(&str, Setter); 3] = [
        ("single.width_nm", |s, v| s.single.width_nm = v),
        ("single.height_nm", |s, v| s.single.height_nm = v),
        ("single.sidewall_deg", |s, v| s.single.sidewall_deg = v),
    ];
    for (name, set) in single_fields {
        for bad in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY] {
            let mut s = small_bonded();
            s.layout = Layout::Single;
            set(&mut s, bad);
            assert_eq!(
                generate(&s).err(),
                Some(SynthError::NotFinite(name)),
                "{name}"
            );
        }
    }
}

#[test]
fn extreme_values_of_every_parameter_never_panic() {
    let values = [
        -1.0e300,
        -1.0e9,
        -1000.0,
        -1.0,
        -1.0e-9,
        -0.0,
        0.0,
        1.0e-300,
        1.0e-9,
        0.01,
        0.5,
        1.0,
        3.0,
        45.0,
        89.999,
        90.0,
        255.0,
        1000.0,
        1.0e4,
        1.0e7,
        1.0e12,
        1.0e300,
        f64::MAX,
        f64::MIN_POSITIVE,
    ];
    let mut ok = 0;
    let mut total = 0;
    for (_, set) in float_fields() {
        for &v in &values {
            for layout in [Layout::Bonded, Layout::Single] {
                let mut s = small_bonded();
                s.layout = layout;
                set(&mut s, v);
                total += 1;
                ok += run(&s) as usize;
            }
        }
    }
    // 유효한 값도 많이 섞여 있으므로 결과가 난 경우가 충분히 있어야 한다.
    eprintln!("극단값: 결과가 난 경우 {ok}/{total}");
    assert!(ok * 5 >= total, "결과가 난 경우 {ok}/{total}");
}

#[test]
fn tiny_images_work_or_fail_cleanly() {
    let mut ok = 0;
    for (w, h) in [
        (1usize, 1usize),
        (1, 7),
        (7, 1),
        (2, 3),
        (3, 2),
        (8, 8),
        (16, 16),
        (33, 17),
        (17, 64),
    ] {
        for layout in [Layout::Bonded, Layout::Single] {
            for case in [Case::Case1, Case::Case2] {
                // 기본 화소 크기(영상이 pad 안쪽의 작은 조각이 된다).
                let s = spec_with(|s| {
                    s.width = w;
                    s.height = h;
                    s.layout = layout;
                    s.case = case;
                    s.bridge.target_bif = 0.5;
                    s.databar_px = 3;
                    s.bits16 = true;
                });
                ok += run(&s) as usize;
                // 구조 전체가 들어오게 화소를 키운 것.
                let s = spec_with(|s| {
                    s.width = w;
                    s.height = h;
                    s.layout = layout;
                    s.case = case;
                    s.px_nm = 6000.0 / w.max(h) as f64;
                    s.grain.mean_size_nm = (3.0 * s.px_nm).max(300.0);
                    s.degrade.curtain_count = 3;
                    s.degrade.curtain_strength_dn = 8.0;
                    s.degrade.blur_sigma_px = 3.0;
                });
                ok += run(&s) as usize;
                // 표준 설정을 그대로 줄인 것(화소가 너무 커지면 오류가 난다).
                for preset in Preset::all() {
                    let s = SynthSpec::preset(preset, layout, case, 5, w, h);
                    ok += run(&s) as usize;
                }
            }
        }
    }
    eprintln!("아주 작은 영상: 결과가 난 경우 {ok}");
    assert!(ok >= 40, "결과가 난 경우가 {ok}개뿐이다");
}

#[test]
fn small_example_size_works_for_every_preset() {
    // 화면의 "예시 이미지로 해 보기"에 쓰는 작은 크기.
    for preset in Preset::all() {
        for layout in [Layout::Bonded, Layout::Single] {
            for case in [Case::Case1, Case::Case2] {
                let s = SynthSpec::preset(preset, layout, case, 3, 320, 200);
                let out = generate(&s).expect("작은 예시 이미지");
                check_basic(&s, &out);
                let want = if layout == Layout::Bonded { 2 } else { 1 };
                assert!(
                    out.truth.grains.len() >= 4 * want,
                    "grain {}개",
                    out.truth.grains.len()
                );
                assert_eq!(out.truth.sidewalls.len(), 2 * want);
            }
        }
    }
}

#[test]
fn pad_outside_the_image() {
    // 범위를 벗어난 위치는 오류.
    let s = spec_with(|s| s.center_frac = (5.0, 0.5));
    assert!(matches!(
        generate(&s),
        Err(SynthError::OutOfRange {
            field: "center_frac.0",
            ..
        })
    ));
    // 허용 범위 안이지만 pad가 영상에 하나도 안 걸리면 Cu가 없다는 오류.
    for frac in [(2.6, 0.5), (-1.6, 0.5), (0.5, 2.9), (0.5, -1.9), (3.0, 3.0)] {
        for layout in [Layout::Bonded, Layout::Single] {
            let s = spec_with(|s| {
                s.center_frac = frac;
                s.layout = layout;
            });
            assert_eq!(
                generate(&s).err(),
                Some(SynthError::NoCopperInImage),
                "{frac:?}"
            );
        }
    }
    // 반쯤 걸치면 결과가 나고, Cu가 영상 가장자리에 닿는다.
    for (frac, edge) in [
        ((0.0, 0.5), "왼쪽"),
        ((1.0, 0.5), "오른쪽"),
        ((0.5, 0.0), "위"),
        ((0.5, 1.0), "아래"),
    ] {
        let s = spec_with(|s| {
            s.center_frac = frac;
            s.bridge.target_bif = 0.4;
        });
        let out = generate(&s).expect("반쯤 걸친 pad");
        check_basic(&s, &out);
        let t = &out.truth;
        let (w, h) = (t.width, t.scan_height);
        let touches = match edge {
            "왼쪽" => (0..h).any(|y| t.cu_mask.data[y * w] != 0),
            "오른쪽" => (0..h).any(|y| t.cu_mask.data[y * w + w - 1] != 0),
            "위" => (0..w).any(|x| t.cu_mask.data[x] != 0),
            _ => (0..w).any(|x| t.cu_mask.data[(h - 1) * w + x] != 0),
        };
        assert!(touches, "{edge} 가장자리에 Cu가 닿지 않는다");
    }
    // 모서리만 살짝 걸친 경우.
    let s = spec_with(|s| s.center_frac = (-0.2, -0.2));
    run(&s);
}

#[test]
fn grain_larger_than_pad_gives_one_grain_per_pad() {
    for case in [Case::Case1, Case::Case2] {
        let s = spec_with(|s| {
            s.case = case;
            s.layout = Layout::Single;
            s.grain.mean_size_nm = 50_000.0;
        });
        let out = generate(&s).expect("단독 pad");
        check_basic(&s, &out);
        assert_eq!(out.truth.grains.len(), 1);
        assert!(out.truth.neighbor_pairs.is_empty());

        let s = spec_with(|s| {
            s.case = case;
            s.grain.mean_size_nm = 50_000.0;
            s.bridge.target_bif = 0.0;
        });
        let out = generate(&s).expect("접합 쌍");
        check_basic(&s, &out);
        assert_eq!(out.truth.grains.len(), 2);
        assert_eq!(out.truth.neighbor_pairs.len(), 1);
        assert!(out.truth.neighbor_pairs[0].across_bond);

        // 넘김을 요청해도 panic하지 않는다(통째로 합쳐지면 grain이 하나가 된다).
        for target in [0.3, 1.0] {
            let s = spec_with(|s| {
                s.case = case;
                s.grain.mean_size_nm = 50_000.0;
                s.grain.twin_fraction = 1.0;
                s.bridge.target_bif = target;
            });
            let out = generate(&s).expect("접합 쌍");
            check_basic(&s, &out);
        }
    }
}

#[test]
fn zero_or_negative_dimensions_are_errors() {
    let cases: [(&str, Setter); 8] = [
        ("upper.width_nm", |s, v| s.upper.width_nm = v),
        ("upper.height_nm", |s, v| s.upper.height_nm = v),
        ("lower.width_nm", |s, v| s.lower.width_nm = v),
        ("lower.height_nm", |s, v| s.lower.height_nm = v),
        ("px_nm", |s, v| s.px_nm = v),
        ("grain.mean_size_nm", |s, v| s.grain.mean_size_nm = v),
        ("grain.aspect", |s, v| s.grain.aspect = v),
        ("protective.texture_scale_nm", |s, v| {
            s.protective.texture_scale_nm = v
        }),
    ];
    for (name, set) in cases {
        for bad in [0.0, -0.0, -1.0, -3000.0] {
            let mut s = small_bonded();
            set(&mut s, bad);
            match generate(&s) {
                Err(SynthError::OutOfRange { field, .. }) => assert_eq!(field, name),
                other => panic!("{name}에 {bad}를 넣었는데 {:?}", other.map(|_| "결과")),
            }
        }
    }
    // 단독 pad도 같다.
    for bad in [0.0, -5.0] {
        let mut s = small_bonded();
        s.layout = Layout::Single;
        s.single.width_nm = bad;
        assert!(matches!(generate(&s), Err(SynthError::OutOfRange { .. })));
        let mut s = small_bonded();
        s.layout = Layout::Single;
        s.single.height_nm = bad;
        assert!(matches!(generate(&s), Err(SynthError::OutOfRange { .. })));
    }
    // 화소 하나보다 좁은 pad: 접합 쌍은 겹침이 모자라 오류, 단독은 오류이거나 아주 작은 결과.
    let mut s = small_bonded();
    s.upper.width_nm = 1.0;
    s.upper.height_nm = 1.0;
    assert!(matches!(generate(&s), Err(SynthError::BadGeometry(_))));
    let mut s = small_bonded();
    s.layout = Layout::Single;
    s.single.width_nm = 1.0;
    s.single.height_nm = 1.0;
    run(&s);
}

/// 설정을 고치는 함수(이름과 함께 목록에 담는다).
type Change = Box<dyn Fn(&mut SynthSpec)>;

#[test]
fn unusual_but_valid_settings_work() {
    let variants: Vec<(&str, Change)> = vec![
        ("세로로 긴 grain", Box::new(|s| s.grain.aspect = 0.2)),
        ("가로로 긴 grain", Box::new(|s| s.grain.aspect = 5.0)),
        ("고른 grain", Box::new(|s| s.grain.size_spread = 0.0)),
        ("들쭉날쭉한 grain", Box::new(|s| s.grain.size_spread = 1.0)),
        (
            "모두 쌍정, 띠 8개",
            Box::new(|s| {
                s.grain.twin_fraction = 1.0;
                s.grain.twin_bands = (8, 8);
            }),
        ),
        (
            "아주 가는 쌍정",
            Box::new(|s| {
                s.grain.twin_fraction = 0.6;
                s.grain.twin_width_nm = (0.01, 0.02);
                s.grain.twin_min_width_px = 0.0;
            }),
        ),
        (
            "아주 넓은 쌍정",
            Box::new(|s| {
                s.grain.twin_fraction = 0.6;
                s.grain.twin_width_nm = (5000.0, 9000.0);
            }),
        ),
        (
            "옆벽 45도",
            Box::new(|s| {
                s.upper.sidewall_deg = 45.0;
                s.upper.height_nm = 300.0;
                s.lower.sidewall_deg = 60.0;
            }),
        ),
        ("회전 +10도", Box::new(|s| s.rotation_deg = 10.0)),
        ("회전 -10도", Box::new(|s| s.rotation_deg = -10.0)),
        ("겹침 표본 1", Box::new(|s| s.supersample = 1)),
        ("겹침 표본 8", Box::new(|s| s.supersample = 8)),
        ("barrier 없음", Box::new(|s| s.barrier.enabled = false)),
        ("barrier 두께 0", Box::new(|s| s.barrier.thickness_nm = 0.0)),
        (
            "아주 두꺼운 barrier",
            Box::new(|s| s.barrier.thickness_nm = 5000.0),
        ),
        (
            "접합선 안 보임",
            Box::new(|s| s.dielectric.bond_line.visible = false),
        ),
        (
            "접합선 두께 0",
            Box::new(|s| s.dielectric.bond_line.thickness_nm = 0.0),
        ),
        (
            "보호층 두께 0",
            Box::new(|s| s.protective.thickness_nm = 0.0),
        ),
        ("큰 데이터 바", Box::new(|s| s.databar_px = 4096)),
        ("데이터 바 1줄", Box::new(|s| s.databar_px = 1)),
        ("BIF 1.0", Box::new(|s| s.bridge.target_bif = 1.0)),
        (
            "넘김이 pad보다 깊다",
            Box::new(|s| {
                s.bridge.target_bif = 0.6;
                s.bridge.depth_nm = (5000.0, 9000.0);
                s.bridge.width_nm = (10.0, 1.0e6);
            }),
        ),
        (
            "넘김이 화소보다 작다",
            Box::new(|s| {
                s.bridge.target_bif = 0.6;
                s.bridge.depth_nm = (0.01, 0.02);
                s.bridge.width_nm = (0.01, 0.02);
            }),
        ),
        (
            "밝기 범위가 한 점",
            Box::new(|s| {
                s.tone.range = (120.0, 120.0);
                s.tone.min_neighbor_diff_dn = 0.0;
            }),
        ),
        (
            "밝기 차 보장 0, 안 보이는 경계 절반",
            Box::new(|s| {
                s.tone.min_neighbor_diff_dn = 0.0;
                s.tone.invisible_fraction = 0.5;
            }),
        ),
        (
            "가장 넓은 밝기 범위",
            Box::new(|s| {
                s.tone.range = (0.0, 255.0);
                s.tone.min_neighbor_diff_dn = 51.0;
                s.tone.surround_min_diff_dn = 100.0;
            }),
        ),
        (
            "화질 저하 최대",
            Box::new(|s| {
                s.degrade.blur_sigma_px = 20.0;
                s.degrade.noise_sigma_dn = 128.0;
                s.degrade.noise_signal_ratio = 1.0;
                s.degrade.curtain_count = 1000;
                s.degrade.curtain_strength_dn = 128.0;
                s.degrade.curtain_width_px = (0.5, 1000.0);
                s.degrade.gradient_x_dn = 255.0;
                s.degrade.gradient_y_dn = -255.0;
            }),
        ),
        (
            "절연막 층과 선 64개씩",
            Box::new(|s| {
                for k in 0..64 {
                    s.dielectric.layers.push(DielectricLayer {
                        top_nm: -1500.0 + 45.0 * k as f64,
                        thickness_nm: 60.0,
                        brightness: 40.0 + k as f64,
                    });
                    s.dielectric.extra_lines.push(DielectricLine {
                        y_nm: -1400.0 + 40.0 * k as f64,
                        thickness_nm: 6.0,
                        delta_dn: if k % 2 == 0 { 20.0 } else { -20.0 },
                    });
                }
            }),
        ),
        (
            "크게 어긋난 pad",
            Box::new(|s| {
                s.misalign_nm = 2800.0;
                s.bridge.target_bif = 0.5;
            }),
        ),
        (
            "위아래 pad 크기가 많이 다르다",
            Box::new(|s| {
                s.upper.width_nm = 600.0;
                s.upper.height_nm = 150.0;
                s.lower.width_nm = 5000.0;
                s.lower.height_nm = 1500.0;
                s.bridge.target_bif = 0.5;
            }),
        ),
        ("씨앗 0", Box::new(|s| s.seed = 0)),
        ("씨앗 최댓값", Box::new(|s| s.seed = u64::MAX)),
    ];
    for (name, change) in &variants {
        for layout in [Layout::Bonded, Layout::Single] {
            for case in [Case::Case1, Case::Case2] {
                let mut s = spec_with(|s| {
                    s.width = 384;
                    s.height = 256;
                    s.px_nm = 16.0;
                    s.layout = layout;
                    s.case = case;
                    s.bridge.target_bif = 0.3;
                });
                change(&mut s);
                match generate(&s) {
                    Ok(out) => check_basic(&s, &out),
                    Err(e) => panic!("{name} ({layout:?}, {case:?}): {e}"),
                }
            }
        }
    }
    // 절연막 층이 65개면 오류.
    let mut s = small_bonded();
    for k in 0..65 {
        s.dielectric.layers.push(DielectricLayer {
            top_nm: k as f64,
            thickness_nm: 1.0,
            brightness: 50.0,
        });
    }
    assert!(matches!(generate(&s), Err(SynthError::BadGeometry(_))));
}

#[test]
fn random_small_specs_never_panic() {
    let mut rng = Rng::new(0x5EED_F00D);
    let mut ok = 0;
    let total = 600;
    for round in 0..total {
        let mut s = SynthSpec {
            seed: rng.next_u64(),
            width: 1 + rng.below(96) as usize,
            height: 1 + rng.below(96) as usize,
            ..SynthSpec::default()
        };
        // 대부분은 그럴듯한 값, 가끔은 범위 밖의 값.
        let wild = |rng: &mut Rng, lo: f64, hi: f64| {
            if rng.chance(0.012) {
                [f64::NAN, -1.0, 0.0, 1.0e9, f64::INFINITY][rng.below(5) as usize]
            } else {
                rng.range(lo, hi)
            }
        };
        s.px_nm = wild(&mut rng, 2.0, 80.0);
        s.case = if rng.chance(0.5) {
            Case::Case1
        } else {
            Case::Case2
        };
        s.layout = if rng.chance(0.6) {
            Layout::Bonded
        } else {
            Layout::Single
        };
        for pad in [&mut s.single, &mut s.upper, &mut s.lower] {
            pad.width_nm = wild(&mut rng, 200.0, 6000.0);
            pad.height_nm = wild(&mut rng, 100.0, 1500.0);
            pad.sidewall_deg = wild(&mut rng, 60.0, 90.0);
        }
        s.misalign_nm = wild(&mut rng, -800.0, 800.0);
        s.rotation_deg = wild(&mut rng, -10.0, 10.0);
        s.center_frac = (wild(&mut rng, -0.3, 1.3), wild(&mut rng, -0.3, 1.3));
        s.barrier.enabled = rng.chance(0.8);
        s.barrier.thickness_nm = wild(&mut rng, 0.0, 120.0);
        s.dielectric.bond_line.visible = rng.chance(0.7);
        s.dielectric.bond_line.thickness_nm = wild(&mut rng, 0.0, 60.0);
        for _ in 0..rng.below(4) {
            s.dielectric.layers.push(DielectricLayer {
                top_nm: wild(&mut rng, -2000.0, 2000.0),
                thickness_nm: wild(&mut rng, 0.0, 400.0),
                brightness: wild(&mut rng, 0.0, 255.0),
            });
            s.dielectric.extra_lines.push(DielectricLine {
                y_nm: wild(&mut rng, -2000.0, 2000.0),
                thickness_nm: wild(&mut rng, 0.0, 40.0),
                delta_dn: wild(&mut rng, -40.0, 40.0),
            });
        }
        s.protective.thickness_nm = wild(&mut rng, 0.0, 2000.0);
        s.grain.mean_size_nm = wild(&mut rng, 20.0, 1500.0);
        s.grain.size_spread = wild(&mut rng, 0.0, 1.0);
        s.grain.aspect = wild(&mut rng, 0.2, 5.0);
        s.grain.twin_fraction = wild(&mut rng, 0.0, 1.0);
        let bands = 1 + rng.below(8) as u32;
        s.grain.twin_bands = (bands, bands + rng.below(3) as u32);
        let tw = wild(&mut rng, 1.0, 300.0);
        s.grain.twin_width_nm = (tw, tw + wild(&mut rng, 0.0, 300.0));
        s.grain.twin_min_width_px = wild(&mut rng, 0.0, 6.0);
        s.tone.min_neighbor_diff_dn = wild(&mut rng, 0.0, 30.0);
        s.tone.invisible_fraction = wild(&mut rng, 0.0, 0.5);
        s.tone.mottle_dn = wild(&mut rng, 0.0, 6.0);
        s.degrade.blur_sigma_px = wild(&mut rng, 0.0, 4.0);
        s.degrade.noise_sigma_dn = wild(&mut rng, 0.0, 20.0);
        s.degrade.noise_signal_ratio = wild(&mut rng, 0.0, 0.2);
        s.degrade.curtain_count = rng.below(12) as u32;
        s.degrade.curtain_strength_dn = wild(&mut rng, 0.0, 30.0);
        s.degrade.gradient_x_dn = wild(&mut rng, -40.0, 40.0);
        s.degrade.gradient_y_dn = wild(&mut rng, -40.0, 40.0);
        s.bridge.target_bif = wild(&mut rng, 0.0, 1.0);
        let bw = wild(&mut rng, 1.0, 400.0);
        s.bridge.width_nm = (bw, bw + wild(&mut rng, 0.0, 600.0));
        let bd = wild(&mut rng, 1.0, 300.0);
        s.bridge.depth_nm = (bd, bd + wild(&mut rng, 0.0, 600.0));
        s.bridge.merged_fraction = wild(&mut rng, 0.0, 1.0);
        s.databar_px = rng.below(20) as usize;
        s.bits16 = rng.chance(0.3);
        s.supersample = 1 + rng.below(5) as u32;

        let made = run(&s);
        ok += made as usize;
        // 같은 설정을 다시 돌리면 같은 결과(또는 같은 오류)가 난다.
        if round % 16 == 0 {
            match (generate(&s), generate(&s)) {
                (Ok(a), Ok(b)) => assert!(a == b, "{round}번째 설정이 결정적이지 않다"),
                (Err(a), Err(b)) => assert_eq!(a, b),
                _ => panic!("{round}번째 설정이 한 번은 되고 한 번은 안 됐다"),
            }
        }
    }
    eprintln!("무작위 설정: 결과가 난 경우 {ok}/{total}");
    assert!(ok >= total / 4, "결과가 난 경우 {ok}/{total}");
}

#[test]
fn largest_common_size_works() {
    // 장비의 큰 영상 크기(3072x2048)와 데이터 바.
    let mut s = SynthSpec::preset(
        Preset::Degraded,
        Layout::Bonded,
        Case::Case2,
        17,
        3072,
        2048,
    );
    s.databar_px = 158;
    s.bits16 = true;
    let out = generate(&s).expect("큰 영상");
    check_basic(&s, &out);
    assert_eq!((out.gray8.w, out.gray8.h), (3072, 2206));
    assert!((out.truth.px_w_nm - 2.0).abs() < 1e-12);
    assert!(out.truth.grains.len() >= 60);
}
