//! 검토에서 "실제 이미지와 다르다"고 한 점을 고친 효과들이 설정대로 들어가고 답을 흐트러뜨리지
//! 않는지 본다: 약한 경계, grain 안에서 끝나는 쌍정 띠, 경계 쪽 pore, 재질 경계·pore에서 시작하는
//! 커튼, 사전 설정끼리 다른 효과 난수, 층 가장자리 밝기.

mod common;

use common::{first_split_label, quiet, spec_with};
use pg_synth::{Case, Layout, Preset, SynthSpec, Truth, VoidKind, generate, material};

#[test]
fn weak_boundaries_fill_the_gap_below_the_guarantee() {
    let base = |weak: f64| {
        spec_with(|s| {
            quiet(s);
            s.seed = 17;
            s.grain.mean_size_nm = 160.0;
            s.tone.range = (30.0, 220.0);
            s.tone.min_neighbor_diff_dn = 12.0;
            s.tone.invisible_fraction = 0.02;
            s.tone.weak_fraction = weak;
        })
    };
    let none = generate(&base(0.0)).unwrap().truth;
    let gap = |t: &Truth| {
        t.neighbor_pairs
            .iter()
            .filter(|p| p.diff_dn > 2.0 && p.diff_dn < 12.0)
            .count()
    };
    assert_eq!(gap(&none), 0, "약한 경계를 끄면 2~12 DN 쌍이 없다");
    assert!(none.neighbor_pairs.iter().all(|p| !p.weak));

    let t = generate(&base(0.2)).unwrap().truth;
    let weak: Vec<_> = t.neighbor_pairs.iter().filter(|p| p.weak).collect();
    let want = 0.2 * t.neighbor_pairs.len() as f64;
    assert!(
        weak.len() as f64 >= 0.5 * want && weak.len() as f64 <= want + 1.0,
        "약한 쌍 {}개, 요청 {want:.0}개",
        weak.len()
    );
    for p in &weak {
        assert!(
            p.diff_dn > 2.0 && p.diff_dn < 12.0,
            "약한 쌍 밝기 차 {}",
            p.diff_dn
        );
        assert!(!p.invisible && !p.across_bond);
    }
    // 약한 쌍의 밝기 차는 구간 안에 고르게 흩어진다(한 값에 몰리지 않는다).
    let lo = weak.iter().filter(|p| p.diff_dn < 7.0).count();
    let hi = weak.len() - lo;
    assert!(lo > 0 && hi > 0, "낮은 쪽 {lo}, 높은 쪽 {hi}");
    // 나머지 쌍은 보장을 지킨다.
    assert!(t.tone_guarantee_met);
    assert!(t.min_visible_diff_dn >= 12.0);
    for p in t.neighbor_pairs.iter().filter(|p| !p.weak && !p.invisible) {
        assert!(p.diff_dn >= 12.0);
    }
    // 약한 쌍은 기준 밝기 차에 따라 눈에 보이는 경계에서 빠진다.
    let (_, n_all) = t.visible_labels(2.5);
    let (_, n_12) = t.visible_labels(12.0);
    assert!(n_12 < n_all);
    // 번호 지도는 밝기와 상관없다.
    assert_eq!(t.labels, none.labels);
}

#[test]
fn twin_bands_can_end_inside_their_grain() {
    let run = |ends: f64| {
        let s = spec_with(|s| {
            quiet(s);
            s.seed = 23;
            s.grain.twin_fraction = 1.0;
            s.grain.twin_bands = (2, 3);
            s.grain.twin_width_nm = (30.0, 60.0);
            s.grain.twin_end_fraction = ends;
        });
        generate(&s).unwrap().truth
    };
    let through = run(0.0);
    let ended = run(1.0);
    let n = ended.grains.len();
    let w = ended.width;
    assert_eq!(
        first_split_label(&ended.labels.data, w, ended.scan_height, n),
        None,
        "번호 하나가 두 덩어리다"
    );
    // 띠가 끝난 자리에서 양옆 부모 조각이 이어져 부모 조각 grain이 준다.
    let pieces = |t: &Truth| t.grains.iter().filter(|g| !g.twin_band).count();
    assert!(
        pieces(&ended) < pieces(&through),
        "부모 조각 grain {} vs {}",
        pieces(&ended),
        pieces(&through)
    );
    // 띠 grain은 여전히 많다.
    assert!(ended.grains.iter().filter(|g| g.twin_band).count() > 50);
}

/// 화소 `(cx, cy)`에서 가장 가까운 grain 경계 화소(번호가 다른 4-이웃이 있는 Cu 화소)까지의 거리.
fn dist_to_boundary(t: &Truth, cx: f64, cy: f64, reach: i64) -> f64 {
    let (w, h) = (t.width as i64, t.scan_height as i64);
    let mut best = f64::INFINITY;
    for y in (cy as i64 - reach).max(1)..(cy as i64 + reach).min(h - 1) {
        for x in (cx as i64 - reach).max(1)..(cx as i64 + reach).min(w - 1) {
            let i = (y * w + x) as usize;
            let l = t.labels.data[i];
            if l == 0 {
                continue;
            }
            let wu = w as usize;
            let edge = [i - 1, i + 1, i - wu, i + wu]
                .iter()
                .any(|&j| t.labels.data[j] != l);
            if edge {
                let d = ((x as f64 + 0.5 - cx).powi(2) + (y as f64 + 0.5 - cy).powi(2)).sqrt();
                best = best.min(d);
            }
        }
    }
    best
}

#[test]
fn pores_gather_near_grain_boundaries_when_asked() {
    let median = |bias: f64| {
        let mut s = SynthSpec::preset(Preset::Normal, Layout::Single, Case::Case1, 31, 1024, 700);
        s.pores.density_per_um2 = 25.0;
        s.pores.boundary_bias = bias;
        let t = generate(&s).unwrap().truth;
        let mut d: Vec<f64> = t
            .voids
            .iter()
            .filter(|v| v.kind == VoidKind::Pore)
            .map(|v| dist_to_boundary(&t, v.center_px.0, v.center_px.1, 60))
            .collect();
        assert!(d.len() > 30, "pore {}개", d.len());
        d.sort_by(f64::total_cmp);
        d[d.len() / 2]
    };
    let (even, biased) = (median(0.0), median(0.9));
    assert!(
        biased < 0.8 * even,
        "경계까지 거리 중앙값: 쏠림 {biased:.1}px, 고르게 {even:.1}px"
    );
}

#[test]
fn anchored_thin_curtains_start_at_the_top_edge_or_below_pores() {
    let mut s = SynthSpec::preset(Preset::Normal, Layout::Bonded, Case::Case1, 41, 1024, 700);
    s.degrade.thin_curtain_anchor_fraction = 1.0;
    let t = generate(&s).unwrap().truth;
    let w = t.width;
    // 열마다 맨 위 재질 경계(재료가 처음 바뀌는 행).
    let top_edge = |x: usize| -> Option<f64> {
        let m0 = t.material.data[x];
        (1..t.scan_height)
            .find(|&y| t.material.data[y * w + x] != m0)
            .map(|y| y as f64)
    };
    let pores: Vec<_> = t
        .voids
        .iter()
        .filter(|v| v.kind == VoidKind::Pore)
        .collect();
    let thin: Vec<_> = t.curtains.iter().filter(|c| c.thin).collect();
    assert!(thin.len() > 100);
    let mut anchored = 0usize;
    for c in &thin {
        let col = (c.x_center_px.floor().max(0.0) as usize).min(w - 1);
        let at_edge = top_edge(col).is_some_and(|e| c.y_start_px >= e && c.y_start_px <= e + 2.0);
        let at_pore = pores.iter().any(|p| {
            (p.center_px.0 - c.x_center_px).abs() <= 0.6
                && c.y_start_px >= p.center_px.1
                && c.y_start_px <= p.center_px.1 + 2.0 * p.radius_px.1 + 1.0
        });
        anchored += (at_edge || at_pore) as usize;
    }
    assert!(
        anchored * 10 >= thin.len() * 9,
        "시작점이 맞는 커튼 {anchored}/{}",
        thin.len()
    );
}

#[test]
fn presets_do_not_share_effect_random_numbers() {
    // 같은 씨앗이라도 사전 설정마다 노출과 커튼 자리가 다르다(예전에는 같은 난수를 폭만 바꿔 썼다).
    let make = |p: Preset| {
        let s = SynthSpec::preset(p, Layout::Bonded, Case::Case1, 77, 640, 420);
        let t = generate(&s).unwrap().truth;
        let v = p.values();
        (
            (t.exposure_gain - 1.0) / v.gain_jitter,
            t.exposure_offset_dn / v.offset_jitter_dn,
            t,
        )
    };
    let (gc, oc, _) = make(Preset::Clean);
    let (gn, on, tn) = make(Preset::Normal);
    let (gd, od, td) = make(Preset::Degraded);
    assert!((gc - gn).abs() > 1e-6 || (oc - on).abs() > 1e-6);
    assert!((gn - gd).abs() > 1e-6 || (on - od).abs() > 1e-6);
    let xs = |t: &Truth| -> Vec<f64> {
        t.curtains
            .iter()
            .filter(|c| c.thin)
            .take(20)
            .map(|c| c.x_center_px)
            .collect()
    };
    assert_ne!(xs(&tn), xs(&td));
    // pad 치수는 같은 씨앗이면 사전 설정과 상관없이 같다(어긋남 크기는 사전 설정 값을 따른다).
    assert_eq!(tn.cd, td.cd);
}

#[test]
fn layer_edges_change_brightness_near_the_structure() {
    let mut s = SynthSpec::preset(Preset::Normal, Layout::Single, Case::Case1, 5, 900, 700);
    quiet(&mut s);
    s.exposure = Default::default();
    s.protective.texture_dn = 0.0;
    s.strata[0].edge_dn = 30.0;
    s.strata[0].edge_nm = 60.0;
    s.protective.bottom_dark_dn = 30.0;
    s.protective.bottom_dark_nm = 150.0;
    let out = generate(&s).unwrap();
    let t = &out.truth;
    let w = t.width;
    let x = w / 12;
    // 기판(층): 위 끝 바로 아래가 깊은 곳보다 밝다.
    let col: Vec<u8> = (0..t.scan_height)
        .map(|y| t.material.data[y * w + x])
        .collect();
    let top = col
        .iter()
        .position(|&m| m == material::LAYER)
        .expect("기판");
    let near = out.gray8.data[(top + 2) * w + x] as f64;
    let deep = out.gray8.data[(top + 60).min(t.scan_height - 1) * w + x] as f64;
    assert!(near - deep > 15.0, "기판 위 끝 {near}, 깊은 곳 {deep}");
    // 보호층: Cu 윗면 바로 위가 위쪽보다 어둡다(pad 가운데 열).
    let xc = t.width / 2;
    let colc: Vec<u8> = (0..t.scan_height)
        .map(|y| t.material.data[y * w + xc])
        .collect();
    let cu_top = colc.iter().position(|&m| m == material::CU).expect("Cu");
    let prot_rows: Vec<usize> = (0..cu_top)
        .filter(|&y| colc[y] == material::PROTECTIVE)
        .collect();
    let low = *prot_rows.last().expect("보호층");
    let (dark, up) = (
        out.gray8.data[(low - 4) * w + xc] as f64,
        out.gray8.data[(low - 80) * w + xc] as f64,
    );
    assert!(up - dark > 15.0, "보호층 아래 {dark}, 위 {up}");
}
