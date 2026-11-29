//! Voronoi 합성 지도로 흐름 함수 전체를 검사한다.
//!
//! 참 지도는 서로 일정 거리 이상 떨어진 무작위 점의 Voronoi 조각이고, 영상은 조각마다 밝기가 고르다.
//! 경계 입력은 참 경계(이상적인 Canny 결과)에서 시작해 시험마다 틈을 내거나 가짜 조각을 더한다.

mod common;

use common::{
    Rng, Scene, add_fake_edges, adjacent_pairs, erase_boundary_between, erase_gaps, paint,
    relabel_raster, scene_from, spaced_sites, voronoi, voronoi_scene,
};
use pg_img::{Image, Labels, Mask};
use pg_segment::{SegmentOutput, SegmentParams, compare_label_maps, segment_grains};

fn run(s: &Scene, edges: &Mask, p: &SegmentParams) -> SegmentOutput {
    segment_grains(&s.intensity, edges, &s.region, p).expect("영역 나누기")
}

/// 결과가 지켜야 하는 틀: 영역 안은 1..=n, 밖은 0, 번호는 래스터 순, 요약은 지도와 일치.
fn check_shape(out: &SegmentOutput, s: &Scene) {
    let n = out.n_regions;
    assert_eq!(out.regions.len(), n as usize);
    let mut next = 1u32;
    let mut area = vec![0u64; n as usize + 1];
    let mut sum = vec![0u64; n as usize + 1];
    for (i, &l) in out.labels.data.iter().enumerate() {
        if s.region.data[i] == 0 {
            assert_eq!(l, 0, "영역 밖은 0이어야 한다");
            continue;
        }
        assert!(l >= 1 && l <= n, "영역 안 화소의 번호 {l}가 1..={n} 밖이다");
        assert!(l <= next, "번호가 래스터 순이 아니다");
        if l == next {
            next += 1;
        }
        area[l as usize] += 1;
        sum[l as usize] += s.intensity.data[i] as u64;
    }
    assert_eq!(next, n + 1, "쓰이지 않은 번호가 있다");
    for (k, r) in out.regions.iter().enumerate() {
        assert_eq!(r.area as u64, area[k + 1]);
        assert_eq!(r.sum, sum[k + 1]);
        assert_eq!(r.mean, sum[k + 1] as f64 / area[k + 1] as f64);
    }
}

/// 경계선만 보는 설정: "밝기 차 없음" 규칙과 영역 가장자리 여백을 끈다.
/// 이 파일의 장면은 조각 밝기를 무작위로 칠해 이웃끼리 밝기가 거의 같은 쌍이 섞여 있는데, 기본 설정은 그런 쌍을
/// 경계선이 있어도 합친다(`flat_contrast`). 경계선에서 참 지도를 되찾는지 보는 시험은 그 규칙을 끄고 본다.
fn edges_only() -> SegmentParams {
    SegmentParams {
        flat_contrast: 0.0,
        edge_margin: 0,
        ..SegmentParams::default()
    }
}

/// (a) 완전한 경계를 주면 참 지도를 되찾는다.
#[test]
fn a_complete_edges_recover_the_truth() {
    for seed in [11u64, 12, 13] {
        let s = voronoi_scene(320, 240, 18.0, seed);
        assert!(s.n >= 60, "조각 수가 너무 적다: {}", s.n);
        let out = run(&s, &s.edges, &edges_only());
        check_shape(&out, &s);
        let score = compare_label_maps(&out.labels, &s.truth, 1.5).unwrap();
        println!(
            "(a) seed {seed}: 참 {} 찾음 {} F1 {:.4} (정밀도 {:.4} 재현율 {:.4}) {:?}",
            s.n,
            out.n_regions,
            score.boundary.f1,
            score.boundary.precision,
            score.boundary.recall,
            out.stats
        );
        assert_eq!(out.n_regions, s.n, "seed {seed}");
        assert!(
            score.boundary.f1 >= 0.99,
            "seed {seed}: F1 {}",
            score.boundary.f1
        );
        assert_eq!(out.stats.seeds, s.n);
        assert_eq!(
            out.stats.merged_weak + out.stats.merged_small + out.stats.orphan_pieces,
            0
        );
    }
}

/// (a) 분석 영역이 영상의 일부(가장자리가 비스듬한 pad 모양)일 때도 같다.
#[test]
fn a_complete_edges_inside_a_pad_shaped_region() {
    let (w, h) = (300usize, 220usize);
    let mut rng = Rng::new(21);
    let sites = spaced_sites(w, h, 18.0, 4000, &mut rng);
    let labels = voronoi(w, h, &sites);
    // 위가 넓고 아래가 좁은 사다리꼴 pad. 옆벽이 기울어 있다.
    let mut region = Mask::new(w, h);
    for y in 30..190 {
        let shrink = (y - 30) / 8;
        for x in 25 + shrink..275 - shrink {
            region.set(x, y, 1);
        }
    }
    let s = scene_from(&labels, &region, 40, 220, &mut rng);
    // pad 가장자리에 걸려 가늘게 잘린 조각은 경계를 팽창하면 속이 남지 않아 이웃에 붙는다.
    // 그래서 "5x5 창이 통째로 들어가는 조각"(팽창 뒤에도 속이 남는 조각)은 모두 찾아야 하고,
    // 참 조각보다 많이 찾아서는 안 된다는 것을 확인한다.
    let robust = cells_with_room(&s.truth, 2);
    let out = run(&s, &s.edges, &edges_only());
    check_shape(&out, &s);
    let score = compare_label_maps(&out.labels, &s.truth, 1.5).unwrap();
    println!(
        "(a, pad) 참 {} (속이 남는 조각 {robust}) 찾음 {} F1 {:.4} {:?}",
        s.n, out.n_regions, score.boundary.f1, out.stats
    );
    assert!(
        robust >= s.n - 8,
        "가장자리 조각이 너무 많다: {robust}/{}",
        s.n
    );
    assert!(out.n_regions >= robust && out.n_regions <= s.n);
    assert!(score.boundary.f1 >= 0.98, "F1 {}", score.boundary.f1);
    // 속이 남는 조각마다 서로 다른 번호가 하나씩 대응한다(참 조각 안에서 가장 많이 나온 번호가 겹치지 않는다).
    let mut seen = std::collections::BTreeSet::new();
    for cell in deep_cells(&s.truth, 2) {
        let mut votes = std::collections::BTreeMap::new();
        for (&t, &o) in s.truth.data.iter().zip(&out.labels.data) {
            if t == cell {
                *votes.entry(o).or_insert(0u32) += 1;
            }
        }
        let main = votes
            .iter()
            .max_by_key(|&(&o, &c)| (c, std::cmp::Reverse(o)))
            .map(|(&o, _)| o)
            .unwrap();
        assert!(
            seen.insert(main),
            "참 조각 {cell}이 다른 조각과 같은 번호 {main}를 받았다"
        );
    }
}

/// 한 변 `2r + 1`인 창이 통째로 같은 번호 안에 들어가는 자리가 있는 조각의 번호들.
fn deep_cells(truth: &Labels, r: usize) -> Vec<u32> {
    let (w, h) = (truth.w, truth.h);
    let mut found = std::collections::BTreeSet::new();
    for y in r..h - r {
        for x in r..w - r {
            let l = truth.get(x, y);
            if l == 0 || found.contains(&l) {
                continue;
            }
            let all_same =
                (y - r..=y + r).all(|yy| (x - r..=x + r).all(|xx| truth.get(xx, yy) == l));
            if all_same {
                found.insert(l);
            }
        }
    }
    found.into_iter().collect()
}

/// [`deep_cells`]의 개수.
fn cells_with_room(truth: &Labels, r: usize) -> u32 {
    deep_cells(truth, r).len() as u32
}

/// (b) 경계 화소의 10~30%를 짧은 구간으로 지워도 영역 수 오차 10% 이내, F1 0.9 이상.
#[test]
fn b_gaps_in_edges_are_bridged() {
    for (seed, fraction) in [(31u64, 0.10), (32, 0.20), (33, 0.30), (34, 0.30)] {
        let s = voronoi_scene(360, 270, 24.0, seed);
        let mut rng = Rng::new(seed * 1000 + 7);
        let (edges, erased) = erase_gaps(&s.edges, fraction, &mut rng);
        let out = run(&s, &edges, &edges_only());
        check_shape(&out, &s);
        let score = compare_label_maps(&out.labels, &s.truth, 2.0).unwrap();
        let err = (out.n_regions as f64 - s.n as f64).abs() / s.n as f64;
        println!(
            "(b) seed {seed}: 지운 비율 {:.3} 참 {} 찾음 {} (오차 {:.1}%) F1 {:.4} (정밀도 {:.4} 재현율 {:.4}) {:?}",
            erased,
            s.n,
            out.n_regions,
            err * 100.0,
            score.boundary.f1,
            score.boundary.precision,
            score.boundary.recall,
            out.stats
        );
        assert!(erased >= fraction);
        assert!(err <= 0.10, "seed {seed}: 영역 수 오차 {err}");
        assert!(
            score.boundary.f1 >= 0.90,
            "seed {seed}: F1 {}",
            score.boundary.f1
        );
    }
}

/// (c) 밝기가 같은 두 조각 사이의 경계를 통째로 지우면 한 영역으로 합쳐진다.
///
/// 기대 동작이다: 경계 증거(Canny 경계)도 없고 밝기 차도 없으면 두 grain을 가를 근거가 없다.
/// 계획서가 "주된 실패"로 적은 경우(방위가 비슷해 명암이 같은 이웃 grain)가 바로 이것이다.
#[test]
fn c_erased_boundary_between_equal_grains_merges_them() {
    let base = voronoi_scene(320, 240, 20.0, 41);
    // 공유 경계가 긴 쌍 다섯과, 짧은(12~20 화소 쌍) 쌍 다섯을 차례로 시험한다.
    // 긴 경계를 지우면 두 조각이 통째로 이어져 씨앗이 하나만 생기고, 짧은 경계를 지우면 목이 잘록해
    // watershed가 일단 둘로 나눈 뒤 약한 경계 합치기가 다시 합친다. 어느 쪽이든 한 영역이 되어야 한다.
    let pairs = adjacent_pairs(&base.truth);
    let long = pairs.iter().take(5);
    let short = pairs.iter().filter(|p| (12..=20).contains(&p.1)).take(5);
    let mut via_weak_merge = 0;
    for &((a, b), len) in long.chain(short) {
        let mut values = base.values.clone();
        values[b as usize] = values[a as usize];
        let intensity = paint(&base.truth, &values);
        let edges = erase_boundary_between(&base, a, b);
        let out = segment_grains(&intensity, &edges, &base.region, &edges_only()).unwrap();
        // 기대하는 참 지도: a와 b를 하나로 합친 것.
        let merged: Labels = Image {
            w: base.truth.w,
            h: base.truth.h,
            data: base
                .truth
                .data
                .iter()
                .map(|&l| if l == b { a } else { l })
                .collect(),
        };
        let (merged, n_merged) = relabel_raster(&merged);
        let score = compare_label_maps(&out.labels, &merged, 1.5).unwrap();
        println!(
            "(c) 쌍 ({a},{b}) 경계 길이 {len}: 기대 {n_merged} 찾음 {} F1 {:.4} {:?}",
            out.n_regions, score.boundary.f1, out.stats
        );
        assert_eq!(out.n_regions, base.n - 1);
        assert!(score.boundary.f1 >= 0.99);
        via_weak_merge += out.stats.merged_weak;
        // 두 조각의 화소가 모두 같은 번호를 받았는지.
        let mut ids: Vec<u32> = base
            .truth
            .data
            .iter()
            .zip(&out.labels.data)
            .filter(|&(&t, _)| t == a || t == b)
            .map(|(_, &o)| o)
            .collect();
        ids.sort_unstable();
        ids.dedup();
        // 경계 화소 한두 줄은 이웃 조각에 붙을 수 있으므로, 대부분이 한 번호인지 본다.
        let main = *ids
            .iter()
            .max_by_key(|&&id| {
                base.truth
                    .data
                    .iter()
                    .zip(&out.labels.data)
                    .filter(|&(&t, &o)| (t == a || t == b) && o == id)
                    .count()
            })
            .unwrap();
        let inside = base
            .truth
            .data
            .iter()
            .filter(|&&t| t == a || t == b)
            .count();
        let same = base
            .truth
            .data
            .iter()
            .zip(&out.labels.data)
            .filter(|&(&t, &o)| (t == a || t == b) && o == main)
            .count();
        assert!(
            same as f64 >= 0.95 * inside as f64,
            "한 번호로 합쳐지지 않았다: {same}/{inside}"
        );
    }
    assert!(
        via_weak_merge >= 1,
        "약한 경계 합치기를 거친 경우가 하나는 있어야 시험이 뜻이 있다"
    );
}

/// (c) 보충: Canny 경계가 전혀 없어도 목이 잘록하면 watershed가 나누지만, 받침이 없는 경계는 남지 않는다.
#[test]
fn c_unsupported_boundary_is_merged_whatever_the_contrast() {
    // 20x20 정사각형 둘이 폭 4, 길이 6의 목으로 이어진 아령 모양.
    let (w, h) = (50usize, 24usize);
    let mut region = Mask::new(w, h);
    let mut truth = Labels::new(w, h);
    for y in 2..22 {
        for x in 2..22 {
            region.set(x, y, 1);
            truth.set(x, y, 1);
        }
        for x in 28..48 {
            region.set(x, y, 1);
            truth.set(x, y, 2);
        }
    }
    for y in 10..14 {
        for x in 22..28 {
            region.set(x, y, 1);
            truth.set(x, y, if x < 25 { 1 } else { 2 });
        }
    }
    let no_edges = Mask::new(w, h);
    let p = SegmentParams::default();
    // 밝기가 같으면 하나로 합친다.
    let flat = paint(&truth, &[0, 120, 120]);
    let out = segment_grains(&flat, &no_edges, &region, &p).unwrap();
    assert_eq!(
        (out.stats.seeds, out.stats.merged_weak, out.n_regions),
        (2, 1, 1)
    );
    // 밝기 차가 커도 Canny 경계가 전혀 받치지 않으면 합친다: 받침이 없는 선은 watershed가 잘록한 곳에 그은 것이라
    // 실제 경계의 자리와 상관이 없다.
    let step = paint(&truth, &[0, 120, 150]);
    let out = segment_grains(&step, &no_edges, &region, &p).unwrap();
    assert_eq!(
        (out.stats.seeds, out.stats.merged_weak, out.n_regions),
        (2, 1, 1)
    );
    // 목을 가로지르는 경계선이 일부(4쌍 가운데 1쌍, 받침 0.25)만 있으면 약한 경계 규칙으로 간다:
    // 밝기 차가 문턱(8 DN)보다 크면 남고 작으면 합친다.
    let mut partial = Mask::new(w, h);
    partial.set(24, 10, 1);
    let lone = SegmentParams {
        edge_dilate: 0,
        edge_margin: 0,
        ..p
    };
    let out = segment_grains(&step, &partial, &region, &lone).unwrap();
    assert_eq!((out.stats.merged_weak, out.n_regions), (0, 2));
    let faint = paint(&truth, &[0, 120, 126]);
    let out = segment_grains(&faint, &partial, &region, &lone).unwrap();
    assert_eq!(out.n_regions, 1);
    // 약한 경계 합치기를 끄면 밝기와 상관없이 watershed가 나눈 대로 남는다.
    let off = SegmentParams {
        merge_weak: false,
        ..p
    };
    let out = segment_grains(&flat, &no_edges, &region, &off).unwrap();
    assert_eq!(out.n_regions, 2);
    let score = compare_label_maps(&out.labels, &truth, 2.0).unwrap();
    assert_eq!(score.boundary.f1, 1.0);
    // 씨앗 깊이를 아주 크게 잡으면 처음부터 나뉘지 않는다.
    let deep = SegmentParams {
        merge_weak: false,
        seed_h: 50.0,
        ..p
    };
    let out = segment_grains(&step, &no_edges, &region, &deep).unwrap();
    assert_eq!((out.stats.seeds, out.n_regions), (1, 1));
}

/// (d) 가짜 짧은 경계 조각을 뿌려도 영역 수가 크게 늘지 않는다.
///
/// 조각은 길이 3~6 화소(대각선이면 약 4~8.5 화소)의 선분이고, 참 조각 하나에 평균 하나꼴로 아무 데나 뿌린다.
/// 가짜 조각은 밝기 차가 전혀 없는 곳에 놓이므로, 그것 때문에 생긴 경계는 "받침 비율이 문턱(0.35) 미만"일 때만
/// 약한 경계로 합쳐진다. 즉 가짜 조각이 갈라진 경계 길이의 1/3쯤을 넘게 받치면 진짜 경계로 취급되어 남는다.
/// grain이 가짜 조각보다 충분히 크면(여기서는 지름 45 화소쯤) 거의 늘지 않고,
/// grain이 작으면(지름 27 화소쯤) 조각 하나가 grain 폭의 1/4~1/3을 차지해 더 많이 남는다.
#[test]
fn d_fake_short_edges_do_not_inflate_the_count() {
    // (영상 크기, 점 사이 최소 거리, 허용하는 영역 수 증가율)
    for &(w, h, dist, limit) in &[
        (480usize, 360usize, 40.0f64, 0.05f64),
        (360, 270, 24.0, 0.10),
    ] {
        let mut worst = 0.0f64;
        for seed in [51u64, 52, 53, 54, 55] {
            let s = voronoi_scene(w, h, dist, seed);
            let mut rng = Rng::new(seed * 1000 + 3);
            let edges = add_fake_edges(&s.edges, s.n, 3, 6, &mut rng);
            let out = run(&s, &edges, &edges_only());
            check_shape(&out, &s);
            let score = compare_label_maps(&out.labels, &s.truth, 2.0).unwrap();
            let extra = out.n_regions as f64 / s.n as f64 - 1.0;
            // 정리 단계를 끄면 가짜 조각이 만든 영역이 그대로 남는다(정리 단계가 하는 일을 보여 준다).
            let raw = SegmentParams {
                merge_weak: false,
                min_area_px: 0,
                ..edges_only()
            };
            let out_raw = run(&s, &edges, &raw);
            println!(
                "(d) 간격 {dist} seed {seed}: 참 {} 찾음 {} ({:+.1}%) 정리 끔 {} F1 {:.4} {:?}",
                s.n,
                out.n_regions,
                extra * 100.0,
                out_raw.n_regions,
                score.boundary.f1,
                out.stats
            );
            assert!(out.n_regions >= s.n, "seed {seed}: 참 조각이 사라졌다");
            assert!(
                extra <= limit,
                "간격 {dist} seed {seed}: 영역 수가 {:.1}% 늘었다",
                extra * 100.0
            );
            assert!(
                score.boundary.f1 >= 0.97,
                "간격 {dist} seed {seed}: F1 {}",
                score.boundary.f1
            );
            assert!(out_raw.n_regions >= out.n_regions);
            worst = worst.max(extra);
        }
        println!("(d) 간격 {dist}: 가장 많이 는 경우 {:+.1}%", worst * 100.0);
    }
}

/// (f) 설정을 바꿨을 때의 단조성.
#[test]
fn f_monotone_in_settings() {
    let s = voronoi_scene(320, 240, 16.0, 61);
    let mut rng = Rng::new(61_001);
    let (edges, _) = erase_gaps(&s.edges, 0.25, &mut rng);
    let edges = add_fake_edges(&edges, s.n * 2, 3, 9, &mut rng);
    let base = edges_only();

    // min_area_px를 키우면 영역 수가 늘지 않는다(쌍정 띠 남기기를 켠 채로도).
    for keep in [true, false] {
        let mut prev = u32::MAX;
        for min_area in [0u32, 1, 2, 5, 10, 20, 40, 80, 160, 400, 1000, 5000, 100_000] {
            let p = SegmentParams {
                min_area_px: min_area,
                keep_twin_bands: keep,
                ..base
            };
            let out = run(&s, &edges, &p);
            check_shape(&out, &s);
            assert!(
                out.n_regions <= prev,
                "min_area {min_area}: {} > {prev}",
                out.n_regions
            );
            if !keep && min_area > 0 {
                // 쌍정 띠를 남기지 않으면 맞닿은 이웃이 있는 한 작은 영역이 남지 않는다.
                let smallest = out.regions.iter().map(|r| r.area).min().unwrap();
                assert!(
                    out.n_regions == 1 || smallest >= min_area.min(320 * 240),
                    "min_area {min_area}: {smallest}"
                );
            }
            prev = out.n_regions;
        }
        if !keep {
            assert_eq!(prev, 1, "아주 큰 최소 넓이에서는 한 영역만 남는다");
        }
    }

    // seed_h를 키우면 씨앗 수가 늘지 않는다.
    let mut prev = u32::MAX;
    for seed_h in [0.0f32, 0.5, 1.0, 1.5, 2.0, 3.0, 5.0, 10.0, 100.0] {
        let p = SegmentParams {
            seed_h,
            merge_weak: false,
            min_area_px: 0,
            ..base
        };
        let out = run(&s, &edges, &p);
        assert!(
            out.stats.seeds <= prev,
            "seed_h {seed_h}: {} > {prev}",
            out.stats.seeds
        );
        // 정리 단계를 끄면 영역 수는 씨앗 수와 닫힌 조각 수, 외딴 조각 수의 합이다.
        assert_eq!(
            out.n_regions,
            out.stats.seeds + out.stats.enclosed_pieces + out.stats.orphan_pieces
        );
        prev = out.stats.seeds;
    }

    // 약한 경계 합치기는 영역 수를 줄이기만 한다(작은 영역 정리를 끈 상태에서).
    let off = run(
        &s,
        &edges,
        &SegmentParams {
            merge_weak: false,
            min_area_px: 0,
            ..base
        },
    );
    let on = run(
        &s,
        &edges,
        &SegmentParams {
            merge_weak: true,
            min_area_px: 0,
            ..base
        },
    );
    assert_eq!(on.n_regions + on.stats.merged_weak, off.n_regions);
    // 받침 문턱을 0으로 두면(밝기 차 없음 규칙도 꺼져 있으므로) 켜도 아무것도 합치지 않는다.
    let out = run(
        &s,
        &edges,
        &SegmentParams {
            weak_support: 0.0,
            min_area_px: 0,
            ..base
        },
    );
    assert_eq!(out.stats.merged_weak, 0);
    assert_eq!(out.labels, off.labels);
    // 문턱을 키우면 합치는 수가 줄지 않는다.
    let mut prev = 0u32;
    for weak_contrast in [0.0f32, 2.0, 8.0, 30.0, 300.0] {
        let p = SegmentParams {
            weak_contrast,
            min_area_px: 0,
            ..base
        };
        let out = run(&s, &edges, &p);
        assert!(
            out.stats.merged_weak >= prev,
            "weak_contrast {weak_contrast}"
        );
        prev = out.stats.merged_weak;
    }
}

/// 결정성: 같은 입력이면 몇 번을 돌려도, 여러 스레드에서 동시에 돌려도 같은 결과.
#[test]
fn deterministic_across_runs_and_threads() {
    let s = voronoi_scene(300, 200, 16.0, 71);
    let mut rng = Rng::new(71_001);
    let (edges, _) = erase_gaps(&s.edges, 0.2, &mut rng);
    let edges = add_fake_edges(&edges, s.n, 3, 8, &mut rng);
    let p = SegmentParams::default();
    let first = run(&s, &edges, &p);
    let second = run(&s, &edges, &p);
    assert_eq!(first, second);
    let results: Vec<SegmentOutput> = std::thread::scope(|scope| {
        let handles: Vec<_> = (0..4)
            .map(|_| scope.spawn(|| run(&s, &edges, &p)))
            .collect();
        handles
            .into_iter()
            .map(|h| h.join().expect("스레드"))
            .collect()
    });
    for r in &results {
        assert_eq!(*r, first);
    }
}
