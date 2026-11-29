//! 접합면 지표 BIF·GPD와 접합선 도우미를 손으로 계산한 지도에서 확인한다.

mod common;

use common::{Rng, assert_close, assert_some_close, ecd_of, label_of, map_from, voronoi_rect};
use pg_img::{Labels, Mask};
use pg_measure::{
    BondLine, Bridge, CutPiece, DEFAULT_MIN_BRIDGE_NM, DEFAULT_MIN_RUN_PX, Dir, MeasureError,
    Scale, Side, bond_metrics, cut_labels_at_line, ecd, intercepts, split_mask_at_line, test_lines,
};

/// 글자 그림에서 주어진 행 범위 `[y0, y1)`만 남긴 마스크.
fn rows_of(mask: &Mask, y0: usize, y1: usize) -> Mask {
    let mut out = Mask::new(mask.w, mask.h);
    for y in y0..y1 {
        for x in 0..mask.w {
            out.set(x, y, mask.get(x, y));
        }
    }
    out
}

/// 폭과 위치가 다른 두 pad가 y = 8에서 맞닿는다(30 x 16 영상).
///   위 pad: x = 4..20, y = 2..8 (16 x 6)
///   아래 pad: x = 8..26, y = 8..14 (18 x 6)
/// 겹침 구간은 x = 8..20의 12열이다.
///   a: x = 8..12의 4열에서 접합선을 넘는다(위 3행, 아래 4행)
///   b: x = 14..16의 2열에서 넘는다(위 2행, 아래 2행) -> 최소 폭 3열보다 좁다
///   c: x = 17..20의 3열에서 넘는다(위 5행, 아래 2행)
///   p, q는 위 pad에만, s, t는 아래 pad에만 있다.
const OFFSET_PADS: [&str; 16] = [
    "..............................",
    "..............................",
    "....ppppppppqqqqqqqq..........",
    "....ppppppppqqqqqccc..........",
    "....ppppppppqqqqqccc..........",
    "....ppppaaaaqqqqqccc..........",
    "....ppppaaaaqqbbqccc..........",
    "....ppppaaaaqqbbqccc..........",
    "........aaaassbbsccctttttt....",
    "........aaaassbbsccctttttt....",
    "........aaaasssssssstttttt....",
    "........aaaasssssssstttttt....",
    "........sssssssssssstttttt....",
    "........sssssssssssstttttt....",
    "..............................",
    "..............................",
];

#[test]
fn offset_pads_bif_and_gpd_by_hand() {
    let (labels, pair) = map_from(&OFFSET_PADS);
    let line = BondLine::horizontal(8.0);
    let (upper, lower) = split_mask_at_line(&pair, &line).unwrap();
    assert_eq!(upper, rows_of(&pair, 0, 8));
    assert_eq!(lower, rows_of(&pair, 8, 16));
    assert_eq!(upper.data.iter().filter(|&&v| v != 0).count(), 16 * 6);
    assert_eq!(lower.data.iter().filter(|&&v| v != 0).count(), 18 * 6);

    // 화소 10 x 12 nm, 최소 다리 폭 30 nm(= 3열).
    let scale = Scale {
        px_w_nm: 10.0,
        px_h_nm: 12.0,
    };
    let m = bond_metrics(&labels, &upper, &lower, None, &line, &scale, 30.0).unwrap();

    // 겹침 구간: 위 pad의 맨 아래 행(y = 7)은 x = 4..20, 아래 pad의 맨 위 행(y = 8)은 x = 8..26.
    // 둘 다 있는 열은 x = 8..20의 12열 -> 겹침 길이 120 nm. Cu가 절연막과 맞닿은 열(4..8, 20..26)은 빠진다.
    assert_eq!(m.col_length_nm, 10.0);
    assert_eq!(m.overlap_cols, 12);
    assert_close(m.overlap_length_nm, 120.0);

    // 다리 후보: a(x 8..12, 40 nm), b(x 14..16, 20 nm), c(x 17..20, 30 nm).
    // b는 최소 폭보다 좁아 다리가 아니다. c는 정확히 최소 폭이라 다리다.
    assert_eq!(
        m.bridges,
        vec![
            Bridge {
                label: label_of('a'),
                x_start: 8,
                x_end: 12,
                width_nm: 40.0
            },
            Bridge {
                label: label_of('c'),
                x_start: 17,
                x_end: 20,
                width_nm: 30.0
            },
        ]
    );
    assert_eq!(
        m.narrow_candidates,
        vec![Bridge {
            label: label_of('b'),
            x_start: 14,
            x_end: 16,
            width_nm: 20.0
        }]
    );
    // BIF = (40 + 30) / 120 = 7/12
    assert_eq!(m.bridge_cols, 7);
    assert_close(m.bridge_length_nm, 70.0);
    assert_some_close(m.bif, 7.0 / 12.0);

    // 걸친 grain(다리가 있는 grain)은 a와 c다. b는 다리가 없으므로 빠진다.
    //   a: 위 4 x 3 = 12화소, 아래 4 x 4 = 16화소 -> 작은 쪽인 위가 반대쪽.
    //      위로 3행(y = 5, 6, 7) 넘어갔으므로 깊이 = 3 x 12 = 36 nm
    //   c: 위 3 x 5 = 15화소, 아래 3 x 2 = 6화소 -> 아래가 반대쪽.
    //      아래로 2행(y = 8, 9) 넘어갔으므로 깊이 = 2 x 12 = 24 nm
    assert_eq!(m.straddlers.len(), 2);
    let a = &m.straddlers[0];
    assert_eq!((a.label, a.opposite), (label_of('a'), Side::Upper));
    assert_eq!((a.upper_area_px, a.lower_area_px), (12, 16));
    assert_eq!(a.depth_nm, 36.0);
    let c = &m.straddlers[1];
    assert_eq!((c.label, c.opposite), (label_of('c'), Side::Lower));
    assert_eq!((c.upper_area_px, c.lower_area_px), (15, 6));
    assert_eq!(c.depth_nm, 24.0);
    assert_eq!((m.depth_count, m.depth_sum_nm), (2, 60.0));
    assert_some_close(m.mean_depth_nm, 30.0);

    // 평균 ECD(접합선에서 자른 조각, 화소 넓이 120 nm^2)
    //   위 pad: p = 8 x 3 + 4 x 3 = 36, q = 8 + 5 + 5 + 5 + 3 + 3 = 29, a = 12, b = 4, c = 15 (합 96)
    //   아래 pad: a = 16, b = 4, c = 6, s = 3 + 3 + 8 + 8 + 12 + 12 = 46, t = 36 (합 108)
    let px = 120.0;
    let upper_mean = [36.0, 29.0, 12.0, 4.0, 15.0]
        .iter()
        .map(|&a| ecd_of(a, px))
        .sum::<f64>()
        / 5.0;
    let lower_mean = [16.0, 4.0, 6.0, 46.0, 36.0]
        .iter()
        .map(|&a| ecd_of(a, px))
        .sum::<f64>()
        / 5.0;
    assert_some_close(m.upper_mean_ecd_nm, upper_mean);
    assert_some_close(m.lower_mean_ecd_nm, lower_mean);
    assert_eq!((m.upper_ecd_count, m.lower_ecd_count), (5, 5));
    // 아래 pad의 평균 ECD가 더 크므로 D_max = 아래 값. GPD = 30 / D_max.
    assert!(lower_mean > upper_mean);
    assert_some_close(m.d_max_nm, lower_mean);
    assert_some_close(m.gpd, 30.0 / lower_mean);

    // pad별 평균 ECD는 ecd()를 pad 마스크로 부른 값과 같다.
    let e_up = ecd(&labels, &upper, None, &scale).unwrap();
    let e_lo = ecd(&labels, &lower, None, &scale).unwrap();
    assert_eq!(m.upper_mean_ecd_nm, e_up.mean_ecd_nm);
    assert_eq!(m.lower_mean_ecd_nm, e_lo.mean_ecd_nm);
    assert_eq!(
        e_up.grains.iter().map(|g| g.area_px).collect::<Vec<_>>(),
        vec![12, 4, 15, 36, 29] // a, b, c, p, q
    );
    assert_eq!(
        e_lo.grains.iter().map(|g| g.area_px).collect::<Vec<_>>(),
        vec![16, 4, 6, 46, 36] // a, b, c, s, t
    );
}

#[test]
fn minimum_bridge_width_decides_which_crossings_count() {
    let (labels, pair) = map_from(&OFFSET_PADS);
    let line = BondLine::horizontal(8.0);
    let (upper, lower) = split_mask_at_line(&pair, &line).unwrap();
    let scale = Scale {
        px_w_nm: 10.0,
        px_h_nm: 12.0,
    };
    let run =
        |min_nm: f64| bond_metrics(&labels, &upper, &lower, None, &line, &scale, min_nm).unwrap();

    // 최소 폭 0: 넘은 곳은 모두 다리다 -> a, b, c = 4 + 2 + 3 = 9열, BIF = 9/12.
    let m = run(0.0);
    assert_eq!(m.bridges.len(), 3);
    assert!(m.narrow_candidates.is_empty());
    assert_some_close(m.bif, 0.75);
    // b도 걸친 grain이 된다: 위 4, 아래 4로 같으므로 반대쪽은 아래, 깊이 = 2행 = 24 nm.
    let b = &m.straddlers[1];
    assert_eq!(
        (b.label, b.opposite, b.depth_nm),
        (label_of('b'), Side::Lower, 24.0)
    );
    assert_eq!((b.upper_area_px, b.lower_area_px), (4, 4));
    assert_eq!((m.depth_count, m.depth_sum_nm), (3, 84.0));

    // 최소 폭 20 nm(= 2열): b가 정확히 최소 폭이라 다리다.
    assert_eq!(run(20.0).bridges.len(), 3);
    // 20 nm보다 조금 크면 b가 빠진다.
    assert_eq!(run(20.001).bridges.len(), 2);
    // 기본값 40 nm: a(40 nm)만 다리다 -> BIF = 4/12, 걸친 grain은 a 하나.
    let m = run(DEFAULT_MIN_BRIDGE_NM);
    assert_eq!(m.bridges.len(), 1);
    assert_eq!(m.narrow_candidates.len(), 2);
    assert_some_close(m.bif, 4.0 / 12.0);
    assert_eq!((m.depth_count, m.depth_sum_nm), (1, 36.0));
    // 최소 폭이 겹침 구간보다 넓으면 다리가 없다: BIF = 0, GPD는 미산출.
    let m = run(1000.0);
    assert!(m.bridges.is_empty());
    assert_eq!(m.narrow_candidates.len(), 3);
    assert_eq!(m.bif, Some(0.0));
    assert_eq!(
        (m.depth_count, m.depth_sum_nm, m.mean_depth_nm, m.gpd),
        (0, 0.0, None, None)
    );
    // D_max는 다리와 상관없이 나온다.
    assert!(m.d_max_nm.is_some());

    // 단위 환산으로 최소 폭이 아주 조금 크게 들어와도 "정확히 최소 폭"인 다리는 남는다.
    let three_px = 3.0 * (10.0e-9 * 1.0e9);
    assert_eq!(run(three_px * (1.0 + 1e-13)).bridges.len(), 2);
}

#[test]
fn no_straddling_grain_gives_zero_bif_and_no_gpd() {
    // 접합선(y = 4) 위아래의 번호가 모든 열에서 다르다.
    let (labels, pair) = map_from(&[
        "..........",
        ".aaaabbbb.",
        ".aaaabbbb.",
        ".aaaabbbb.",
        ".ccccdddd.",
        ".ccccdddd.",
        ".ccccdddd.",
        "..........",
    ]);
    let line = BondLine::horizontal(4.0);
    let (upper, lower) = split_mask_at_line(&pair, &line).unwrap();
    let scale = Scale {
        px_w_nm: 5.0,
        px_h_nm: 5.0,
    };
    let m = bond_metrics(&labels, &upper, &lower, None, &line, &scale, 0.0).unwrap();
    assert_eq!(m.overlap_cols, 8);
    assert_close(m.overlap_length_nm, 40.0);
    assert!(m.bridges.is_empty() && m.narrow_candidates.is_empty());
    assert_eq!(m.bif, Some(0.0));
    assert!(m.straddlers.is_empty());
    assert_eq!(
        (m.depth_count, m.depth_sum_nm, m.mean_depth_nm),
        (0, 0.0, None)
    );
    // 평균 ECD는 나오지만 걸친 grain이 없으므로 GPD는 미산출이다.
    assert_some_close(m.d_max_nm, ecd_of(12.0, 25.0));
    assert_eq!(m.gpd, None);
}

#[test]
fn grain_with_two_bridges_has_one_depth() {
    // a는 접합선(y = 4)을 두 군데(x = 1..4, x = 6..9)에서 넘는 U자 grain이다.
    // 아래 pad에서는 가운데의 d 때문에 두 갈래로 갈라져 있다.
    let (labels, pair) = map_from(&[
        "..........",
        ".aaaaaaaa.",
        ".aaaaaaaa.",
        ".aaaaaaaa.",
        ".aaaddaaa.",
        ".aaaddaaa.",
        ".aaadddda.",
        ".ddddddda.",
        "..........",
    ]);
    let line = BondLine::horizontal(4.0);
    let (upper, lower) = split_mask_at_line(&pair, &line).unwrap();
    let scale = Scale {
        px_w_nm: 2.0,
        px_h_nm: 3.0,
    };
    let m = bond_metrics(&labels, &upper, &lower, None, &line, &scale, 6.0).unwrap();
    // 겹침 8열(x = 1..9). 다리: a의 x = 1..4(3열, 6 nm), x = 6..9(3열, 6 nm). 가운데 2열은 a 위에 d 아래라 넘지 않는다.
    assert_eq!(m.overlap_cols, 8);
    assert_eq!(
        m.bridges,
        vec![
            Bridge {
                label: 1,
                x_start: 1,
                x_end: 4,
                width_nm: 6.0
            },
            Bridge {
                label: 1,
                x_start: 6,
                x_end: 9,
                width_nm: 6.0
            },
        ]
    );
    assert_some_close(m.bif, 6.0 / 8.0);
    // 걸친 grain은 a 하나이고 깊이도 하나다.
    //   위 넓이 8 x 3 = 24, 아래 넓이 = 왼쪽 갈래 3 x 3 = 9 + 오른쪽 갈래 3 + 3 + 1 + 1 = 8 -> 17
    //   작은 쪽은 아래. 가장 깊은 화소는 (8, 7): 아래로 4행(y = 4..8) -> 4 x 3 = 12 nm
    assert_eq!(m.straddlers.len(), 1);
    let a = &m.straddlers[0];
    assert_eq!((a.label, a.opposite), (1, Side::Lower));
    assert_eq!((a.upper_area_px, a.lower_area_px), (24, 17));
    assert_eq!(a.depth_nm, 12.0);
    assert_eq!((m.depth_count, m.depth_sum_nm), (1, 12.0));
    // 아래 pad의 평균 ECD에서 a의 두 갈래는 한 조각(17화소)으로 센다. d = 2 + 2 + 4 + 7 = 15화소.
    let lower_mean = (ecd_of(17.0, 6.0) + ecd_of(15.0, 6.0)) / 2.0;
    assert_some_close(m.lower_mean_ecd_nm, lower_mean);
    assert_some_close(m.upper_mean_ecd_nm, ecd_of(24.0, 6.0));
    // D_max = 위(24화소 하나)의 ECD, GPD = 12 / D_max
    assert_some_close(m.d_max_nm, ecd_of(24.0, 6.0));
    assert_some_close(m.gpd, 12.0 / ecd_of(24.0, 6.0));
}

/// 기울어진 접합선 y = 4 + 0.25 x를 가진 접합 쌍(20 x 12 영상, pad는 x = 2..18, y = 1..11).
/// 열 x의 가운데에서 접합선은 y = 4.125 + 0.25 x이므로 위쪽 화소 수 s(x) = ceil(3.625 + 0.25 x):
///   x = 2..5 -> 5, x = 6..9 -> 6, x = 10..13 -> 7, x = 14..17 -> 8
///   a/b: x = 2..5. 접합선 위는 a, 아래는 b (넘지 않음)
///   c:   x = 6..9의 모든 행 (위 5행, 아래 5행)
///   d/e: x = 10..13. e가 접합선 위로 1행(y = 6) 올라와 있다
///   f/g: x = 14..17. f가 접합선 아래로 2행(y = 8, 9) 내려와 있다
const TILTED: [&str; 12] = [
    "....................",
    "..aaaaccccddddffff..",
    "..aaaaccccddddffff..",
    "..aaaaccccddddffff..",
    "..aaaaccccddddffff..",
    "..bbbbccccddddffff..",
    "..bbbbcccceeeeffff..",
    "..bbbbcccceeeeffff..",
    "..bbbbcccceeeeffff..",
    "..bbbbcccceeeeffff..",
    "..bbbbcccceeeegggg..",
    "....................",
];

/// `TILTED`의 위 pad 마스크(손으로 그린 것).
const TILTED_UPPER: [&str; 12] = [
    "....................",
    "..aaaaaaaaaaaaaaaa..",
    "..aaaaaaaaaaaaaaaa..",
    "..aaaaaaaaaaaaaaaa..",
    "..aaaaaaaaaaaaaaaa..",
    "......aaaaaaaaaaaa..",
    "..........aaaaaaaa..",
    "..............aaaa..",
    "....................",
    "....................",
    "....................",
    "....................",
];

fn check_tilted(labels: &Labels, upper: &Mask, lower: &Mask, line: &BondLine, mirrored: bool) {
    let scale = Scale {
        px_w_nm: 8.0,
        px_h_nm: 10.0,
    };
    let m = bond_metrics(labels, upper, lower, None, line, &scale, 30.0).unwrap();

    // 접합선이 열 하나를 지나는 길이 = sqrt(8^2 + (0.25 x 10)^2) = sqrt(70.25) nm
    let col = 70.25f64.sqrt();
    assert_close(m.col_length_nm, col);
    // 16열 모두 위아래 화소가 pad 안이다 -> 겹침 길이 16 x sqrt(70.25)
    assert_eq!(m.overlap_cols, 16);
    assert_close(m.overlap_length_nm, 16.0 * col);

    // 다리: c(4열), e(4열), f(4열). 서로 붙어 있어도 번호가 다르면 다른 다리다.
    // 폭 = 4 x sqrt(70.25) = 33.5 nm > 30 nm. a/b의 4열은 넘지 않는다. BIF = 12/16.
    let cols = |x0: usize, x1: usize| {
        if mirrored {
            (20 - x1, 20 - x0)
        } else {
            (x0, x1)
        }
    };
    let mut want = vec![
        (label_of('c'), cols(6, 10)),
        (label_of('e'), cols(10, 14)),
        (label_of('f'), cols(14, 18)),
    ];
    want.sort_by_key(|&(_, (x0, _))| x0);
    assert_eq!(m.bridges.len(), 3);
    for (b, (label, (x0, x1))) in m.bridges.iter().zip(want) {
        assert_eq!((b.label, b.x_start, b.x_end), (label, x0, x1));
        assert_close(b.width_nm, 4.0 * col);
    }
    assert!(m.narrow_candidates.is_empty());
    assert_eq!(m.bridge_cols, 12);
    assert_close(m.bridge_length_nm, 12.0 * col);
    assert_some_close(m.bif, 0.75);

    // 깊이: 접합선에서 세로로 1화소 떨어진 점까지의 수직 거리는 10 x 8 / sqrt(70.25) nm다
    // (물리 좌표에서 접합선의 기울기는 0.25 x 10 / 8 = 0.3125이고, 수직 거리 = 세로 거리 / sqrt(1 + 0.3125^2)).
    let unit = 80.0 / col;
    //   c: 위 4 x 5 = 20, 아래 4 x 5 = 20 -> 같으므로 반대쪽은 아래.
    //      가장 먼 모서리는 화소 (6, 10)의 왼쪽 아래 (6, 11): 세로 거리 11 - (4 + 0.25 x 6) = 5.5
    //   e: 위 4 x 1 = 4, 아래 4 x 4 = 16 -> 반대쪽은 위.
    //      가장 먼 모서리는 화소 (13, 6)의 오른쪽 위 (14, 6): 세로 거리 (4 + 0.25 x 14) - 6 = 1.5
    //   f: 위 4 x 7 = 28, 아래 4 x 2 = 8 -> 반대쪽은 아래.
    //      가장 먼 모서리는 화소 (14, 9)의 왼쪽 아래 (14, 10): 세로 거리 10 - (4 + 0.25 x 14) = 2.5
    let want = [
        (label_of('c'), Side::Lower, 5.5, 20, 20),
        (label_of('e'), Side::Upper, 1.5, 4, 16),
        (label_of('f'), Side::Lower, 2.5, 28, 8),
    ];
    assert_eq!(m.straddlers.len(), 3);
    for (s, (label, side, rows, up_area, lo_area)) in m.straddlers.iter().zip(want) {
        assert_eq!((s.label, s.opposite), (label, side));
        assert_eq!((s.upper_area_px, s.lower_area_px), (up_area, lo_area));
        assert_close(s.depth_nm, rows * unit);
    }
    assert_eq!(m.depth_count, 3);
    assert_close(m.depth_sum_nm, 9.5 * unit);
    assert_some_close(m.mean_depth_nm, 9.5 * unit / 3.0);
    // c의 깊이를 점과 직선 사이의 거리 공식으로 다시 확인한다(물리 좌표, nm).
    // 점 (6 x 8, 11 x 10) = (48, 110), 직선 Y = 40 + 0.3125 X -> |110 - 40 - 15| / sqrt(1 + 0.3125^2)
    assert_close(
        m.straddlers[0].depth_nm,
        55.0 / (1.0f64 + 0.3125 * 0.3125).sqrt(),
    );

    // 평균 ECD(화소 넓이 80 nm^2)
    //   위 pad: a = 4 x 4 = 16, c = 20, d = 4 x 5 = 20, e = 4, f = 28 (합 88)
    //   아래 pad: b = 4 x 6 = 24, c = 20, e = 16, f = 8, g = 4 (합 72)
    let upper_mean = [16.0, 20.0, 20.0, 4.0, 28.0]
        .iter()
        .map(|&a| ecd_of(a, 80.0))
        .sum::<f64>()
        / 5.0;
    let lower_mean = [24.0, 20.0, 16.0, 8.0, 4.0]
        .iter()
        .map(|&a| ecd_of(a, 80.0))
        .sum::<f64>()
        / 5.0;
    assert_some_close(m.upper_mean_ecd_nm, upper_mean);
    assert_some_close(m.lower_mean_ecd_nm, lower_mean);
    assert!(upper_mean > lower_mean);
    assert_some_close(m.d_max_nm, upper_mean);
    assert_some_close(m.gpd, (9.5 * unit / 3.0) / upper_mean);
}

#[test]
fn tilted_bond_line_by_hand() {
    let (labels, pair) = map_from(&TILTED);
    let line = BondLine {
        y0: 4.0,
        slope: 0.25,
    };
    assert_eq!(
        (0..20).map(|x| line.split_row(x, 12)).collect::<Vec<_>>(),
        vec![4, 4, 5, 5, 5, 5, 6, 6, 6, 6, 7, 7, 7, 7, 8, 8, 8, 8, 9, 9]
    );
    let (upper, lower) = split_mask_at_line(&pair, &line).unwrap();
    let (_, want_upper) = map_from(&TILTED_UPPER);
    assert_eq!(upper, want_upper);
    // 위와 아래를 합치면 원래 마스크다.
    let joined: Vec<u8> = upper
        .data
        .iter()
        .zip(&lower.data)
        .map(|(a, b)| a + b)
        .collect();
    assert_eq!(joined, pair.data);
    check_tilted(&labels, &upper, &lower, &line, false);
}

#[test]
fn tilted_bond_line_mirrored_gives_the_same_values() {
    // 좌우를 뒤집으면 접합선은 y = 4 + 0.25 (20 - x) = 9 - 0.25 x가 되고 값은 모두 같아야 한다
    // (기울기가 음수일 때 "먼 쪽 모서리"가 반대편으로 바뀌는 것을 확인한다).
    let mirrored: Vec<String> = TILTED
        .iter()
        .map(|row| row.chars().rev().collect())
        .collect();
    let rows: Vec<&str> = mirrored.iter().map(String::as_str).collect();
    let (labels, pair) = map_from(&rows);
    let line = BondLine {
        y0: 9.0,
        slope: -0.25,
    };
    let (upper, lower) = split_mask_at_line(&pair, &line).unwrap();
    let mirrored_upper: Vec<String> = TILTED_UPPER
        .iter()
        .map(|row| row.chars().rev().collect())
        .collect();
    let rows: Vec<&str> = mirrored_upper.iter().map(String::as_str).collect();
    let (_, want_upper) = map_from(&rows);
    assert_eq!(upper, want_upper);
    check_tilted(&labels, &upper, &lower, &line, true);
}

#[test]
fn bond_line_between_pixel_rows_measures_depth_from_the_true_line() {
    // 접합선이 화소 경계가 아닌 y = 4.25에 있으면 위쪽 화소 수는 그대로 4이고(4행의 중심 4.5가 선 아래),
    // 깊이는 실제 선에서 잰다: 위로 1행(y = 3) 넘어간 e의 깊이는 (4.25 - 3) x px_h.
    let (labels, pair) = map_from(&[
        "..........",
        ".aaaabbbb.",
        ".aaaabbbb.",
        ".aaaaeeee.",
        ".cccceeee.",
        ".cccceeee.",
        ".ccccdddd.",
        "..........",
    ]);
    let line = BondLine::horizontal(4.25);
    let (upper, lower) = split_mask_at_line(&pair, &line).unwrap();
    assert_eq!(upper, rows_of(&pair, 0, 4));
    let scale = Scale {
        px_w_nm: 5.0,
        px_h_nm: 4.0,
    };
    let m = bond_metrics(&labels, &upper, &lower, None, &line, &scale, 15.0).unwrap();
    // e: 위 4 x 1 = 4화소, 아래 4 x 2 = 8화소 -> 반대쪽은 위. 위 가장자리 y = 3까지 4.25 - 3 = 1.25행 = 5 nm
    let e = &m.straddlers[0];
    assert_eq!((e.label, e.opposite), (label_of('e'), Side::Upper));
    assert_close(e.depth_nm, 1.25 * 4.0);
    assert_some_close(m.bif, 0.5);
}

#[test]
fn empty_pads_and_lines_outside_the_image_give_no_values() {
    let (labels, pair) = map_from(&["....", ".ab.", ".ab.", ".cd.", ".cd.", "...."]);
    let scale = Scale {
        px_w_nm: 1.0,
        px_h_nm: 1.0,
    };
    // 접합선이 pad 아래에 있으면 아래 pad가 비어 겹침 구간이 없다: BIF 미산출, GPD 미산출.
    let line = BondLine::horizontal(5.0);
    let (upper, lower) = split_mask_at_line(&pair, &line).unwrap();
    assert!(lower.data.iter().all(|&v| v == 0));
    let m = bond_metrics(&labels, &upper, &lower, None, &line, &scale, 0.0).unwrap();
    assert_eq!((m.overlap_cols, m.overlap_length_nm), (0, 0.0));
    assert_eq!((m.bif, m.gpd, m.lower_mean_ecd_nm), (None, None, None));
    assert!(m.upper_mean_ecd_nm.is_some());
    assert_eq!(m.d_max_nm, m.upper_mean_ecd_nm);

    // 접합선이 영상 위(음수)나 아래(영상 높이 이상)에 있어도 panic하지 않는다.
    for y0 in [-3.0, 0.0, 6.0, 1e12] {
        let line = BondLine::horizontal(y0);
        let (upper, lower) = split_mask_at_line(&pair, &line).unwrap();
        let m = bond_metrics(&labels, &upper, &lower, None, &line, &scale, 0.0).unwrap();
        assert_eq!(m.overlap_cols, 0);
        assert_eq!(m.bif, None);
    }
    // 두 마스크가 모두 비어 있으면 모든 값이 미산출이다.
    let none = Mask::new(4, 6);
    let m = bond_metrics(
        &labels,
        &none,
        &none,
        None,
        &BondLine::horizontal(3.0),
        &scale,
        0.0,
    )
    .unwrap();
    assert_eq!(
        (m.bif, m.gpd, m.d_max_nm, m.depth_count),
        (None, None, None, 0)
    );
}

#[test]
fn cut_mask_and_image_border_remove_grains_from_the_ecd_average() {
    // pad가 영상 왼쪽 테두리에 닿아 있다: a와 c는 잘린 grain이라 평균 ECD에서 빠진다.
    let (labels, pair) = map_from(&[
        "........", "aaabbee.", "aaabbee.", "cccddee.", "cccddff.", "........",
    ]);
    let line = BondLine::horizontal(3.0);
    let (upper, lower) = split_mask_at_line(&pair, &line).unwrap();
    let scale = Scale {
        px_w_nm: 1.0,
        px_h_nm: 1.0,
    };
    let m = bond_metrics(&labels, &upper, &lower, None, &line, &scale, 0.0).unwrap();
    // 위: b = 4, e = 4 (a는 잘림). 아래: d = 4, e = 2, f = 2 (c는 잘림).
    assert_eq!((m.upper_ecd_count, m.lower_ecd_count), (2, 3));
    assert_some_close(m.upper_mean_ecd_nm, ecd_of(4.0, 1.0));
    assert_some_close(
        m.lower_mean_ecd_nm,
        (ecd_of(4.0, 1.0) + 2.0 * ecd_of(2.0, 1.0)) / 3.0,
    );
    // 다리는 e(x = 5..7) 하나: 겹침 7열 가운데 2열.
    assert_some_close(m.bif, 2.0 / 7.0);

    // cut 마스크로 오른쪽 바깥 열(x = 7)을 표시하면 e와 f도 잘린 grain이 된다.
    let mut cut = Mask::new(8, 6);
    for y in 1..5 {
        cut.set(7, y, 1);
    }
    let m = bond_metrics(&labels, &upper, &lower, Some(&cut), &line, &scale, 0.0).unwrap();
    assert_eq!((m.upper_ecd_count, m.lower_ecd_count), (1, 1));
    assert_some_close(m.d_max_nm, ecd_of(4.0, 1.0));
    // BIF와 깊이는 cut 마스크와 상관없다.
    assert_some_close(m.bif, 2.0 / 7.0);
    assert_eq!(m.depth_count, 1);
    // e: 위 4화소, 아래 2화소 -> 반대쪽은 아래, 깊이 1행
    assert_eq!(m.straddlers[0].depth_nm, 1.0);
    assert_some_close(m.gpd, 1.0 / ecd_of(4.0, 1.0));
    // ecd()를 같은 cut 마스크로 부른 값과 같다.
    assert_eq!(
        m.upper_mean_ecd_nm,
        ecd(&labels, &upper, Some(&cut), &scale)
            .unwrap()
            .mean_ecd_nm
    );
}

#[test]
fn cut_labels_gives_upper_and_lower_pieces_different_numbers() {
    let (labels, pair) = map_from(&OFFSET_PADS);
    let line = BondLine::horizontal(8.0);
    let cut = cut_labels_at_line(&labels, &line).unwrap();

    // 원래 번호: a=1, b=2, c=3, p=16, q=17, s=19, t=20.
    // 새 번호는 (원래 번호 오름차순, 위 먼저): a위=1, a아래=2, b위=3, b아래=4, c위=5, c아래=6, p=7, q=8, s=9, t=10
    let want = vec![
        CutPiece {
            source: 1,
            side: Side::Upper,
        },
        CutPiece {
            source: 1,
            side: Side::Lower,
        },
        CutPiece {
            source: 2,
            side: Side::Upper,
        },
        CutPiece {
            source: 2,
            side: Side::Lower,
        },
        CutPiece {
            source: 3,
            side: Side::Upper,
        },
        CutPiece {
            source: 3,
            side: Side::Lower,
        },
        CutPiece {
            source: 16,
            side: Side::Upper,
        },
        CutPiece {
            source: 17,
            side: Side::Upper,
        },
        CutPiece {
            source: 19,
            side: Side::Lower,
        },
        CutPiece {
            source: 20,
            side: Side::Lower,
        },
    ];
    assert_eq!(cut.pieces, want);
    // 화소마다: 0은 0으로 남고, 나머지는 출처가 (원래 번호, 접합선의 어느 쪽)과 맞는다.
    for y in 0..labels.h {
        for x in 0..labels.w {
            let old = labels.get(x, y);
            let new = cut.labels.get(x, y);
            if old == 0 {
                assert_eq!(new, 0);
                continue;
            }
            let piece = cut.pieces[new as usize - 1];
            let side = if y < 8 { Side::Upper } else { Side::Lower };
            assert_eq!(piece, CutPiece { source: old, side });
        }
    }
    // a의 위 조각(8, 7)과 아래 조각(8, 8)은 번호가 다르다.
    assert_eq!((cut.labels.get(8, 7), cut.labels.get(8, 8)), (1, 2));

    // 자른 지도로 재도 pad별 절편과 ECD는 자르지 않은 지도로 잰 것과 같다(영역이 pad 마스크이므로).
    let (upper, lower) = split_mask_at_line(&pair, &line).unwrap();
    let scale = Scale {
        px_w_nm: 10.0,
        px_h_nm: 12.0,
    };
    for pad in [&upper, &lower] {
        let mut lines = test_lines(pad, Dir::Horizontal, 64);
        lines.extend(test_lines(pad, Dir::Vertical, 64));
        let a = intercepts(&labels, pad, None, &scale, &lines, DEFAULT_MIN_RUN_PX).unwrap();
        let b = intercepts(&cut.labels, pad, None, &scale, &lines, DEFAULT_MIN_RUN_PX).unwrap();
        assert_eq!(a, b);
        let ea = ecd(&labels, pad, None, &scale).unwrap();
        let eb = ecd(&cut.labels, pad, None, &scale).unwrap();
        assert_eq!(ea.mean_ecd_nm, eb.mean_ecd_nm);
        assert_eq!(
            ea.grains.iter().map(|g| g.area_px).collect::<Vec<_>>(),
            eb.grains.iter().map(|g| g.area_px).collect::<Vec<_>>()
        );
    }
    // 자른 지도를 접합 쌍 전체로 재면 접합선이 경계가 된다: 다리가 하나도 없다.
    let m = bond_metrics(&cut.labels, &upper, &lower, None, &line, &scale, 0.0).unwrap();
    assert_eq!(m.bif, Some(0.0));
    // 같은 입력이면 같은 번호가 나온다(결정적).
    assert_eq!(cut_labels_at_line(&labels, &line).unwrap(), cut);
}

#[test]
fn cut_labels_handles_huge_label_values() {
    // 번호가 화소 수보다 훨씬 커도(성긴 번호) 할당이 커지지 않고 같은 규칙으로 다시 매긴다.
    let big = 4_000_000_000u32;
    let labels = Labels::from_vec(3, 4, vec![big, big, 7, big, 7, 7, big, 9, 9, 9, 9, 0]).unwrap();
    let cut = cut_labels_at_line(&labels, &BondLine::horizontal(2.0)).unwrap();
    // 원래 번호 오름차순: 7(위), 9(아래), 4e9(위), 4e9(아래)
    assert_eq!(
        cut.pieces,
        vec![
            CutPiece {
                source: 7,
                side: Side::Upper
            },
            CutPiece {
                source: 9,
                side: Side::Lower
            },
            CutPiece {
                source: big,
                side: Side::Upper
            },
            CutPiece {
                source: big,
                side: Side::Lower
            },
        ]
    );
    assert_eq!(cut.labels.data, vec![3, 3, 1, 3, 1, 1, 4, 2, 2, 2, 2, 0]);

    // ecd와 bond_metrics도 큰 번호를 그대로 다룬다.
    let region = Mask::from_vec(3, 4, vec![1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 0]).unwrap();
    let scale = Scale {
        px_w_nm: 1.0,
        px_h_nm: 1.0,
    };
    let e = ecd(&labels, &region, None, &scale).unwrap();
    assert_eq!(
        e.grains
            .iter()
            .map(|g| (g.label, g.area_px))
            .collect::<Vec<_>>(),
        vec![(7, 3), (9, 4), (big, 4)]
    );
    let line = BondLine::horizontal(2.0);
    let (upper, lower) = split_mask_at_line(&region, &line).unwrap();
    let m = bond_metrics(&labels, &upper, &lower, None, &line, &scale, 0.0).unwrap();
    // 열 0에서만 위(4e9)와 아래(4e9)가 같다 -> 다리 1열 / 겹침 3열
    assert_eq!(
        m.bridges,
        vec![Bridge {
            label: big,
            x_start: 0,
            x_end: 1,
            width_nm: 1.0
        }]
    );
    assert_some_close(m.bif, 1.0 / 3.0);
}

#[test]
fn split_masks_always_satisfy_bond_metrics_for_random_lines() {
    // 무작위 접합선으로 가른 마스크는 언제나 bond_metrics의 조건(접합선을 넘지 않음)을 만족하고,
    // 위와 아래를 합치면 원래 마스크가 된다.
    let mut rng = Rng(0xB0D);
    let (labels, pair) = voronoi_rect(90, 70, (5, 4, 85, 66), 110, &mut rng);
    let scale = Scale {
        px_w_nm: 3.0,
        px_h_nm: 3.5,
    };
    for _ in 0..60 {
        let line = BondLine {
            y0: 10.0 + rng.unit() * 50.0,
            slope: (rng.unit() - 0.5) * 0.6,
        };
        let (upper, lower) = split_mask_at_line(&pair, &line).unwrap();
        for i in 0..pair.data.len() {
            assert_eq!(upper.data[i] + lower.data[i], pair.data[i]);
        }
        let m = bond_metrics(&labels, &upper, &lower, None, &line, &scale, 9.0).unwrap();
        // BIF는 0~1이고, 다리 열 수는 겹침 열 수를 넘지 않는다.
        assert!(m.bridge_cols <= m.overlap_cols);
        if let Some(bif) = m.bif {
            assert!((0.0..=1.0).contains(&bif));
        }
        // 깊이는 모두 양수이고, 걸친 grain은 번호 오름차순으로 한 번씩만 나온다.
        assert!(m.straddlers.iter().all(|s| s.depth_nm > 0.0));
        assert!(m.straddlers.windows(2).all(|p| p[0].label < p[1].label));
        assert!(
            m.straddlers
                .iter()
                .all(|s| s.upper_area_px > 0 && s.lower_area_px > 0)
        );
        // 다리 폭은 열 수 x 열 길이이고 최소 폭 이상이다.
        for b in &m.bridges {
            assert_close(b.width_nm, (b.x_end - b.x_start) as f64 * m.col_length_nm);
            assert!(b.width_nm >= 9.0 * (1.0 - 1e-9));
        }
        for b in &m.narrow_candidates {
            assert!(b.width_nm < 9.0);
        }
        // 자른 번호 지도의 조각 수 = 위 pad에 있는 번호 수 + 아래 pad에 있는 번호 수.
        let cut = cut_labels_at_line(&labels, &line).unwrap();
        let up = ecd(&labels, &upper, None, &scale).unwrap();
        let lo = ecd(&labels, &lower, None, &scale).unwrap();
        assert_eq!(cut.pieces.len(), up.grains.len() + lo.grains.len());
    }
}

#[test]
fn bond_errors() {
    let (labels, pair) = map_from(&OFFSET_PADS);
    let line = BondLine::horizontal(8.0);
    let (upper, lower) = split_mask_at_line(&pair, &line).unwrap();
    let scale = Scale {
        px_w_nm: 10.0,
        px_h_nm: 12.0,
    };
    let ok = |r: Result<_, MeasureError>| r.map(|_: pg_measure::BondMetrics| ());

    // 위·아래 마스크를 바꿔 넣으면 접합선을 넘는다는 오류가 난다.
    // 행 우선으로 처음 걸리는 화소는 "아래 pad 마스크"로 넣은 진짜 위 pad의 왼쪽 위 (4, 2)다.
    assert_eq!(
        ok(bond_metrics(
            &labels, &lower, &upper, None, &line, &scale, 30.0
        )),
        Err(MeasureError::MaskCrossesLine {
            side: Side::Lower,
            x: 4,
            y: 2
        })
    );
    // 접합선을 한 행 올리면 위 마스크의 맨 아래 행이 접합선을 넘는다.
    assert_eq!(
        ok(bond_metrics(
            &labels,
            &upper,
            &lower,
            None,
            &BondLine::horizontal(7.0),
            &scale,
            30.0
        )),
        Err(MeasureError::MaskCrossesLine {
            side: Side::Upper,
            x: 4,
            y: 7
        })
    );
    // 마스크 안에 번호 0이 있으면 오류.
    let mut holed = labels.clone();
    holed.set(10, 9, 0);
    assert_eq!(
        ok(bond_metrics(
            &holed, &upper, &lower, None, &line, &scale, 30.0
        )),
        Err(MeasureError::ZeroLabelInRegion { x: 10, y: 9 })
    );
    // 크기가 다른 마스크.
    let small = Mask::new(29, 16);
    assert_eq!(
        ok(bond_metrics(
            &labels, &small, &lower, None, &line, &scale, 30.0
        )),
        Err(MeasureError::SizeMismatch {
            name: "위 pad 마스크",
            expected: (30, 16),
            actual: (29, 16)
        })
    );
    assert!(matches!(
        ok(bond_metrics(
            &labels, &upper, &small, None, &line, &scale, 30.0
        )),
        Err(MeasureError::SizeMismatch {
            name: "아래 pad 마스크",
            ..
        })
    ));
    assert!(matches!(
        ok(bond_metrics(
            &labels,
            &upper,
            &lower,
            Some(&small),
            &line,
            &scale,
            30.0
        )),
        Err(MeasureError::SizeMismatch {
            name: "cut 마스크",
            ..
        })
    ));
    // 최소 다리 폭이 음수이거나 수가 아니면 오류.
    for bad in [-1.0, f64::NAN, f64::INFINITY] {
        assert!(matches!(
            ok(bond_metrics(
                &labels, &upper, &lower, None, &line, &scale, bad
            )),
            Err(MeasureError::BadMinBridge { .. })
        ));
    }
    // 접합선 값이 수가 아니거나 기울기가 너무 크면 오류.
    for bad in [
        BondLine {
            y0: f64::NAN,
            slope: 0.0,
        },
        BondLine {
            y0: 8.0,
            slope: f64::NAN,
        },
        BondLine {
            y0: 8.0,
            slope: 1.5,
        },
        BondLine {
            y0: f64::INFINITY,
            slope: 0.0,
        },
    ] {
        assert!(matches!(
            ok(bond_metrics(
                &labels, &upper, &lower, None, &bad, &scale, 30.0
            )),
            Err(MeasureError::BadBondLine { .. })
        ));
        assert!(matches!(
            split_mask_at_line(&pair, &bad),
            Err(MeasureError::BadBondLine { .. })
        ));
        assert!(matches!(
            cut_labels_at_line(&labels, &bad),
            Err(MeasureError::BadBondLine { .. })
        ));
    }
    // 화소 크기가 올바르지 않으면 오류.
    let bad_scale = Scale {
        px_w_nm: 0.0,
        px_h_nm: 12.0,
    };
    assert!(matches!(
        ok(bond_metrics(
            &labels, &upper, &lower, None, &line, &bad_scale, 30.0
        )),
        Err(MeasureError::BadScale { .. })
    ));
    // 크기 0인 영상.
    let empty_mask = Mask {
        w: 0,
        h: 0,
        data: vec![],
    };
    let empty_labels = Labels {
        w: 0,
        h: 0,
        data: vec![],
    };
    assert_eq!(
        split_mask_at_line(&empty_mask, &line),
        Err(MeasureError::EmptyImage {
            name: "pad 마스크"
        })
    );
    assert_eq!(
        cut_labels_at_line(&empty_labels, &line),
        Err(MeasureError::EmptyImage {
            name: "번호 지도"
        })
    );
    assert_eq!(
        ok(bond_metrics(
            &empty_labels,
            &empty_mask,
            &empty_mask,
            None,
            &line,
            &scale,
            30.0
        )),
        Err(MeasureError::EmptyImage {
            name: "번호 지도"
        })
    );
}
