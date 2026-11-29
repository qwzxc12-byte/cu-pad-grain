//! 처음부터 끝까지: 결정성(스레드 1·4·8, 같은 입력 3번), 합성 Clean 이미지에서 타당한 값, 수동 비교.

mod common;

use common::{input_of, regions_of, synth};
use pg_measure::Dir;
use pg_pipeline::{
    CachePolicy, ImageAnalysis, LineClicks, PadPart, PipelineError, RunOptions, Settings,
    StageCache, analyze, analyze_fresh, manual_compare, manual_plan, measure_labels,
};
use pg_synth::{Case, Layout, Preset};

#[test]
fn same_result_for_any_thread_count_and_repeat() {
    let s = synth(Preset::Normal, Layout::Bonded, Case::Case1, 8, 320, 224);
    let regions = regions_of(&s);
    let settings = Settings::default();
    let input = input_of(&s, &regions, &settings);
    let mut results: Vec<ImageAnalysis> = Vec::new();
    for threads in [1usize, 4, 8] {
        for _ in 0..3 {
            let mut cache = StageCache::new(CachePolicy::default());
            results
                .push(analyze(&input, &mut cache, &mut RunOptions::with_threads(threads)).unwrap());
        }
    }
    let first = &results[0];
    for r in &results[1..] {
        assert!(first.same_result(r));
        assert_eq!(first.labels_rle, r.labels_rle);
        assert_eq!(first.measurements, r.measurements);
    }
    assert!(first.measurements.bond.is_some());
    assert_eq!(first.measurements.parts.len(), 2);
}

fn rel_err(a: f64, b: f64) -> f64 {
    (a - b).abs() / b.abs()
}

#[test]
fn clean_synthetic_images_give_plausible_values() {
    for layout in [Layout::Single, Layout::Bonded] {
        for seed in [101u64, 202] {
            let s = synth(Preset::Clean, layout, Case::Case1, seed, 512, 352);
            let t = &s.truth;
            let regions = regions_of(&s);
            let settings = Settings::default();
            let input = input_of(&s, &regions, &settings);
            let auto = analyze_fresh(&input, &mut RunOptions::with_threads(4)).unwrap();
            let line = input.bond_line;
            let truth = measure_labels(
                &t.labels,
                &regions,
                line.as_ref(),
                t.px_w_nm,
                t.px_h_nm,
                &settings,
                None,
            )
            .unwrap();
            for (a, b) in auto.measurements.parts.iter().zip(&truth.parts) {
                let am = a.mean_intercept_nm.value.unwrap();
                let tm = b.mean_intercept_nm.value.unwrap();
                let ae = a.mean_ecd_nm.value.unwrap();
                let te = b.mean_ecd_nm.value.unwrap();
                println!(
                    "{layout:?} seed {seed} {:?}: 평균 절편 {am:.1} nm (답 {tm:.1}, 오차 {:+.1}%), 평균 ECD {ae:.1} nm (답 {te:.1}, 오차 {:+.1}%), grain {} (답 {})",
                    a.part,
                    100.0 * (am - tm) / tm,
                    100.0 * (ae - te) / te,
                    a.grain_count,
                    b.grain_count
                );
                assert!(am.is_finite() && am > 0.0);
                assert!(
                    // 정밀한 합격선은 다음 단계(pg_eval)의 몫이다. 여기서는 크게 어긋나지 않는지만 본다.
                    rel_err(am, tm) < 0.4,
                    "평균 절편이 답과 너무 다르다: {am} vs {tm}"
                );
                assert!(a.v_over_h.value.unwrap() > 0.2 && a.v_over_h.value.unwrap() < 5.0);
                assert!(a.intercepts.horizontal.valid_lines > 0);
                assert!(a.intercepts.vertical.valid_lines > 0);
            }
            if let (Some(ab), Some(tb)) = (&auto.measurements.bond, &truth.bond) {
                println!(
                    "{layout:?} seed {seed}: BIF {:?} (답 {:?}), GPD {:?} (답 {:?})",
                    ab.bif.value, tb.bif.value, ab.gpd.value, tb.gpd.value
                );
                let bif = ab.bif.value.unwrap();
                assert!((0.0..=1.0).contains(&bif));
            }
            // 경계 마스크는 번호 지도와 같은 크기이고 영역 밖에는 없다.
            let b = auto.boundary_mask();
            assert_eq!((b.w, b.h), (s.gray8.w, s.gray8.h));
            assert!(
                b.data
                    .iter()
                    .zip(&t.cu_mask.data)
                    .all(|(&e, &m)| e == 0 || m != 0)
            );
            for st in &auto.stages {
                println!(
                    "  {} {:?} {:.1} ms",
                    st.stage.name(),
                    st.status,
                    st.elapsed.as_secs_f64() * 1e3
                );
            }
        }
    }
}

#[test]
fn manual_comparison_with_auto_clicks_gives_ratio_one() {
    let s = synth(Preset::Clean, Layout::Bonded, Case::Case1, 31, 384, 256);
    let regions = regions_of(&s);
    let settings = Settings::default();
    let input = input_of(&s, &regions, &settings);
    let auto = analyze_fresh(&input, &mut RunOptions::with_threads(2)).unwrap();

    for part in [PadPart::Upper, PadPart::Lower] {
        let plan = manual_plan(&auto, &regions, part, 8).unwrap();
        assert!(plan.lines.len() <= 16);
        assert!(plan.auto_crossings() > 0);
        // 계획의 앞 선들은 자동 분석의 시험선과 같다.
        let auto_part = auto.part(part).unwrap();
        let first_h: Vec<_> = auto_part
            .intercepts
            .lines
            .iter()
            .filter(|l| l.line.dir == Dir::Horizontal)
            .take(8)
            .map(|l| l.line)
            .collect();
        let plan_h: Vec<_> = plan
            .lines
            .iter()
            .filter(|l| l.line.dir == Dir::Horizontal)
            .map(|l| l.line)
            .collect();
        assert_eq!(first_h, plan_h);

        // 자동 경계 위치를 그대로 누르면 비는 1이다.
        let clicks: Vec<LineClicks> = plan
            .auto
            .lines
            .iter()
            .enumerate()
            .rev()
            .map(|(i, rec)| LineClicks {
                line: i,
                positions: rec
                    .runs
                    .iter()
                    .flat_map(|r| r.boundaries.iter().map(|&b| b as f64))
                    .chain(std::iter::once(-5.0))
                    .collect(),
            })
            .collect();
        let r = manual_compare(&plan, &clicks).unwrap();
        assert_eq!(r.ignored_clicks, plan.lines.len());
        assert_eq!(r.counted_lines, plan.lines.len());
        assert_eq!(r.comparison.ratio, Some(1.0));
        assert_eq!(r.comparison.manual_boundaries, plan.auto_crossings());

        // 경계를 하나도 누르지 않으면 수동 절편이 길어져 비가 1보다 작다.
        let none: Vec<LineClicks> = (0..plan.lines.len())
            .map(|i| LineClicks {
                line: i,
                positions: Vec::new(),
            })
            .collect();
        let r0 = manual_compare(&plan, &none).unwrap();
        assert!(r0.comparison.ratio.unwrap() < 1.0);

        // 잘못된 입력.
        let dup = vec![
            LineClicks {
                line: 0,
                positions: vec![],
            },
            LineClicks {
                line: 0,
                positions: vec![],
            },
        ];
        assert_eq!(
            manual_compare(&plan, &dup).unwrap_err(),
            PipelineError::ManualDuplicateLine { line: 0 }
        );
        let far = vec![LineClicks {
            line: 999,
            positions: vec![],
        }];
        assert!(matches!(
            manual_compare(&plan, &far),
            Err(PipelineError::ManualLineOutOfRange { .. })
        ));
        let nan = vec![LineClicks {
            line: 0,
            positions: vec![f64::NAN],
        }];
        assert!(matches!(
            manual_compare(&plan, &nan),
            Err(PipelineError::ManualBadPosition { .. })
        ));
    }
    assert_eq!(
        manual_plan(&auto, &regions, PadPart::Single, 8).unwrap_err(),
        PipelineError::NoSuchPart
    );
    let mut changed = regions.clone();
    changed.full = common::shave_right(&changed.full);
    assert_eq!(
        manual_plan(&auto, &changed, PadPart::Upper, 8).unwrap_err(),
        PipelineError::RegionsChanged
    );
}
