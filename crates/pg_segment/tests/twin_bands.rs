//! (e) 얇은 쌍정 띠: 양쪽과 밝기 차가 큰 얇은 띠는 남고, 쌍정 띠 남기기를 끄면 흡수된다.
//!
//! 띠는 넓이가 `min_area_px`보다 작을 때만 "작은 영역 정리"의 대상이 된다. 그래서 여기서는 최소 넓이를
//! 띠 넓이보다 크게(그리고 둘레 grain보다는 작게) 잡아, 쌍정 띠 남기기 설정이 결과를 가르는 상황을 만든다.

mod common;

use common::paint;
use pg_img::{Gray8, Labels, Mask};
use pg_segment::{SegmentOutput, SegmentParams, boundary_mask, compare_label_maps, segment_grains};

/// 번호 지도와 번호별 밝기로 (밝기 영상, 참 경계, 전체 영역)을 만든다.
fn scene(truth: &Labels, values: &[u8]) -> (Gray8, Mask, Mask) {
    let intensity = paint(truth, values);
    let edges = boundary_mask(truth, false).unwrap();
    (intensity, edges, Mask::filled(truth.w, truth.h, 1))
}

fn run(truth: &Labels, values: &[u8], p: &SegmentParams) -> SegmentOutput {
    let (intensity, edges, region) = scene(truth, values);
    segment_grains(&intensity, &edges, &region, p).unwrap()
}

/// 위 grain(1) / 가로 띠(2, 폭 `band` 화소) / 아래 grain(3). 띠가 영상을 끝에서 끝까지 가로지른다.
fn spanning_band(band: usize) -> Labels {
    let (w, h, y0) = (120usize, 90usize, 40usize);
    let mut l = Labels::new(w, h);
    for y in 0..h {
        for x in 0..w {
            l.set(
                x,
                y,
                if y < y0 {
                    1
                } else if y < y0 + band {
                    2
                } else {
                    3
                },
            );
        }
    }
    l
}

/// 큰 grain(1) 한가운데에서 끝나는 가로 띠(2): 길이 60, 폭 `band`. 띠의 양옆이 같은 grain이다.
fn island_band(band: usize) -> Labels {
    let (w, h, y0) = (120usize, 90usize, 40usize);
    let mut l = Labels::filled(w, h, 1);
    for y in y0..y0 + band {
        for x in 30..90 {
            l.set(x, y, 2);
        }
    }
    l
}

/// 기울기 1/2인 비스듬한 띠(2)가 위(1)와 아래(3) grain 사이를 지난다. 세로 두께가 `thick` 화소다.
fn slanted_band(thick: usize) -> Labels {
    let (w, h) = (120usize, 100usize);
    let mut l = Labels::new(w, h);
    for y in 0..h {
        for x in 0..w {
            let top = 20 + x / 2;
            l.set(
                x,
                y,
                if y < top {
                    1
                } else if y < top + thick {
                    2
                } else {
                    3
                },
            );
        }
    }
    l
}

#[test]
fn spanning_band_is_kept_and_absorbed_when_protection_is_off() {
    // 최소 넓이 1000: 띠(폭 x 120 = 480~720 화소)는 작은 영역, 위아래 grain(수천 화소)은 아니다.
    let keep = SegmentParams {
        min_area_px: 1000,
        ..SegmentParams::default()
    };
    let drop = SegmentParams {
        keep_twin_bands: false,
        ..keep
    };
    for band in [4usize, 5, 6] {
        let truth = spanning_band(band);
        let values = [0u8, 90, 180, 120];
        let out = run(&truth, &values, &keep);
        let score = compare_label_maps(&out.labels, &truth, 1.5).unwrap();
        println!(
            "가로 띠 폭 {band}: 영역 {} F1 {:.4} {:?}",
            out.n_regions, score.boundary.f1, out.stats
        );
        assert_eq!(out.n_regions, 3, "폭 {band}: 띠가 남아야 한다");
        assert_eq!(out.stats.kept_twin_bands, 1);
        assert_eq!(out.stats.merged_small, 0);
        // 띠의 양쪽 경계가 모두 제자리에 남는다. 이 장면에서는 참 지도와 화소까지 같다.
        assert_eq!(out.labels, truth, "폭 {band}");
        assert_eq!(score.boundary.f1, 1.0);

        // 쌍정 띠 남기기를 끄면 띠는 밝기가 더 비슷한 아래 grain(차 60 < 위와의 차 90)에 흡수된다.
        let out = run(&truth, &values, &drop);
        assert_eq!(out.n_regions, 2, "폭 {band}: 띠가 흡수되어야 한다");
        assert_eq!((out.stats.kept_twin_bands, out.stats.merged_small), (0, 1));
        let band_label = out.labels.get(60, 40 + band / 2);
        assert_eq!(
            band_label,
            out.labels.get(60, 80),
            "띠는 아래 grain과 같은 번호여야 한다"
        );
        assert_ne!(band_label, out.labels.get(60, 10));
    }
}

#[test]
fn default_min_area_keeps_bands_without_needing_protection() {
    // 기본 최소 넓이(20 화소)에서는 띠가 작은 영역이 아니므로 설정과 상관없이 남는다.
    for keep_twin_bands in [true, false] {
        let p = SegmentParams {
            keep_twin_bands,
            ..SegmentParams::default()
        };
        let truth = spanning_band(5);
        let out = run(&truth, &[0, 90, 180, 120], &p);
        assert_eq!(out.labels, truth);
        assert_eq!(out.stats.kept_twin_bands, 0);
    }
}

#[test]
fn band_ending_inside_one_grain_is_kept() {
    let keep = SegmentParams {
        min_area_px: 1000,
        ..SegmentParams::default()
    };
    let drop = SegmentParams {
        keep_twin_bands: false,
        ..keep
    };
    for band in [4usize, 5, 6] {
        let truth = island_band(band);
        let values = [0u8, 100, 170];
        let out = run(&truth, &values, &keep);
        println!("섬 띠 폭 {band}: 영역 {} {:?}", out.n_regions, out.stats);
        assert_eq!(out.n_regions, 2, "폭 {band}");
        assert_eq!(out.stats.kept_twin_bands, 1);
        let score = compare_label_maps(&out.labels, &truth, 1.5).unwrap();
        assert!(
            score.boundary.f1 >= 0.99,
            "폭 {band}: F1 {}",
            score.boundary.f1
        );
        let out = run(&truth, &values, &drop);
        assert_eq!(out.n_regions, 1, "폭 {band}");
    }
}

/// 완만하게 기운 경계에서 Canny가 내는 것과 비슷한 폭 1 화소짜리 8연결 선: 아래 이웃과 번호가 다른 화소만 표시한다.
/// (`boundary_mask`는 오른쪽 이웃도 보므로 계단마다 모서리 화소가 하나씩 더 붙은 4연결 계단선이 된다.)
fn thin_edges(truth: &Labels) -> Mask {
    let (w, h) = (truth.w, truth.h);
    let mut m = Mask::new(w, h);
    for y in 0..h - 1 {
        for x in 0..w {
            if truth.get(x, y) != truth.get(x, y + 1) {
                m.set(x, y, 1);
            }
        }
    }
    m
}

#[test]
fn slanted_band_stays_in_one_piece() {
    let keep = SegmentParams {
        min_area_px: 1000,
        ..SegmentParams::default()
    };
    let drop = SegmentParams {
        keep_twin_bands: false,
        ..keep
    };
    let values = [0u8, 70, 200, 130];
    // (경계선 모양, 띠의 세로 두께). 계단선은 팽창하면 더 두꺼워지므로 두께 6부터 시험한다.
    for (thin, thick) in [(true, 5usize), (true, 6), (true, 7), (false, 6), (false, 7)] {
        let truth = slanted_band(thick);
        let intensity = paint(&truth, &values);
        let edges = if thin {
            thin_edges(&truth)
        } else {
            boundary_mask(&truth, false).unwrap()
        };
        let region = Mask::filled(truth.w, truth.h, 1);
        let out = segment_grains(&intensity, &edges, &region, &keep).unwrap();
        let score = compare_label_maps(&out.labels, &truth, 1.5).unwrap();
        println!(
            "비스듬한 띠(가는 선 {thin}) 두께 {thick}: 영역 {} F1 {:.4} {:?}",
            out.n_regions, score.boundary.f1, out.stats
        );
        // 띠가 조각나지 않고 한 영역으로 남는다(팽창 뒤 폭 1~2 화소로 남은 대각선 속을 8연결로 잇는다).
        assert_eq!(out.stats.seeds, 3, "가는 선 {thin}, 두께 {thick}");
        assert_eq!(out.n_regions, 3, "가는 선 {thin}, 두께 {thick}");
        assert_eq!(out.stats.kept_twin_bands, 1);
        assert!(
            score.boundary.f1 >= 0.99,
            "가는 선 {thin}, 두께 {thick}: F1 {}",
            score.boundary.f1
        );
        let out = segment_grains(&intensity, &edges, &region, &drop).unwrap();
        assert_eq!(out.n_regions, 2, "가는 선 {thin}, 두께 {thick}");
        // 기본 설정에서도 한 영역이다.
        let out = segment_grains(&intensity, &edges, &region, &SegmentParams::default()).unwrap();
        assert_eq!(out.n_regions, 3, "가는 선 {thin}, 두께 {thick}");
    }
}

/// 속이 조각난 띠: 계단선 경계 사이의 세로 두께 5(수직 폭 약 4.5 화소)인 비스듬한 띠는 경계를 1 화소 팽창하면
/// 속이 한 화소씩 띄엄띄엄 남아 씨앗이 수십 개 생긴다. 작은 영역 정리가 조각을 다시 이어 붙인다.
#[test]
fn fragmented_band_is_reassembled_by_small_region_cleanup() {
    let truth = slanted_band(5);
    let values = [0u8, 70, 200, 130];
    let keep = SegmentParams {
        min_area_px: 1000,
        ..SegmentParams::default()
    };
    let out = run(&truth, &values, &keep);
    let score = compare_label_maps(&out.labels, &truth, 1.5).unwrap();
    println!(
        "조각난 띠: 영역 {} F1 {:.4} {:?}",
        out.n_regions, score.boundary.f1, out.stats
    );
    assert!(
        out.stats.seeds > 10,
        "이 장면은 띠의 속이 조각나는 경우여야 한다"
    );
    assert_eq!(out.n_regions, 3);
    assert_eq!(out.stats.kept_twin_bands, 1);
    assert!(score.boundary.f1 >= 0.99);
    // 쌍정 띠 남기기를 끄면 이어 붙인 띠도 결국 이웃에 흡수된다.
    let drop = SegmentParams {
        keep_twin_bands: false,
        ..keep
    };
    assert_eq!(run(&truth, &values, &drop).n_regions, 2);
    // 기본 최소 넓이(20)에서는 조각이 20 화소를 넘는 데서 멈추므로 띠가 여러 조각으로 남는다(알려진 한계).
    // 그래도 띠의 양쪽 긴 경계는 모두 제자리에 남는다.
    let out = run(&truth, &values, &SegmentParams::default());
    let score = compare_label_maps(&out.labels, &truth, 1.5).unwrap();
    println!(
        "조각난 띠(기본 설정): 영역 {} 재현율 {:.4} {:?}",
        out.n_regions, score.boundary.recall, out.stats
    );
    assert!(out.n_regions >= 3);
    assert!(score.boundary.recall >= 0.99);
}

#[test]
fn low_contrast_or_tiny_bands_are_not_protected() {
    let truth = spanning_band(5);
    let keep = SegmentParams {
        min_area_px: 1000,
        ..SegmentParams::default()
    };
    // 위 grain과의 밝기 차가 8 DN으로 문턱(12)보다 작다: 쌍정 띠가 아니라고 보고 위 grain에 합친다.
    // 띠와 아래 grain 사이의 뚜렷한 경계는 그대로 남는다.
    let out = run(&truth, &[0, 90, 98, 160], &keep);
    assert_eq!(out.n_regions, 2);
    assert_eq!((out.stats.kept_twin_bands, out.stats.merged_small), (0, 1));
    assert_eq!(out.labels.get(60, 42), out.labels.get(60, 10));
    assert_ne!(out.labels.get(60, 42), out.labels.get(60, 80));
    // 문턱을 낮추면 같은 띠가 남는다.
    let lower = SegmentParams {
        twin_min_contrast: 6.0,
        ..keep
    };
    assert_eq!(run(&truth, &[0, 90, 98, 160], &lower).n_regions, 3);
    // tiny_area_px가 띠 넓이(600)보다 크면 띠 모양이어도 합친다.
    let tiny = SegmentParams {
        tiny_area_px: 700,
        ..keep
    };
    assert_eq!(run(&truth, &[0, 90, 180, 120], &tiny).n_regions, 2);
    let tiny = SegmentParams {
        tiny_area_px: 600,
        ..keep
    };
    assert_eq!(run(&truth, &[0, 90, 180, 120], &tiny).n_regions, 3);
}

#[test]
fn round_small_region_is_not_a_band() {
    // 밝기 차가 커도 둥근(정사각형) 작은 조각은 띠가 아니므로 합친다.
    let (w, h) = (80usize, 60usize);
    let mut truth = Labels::filled(w, h, 1);
    for y in 24..36 {
        for x in 34..46 {
            truth.set(x, y, 2);
        }
    }
    let p = SegmentParams {
        min_area_px: 400,
        ..SegmentParams::default()
    };
    let out = run(&truth, &[0, 100, 200], &p);
    assert_eq!(out.n_regions, 1);
    assert_eq!((out.stats.kept_twin_bands, out.stats.merged_small), (0, 1));
    // 같은 넓이라도 길쭉하면(4 x 36) 남는다.
    let mut truth = Labels::filled(w, h, 1);
    for y in 28..32 {
        for x in 22..58 {
            truth.set(x, y, 2);
        }
    }
    let out = run(&truth, &[0, 100, 200], &p);
    assert_eq!(out.n_regions, 2);
    assert_eq!(out.stats.kept_twin_bands, 1);
}

/// 폭 3 화소 띠: 경계가 빈틈없이 닫혀 있으면 기본 설정(팽창 1)에서도 남고, 경계선에 틈이 있으면 사라진다.
///
/// 이상적인 Canny 경계는 띠 윗변의 바로 위 줄과 띠의 마지막 줄에 놓인다(OpenCV의 동률 규칙과 같다).
/// 그래서 폭 3인 띠는 두 경계선 사이에 2줄만 남고, 경계를 1 화소 팽창하면 그 2줄이 모두 덮여 띠의 속이 없어진다.
/// 틈을 메우는 반지름 r은 2r 화소 이하의 틈을 막는데, 같은 이유로 속이 2r 화소 이하인 띠의 속도 덮는다.
/// 이런 띠는 경계 화소로 완전히 둘러싸여 있을 때만 "닫힌 조각"으로 번호를 받는다(3-1단계).
#[test]
fn three_pixel_band_survives_only_when_its_edges_are_closed() {
    let truth = spanning_band(3);
    let values = [0u8, 90, 180, 120];
    let keep = SegmentParams {
        min_area_px: 1000,
        ..SegmentParams::default()
    };

    // 닫힌 경계 + 기본 팽창: 띠가 닫힌 조각으로 남는다. 윗경계는 1 화소 위로 잡힌다(띠가 윗 경계선까지 차지한다).
    let out = run(&truth, &values, &keep);
    println!(
        "폭 3, 팽창 1, 닫힌 경계: 영역 {} {:?}",
        out.n_regions, out.stats
    );
    assert_eq!(out.n_regions, 3);
    assert_eq!(
        (
            out.stats.seeds,
            out.stats.enclosed_pieces,
            out.stats.kept_twin_bands
        ),
        (2, 1, 1)
    );
    let score = compare_label_maps(&out.labels, &truth, 1.0).unwrap();
    assert_eq!(
        score.boundary.f1, 1.0,
        "두 경계가 모두 1 화소 안에 있어야 한다"
    );
    // 최소 넓이가 기본값(20)이면 띠(넓이 수백 화소)는 작은 영역이 아니라서 그대로 남는다.
    let out = run(&truth, &values, &SegmentParams::default());
    assert_eq!((out.n_regions, out.stats.enclosed_pieces), (3, 1));
    // 쌍정 띠 남기기를 끄면 이웃 grain에 흡수된다. 밝기 차는 경계에 붙은 두 화소를 건너뛴 띠로 재므로,
    // 위쪽은 180 대 90(차 90), 아래쪽은 띠의 윗 경계선 줄(밝기 90)이 섞여 135 대 120(차 15)이다.
    // 밝기 차가 작은 아래 grain으로 간다(참 밝기로도 아래 grain이 더 비슷하다: 180 대 120).
    let out = run(
        &truth,
        &values,
        &SegmentParams {
            keep_twin_bands: false,
            ..keep
        },
    );
    assert_eq!(out.n_regions, 2);
    assert_eq!(out.labels.get(60, 41), out.labels.get(60, 70));

    // 팽창하지 않으면(edge_dilate = 0) 폭 3도 폭 2도 참 지도와 화소까지 같다.
    let thin = SegmentParams {
        edge_dilate: 0,
        ..keep
    };
    let out = run(&truth, &values, &thin);
    assert_eq!(out.n_regions, 3);
    assert_eq!(out.labels, truth);
    assert_eq!(
        (out.stats.kept_twin_bands, out.stats.enclosed_pieces),
        (1, 0)
    );
    let truth2 = spanning_band(2);
    let out = run(&truth2, &values, &thin);
    assert_eq!(out.labels, truth2);

    // 윗 경계선에 2 화소 틈이 있으면 띠의 속이 위 grain 쪽과 이어져 닫힌 조각이 아니다. 팽창이 틈을 메워
    // 위아래 grain은 나뉘지만 띠는 사라지고 경계 하나만 남는다(알려진 한계).
    let (intensity, mut edges, region) = scene(&truth, &values);
    assert_eq!((edges.get(60, 39), edges.get(61, 39)), (1, 1));
    edges.set(60, 39, 0);
    edges.set(61, 39, 0);
    let out = segment_grains(&intensity, &edges, &region, &keep).unwrap();
    println!(
        "폭 3, 팽창 1, 틈 2 화소: 영역 {} {:?}",
        out.n_regions, out.stats
    );
    assert_eq!((out.n_regions, out.stats.enclosed_pieces), (2, 0));
    // 남은 경계는 원래 띠가 있던 자리(두 경계선 사이)에 있다.
    let score = compare_label_maps(&out.labels, &truth, 2.0).unwrap();
    assert_eq!(score.boundary.precision, 1.0);
}

/// 폭이 5~8 화소인 띠가 촘촘히 쌓인 경우(nanotwin과 비슷한 모양): 기본 설정에서 띠마다 한 영역으로 남는다.
#[test]
fn stack_of_thin_bands_is_resolved_with_default_settings() {
    let (w, h) = (140usize, 110usize);
    let widths = [8usize, 5, 6, 5, 7, 5, 6, 8, 5, 6, 5, 7, 6, 5, 8, 5, 6, 7];
    assert_eq!(widths.iter().sum::<usize>(), h);
    let mut truth = Labels::new(w, h);
    let mut y = 0;
    for (k, &bw) in widths.iter().enumerate() {
        for yy in y..y + bw {
            for x in 0..w {
                truth.set(x, yy, k as u32 + 1);
            }
        }
        y += bw;
    }
    // 이웃한 띠끼리 밝기가 번갈아 달라진다.
    let mut values = vec![0u8];
    values.extend((0..widths.len()).map(|k| if k % 2 == 0 { 80 } else { 150 }));
    let out = run(&truth, &values, &SegmentParams::default());
    assert_eq!(out.n_regions as usize, widths.len());
    assert_eq!(out.labels, truth);
}
