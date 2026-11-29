//! 단계 캐시: 설정 하나만 바꿨을 때 다시 계산되는 단계가 기대와 같은지, 캐시를 쓴 결과와 처음부터 계산한 결과가 같은지.
//! 진행 알림과 취소, 잘못된 입력.

mod common;

use common::{cut_left_of, input_of, regions_of, shave_right, synth};
use pg_pipeline::{
    AnalysisInput, CachePolicy, ImageAnalysis, PipelineError, Regions, RunOptions, Settings, Stage,
    StageCache, StageReport, StageStatus, analyze, analyze_fresh,
};
use pg_synth::{Case, Layout, Preset, SynthImage};
use std::sync::atomic::AtomicBool;

fn run(input: &AnalysisInput<'_>, cache: &mut StageCache) -> ImageAnalysis {
    analyze(input, cache, &mut RunOptions::with_threads(2)).unwrap()
}

fn fresh(input: &AnalysisInput<'_>) -> ImageAnalysis {
    analyze_fresh(input, &mut RunOptions::with_threads(3)).unwrap()
}

/// 앞뒤 계산 횟수의 차.
fn delta(before: [u32; 6], after: [u32; 6]) -> [u32; 6] {
    let mut d = [0; 6];
    for i in 0..6 {
        d[i] = after[i] - before[i];
    }
    d
}

struct Step<'a> {
    cache: &'a mut StageCache,
}

impl Step<'_> {
    /// 한 번 돌려 다시 계산한 단계를 돌려주고, 처음부터 계산한 결과와 같은지 본다.
    fn go(&mut self, input: &AnalysisInput<'_>) -> [u32; 6] {
        let before = self.cache.run_counts();
        let a = run(input, self.cache);
        let b = fresh(input);
        assert!(
            a.same_result(&b),
            "캐시를 쓴 결과가 처음부터 계산한 결과와 다르다"
        );
        delta(before, self.cache.run_counts())
    }
}

fn image() -> SynthImage {
    synth(Preset::Normal, Layout::Single, Case::Case1, 3, 256, 176)
}

#[test]
fn changing_one_setting_recomputes_expected_stages() {
    let s = image();
    let mut regions = regions_of(&s);
    // 잡음 맞춤은 끈다: 켜면 영역을 고칠 때 잰 잡음이 달라져 S2부터 다시 할 수 있다(아래 따로 본다).
    let mut settings = Settings {
        destripe_strength: 0.5,
        denoise_adapt: 0.0,
        ..Settings::default()
    };
    let mut cache = StageCache::new(CachePolicy::keep_all());
    let mut step = Step { cache: &mut cache };

    assert_eq!(
        step.go(&input_of(&s, &regions, &settings)),
        [1, 1, 1, 1, 1, 1]
    );
    assert_eq!(
        step.go(&input_of(&s, &regions, &settings)),
        [0, 0, 0, 0, 0, 0]
    );

    settings.denoise_h += 2.0;
    assert_eq!(
        step.go(&input_of(&s, &regions, &settings)),
        [0, 1, 1, 1, 1, 1]
    );
    settings.nlm_search_window = 15;
    assert_eq!(
        step.go(&input_of(&s, &regions, &settings)),
        [0, 1, 1, 1, 1, 1]
    );
    settings.clahe_clip_limit = 3.0;
    assert_eq!(
        step.go(&input_of(&s, &regions, &settings)),
        [0, 0, 1, 1, 1, 1]
    );
    // 기본값(40)과 다른 민감도로 바꾼다.
    settings.edge_sensitivity = 60.0;
    assert_eq!(
        step.go(&input_of(&s, &regions, &settings)),
        [0, 0, 0, 1, 1, 1]
    );
    settings.canny_high = Some(120.0);
    assert_eq!(
        step.go(&input_of(&s, &regions, &settings)),
        [0, 0, 0, 1, 1, 1]
    );
    settings.min_grain_area_px = 40;
    assert_eq!(
        step.go(&input_of(&s, &regions, &settings)),
        [0, 0, 0, 0, 1, 1]
    );
    settings.merge_weak = false;
    assert_eq!(
        step.go(&input_of(&s, &regions, &settings)),
        [0, 0, 0, 0, 1, 1]
    );
    settings.lines_per_dir = 32;
    assert_eq!(
        step.go(&input_of(&s, &regions, &settings)),
        [0, 0, 0, 0, 0, 1]
    );
    settings.min_run_px = 2;
    assert_eq!(
        step.go(&input_of(&s, &regions, &settings)),
        [0, 0, 0, 0, 0, 1]
    );
    settings.destripe_strength = 1.0;
    assert_eq!(
        step.go(&input_of(&s, &regions, &settings)),
        [1, 1, 1, 1, 1, 1]
    );

    // 줄무늬 줄이기가 켜져 있으면 영역을 고쳤을 때 S1부터 다시 한다.
    regions.full = shave_right(&regions.full);
    assert_eq!(
        step.go(&input_of(&s, &regions, &settings)),
        [1, 1, 1, 1, 1, 1]
    );

    // 끄면 S1을 건너뛰고(영상 지문이 바뀌어) S2부터 다시 한다.
    settings.destripe_strength = 0.0;
    assert_eq!(
        step.go(&input_of(&s, &regions, &settings)),
        [0, 1, 1, 1, 1, 1]
    );
    // 꺼져 있으면 영역을 고쳐도 S1~S4는 그대로 쓴다.
    regions.full = shave_right(&regions.full);
    assert_eq!(
        step.go(&input_of(&s, &regions, &settings)),
        [0, 0, 0, 0, 1, 1]
    );
    // cut 마스크와 화소 크기는 측정만 바꾼다.
    let cut = cut_left_of(&regions.full);
    let regions_cut = Regions {
        cut: Some(cut),
        ..regions.clone()
    };
    assert_eq!(
        step.go(&input_of(&s, &regions_cut, &settings)),
        [0, 0, 0, 0, 0, 1]
    );
    let mut input = input_of(&s, &regions_cut, &settings);
    input.px_h_nm *= 1.25;
    assert_eq!(step.go(&input), [0, 0, 0, 0, 0, 1]);
    // 되돌리면 다시 계산한다(단계마다 가장 최근 결과 하나만 보관).
    assert_eq!(
        step.go(&input_of(&s, &regions_cut, &settings)),
        [0, 0, 0, 0, 0, 1]
    );
}

#[test]
fn default_policy_keeps_denoised_and_labels_only() {
    let s = image();
    let regions = regions_of(&s);
    let mut settings = Settings {
        destripe_strength: 0.0,
        ..Settings::default()
    };
    let mut cache = StageCache::new(CachePolicy::default());
    let mut step = Step { cache: &mut cache };
    assert_eq!(
        step.go(&input_of(&s, &regions, &settings)),
        [0, 1, 1, 1, 1, 1]
    );
    // 대비 보정 결과는 보관하지 않으므로 경계 민감도를 바꾸면 S3부터 다시 한다(S2는 그대로).
    settings.edge_sensitivity = 45.0;
    assert_eq!(
        step.go(&input_of(&s, &regions, &settings)),
        [0, 0, 1, 1, 1, 1]
    );
    // 영역 나누기 설정은 경계 지도가 필요하므로 S3·S4도 다시 한다.
    settings.min_grain_area_px = 30;
    assert_eq!(
        step.go(&input_of(&s, &regions, &settings)),
        [0, 0, 1, 1, 1, 1]
    );
    // 측정 설정만 바꾸면 S6만.
    settings.lines_per_dir = 50;
    assert_eq!(
        step.go(&input_of(&s, &regions, &settings)),
        [0, 0, 0, 0, 0, 1]
    );
    assert!(cache.denoised().is_some());
    assert!(cache.approx_bytes() > 0);
}

#[test]
fn progress_reports_every_stage_in_order_and_cancel_stops() {
    let s = image();
    let regions = regions_of(&s);
    let settings = Settings {
        destripe_strength: 0.0,
        ..Settings::default()
    };
    let input = input_of(&s, &regions, &settings);
    let mut seen: Vec<StageReport> = Vec::new();
    let mut cb = |r: &StageReport| seen.push(r.clone());
    let mut cache = StageCache::new(CachePolicy::default());
    let res = {
        let mut opts = RunOptions {
            threads: 1,
            cancel: None,
            progress: Some(&mut cb),
        };
        analyze(&input, &mut cache, &mut opts).unwrap()
    };
    let stages: Vec<Stage> = seen.iter().map(|r| r.stage).collect();
    assert_eq!(stages, Stage::ALL.to_vec());
    assert_eq!(seen[0].status, StageStatus::Off);
    assert!(seen[1..].iter().all(|r| r.status == StageStatus::Computed));
    assert_eq!(res.stages, seen);
    for r in &res.stages {
        assert_eq!(r.fingerprint.len(), 32);
    }

    // 같은 입력을 다시 돌리면 S6만 다시 쓰고 나머지는 필요 없다.
    let again = analyze(&input, &mut cache, &mut RunOptions::default()).unwrap();
    let st: Vec<StageStatus> = again.stages.iter().map(|r| r.status).collect();
    assert_eq!(
        st,
        vec![
            StageStatus::Off,
            StageStatus::NotNeeded,
            StageStatus::NotNeeded,
            StageStatus::NotNeeded,
            StageStatus::Reused,
            StageStatus::Reused
        ]
    );

    // 취소 깃발이 켜져 있으면 처음 계산할 단계 앞에서 멈춘다.
    let flag = AtomicBool::new(true);
    let mut other = settings.clone();
    other.denoise_h = 3.0;
    let input2 = input_of(&s, &regions, &other);
    let mut opts = RunOptions {
        threads: 1,
        cancel: Some(&flag),
        progress: None,
    };
    let before = cache.run_counts();
    assert_eq!(
        analyze(&input2, &mut cache, &mut opts).unwrap_err(),
        PipelineError::Cancelled
    );
    assert_eq!(cache.run_counts(), before);
    // 취소 뒤에도 캐시는 멀쩡하다.
    let after = analyze(&input, &mut cache, &mut RunOptions::default()).unwrap();
    assert!(after.same_result(&res));
}

#[test]
fn rejects_bad_inputs() {
    let s = image();
    let regions = regions_of(&s);
    let settings = Settings::default();
    let ok = input_of(&s, &regions, &settings);
    let mut cache = StageCache::default();
    let mut opts = RunOptions::default();

    // 영역이 비었음.
    let empty = Regions::new(pg_img::Mask::new(s.gray8.w, s.gray8.h));
    let mut i = ok;
    i.regions = &empty;
    assert!(matches!(
        analyze(&i, &mut cache, &mut opts),
        Err(PipelineError::EmptyRegion { .. })
    ));
    // 영역이 아주 작음.
    let tiny = Regions::new(common::rect_mask(s.gray8.w, s.gray8.h, 10, 10, 16, 16));
    i.regions = &tiny;
    assert!(matches!(
        analyze(&i, &mut cache, &mut opts),
        Err(PipelineError::RegionTooSmall { .. })
    ));
    // 영상과 마스크 크기가 다름.
    let wrong = Regions::new(common::rect_mask(
        s.gray8.w + 1,
        s.gray8.h,
        10,
        10,
        100,
        100,
    ));
    i.regions = &wrong;
    assert!(matches!(
        analyze(&i, &mut cache, &mut opts),
        Err(PipelineError::SizeMismatch { .. })
    ));
    let wrong_cut = Regions {
        cut: Some(pg_img::Mask::new(3, 3)),
        ..regions.clone()
    };
    i.regions = &wrong_cut;
    assert!(matches!(
        analyze(&i, &mut cache, &mut opts),
        Err(PipelineError::SizeMismatch { .. })
    ));
    // 빈 영상.
    let blank = pg_img::Gray8 {
        w: 0,
        h: 0,
        data: Vec::new(),
    };
    let mut j = ok;
    j.image = &blank;
    assert_eq!(
        analyze(&j, &mut cache, &mut opts).unwrap_err(),
        PipelineError::EmptyImage
    );
    // 화소 크기.
    let mut k = ok;
    k.px_w_nm = f64::NAN;
    assert!(matches!(
        analyze(&k, &mut cache, &mut opts),
        Err(PipelineError::BadScale { .. })
    ));
    let mut k = ok;
    k.group_max_px_nm = Some(-1.0);
    assert!(matches!(
        analyze(&k, &mut cache, &mut opts),
        Err(PipelineError::BadGroupPixelSize { .. })
    ));
    // 범위를 벗어난 설정.
    let bad = Settings {
        edge_dilate: 9,
        ..Settings::default()
    };
    let mut l = ok;
    l.settings = &bad;
    assert!(matches!(
        analyze(&l, &mut cache, &mut opts),
        Err(PipelineError::Settings(_))
    ));
    // 단독 pad인데 위·아래 마스크.
    let parts = regions
        .clone()
        .with_parts(regions.full.clone(), regions.full.clone());
    let mut m = ok;
    m.regions = &parts;
    assert_eq!(
        analyze(&m, &mut cache, &mut opts).unwrap_err(),
        PipelineError::PartMasksWithoutBondLine
    );
    // 오류 뒤에 캐시는 비어 있고 정상 입력은 돈다.
    assert_eq!(cache.run_counts(), [0; 6]);
    assert!(analyze(&ok, &mut cache, &mut opts).is_ok());
}

#[test]
fn noise_adaptation_changes_only_the_denoise_strength() {
    let s = image();
    let regions = regions_of(&s);
    let noise = pg_pipeline::estimate_noise_dn(&s.gray8, &regions.full).expect("잡음을 잴 수 있다");
    let adaptive = Settings {
        denoise_adapt: 1.0,
        ..Settings::default()
    };
    // 잡음 맞춤을 켠 결과는, 맞춤을 끄고 세기를 "실제로 쓰는 세기"로 적은 결과와 같다.
    let fixed = Settings {
        denoise_adapt: 0.0,
        denoise_h: adaptive.effective_denoise_h(Some(noise)),
        ..Settings::default()
    };
    let a = fresh(&input_of(&s, &regions, &adaptive));
    let b = fresh(&input_of(&s, &regions, &fixed));
    assert_eq!(a.labels(), b.labels());
    let keys = |r: &ImageAnalysis| -> Vec<String> {
        r.stages.iter().map(|t| t.fingerprint.clone()).collect()
    };
    assert_eq!(keys(&a), keys(&b));
    // 같은 입력이면 캐시를 그대로 쓴다.
    let mut cache = StageCache::new(CachePolicy::keep_all());
    let mut step = Step { cache: &mut cache };
    let first = step.go(&input_of(&s, &regions, &adaptive));
    assert_eq!(first[1], 1);
    assert_eq!(
        step.go(&input_of(&s, &regions, &adaptive)),
        [0, 0, 0, 0, 0, 0]
    );
}
