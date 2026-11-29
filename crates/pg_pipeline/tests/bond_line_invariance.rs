//! 접합선은 영역 나누기에 쓰지 않는다(Kumar 2026 §2.3): 접합선만 옮기거나 기울이거나 빼도
//! grain 지도(번호·경계)는 바이트까지 같고, 측정(S6)만 다시 계산된다.

mod common;

use common::{bond_of, synth};
use pg_pipeline::{
    AnalysisInput, BondLine, CachePolicy, Regions, RunOptions, Settings, Stage, StageCache,
    StageStatus, analyze,
};
use pg_synth::{Case, Layout, Preset};

fn run(
    s: &pg_synth::SynthImage,
    regions: &Regions,
    settings: &Settings,
    line: Option<BondLine>,
    cache: &mut StageCache,
) -> pg_pipeline::ImageAnalysis {
    let input = AnalysisInput {
        image: &s.gray8,
        regions,
        bond_line: line,
        px_w_nm: s.truth.px_w_nm,
        px_h_nm: s.truth.px_h_nm,
        settings,
        group_max_px_nm: None,
    };
    analyze(&input, cache, &mut RunOptions::with_threads(1)).expect("분석 실패")
}

#[test]
fn moving_only_the_bond_line_keeps_the_grain_labels() {
    let s = synth(Preset::Normal, Layout::Bonded, Case::Case1, 7, 384, 256);
    // 위·아래 pad를 접합선으로 자르게 합친 영역 하나만 준다(접합선을 옮겨도 영역 자체는 같다).
    let regions = Regions::new(s.truth.cu_mask.clone());
    let settings = Settings::default();
    let truth_line = bond_of(&s).expect("접합 쌍이어야 한다");

    let mut fresh = StageCache::new(CachePolicy::keep_all());
    let base = run(&s, &regions, &settings, Some(truth_line), &mut fresh);
    assert!(base.measurements.bond.is_some());

    let shifted = BondLine {
        y0: truth_line.y0 + 3.0,
        slope: truth_line.slope,
    };
    let sloped = BondLine {
        y0: truth_line.y0 - 2.0,
        slope: 0.02,
    };
    for line in [Some(shifted), Some(sloped), None] {
        // 새 캐시로 처음부터 계산해도 grain 지도가 같다.
        let mut c = StageCache::new(CachePolicy::keep_all());
        let other = run(&s, &regions, &settings, line, &mut c);
        assert_eq!(
            other.labels_rle, base.labels_rle,
            "접합선 {line:?}에서 grain 번호가 달라졌다"
        );
        assert_eq!(other.boundaries_rle, base.boundaries_rle);
        assert_eq!(other.n_regions, base.n_regions);
    }

    // 같은 캐시에서 접합선만 옮기면 S5(영역 나누기)는 다시 쓰고 S6(측정)만 다시 계산한다.
    let moved = run(&s, &regions, &settings, Some(shifted), &mut fresh);
    let status = |a: &pg_pipeline::ImageAnalysis, st: Stage| {
        a.stages.iter().find(|r| r.stage == st).map(|r| r.status)
    };
    assert_eq!(status(&moved, Stage::Segment), Some(StageStatus::Reused));
    assert_eq!(status(&moved, Stage::Measure), Some(StageStatus::Computed));
    assert_eq!(moved.labels_rle, base.labels_rle);
    // 측정은 새 접합선을 쓴다.
    let b = moved.measurements.bond.as_ref().unwrap();
    assert_eq!(b.line, shifted);
    // void 표시가 없으므로 BIF·GPD는 잠정으로 표시된다.
    assert!(!b.provisional_reasons.is_empty());
}
