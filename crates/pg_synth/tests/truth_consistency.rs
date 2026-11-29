//! 답의 일관성: 지도·마스크·윤곽·접합선·기록이 서로 맞는다.

mod common;

use std::collections::BTreeMap;

use common::{first_split_label, mask_vs_polygon, spec_with};
use pg_synth::{
    Case, CdTruth, Layout, Look, PadSide, Preset, SynthImage, SynthSpec, WallSide, generate,
    material,
};

fn check_truth(spec: &SynthSpec, out: &SynthImage) {
    let t = &out.truth;
    let (w, h) = (t.width, t.height);
    let scan = t.scan_height;
    let tag = format!("{:?} {:?} seed {}", spec.layout, spec.case, spec.seed);
    assert_eq!((out.gray8.w, out.gray8.h), (w, h), "{tag}");
    assert_eq!((t.labels.w, t.labels.h), (w, h), "{tag}");
    assert_eq!(h, spec.height + spec.databar_px, "{tag}");
    assert_eq!(scan, spec.height, "{tag}");
    assert_eq!(t.layout, spec.layout);
    assert_eq!(t.case, spec.case);

    // 번호 지도의 0이 아닌 화소 = Cu 마스크 = 재료 지도의 Cu.
    for i in 0..w * h {
        let cu = t.cu_mask.data[i];
        assert!(cu <= 1);
        assert_eq!(t.labels.data[i] != 0, cu == 1, "{tag}: 화소 {i}");
        assert_eq!(
            t.material.data[i] == material::CU,
            cu == 1,
            "{tag}: 화소 {i}"
        );
        assert_eq!(
            t.material.data[i] == material::BARRIER,
            t.barrier_mask.data[i] == 1,
            "{tag}: 화소 {i}"
        );
        // barrier 마스크는 Cu와 겹치지 않는다.
        assert!(!(cu == 1 && t.barrier_mask.data[i] == 1), "{tag}: 화소 {i}");
        assert_eq!(
            t.material.data[i] == material::DATABAR,
            i >= w * scan,
            "{tag}"
        );
    }

    // 구멍: pore 화소는 Cu 화소, 턱 모서리 틈 화소는 Cu 밖이다.
    let mut void_px = 0usize;
    for y in 0..scan {
        for x in 0..w {
            let i = y * w + x;
            if t.void_mask.data[i] == 0 {
                continue;
            }
            void_px += 1;
            let (px, py) = (x as f64 + 0.5, y as f64 + 0.5);
            let near_pore = t.voids.iter().any(|v| {
                v.kind == pg_synth::VoidKind::Pore
                    && ((px - v.center_px.0) / (v.radius_px.0 + 1.0)).powi(2)
                        + ((py - v.center_px.1) / (v.radius_px.1 + 1.0)).powi(2)
                        < 1.0
            });
            assert_eq!(
                t.cu_mask.data[i], near_pore as u8,
                "{tag}: 구멍 화소 ({x}, {y})"
            );
        }
    }
    if t.voids.is_empty() {
        assert_eq!(void_px, 0, "{tag}");
    }
    assert!(t.void_mask.data[w * scan..].iter().all(|&v| v == 0));

    // 윤곽 다각형을 화소 중심 기준으로 채운 것과 Cu 마스크가 일치한다.
    // 화소 중심이 윤곽선 위에 정확히 놓인 화소만 다를 수 있다.
    let (_, real) = mask_vs_polygon(&t.cu_mask.data, &t.cu_outline, w, h);
    assert_eq!(real, 0, "{tag}: 윤곽과 Cu 마스크가 다르다");

    match spec.layout {
        Layout::Bonded => {
            let up = t.upper_mask.as_ref().expect("위 pad 마스크");
            let low = t.lower_mask.as_ref().expect("아래 pad 마스크");
            let line = t.bond_line.expect("접합선");
            assert!(t.surface_line.is_none());
            let mut n_up = 0usize;
            let mut n_low = 0usize;
            for y in 0..h {
                for x in 0..w {
                    let i = y * w + x;
                    let (u, l) = (up.data[i], low.data[i]);
                    // 위·아래 마스크는 겹치지 않고 합이 Cu 마스크다.
                    assert_eq!(u + l, t.cu_mask.data[i], "{tag}: ({x}, {y})");
                    // 접합선이 위·아래 마스크를 가른다.
                    let dy = (y as f64 + 0.5) - line.y_at(x as f64 + 0.5);
                    if u == 1 {
                        assert!(
                            dy < 1e-6,
                            "{tag}: 위 마스크 화소 ({x}, {y})가 접합선 아래에 있다"
                        );
                        n_up += 1;
                    }
                    if l == 1 {
                        assert!(
                            dy > -1e-6,
                            "{tag}: 아래 마스크 화소 ({x}, {y})가 접합선 위에 있다"
                        );
                        n_low += 1;
                    }
                }
            }
            if n_up == 0 || n_low == 0 {
                // pad가 영상 밖으로 많이 나간 설정에서는 한쪽이 안 보일 수 있다.
                assert!(
                    spec.center_frac != (0.5, 0.5),
                    "{tag}: 한쪽 pad가 보이지 않는다"
                );
            }
            // pad별 윤곽도 pad별 마스크와 맞는다.
            for (mask, outline) in [
                (up, t.upper_outline.as_ref()),
                (low, t.lower_outline.as_ref()),
            ] {
                let outline = outline.expect("pad 윤곽");
                assert_eq!(outline.len(), 4);
                let (_, real) = mask_vs_polygon(&mask.data, outline, w, h);
                assert_eq!(real, 0, "{tag}: pad 윤곽과 pad 마스크가 다르다");
            }
            assert_eq!(t.sidewalls.len(), 4);
            for s in &t.sidewalls {
                // 옆벽의 접합면 쪽 끝은 접합선 위에 있다.
                assert!((s.near.1 - line.y_at(s.near.0)).abs() < 1e-6, "{tag}");
                let above = s.far.1 < line.y_at(s.far.0);
                assert_eq!(above, s.pad == PadSide::Upper, "{tag}");
            }
            assert_eq!(
                t.cd,
                CdTruth::Bonded {
                    upper_nm: spec.upper.width_nm,
                    lower_nm: spec.lower.width_nm
                }
            );
            let (xa, xb) = t.overlap_px.expect("겹침 구간");
            assert!(xb > xa);
            // 실제 접합면은 접합선 직선에서 물결 진폭 안에 있다.
            let iface = t.bond_interface_px.as_ref().expect("실제 접합면");
            assert_eq!(iface.len(), w);
            let amp = spec.bond.wave_amplitude_px;
            for (x, &y) in iface.iter().enumerate() {
                assert!(
                    (y - line.y_at(x as f64 + 0.5)).abs() <= amp + 1e-6,
                    "{tag}: 열 {x}의 접합면"
                );
            }
            // 접합면을 넘은 grain은 넘김 목록에 있는 grain과 정확히 같다.
            let mut listed: Vec<u32> = t.bridges.iter().map(|b| b.label).collect();
            listed.sort_unstable();
            listed.dedup();
            let spanning: Vec<u32> = t
                .grains
                .iter()
                .filter(|g| g.spans_bond)
                .map(|g| g.label)
                .collect();
            assert_eq!(spanning, listed, "{tag}: 넘은 grain과 넘김 목록이 다르다");
        }
        Layout::Single => {
            assert!(t.upper_mask.is_none() && t.lower_mask.is_none());
            assert!(t.bond_line.is_none() && t.overlap_px.is_none());
            assert!(t.upper_outline.is_none() && t.lower_outline.is_none());
            let line = t.surface_line.expect("윗면 직선");
            assert_eq!(t.cu_outline.len(), 4);
            assert_eq!(t.sidewalls.len(), 2);
            for s in &t.sidewalls {
                assert_eq!(s.pad, PadSide::Single);
                assert!((s.near.1 - line.y_at(s.near.0)).abs() < 1e-6, "{tag}");
                assert!(s.far.1 > line.y_at(s.far.0), "{tag}");
            }
            // Cu는 모두 윗면 아래에 있고, 보호층은 모두 윗면 위에 있다.
            for y in 0..scan {
                for x in 0..w {
                    let i = y * w + x;
                    let dy = (y as f64 + 0.5) - line.y_at(x as f64 + 0.5);
                    if t.cu_mask.data[i] == 1 {
                        assert!(dy > -1e-6, "{tag}");
                    }
                    if t.material.data[i] == material::PROTECTIVE
                        || t.material.data[i] == material::ABOVE
                    {
                        assert!(dy < 1e-6, "{tag}");
                    }
                }
            }
            assert_eq!(
                t.cd,
                CdTruth::Single {
                    top_width_nm: spec.single.width_nm
                }
            );
            assert!(t.bridges.is_empty());
        }
    }
    let lefts = t
        .sidewalls
        .iter()
        .filter(|s| s.side == WallSide::Left)
        .count();
    assert_eq!(lefts * 2, t.sidewalls.len());
    for s in &t.sidewalls {
        // 옆벽의 양 끝은 윤곽의 꼭짓점이다.
        for p in [s.near, s.far] {
            assert!(
                t.cu_outline
                    .iter()
                    .any(|q| (q.0 - p.0).abs() < 1e-9 && (q.1 - p.1).abs() < 1e-9),
                "{tag}: 옆벽 끝점이 윤곽에 없다"
            );
        }
    }

    // 화소의 실제 크기.
    assert_eq!(t.px_w_nm, spec.px_nm);
    match spec.case {
        Case::Case1 => assert_eq!(t.px_h_nm, spec.px_nm),
        Case::Case2 => {
            let sin52 = (52.0f64).to_radians().sin();
            assert!((t.px_h_nm - spec.px_nm / sin52).abs() < 1e-9);
        }
    }

    // grain 기록.
    let n = t.grains.len();
    assert!(n >= 1);
    let mut pixels = vec![0u32; n + 1];
    for &l in &t.labels.data {
        assert!((l as usize) <= n, "{tag}: 번호 {l}가 grain 수를 넘는다");
        pixels[l as usize] += 1;
    }
    // 노출(gain, offset)을 넣은 뒤의 범위. 노출 흔들기가 없으면 설정 그대로다.
    let (lo, hi) = t.tone_range;
    if spec.exposure.gain_jitter == 0.0 && spec.exposure.offset_jitter_dn == 0.0 {
        assert_eq!(t.tone_range, spec.tone.range);
        assert_eq!((t.exposure_gain, t.exposure_offset_dn), (1.0, 0.0));
    }
    for (k, g) in t.grains.iter().enumerate() {
        assert_eq!(g.label as usize, k + 1);
        assert_eq!(g.pixels, pixels[k + 1], "{tag}: grain {}", k + 1);
        assert!(g.pixels > 0, "{tag}: 화소가 없는 grain {}", k + 1);
        assert!(
            g.tone as f64 >= lo - 1e-3 && g.tone as f64 <= hi + 1e-3,
            "{tag}: 밝기 {}",
            g.tone
        );
        assert!(g.parent >= 1 && g.parent <= t.parents_total);
        assert_eq!(g.twin_band, g.band.is_some());
        if spec.layout == Layout::Single {
            assert_eq!(g.pad, PadSide::Single);
            assert!(!g.spans_bond);
        } else {
            assert_ne!(g.pad, PadSide::Single);
        }
    }
    assert!(t.parents_twinned <= t.parents_total);
    // 번호 하나는 한 덩어리다.
    assert_eq!(first_split_label(&t.labels.data, w, h, n), None, "{tag}");

    // 이웃 쌍: 번호 지도에서 다시 센 것과 같다.
    let mut edges: BTreeMap<(u32, u32), u32> = BTreeMap::new();
    for y in 0..h {
        for x in 0..w {
            let a = t.labels.data[y * w + x];
            if a == 0 {
                continue;
            }
            let mut add = |b: u32| {
                if b != 0 && b != a {
                    *edges.entry((a.min(b), a.max(b))).or_insert(0) += 1;
                }
            };
            if x + 1 < w {
                add(t.labels.data[y * w + x + 1]);
            }
            if y + 1 < h {
                add(t.labels.data[(y + 1) * w + x]);
            }
        }
    }
    assert_eq!(t.neighbor_pairs.len(), edges.len(), "{tag}");
    let mut min_all = f32::INFINITY;
    let mut min_visible = f32::INFINITY;
    for (p, (&key, &count)) in t.neighbor_pairs.iter().zip(edges.iter()) {
        assert_eq!((p.a, p.b), key, "{tag}");
        assert_eq!(p.edge_px, count, "{tag}");
        let diff = (t.grains[p.a as usize - 1].tone - t.grains[p.b as usize - 1].tone).abs();
        assert_eq!(p.diff_dn, diff, "{tag}");
        min_all = min_all.min(diff);
        assert!(
            !(p.invisible && p.weak),
            "{tag}: 보이지 않는 쌍이면서 약한 쌍"
        );
        if p.weak {
            // 약한 쌍: 보이지 않는 쌍의 상한보다 크고 보장값보다 작다.
            assert!(
                (diff as f64) > spec.tone.invisible_max_diff_dn
                    && (diff as f64) < spec.tone.min_neighbor_diff_dn,
                "{tag}: 약한 쌍 ({}, {})의 밝기 차 {diff}",
                p.a,
                p.b
            );
            assert!(!p.across_bond, "{tag}: 접합선을 건너는 약한 쌍");
        }
        if !p.invisible && !p.weak {
            min_visible = min_visible.min(diff);
        }
    }
    assert_eq!(t.min_neighbor_diff_dn, min_all);
    assert_eq!(t.min_visible_diff_dn, min_visible);
    if t.tone_guarantee_met && !t.neighbor_pairs.is_empty() {
        assert!(
            min_visible as f64 >= spec.tone.min_neighbor_diff_dn,
            "{tag}: 보장한 쌍의 최소 밝기 차 {min_visible}"
        );
    }

    // 밝기 차 기준 0은 아무것도 합치지 않는다. 아주 큰 기준은 맞닿은 grain을 모두 합친다.
    let (same, count) = t.visible_labels(0.0);
    assert_eq!(count as usize, n);
    assert_eq!(same.data, t.labels.data);
    let (all, merged) = t.visible_labels(1.0e6);
    assert!(merged >= 1 && merged as usize <= n);
    for i in 0..w * h {
        assert_eq!(all.data[i] != 0, t.labels.data[i] != 0);
    }
    let mut first = vec![usize::MAX; n + 1];
    for (i, &l) in t.labels.data.iter().enumerate() {
        if first[l as usize] == usize::MAX {
            first[l as usize] = i;
        }
    }
    for p in &t.neighbor_pairs {
        let (ia, ib) = (first[p.a as usize], first[p.b as usize]);
        assert_eq!(
            all.data[ia], all.data[ib],
            "{tag}: 맞닿은 grain이 합쳐지지 않았다"
        );
    }
}

#[test]
fn presets_are_consistent() {
    let mut seed = 100;
    for preset in Preset::all() {
        for look in Look::all() {
            for layout in [Layout::Single, Layout::Bonded] {
                for case in [Case::Case1, Case::Case2] {
                    seed += 1;
                    let mut spec =
                        SynthSpec::preset_with_look(preset, look, layout, case, seed, 480, 320);
                    spec.databar_px = 20;
                    let out = generate(&spec).unwrap();
                    check_truth(&spec, &out);
                }
            }
        }
    }
}

#[test]
fn default_size_is_consistent() {
    let spec = SynthSpec::preset(Preset::Normal, Layout::Bonded, Case::Case1, 77, 1536, 1024);
    let out = generate(&spec).unwrap();
    check_truth(&spec, &out);
    assert!(out.truth.grains.len() > 60);
}

#[test]
fn rotated_misaligned_and_unequal_pads_are_consistent() {
    for (k, &rot) in [-2.0, -0.7, 0.4, 2.0].iter().enumerate() {
        let spec = spec_with(|s| {
            s.seed = 40 + k as u64;
            s.width = 640;
            s.height = 420;
            s.px_nm = 9.0;
            s.rotation_deg = rot;
            s.misalign_nm = if k % 2 == 0 { 260.0 } else { -180.0 };
            s.upper.width_nm = 2600.0;
            s.upper.height_nm = 650.0;
            s.upper.sidewall_deg = 80.0;
            s.lower.width_nm = 3100.0;
            s.lower.height_nm = 900.0;
            s.lower.sidewall_deg = 88.0;
            s.case = if k < 2 { Case::Case1 } else { Case::Case2 };
            s.bridge.target_bif = 0.4;
            s.center_frac = (0.47, 0.52);
        });
        let out = generate(&spec).unwrap();
        check_truth(&spec, &out);
        let line = out.truth.bond_line.unwrap();
        assert!((line.slope - rot.to_radians().tan()).abs() < 1e-9);
    }
}

#[test]
fn single_pad_rotated_is_consistent() {
    let spec = spec_with(|s| {
        s.layout = Layout::Single;
        s.width = 600;
        s.height = 400;
        s.px_nm = 8.0;
        s.rotation_deg = 1.3;
        s.single.sidewall_deg = 82.0;
        s.center_frac = (0.5, 0.6);
        s.seed = 8;
    });
    let out = generate(&spec).unwrap();
    check_truth(&spec, &out);
    // 보호층과 그 위 배경이 모두 있다.
    let m = &out.truth.material.data;
    assert!(m.contains(&material::PROTECTIVE));
    assert!(m.contains(&material::ABOVE));
    assert!(m.contains(&material::BARRIER));
    assert!(m.contains(&material::DIELECTRIC));
}

#[test]
fn pad_partly_outside_the_image_is_consistent() {
    for &(cx, cy) in &[(0.05, 0.5), (0.95, 0.4), (0.5, 0.05), (0.5, 0.98)] {
        let spec = spec_with(|s| {
            s.width = 480;
            s.height = 320;
            s.px_nm = 12.0;
            s.center_frac = (cx, cy);
            s.bridge.target_bif = 0.3;
            s.seed = 21;
        });
        let out = generate(&spec).unwrap();
        check_truth(&spec, &out);
    }
}
