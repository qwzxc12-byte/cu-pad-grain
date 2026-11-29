//! 합성 이미지로 조정하며 더한 규칙: 가장자리 여백, "밝기 차 없음" 문턱, 구불구불한 경계, 상대 최소 넓이,
//! 구역으로 나눠 나누기(접합선을 경계 후보로 넣기).

mod common;

use common::paint;
use pg_img::{Gray8, Image, Labels, Mask};
use pg_segment::{
    ROUGH_TORTUOSITY, SegmentError, SegmentParams, boundary_mask, build_rag, segment_grains,
    segment_grains_zoned,
};

/// 새 규칙을 모두 끈 설정(Canny 경계 그대로 나눈다).
fn plain() -> SegmentParams {
    SegmentParams {
        edge_margin: 0,
        flat_contrast: 0.0,
        rough_factor: 1.0,
        min_area_rel: 0.0,
        min_area_px: 0,
        ..SegmentParams::default()
    }
}

/// 왼쪽(1) / 오른쪽(2)을 `x0`에서 가른 번호 지도.
fn halves(w: usize, h: usize, x0: usize) -> Labels {
    let mut l = Labels::new(w, h);
    for y in 0..h {
        for x in 0..w {
            l.set(x, y, if x < x0 { 1 } else { 2 });
        }
    }
    l
}

/// 바탕(1) 안의 네모(2).
fn island(w: usize, h: usize, x0: usize, y0: usize, side: usize) -> Labels {
    let mut l = Labels::filled(w, h, 1);
    for y in y0..y0 + side {
        for x in x0..x0 + side {
            l.set(x, y, 2);
        }
    }
    l
}

fn full(w: usize, h: usize) -> Mask {
    Mask::filled(w, h, 1)
}

fn run(truth: &Labels, values: &[u8], p: &SegmentParams) -> u32 {
    let g = paint(truth, values);
    let e = boundary_mask(truth, false).unwrap();
    segment_grains(&g, &e, &full(truth.w, truth.h), p)
        .unwrap()
        .n_regions
}

#[test]
fn flat_contrast_merges_supported_boundaries_without_a_brightness_step() {
    let truth = halves(80, 60, 40);
    // 밝기 차 2 DN: 경계선이 뚜렷해도(받침 1) 문턱 3 DN이면 합치고, 문턱 0이면 남긴다.
    let on = SegmentParams {
        flat_contrast: 3.0,
        ..plain()
    };
    assert_eq!(run(&truth, &[0, 100, 102], &plain()), 2);
    assert_eq!(run(&truth, &[0, 100, 102], &on), 1);
    // 밝기 차가 문턱보다 크면 남는다.
    assert_eq!(run(&truth, &[0, 100, 110], &on), 2);
}

#[test]
fn tortuosity_is_one_for_monotone_lines_and_two_for_closed_loops() {
    let g: Gray8 = Image {
        w: 80,
        h: 60,
        data: vec![100; 80 * 60],
    };
    let none: Mask = Mask::filled(80, 60, 0);
    // 곧은 세로선.
    let rag = build_rag(&halves(80, 60, 40), &g, &none, 0).unwrap();
    assert_eq!(rag.edges.len(), 1);
    assert!((rag.edges[0].tortuosity() - 1.0).abs() < 1e-12);
    // 계단(대각선): 한쪽으로만 나아가므로 1이다.
    let mut stairs = Labels::new(80, 60);
    for y in 0..60 {
        for x in 0..80 {
            stairs.set(x, y, if x < 10 + y { 1 } else { 2 });
        }
    }
    let rag = build_rag(&stairs, &g, &none, 0).unwrap();
    assert!((rag.edges[0].tortuosity() - 1.0).abs() < 1e-12);
    // 닫힌 네모: 둘레 4s를 상자 (s + s + 1)로 나눈 값, 2에 가깝다.
    let rag = build_rag(&island(80, 60, 20, 15, 20), &g, &none, 0).unwrap();
    let t = rag.edges[0].tortuosity();
    assert!(t > 1.9 && t <= 2.0, "{t}");
    assert!(rag.edges[0].tortuosity() >= ROUGH_TORTUOSITY);
}

#[test]
fn rough_factor_raises_the_flat_threshold_only_for_winding_boundaries() {
    // 밝기 차 6 DN. flat 3 DN, 배수 3이면 구불구불한 경계의 문턱은 9 DN이다.
    let p = SegmentParams {
        flat_contrast: 3.0,
        rough_factor: 3.0,
        ..plain()
    };
    // 닫힌 섬(구불구불함 2): 합친다.
    let isl = island(100, 80, 30, 20, 40);
    assert_eq!(run(&isl, &[0, 100, 106], &p), 1);
    // 곧은 경계(구불구불함 1): 같은 밝기 차라도 남긴다.
    assert_eq!(run(&halves(100, 80, 50), &[0, 100, 106], &p), 2);
    // 밝기 차가 높인 문턱보다 크면 섬도 남는다. 배수 1이면 따로 두지 않는다.
    assert_eq!(run(&isl, &[0, 100, 112], &p), 2);
    let off = SegmentParams {
        rough_factor: 1.0,
        ..p
    };
    assert_eq!(run(&isl, &[0, 100, 106], &off), 2);
}

#[test]
fn edge_margin_ignores_edges_hugging_the_region_outline() {
    // 분석 영역은 가운데 네모. 영역 윤곽에서 2화소 안쪽에 윤곽을 따라 도는 가짜 경계선이 있다.
    let (w, h) = (100usize, 80usize);
    let mut region = Mask::filled(w, h, 0);
    let mut edges = Mask::filled(w, h, 0);
    for y in 10..70 {
        for x in 10..90 {
            region.set(x, y, 1);
            let ring = x == 12 || x == 87 || y == 12 || y == 67;
            if ring && (12..=87).contains(&x) && (12..=67).contains(&y) {
                edges.set(x, y, 1);
            }
        }
    }
    let g: Gray8 = Image {
        w,
        h,
        data: vec![120; w * h],
    };
    // 합치기 규칙을 모두 끄고 본다: 여백 0이면 테두리 띠가 따로 나오고, 여백 3이면 나오지 않는다.
    let base = SegmentParams {
        merge_weak: false,
        ..plain()
    };
    let without = segment_grains(&g, &edges, &region, &base).unwrap();
    assert!(without.n_regions >= 2, "{}", without.n_regions);
    let with = segment_grains(
        &g,
        &edges,
        &region,
        &SegmentParams {
            edge_margin: 3,
            ..base
        },
    )
    .unwrap();
    assert_eq!(with.n_regions, 1);
    // 영상 테두리는 "영역 밖"으로 치지 않는다: 영역이 영상 전체이면 테두리 근처 경계도 그대로 쓴다.
    let truth = halves(80, 60, 2);
    let e = boundary_mask(&truth, false).unwrap();
    let gg = paint(&truth, &[0, 60, 160]);
    let out = segment_grains(
        &gg,
        &e,
        &full(80, 60),
        &SegmentParams {
            edge_margin: 3,
            ..base
        },
    )
    .unwrap();
    assert_eq!(out.n_regions, 2);
}

#[test]
fn relative_min_area_scales_with_the_typical_grain() {
    // 큰 grain 둘(각 60x80)과 작은 조각(6x6 = 36화소, 한쪽 grain 안, 밝기 차 큼).
    let (w, h) = (120usize, 80usize);
    let mut truth = halves(w, h, 60);
    for y in 30..36 {
        for x in 20..26 {
            truth.set(x, y, 3);
        }
    }
    let values = [0u8, 80, 160, 200];
    let keep = SegmentParams {
        keep_twin_bands: false,
        ..plain()
    };
    assert_eq!(run(&truth, &values, &keep), 3);
    // 대표 넓이(약 4800)의 1 %는 48화소: 36화소 조각은 합친다. 0.5 %(24화소)면 남긴다.
    let one = SegmentParams {
        min_area_rel: 0.01,
        ..keep
    };
    assert_eq!(run(&truth, &values, &one), 2);
    let half = SegmentParams {
        min_area_rel: 0.005,
        ..keep
    };
    assert_eq!(run(&truth, &values, &half), 3);
    // 화소 기준과 상대 기준 가운데 큰 쪽을 쓴다.
    let px = SegmentParams {
        min_area_px: 40,
        min_area_rel: 0.005,
        ..keep
    };
    assert_eq!(run(&truth, &values, &px), 2);
    // 범위 밖 값은 오류.
    let bad = SegmentParams {
        min_area_rel: f32::NAN,
        ..keep
    };
    let g = paint(&truth, &values);
    let e = boundary_mask(&truth, false).unwrap();
    assert!(matches!(
        segment_grains(&g, &e, &full(w, h), &bad),
        Err(SegmentError::BadParam { .. })
    ));
}

/// 위(구역 1) / 아래(구역 2)를 `y0`에서 가른 구역 지도.
fn zones(w: usize, h: usize, y0: usize) -> Image<u8> {
    Image {
        w,
        h,
        data: (0..w * h).map(|i| if i / w < y0 { 1 } else { 2 }).collect(),
    }
}

#[test]
fn zoned_segmentation_puts_boundaries_exactly_on_the_zone_line() {
    // 위 grain(밝기 80)과 아래 grain(밝기 160)의 참 경계는 y = 40인데, Canny 경계는 한 화소 아래(y = 41)에 있다.
    let (w, h, y0) = (100usize, 80usize, 40usize);
    let mut g: Gray8 = Image {
        w,
        h,
        data: vec![0; w * h],
    };
    let mut edges = Mask::filled(w, h, 0);
    for y in 0..h {
        for x in 0..w {
            g.set(x, y, if y < y0 { 80 } else { 160 });
            if y == y0 + 1 {
                edges.set(x, y, 1);
            }
        }
    }
    // 접합선과 Canny 경계 사이에 낀 한 줄은 아래 grain과 밝기가 같으므로 "밝기 차 없음" 규칙으로 아래에 붙는다.
    let p = SegmentParams {
        edge_dilate: 1,
        flat_contrast: 3.0,
        ..plain()
    };
    let z = zones(w, h, y0);
    let out = segment_grains_zoned(&g, &edges, &full(w, h), &z, &p).unwrap();
    assert_eq!(out.n_regions, 2);
    for x in 0..w {
        // 접합선 바로 위아래 화소는 어디서나 번호가 다르다(넘은 grain 없음).
        assert_ne!(out.labels.get(x, y0 - 1), out.labels.get(x, y0), "x = {x}");
        assert_eq!(out.labels.get(x, 0), out.labels.get(x, y0 - 1));
        assert_eq!(out.labels.get(x, h - 1), out.labels.get(x, y0));
    }
    // 같은 입력이면 같은 결과.
    let again = segment_grains_zoned(&g, &edges, &full(w, h), &z, &p).unwrap();
    assert_eq!(out, again);
}

#[test]
fn zoned_segmentation_remerges_a_grain_that_crosses_the_zone_line() {
    // 왼쪽 절반은 위아래가 한 grain(밝기 100, 경계 없음), 오른쪽 절반은 위(60)·아래(180)가 다른 grain.
    let (w, h, y0) = (120usize, 80usize, 40usize);
    let mut truth = Labels::new(w, h);
    for y in 0..h {
        for x in 0..w {
            truth.set(
                x,
                y,
                if x < 60 {
                    1
                } else if y < y0 {
                    2
                } else {
                    3
                },
            );
        }
    }
    let g = paint(&truth, &[0, 100, 60, 180]);
    let e = boundary_mask(&truth, false).unwrap();
    let z = zones(w, h, y0);
    let p = plain();
    let out = segment_grains_zoned(&g, &e, &full(w, h), &z, &p).unwrap();
    assert_eq!(out.n_regions, 3);
    // 넘은 grain은 접합선 위아래가 같은 번호, 넘지 않은 쪽은 다른 번호.
    assert_eq!(out.labels.get(20, y0 - 1), out.labels.get(20, y0));
    assert_ne!(out.labels.get(100, y0 - 1), out.labels.get(100, y0));
    // 약한 경계 합치기를 끄면 구역 사이의 선이 모두 경계로 남는다.
    let off = SegmentParams {
        merge_weak: false,
        ..p
    };
    let out = segment_grains_zoned(&g, &e, &full(w, h), &z, &off).unwrap();
    assert_ne!(out.labels.get(20, y0 - 1), out.labels.get(20, y0));
    // 구역이 하나뿐이면 구역 없이 나눈 것과 같다.
    let one: Image<u8> = Image {
        w,
        h,
        data: vec![7; w * h],
    };
    let a = segment_grains_zoned(&g, &e, &full(w, h), &one, &p).unwrap();
    let b = segment_grains(&g, &e, &full(w, h), &p).unwrap();
    assert_eq!(a.labels, b.labels);
}

#[test]
fn zoned_segmentation_rejects_a_zone_map_of_another_size() {
    let truth = halves(40, 30, 20);
    let g = paint(&truth, &[0, 50, 150]);
    let e = boundary_mask(&truth, false).unwrap();
    let z = zones(41, 30, 15);
    assert!(segment_grains_zoned(&g, &e, &full(40, 30), &z, &plain()).is_err());
}

#[test]
fn contrast_scale_multiplies_the_dn_thresholds() {
    let truth = halves(80, 60, 40);
    let base = SegmentParams {
        flat_contrast: 3.0,
        ..plain()
    };
    // 밝기 차 2 DN, 문턱 3 DN: 단위 1이면 합치고, 단위 0.5(문턱 1.5 DN)면 남긴다.
    let low = SegmentParams {
        contrast_scale: 0.5,
        ..base
    };
    assert_eq!(run(&truth, &[0, 100, 102], &base), 1);
    assert_eq!(run(&truth, &[0, 100, 102], &low), 2);
    // 밝기 차 5 DN: 단위 1이면 남기고, 단위 2(문턱 6 DN)면 합친다.
    let high = SegmentParams {
        contrast_scale: 2.0,
        ..base
    };
    assert_eq!(run(&truth, &[0, 100, 105], &base), 2);
    assert_eq!(run(&truth, &[0, 100, 105], &high), 1);
    // 0, 음수, NaN은 받지 않는다.
    for bad in [0.0f32, -1.0, f32::NAN, f32::INFINITY] {
        let p = SegmentParams {
            contrast_scale: bad,
            ..base
        };
        let g = paint(&truth, &[0, 100, 105]);
        let e = boundary_mask(&truth, false).unwrap();
        assert!(matches!(
            segment_grains(&g, &e, &full(80, 60), &p),
            Err(SegmentError::BadParam {
                name: "contrast_scale",
                ..
            })
        ));
    }
}

#[test]
fn faint_pieces_are_merged_only_when_small_and_close_in_brightness() {
    // 100x100 바탕 안의 12x12 네모(144화소). 최소 넓이 100화소보다 크다.
    let truth = island(100, 100, 40, 40, 12);
    let base = SegmentParams {
        min_area_px: 100,
        keep_twin_bands: false,
        ..plain()
    };
    // 흐린 조각 정리를 쓰지 않으면 밝기 차가 작아도 남는다.
    assert_eq!(run(&truth, &[0, 100, 103], &base), 2);
    // 넓이 배수 3(300화소 미만)과 밝기 차 문턱 5 DN: 3 DN 차이의 네모는 합치고 20 DN 차이의 네모는 남긴다.
    let faint = SegmentParams {
        faint_area_factor: 3.0,
        faint_contrast: 5.0,
        ..base
    };
    assert_eq!(run(&truth, &[0, 100, 103], &faint), 1);
    assert_eq!(run(&truth, &[0, 100, 120], &faint), 2);
    // 넓이가 범위(최소 넓이 x 배수) 밖이면 밝기 차가 작아도 남는다.
    let narrow = SegmentParams {
        faint_area_factor: 1.2,
        ..faint
    };
    assert_eq!(run(&truth, &[0, 100, 103], &narrow), 2);
    // 문턱이 0이면 쓰지 않는다. 배수는 1 이상이어야 한다.
    let no_limit = SegmentParams {
        faint_contrast: 0.0,
        ..faint
    };
    assert_eq!(run(&truth, &[0, 100, 103], &no_limit), 2);
    let bad = SegmentParams {
        faint_area_factor: 0.5,
        ..faint
    };
    let g = paint(&truth, &[0, 100, 103]);
    let e = boundary_mask(&truth, false).unwrap();
    assert!(segment_grains(&g, &e, &full(100, 100), &bad).is_err());
}
