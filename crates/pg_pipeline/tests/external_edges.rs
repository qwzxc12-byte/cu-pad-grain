use pg_img::{Gray8, Mask};
use pg_pipeline::pipeline::analyze_with_edge_mask;
use pg_pipeline::{
    AnalysisInput, CachePolicy, RunOptions, Settings, Stage, StageCache, StageStatus, analyze,
};
use pg_pipeline::{PipelineError, Regions};

#[test]
fn supplied_edges_share_segmentation_and_do_not_reuse_another_mask() {
    let image = Gray8::filled(64, 48, 110);
    let regions = Regions::new(Mask::filled(64, 48, 1));
    let settings = Settings {
        merge_weak: false,
        ..Settings::default()
    };
    let input = AnalysisInput {
        image: &image,
        regions: &regions,
        bond_line: None,
        px_w_nm: 6.0,
        px_h_nm: 6.0,
        settings: &settings,
        group_max_px_nm: None,
    };
    let mut cache = StageCache::new(CachePolicy::keep_all());
    let mut opts = RunOptions::with_threads(1);
    let baseline = analyze(&input, &mut cache, &mut opts).unwrap();
    let edges = cache.detected_edges().unwrap();
    assert!(cache.contrast_image().unwrap().same_size(&image));

    let replay = analyze_with_edge_mask(&input, &edges, &mut cache, &mut opts).unwrap();
    assert_eq!(replay.labels(), baseline.labels());
    assert_eq!(replay.measurements, baseline.measurements);
    assert_eq!(
        replay.stage(Stage::Denoise).unwrap().status,
        StageStatus::Reused
    );
    assert_ne!(
        replay.stage(Stage::Edges).unwrap().fingerprint,
        baseline.stage(Stage::Edges).unwrap().fingerprint
    );

    let mut divider = edges;
    for y in 0..image.h {
        divider.set(image.w / 2, y, 1);
    }
    let split = analyze_with_edge_mask(&input, &divider, &mut cache, &mut opts).unwrap();
    assert_ne!(split.labels(), baseline.labels());
    assert_eq!(cache.detected_edges(), Some(divider));
    let restored = analyze(&input, &mut cache, &mut opts).unwrap();
    assert_eq!(restored.labels(), baseline.labels());

    let wrong_size = Mask::filled(63, 48, 0);
    assert!(matches!(
        analyze_with_edge_mask(&input, &wrong_size, &mut cache, &mut opts),
        Err(PipelineError::SizeMismatch { .. })
    ));
}
