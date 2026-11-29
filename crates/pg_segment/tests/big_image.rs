//! 큰 영상(2048x1536, 조각 수천 개)에서의 품질·결정성·시간.
//!
//! 시간은 PC 상태에 따라 흔들리므로 여기서는 느슨한 한도만 검사하고 측정값을 출력한다
//! (`cargo test -p pg_segment --release --test big_image -- --nocapture`).
//! 단계별 시간과 메모리는 `examples/bench_segment.rs`로 잰다.

mod common;

use common::{Rng, Scene, add_fake_edges, erase_gaps, scene_from, voronoi_grid};
use pg_img::Mask;
use pg_segment::{SegmentParams, compare_label_maps, segment_grains};
use std::time::Instant;

/// 2048x1536, 한 변 26 화소 격자를 흔들어 만든 조각 약 4700개.
fn big_scene() -> (Scene, Mask) {
    let (w, h) = (2048usize, 1536usize);
    let mut rng = Rng::new(101);
    let labels = voronoi_grid(w, h, 26, 0.7, &mut rng);
    let s = scene_from(&labels, &Mask::filled(w, h, 1), 40, 220, &mut rng);
    // 경계의 10%에 틈을 내고, 조각 열 개에 하나꼴로 가짜 경계 조각을 뿌린다.
    let (edges, _) = erase_gaps(&s.edges, 0.10, &mut rng);
    let edges = add_fake_edges(&edges, s.n / 10, 3, 6, &mut rng);
    (s, edges)
}

#[test]
fn big_image_quality_determinism_and_time() {
    let (s, edges) = big_scene();
    assert!(s.n >= 4000, "조각 수 {}", s.n);
    // 장면의 조각 밝기는 무작위라 밝기가 거의 같은 이웃이 섞여 있다. 기본 설정은 그런 쌍을 경계선이 있어도
    // 합치므로("밝기 차 없음" 규칙), 경계선에서 참 지도를 되찾는지 보는 이 시험에서는 그 규칙을 끈다.
    let p = SegmentParams {
        flat_contrast: 0.0,
        ..SegmentParams::default()
    };
    let mut best = f64::INFINITY;
    let mut first = None;
    for _ in 0..3 {
        let t = Instant::now();
        let out = segment_grains(&s.intensity, &edges, &s.region, &p).unwrap();
        best = best.min(t.elapsed().as_secs_f64());
        match &first {
            None => first = Some(out),
            Some(f) => assert_eq!(*f, out, "같은 입력인데 결과가 다르다"),
        }
    }
    let out = first.unwrap();
    let score = compare_label_maps(&out.labels, &s.truth, 2.0).unwrap();
    let err = (out.n_regions as f64 - s.n as f64).abs() / s.n as f64;
    println!(
        "큰 영상 2048x1536: 참 {} 찾음 {} (오차 {:.2}%) F1 {:.4} {:?}",
        s.n,
        out.n_regions,
        err * 100.0,
        score.boundary.f1,
        out.stats
    );
    println!(
        "segment_grains 시간(3번 가운데 가장 빠른 값): {:.3} s ({} 빌드)",
        best,
        if cfg!(debug_assertions) {
            "debug"
        } else {
            "release"
        }
    );
    assert!(err <= 0.03, "영역 수 오차 {err}");
    assert!(score.boundary.f1 >= 0.97, "F1 {}", score.boundary.f1);
    // 목표는 release에서 1초 안쪽이다. 다른 빌드가 함께 도는 PC에서도 깨지지 않게 한도는 넉넉히 둔다.
    if !cfg!(debug_assertions) {
        assert!(best < 3.0, "release 빌드에서 {best:.3} s가 걸렸다");
    }
}
