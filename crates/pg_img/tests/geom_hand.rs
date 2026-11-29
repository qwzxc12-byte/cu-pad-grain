//! 손으로 답을 구할 수 있는 다각형(직사각형, 사다리꼴, ㄱ자, 오목)에서 넓이·칠한 화소 수·단면 구간·가르기 결과가
//! 정확히 맞는지 본다. 기대값은 모두 주석에 적은 손 계산에서 나왔다.

mod common;

use common::{art, count};
use pg_img::Mask;
use pg_img::geom::{LineY, Polygon, Pt, Run, Span};

/// 꼭짓점 목록이 돌려 맞추면 같은지(시작점만 다른 같은 다각형인지).
fn same_ring(poly: &Polygon, want: &[(f64, f64)]) -> bool {
    let n = poly.pts.len();
    n == want.len()
        && (0..n).any(|s| (0..n).all(|i| poly.pts[(s + i) % n] == Pt::new(want[i].0, want[i].1)))
}

fn spans(list: &[(f64, f64)]) -> Vec<Span> {
    list.iter().map(|&(lo, hi)| Span { lo, hi }).collect()
}

/// 행마다 (첫 열, 끝 다음 열) 목록으로 기대 마스크를 만든다.
fn mask_from_runs(w: usize, h: usize, runs: &[(usize, usize, usize)]) -> Mask {
    let mut m = Mask::new(w, h);
    for &(y, x0, x1) in runs {
        for x in x0..x1 {
            m.set(x, y, 1);
        }
    }
    m
}

/// 두 조각 마스크가 겹치지 않고 합치면 전체가 되는지.
fn assert_partition(whole: &Mask, parts: &[&Mask]) {
    for i in 0..whole.data.len() {
        let sum: u32 = parts.iter().map(|m| u32::from(m.data[i])).sum();
        assert_eq!(
            sum,
            u32::from(whole.data[i]),
            "화소 {i}: 조각들의 합이 전체와 다릅니다"
        );
    }
}

#[test]
fn integer_rectangle() {
    // (2,1)-(7,4): 폭 5, 높이 3 → 넓이 15. 화소 중심이 안인 화소는 열 2~6, 행 1~3 → 15개.
    let r = Polygon::rect(2.0, 1.0, 7.0, 4.0);
    assert_eq!(r.signed_area(), 15.0);
    assert_eq!(r.perimeter(), 16.0);
    let m = r.rasterize(10, 6).unwrap();
    assert_eq!(
        m,
        mask_from_runs(10, 6, &[(1, 2, 7), (2, 2, 7), (3, 2, 7)]),
        "\n{}",
        art(&m)
    );
    assert_eq!(count(&m), 15);
    assert_eq!(
        r.pixel_runs(10, 6).unwrap(),
        vec![
            Run { y: 1, x0: 2, x1: 7 },
            Run { y: 2, x0: 2, x1: 7 },
            Run { y: 3, x0: 2, x1: 7 }
        ]
    );
    assert_eq!(r.row_spans(2.5), spans(&[(2.0, 7.0)]));
    assert_eq!(r.col_spans(3.5), spans(&[(1.0, 4.0)]));
    assert_eq!(r.row_spans(0.5), spans(&[]));
    assert_eq!(r.col_spans(7.5), spans(&[]));

    // y = 2에서 가르면 위 5x1, 아래 5x2.
    let (up, down) = r.split_by_line(&LineY::horizontal(2.0)).unwrap();
    assert_eq!((up.len(), down.len()), (1, 1));
    assert!(
        same_ring(&up[0], &[(2.0, 1.0), (7.0, 1.0), (7.0, 2.0), (2.0, 2.0)]),
        "{:?}",
        up[0]
    );
    assert!(
        same_ring(&down[0], &[(7.0, 2.0), (7.0, 4.0), (2.0, 4.0), (2.0, 2.0)]),
        "{:?}",
        down[0]
    );
    assert_eq!((up[0].signed_area(), down[0].signed_area()), (5.0, 10.0));
    let (mu, md) = (
        up[0].rasterize(10, 6).unwrap(),
        down[0].rasterize(10, 6).unwrap(),
    );
    assert_eq!((count(&mu), count(&md)), (5, 10));
    assert_partition(&m, &[&mu, &md]);
}

#[test]
fn fractional_rectangle_and_clipping() {
    // (1.2, 0.7)-(5.6, 3.3): 넓이 4.4 x 2.6 = 11.44.
    // 중심 x가 [1.2, 5.6)에 드는 열: 1.5, 2.5, 3.5, 4.5, 5.5 → 5열. 중심 y가 [0.7, 3.3)에 드는 행: 1.5, 2.5 → 2행.
    let r = Polygon::rect(1.2, 0.7, 5.6, 3.3);
    assert!((r.area() - 11.44).abs() < 1e-12);
    let m = r.rasterize(8, 5).unwrap();
    assert_eq!(
        m,
        mask_from_runs(8, 5, &[(1, 1, 6), (2, 1, 6)]),
        "\n{}",
        art(&m)
    );
    assert_eq!(r.row_spans(1.5), spans(&[(1.2, 5.6)]));
    assert_eq!(r.col_spans(2.0), spans(&[(0.7, 3.3)]));

    // 영상 밖으로 나간 부분은 잘린다.
    let left_top = Polygon::rect(-3.0, -2.0, 4.0, 3.0).rasterize(6, 5).unwrap();
    assert_eq!(
        left_top,
        mask_from_runs(6, 5, &[(0, 0, 4), (1, 0, 4), (2, 0, 4)])
    );
    let right_bottom = Polygon::rect(4.0, 3.0, 100.0, 100.0)
        .rasterize(6, 5)
        .unwrap();
    assert_eq!(right_bottom, mask_from_runs(6, 5, &[(3, 4, 6), (4, 4, 6)]));
    assert_eq!(
        count(
            &Polygon::rect(10.0, 10.0, 20.0, 20.0)
                .rasterize(6, 5)
                .unwrap()
        ),
        0
    );
    assert_eq!(
        count(
            &Polygon::rect(-5.0, -5.0, 50.0, 50.0)
                .rasterize(6, 5)
                .unwrap()
        ),
        30
    );
    assert_eq!(
        Polygon::rect(-5.0, -5.0, 50.0, 50.0)
            .pixel_runs(6, 5)
            .unwrap()
            .len(),
        5
    );
}

#[test]
fn trapezoid_with_slanted_walls() {
    // 윗변 (4,2)-(12,2), 아랫변 (2,10)-(14,10): 넓이 (8 + 12) / 2 x 8 = 80.
    // 왼쪽 벽은 y가 1 늘 때 x가 0.25 줄고 오른쪽 벽은 0.25 는다.
    // 행 j(중심 y = j + 0.5)에서 왼쪽 교점 4 - 0.25(j - 1.5), 오른쪽 교점 12 + 0.25(j - 1.5):
    //   j=2: 3.875~12.125 → 열 4..12 (8개)     j=3: 3.625~12.375 → 열 4..12 (8개)
    //   j=4: 3.375~12.625 → 열 3..13 (10개)    j=5: 3.125~12.875 → 열 3..13 (10개)
    //   j=6: 2.875~13.125 → 열 3..13 (10개)    j=7: 2.625~13.375 → 열 3..13 (10개)
    //   j=8: 2.375~13.625 → 열 2..14 (12개)    j=9: 2.125~13.875 → 열 2..14 (12개)
    let t = Polygon::from_xy(&[(4.0, 2.0), (12.0, 2.0), (14.0, 10.0), (2.0, 10.0)]);
    assert_eq!(t.signed_area(), 80.0);
    assert!(t.is_simple());
    let rows = [
        (2, 4, 12),
        (3, 4, 12),
        (4, 3, 13),
        (5, 3, 13),
        (6, 3, 13),
        (7, 3, 13),
        (8, 2, 14),
        (9, 2, 14),
    ];
    let m = t.rasterize(16, 12).unwrap();
    assert_eq!(m, mask_from_runs(16, 12, &rows), "\n{}", art(&m));
    assert_eq!(count(&m), 80);
    let runs: Vec<Run> = rows.iter().map(|&(y, x0, x1)| Run { y, x0, x1 }).collect();
    assert_eq!(t.pixel_runs(16, 12).unwrap(), runs);

    // 단면: 높이 6에서 폭 10(3~13), 맨 위 변에서는 윗변 그대로, 맨 아래 변에서는 없음.
    assert_eq!(t.row_spans(6.0), spans(&[(3.0, 13.0)]));
    assert_eq!(t.row_spans(2.0), spans(&[(4.0, 12.0)]));
    assert_eq!(t.row_spans(9.5), spans(&[(2.125, 13.875)]));
    assert_eq!(t.row_spans(10.0), spans(&[]));
    assert_eq!(t.col_spans(8.0), spans(&[(2.0, 10.0)]));
    assert_eq!(t.col_spans(3.0), spans(&[(6.0, 10.0)]));
    assert_eq!(t.col_spans(13.0), spans(&[(6.0, 10.0)]));
    assert_eq!(t.col_spans(1.0), spans(&[]));

    // y = 6에서 가르면 위 (8 + 10) / 2 x 4 = 36, 아래 (10 + 12) / 2 x 4 = 44.
    let (up, down) = t.split_by_line(&LineY::horizontal(6.0)).unwrap();
    assert_eq!((up.len(), down.len()), (1, 1));
    assert!(
        same_ring(&up[0], &[(4.0, 2.0), (12.0, 2.0), (13.0, 6.0), (3.0, 6.0)]),
        "{:?}",
        up[0]
    );
    assert!(
        same_ring(
            &down[0],
            &[(13.0, 6.0), (14.0, 10.0), (2.0, 10.0), (3.0, 6.0)]
        ),
        "{:?}",
        down[0]
    );
    assert_eq!((up[0].signed_area(), down[0].signed_area()), (36.0, 44.0));
    let (mu, md) = (
        up[0].rasterize(16, 12).unwrap(),
        down[0].rasterize(16, 12).unwrap(),
    );
    assert_eq!((count(&mu), count(&md)), (36, 44));
    assert_partition(&m, &[&mu, &md]);
}

#[test]
fn square_cut_by_slanted_line() {
    // 정사각형 (0,0)-(8,8)을 y = 2 + 0.5x로 가른다. 선은 왼쪽 벽을 (0,2), 오른쪽 벽을 (8,6)에서 지난다.
    // 위 조각: 사다리꼴 (0,0),(8,0),(8,6),(0,2) → 넓이 (2 + 6) / 2 x 8 = 32. 아래 조각도 32.
    // 위 조각의 화소: 행 0, 1은 8개씩. 행 j >= 2에서 선의 x는 2(j + 0.5) - 4 = 2j - 3이고 그 오른쪽이 위다.
    //   j=2: x >= 1 → 열 1..8 (7개), j=3: x >= 3 → 5개, j=4: x >= 5 → 3개, j=5: x >= 7 → 1개. 합 16+7+5+3+1 = 32.
    let sq = Polygon::rect(0.0, 0.0, 8.0, 8.0);
    let line = LineY::new(2.0, 0.5);
    let (up, down) = sq.split_by_line(&line).unwrap();
    assert_eq!((up.len(), down.len()), (1, 1));
    assert!(
        same_ring(&up[0], &[(0.0, 0.0), (8.0, 0.0), (8.0, 6.0), (0.0, 2.0)]),
        "{:?}",
        up[0]
    );
    assert!(
        same_ring(&down[0], &[(8.0, 6.0), (8.0, 8.0), (0.0, 8.0), (0.0, 2.0)]),
        "{:?}",
        down[0]
    );
    assert_eq!((up[0].signed_area(), down[0].signed_area()), (32.0, 32.0));
    let mu = up[0].rasterize(8, 8).unwrap();
    let want = mask_from_runs(
        8,
        8,
        &[
            (0, 0, 8),
            (1, 0, 8),
            (2, 1, 8),
            (3, 3, 8),
            (4, 5, 8),
            (5, 7, 8),
        ],
    );
    assert_eq!(mu, want, "\n{}", art(&mu));
    let md = down[0].rasterize(8, 8).unwrap();
    assert_eq!((count(&mu), count(&md)), (32, 32));
    assert_partition(&sq.rasterize(8, 8).unwrap(), &[&mu, &md]);
    // 마스크를 같은 선으로 나눠도 같은 결과가 나온다.
    let (su, sd) = pg_img::ops::split_mask_by_line(&sq.rasterize(8, 8).unwrap(), &line).unwrap();
    assert_eq!((su, sd), (mu, md));
}

#[test]
fn giyeok_shape() {
    // ㄱ자: 위 막대 (1,1)-(9,4) [8x3 = 24]와 오른쪽 기둥 (6,4)-(9,9) [3x5 = 15] → 넓이 39.
    let g = Polygon::from_xy(&[
        (1.0, 1.0),
        (9.0, 1.0),
        (9.0, 9.0),
        (6.0, 9.0),
        (6.0, 4.0),
        (1.0, 4.0),
    ]);
    assert_eq!(g.signed_area(), 39.0);
    assert_eq!(g.perimeter(), 32.0);
    assert!(g.is_simple());
    let m = g.rasterize(10, 10).unwrap();
    let want = mask_from_runs(
        10,
        10,
        &[
            (1, 1, 9),
            (2, 1, 9),
            (3, 1, 9),
            (4, 6, 9),
            (5, 6, 9),
            (6, 6, 9),
            (7, 6, 9),
            (8, 6, 9),
        ],
    );
    assert_eq!(m, want, "\n{}", art(&m));
    assert_eq!(count(&m), 39);

    assert_eq!(g.row_spans(2.5), spans(&[(1.0, 9.0)]));
    assert_eq!(g.row_spans(6.5), spans(&[(6.0, 9.0)]));
    assert_eq!(g.row_spans(1.0), spans(&[(1.0, 9.0)]));
    // 안쪽 가로 변(y = 4)과 겹치는 높이에서는 바로 아래쪽(기둥)의 단면이 나온다.
    assert_eq!(g.row_spans(4.0), spans(&[(6.0, 9.0)]));
    assert_eq!(g.row_spans(9.0), spans(&[]));
    assert_eq!(g.col_spans(3.5), spans(&[(1.0, 4.0)]));
    assert_eq!(g.col_spans(7.5), spans(&[(1.0, 9.0)]));
    assert_eq!(g.col_spans(1.0), spans(&[(1.0, 4.0)]));
    // 안쪽 세로 변(x = 6)과 겹치는 자리에서는 바로 오른쪽(기둥)의 단면이 나온다.
    assert_eq!(g.col_spans(6.0), spans(&[(1.0, 9.0)]));
    assert_eq!(g.col_spans(9.0), spans(&[]));

    // y = 4(안쪽 변과 겹치는 선)에서 가르면 막대와 기둥으로 나뉜다.
    let (up, down) = g.split_by_line(&LineY::horizontal(4.0)).unwrap();
    assert_eq!((up.len(), down.len()), (1, 1));
    assert!(
        same_ring(&up[0], &[(1.0, 1.0), (9.0, 1.0), (9.0, 4.0), (1.0, 4.0)]),
        "{:?}",
        up[0]
    );
    assert!(
        same_ring(&down[0], &[(9.0, 4.0), (9.0, 9.0), (6.0, 9.0), (6.0, 4.0)]),
        "{:?}",
        down[0]
    );
    assert_eq!((up[0].signed_area(), down[0].signed_area()), (24.0, 15.0));

    // y = 6에서 가르면 위는 ㄱ자(넓이 24 + 3x2 = 30), 아래는 기둥의 나머지(3x3 = 9).
    let (up, down) = g.split_by_line(&LineY::horizontal(6.0)).unwrap();
    assert_eq!((up.len(), down.len()), (1, 1));
    assert!(
        same_ring(
            &up[0],
            &[
                (1.0, 1.0),
                (9.0, 1.0),
                (9.0, 6.0),
                (6.0, 6.0),
                (6.0, 4.0),
                (1.0, 4.0)
            ]
        ),
        "{:?}",
        up[0]
    );
    assert!(
        same_ring(&down[0], &[(9.0, 6.0), (9.0, 9.0), (6.0, 9.0), (6.0, 6.0)]),
        "{:?}",
        down[0]
    );
    assert_eq!((up[0].signed_area(), down[0].signed_area()), (30.0, 9.0));
    let (mu, md) = (
        up[0].rasterize(10, 10).unwrap(),
        down[0].rasterize(10, 10).unwrap(),
    );
    assert_eq!((count(&mu), count(&md)), (30, 9));
    assert_partition(&m, &[&mu, &md]);

    // y = 2에서 가르면 위는 막대의 윗부분(8x1), 아래는 ㄱ자의 나머지(31).
    let (up, down) = g.split_by_line(&LineY::horizontal(2.0)).unwrap();
    assert_eq!((up[0].signed_area(), down[0].signed_area()), (8.0, 31.0));
    assert_eq!(down[0].len(), 6);
}

#[test]
fn concave_u_shape_splits_into_several_pieces() {
    // 凹자: 10x8 사각형의 위쪽 가운데에서 폭 4(x 3~7), 깊이 5(y 0~5)를 파냈다. 넓이 80 - 20 = 60.
    let u = Polygon::from_xy(&[
        (0.0, 0.0),
        (3.0, 0.0),
        (3.0, 5.0),
        (7.0, 5.0),
        (7.0, 0.0),
        (10.0, 0.0),
        (10.0, 8.0),
        (0.0, 8.0),
    ]);
    assert_eq!(u.signed_area(), 60.0);
    assert!(u.is_simple());
    let m = u.rasterize(10, 8).unwrap();
    let mut rows = Vec::new();
    for y in 0..5 {
        rows.push((y, 0, 3));
        rows.push((y, 7, 10));
    }
    for y in 5..8 {
        rows.push((y, 0, 10));
    }
    assert_eq!(m, mask_from_runs(10, 8, &rows), "\n{}", art(&m));
    assert_eq!(count(&m), 60);
    // 한 행에 묶음이 둘 나오는 경우
    let runs = u.pixel_runs(10, 8).unwrap();
    assert_eq!(
        &runs[..2],
        &[
            Run { y: 0, x0: 0, x1: 3 },
            Run {
                y: 0,
                x0: 7,
                x1: 10
            }
        ]
    );
    assert_eq!(runs.len(), 13);
    assert_eq!(runs.iter().map(Run::pixels).sum::<usize>(), 60);

    assert_eq!(u.row_spans(1.5), spans(&[(0.0, 3.0), (7.0, 10.0)]));
    assert_eq!(u.row_spans(6.5), spans(&[(0.0, 10.0)]));
    assert_eq!(
        u.row_spans(5.0),
        spans(&[(0.0, 10.0)]),
        "파인 바닥과 겹치는 높이에서는 바로 아래의 단면"
    );
    assert_eq!(u.col_spans(5.0), spans(&[(5.0, 8.0)]));
    assert_eq!(u.col_spans(1.5), spans(&[(0.0, 8.0)]));
    assert_eq!(
        u.col_spans(3.0),
        spans(&[(5.0, 8.0)]),
        "왼쪽 다리의 오른쪽 벽에서는 바로 오른쪽(파인 곳)의 단면"
    );
    assert_eq!(u.col_spans(7.0), spans(&[(0.0, 8.0)]));

    // y = 3: 위쪽은 두 다리의 윗부분(3x3씩), 아래쪽은 나머지 하나(60 - 18 = 42).
    let (up, down) = u.split_by_line(&LineY::horizontal(3.0)).unwrap();
    assert_eq!((up.len(), down.len()), (2, 1));
    assert!(
        same_ring(&up[0], &[(0.0, 0.0), (3.0, 0.0), (3.0, 3.0), (0.0, 3.0)]),
        "{:?}",
        up[0]
    );
    assert!(
        same_ring(&up[1], &[(7.0, 0.0), (10.0, 0.0), (10.0, 3.0), (7.0, 3.0)]),
        "{:?}",
        up[1]
    );
    assert!(
        same_ring(
            &down[0],
            &[
                (3.0, 3.0),
                (3.0, 5.0),
                (7.0, 5.0),
                (7.0, 3.0),
                (10.0, 3.0),
                (10.0, 8.0),
                (0.0, 8.0),
                (0.0, 3.0)
            ]
        ),
        "{:?}",
        down[0]
    );
    assert_eq!(
        (
            up[0].signed_area(),
            up[1].signed_area(),
            down[0].signed_area()
        ),
        (9.0, 9.0, 42.0)
    );
    let masks: Vec<Mask> = up
        .iter()
        .chain(&down)
        .map(|p| p.rasterize(10, 8).unwrap())
        .collect();
    assert_eq!(masks.iter().map(count).collect::<Vec<_>>(), vec![9, 9, 42]);
    assert_partition(&m, &masks.iter().collect::<Vec<_>>());

    // y = 5(파인 바닥과 겹치는 선): 위쪽은 두 다리(3x5씩), 아래쪽은 10x3 직사각형 하나.
    let (up, down) = u.split_by_line(&LineY::horizontal(5.0)).unwrap();
    assert_eq!((up.len(), down.len()), (2, 1));
    assert!(
        same_ring(&up[0], &[(0.0, 0.0), (3.0, 0.0), (3.0, 5.0), (0.0, 5.0)]),
        "{:?}",
        up[0]
    );
    assert!(
        same_ring(&up[1], &[(7.0, 0.0), (10.0, 0.0), (10.0, 5.0), (7.0, 5.0)]),
        "{:?}",
        up[1]
    );
    assert!(
        same_ring(
            &down[0],
            &[(10.0, 5.0), (10.0, 8.0), (0.0, 8.0), (0.0, 5.0)]
        ),
        "{:?}",
        down[0]
    );

    // y = 6: 위쪽은 凹자 하나(60 - 20 = 40), 아래쪽은 10x2 하나.
    let (up, down) = u.split_by_line(&LineY::horizontal(6.0)).unwrap();
    assert_eq!((up.len(), down.len()), (1, 1));
    assert_eq!((up[0].signed_area(), down[0].signed_area()), (40.0, 20.0));
    assert_eq!(up[0].len(), 8);
}

#[test]
fn comb_splits_into_three_teeth() {
    // 빗: 위 막대 14x2 = 28, 아래로 내려온 이빨 셋(폭 2, 길이 4) = 24 → 넓이 52.
    let c = Polygon::from_xy(&[
        (0.0, 0.0),
        (14.0, 0.0),
        (14.0, 6.0),
        (12.0, 6.0),
        (12.0, 2.0),
        (8.0, 2.0),
        (8.0, 6.0),
        (6.0, 6.0),
        (6.0, 2.0),
        (2.0, 2.0),
        (2.0, 6.0),
        (0.0, 6.0),
    ]);
    assert_eq!(c.signed_area(), 52.0);
    assert!(c.is_simple());
    let m = c.rasterize(14, 6).unwrap();
    assert_eq!(count(&m), 52);
    assert_eq!(
        c.row_spans(4.5),
        spans(&[(0.0, 2.0), (6.0, 8.0), (12.0, 14.0)])
    );
    assert_eq!(c.row_spans(1.5), spans(&[(0.0, 14.0)]));

    // y = 4: 위쪽은 막대 + 이빨 윗부분(28 + 3x4 = 40) 하나, 아래쪽은 이빨 끝 셋(2x2씩). 왼쪽 조각부터 놓인다.
    for poly in [c.clone(), c.reversed()] {
        let (up, down) = poly.split_by_line(&LineY::horizontal(4.0)).unwrap();
        assert_eq!((up.len(), down.len()), (1, 3));
        assert_eq!(up[0].area(), 40.0);
        assert_eq!(up[0].len(), 12);
        let x0: Vec<f64> = down.iter().map(|p| p.bbox().unwrap().x0).collect();
        assert_eq!(x0, vec![0.0, 6.0, 12.0]);
        for d in &down {
            assert_eq!(d.area(), 4.0);
            assert_eq!(d.len(), 4);
            assert_eq!(d.signed_area().signum(), poly.signed_area().signum());
        }
        let masks: Vec<Mask> = up
            .iter()
            .chain(&down)
            .map(|p| p.rasterize(14, 6).unwrap())
            .collect();
        assert_eq!(
            masks.iter().map(count).collect::<Vec<_>>(),
            vec![40, 4, 4, 4]
        );
        assert_partition(&m, &masks.iter().collect::<Vec<_>>());
    }
    assert!(same_ring(
        &c.split_by_line(&LineY::horizontal(4.0)).unwrap().1[1],
        &[(8.0, 4.0), (8.0, 6.0), (6.0, 6.0), (6.0, 4.0)]
    ));
}

#[test]
fn two_triangles_share_the_diagonal_without_gap_or_overlap() {
    // 8x8 정사각형을 대각선 (8,0)-(0,8)으로 나눈 두 삼각형. 넓이는 32씩.
    // 행 j에서 대각선의 x는 7.5 - j. 왼쪽 위 삼각형은 중심이 그보다 왼쪽인 화소 7 - j개(합 28),
    // 오른쪽 아래 삼각형은 나머지 j + 1개(합 36). 대각선 위에 중심이 놓이는 화소는 없지만,
    // 놓이더라도 경계 규칙에 따라 한쪽에만 들어간다.
    let a = Polygon::from_xy(&[(0.0, 0.0), (8.0, 0.0), (0.0, 8.0)]);
    let b = Polygon::from_xy(&[(8.0, 0.0), (8.0, 8.0), (0.0, 8.0)]);
    assert_eq!((a.signed_area(), b.signed_area()), (32.0, 32.0));
    let (ma, mb) = (a.rasterize(8, 8).unwrap(), b.rasterize(8, 8).unwrap());
    for j in 0..8 {
        assert_eq!(
            ma.row(j).iter().map(|&v| usize::from(v)).sum::<usize>(),
            7 - j,
            "행 {j}"
        );
        assert_eq!(
            mb.row(j).iter().map(|&v| usize::from(v)).sum::<usize>(),
            j + 1,
            "행 {j}"
        );
    }
    assert_eq!((count(&ma), count(&mb)), (28, 36));
    assert_partition(
        &Polygon::rect(0.0, 0.0, 8.0, 8.0).rasterize(8, 8).unwrap(),
        &[&ma, &mb],
    );
    assert_eq!(a.row_spans(2.0), spans(&[(0.0, 6.0)]));
    assert_eq!(a.col_spans(2.0), spans(&[(0.0, 6.0)]));
    assert_eq!(b.row_spans(2.0), spans(&[(6.0, 8.0)]));

    // 꼭짓점이 화소 중심에 놓인 마름모: (4.5, 1.5), (7.5, 4.5), (4.5, 7.5), (1.5, 4.5). 넓이 18.
    // 행 j(1..=6)에서 중심 y까지의 세로 거리 d = |j - 4|, 안인 x 구간은 [1.5 + d, 7.5 - d).
    // 왼쪽 경계 위의 중심은 안, 오른쪽 경계 위의 중심은 밖이므로 화소는 열 1+d .. 7-d → 6 - 2d개.
    // 맨 위 꼭짓점 행(j = 1)에서는 d = 3이라 0개, 맨 아래 꼭짓점 행(j = 7)은 반열린 구간 밖이다.
    let d = Polygon::from_xy(&[(4.5, 1.5), (7.5, 4.5), (4.5, 7.5), (1.5, 4.5)]);
    assert_eq!(d.signed_area(), 18.0);
    let md = d.rasterize(9, 9).unwrap();
    let want = mask_from_runs(
        9,
        9,
        &[(2, 3, 5), (3, 2, 6), (4, 1, 7), (5, 2, 6), (6, 3, 5)],
    );
    assert_eq!(md, want, "\n{}", art(&md));
    assert_eq!(count(&md), 18);
}

#[test]
fn pixel_centers_exactly_on_the_cut_line() {
    // 화소 중심이 가르는 선 위에 정확히 놓일 때의 규칙을 고정한다.
    // - 조각을 칠할 때: 경계 규칙(왼쪽 경계는 안, 오른쪽 경계는 밖 / 가로 변은 위쪽 경계가 안)을 따른다.
    //   그래서 가로선과 오른쪽 위로 올라가는 선(slope < 0)에서는 아래 조각에, 오른쪽 아래로 내려가는 선
    //   (slope > 0)에서는 위 조각에 들어간다. 어느 경우든 한 조각에만 들어간다.
    // - 마스크를 선으로 나눌 때(split_mask_by_line): 늘 아래쪽에 넣는다.
    let square = Polygon::rect(0.0, 0.0, 8.0, 8.0);
    let full = square.rasterize(8, 8).unwrap();
    assert_eq!(count(&full), 64);
    // (선, 선 위에 놓인 화소 중심의 수, 그 화소들이 위 조각에 들어가는지)
    let cases = [
        (LineY::new(0.0, 1.0), 8, true),    // y = x: 대각선의 중심 8개
        (LineY::new(8.0, -1.0), 8, false),  // y = 8 - x
        (LineY::horizontal(3.5), 8, false), // 4번째 행의 중심 8개
        (LineY::new(1.25, 0.5), 4, true), // y = 1.25 + x/2: x = 0.5, 2.5, 4.5, 6.5에서 중심을 지난다
        (LineY::new(6.25, -0.5), 4, false), // y = 6.25 - x/2: x = 1.5, 3.5, 5.5, 7.5에서 중심을 지난다
    ];
    for (line, on_line, goes_above) in cases {
        let centers_on_line = (0..64)
            .filter(|i| line.offset(Pt::pixel_center(i % 8, i / 8)) == 0.0)
            .count();
        assert_eq!(centers_on_line, on_line, "{line:?}");
        let (up, down) = square.split_by_line(&line).unwrap();
        assert_eq!((up.len(), down.len()), (1, 1), "{line:?}");
        let (up_mask, down_mask) = (
            up[0].rasterize(8, 8).unwrap(),
            down[0].rasterize(8, 8).unwrap(),
        );
        assert_partition(&full, &[&up_mask, &down_mask]);
        let (mask_up, mask_down) = pg_img::ops::split_mask_by_line(&full, &line).unwrap();
        assert_partition(&full, &[&mask_up, &mask_down]);
        for i in 0..64 {
            let (x, y) = (i % 8, i / 8);
            let off = line.offset(Pt::pixel_center(x, y));
            if off == 0.0 {
                assert_eq!(
                    up_mask.get(x, y) == 1,
                    goes_above,
                    "{line:?} 화소 ({x}, {y})\n{}",
                    art(&up_mask)
                );
                assert_eq!(
                    mask_down.get(x, y),
                    1,
                    "{line:?} 화소 ({x}, {y}): 마스크 나누기는 아래쪽"
                );
            } else {
                // 선 위가 아닌 화소는 두 방법이 늘 같다.
                assert_eq!(
                    up_mask.get(x, y) == 1,
                    off < 0.0,
                    "{line:?} 화소 ({x}, {y})"
                );
                assert_eq!(
                    mask_up.get(x, y) == 1,
                    off < 0.0,
                    "{line:?} 화소 ({x}, {y})"
                );
            }
        }
    }
}
