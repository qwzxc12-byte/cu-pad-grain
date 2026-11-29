//! 흐름 함수가 공개 부품을 차례로 부른 것과 같은 결과를 내는지 확인한다.
//!
//! `segment_grains`는 속도를 위해 정수 제곱 거리로 정렬하고 테두리를 덧댄 격자에서 돌지만,
//! 정리 단계(약한 경계 합치기, 작은 영역 정리)를 끄면 공개 함수만으로 똑같이 따라 할 수 있어야 한다.

mod common;

use common::{Rng, add_fake_edges, erase_gaps, relabel_raster, scene_from, spaced_sites, voronoi};
use pg_img::{Gray8, Image, Labels, Mask};
use pg_segment::{
    Connectivity, SegmentParams, boundary_mask, dilate, edt, edt_squared,
    fill_unlabeled_by_intensity, find_seeds, label_components, segment_grains, sqrt_distance,
    watershed,
};

/// 공개 부품만으로 1~4단계와 7단계를 따라 한다. `(번호 지도, 씨앗 수, 닫힌 조각 수, 외딴 조각 수)`를 돌려준다.
fn by_parts(
    edges: &Mask,
    region: &Mask,
    intensity: &Gray8,
    p: &SegmentParams,
) -> (Labels, u32, u32, u32) {
    let (w, h) = (edges.w, edges.h);
    let edge_in: Mask = Image {
        w,
        h,
        data: edges
            .data
            .iter()
            .zip(&region.data)
            .map(|(&e, &r)| u8::from(e != 0 && r != 0))
            .collect(),
    };
    let thick = dilate(&edge_in, p.edge_dilate).unwrap();
    let interior: Mask = Image {
        w,
        h,
        data: region
            .data
            .iter()
            .zip(&thick.data)
            .map(|(&r, &e)| u8::from(r != 0 && e == 0))
            .collect(),
    };
    let dist = edt(&interior, true).unwrap();
    let conn = if p.edge_dilate == 0 {
        Connectivity::Four
    } else {
        Connectivity::Eight
    };
    let seeds = find_seeds(&dist, &interior, p.seed_h, conn).unwrap();
    let mut basins = watershed(&dist, &seeds.markers, &interior, conn).unwrap();
    let n_seeds = seeds.seeds.len() as u32;
    // 3-1단계를 정의 그대로 따라 한다: 경계 화소가 아닌 화소들의 4연결 성분 가운데 grain 속이 한 화소도 없는 것.
    let free: Mask = Image {
        w,
        h,
        data: region
            .data
            .iter()
            .zip(&edge_in.data)
            .map(|(&r, &e)| u8::from(r != 0 && e == 0))
            .collect(),
    };
    let (comp, n_comp) = label_components(&free, Connectivity::Four).unwrap();
    let mut has_interior = vec![false; n_comp as usize + 1];
    for (&c, &g) in comp.data.iter().zip(&interior.data) {
        if g != 0 {
            has_interior[c as usize] = true;
        }
    }
    let mut piece_id = vec![0u32; n_comp as usize + 1];
    let mut enclosed = 0u32;
    for c in 1..=n_comp as usize {
        if !has_interior[c] {
            enclosed += 1;
            piece_id[c] = n_seeds + enclosed;
        }
    }
    for (b, &c) in basins.data.iter_mut().zip(&comp.data) {
        if piece_id[c as usize] != 0 {
            *b = piece_id[c as usize];
        }
    }
    // 4단계: 경계 화소는 밝기가 더 닮은 이웃 grain에 붙인다(분석 흐름과 같은 공개 부품).
    let filled = fill_unlabeled_by_intensity(&basins, region, intensity).unwrap();
    let mut labels = filled.labels;
    let n_before_orphans = n_seeds + enclosed;
    let mut orphans = 0;
    if filled.unreached > 0 {
        let orphan: Mask = Image {
            w,
            h,
            data: labels
                .data
                .iter()
                .zip(&region.data)
                .map(|(&l, &r)| u8::from(l == 0 && r != 0))
                .collect(),
        };
        let (pieces, count) = label_components(&orphan, Connectivity::Four).unwrap();
        for (l, &q) in labels.data.iter_mut().zip(&pieces.data) {
            if q != 0 {
                *l = n_before_orphans + q;
            }
        }
        orphans = count;
    }
    (relabel_raster(&labels).0, n_seeds, enclosed, orphans)
}

#[test]
fn pipeline_without_cleanup_equals_the_public_parts() {
    let (w, h) = (260usize, 190usize);
    let mut enclosed_total = 0u32;
    for seed in [81u64, 82, 83] {
        let mut rng = Rng::new(seed);
        let sites = spaced_sites(w, h, 15.0, 3000, &mut rng);
        let labels = voronoi(w, h, &sites);
        // 구멍이 하나 뚫린 영역(영역 밖이 안쪽에도 있는 경우)을 쓴다.
        let mut region = Mask::new(w, h);
        for y in 8..h - 12 {
            for x in 10..w - 6 {
                let hole = (100..130).contains(&x) && (70..95).contains(&y);
                region.set(x, y, u8::from(!hole));
            }
        }
        let s = scene_from(&labels, &region, 40, 220, &mut rng);
        let (edges, _) = erase_gaps(&s.edges, 0.2, &mut rng);
        let mut edges = add_fake_edges(&edges, s.n * 2, 2, 9, &mut rng);
        // 경계 화소로만 덮인 외딴 조각도 하나 만든다(어느 번호에도 닿지 않는 조각).
        for y in 0..h {
            for x in 0..w {
                if (20..26).contains(&x) && (20..26).contains(&y) {
                    edges.set(x, y, 1);
                }
            }
        }
        for dil in 0..=3u32 {
            for seed_h in [0.0f32, 1.5, 3.0] {
                let p = SegmentParams {
                    edge_dilate: dil,
                    seed_h,
                    merge_weak: false,
                    min_area_px: 0,
                    // 공개 부품으로 다시 만든 기준에는 가장자리 여백이 없다.
                    edge_margin: 0,
                    ..SegmentParams::default()
                };
                let out = segment_grains(&s.intensity, &edges, &s.region, &p).unwrap();
                let (expect, n_seeds, enclosed, orphans) =
                    by_parts(&edges, &s.region, &s.intensity, &p);
                let tag = format!("seed {seed} dil {dil} h {seed_h}");
                assert_eq!(out.stats.seeds, n_seeds, "{tag}");
                assert_eq!(out.stats.enclosed_pieces, enclosed, "{tag}");
                assert_eq!(out.stats.orphan_pieces, orphans, "{tag}");
                assert_eq!(out.labels, expect, "{tag}");
                assert_eq!(out.n_regions, n_seeds + enclosed + orphans, "{tag}");
                if dil == 0 {
                    assert_eq!(enclosed, 0, "{tag}: 팽창하지 않으면 덮인 화소가 없다");
                }
                enclosed_total += enclosed;
            }
        }
    }
    println!("공개 부품과 견준 장면들에서 닫힌 조각 합: {enclosed_total}");
    assert!(enclosed_total > 0, "닫힌 조각이 한 번도 나오지 않았다");
}

#[test]
fn isolated_edge_blob_gets_its_own_label() {
    // 영역의 한 조각(좁은 목으로도 이어지지 않은 섬)이 통째로 경계 화소로 덮여 있으면 새 번호를 받는다.
    let (w, h) = (40usize, 20usize);
    let mut region = Mask::new(w, h);
    let mut edges = Mask::new(w, h);
    for y in 2..18 {
        for x in 2..20 {
            region.set(x, y, 1);
        }
    }
    for y in 6..12 {
        for x in 26..34 {
            region.set(x, y, 1);
            edges.set(x, y, 1);
        }
    }
    let g = pg_img::Gray8::filled(w, h, 100);
    let p = SegmentParams {
        merge_weak: false,
        min_area_px: 0,
        // 섬 전체가 가장자리 여백 안이라 여백을 두면 경계 화소가 모두 빠진다.
        edge_margin: 0,
        ..SegmentParams::default()
    };
    let out = segment_grains(&g, &edges, &region, &p).unwrap();
    assert_eq!(
        (out.stats.seeds, out.stats.orphan_pieces, out.n_regions),
        (1, 1, 2)
    );
    assert_eq!(out.labels.get(5, 5), 1);
    assert_eq!(out.labels.get(30, 8), 2);
    assert_eq!(out.regions[1].area, 48);
    let (expect, _, enclosed, _) = by_parts(&edges, &region, &g, &p);
    assert_eq!(out.labels, expect);
    assert_eq!((out.stats.enclosed_pieces, enclosed), (0, 0));
}

/// 아무 입력·설정에서나 지켜야 하는 약속을 작은 무작위 영상 400개로 본다.
///
/// - 오류 없이 끝난다(범위 안의 설정이므로).
/// - 영역 안 화소는 `1..=n_regions` 번호를, 영역 밖 화소는 0을 갖고, 번호는 래스터 순서로 처음 나오는 차례다.
/// - 영역 요약(넓이, 밝기 합, 평균)이 번호 지도와 맞는다.
/// - 영역 수 = 씨앗 수 + 외딴 조각 수 - 합친 횟수.
/// - 작은 영역 정리를 켰으면, 남은 작은 영역 가운데 이웃이 있는 것은 모두 쌍정 띠로 남긴 영역이다.
/// - 영역마다 하나로 이어져 있다(경계를 팽창하지 않으면 4연결, 팽창하면 8연결).
/// - 같은 입력으로 다시 돌리면 같은 결과가 나온다.
#[test]
fn random_inputs_keep_the_output_promises() {
    let mut rng = Rng::new(0x5EED_0041);
    let mut total_regions = 0u32;
    let mut total_small_kept = 0u32;
    let mut total_enclosed = 0u32;
    for case in 0..400 {
        let (w, h) = (1 + rng.below(28) as usize, 1 + rng.below(28) as usize);
        let n = w * h;
        // 홀수 번째는 "줄 장면": 가로줄·세로줄 경계 몇 개로 칸을 나누고 칸마다 밝기를 달리한다
        // (얇은 띠 모양 영역과 쌍정 띠 판정이 나오게 하려는 것). 짝수 번째는 흩뿌린 잡음 장면이다.
        let lined = case % 2 == 1;
        let edge_pct = if lined {
            [0u32, 0, 3][rng.below(3) as usize]
        } else {
            [0u32, 3, 10, 25, 60, 100][rng.below(6) as usize]
        };
        let region_pct = if lined {
            [100u32, 100, 95][rng.below(3) as usize]
        } else {
            [100u32, 100, 90, 60, 20, 0][rng.below(6) as usize]
        };
        let levels = 1 + rng.below(6);
        let mut edges: Mask = Image {
            w,
            h,
            data: (0..n)
                .map(|_| u8::from(rng.below(100) < edge_pct))
                .collect(),
        };
        // 0이 아닌 값은 모두 1로 본다는 약속도 함께 본다(1 말고 다른 값도 섞는다).
        let region: Mask = Image {
            w,
            h,
            data: (0..n)
                .map(|_| {
                    if rng.below(100) < region_pct {
                        1 + rng.below(3) as u8 * 100
                    } else {
                        0
                    }
                })
                .collect(),
        };
        let mut intensity: Gray8 = Image {
            w,
            h,
            data: (0..n).map(|_| (rng.below(levels) * 40) as u8).collect(),
        };
        if lined {
            let (mut row_cut, mut col_cut) = (vec![false; h], vec![false; w]);
            for _ in 0..1 + rng.below(6) {
                if rng.below(2) == 0 {
                    row_cut[rng.below(h as u32) as usize] = true;
                } else {
                    col_cut[rng.below(w as u32) as usize] = true;
                }
            }
            let (mut row_band, mut col_band) = (0u32, vec![0u32; w]);
            for x in 1..w {
                col_band[x] = col_band[x - 1] + u32::from(col_cut[x - 1]);
            }
            for (y, &cut_here) in row_cut.iter().enumerate() {
                for x in 0..w {
                    if cut_here || col_cut[x] {
                        edges.set(x, y, 1);
                    }
                    // 칸마다 밝기를 달리하고, 잡음은 작게(0~9 DN) 얹는다.
                    let cell = (row_band * 3 + col_band[x] * 5) % 6;
                    intensity.set(x, y, (cell * 45 + rng.below(10)) as u8);
                }
                row_band += u32::from(cut_here);
            }
        }
        let p = SegmentParams {
            edge_dilate: rng.below(4),
            seed_h: [0.0f32, 0.5, 1.5, 4.0][rng.below(4) as usize],
            min_area_px: [0u32, 1, 5, 20, 200][rng.below(5) as usize],
            merge_weak: rng.below(2) == 0,
            weak_contrast: [0.0f32, 8.0, 50.0, 300.0][rng.below(4) as usize],
            weak_support: [0.0f32, 0.35, 1.0, 2.0][rng.below(4) as usize],
            keep_twin_bands: rng.below(2) == 0,
            twin_min_contrast: [0.0f32, 12.0, 100.0][rng.below(3) as usize],
            tiny_area_px: [0u32, 6, 30][rng.below(3) as usize],
            edge_margin: [0u32, 0, 3, 16][rng.below(4) as usize],
            flat_contrast: [0.0f32, 4.0, 60.0][rng.below(3) as usize],
            rough_factor: if case % 3 == 2 { 2.5 } else { 1.0 },
            // 난수를 쓰지 않고 다섯 번에 한 번만 켠다(나머지 경우의 장면이 바뀌지 않게).
            min_area_rel: if case % 5 == 4 { 0.02 } else { 0.0 },
            // 대비 배수와 흐린 조각 정리도 난수 없이 경우 번호로 켠다.
            contrast_scale: if case % 7 == 6 { 0.5 } else { 1.0 },
            faint_area_factor: if case % 4 == 3 { 3.0 } else { 1.0 },
            faint_contrast: if case % 4 == 3 { 5.0 } else { 0.0 },
        };
        let tag = format!("case {case} {w}x{h} 경계 {edge_pct}% 영역 {region_pct}% {p:?}");
        let out = segment_grains(&intensity, &edges, &region, &p)
            .unwrap_or_else(|e| panic!("{tag}: {e}"));

        // 번호 범위, 래스터 순 번호, 요약.
        let nr = out.n_regions as usize;
        let mut next = 1u32;
        let mut area = vec![0u32; nr + 1];
        let mut sum = vec![0u64; nr + 1];
        for i in 0..n {
            let l = out.labels.data[i];
            if region.data[i] == 0 {
                assert_eq!(l, 0, "{tag}");
                continue;
            }
            assert!(l >= 1 && l as usize <= nr, "{tag}");
            assert!(l <= next, "{tag}: 번호가 래스터 순이 아니다");
            if l == next {
                next += 1;
            }
            area[l as usize] += 1;
            sum[l as usize] += intensity.data[i] as u64;
        }
        assert_eq!(next as usize - 1, nr, "{tag}");
        assert_eq!(out.regions.len(), nr, "{tag}");
        for (k, r) in out.regions.iter().enumerate() {
            assert_eq!((r.area, r.sum), (area[k + 1], sum[k + 1]), "{tag}");
            assert_eq!(r.mean, r.sum as f64 / r.area as f64, "{tag}");
        }

        // 영역 수의 셈.
        let st = out.stats;
        assert_eq!(
            out.n_regions + st.merged_weak + st.merged_small,
            st.seeds + st.enclosed_pieces + st.orphan_pieces,
            "{tag}"
        );
        if p.edge_dilate == 0 {
            assert_eq!(st.enclosed_pieces, 0, "{tag}");
        }
        total_enclosed += st.enclosed_pieces;
        if !p.merge_weak {
            assert_eq!(st.merged_weak, 0, "{tag}");
        }
        if p.min_area_px <= 1 && p.min_area_rel == 0.0 {
            assert_eq!((st.merged_small, st.kept_twin_bands), (0, 0), "{tag}");
        }
        if !p.keep_twin_bands {
            assert_eq!(st.kept_twin_bands, 0, "{tag}");
        }

        // 남은 작은 영역 가운데 이웃이 있는 것은 모두 쌍정 띠로 남긴 영역이다
        // (상대 기준을 쓰면 실제 최소 넓이가 min_area_px보다 클 수 있어 이 셈이 맞지 않는다).
        if p.min_area_px > 1 && p.min_area_rel == 0.0 {
            let mut has_neighbor = vec![false; nr + 1];
            for y in 0..h {
                for x in 0..w {
                    let a = out.labels.get(x, y);
                    for (dx, dy) in [(1usize, 0usize), (0, 1)] {
                        if x + dx < w && y + dy < h {
                            let b = out.labels.get(x + dx, y + dy);
                            if a != 0 && b != 0 && a != b {
                                has_neighbor[a as usize] = true;
                                has_neighbor[b as usize] = true;
                            }
                        }
                    }
                }
            }
            let small_left = (1..=nr)
                .filter(|&k| area[k] < p.min_area_px && has_neighbor[k])
                .count() as u32;
            assert_eq!(small_left, st.kept_twin_bands, "{tag}");
            total_small_kept += small_left;
        }

        // 영역마다 하나로 이어져 있다.
        let conn = if p.edge_dilate == 0 {
            Connectivity::Four
        } else {
            Connectivity::Eight
        };
        for k in 1..=out.n_regions {
            let one: Mask = Image {
                w,
                h,
                data: out.labels.data.iter().map(|&l| u8::from(l == k)).collect(),
            };
            let (_, pieces) = label_components(&one, conn).unwrap();
            assert_eq!(pieces, 1, "{tag}: 영역 {k}가 {pieces}조각이다");
        }

        // 같은 입력이면 같은 결과.
        assert_eq!(
            segment_grains(&intensity, &edges, &region, &p).unwrap(),
            out,
            "{tag}"
        );
        total_regions += out.n_regions;
    }
    println!(
        "무작위 400개: 영역 합 {total_regions}, 쌍정 띠로 남긴 작은 영역 합 {total_small_kept}, 닫힌 조각 합 {total_enclosed}"
    );
    assert!(
        total_enclosed >= 10,
        "닫힌 조각이 나온 경우가 너무 적다: {total_enclosed}"
    );
    assert!(
        total_regions > 1500,
        "시험이 너무 싱겁다: 영역 합 {total_regions}"
    );
    assert!(
        total_small_kept >= 10,
        "쌍정 띠로 남긴 경우가 너무 적다: {total_small_kept}"
    );
}

#[test]
fn distance_parts_agree_with_each_other() {
    // edt = sqrt(edt_squared), 경계 마스크의 거리 변환으로 잰 거리도 같은 약속을 따른다.
    let mut rng = Rng::new(91);
    let (w, h) = (64usize, 48usize);
    let sites = spaced_sites(w, h, 9.0, 500, &mut rng);
    let labels = voronoi(w, h, &sites);
    let b = boundary_mask(&labels, false).unwrap();
    let not_b: Mask = Image {
        w,
        h,
        data: b.data.iter().map(|&v| u8::from(v == 0)).collect(),
    };
    let sq = edt_squared(&not_b, false).unwrap();
    assert_eq!(edt(&not_b, false).unwrap(), sqrt_distance(&sq).unwrap());
    for (i, &v) in b.data.iter().enumerate() {
        assert_eq!(v != 0, sq.data[i] == 0);
    }
}
