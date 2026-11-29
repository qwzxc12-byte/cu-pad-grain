//! 알려진 답과 비교: 줄무늬·격자 지도, 무작위 Voronoi, CASE 2 세로 보정, 수동 비교.

mod common;

use common::{
    Rng, assert_all_close, assert_close, assert_some_close, ecd_of, h_line, map_from, v_line,
    voronoi_rect,
};
use pg_img::{Labels, Mask};
use pg_measure::{
    BondLine, DEFAULT_MIN_RUN_PX, Dir, ManualCount, MeasureError, Scale, TestLine, bond_metrics,
    compare_manual, ecd, intercepts, split_mask_at_line, test_lines,
};

/// 1 / sin(52°): CASE 2의 세로 보정 배율(약 1.269).
fn case2_factor() -> f64 {
    1.0 / 52f64.to_radians().sin()
}

/// 영상 가운데 `[m, m + cols * a) x [m, m + rows * b)`에 가로 `a`, 세로 `b`화소인 칸을 격자로 놓는다.
fn grid_map(a: usize, b: usize, cols: usize, rows: usize, m: usize) -> (Labels, Mask) {
    let (w, h) = (2 * m + cols * a, 2 * m + rows * b);
    let mut labels = Labels::new(w, h);
    let mut region = Mask::new(w, h);
    for y in 0..rows * b {
        for x in 0..cols * a {
            labels.set(m + x, m + y, ((y / b) * cols + x / a) as u32 + 1);
            region.set(m + x, m + y, 1);
        }
    }
    (labels, region)
}

fn all_lines(region: &Mask) -> Vec<TestLine> {
    let mut lines = test_lines(region, Dir::Horizontal, usize::MAX);
    lines.extend(test_lines(region, Dir::Vertical, usize::MAX));
    lines
}

#[test]
fn vertical_stripes_of_width_a_give_a() {
    let unit = Scale {
        px_w_nm: 1.0,
        px_h_nm: 1.0,
    };
    for a in [2usize, 3, 5, 7, 11] {
        // 줄무늬 6개, 높이 20화소(칸 하나가 세로로 pad 전체)
        let (labels, region) = grid_map(a, 20, 6, 1, 3);
        let r = intercepts(&labels, &region, None, &unit, &all_lines(&region), 1).unwrap();
        // 가로: 길이 6a에 경계 5개 -> 절편 6개 -> 평균 a화소
        assert_some_close(r.horizontal.mean_nm, a as f64);
        // 세로: 줄무늬를 따라가므로 경계가 없다 -> 평균 = pad 높이 20화소
        assert_some_close(r.vertical.mean_nm, 20.0);
        assert_eq!(r.vertical.boundaries, 0);
        // 분포도 모두 a
        assert!(
            r.horizontal
                .complete_lengths_nm
                .iter()
                .all(|&l| l == a as f64)
        );
    }
}

#[test]
fn grid_of_a_by_b_cells_gives_a_and_b() {
    for (a, b) in [(4usize, 2usize), (3, 3), (5, 8), (9, 4)] {
        let (labels, region) = grid_map(a, b, 7, 6, 4);
        let scale = Scale {
            px_w_nm: 1.5,
            px_h_nm: 2.5,
        };
        let r = intercepts(&labels, &region, None, &scale, &all_lines(&region), 1).unwrap();
        assert_some_close(r.horizontal.mean_nm, a as f64 * 1.5);
        assert_some_close(r.vertical.mean_nm, b as f64 * 2.5);
        assert_some_close(r.mean_nm, (a as f64 * 1.5 + b as f64 * 2.5) / 2.0);
        assert_some_close(r.v_over_h, (b as f64 * 2.5) / (a as f64 * 1.5));
        // ECD: 칸 42개가 모두 a x b화소
        let e = ecd(&labels, &region, None, &scale).unwrap();
        assert_eq!(e.uncut_count, 42);
        assert_some_close(e.mean_ecd_nm, ecd_of((a * b) as f64, 1.5 * 2.5));
    }
}

/// 행마다 조각 수를 직접 센다: 영역 안에서 번호가 바뀌거나 영역이 새로 시작할 때마다 조각 하나.
fn brute_force_row_counts(labels: &Labels, region: &Mask) -> (u64, u64) {
    let mut pixels = 0u64;
    let mut pieces = 0u64;
    for y in 0..labels.h {
        let mut prev: Option<u32> = None;
        for x in 0..labels.w {
            if region.get(x, y) == 0 {
                prev = None;
                continue;
            }
            pixels += 1;
            let cur = labels.get(x, y);
            if prev != Some(cur) {
                pieces += 1;
            }
            prev = Some(cur);
        }
    }
    (pixels, pieces)
}

/// 열마다 같은 방법으로 센다.
fn brute_force_col_counts(labels: &Labels, region: &Mask) -> (u64, u64) {
    let mut pixels = 0u64;
    let mut pieces = 0u64;
    for x in 0..labels.w {
        let mut prev: Option<u32> = None;
        for y in 0..labels.h {
            if region.get(x, y) == 0 {
                prev = None;
                continue;
            }
            pixels += 1;
            let cur = labels.get(x, y);
            if prev != Some(cur) {
                pieces += 1;
            }
            prev = Some(cur);
        }
    }
    (pixels, pieces)
}

#[test]
fn random_voronoi_all_rows_match_pixel_count_over_piece_count() {
    // 200 x 140 영상의 x = 10..190, y = 8..132(180 x 124)을 씨앗 300개의 Voronoi 조각으로 나눈다.
    // pad가 영상 테두리에 닿지 않으므로 모든 끝이 실제 끝이고, 행마다 절편 수 = 그 행의 조각 수다.
    let mut rng = Rng(0x00C0_FFEE_2026_1127);
    let (labels, region) = voronoi_rect(200, 140, (10, 8, 190, 132), 300, &mut rng);
    let distinct: std::collections::BTreeSet<u32> =
        labels.data.iter().copied().filter(|&l| l != 0).collect();
    assert!(
        distinct.len() >= 250,
        "조각이 너무 적습니다: {}",
        distinct.len()
    );

    // 모든 행과 모든 열을 시험선으로 쓴다(짧은 구간도 버리지 않는다).
    let mut lines: Vec<TestLine> = (0..140).map(|y| h_line(y, y)).collect();
    lines.extend((0..200).map(|x| v_line(x, x)));
    let scale = Scale {
        px_w_nm: 1.0,
        px_h_nm: 1.0,
    };
    let r = intercepts(&labels, &region, None, &scale, &lines, 1).unwrap();

    let (pixels, row_pieces) = brute_force_row_counts(&labels, &region);
    assert_eq!(pixels, 180 * 124);
    assert_eq!(r.horizontal.total_length_px, pixels);
    assert_eq!(r.horizontal.cut_ends, 0);
    assert_eq!(r.horizontal.valid_lines, 124);
    assert_eq!(r.horizontal.weighted_count, row_pieces as f64);
    // 가로 평균 절편 = (영역 화소 수) / (행별 조각 수의 합)
    assert_some_close(r.horizontal.mean_nm, pixels as f64 / row_pieces as f64);
    assert_eq!(r.horizontal.complete_lengths_nm.len() as u64, row_pieces);
    // 분포의 합은 영역 화소 수와 같다(모든 조각이 온전하므로).
    let sum: f64 = r.horizontal.complete_lengths_nm.iter().sum();
    assert_close(sum, pixels as f64);

    let (pixels_v, col_pieces) = brute_force_col_counts(&labels, &region);
    assert_eq!(pixels_v, pixels);
    assert_eq!(r.vertical.total_length_px, pixels);
    assert_eq!(r.vertical.valid_lines, 180);
    assert_eq!(r.vertical.weighted_count, col_pieces as f64);
    assert_some_close(r.vertical.mean_nm, pixels as f64 / col_pieces as f64);

    // 등방인 Voronoi라서 가로와 세로 평균 절편이 비슷하다(10% 안).
    let ratio = r.v_over_h.unwrap();
    assert!((0.9..1.1).contains(&ratio), "세로 대 가로 비 {ratio}");

    // ECD: 넓이의 합은 영역 화소 수, grain 수는 번호 종류 수.
    let e = ecd(&labels, &region, None, &scale).unwrap();
    assert_eq!(e.grains.len(), distinct.len());
    assert_eq!(e.grains.iter().map(|g| g.area_px).sum::<u64>(), pixels);
    assert_eq!(e.uncut_count, distinct.len());
    // 번호 오름차순
    assert!(e.grains.windows(2).all(|p| p[0].label < p[1].label));
}

#[test]
fn random_voronoi_touching_the_border_uses_half_intercepts() {
    // 영상 전체가 영역이면 모든 행의 양 끝이 잘린 끝이다: N = (행의 조각 수) - 1.
    let mut rng = Rng(7);
    let (labels, region) = voronoi_rect(120, 90, (0, 0, 120, 90), 200, &mut rng);
    let lines: Vec<TestLine> = (0..90).map(|y| h_line(y, y)).collect();
    let scale = Scale {
        px_w_nm: 1.0,
        px_h_nm: 1.0,
    };
    let r = intercepts(&labels, &region, None, &scale, &lines, 1).unwrap();
    let (pixels, row_pieces) = brute_force_row_counts(&labels, &region);
    assert_eq!(r.horizontal.cut_ends, 2 * 90);
    assert_eq!(r.horizontal.weighted_count, (row_pieces - 90) as f64);
    assert_some_close(
        r.horizontal.mean_nm,
        pixels as f64 / (row_pieces - 90) as f64,
    );
    // 분포에는 양 끝 조각을 뺀 것만 들어간다. 조각이 하나뿐인 행은 그 하나가 빠진다.
    let single_piece_rows = r.lines.iter().filter(|rec| rec.runs[0].k == 0).count() as u64;
    let want = row_pieces - 2 * 90 + single_piece_rows;
    assert_eq!(r.horizontal.complete_lengths_nm.len() as u64, want);

    // 테두리에 닿은 grain은 ECD 분포에서 빠진다: 직접 세어 견준다.
    let mut touching = std::collections::BTreeSet::new();
    for y in 0..90 {
        for x in 0..120 {
            if x == 0 || y == 0 || x == 119 || y == 89 {
                touching.insert(labels.get(x, y));
            }
        }
    }
    let e = ecd(&labels, &region, None, &scale).unwrap();
    let cut: std::collections::BTreeSet<u32> =
        e.grains.iter().filter(|g| g.cut).map(|g| g.label).collect();
    assert_eq!(cut, touching);
    assert_eq!(e.uncut_count, e.grains.len() - touching.len());
}

#[test]
fn case2_vertical_correction_scales_vertical_values_only() {
    // 같은 지도를 CASE 1(세로 5 nm/화소)과 CASE 2(세로만 1/sin 52°배)로 잰다.
    let f = case2_factor();
    assert!((f - 1.269).abs() < 1e-3);
    let mut rng = Rng(52);
    let (labels, region) = voronoi_rect(150, 110, (12, 9, 138, 101), 180, &mut rng);
    let case1 = Scale {
        px_w_nm: 5.0,
        px_h_nm: 5.0,
    };
    let case2 = Scale {
        px_w_nm: 5.0,
        px_h_nm: 5.0 * f,
    };
    let mut lines = test_lines(&region, Dir::Horizontal, 64);
    lines.extend(test_lines(&region, Dir::Vertical, 64));
    assert_eq!(lines.len(), 128);
    let r1 = intercepts(&labels, &region, None, &case1, &lines, DEFAULT_MIN_RUN_PX).unwrap();
    let r2 = intercepts(&labels, &region, None, &case2, &lines, DEFAULT_MIN_RUN_PX).unwrap();

    // 가로 값은 비트까지 그대로다. 개수(k, N)도 그대로다.
    assert_eq!(r1.horizontal, r2.horizontal);
    assert_eq!(r1.vertical.boundaries, r2.vertical.boundaries);
    assert_eq!(r1.vertical.weighted_count, r2.vertical.weighted_count);
    // 세로 길이와 세로 평균 절편은 정확히 f배다.
    let (h1, v1) = (r1.horizontal.mean_nm.unwrap(), r1.vertical.mean_nm.unwrap());
    assert_some_close(r2.vertical.mean_nm, v1 * f);
    assert_close(r2.vertical.total_length_nm, r1.vertical.total_length_nm * f);
    // 보정은 한 번만 들어간다: 세로 길이 합(nm) = 화소 수 x px_h_nm.
    assert_close(
        r2.vertical.total_length_nm,
        r2.vertical.total_length_px as f64 * 5.0 * f,
    );
    // 합친 값과 세로 대 가로 비
    assert_some_close(r2.mean_nm, (h1 + v1 * f) / 2.0);
    assert_some_close(r2.v_over_h, r1.v_over_h.unwrap() * f);
    // 분포도 세로만 f배
    let want: Vec<f64> = r1
        .vertical
        .complete_lengths_nm
        .iter()
        .map(|l| l * f)
        .collect();
    assert_all_close(&r2.vertical.complete_lengths_nm, &want);

    // ECD: 넓이가 f배이므로 ECD는 sqrt(f)배(약 1.127배). 보정을 빠뜨리면 약 11% 작게 나온다.
    let e1 = ecd(&labels, &region, None, &case1).unwrap();
    let e2 = ecd(&labels, &region, None, &case2).unwrap();
    assert_eq!(e1.grains.len(), e2.grains.len());
    for (g1, g2) in e1.grains.iter().zip(&e2.grains) {
        assert_eq!(
            (g1.label, g1.area_px, g1.cut),
            (g2.label, g2.area_px, g2.cut)
        );
        assert_close(g2.area_nm2, g1.area_nm2 * f);
        assert_close(g2.ecd_nm, g1.ecd_nm * f.sqrt());
        // 무게중심은 화소 좌표라서 그대로다.
        assert_eq!(
            (g1.centroid_x, g1.centroid_y),
            (g2.centroid_x, g2.centroid_y)
        );
    }
    assert_some_close(e2.mean_ecd_nm, e1.mean_ecd_nm.unwrap() * f.sqrt());
    let missing = 1.0 - e1.mean_ecd_nm.unwrap() / e2.mean_ecd_nm.unwrap();
    assert!(
        (missing - 0.11).abs() < 0.005,
        "보정을 빠뜨렸을 때 ECD 감소율 {missing}"
    );
    // 이미 보정된 값을 다시 보정하면 세로가 약 27% 크게 나온다(f - 1).
    assert!((f - 1.0 - 0.27).abs() < 0.005);
}

#[test]
fn case2_scales_gpd_by_sqrt_of_factor_for_a_horizontal_bond_line() {
    let f = case2_factor();
    let mut rng = Rng(2);
    // 접합 쌍: x = 10..130, y = 6..94, 접합선 y = 50. Voronoi 조각이 접합선을 그대로 넘는다.
    let (labels, pair) = voronoi_rect(140, 100, (10, 6, 130, 94), 120, &mut rng);
    let line = BondLine::horizontal(50.0);
    let (upper, lower) = split_mask_at_line(&pair, &line).unwrap();
    let case1 = Scale {
        px_w_nm: 4.0,
        px_h_nm: 4.0,
    };
    let case2 = Scale {
        px_w_nm: 4.0,
        px_h_nm: 4.0 * f,
    };
    let m1 = bond_metrics(&labels, &upper, &lower, None, &line, &case1, 12.0).unwrap();
    let m2 = bond_metrics(&labels, &upper, &lower, None, &line, &case2, 12.0).unwrap();

    // 가로 접합선의 BIF와 다리는 가로 길이만 쓰므로 그대로다.
    assert_eq!(m1.bridges, m2.bridges);
    assert_eq!(m1.bif, m2.bif);
    assert_eq!(m1.overlap_length_nm, m2.overlap_length_nm);
    assert_eq!(m1.overlap_cols, 120);
    assert!(m1.depth_count > 5);
    // 깊이는 세로 길이라서 f배, 평균 ECD(D_max)는 sqrt(f)배 -> GPD는 sqrt(f)배.
    assert_eq!(m1.depth_count, m2.depth_count);
    for (s1, s2) in m1.straddlers.iter().zip(&m2.straddlers) {
        assert_eq!((s1.label, s1.opposite), (s2.label, s2.opposite));
        assert_close(s2.depth_nm, s1.depth_nm * f);
    }
    assert_close(m2.depth_sum_nm, m1.depth_sum_nm * f);
    assert_some_close(m2.d_max_nm, m1.d_max_nm.unwrap() * f.sqrt());
    assert_some_close(m2.gpd, m1.gpd.unwrap() * f.sqrt());
}

/// 16 x 12 영상의 x = 2..14, y = 2..10에 폭 3화소 줄무늬 a, b, c, d.
const STRIPES: [&str; 12] = [
    "................",
    "................",
    "..aaabbbcccddd..",
    "..aaabbbcccddd..",
    "..aaabbbcccddd..",
    "..aaabbbcccddd..",
    "..aaabbbcccddd..",
    "..aaabbbcccddd..",
    "..aaabbbcccddd..",
    "..aaabbbcccddd..",
    "................",
    "................",
];

#[test]
fn manual_comparison_uses_the_same_runs_and_end_rules() {
    let (labels, region) = map_from(&STRIPES);
    let scale = Scale {
        px_w_nm: 2.5,
        px_h_nm: 4.0,
    };
    // 색인 0~3: 가로선(행 6, 5, 7, 4), 색인 4~11: 세로선(열 8, 6, 10, 5, 9, 7, 11, 4)
    let mut lines = test_lines(&region, Dir::Horizontal, 64);
    lines.extend(test_lines(&region, Dir::Vertical, 64));
    let auto = intercepts(&labels, &region, None, &scale, &lines, DEFAULT_MIN_RUN_PX).unwrap();

    // 사람이 가로선 둘(색인 0: 경계 3개, 색인 1: 경계 2개)과 세로선 둘(색인 4: 1개, 색인 5: 0개)을 셌다.
    let manual = [
        ManualCount {
            line: 0,
            run: 0,
            k: 3,
        },
        ManualCount {
            line: 1,
            run: 0,
            k: 2,
        },
        ManualCount {
            line: 4,
            run: 0,
            k: 1,
        },
        ManualCount {
            line: 5,
            run: 0,
            k: 0,
        },
    ];
    let c = compare_manual(&auto, &manual).unwrap();

    // 가로: 구간 2개, 길이 24화소 = 60 nm.
    //   수동 k 합 5 -> N = 5 + 2 = 7 -> 60 / 7 nm
    //   자동 k 합 6 -> N = 8 -> 7.5 nm
    //   비 = 7.5 / (60 / 7) = 0.875
    let h = &c.horizontal;
    assert_eq!((h.runs, h.total_length_px), (2, 24));
    assert_close(h.total_length_nm, 60.0);
    assert_eq!((h.manual_boundaries, h.auto_boundaries), (5, 6));
    assert_eq!((h.manual_weighted, h.auto_weighted), (7.0, 8.0));
    assert_some_close(h.manual_mean_nm, 60.0 / 7.0);
    assert_some_close(h.auto_mean_nm, 7.5);
    assert_some_close(h.ratio, 0.875);

    // 세로: 구간 2개, 길이 16화소 = 64 nm.
    //   수동 k 합 1 -> N = 3 -> 64 / 3 nm, 자동 k 합 0 -> N = 2 -> 32 nm, 비 = 1.5
    let v = &c.vertical;
    assert_eq!((v.runs, v.total_length_px), (2, 16));
    assert_eq!((v.manual_boundaries, v.auto_boundaries), (1, 0));
    assert_some_close(v.manual_mean_nm, 64.0 / 3.0);
    assert_some_close(v.auto_mean_nm, 32.0);
    assert_some_close(v.ratio, 1.5);

    // 합친 값: 수동 (60/7 + 64/3) / 2, 자동 (7.5 + 32) / 2 = 19.75, 비 = 자동 / 수동.
    let manual_mean = (60.0 / 7.0 + 64.0 / 3.0) / 2.0;
    assert_some_close(c.manual_mean_nm, manual_mean);
    assert_some_close(c.auto_mean_nm, 19.75);
    assert_some_close(c.ratio, 19.75 / manual_mean);
    // 교차점 수 합계: 수동 5 + 1 = 6, 자동 6 + 0 = 6.
    assert_eq!((c.manual_boundaries, c.auto_boundaries), (6, 6));

    // 넣는 순서를 바꿔도 결과가 같다.
    let mut shuffled = manual;
    shuffled.reverse();
    assert_eq!(compare_manual(&auto, &shuffled).unwrap(), c);
}

#[test]
fn manual_equal_to_auto_gives_ratio_one() {
    let mut rng = Rng(99);
    let (labels, region) = voronoi_rect(100, 80, (0, 5, 100, 70), 90, &mut rng);
    let scale = Scale {
        px_w_nm: 3.0,
        px_h_nm: 3.8,
    };
    let mut lines = test_lines(&region, Dir::Horizontal, 16);
    lines.extend(test_lines(&region, Dir::Vertical, 16));
    let auto = intercepts(&labels, &region, None, &scale, &lines, DEFAULT_MIN_RUN_PX).unwrap();
    // 가로 구간은 영상 좌우 테두리에 닿아 잘린 끝이 있다(끝 규칙이 수동에도 똑같이 들어가는지 본다).
    assert!(auto.horizontal.cut_ends > 0);
    assert_eq!(auto.vertical.cut_ends, 0);

    // 사람이 모든 구간에서 프로그램과 같은 수를 셌다면 수동 = 자동이고 비는 정확히 1이다.
    let manual: Vec<ManualCount> = auto
        .lines
        .iter()
        .enumerate()
        .flat_map(|(li, rec)| {
            rec.runs
                .iter()
                .enumerate()
                .map(move |(ri, run)| ManualCount {
                    line: li,
                    run: ri,
                    k: run.k,
                })
        })
        .collect();
    let c = compare_manual(&auto, &manual).unwrap();
    assert_eq!(c.horizontal.manual_mean_nm, auto.horizontal.mean_nm);
    assert_eq!(c.horizontal.auto_mean_nm, auto.horizontal.mean_nm);
    assert_eq!(c.vertical.manual_mean_nm, auto.vertical.mean_nm);
    assert_eq!(c.manual_mean_nm, auto.mean_nm);
    assert_eq!(c.auto_mean_nm, auto.mean_nm);
    assert_eq!(c.horizontal.ratio, Some(1.0));
    assert_eq!(c.vertical.ratio, Some(1.0));
    assert_eq!(c.ratio, Some(1.0));
    assert_eq!(
        c.manual_boundaries,
        auto.horizontal.boundaries + auto.vertical.boundaries
    );
    assert_eq!(c.auto_boundaries, c.manual_boundaries);
    assert_eq!(c.horizontal.manual_weighted, auto.horizontal.weighted_count);

    // 사람이 구간마다 경계를 하나씩 덜 셌다면(합쳐진 grain) 수동 값이 커져 비가 1보다 작아진다.
    let fewer: Vec<ManualCount> = manual
        .iter()
        .map(|m| ManualCount {
            k: m.k.saturating_sub(1),
            ..*m
        })
        .collect();
    let c = compare_manual(&auto, &fewer).unwrap();
    assert!(c.ratio.unwrap() < 1.0);
    assert!(c.manual_mean_nm.unwrap() > auto.mean_nm.unwrap());
}

#[test]
fn manual_comparison_edge_cases_and_errors() {
    let (labels, region) = map_from(&STRIPES);
    let scale = Scale {
        px_w_nm: 1.0,
        px_h_nm: 1.0,
    };
    let lines = [h_line(4, 0), h_line(0, 1), v_line(5, 0)];
    let auto = intercepts(&labels, &region, None, &scale, &lines, 4).unwrap();

    // 수동 값이 없으면 평균과 비가 모두 미산출이다.
    let c = compare_manual(&auto, &[]).unwrap();
    assert_eq!(
        (c.manual_mean_nm, c.auto_mean_nm, c.ratio),
        (None, None, None)
    );
    assert_eq!((c.manual_boundaries, c.auto_boundaries), (0, 0));
    assert_eq!(c.horizontal.runs, 0);

    // 한 방향만 셌으면 그 방향 값은 나오고 합친 값은 미산출이다.
    let c = compare_manual(
        &auto,
        &[ManualCount {
            line: 0,
            run: 0,
            k: 5,
        }],
    )
    .unwrap();
    // 가로: 길이 12, 수동 N = 6 -> 2, 자동 N = 4 -> 3, 비 1.5
    assert_some_close(c.horizontal.manual_mean_nm, 2.0);
    assert_some_close(c.horizontal.ratio, 1.5);
    assert_eq!(c.vertical.ratio, None);
    assert_eq!(c.ratio, None);
    assert_eq!((c.manual_boundaries, c.auto_boundaries), (5, 3));

    // 없는 시험선, 없는 구간(색인 1의 행 0에는 Cu가 없다), 같은 구간 두 번은 오류다.
    assert_eq!(
        compare_manual(
            &auto,
            &[ManualCount {
                line: 3,
                run: 0,
                k: 1
            }]
        ),
        Err(MeasureError::ManualIndexOutOfRange { line: 3, run: 0 })
    );
    assert_eq!(
        compare_manual(
            &auto,
            &[ManualCount {
                line: 1,
                run: 0,
                k: 1
            }]
        ),
        Err(MeasureError::ManualIndexOutOfRange { line: 1, run: 0 })
    );
    assert_eq!(
        compare_manual(
            &auto,
            &[
                ManualCount {
                    line: 0,
                    run: 0,
                    k: 1
                },
                ManualCount {
                    line: 0,
                    run: 0,
                    k: 2
                }
            ]
        ),
        Err(MeasureError::ManualDuplicate { line: 0, run: 0 })
    );
    // 터무니없이 큰 수동 값에도 panic하지 않는다.
    let huge = [
        ManualCount {
            line: 0,
            run: 0,
            k: usize::MAX,
        },
        ManualCount {
            line: 2,
            run: 0,
            k: usize::MAX,
        },
    ];
    assert_eq!(
        compare_manual(&auto, &huge),
        Err(MeasureError::CountOverflow)
    );
}

#[test]
fn concurrent_calls_give_bit_identical_results() {
    // 계산은 스레드를 쓰지 않지만, 여러 스레드에서 동시에 불러도 결과가 비트까지 같아야 한다
    // (전역 상태나 실행 순서에 기대지 않는다).
    let mut rng = Rng(0xD00D);
    let (labels, pair) = voronoi_rect(160, 120, (8, 6, 152, 114), 220, &mut rng);
    let line = BondLine {
        y0: 58.4,
        slope: 0.03,
    };
    let (upper, lower) = split_mask_at_line(&pair, &line).unwrap();
    let scale = Scale {
        px_w_nm: 6.2,
        px_h_nm: 7.868,
    };
    let mut lines = test_lines(&upper, Dir::Horizontal, 64);
    lines.extend(test_lines(&upper, Dir::Vertical, 64));

    let run = || {
        let r = intercepts(&labels, &upper, None, &scale, &lines, DEFAULT_MIN_RUN_PX).unwrap();
        let e = ecd(&labels, &upper, None, &scale).unwrap();
        let m = bond_metrics(&labels, &upper, &lower, None, &line, &scale, 18.0).unwrap();
        (r, e, m)
    };
    let reference = run();
    assert!(reference.2.depth_count > 0);
    let results: Vec<_> = std::thread::scope(|scope| {
        let handles: Vec<_> = (0..8).map(|_| scope.spawn(run)).collect();
        handles
            .into_iter()
            .map(|h| h.join().expect("스레드가 끝나지 못했습니다"))
            .collect()
    });
    for got in &results {
        assert_eq!(got, &reference);
        // 실수 값은 비트까지 견준다(PartialEq는 -0.0과 0.0을 같다고 보므로 따로 본다).
        assert_eq!(
            got.0.mean_nm.map(f64::to_bits),
            reference.0.mean_nm.map(f64::to_bits)
        );
        assert_eq!(
            got.1.mean_ecd_nm.map(f64::to_bits),
            reference.1.mean_ecd_nm.map(f64::to_bits)
        );
        assert_eq!(
            got.2.gpd.map(f64::to_bits),
            reference.2.gpd.map(f64::to_bits)
        );
        assert_eq!(
            got.2.depth_sum_nm.to_bits(),
            reference.2.depth_sum_nm.to_bits()
        );
    }
}
