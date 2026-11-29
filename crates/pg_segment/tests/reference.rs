//! 기준 구현(scipy.ndimage, scikit-image, OpenCV)의 결과와 견준다.
//!
//! 기준 자료는 `tools/gen_segment_reference.py`가 만든 PGM 파일이고, 컴파일할 때 시험 실행 파일에 넣는다
//! (돌릴 때 파일을 읽지 않는다). 자료를 다시 만들려면 저장소 맨 위에서 `python tools/gen_segment_reference.py`를 돌린다.

use pg_img::{Gray8, GrayF32, Image, Labels, Mask};
use pg_segment::{
    Connectivity, SegmentParams, compare_label_maps, dilate, edt_squared, erode, find_seeds,
    label_components, segment_grains, watershed,
};

/// 기준 자료 하나를 `u32` 영상으로 읽는다.
macro_rules! fx {
    ($name:expr) => {
        parse_pgm(include_bytes!(concat!("fixtures/", $name, ".pgm")), $name)
    };
}

/// PGM(P5) 읽기. 8비트와 16비트(큰 끝 순서)를 받는다.
fn parse_pgm(bytes: &[u8], name: &str) -> Image<u32> {
    let mut pos = 0usize;
    let mut token = || -> String {
        while bytes[pos].is_ascii_whitespace() {
            pos += 1;
        }
        let start = pos;
        while !bytes[pos].is_ascii_whitespace() {
            pos += 1;
        }
        String::from_utf8(bytes[start..pos].to_vec()).unwrap()
    };
    assert_eq!(token(), "P5", "{name}");
    let w: usize = token().parse().unwrap();
    let h: usize = token().parse().unwrap();
    let maxval: u32 = token().parse().unwrap();
    pos += 1; // 머리글 뒤의 공백 한 글자
    let body = &bytes[pos..];
    let data: Vec<u32> = if maxval <= 255 {
        assert_eq!(body.len(), w * h, "{name}");
        body.iter().map(|&b| b as u32).collect()
    } else {
        assert_eq!(body.len(), 2 * w * h, "{name}");
        let (pairs, _) = body.as_chunks::<2>();
        pairs
            .iter()
            .map(|&p| u32::from(u16::from_be_bytes(p)))
            .collect()
    };
    Image { w, h, data }
}

fn as_mask(img: &Image<u32>) -> Mask {
    Image {
        w: img.w,
        h: img.h,
        data: img.data.iter().map(|&v| u8::from(v != 0)).collect(),
    }
}

fn as_gray(img: &Image<u32>) -> Gray8 {
    Image {
        w: img.w,
        h: img.h,
        data: img.data.iter().map(|&v| v as u8).collect(),
    }
}

fn as_f32(img: &Image<u32>) -> GrayF32 {
    Image {
        w: img.w,
        h: img.h,
        data: img.data.iter().map(|&v| v as f32).collect(),
    }
}

#[test]
fn edt_matches_scipy() {
    let cases = [
        (
            fx!("edt_1_mask"),
            fx!("edt_1_sq_inside"),
            fx!("edt_1_sq_outside"),
        ),
        (
            fx!("edt_2_mask"),
            fx!("edt_2_sq_inside"),
            fx!("edt_2_sq_outside"),
        ),
        (
            fx!("edt_3_mask"),
            fx!("edt_3_sq_inside"),
            fx!("edt_3_sq_outside"),
        ),
        (
            fx!("edt_4_mask"),
            fx!("edt_4_sq_inside"),
            fx!("edt_4_sq_outside"),
        ),
    ];
    for (i, (mask, inside, outside)) in cases.iter().enumerate() {
        let m = as_mask(mask);
        assert_eq!(
            edt_squared(&m, false).unwrap(),
            *inside,
            "edt_{} 영상 안만",
            i + 1
        );
        assert_eq!(
            edt_squared(&m, true).unwrap(),
            *outside,
            "edt_{} 영상 밖도 0",
            i + 1
        );
    }
}

#[test]
fn components_match_scipy_label() {
    let cases = [
        (fx!("cc_1_mask"), fx!("cc_1_four"), fx!("cc_1_eight")),
        (fx!("cc_2_mask"), fx!("cc_2_four"), fx!("cc_2_eight")),
        (fx!("cc_3_mask"), fx!("cc_3_four"), fx!("cc_3_eight")),
    ];
    for (i, (mask, four, eight)) in cases.iter().enumerate() {
        let m = as_mask(mask);
        let (l4, n4) = label_components(&m, Connectivity::Four).unwrap();
        assert_eq!(l4, *four, "cc_{} 4연결", i + 1);
        assert_eq!(n4, four.data.iter().copied().max().unwrap());
        let (l8, n8) = label_components(&m, Connectivity::Eight).unwrap();
        assert_eq!(l8, *eight, "cc_{} 8연결", i + 1);
        assert_eq!(n8, eight.data.iter().copied().max().unwrap());
        assert!(n8 <= n4);
    }
}

#[test]
fn morphology_matches_opencv() {
    let cases = [
        (
            fx!("morph_1_mask"),
            [
                fx!("morph_1_dilate_r1"),
                fx!("morph_1_dilate_r2"),
                fx!("morph_1_dilate_r3"),
            ],
            [
                fx!("morph_1_erode_r1"),
                fx!("morph_1_erode_r2"),
                fx!("morph_1_erode_r3"),
            ],
        ),
        (
            fx!("morph_2_mask"),
            [
                fx!("morph_2_dilate_r1"),
                fx!("morph_2_dilate_r2"),
                fx!("morph_2_dilate_r3"),
            ],
            [
                fx!("morph_2_erode_r1"),
                fx!("morph_2_erode_r2"),
                fx!("morph_2_erode_r3"),
            ],
        ),
    ];
    for (i, (mask, dil, ero)) in cases.iter().enumerate() {
        let m = as_mask(mask);
        for r in 1..=3u32 {
            assert_eq!(
                dilate(&m, r).unwrap(),
                as_mask(&dil[r as usize - 1]),
                "morph_{} 팽창 r={r}",
                i + 1
            );
            assert_eq!(
                erode(&m, r).unwrap(),
                as_mask(&ero[r as usize - 1]),
                "morph_{} 침식 r={r}",
                i + 1
            );
        }
    }
}

/// scikit-image의 `watershed(-높이, 씨앗, connectivity, mask, watershed_line=False)`와 화소 단위로 같아야 한다.
///
/// 1은 같은 높이가 아주 많은 지도, 2는 높이가 거의 겹치지 않는 지도, 3은 덩어리 마스크의 제곱 거리,
/// 4는 같은 높이가 아주 많은 작은 지도 224개(씨앗 533개)를 마스크 0인 줄로 갈라 한 장에 모은 것이다.
/// 씨앗의 높이는 (4에서는 조각 안에서) 서로 다르게 했다. 높이가 같은 씨앗끼리는 scikit-image가 내부 힙이
/// 정하는 순서로 꺼내므로 견줄 기준이 되지 못한다(이 crate는 래스터 순으로 꺼낸다).
#[test]
fn watershed_matches_scikit_image() {
    let cases = [
        (
            fx!("ws_1_height"),
            fx!("ws_1_mask"),
            fx!("ws_1_markers"),
            fx!("ws_1_four"),
            fx!("ws_1_eight"),
        ),
        (
            fx!("ws_2_height"),
            fx!("ws_2_mask"),
            fx!("ws_2_markers"),
            fx!("ws_2_four"),
            fx!("ws_2_eight"),
        ),
        (
            fx!("ws_3_height"),
            fx!("ws_3_mask"),
            fx!("ws_3_markers"),
            fx!("ws_3_four"),
            fx!("ws_3_eight"),
        ),
        (
            fx!("ws_4_height"),
            fx!("ws_4_mask"),
            fx!("ws_4_markers"),
            fx!("ws_4_four"),
            fx!("ws_4_eight"),
        ),
    ];
    let mut compared = 0usize;
    for (i, (height, mask, markers, four, eight)) in cases.iter().enumerate() {
        let (d, m) = (as_f32(height), as_mask(mask));
        let got4: Labels = watershed(&d, markers, &m, Connectivity::Four).unwrap();
        let diff4 = got4
            .data
            .iter()
            .zip(&four.data)
            .filter(|(a, b)| a != b)
            .count();
        assert_eq!(diff4, 0, "ws_{} 4연결: 다른 화소 {diff4}", i + 1);
        let got8: Labels = watershed(&d, markers, &m, Connectivity::Eight).unwrap();
        let diff8 = got8
            .data
            .iter()
            .zip(&eight.data)
            .filter(|(a, b)| a != b)
            .count();
        assert_eq!(diff8, 0, "ws_{} 8연결: 다른 화소 {diff8}", i + 1);
        // 4연결과 8연결의 답이 실제로 다른 자료여야 두 경우를 따로 견준 의미가 있다.
        assert!(
            four.data != eight.data,
            "ws_{}: 4연결과 8연결의 기준 답이 같다",
            i + 1
        );
        compared += 2 * m.data.iter().filter(|&&v| v != 0).count();
    }
    println!("watershed: scikit-image와 견준 마스크 안 화소 {compared}개, 차이 0");
}

/// 깊이가 h 이상인 봉우리: 형태학적 재구성으로 구한 봉우리 마스크의 연결 성분마다 씨앗이 꼭 하나 있어야 한다.
#[test]
fn seeds_match_morphological_reconstruction() {
    let cases = [
        (
            fx!("hmax_1_height"),
            [
                fx!("hmax_1_four_h1"),
                fx!("hmax_1_four_h2"),
                fx!("hmax_1_four_h3"),
                fx!("hmax_1_four_h5"),
            ],
            [
                fx!("hmax_1_eight_h1"),
                fx!("hmax_1_eight_h2"),
                fx!("hmax_1_eight_h3"),
                fx!("hmax_1_eight_h5"),
            ],
        ),
        (
            fx!("hmax_2_height"),
            [
                fx!("hmax_2_four_h1"),
                fx!("hmax_2_four_h2"),
                fx!("hmax_2_four_h3"),
                fx!("hmax_2_four_h5"),
            ],
            [
                fx!("hmax_2_eight_h1"),
                fx!("hmax_2_eight_h2"),
                fx!("hmax_2_eight_h3"),
                fx!("hmax_2_eight_h5"),
            ],
        ),
    ];
    let hs = [1.0f32, 2.0, 3.0, 5.0];
    let mut total = 0;
    for (i, (height, four, eight)) in cases.iter().enumerate() {
        let d = as_f32(height);
        let full = Mask::filled(d.w, d.h, 1);
        for (conn, refs) in [(Connectivity::Four, four), (Connectivity::Eight, eight)] {
            for (k, &h) in hs.iter().enumerate() {
                let peaks = as_mask(&refs[k]);
                let (comp, n) = label_components(&peaks, conn).unwrap();
                let seeds = find_seeds(&d, &full, h, conn).unwrap();
                assert_eq!(seeds.seeds.len() as u32, n, "hmax_{} {conn:?} h={h}", i + 1);
                let mut used = vec![false; n as usize + 1];
                for s in &seeds.seeds {
                    let c = comp.get(s.x as usize, s.y as usize);
                    assert!(
                        c != 0,
                        "hmax_{} {conn:?} h={h}: 씨앗 ({}, {})이 기준 봉우리 밖이다",
                        i + 1,
                        s.x,
                        s.y
                    );
                    assert!(!used[c as usize], "한 봉우리에 씨앗이 둘이다");
                    used[c as usize] = true;
                    assert!(s.depth >= h);
                }
                total += n;
            }
        }
    }
    assert!(total > 200, "견준 봉우리 수가 너무 적다: {total}");
}

/// OpenCV의 non-local means와 Canny를 거친 합성 영상에서 흐름 함수 전체를 본다.
///
/// 장면 1은 잡음이 없고, 2는 잡음 4 DN, 3은 잡음 8 DN에 폭 6 화소의 비스듬한 쌍정 띠가 하나 있다.
/// 맞닿은 조각끼리는 밝기가 20 DN 이상 다르게 만들었다(밝기가 같은 이웃이 합쳐지는 것은 다른 시험에서 본다).
/// 장면 3에서 띠가 가른 조각의 두 쪽은 밝기가 같지만 서로 닿지 않으므로 참 번호 지도에서 다른 조각으로 센다.
#[test]
fn real_canny_scenes() {
    let cases = [
        (
            fx!("scene_1_truth"),
            fx!("scene_1_intensity"),
            fx!("scene_1_edges"),
            0.02,
            0.97,
        ),
        (
            fx!("scene_2_truth"),
            fx!("scene_2_intensity"),
            fx!("scene_2_edges"),
            0.05,
            0.95,
        ),
        (
            fx!("scene_3_truth"),
            fx!("scene_3_intensity"),
            fx!("scene_3_edges"),
            0.05,
            0.95,
        ),
    ];
    for (i, (truth, intensity, edges, max_err, min_f1)) in cases.iter().enumerate() {
        let (g, e) = (as_gray(intensity), as_mask(edges));
        let region = Mask::filled(g.w, g.h, 1);
        let n_truth = truth.data.iter().copied().max().unwrap();
        let out = segment_grains(&g, &e, &region, &SegmentParams::default()).unwrap();
        let score = compare_label_maps(&out.labels, truth, 2.0).unwrap();
        let err = (out.n_regions as f64 - n_truth as f64).abs() / n_truth as f64;
        println!(
            "장면 {}: 참 {} 찾음 {} (오차 {:.1}%) F1 {:.4} (정밀도 {:.4} 재현율 {:.4}) {:?}",
            i + 1,
            n_truth,
            out.n_regions,
            err * 100.0,
            score.boundary.f1,
            score.boundary.precision,
            score.boundary.recall,
            out.stats
        );
        // 정리 단계를 끈 결과도 함께 보여 준다(논문 순서 그대로).
        let raw = SegmentParams {
            merge_weak: false,
            min_area_px: 0,
            ..SegmentParams::default()
        };
        let out_raw = segment_grains(&g, &e, &region, &raw).unwrap();
        let score_raw = compare_label_maps(&out_raw.labels, truth, 2.0).unwrap();
        println!(
            "        정리 끔: 찾음 {} F1 {:.4}",
            out_raw.n_regions, score_raw.boundary.f1
        );
        assert!(err <= *max_err, "장면 {}: 영역 수 오차 {err}", i + 1);
        assert!(
            score.boundary.f1 >= *min_f1,
            "장면 {}: F1 {}",
            i + 1,
            score.boundary.f1
        );
    }
}
