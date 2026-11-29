//! 큰 영상(2048x1536, 조각 약 4700개)에서 단계별 시간을 잰다. 개발용이며 실행 파일에는 들어가지 않는다.
//!
//! 쓰는 법(반드시 release로):
//!   cargo run -p pg_segment --release --example bench_segment            # 단계별 시간(여러 번 가운데 가장 빠른 값)
//!   cargo run -p pg_segment --release --example bench_segment -- gen    # 장면만 만들고 끝낸다(메모리 기준선)
//!   cargo run -p pg_segment --release --example bench_segment -- once   # 장면을 만들고 흐름 함수를 한 번 돈다
//! 메모리는 `gen`과 `once`로 띄운 프로세스의 최대 작업 집합 차이로 본다. 뒤에 `hold`를 붙이면
//! (`-- gen hold`, `-- once hold`) 일을 마친 뒤 "대기"를 찍고 표준 입력에서 한 줄이 올 때까지 끝내지 않으므로,
//! 그동안 밖에서 이 프로세스의 최대 작업 집합(PeakWorkingSet64)을 읽을 수 있다.

#[path = "../tests/common/mod.rs"]
mod common;

use common::{Rng, add_fake_edges, erase_gaps, scene_from, voronoi_grid};
use pg_img::{Image, Mask};
use pg_segment::{
    Connectivity, SegmentParams, build_rag, compare_label_maps, dilate, edt_squared,
    fill_unlabeled, find_seeds, segment_grains, sqrt_distance, watershed,
};
use std::time::Instant;

/// `f`를 `reps`번 돌려 가장 빠른 시간(초)과 마지막 결과를 돌려준다.
fn best_of<T>(reps: usize, mut f: impl FnMut() -> T) -> (f64, T) {
    let mut best = f64::INFINITY;
    let mut last = None;
    for _ in 0..reps {
        let t = Instant::now();
        let v = f();
        best = best.min(t.elapsed().as_secs_f64());
        last = Some(v);
    }
    (best, last.expect("한 번은 돈다"))
}

/// `hold`를 줬으면 "대기"를 찍고 표준 입력에서 한 줄이 올 때까지 기다린다(메모리를 재는 동안 살아 있으려고).
fn hold_if_asked() {
    if std::env::args().any(|a| a == "hold") {
        println!("대기");
        let mut line = String::new();
        let _ = std::io::stdin().read_line(&mut line);
    }
}

fn main() {
    let mode = std::env::args().nth(1).unwrap_or_default();
    let (w, h) = (2048usize, 1536usize);
    let mut rng = Rng::new(101);
    let labels = voronoi_grid(w, h, 26, 0.7, &mut rng);
    let s = scene_from(&labels, &Mask::filled(w, h, 1), 40, 220, &mut rng);
    drop(labels);
    let (edges, _) = erase_gaps(&s.edges, 0.10, &mut rng);
    let edges = add_fake_edges(&edges, s.n / 10, 3, 6, &mut rng);
    let p = SegmentParams::default();
    println!("장면: {w}x{h}, 조각 {}", s.n);
    if mode == "gen" {
        hold_if_asked();
        return;
    }
    if mode == "once" {
        let out = segment_grains(&s.intensity, &edges, &s.region, &p).expect("영역 나누기");
        println!("영역 {}", out.n_regions);
        hold_if_asked();
        return;
    }

    let reps = 7;
    let (t_all, out) = best_of(reps, || {
        segment_grains(&s.intensity, &edges, &s.region, &p).expect("영역 나누기")
    });
    let score = compare_label_maps(&out.labels, &s.truth, 2.0).expect("평가");
    println!(
        "segment_grains 전체: {:.1} ms  (영역 {} / 참 {}, F1 {:.4}, {:?})",
        t_all * 1e3,
        out.n_regions,
        s.n,
        score.boundary.f1,
        out.stats
    );

    // 공개 부품을 따로 재서 어디에 시간이 드는지 본다(흐름 함수 안에서는 정렬을 한 번만 하므로 합이 더 크다).
    let edge_in: Mask = Image {
        w,
        h,
        data: edges.data.iter().map(|&e| u8::from(e != 0)).collect(),
    };
    let (t_dil, thick) = best_of(reps, || dilate(&edge_in, p.edge_dilate).expect("팽창"));
    let interior: Mask = Image {
        w,
        h,
        data: thick.data.iter().map(|&e| u8::from(e == 0)).collect(),
    };
    let (t_edt, sq) = best_of(reps, || edt_squared(&interior, true).expect("거리 변환"));
    let (t_sqrt, dist) = best_of(reps, || sqrt_distance(&sq).expect("제곱근"));
    let (t_seed, seeds) = best_of(reps, || {
        find_seeds(&dist, &interior, p.seed_h, Connectivity::Eight).expect("씨앗")
    });
    let (t_ws, basins) = best_of(reps, || {
        watershed(&dist, &seeds.markers, &interior, Connectivity::Eight).expect("watershed")
    });
    let (t_fill, filled) = best_of(reps, || fill_unlabeled(&basins, &s.region).expect("채우기"));
    let (t_rag, rag) = best_of(reps, || {
        build_rag(&filled.labels, &s.intensity, &edge_in, p.edge_dilate).expect("그래프")
    });
    println!("  팽창            {:7.1} ms", t_dil * 1e3);
    println!("  거리 변환(제곱) {:7.1} ms", t_edt * 1e3);
    println!("  제곱근          {:7.1} ms", t_sqrt * 1e3);
    println!(
        "  씨앗(정렬 포함) {:7.1} ms  (씨앗 {})",
        t_seed * 1e3,
        seeds.seeds.len()
    );
    println!("  watershed(정렬 포함) {:7.1} ms", t_ws * 1e3);
    println!(
        "  채우기          {:7.1} ms  (채운 화소 {})",
        t_fill * 1e3,
        filled.filled
    );
    println!(
        "  이웃 그래프     {:7.1} ms  (영역 쌍 {})",
        t_rag * 1e3,
        rag.edges.len()
    );
}
