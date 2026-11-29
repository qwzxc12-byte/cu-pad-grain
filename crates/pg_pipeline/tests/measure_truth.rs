//! 흐름이 측정을 바꾸지 않는지: 답의 번호 지도와 답의 영역을 넣은 값이 pg_measure를 직접 부른 값과 같다.
//! CASE 2의 세로 보정이 한 번만 들어가는지.

mod common;

use common::{bond_of, regions_of, synth};
use pg_measure::{
    DEFAULT_LINES_PER_DIR, Dir, Scale, bond_metrics, ecd, intercepts, min_bridge_width_nm,
    split_mask_at_line, test_lines,
};
use pg_pipeline::{Missing, PadPart, Regions, Settings, measure_labels};
use pg_synth::{Case, Layout, Preset, SynthSpec, case2_height_factor, generate};

fn direct_lines(region: &pg_img::Mask) -> Vec<pg_measure::TestLine> {
    let mut lines = test_lines(region, Dir::Horizontal, DEFAULT_LINES_PER_DIR);
    lines.extend(test_lines(region, Dir::Vertical, DEFAULT_LINES_PER_DIR));
    lines
}

#[test]
fn single_pad_truth_matches_direct_pg_measure() {
    let s = synth(Preset::Clean, Layout::Single, Case::Case1, 11, 384, 256);
    let t = &s.truth;
    let settings = Settings::default();
    let regions = regions_of(&s);
    let m = measure_labels(
        &t.labels, &regions, None, t.px_w_nm, t.px_h_nm, &settings, None,
    )
    .unwrap();
    assert!(m.bond.is_none());
    let part = m.part(PadPart::Single).unwrap();

    let scale = Scale::new(t.px_w_nm, t.px_h_nm).unwrap();
    let lines = direct_lines(&t.cu_mask);
    let ir = intercepts(&t.labels, &t.cu_mask, None, &scale, &lines, 4).unwrap();
    let e = ecd(&t.labels, &t.cu_mask, None, &scale).unwrap();

    assert_eq!(part.intercepts, ir);
    assert_eq!(part.mean_intercept_nm.value, ir.mean_nm);
    assert!(part.mean_intercept_nm.value.is_some());
    assert_eq!(part.mean_ecd_nm.value, e.mean_ecd_nm);
    assert_eq!(part.uncut_grain_count, e.uncut_count);
    assert_eq!(part.grain_count, e.grains.len());
    assert_eq!(part.ecd_sum_nm, e.uncut_ecd_sum_nm);
    for (a, b) in part.grains.iter().zip(&e.grains) {
        assert_eq!(
            (a.label, a.source_label, a.area_px, a.cut),
            (b.label, b.label, b.area_px, b.cut)
        );
        assert_eq!(a.ecd_nm, b.ecd_nm);
    }
}

#[test]
fn bonded_pair_truth_matches_direct_pg_measure() {
    let s = synth(Preset::Normal, Layout::Bonded, Case::Case1, 5, 384, 256);
    let t = &s.truth;
    let settings = Settings::default();
    let regions = regions_of(&s);
    let line = bond_of(&s).unwrap();
    let m = measure_labels(
        &t.labels,
        &regions,
        Some(&line),
        t.px_w_nm,
        t.px_h_nm,
        &settings,
        None,
    )
    .unwrap();

    // 직접 계산: 위·아래 마스크를 접합선에서 다듬고, 자르지 않은 번호 지도로 잰다.
    let upper = split_mask_at_line(t.upper_mask.as_ref().unwrap(), &line)
        .unwrap()
        .0;
    let lower = split_mask_at_line(t.lower_mask.as_ref().unwrap(), &line)
        .unwrap()
        .1;
    let scale = Scale::new(t.px_w_nm, t.px_h_nm).unwrap();
    let min_bridge = min_bridge_width_nm(settings.min_bridge_nm, t.px_w_nm);
    let bm = bond_metrics(&t.labels, &upper, &lower, None, &line, &scale, min_bridge).unwrap();
    let bond = m.bond.as_ref().unwrap();
    assert_eq!(bond.metrics, bm);
    assert_eq!(bond.min_bridge_nm, min_bridge);
    assert_eq!(bond.bif.value, bm.bif);
    assert_eq!(bond.gpd.value, bm.gpd);

    for (part, mask) in [(PadPart::Upper, &upper), (PadPart::Lower, &lower)] {
        let p = m.part(part).unwrap();
        let lines = direct_lines(mask);
        let ir = intercepts(&t.labels, mask, None, &scale, &lines, 4).unwrap();
        let e = ecd(&t.labels, mask, None, &scale).unwrap();
        // 번호는 자른 지도의 번호라 다르지만 경계 위치와 수치는 같아야 한다.
        assert_eq!(p.intercepts.horizontal, ir.horizontal, "{part:?}");
        assert_eq!(p.intercepts.vertical, ir.vertical, "{part:?}");
        assert_eq!(p.mean_intercept_nm.value, ir.mean_nm, "{part:?}");
        assert_eq!(p.mean_ecd_nm.value, e.mean_ecd_nm, "{part:?}");
        assert_eq!(p.uncut_grain_count, e.uncut_count, "{part:?}");
        let areas: Vec<u64> = p.grains.iter().map(|g| g.area_px).collect();
        let direct: Vec<u64> = e.grains.iter().map(|g| g.area_px).collect();
        assert_eq!(areas, direct, "{part:?}");
        let sources: Vec<u32> = p.grains.iter().map(|g| g.source_label).collect();
        let direct_labels: Vec<u32> = e.grains.iter().map(|g| g.label).collect();
        assert_eq!(sources, direct_labels, "{part:?}");
    }
    // 자른 지도: 위 조각과 아래 조각의 번호가 다르다.
    let cut = m.cut_labels.as_ref().unwrap().to_labels();
    assert_eq!(
        m.cut_pieces.len() as u32,
        cut.data.iter().copied().max().unwrap()
    );
}

#[test]
fn shallow_straddler_filter_recomputes_bif_and_gpd() {
    // 걸친 grain이 꼭 있게 목표 BIF를 직접 준다(사전 설정 값에 기대지 않는다).
    let mut spec = SynthSpec::preset(Preset::Normal, Layout::Bonded, Case::Case1, 5, 384, 256);
    spec.databar_px = 0;
    spec.bridge.target_bif = 0.4;
    let s = generate(&spec).unwrap();
    let t = &s.truth;
    let regions = regions_of(&s);
    let line = bond_of(&s).unwrap();
    let run = |depth: u32| {
        let settings = Settings {
            bridge_min_depth_px: depth,
            ..Settings::default()
        };
        measure_labels(
            &t.labels,
            &regions,
            Some(&line),
            t.px_w_nm,
            t.px_h_nm,
            &settings,
            None,
        )
        .unwrap()
        .bond
        .unwrap()
    };
    let raw = run(0);
    assert!(raw.shallow.is_empty());
    assert!(raw.metrics.depth_count > 0, "답에 걸친 grain이 있어야 한다");
    for depth in [1u32, 2, 4] {
        let f = run(depth);
        let limit = f64::from(depth) * t.px_h_nm * (1.0 + 1e-9);
        // 남은 grain은 모두 깊고, 뺀 grain은 모두 얕다. 둘을 합치면 원래 목록이다.
        assert!(f.metrics.straddlers.iter().all(|g| g.depth_nm > limit));
        assert!(f.shallow.iter().all(|g| g.grain.depth_nm <= limit));
        assert_eq!(
            f.metrics.depth_count + f.shallow.len(),
            raw.metrics.depth_count
        );
        let cols: usize = f.metrics.bridges.iter().map(|b| b.x_end - b.x_start).sum();
        assert_eq!(cols, f.metrics.bridge_cols);
        let removed: usize = f
            .shallow
            .iter()
            .flat_map(|g| &g.bridges)
            .map(|b| b.x_end - b.x_start)
            .sum();
        assert_eq!(cols + removed, raw.metrics.bridge_cols);
        assert_eq!(f.metrics.overlap_cols, raw.metrics.overlap_cols);
        assert_eq!(
            f.bif.value,
            Some(f.metrics.bridge_cols as f64 / f.metrics.overlap_cols as f64)
        );
        assert_eq!(f.metrics.d_max_nm, raw.metrics.d_max_nm);
    }
    // 아주 깊게 잡으면 걸친 grain이 하나도 남지 않는다: BIF 0, GPD 미산출(걸친 grain 없음).
    let none = run(1000);
    assert_eq!(none.bif.value, Some(0.0));
    assert_eq!(none.gpd.value, None);
    assert_eq!(none.gpd.missing, Some(Missing::NoStraddlers));
}

#[test]
fn case2_vertical_correction_is_applied_once() {
    let s = synth(Preset::Clean, Layout::Single, Case::Case1, 21, 384, 256);
    let t = &s.truth;
    let settings = Settings::default();
    let regions = regions_of(&s);
    let k = 1.0 / case2_height_factor();
    let base = measure_labels(&t.labels, &regions, None, 10.0, 10.0, &settings, None).unwrap();
    let tall = measure_labels(&t.labels, &regions, None, 10.0, 10.0 * k, &settings, None).unwrap();
    let a = base.part(PadPart::Single).unwrap();
    let b = tall.part(PadPart::Single).unwrap();
    let rel = |x: f64, y: f64| ((x - y) / y).abs();
    let h0 = a.mean_horizontal_nm.value.unwrap();
    let h1 = b.mean_horizontal_nm.value.unwrap();
    let v0 = a.mean_vertical_nm.value.unwrap();
    let v1 = b.mean_vertical_nm.value.unwrap();
    assert_eq!(h0, h1, "가로는 그대로");
    assert!(
        rel(v1, v0 * k) < 1e-12,
        "세로는 정확히 1/sin52배: {v0} {v1}"
    );
    assert!(rel(v1 / v0, 1.0 / 0.788_010_753_606_722) < 1e-9);
    for (g0, g1) in a.grains.iter().zip(&b.grains) {
        assert!(rel(g1.ecd_nm, g0.ecd_nm * k.sqrt()) < 1e-12);
    }
    assert!(
        rel(
            b.mean_ecd_nm.value.unwrap(),
            a.mean_ecd_nm.value.unwrap() * k.sqrt()
        ) < 1e-12
    );
    // 보정이 두 번 들어갔다면 1.62배가 된다.
    assert!(v1 / v0 < 1.3);
}

#[test]
fn reports_missing_values_with_reasons() {
    // 가로로 얇은 띠(높이 5화소): 세로선은 있으나 Cu 구간이 최소 길이(6)보다 짧다.
    let w = 60;
    let h = 30;
    let region = common::rect_mask(w, h, 5, 10, 55, 15);
    let mut labels = pg_img::Labels::new(w, h);
    for y in 10..15 {
        for x in 5..55 {
            labels.set(x, y, 1 + (x as u32 - 5) / 10);
        }
    }
    let settings = Settings {
        min_run_px: 6,
        ..Settings::default()
    };
    let m = measure_labels(
        &labels,
        &Regions::new(region),
        None,
        5.0,
        5.0,
        &settings,
        None,
    )
    .unwrap();
    let p = m.part(PadPart::Single).unwrap();
    assert!(p.mean_horizontal_nm.value.is_some());
    assert_eq!(p.mean_vertical_nm.missing, Some(Missing::NoCuRuns));
    assert_eq!(p.mean_intercept_nm.missing, Some(Missing::NoCuRuns));
    assert_eq!(p.mean_intercept_nm.value, None);
    assert!(p.mean_ecd_nm.value.is_some());
}
