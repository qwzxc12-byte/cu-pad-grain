//! 손으로 계산한 작은 지도에서 시험선 위치, k, N, 길이 합, 평균 절편, 분포, ECD가 정확히 맞는지 본다.
//! 계산 과정은 테스트마다 주석에 적는다. 실수 비교는 상대 오차 1e-12다.

mod common;

use common::{
    assert_all_close, assert_close, assert_some_close, ecd_of, h_line, map_from, positions, v_line,
};
use pg_measure::{
    DEFAULT_LINES_PER_DIR, DEFAULT_MIN_RUN_PX, Dir, EndKind, Piece, Scale, ecd, intercepts,
    test_lines,
};

/// 16 x 12 영상 가운데의 12 x 8 pad. 폭 3화소인 세로 줄무늬 grain 4개(a, b, c, d).
/// pad는 x = 2..14, y = 2..10을 차지하고 영상 테두리에 닿지 않는다.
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

/// 같은 pad에 가로 4, 세로 2화소인 칸 12개(a~l)를 바둑판처럼 놓았다.
const GRID: [&str; 12] = [
    "................",
    "................",
    "..aaaabbbbcccc..",
    "..aaaabbbbcccc..",
    "..ddddeeeeffff..",
    "..ddddeeeeffff..",
    "..gggghhhhiiii..",
    "..gggghhhhiiii..",
    "..jjjjkkkkllll..",
    "..jjjjkkkkllll..",
    "................",
    "................",
];

/// 같은 pad에 ㄱ자 grain a(윗변 8 x 2 + 세로 막대 2 x 6)와 b, c, d를 놓았다.
const GIYEOK: [&str; 12] = [
    "................",
    "................",
    "..aaaaaaaabbbb..",
    "..aaaaaaaabbbb..",
    "..ccccccaabbbb..",
    "..ccccccaabbbb..",
    "..ccccccaadddd..",
    "..ccccccaadddd..",
    "..ccccccaadddd..",
    "..ccccccaadddd..",
    "................",
    "................",
];

#[test]
fn area_weighted_ecd_uses_physical_area_and_only_uncut_grains() {
    let (labels, region) = map_from(&[
        "cc........",
        "cc..a.bb..",
        "cc....bb..",
        "cc........",
    ]);
    // c는 영상 테두리에서 잘렸다. a와 b는 1, 4화소로 면적비가 1:4다.
    let calc = |height: f64| {
        ecd(&labels, &region, None, &Scale::new(2.0, height).unwrap()).unwrap()
    };
    let e = calc(3.0);
    let d = (24.0 / std::f64::consts::PI).sqrt();
    assert_eq!(e.uncut_count, 2);
    assert_close(e.uncut_area_nm2, 30.0);
    assert_some_close(e.mean_ecd_nm, 1.5 * d);
    assert_some_close(e.area_weighted_ecd_nm, 1.8 * d);
    let double = calc(6.0);
    assert_close(double.uncut_area_nm2, 60.0);
    assert_some_close(double.mean_ecd_nm, 1.5 * d * 2.0f64.sqrt());
    assert_some_close(double.area_weighted_ecd_nm, 1.8 * d * 2.0f64.sqrt());

    let (labels, region) = map_from(&["aaa", "aaa", "aaa"]);
    let cut = ecd(&labels, &region, None, &Scale::new(1.0, 1.0).unwrap()).unwrap();
    assert_eq!(cut.uncut_area_nm2, 0.0);
    assert_eq!(cut.area_weighted_ecd_nm, None);
}

#[test]
fn test_line_positions_follow_van_der_corput_order() {
    let (_, region) = map_from(&STRIPES);

    // 가로선: bbox의 행은 2..=9(8줄). 양 끝 2줄씩을 빼면 범위는 4..=7(길이 4).
    // v(1)=1/2 -> 4+floor(2)=6, v(2)=1/4 -> 4+1=5, v(3)=3/4 -> 4+3=7, v(4)=1/8 -> 4+floor(0.5)=4
    let h = test_lines(&region, Dir::Horizontal, DEFAULT_LINES_PER_DIR);
    assert_eq!(positions(&h), vec![6, 5, 7, 4]);
    assert!(h.iter().all(|l| l.dir == Dir::Horizontal));
    assert_eq!(
        h.iter().map(|l| l.order).collect::<Vec<_>>(),
        vec![0, 1, 2, 3]
    );

    // 세로선: bbox의 열은 2..=13(12줄). 범위는 4..=11(길이 8).
    // v = 1/2, 1/4, 3/4, 1/8, 5/8, 3/8, 7/8, 1/16 -> floor(v x 8) = 4, 2, 6, 1, 5, 3, 7, 0
    let v = test_lines(&region, Dir::Vertical, DEFAULT_LINES_PER_DIR);
    assert_eq!(positions(&v), vec![8, 6, 10, 5, 9, 7, 11, 4]);
    assert_eq!(
        v.iter().map(|l| l.order).collect::<Vec<_>>(),
        (0..8).collect::<Vec<_>>()
    );

    // 개수를 늘려도 앞의 선은 그대로다(추가 순서 고정).
    for n in 0..=8 {
        let part = test_lines(&region, Dir::Vertical, n);
        assert_eq!(part.as_slice(), &v[..n]);
    }
    // 범위의 위치를 다 쓰면 거기서 끝난다.
    assert_eq!(test_lines(&region, Dir::Vertical, 1000).len(), 8);
    assert_eq!(test_lines(&region, Dir::Vertical, usize::MAX).len(), 8);
}

#[test]
fn test_lines_handle_thin_and_empty_regions() {
    // 영역이 비어 있으면 시험선이 없다.
    let (_, empty) = map_from(&["....", "....", "...."]);
    assert!(test_lines(&empty, Dir::Horizontal, 10).is_empty());
    assert!(test_lines(&empty, Dir::Vertical, 10).is_empty());

    // 높이 4인 영역: 양 끝 2줄씩을 빼면 남는 행이 없다. 폭 7이면 열은 3개(2, 3, 4번째)가 남는다.
    let (_, thin) = map_from(&[
        ".........",
        ".aaaaaaa.",
        ".aaaaaaa.",
        ".aaaaaaa.",
        ".aaaaaaa.",
    ]);
    assert!(test_lines(&thin, Dir::Horizontal, 10).is_empty());
    // 열 범위는 3..=5(길이 3): floor(1.5)=1 -> 4, floor(0.75)=0 -> 3, floor(2.25)=2 -> 5
    assert_eq!(
        positions(&test_lines(&thin, Dir::Vertical, 10)),
        vec![4, 3, 5]
    );

    // 높이 5면 가운데 한 줄만 남는다.
    let (_, five) = map_from(&[".aaa.", ".aaa.", ".aaa.", ".aaa.", ".aaa."]);
    assert_eq!(positions(&test_lines(&five, Dir::Horizontal, 10)), vec![2]);

    // 자료 길이가 맞지 않는 영상이나 크기 0인 영상에도 panic하지 않고 빈 목록을 준다.
    let broken = pg_img::Mask {
        w: 4,
        h: 4,
        data: vec![1; 15],
    };
    assert!(test_lines(&broken, Dir::Horizontal, 10).is_empty());
    let zero = pg_img::Mask {
        w: 0,
        h: 0,
        data: vec![],
    };
    assert!(test_lines(&zero, Dir::Vertical, 10).is_empty());
}

#[test]
fn stripes_counts_lengths_and_means_are_exact() {
    let (labels, region) = map_from(&STRIPES);
    let scale = Scale {
        px_w_nm: 2.5,
        px_h_nm: 4.0,
    };
    let mut lines = test_lines(&region, Dir::Horizontal, DEFAULT_LINES_PER_DIR);
    lines.extend(test_lines(&region, Dir::Vertical, DEFAULT_LINES_PER_DIR));
    let r = intercepts(&labels, &region, None, &scale, &lines, DEFAULT_MIN_RUN_PX).unwrap();

    // 시험선별 기록은 입력과 같은 순서다: 가로 4개(행 6, 5, 7, 4) 다음에 세로 8개.
    assert_eq!(r.lines.len(), 12);
    for (rec, line) in r.lines.iter().zip(&lines) {
        assert_eq!(rec.line, *line);
        assert_eq!(rec.short_runs, 0);
        assert_eq!(rec.runs.len(), 1);
    }

    // 가로선 하나: Cu 구간은 x = 2..14(12화소), 경계는 x = 5, 8, 11의 3개(k = 3).
    // 양 끝이 옆벽(실제 끝)이므로 N = k + 1 = 4.
    for rec in &r.lines[..4] {
        let run = &rec.runs[0];
        assert_eq!((run.start, run.end, run.k, run.length_px), (2, 14, 3, 12));
        assert_eq!(run.boundaries, vec![5, 8, 11]);
        assert_eq!(
            (run.start_kind, run.end_kind),
            (EndKind::Real, EndKind::Real)
        );
        assert_eq!(run.cut_ends(), 0);
        assert_eq!(run.weighted_count(), 4.0);
        assert_close(run.length_nm, 30.0); // 12 x 2.5
        assert_eq!(
            run.pieces(),
            vec![
                Piece {
                    start: 2,
                    end: 5,
                    complete: true
                },
                Piece {
                    start: 5,
                    end: 8,
                    complete: true
                },
                Piece {
                    start: 8,
                    end: 11,
                    complete: true
                },
                Piece {
                    start: 11,
                    end: 14,
                    complete: true
                },
            ]
        );
    }
    // 세로선 하나: Cu 구간은 y = 2..10(8화소), 경계 없음(k = 0), N = 1.
    for rec in &r.lines[4..] {
        let run = &rec.runs[0];
        assert_eq!((run.start, run.end, run.k, run.length_px), (2, 10, 0, 8));
        assert!(run.boundaries.is_empty());
        assert_eq!(run.weighted_count(), 1.0);
        assert_close(run.length_nm, 32.0); // 8 x 4.0
    }

    // 가로 합: 길이 4 x 12 = 48화소 = 120 nm, 경계 4 x 3 = 12, N = 4 x 4 = 16, 평균 = 120 / 16 = 7.5 nm.
    let h = &r.horizontal;
    assert_eq!((h.lines, h.valid_lines, h.runs), (4, 4, 4));
    assert_eq!((h.boundaries, h.cut_ends, h.total_length_px), (12, 0, 48));
    assert_eq!(h.weighted_count, 16.0);
    assert_close(h.total_length_nm, 120.0);
    assert_some_close(h.mean_nm, 7.5);
    // 분포: 조각 16개가 모두 3화소 = 7.5 nm.
    assert_all_close(&h.complete_lengths_nm, &[7.5; 16]);

    // 세로 합: 길이 8 x 8 = 64화소 = 256 nm, 경계 0, N = 8, 평균 = 32 nm.
    let v = &r.vertical;
    assert_eq!((v.lines, v.valid_lines, v.runs), (8, 8, 8));
    assert_eq!((v.boundaries, v.cut_ends, v.total_length_px), (0, 0, 64));
    assert_eq!(v.weighted_count, 8.0);
    assert_close(v.total_length_nm, 256.0);
    assert_some_close(v.mean_nm, 32.0);
    assert_all_close(&v.complete_lengths_nm, &[32.0; 8]);

    // 합친 값 = (7.5 + 32) / 2 = 19.75, 세로 대 가로 비 = 32 / 7.5.
    assert_some_close(r.mean_nm, 19.75);
    assert_some_close(r.v_over_h, 32.0 / 7.5);
    assert_eq!(r.scale, scale);
    assert_eq!(r.min_run_px, DEFAULT_MIN_RUN_PX);
    assert_eq!(r.dir(Dir::Horizontal), &r.horizontal);
    assert_eq!(r.dir(Dir::Vertical), &r.vertical);
}

#[test]
fn stripes_ecd_area_and_centroid_are_exact() {
    let (labels, region) = map_from(&STRIPES);
    let scale = Scale {
        px_w_nm: 2.5,
        px_h_nm: 4.0,
    };
    let e = ecd(&labels, &region, None, &scale).unwrap();

    // 줄무늬마다 넓이 3 x 8 = 24화소 = 24 x (2.5 x 4.0) = 240 nm^2, ECD = sqrt(4 x 240 / pi).
    // 무게중심: a는 x = 2..5, y = 2..10을 차지하므로 (3.5, 6.0). 줄무늬마다 x가 3씩 는다.
    let want_ecd = (4.0 * 240.0 / std::f64::consts::PI).sqrt();
    assert_eq!(e.grains.len(), 4);
    for (i, g) in e.grains.iter().enumerate() {
        assert_eq!(g.label, i as u32 + 1);
        assert_eq!(g.area_px, 24);
        assert_close(g.area_nm2, 240.0);
        assert_close(g.ecd_nm, want_ecd);
        assert_close(g.centroid_x, 3.5 + 3.0 * i as f64);
        assert_close(g.centroid_y, 6.0);
        // pad가 영상 테두리에 닿지 않고 cut 마스크도 없으므로 잘린 grain이 없다(옆벽에 닿은 a, d도 온전하다).
        assert!(!g.cut);
    }
    assert_eq!(e.uncut_count, 4);
    assert_some_close(e.mean_ecd_nm, want_ecd);
    assert_close(e.uncut_ecd_sum_nm, 4.0 * want_ecd);
    assert_all_close(&e.uncut_ecds_nm(), &[want_ecd; 4]);
}

#[test]
fn grid_gives_cell_width_and_height() {
    let (labels, region) = map_from(&GRID);
    let scale = Scale {
        px_w_nm: 1.0,
        px_h_nm: 1.0,
    };
    let mut lines = test_lines(&region, Dir::Horizontal, 64);
    lines.extend(test_lines(&region, Dir::Vertical, 64));
    let r = intercepts(&labels, &region, None, &scale, &lines, DEFAULT_MIN_RUN_PX).unwrap();

    // 가로선(행 6, 5, 7, 4): 12화소에 경계 2개(x = 6, 10) -> N = 3 -> 4화소.
    for rec in &r.lines[..4] {
        assert_eq!(rec.runs[0].boundaries, vec![6, 10]);
    }
    assert_eq!(
        (r.horizontal.total_length_px, r.horizontal.boundaries),
        (48, 8)
    );
    assert_eq!(r.horizontal.weighted_count, 12.0);
    assert_some_close(r.horizontal.mean_nm, 4.0);

    // 세로선 8개: 8화소에 경계 3개(y = 4, 6, 8) -> N = 4 -> 2화소.
    for rec in &r.lines[4..] {
        assert_eq!(rec.runs[0].boundaries, vec![4, 6, 8]);
    }
    assert_eq!(
        (r.vertical.total_length_px, r.vertical.boundaries),
        (64, 24)
    );
    assert_eq!(r.vertical.weighted_count, 32.0);
    assert_some_close(r.vertical.mean_nm, 2.0);

    // 합친 값 = (4 + 2) / 2 = 3, 세로 대 가로 비 = 0.5.
    assert_some_close(r.mean_nm, 3.0);
    assert_some_close(r.v_over_h, 0.5);

    // ECD: 칸 12개가 모두 8화소.
    let e = ecd(&labels, &region, None, &scale).unwrap();
    assert_eq!(e.grains.len(), 12);
    assert!(e.grains.iter().all(|g| g.area_px == 8 && !g.cut));
    assert_some_close(e.mean_ecd_nm, ecd_of(8.0, 1.0));
    // e(번호 5)는 x = 6..10, y = 4..6 -> 무게중심 (8, 5)
    assert_close(e.grains[4].centroid_x, 8.0);
    assert_close(e.grains[4].centroid_y, 5.0);
}

#[test]
fn giyeok_grain_counts_and_ecd() {
    let (labels, region) = map_from(&GIYEOK);
    let scale = Scale {
        px_w_nm: 1.0,
        px_h_nm: 1.0,
    };
    let mut lines = test_lines(&region, Dir::Horizontal, 64);
    lines.extend(test_lines(&region, Dir::Vertical, 64));
    assert_eq!(
        positions(&lines),
        vec![6, 5, 7, 4, 8, 6, 10, 5, 9, 7, 11, 4]
    );
    let r = intercepts(&labels, &region, None, &scale, &lines, DEFAULT_MIN_RUN_PX).unwrap();

    // 가로선
    //   행 6, 7: c(x 2..8) a(8..10) d(10..14) -> 경계 x = 8, 10, 조각 6, 2, 4
    //   행 5, 4: c(2..8) a(8..10) b(10..14)  -> 경계 x = 8, 10, 조각 6, 2, 4
    // 길이 합 4 x 12 = 48, k 합 8, N 합 12 -> 평균 4화소.
    for rec in &r.lines[..4] {
        assert_eq!(rec.runs[0].boundaries, vec![8, 10]);
    }
    assert_eq!(
        (r.horizontal.total_length_px, r.horizontal.boundaries),
        (48, 8)
    );
    assert_eq!(r.horizontal.weighted_count, 12.0);
    assert_some_close(r.horizontal.mean_nm, 4.0);
    assert_all_close(
        &r.horizontal.complete_lengths_nm,
        &[6.0, 2.0, 4.0, 6.0, 2.0, 4.0, 6.0, 2.0, 4.0, 6.0, 2.0, 4.0],
    );

    // 세로선(열 8, 6, 10, 5, 9, 7, 11, 4)
    //   열 8, 9: ㄱ자의 세로 막대라서 a만 지난다 -> k = 0, 조각 8
    //   열 4, 5, 6, 7: a(y 2..4) c(4..10) -> 경계 y = 4, 조각 2, 6
    //   열 10, 11: b(2..6) d(6..10) -> 경계 y = 6, 조각 4, 4
    // 길이 합 8 x 8 = 64, k 합 = 4 x 1 + 2 x 0 + 2 x 1 = 6, N 합 = 6 + 8 = 14 -> 평균 64 / 14화소.
    let want_bounds: [&[usize]; 8] = [&[], &[4], &[6], &[4], &[], &[4], &[6], &[4]];
    for (rec, want) in r.lines[4..].iter().zip(want_bounds) {
        assert_eq!(rec.runs[0].boundaries.as_slice(), want);
        assert_eq!((rec.runs[0].start, rec.runs[0].end), (2, 10));
    }
    assert_eq!(
        (
            r.vertical.total_length_px,
            r.vertical.boundaries,
            r.vertical.runs
        ),
        (64, 6, 8)
    );
    assert_eq!(r.vertical.weighted_count, 14.0);
    assert_some_close(r.vertical.mean_nm, 64.0 / 14.0);
    assert_all_close(
        &r.vertical.complete_lengths_nm,
        &[
            8.0, 2.0, 6.0, 4.0, 4.0, 2.0, 6.0, 8.0, 2.0, 6.0, 4.0, 4.0, 2.0, 6.0,
        ],
    );

    // 합친 값 = (4 + 32/7) / 2 = 30/7, 세로 대 가로 비 = (32/7) / 4 = 8/7.
    assert_some_close(r.mean_nm, 30.0 / 7.0);
    assert_some_close(r.v_over_h, 8.0 / 7.0);

    // ECD
    //   a: 윗변 8 x 2 = 16화소(중심 x = 6, y = 3) + 세로 막대 2 x 6 = 12화소(중심 x = 9, y = 7) = 28화소
    //      무게중심 x = (16 x 6 + 12 x 9) / 28 = 204 / 28, y = (16 x 3 + 12 x 7) / 28 = 132 / 28
    //   b: x 10..14, y 2..6 = 16화소, 무게중심 (12, 4)
    //   c: x 2..8,  y 4..10 = 36화소, 무게중심 (5, 7)
    //   d: x 10..14, y 6..10 = 16화소, 무게중심 (12, 8)
    let e = ecd(&labels, &region, None, &scale).unwrap();
    let want = [
        (1u32, 28u64, 204.0 / 28.0, 132.0 / 28.0),
        (2, 16, 12.0, 4.0),
        (3, 36, 5.0, 7.0),
        (4, 16, 12.0, 8.0),
    ];
    assert_eq!(e.grains.len(), 4);
    for (g, (label, area, cx, cy)) in e.grains.iter().zip(want) {
        assert_eq!((g.label, g.area_px, g.cut), (label, area, false));
        assert_close(g.area_nm2, area as f64);
        assert_close(g.ecd_nm, ecd_of(area as f64, 1.0));
        assert_close(g.centroid_x, cx);
        assert_close(g.centroid_y, cy);
    }
    let mean =
        (ecd_of(28.0, 1.0) + ecd_of(16.0, 1.0) + ecd_of(36.0, 1.0) + ecd_of(16.0, 1.0)) / 4.0;
    assert_eq!(e.uncut_count, 4);
    assert_some_close(e.mean_ecd_nm, mean);
}

#[test]
fn k_boundaries_make_k_plus_one_intercepts_and_wall_counting_halves_short_lines() {
    // 계획서: "내부 경계가 k개인 Cu 구간의 절편은 k+1개다. 옆벽을 교차점으로 하나씩 더 세면
    // 짧은 세로선에서 절편 길이가 절반까지 작아진다."
    let (labels, region) = map_from(&STRIPES);
    let scale = Scale {
        px_w_nm: 1.0,
        px_h_nm: 1.0,
    };
    let mut lines = test_lines(&region, Dir::Horizontal, 64);
    lines.extend(test_lines(&region, Dir::Vertical, 64));
    let r = intercepts(&labels, &region, None, &scale, &lines, DEFAULT_MIN_RUN_PX).unwrap();

    // 옳은 방법: 구간마다 절편 k + 1개.
    for rec in &r.lines {
        for run in &rec.runs {
            assert_eq!(run.weighted_count(), run.k as f64 + 1.0);
            assert_eq!(run.pieces().len(), run.k + 1);
        }
    }
    // 가로선(k = 3): 12 / 4 = 3화소 = 줄무늬 폭. 세로선(k = 0): 8 / 1 = 8화소 = pad 높이.
    assert_some_close(r.horizontal.mean_nm, 3.0);
    assert_some_close(r.vertical.mean_nm, 8.0);

    // 잘못된 방법: 옆벽 두 곳을 교차점으로 하나씩 더 세어 "길이 / 교차점 수"로 내면
    //   가로선: 12 / (3 + 2) = 2.4화소(옳은 값의 4/5)
    //   세로선: 8 / (0 + 2) = 4화소(옳은 값의 절반)
    let wrong = |d: &pg_measure::DirIntercepts| {
        d.total_length_nm / (d.boundaries as f64 + 2.0 * d.runs as f64)
    };
    assert_close(wrong(&r.horizontal), 2.4);
    assert_close(wrong(&r.vertical), 4.0);
    assert_close(wrong(&r.vertical) / r.vertical.mean_nm.unwrap(), 0.5);
    assert_close(wrong(&r.horizontal) / r.horizontal.mean_nm.unwrap(), 0.8);
    // 합친 값도 5.5화소가 3.2화소로 줄어든다.
    assert_some_close(r.mean_nm, 5.5);
    assert_close((wrong(&r.horizontal) + wrong(&r.vertical)) / 2.0, 3.2);
}

#[test]
fn line_crossing_the_same_grain_twice_counts_both_boundaries() {
    // ㄷ자를 돌린 모양의 a 안에 b가 들어 있다. 가운데 행은 a(2) b(2) a(2)로 지나므로
    // 번호는 두 가지뿐이어도 경계는 2개, 절편은 3개다.
    let (labels, region) = map_from(&[
        "..........",
        "..aaaaaa..",
        "..aabbaa..",
        "..aabbaa..",
        "..aabbaa..",
        "..aabbaa..",
        "..aaaaaa..",
        "..........",
    ]);
    let scale = Scale {
        px_w_nm: 1.0,
        px_h_nm: 1.0,
    };
    let lines = [h_line(3, 0), h_line(1, 1), v_line(4, 0), v_line(2, 1)];
    let r = intercepts(&labels, &region, None, &scale, &lines, 1).unwrap();
    // 행 3: 경계 x = 4, 6 -> k = 2, 조각 2, 2, 2
    assert_eq!(r.lines[0].runs[0].boundaries, vec![4, 6]);
    // 행 1: a만 -> k = 0
    assert_eq!(r.lines[1].runs[0].k, 0);
    // 가로 합: 길이 12, N = 3 + 1 = 4 -> 3화소
    assert_some_close(r.horizontal.mean_nm, 3.0);
    // 열 4: a(y 1..2) b(2..6) a(6..7) -> 경계 y = 2, 6. 열 2: a만.
    assert_eq!(r.lines[2].runs[0].boundaries, vec![2, 6]);
    assert_eq!(r.lines[3].runs[0].k, 0);
    // 세로 합: 길이 12, N = 4 -> 3화소
    assert_some_close(r.vertical.mean_nm, 3.0);

    // ECD: a = 6 x 6 - 2 x 4 = 28화소, b = 8화소. a의 무게중심은 대칭이라 pad 가운데 (5, 4).
    let e = ecd(&labels, &region, None, &scale).unwrap();
    assert_eq!((e.grains[0].area_px, e.grains[1].area_px), (28, 8));
    assert_close(e.grains[0].centroid_x, 5.0);
    assert_close(e.grains[0].centroid_y, 4.0);
}

#[test]
fn short_runs_are_dropped_and_gaps_split_runs() {
    // 행 2에는 Cu 구간이 셋 있다: x 1..4(3화소), x 5..10(5화소), x 11..15(4화소).
    // min_run_px = 4면 첫 구간(3화소)은 버린다.
    let (labels, region) = map_from(&[
        "................",
        "................",
        ".aab.cccdd.eeef.",
        "................",
        "................",
    ]);
    let scale = Scale {
        px_w_nm: 2.0,
        px_h_nm: 2.0,
    };
    let lines = [h_line(2, 0), h_line(3, 1)];
    let r = intercepts(&labels, &region, None, &scale, &lines, 4).unwrap();
    let rec = &r.lines[0];
    assert_eq!(rec.short_runs, 1);
    assert_eq!(rec.runs.len(), 2);
    // 둘째 구간: c(5..8) d(8..10) -> 경계 x = 8, k = 1, N = 2, 길이 5
    assert_eq!(
        (rec.runs[0].start, rec.runs[0].end, rec.runs[0].k),
        (5, 10, 1)
    );
    assert_eq!(rec.runs[0].boundaries, vec![8]);
    // 셋째 구간: e(11..14) f(14..15) -> 경계 x = 14, k = 1, N = 2, 길이 4
    assert_eq!(
        (rec.runs[1].start, rec.runs[1].end, rec.runs[1].k),
        (11, 15, 1)
    );
    assert_eq!(rec.runs[1].boundaries, vec![14]);
    // 행 3에는 Cu가 없다: 유효 시험선이 아니다.
    assert!(r.lines[1].runs.is_empty());
    assert_eq!(
        (
            r.horizontal.lines,
            r.horizontal.valid_lines,
            r.horizontal.runs
        ),
        (2, 1, 2)
    );
    // 길이 합 9화소 = 18 nm, N = 4 -> 4.5 nm
    assert_eq!(r.horizontal.total_length_px, 9);
    assert_some_close(r.horizontal.mean_nm, 4.5);
    assert_all_close(&r.horizontal.complete_lengths_nm, &[6.0, 4.0, 6.0, 2.0]);
    // 세로선을 주지 않았으므로 세로와 합친 값은 미산출이다.
    assert_eq!(r.vertical.mean_nm, None);
    assert_eq!(r.mean_nm, None);
    assert_eq!(r.v_over_h, None);

    // min_run_px = 1(또는 0)이면 3화소 구간도 쓴다: a(1..3) b(3..4) -> k = 1.
    for min_run in [0, 1, 3] {
        let r = intercepts(&labels, &region, None, &scale, &lines, min_run).unwrap();
        assert_eq!(r.lines[0].short_runs, 0);
        assert_eq!(r.lines[0].runs.len(), 3);
        assert_eq!(r.lines[0].runs[0].boundaries, vec![3]);
        // 길이 합 12화소 = 24 nm, N = 2 + 2 + 2 = 6 -> 4 nm
        assert_some_close(r.horizontal.mean_nm, 4.0);
    }
    // min_run_px = 6이면 모든 구간이 버려져 유효 시험선이 없다.
    let r = intercepts(&labels, &region, None, &scale, &lines, 6).unwrap();
    assert_eq!(r.lines[0].short_runs, 3);
    assert_eq!(r.horizontal.valid_lines, 0);
    assert_eq!(r.horizontal.mean_nm, None);
}

#[test]
fn result_does_not_depend_on_line_order() {
    let (labels, region) = map_from(&GIYEOK);
    let scale = Scale {
        px_w_nm: 3.0,
        px_h_nm: 7.0,
    };
    let mut lines = test_lines(&region, Dir::Horizontal, 64);
    lines.extend(test_lines(&region, Dir::Vertical, 64));
    let a = intercepts(&labels, &region, None, &scale, &lines, DEFAULT_MIN_RUN_PX).unwrap();
    let mut reversed = lines.clone();
    reversed.reverse();
    let b = intercepts(
        &labels,
        &region,
        None,
        &scale,
        &reversed,
        DEFAULT_MIN_RUN_PX,
    )
    .unwrap();
    // 개수는 정수로 더하므로 순서를 바꿔도 평균이 비트까지 같다.
    assert_eq!(a.horizontal.mean_nm, b.horizontal.mean_nm);
    assert_eq!(a.vertical.mean_nm, b.vertical.mean_nm);
    assert_eq!(a.mean_nm, b.mean_nm);
    assert_eq!(a.v_over_h, b.v_over_h);
    // 같은 입력을 다시 넣으면 결과 전체가 같다.
    let again = intercepts(&labels, &region, None, &scale, &lines, DEFAULT_MIN_RUN_PX).unwrap();
    assert_eq!(a, again);
}
