//! grain: 평균 넓이, 쌍정 띠의 비율과 폭, 이웃 밝기 차 보장, 보이지 않는 경계, 그림과 답의 일치.

mod common;

use std::collections::BTreeSet;

use common::{quiet, spec_with};
use pg_synth::{Case, Layout, Preset, SynthImage, SynthSpec, generate, material};

/// 쌍정과 넘김이 없는 깨끗한 설정.
fn plain(f: impl FnOnce(&mut SynthSpec)) -> SynthSpec {
    spec_with(|s| {
        s.grain.twin_fraction = 0.0;
        s.bridge.target_bif = 0.0;
        f(s);
    })
}

fn areas_nm2(out: &SynthImage) -> Vec<f64> {
    let a = out.truth.pixel_area_nm2();
    out.truth
        .grains
        .iter()
        .map(|g| g.pixels as f64 * a)
        .collect()
}

fn mean(v: &[f64]) -> f64 {
    v.iter().sum::<f64>() / v.len() as f64
}

fn cv(v: &[f64]) -> f64 {
    let m = mean(v);
    let var = v.iter().map(|x| (x - m) * (x - m)).sum::<f64>() / v.len() as f64;
    var.sqrt() / m
}

#[test]
fn mean_grain_area_matches_target() {
    for &(size, px, seed) in &[
        (300.0, 4.0, 1u64),
        (150.0, 4.0, 2),
        (500.0, 4.0, 3),
        (220.0, 6.0, 4),
    ] {
        for case in [Case::Case1, Case::Case2] {
            let spec = plain(|s| {
                s.grain.mean_size_nm = size;
                s.px_nm = px;
                s.seed = seed;
                s.case = case;
            });
            let out = generate(&spec).unwrap();
            let areas = areas_nm2(&out);
            let want = std::f64::consts::PI / 4.0 * size * size;
            let got = mean(&areas);
            assert!(
                (got / want - 1.0).abs() < 0.2,
                "크기 {size} nm, {case:?}: 평균 넓이 {got:.0} nm^2, 목표 {want:.0} nm^2"
            );
            // 쌍정이 없으면 grain 수는 Voronoi 조각 수와 같다.
            assert_eq!(out.truth.grains.len() as u32, out.truth.parents_total);
            assert_eq!(out.truth.parents_twinned, 0);
            assert!(out.truth.grains.iter().all(|g| !g.twin_band));
        }
    }
}

#[test]
fn size_spread_and_aspect_change_the_shapes() {
    let make = |spread: f64, aspect: f64| {
        plain(|s| {
            s.grain.mean_size_nm = 120.0;
            s.grain.size_spread = spread;
            s.grain.aspect = aspect;
            s.seed = 17;
        })
    };
    // 흩어짐이 크면 넓이의 변동 계수가 크다.
    let even = generate(&make(0.0, 1.0)).unwrap();
    let wild = generate(&make(1.0, 1.0)).unwrap();
    let (cv_even, cv_wild) = (cv(&areas_nm2(&even)), cv(&areas_nm2(&wild)));
    assert!(cv_even < 0.33, "고른 설정의 변동 계수 {cv_even}");
    assert!(cv_wild > cv_even + 0.1, "변동 계수 {cv_even} -> {cv_wild}");
    assert_eq!(even.truth.grains.len(), wild.truth.grains.len());

    // 세로로 긴 정도: grain을 둘러싼 상자의 높이/폭 평균이 aspect를 따라간다.
    let box_ratio = |out: &SynthImage| {
        let t = &out.truth;
        let n = t.grains.len();
        let mut b = vec![(usize::MAX, 0usize, usize::MAX, 0usize); n];
        for y in 0..t.scan_height {
            for x in 0..t.width {
                let l = t.labels.data[y * t.width + x];
                if l != 0 {
                    let e = &mut b[l as usize - 1];
                    e.0 = e.0.min(x);
                    e.1 = e.1.max(x);
                    e.2 = e.2.min(y);
                    e.3 = e.3.max(y);
                }
            }
        }
        let ratios: Vec<f64> = b
            .iter()
            .map(|e| ((e.3 - e.2 + 1) as f64 / (e.1 - e.0 + 1) as f64).ln())
            .collect();
        mean(&ratios).exp()
    };
    let round = box_ratio(&even);
    let tall = box_ratio(&generate(&make(0.3, 2.5)).unwrap());
    let flat = box_ratio(&generate(&make(0.3, 0.4)).unwrap());
    assert!((0.8..1.25).contains(&round), "둥근 설정의 높이/폭 {round}");
    assert!(tall > 1.8 && tall < 3.2, "세로로 긴 설정의 높이/폭 {tall}");
    assert!(flat < 0.6 && flat > 0.3, "가로로 긴 설정의 높이/폭 {flat}");
}

#[test]
fn twin_bands_follow_requested_fraction_and_width() {
    for (case, rot) in [(Case::Case1, 0.0), (Case::Case2, 1.2)] {
        let spec = spec_with(|s| {
            quiet(s);
            s.case = case;
            s.rotation_deg = rot;
            s.grain.mean_size_nm = 260.0;
            s.grain.twin_fraction = 0.4;
            s.grain.twin_bands = (1, 1);
            s.grain.twin_width_nm = (50.0, 90.0);
            s.bridge.target_bif = 0.0;
            s.seed = 31;
        });
        let out = generate(&spec).unwrap();
        let t = &out.truth;
        // 쌍정을 넣은 부모의 수는 pad마다 요청한 비율을 반올림한 값이다.
        let want = 0.4 * t.parents_total as f64;
        assert!(
            (t.parents_twinned as f64 - want).abs() <= 1.0,
            "{} / {}",
            t.parents_twinned,
            t.parents_total
        );
        // 띠가 보이는 부모의 비율도 요청값과 같다(띠는 씨앗을 지나므로 모두 보인다).
        let with_band: BTreeSet<u32> = t
            .grains
            .iter()
            .filter(|g| g.twin_band)
            .map(|g| g.parent)
            .collect();
        let frac = with_band.len() as f64 / t.parents_total as f64;
        assert!(
            (frac - 0.4).abs() < 0.03,
            "{case:?}: 띠가 보이는 부모 비율 {frac}"
        );

        let (w, h) = (t.width, t.scan_height);
        let mut measured = 0;
        let mut exact = 0;
        for g in t.grains.iter().filter(|g| g.twin_band) {
            let band = g.band.expect("띠 기록");
            // 폭은 요청 범위 안이다(화소 하한 3픽셀 = 12 nm보다 크므로 그대로다).
            assert!(
                band.width_nm >= 50.0 && band.width_nm <= 90.0,
                "띠 폭 {} nm",
                band.width_nm
            );
            let n = band.normal_px;
            assert!((n.0 * n.0 + n.1 * n.1 - 1.0).abs() < 1e-9);
            if g.pixels < 60 {
                continue;
            }
            // 띠 화소의 무게중심에서 법선 방향으로 양쪽으로 걸어 폭을 잰다.
            let (mut sx, mut sy, mut cnt) = (0.0, 0.0, 0.0);
            for y in 0..h {
                for x in 0..w {
                    if t.labels.data[y * w + x] == g.label {
                        sx += x as f64 + 0.5;
                        sy += y as f64 + 0.5;
                        cnt += 1.0;
                    }
                }
            }
            let (cx, cy) = (sx / cnt, sy / cnt);
            let at = |px: f64, py: f64| -> u32 {
                if px < 0.0 || py < 0.0 || px >= w as f64 || py >= h as f64 {
                    return 0;
                }
                t.labels.data[py.floor() as usize * w + px.floor() as usize]
            };
            if at(cx, cy) != g.label {
                continue;
            }
            let mut width = 0.0;
            for dir in [1.0, -1.0] {
                let mut s = 0.0;
                while at(cx + dir * n.0 * (s + 0.1), cy + dir * n.1 * (s + 0.1)) == g.label {
                    s += 0.1;
                }
                width += s;
            }
            // 잰 폭은 기록보다 클 수 없다. 띠가 부모 조각의 모서리에서 잘린 곳을 지나면 더 작게 나온다.
            assert!(
                width <= band.width_px + 1.6,
                "{case:?}: grain {} 띠 폭 {width:.1}px, 기록 {:.1}px",
                g.label,
                band.width_px
            );
            measured += 1;
            if (width - band.width_px).abs() <= 1.6 {
                exact += 1;
            }
        }
        assert!(measured >= 8, "{case:?}: 폭을 잰 띠가 {measured}개뿐이다");
        assert!(
            exact * 10 >= measured * 8,
            "{case:?}: 폭이 맞는 띠 {exact}/{measured}"
        );

        // 띠와 그 부모 조각은 밝기가 다르고, 같은 부모의 조각끼리는 밝기가 같다.
        for g in t.grains.iter().filter(|g| g.twin_band) {
            for other in t
                .grains
                .iter()
                .filter(|o| o.parent == g.parent && o.label != g.label)
            {
                if other.twin_band {
                    assert_eq!(other.tone, g.tone);
                } else {
                    assert!((other.tone - g.tone).abs() >= spec.tone.min_neighbor_diff_dn as f32);
                }
            }
        }
        // 띠가 하나인 부모는 조각이 많아야 둘이다.
        for &p in &with_band {
            let pieces = t
                .grains
                .iter()
                .filter(|g| g.parent == p && !g.twin_band)
                .count();
            assert!(pieces <= 2, "부모 {p}의 조각 {pieces}개");
        }
    }
}

#[test]
fn twin_bands_are_at_least_the_minimum_pixel_width() {
    let spec = spec_with(|s| {
        s.width = 480;
        s.height = 320;
        s.px_nm = 12.8;
        s.grain.twin_fraction = 0.5;
        s.grain.twin_width_nm = (10.0, 20.0); // 1~2픽셀밖에 안 되는 폭
        s.grain.twin_min_width_px = 3.0;
        s.case = Case::Case2;
    });
    let out = generate(&spec).unwrap();
    let bands: Vec<_> = out.truth.grains.iter().filter_map(|g| g.band).collect();
    assert!(bands.len() > 5);
    for b in bands {
        assert!(b.width_px >= 3.0 - 1e-9, "띠 폭 {}px", b.width_px);
    }
}

#[test]
fn clean_preset_keeps_every_neighbour_pair_apart() {
    // 깨끗한 사전 설정도 약한 경계(밝기 차 2.5~25 DN)를 조금 넣는다. 그 밖의 쌍은 25 DN 이상이다.
    let mut weak_total = 0usize;
    for seed in 1..=6u64 {
        for layout in [Layout::Single, Layout::Bonded] {
            let case = if seed % 2 == 0 {
                Case::Case1
            } else {
                Case::Case2
            };
            let spec = SynthSpec::preset(Preset::Clean, layout, case, seed, 768, 512);
            let out = generate(&spec).unwrap();
            let t = &out.truth;
            assert!(t.tone_guarantee_met);
            assert!(!t.neighbor_pairs.is_empty());
            for p in &t.neighbor_pairs {
                assert!(!p.invisible);
                if p.weak {
                    weak_total += 1;
                    assert!(p.diff_dn > 2.0 && p.diff_dn < 25.0, "약한 쌍 {}", p.diff_dn);
                    continue;
                }
                assert!(
                    p.diff_dn >= 25.0,
                    "seed {seed} {layout:?}: 쌍 ({}, {}) 밝기 차 {}",
                    p.a,
                    p.b,
                    p.diff_dn
                );
            }
            assert!(t.min_visible_diff_dn >= 25.0);
        }
    }
    assert!(weak_total > 0, "약한 쌍이 하나도 없다");
}

#[test]
fn invisible_boundary_fraction_is_near_the_request() {
    for &(fraction, seed) in &[(0.02, 5u64), (0.04, 6), (0.08, 7)] {
        let spec = plain(|s| {
            s.grain.mean_size_nm = 130.0;
            s.tone.min_neighbor_diff_dn = 12.0;
            s.tone.invisible_fraction = fraction;
            s.tone.invisible_max_diff_dn = 2.0;
            s.seed = seed;
        });
        let out = generate(&spec).unwrap();
        let t = &out.truth;
        let total = t.neighbor_pairs.len();
        assert!(total > 600);
        let invisible: Vec<_> = t.neighbor_pairs.iter().filter(|p| p.invisible).collect();
        let got = invisible.len() as f64 / total as f64;
        assert!(
            (got - fraction).abs() < 0.006,
            "요청 {fraction}, 실제 {got}"
        );
        for p in &t.neighbor_pairs {
            if p.invisible {
                assert!(p.diff_dn <= 2.0, "보이지 않는 쌍의 밝기 차 {}", p.diff_dn);
                assert!(!p.across_bond);
            } else {
                assert!(p.diff_dn >= 12.0, "보이는 쌍의 밝기 차 {}", p.diff_dn);
            }
        }
        assert!(t.min_neighbor_diff_dn <= 2.0);
        assert!(t.min_visible_diff_dn >= 12.0);
        // 보이는 경계만 남기면 보이지 않는 쌍마다 grain이 하나씩 준다.
        let (visible, count) = t.visible_labels(12.0);
        assert_eq!(count as usize, t.grains.len() - invisible.len());
        for p in &invisible {
            let ia = t.labels.data.iter().position(|&l| l == p.a).unwrap();
            let ib = t.labels.data.iter().position(|&l| l == p.b).unwrap();
            assert_eq!(visible.data[ia], visible.data[ib]);
        }
        // 기준을 2 DN보다 조금 크게만 잡아도 같은 결과다.
        assert_eq!(t.visible_labels(2.5).1, count);
    }
}

#[test]
fn noise_free_image_shows_the_recorded_tones() {
    for layout in [Layout::Bonded, Layout::Single] {
        let spec = spec_with(|s| {
            quiet(s);
            s.layout = layout;
            s.bridge.target_bif = 0.4;
            s.grain.twin_fraction = 0.3;
            s.misalign_nm = 120.0;
            s.seed = 12;
        });
        let out = generate(&spec).unwrap();
        let t = &out.truth;
        let (w, h) = (t.width, t.scan_height);
        let mut inner = 0usize;
        let mut off = 0usize;
        let mut seen = vec![false; t.grains.len()];
        for y in 1..h - 1 {
            for x in 1..w - 1 {
                let i = y * w + x;
                let l = t.labels.data[i];
                let m = t.material.data[i];
                // 둘레 8화소가 모두 같은 grain(같은 재료)인 안쪽 화소만 본다.
                let same = (y - 1..=y + 1).all(|yy| {
                    (x - 1..=x + 1).all(|xx| {
                        t.labels.data[yy * w + xx] == l && t.material.data[yy * w + xx] == m
                    })
                });
                if !same {
                    continue;
                }
                let v = out.gray8.data[i] as f32;
                if l != 0 {
                    let tone = t.grains[l as usize - 1].tone;
                    if (v - tone).abs() > 0.5 {
                        off += 1;
                    }
                    inner += 1;
                    seen[l as usize - 1] = true;
                } else if m == material::BARRIER {
                    assert_eq!(v, 225.0);
                }
            }
        }
        assert!(inner > 100_000);
        // 안쪽 화소의 밝기는 기록한 밝기와 같다. 화소 격자에서 끊긴 뾰족한 끝(부스러기) 바로 옆의
        // 몇 화소만 다를 수 있다.
        assert!(off * 20_000 <= inner, "기록과 다른 안쪽 화소 {off}/{inner}");
        // 거의 모든 grain에 안쪽 화소가 있다.
        let covered = seen.iter().filter(|&&b| b).count();
        assert!(covered * 10 >= seen.len() * 9, "{covered}/{}", seen.len());
        // 절연막의 고른 구역은 설정한 밝기다.
        assert_eq!(out.gray8.data[900 * w + 100], 72);
    }
}

#[test]
fn surround_setting_keeps_grains_off_the_dielectric_tone() {
    // barrier가 없으면 모든 가장자리 grain이 절연막(밝기 100)과 맞닿는다.
    let make = |min_diff: f64| {
        plain(|s| {
            s.barrier.enabled = false;
            s.dielectric.brightness = 100.0;
            s.dielectric.bond_line.visible = false;
            s.tone.range = (40.0, 220.0);
            s.tone.min_neighbor_diff_dn = 10.0;
            s.tone.surround_min_diff_dn = min_diff;
            s.grain.mean_size_nm = 200.0;
            s.seed = 44;
        })
    };
    let edge_tones = |out: &SynthImage| -> Vec<f32> {
        let t = &out.truth;
        let (w, h) = (t.width, t.scan_height);
        let mut edge = BTreeSet::new();
        for y in 1..h - 1 {
            for x in 1..w - 1 {
                let l = t.labels.data[y * w + x];
                if l == 0 {
                    continue;
                }
                for j in [
                    y * w + x - 1,
                    y * w + x + 1,
                    (y - 1) * w + x,
                    (y + 1) * w + x,
                ] {
                    if t.material.data[j] == material::DIELECTRIC {
                        edge.insert(l);
                    }
                }
            }
        }
        edge.iter()
            .map(|&l| t.grains[l as usize - 1].tone)
            .collect()
    };
    let kept = edge_tones(&generate(&make(20.0)).unwrap());
    assert!(kept.len() > 30);
    for tone in &kept {
        assert!((tone - 100.0).abs() >= 20.0, "가장자리 grain 밝기 {tone}");
    }
    // 끄면 절연막과 비슷한 밝기의 가장자리 grain이 생긴다.
    let free = edge_tones(&generate(&make(0.0)).unwrap());
    assert!(free.iter().any(|t| (t - 100.0).abs() < 20.0));
}
