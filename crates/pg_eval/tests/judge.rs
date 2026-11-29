//! 판정용 테스트: 조정에 쓰지 않은 씨앗(1000 이상)과 직접 만든 작은 지도로 완료 기준 가운데
//! "정확히 맞아야 하는 것"을 확인한다.
//!
//! - 손으로 계산한 지도에서 절편 수와 평균 절편, ECD가 정확히 맞는다(`pg_measure`와 분석 흐름의 측정 단계 둘 다).
//! - 같은 입력·설정으로 여러 번, 스레드 수를 바꿔 돌려도 grain 지도와 수치가 같다.
//! - CASE 2의 세로 보정은 한 번만 들어간다(같은 구조를 CASE 1과 CASE 2로 찍어 nm 값을 견준다).
//! - 답(Truth)을 쓰지 않는 분석 경로만으로 결과가 나온다(영상과 윤곽만 넘긴다).
//!
//! 정확도 수치(평균 절편·ECD·BIF·GPD 오차, 옆벽·접합선 오차)는 `examples/judge_table.rs`로 잰다.
//! 합격선에 못 미치는 항목이 있어 여기서 단정하지 않는다.

use pg_img::{Gray8, Labels, Mask};
use pg_measure::{Dir, EndKind, Scale, TestLine, ecd, intercepts};
use pg_pipeline::{
    AnalysisInput, BondLine, PadPart, Regions, RunOptions, Settings, analyze_fresh, measure_labels,
};
use pg_synth::{Case, Layout, Preset, SynthSpec, generate};

fn close(a: f64, b: f64) {
    assert!((a - b).abs() <= 1e-12 * b.abs().max(1.0), "{a} != {b}");
}

/// 20 x 14 영상 안의 14 x 10 pad(x 3..17, y 2..12). 영상 테두리에 닿지 않는다.
///
/// ```text
/// y 2..6  : 1 1 1 1 1 2 2 2 2 2 2 2 2 2
/// y 6..8  : 1 1 1 1 1 3 3 3 3 3 3 3 3 3
/// y 8..10 : 1 1 1 1 1 3 3 3 4 4 4 3 3 3
/// y 10..12: 1 1 1 1 1 3 3 3 3 3 3 3 3 3
///           x=3       8     11    14   16
/// ```
fn hand_map() -> (Labels, Mask) {
    let (w, h) = (20, 14);
    let mut labels = Labels::new(w, h);
    let mut region = Mask::new(w, h);
    for y in 2..12 {
        for x in 3..17 {
            region.set(x, y, 1);
            let l = if x < 8 {
                1
            } else if y < 6 {
                2
            } else if (11..14).contains(&x) && (8..10).contains(&y) {
                4
            } else {
                3
            };
            labels.set(x, y, l);
        }
    }
    (labels, region)
}

fn line(dir: Dir, pos: usize, order: usize) -> TestLine {
    TestLine { dir, pos, order }
}

#[test]
fn hand_map_intercept_counts_and_means_are_exact() {
    let (labels, region) = hand_map();
    let scale = Scale::new(3.0, 5.0).unwrap();
    let lines = [
        line(Dir::Horizontal, 3, 0),
        line(Dir::Horizontal, 7, 1),
        line(Dir::Horizontal, 9, 2),
        line(Dir::Vertical, 5, 0),
        line(Dir::Vertical, 12, 1),
        line(Dir::Vertical, 15, 2),
    ];
    let r = intercepts(&labels, &region, None, &scale, &lines, 4).unwrap();

    // 가로선: y=3은 1|2(경계 1), y=7은 1|3(경계 1), y=9는 1|3|4|3(경계 3). 구간 길이는 모두 14화소.
    // 경계 5개 + 구간 3개 = 절편 8개. 길이 합 42화소 x 3 nm = 126 nm. 평균 15.75 nm.
    assert_eq!(r.horizontal.runs, 3);
    assert_eq!(r.horizontal.boundaries, 5);
    assert_eq!(r.horizontal.cut_ends, 0);
    assert_eq!(r.horizontal.weighted_count, 8.0);
    assert_eq!(r.horizontal.total_length_px, 42);
    close(r.horizontal.mean_nm.unwrap(), 15.75);
    // 세로선: x=5는 1뿐(경계 0), x=12는 2|3|4|3(경계 3), x=15는 2|3(경계 1). 구간 길이는 모두 10화소.
    // 경계 4개 + 구간 3개 = 절편 7개. 길이 합 30화소 x 5 nm = 150 nm. 평균 150/7 nm.
    assert_eq!(r.vertical.runs, 3);
    assert_eq!(r.vertical.boundaries, 4);
    assert_eq!(r.vertical.weighted_count, 7.0);
    assert_eq!(r.vertical.total_length_px, 30);
    close(r.vertical.mean_nm.unwrap(), 150.0 / 7.0);
    close(r.mean_nm.unwrap(), (15.75 + 150.0 / 7.0) / 2.0);
    close(r.v_over_h.unwrap(), (150.0 / 7.0) / 15.75);

    // 시험선별 기록: y=9의 경계 위치와 끝의 종류.
    let rec = &r.lines[2];
    assert_eq!(rec.runs.len(), 1);
    assert_eq!(rec.runs[0].boundaries, vec![8, 11, 14]);
    assert_eq!((rec.runs[0].start, rec.runs[0].end), (3, 17));
    assert_eq!(rec.runs[0].start_kind, EndKind::Real);
    assert_eq!(rec.runs[0].end_kind, EndKind::Real);
    // 절편 길이 분포(가로): 5,9 / 5,9 / 5,3,3,3 화소 x 3 nm.
    assert_eq!(
        r.horizontal.complete_lengths_nm,
        vec![15.0, 27.0, 15.0, 27.0, 15.0, 9.0, 9.0, 9.0]
    );

    // ECD: 넓이 50, 36, 48, 6화소 x 15 nm^2. ECD = 2 sqrt(넓이 / pi).
    let e = ecd(&labels, &region, None, &scale).unwrap();
    assert_eq!(e.uncut_count, 4);
    let areas = [50.0, 36.0, 48.0, 6.0];
    let want: Vec<f64> = areas
        .iter()
        .map(|a| 2.0 * (a * 15.0 / std::f64::consts::PI).sqrt())
        .collect();
    for (g, (a, w)) in e.grains.iter().zip(areas.iter().zip(&want)) {
        assert_eq!(g.area_px as f64, *a);
        close(g.ecd_nm, *w);
        assert!(!g.cut);
    }
    close(e.mean_ecd_nm.unwrap(), want.iter().sum::<f64>() / 4.0);
}

#[test]
fn hand_map_through_the_pipeline_measure_stage_is_exact() {
    // 분석 흐름의 측정 단계(자동 시험선)로 같은 지도를 잰다.
    // 가로선: 상자의 행 2..=11에서 양 끝 2줄을 뺀 4..=9 여섯 줄 모두. 행 4,5(1|2)와 6,7(1|3)은 절편 2개씩,
    //   행 8,9(1|3|4|3)는 4개씩 -> 16개. 길이 6 x 14 = 84화소 x 3 nm = 252 nm. 평균 15.75 nm.
    // 세로선: 상자의 열 3..=16에서 5..=14 열 줄 모두. 열 5,6,7(1)은 1개씩, 8,9,10(2|3)은 2개씩,
    //   11,12,13(2|3|4|3)은 4개씩, 14(2|3)는 2개 -> 23개. 길이 10 x 10 = 100화소 x 5 nm = 500 nm.
    let (labels, region) = hand_map();
    let m = measure_labels(
        &labels,
        &Regions::new(region),
        None,
        3.0,
        5.0,
        &Settings::default(),
        None,
    )
    .unwrap();
    let p = m.part(PadPart::Single).unwrap();
    assert_eq!(p.intercepts.horizontal.weighted_count, 16.0);
    assert_eq!(p.intercepts.horizontal.total_length_px, 84);
    assert_eq!(p.intercepts.vertical.weighted_count, 23.0);
    assert_eq!(p.intercepts.vertical.total_length_px, 100);
    close(p.mean_horizontal_nm.value.unwrap(), 15.75);
    close(p.mean_vertical_nm.value.unwrap(), 500.0 / 23.0);
    close(
        p.mean_intercept_nm.value.unwrap(),
        (15.75 + 500.0 / 23.0) / 2.0,
    );
    assert_eq!(p.uncut_grain_count, 4);
}

#[test]
fn cut_end_at_the_image_border_counts_half() {
    // 14 x 10 영상, pad는 x 0..10, y 2..8(왼쪽이 영상 테두리에 닿음). grain a는 x 0..4, b는 x 4..10.
    let (w, h) = (14, 10);
    let mut labels = Labels::new(w, h);
    let mut region = Mask::new(w, h);
    for y in 2..8 {
        for x in 0..10 {
            region.set(x, y, 1);
            labels.set(x, y, if x < 4 { 1 } else { 2 });
        }
    }
    let scale = Scale::new(3.0, 5.0).unwrap();
    let lines = [line(Dir::Horizontal, 4, 0), line(Dir::Vertical, 2, 0)];
    let r = intercepts(&labels, &region, None, &scale, &lines, 4).unwrap();
    // 가로: 길이 10화소, 경계 1개, 잘린 끝 1개 -> 절편 2 - 0.5 = 1.5개. 평균 30 nm / 1.5 = 20 nm.
    assert_eq!(r.horizontal.cut_ends, 1);
    assert_eq!(r.horizontal.weighted_count, 1.5);
    close(r.horizontal.mean_nm.unwrap(), 20.0);
    // 세로: 길이 6화소, 경계 0개, 실제 끝 2개 -> 절편 1개. 평균 30 nm.
    assert_eq!(r.vertical.weighted_count, 1.0);
    close(r.vertical.mean_nm.unwrap(), 30.0);
    // 테두리에 닿은 grain a는 ECD 분포에서 빠진다. b는 6 x 6 = 36화소.
    let e = ecd(&labels, &region, None, &scale).unwrap();
    assert_eq!(e.uncut_count, 1);
    close(
        e.mean_ecd_nm.unwrap(),
        2.0 * (36.0 * 15.0 / std::f64::consts::PI).sqrt(),
    );
}

fn judge_spec(preset: Preset, layout: Layout, case: Case, seed: u64) -> SynthSpec {
    let mut s = SynthSpec::preset(preset, layout, case, seed, 512, 340);
    s.databar_px = 0;
    s
}

fn regions_of(t: &pg_synth::Truth) -> (Regions, Option<BondLine>) {
    let r = Regions::new(t.cu_mask.clone());
    let r = match (&t.upper_mask, &t.lower_mask) {
        (Some(u), Some(l)) => r.with_parts(u.clone(), l.clone()),
        _ => r,
    };
    let bond = t.bond_line.map(|l| BondLine {
        y0: l.y0,
        slope: l.slope,
    });
    (r, bond)
}

#[test]
fn three_runs_with_different_thread_counts_give_identical_maps_and_numbers() {
    for (preset, layout, case, seed) in [
        (Preset::Normal, Layout::Bonded, Case::Case2, 1003u64),
        (Preset::Degraded, Layout::Single, Case::Case1, 1500),
    ] {
        let img = generate(&judge_spec(preset, layout, case, seed)).unwrap();
        let again = generate(&judge_spec(preset, layout, case, seed)).unwrap();
        assert_eq!(img.gray8.data, again.gray8.data, "합성 영상이 같아야 한다");
        let (regions, bond) = regions_of(&img.truth);
        let settings = Settings::default();
        let input = AnalysisInput {
            image: &img.gray8,
            regions: &regions,
            bond_line: bond,
            px_w_nm: img.truth.px_w_nm,
            px_h_nm: img.truth.px_h_nm,
            settings: &settings,
            group_max_px_nm: None,
        };
        let runs: Vec<_> = [1usize, 2, 7]
            .iter()
            .map(|&t| analyze_fresh(&input, &mut RunOptions::with_threads(t)).unwrap())
            .collect();
        for r in &runs[1..] {
            assert_eq!(r.labels_rle, runs[0].labels_rle, "grain 지도");
            assert_eq!(r.boundaries_rle, runs[0].boundaries_rle, "경계 지도");
            assert_eq!(r.measurements, runs[0].measurements, "측정값");
            assert_eq!(r.settings_fingerprint, runs[0].settings_fingerprint);
            assert!(r.same_result(&runs[0]));
        }
        // pad 찾기도 세 번 같다.
        let p = pg_pad::PadParams::default();
        let d0 = pg_pad::detect_pad(&img.gray8, &p, None);
        for _ in 0..2 {
            assert_eq!(pg_pad::detect_pad(&img.gray8, &p, None), d0);
        }
    }
}

#[test]
fn case2_vertical_correction_is_applied_exactly_once() {
    // 같은 씨앗이면 CASE 1과 CASE 2의 구조(nm)는 같다. CASE 2의 답 번호 지도를 답의 화소 크기로 잰 세로 값이
    // CASE 1의 값과 맞아야 한다. 보정이 빠지면 -21 %, 두 번 들어가면 +27 % 어긋난다.
    let settings = Settings::default();
    let factor = 1.0 / 52.0f64.to_radians().sin();
    for seed in [1000u64, 1001, 1002] {
        let mut vals = Vec::new();
        for case in [Case::Case1, Case::Case2] {
            let mut s = SynthSpec::preset(Preset::Clean, Layout::Single, case, seed, 1024, 680);
            s.databar_px = 0;
            let img = generate(&s).unwrap();
            let t = &img.truth;
            match case {
                Case::Case1 => close(t.px_h_nm, t.px_w_nm),
                Case::Case2 => assert!((t.px_h_nm / t.px_w_nm - factor).abs() < 1e-9),
            }
            let (regions, bond) = regions_of(t);
            let m = measure_labels(
                &t.labels,
                &regions,
                bond.as_ref(),
                t.px_w_nm,
                t.px_h_nm,
                &settings,
                None,
            )
            .unwrap();
            // 측정 단계는 받은 화소 크기를 그대로 쓴다(더 곱하지 않는다).
            assert_eq!(m.scale.px_h_nm, t.px_h_nm);
            let p = m.part(PadPart::Single).unwrap();
            let px_len = p.intercepts.vertical.total_length_px as f64;
            close(p.intercepts.vertical.total_length_nm, px_len * t.px_h_nm);
            vals.push((
                p.mean_horizontal_nm.value.unwrap(),
                p.mean_vertical_nm.value.unwrap(),
                p.mean_ecd_nm.value.unwrap(),
            ));
        }
        let (c1, c2) = (vals[0], vals[1]);
        assert!((c2.0 / c1.0 - 1.0).abs() < 0.04, "가로 {c1:?} {c2:?}");
        assert!((c2.1 / c1.1 - 1.0).abs() < 0.04, "세로 {c1:?} {c2:?}");
        assert!((c2.2 / c1.2 - 1.0).abs() < 0.04, "ECD {c1:?} {c2:?}");
    }
}

#[test]
fn analysis_needs_only_the_image_and_outline() {
    // 답을 엿볼 길이 없는 입력(밝기 두 가지 바둑판 + 윤곽 마스크)만으로 분석이 돈다.
    let (w, h) = (240usize, 160usize);
    let mut img = Gray8::filled(w, h, 25);
    let mut region = Mask::new(w, h);
    for y in 30..130 {
        for x in 40..200 {
            region.set(x, y, 1);
            let cell = ((x - 40) / 40 + (y - 30) / 50) % 2;
            img.set(x, y, if cell == 0 { 80 } else { 170 });
        }
    }
    let settings = Settings::default();
    let regions = Regions::new(region);
    let input = AnalysisInput {
        image: &img,
        regions: &regions,
        bond_line: None,
        px_w_nm: 4.0,
        px_h_nm: 4.0,
        settings: &settings,
        group_max_px_nm: None,
    };
    let r = analyze_fresh(&input, &mut RunOptions::with_threads(2)).unwrap();
    // 바둑판 칸은 4 x 2 = 8개(가로 40화소, 세로 50화소).
    assert_eq!(r.n_regions, 8);
    let p = r.part(PadPart::Single).unwrap();
    let hm = p.mean_horizontal_nm.value.unwrap();
    let vm = p.mean_vertical_nm.value.unwrap();
    assert!((hm / 160.0 - 1.0).abs() < 0.05, "가로 {hm}");
    assert!((vm / 200.0 - 1.0).abs() < 0.05, "세로 {vm}");
}
