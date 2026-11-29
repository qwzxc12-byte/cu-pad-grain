//! 끝 규칙: 영상 테두리에 닿은 구간, cut 마스크, 접합면에서 끝나는 세로선.
//! "실제 끝"의 마지막 조각은 온전한 절편 하나, "잘린 끝"의 조각은 1/2로 센다.

mod common;

use common::{assert_all_close, assert_close, assert_some_close, ecd_of, h_line, map_from, v_line};
use pg_img::Mask;
use pg_measure::{
    BondLine, DEFAULT_MIN_RUN_PX, Dir, EndKind, Scale, ecd, intercepts, split_mask_at_line,
    test_lines,
};

const UNIT: Scale = Scale {
    px_w_nm: 1.0,
    px_h_nm: 1.0,
};

#[test]
fn runs_touching_the_image_border_have_cut_ends() {
    // 12 x 8 영상 전체가 영역이고 폭 3화소인 세로 줄무늬 4개가 있다. 모든 구간이 영상 테두리에 닿는다.
    let rows = ["aaabbbcccddd"; 8];
    let (labels, region) = map_from(&rows);

    // 가로선: bbox 행 0..=7 -> 범위 2..=5(길이 4) -> 4, 3, 5, 2
    let h = test_lines(&region, Dir::Horizontal, 64);
    assert_eq!(
        h.iter().map(|l| l.pos).collect::<Vec<_>>(),
        vec![4, 3, 5, 2]
    );
    // 세로선: bbox 열 0..=11 -> 범위 2..=9(길이 8) -> 2 + (4, 2, 6, 1, 5, 3, 7, 0)
    let v = test_lines(&region, Dir::Vertical, 64);
    assert_eq!(
        v.iter().map(|l| l.pos).collect::<Vec<_>>(),
        vec![6, 4, 8, 3, 7, 5, 9, 2]
    );

    let mut lines = h;
    lines.extend(v);
    let r = intercepts(&labels, &region, None, &UNIT, &lines, DEFAULT_MIN_RUN_PX).unwrap();

    // 가로선 하나: 구간 0..12, k = 3, 양 끝이 영상 테두리(잘린 끝) -> N = 4 - 0.5 x 2 = 3.
    for rec in &r.lines[..4] {
        let run = &rec.runs[0];
        assert_eq!((run.start, run.end, run.k), (0, 12, 3));
        assert_eq!((run.start_kind, run.end_kind), (EndKind::Cut, EndKind::Cut));
        assert_eq!(run.cut_ends(), 2);
        assert_eq!(run.weighted_count(), 3.0);
        // 조각 4개 가운데 양 끝의 둘은 잘렸다.
        let complete: Vec<bool> = run.pieces().iter().map(|p| p.complete).collect();
        assert_eq!(complete, vec![false, true, true, false]);
    }
    // 가로 합: 길이 48, N = 12 -> 평균 4화소(줄무늬 폭 3이 아니라 E112의 1/2 규칙에 따른 값).
    assert_eq!((r.horizontal.boundaries, r.horizontal.cut_ends), (12, 8));
    assert_eq!(r.horizontal.weighted_count, 12.0);
    assert_some_close(r.horizontal.mean_nm, 4.0);
    // 분포에는 잘리지 않은 가운데 조각만 들어간다: 선마다 2개씩 8개, 모두 3화소.
    assert_all_close(&r.horizontal.complete_lengths_nm, &[3.0; 8]);

    // 세로선 하나: 구간 0..8, k = 0, 양 끝이 잘림 -> N = 1 - 1 = 0.
    for rec in &r.lines[4..] {
        assert_eq!(rec.runs[0].weighted_count(), 0.0);
    }
    // 가중 절편 수 합이 0이면 그 방향은 미산출이고 합친 값과 비도 미산출이다.
    assert_eq!(r.vertical.weighted_count, 0.0);
    assert_eq!(r.vertical.total_length_px, 64);
    assert_eq!(r.vertical.mean_nm, None);
    assert_eq!(r.mean_nm, None);
    assert_eq!(r.v_over_h, None);
    assert!(r.vertical.complete_lengths_nm.is_empty());

    // ECD: 네 grain이 모두 영상 테두리에 닿았으므로 모두 잘린 grain이다. 평균 ECD는 미산출.
    let e = ecd(&labels, &region, None, &UNIT).unwrap();
    assert_eq!(e.grains.len(), 4);
    assert!(e.grains.iter().all(|g| g.cut && g.area_px == 24));
    assert_eq!(e.uncut_count, 0);
    assert_eq!(e.mean_ecd_nm, None);
    assert!(e.uncut_ecds_nm().is_empty());
}

#[test]
fn one_side_on_the_border_counts_half() {
    // pad가 영상 오른쪽 테두리에만 닿는다(x = 3..12). 왼쪽은 옆벽(실제 끝).
    let (labels, region) = map_from(&[
        "............",
        "...aaabbbccc",
        "...aaabbbccc",
        "...aaabbbccc",
        "...aaabbbccc",
        "...aaabbbccc",
        "............",
    ]);
    let lines = [h_line(3, 0), v_line(4, 0), v_line(11, 1)];
    let r = intercepts(&labels, &region, None, &UNIT, &lines, 4).unwrap();
    // 가로선: 구간 3..12(9화소), k = 2, 시작은 실제 끝, 끝은 잘린 끝 -> N = 3 - 0.5 = 2.5 -> 평균 3.6화소
    let run = &r.lines[0].runs[0];
    assert_eq!(
        (run.start_kind, run.end_kind),
        (EndKind::Real, EndKind::Cut)
    );
    assert_eq!(run.weighted_count(), 2.5);
    assert_some_close(r.horizontal.mean_nm, 9.0 / 2.5);
    // 분포: a(3), b(3)만 온전하다. 테두리에 닿은 c 조각은 빠진다.
    assert_all_close(&r.horizontal.complete_lengths_nm, &[3.0, 3.0]);
    // 세로선: 위아래가 pad 윗면·아랫면(실제 끝)이므로 테두리 열(x = 11)에서도 N = 1이다.
    assert_eq!(r.lines[1].runs[0].weighted_count(), 1.0);
    assert_eq!(r.lines[2].runs[0].weighted_count(), 1.0);
    assert_some_close(r.vertical.mean_nm, 5.0);

    // ECD: c만 영상 테두리에 닿아 잘린 grain이다. 옆벽·윗면·아랫면에 닿은 a, b는 온전하다.
    let e = ecd(&labels, &region, None, &UNIT).unwrap();
    assert_eq!(
        e.grains.iter().map(|g| g.cut).collect::<Vec<_>>(),
        vec![false, false, true]
    );
    assert_eq!(e.uncut_count, 2);
    assert_some_close(e.mean_ecd_nm, ecd_of(15.0, 1.0));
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
fn cut_mask_marks_ends_where_the_analysis_line_cuts_cu() {
    let (labels, region) = map_from(&STRIPES);
    // cut 마스크(영역 밖에 표시)
    //   오른쪽: 열 x = 14의 행 2..=5 -> 그 행들의 가로 구간은 오른쪽 끝이 잘린 끝
    //   위쪽:   행 y = 1의 열 2..=5 -> 그 열들의 세로 구간은 위쪽 끝이 잘린 끝
    let mut cut = Mask::new(16, 12);
    for y in 2..=5 {
        cut.set(14, y, 1);
    }
    for x in 2..=5 {
        cut.set(x, 1, 1);
    }
    let mut lines = test_lines(&region, Dir::Horizontal, 64); // 행 6, 5, 7, 4
    lines.extend(test_lines(&region, Dir::Vertical, 64)); // 열 8, 6, 10, 5, 9, 7, 11, 4
    let r = intercepts(
        &labels,
        &region,
        Some(&cut),
        &UNIT,
        &lines,
        DEFAULT_MIN_RUN_PX,
    )
    .unwrap();

    // 가로선: 행 6, 7은 양 끝이 실제 끝(N = 4), 행 5, 4는 오른쪽이 잘린 끝(N = 3.5).
    let kinds: Vec<EndKind> = r.lines[..4]
        .iter()
        .map(|rec| rec.runs[0].end_kind)
        .collect();
    assert_eq!(
        kinds,
        vec![EndKind::Real, EndKind::Cut, EndKind::Real, EndKind::Cut]
    );
    assert!(
        r.lines[..4]
            .iter()
            .all(|rec| rec.runs[0].start_kind == EndKind::Real)
    );
    // N 합 = 4 + 3.5 + 4 + 3.5 = 15, 길이 합 48 -> 평균 3.2화소
    assert_eq!((r.horizontal.cut_ends, r.horizontal.boundaries), (2, 12));
    assert_eq!(r.horizontal.weighted_count, 15.0);
    assert_some_close(r.horizontal.mean_nm, 48.0 / 15.0);
    // 분포: 행 6, 7은 조각 4개, 행 5, 4는 잘린 d 조각을 뺀 3개 -> 4 + 3 + 4 + 3 = 14개, 모두 3화소
    assert_all_close(&r.horizontal.complete_lengths_nm, &[3.0; 14]);

    // 세로선: 열 5, 4는 위쪽이 잘린 끝(N = 0.5), 나머지 여섯은 N = 1.
    let start_kinds: Vec<EndKind> = r.lines[4..]
        .iter()
        .map(|rec| rec.runs[0].start_kind)
        .collect();
    assert_eq!(
        start_kinds,
        vec![
            EndKind::Real, // 열 8
            EndKind::Real, // 열 6
            EndKind::Real, // 열 10
            EndKind::Cut,  // 열 5
            EndKind::Real, // 열 9
            EndKind::Real, // 열 7
            EndKind::Real, // 열 11
            EndKind::Cut,  // 열 4
        ]
    );
    // N 합 = 6 + 2 x 0.5 = 7, 길이 합 64 -> 평균 64 / 7화소
    assert_eq!(r.vertical.weighted_count, 7.0);
    assert_some_close(r.vertical.mean_nm, 64.0 / 7.0);
    // 분포: 잘린 두 선의 조각(k = 0이라 하나뿐)은 빠진다 -> 6개
    assert_all_close(&r.vertical.complete_lengths_nm, &[8.0; 6]);
    assert_some_close(r.mean_nm, (48.0 / 15.0 + 64.0 / 7.0) / 2.0);

    // ECD: a는 위쪽 cut(열 2, 3, 4), b는 위쪽 cut(열 5), d는 오른쪽 cut에 4이웃으로 닿았다. c만 온전하다.
    let e = ecd(&labels, &region, Some(&cut), &UNIT).unwrap();
    assert_eq!(
        e.grains.iter().map(|g| g.cut).collect::<Vec<_>>(),
        vec![true, true, false, true]
    );
    assert_eq!(e.uncut_count, 1);
    assert_some_close(e.mean_ecd_nm, ecd_of(24.0, 1.0));
    // cut 마스크가 없으면 넷 다 온전하다.
    let e = ecd(&labels, &region, None, &UNIT).unwrap();
    assert_eq!(e.uncut_count, 4);
}

#[test]
fn cut_mask_only_counts_four_neighbours_outside_the_region() {
    let (labels, region) = map_from(&STRIPES);

    // 대각선으로만 닿은 cut 화소(1, 1)는 a(2, 2)를 자르지 않는다. 시험선의 끝도 바꾸지 않는다.
    let mut diagonal = Mask::new(16, 12);
    diagonal.set(1, 1, 1);
    diagonal.set(14, 10, 1);
    let e = ecd(&labels, &region, Some(&diagonal), &UNIT).unwrap();
    assert_eq!(e.uncut_count, 4);
    let lines = [h_line(2, 0), h_line(9, 1), v_line(2, 0), v_line(13, 1)];
    let r = intercepts(&labels, &region, Some(&diagonal), &UNIT, &lines, 4).unwrap();
    assert_eq!(r.horizontal.cut_ends + r.vertical.cut_ends, 0);

    // 영역 안에 겹쳐 표시한 cut 화소는 무시한다(cut은 영역 밖 화소만 본다).
    let mut inside = Mask::new(16, 12);
    for y in 2..10 {
        inside.set(7, y, 1); // b의 오른쪽 열
    }
    let e = ecd(&labels, &region, Some(&inside), &UNIT).unwrap();
    assert_eq!(e.uncut_count, 4);
    let r = intercepts(&labels, &region, Some(&inside), &UNIT, &lines, 4).unwrap();
    assert_eq!(r.horizontal.cut_ends + r.vertical.cut_ends, 0);

    // 영역에서 한 칸 떨어진 cut 화소(바로 바깥이 아님)도 끝을 자르지 않는다.
    let mut far = Mask::new(16, 12);
    for y in 0..12 {
        far.set(15, y, 1);
        far.set(0, y, 1);
    }
    let r = intercepts(&labels, &region, Some(&far), &UNIT, &lines, 4).unwrap();
    assert_eq!(r.horizontal.cut_ends + r.vertical.cut_ends, 0);
    assert_eq!(
        ecd(&labels, &region, Some(&far), &UNIT)
            .unwrap()
            .uncut_count,
        4
    );

    // 아래쪽 바로 바깥(y = 10)의 한 화소: 그 열의 세로선 끝과 그 grain만 잘린다.
    let mut below = Mask::new(16, 12);
    below.set(9, 10, 1); // c의 열
    let lines = [v_line(9, 0), v_line(8, 1)];
    let r = intercepts(&labels, &region, Some(&below), &UNIT, &lines, 4).unwrap();
    assert_eq!(r.lines[0].runs[0].end_kind, EndKind::Cut);
    assert_eq!(r.lines[0].runs[0].start_kind, EndKind::Real);
    assert_eq!(r.lines[1].runs[0].end_kind, EndKind::Real);
    // N = 0.5 + 1 = 1.5, 길이 16 -> 16 / 1.5
    assert_some_close(r.vertical.mean_nm, 16.0 / 1.5);
    let e = ecd(&labels, &region, Some(&below), &UNIT).unwrap();
    assert_eq!(
        e.grains.iter().map(|g| g.cut).collect::<Vec<_>>(),
        vec![false, false, true, false]
    );
}

/// 접합 쌍. 위 pad는 y = 1..6, 아래 pad는 y = 6..11이고 접합선은 y = 6이다.
/// e는 접합면을 넘어 자란 grain이다(위 pad에 2행, 아래 pad에 2행).
const PAIR: [&str; 12] = [
    "............",
    "..aaaabbbb..",
    "..aaaabbbb..",
    "..aaaabbbb..",
    "..aaaaeeee..",
    "..aaaaeeee..",
    "..cccceeee..",
    "..cccceeee..",
    "..ccccdddd..",
    "..ccccdddd..",
    "..ccccdddd..",
    "............",
];

#[test]
fn vertical_line_ending_at_the_bond_interface_is_a_real_end() {
    let (labels, pair) = map_from(&PAIR);
    let (upper, lower) = split_mask_at_line(&pair, &BondLine::horizontal(6.0)).unwrap();
    assert_eq!(upper.data.iter().filter(|&&v| v != 0).count(), 8 * 5);
    assert_eq!(lower.data.iter().filter(|&&v| v != 0).count(), 8 * 5);

    // 위 pad의 세로선(열 7): 구간 y = 1..6, b(1..4) e(4..6) -> 경계 y = 4, k = 1.
    // 아래 끝은 접합면이다. 바로 바깥 화소 (7, 6)은 아래 pad의 e지만 영역 밖이고 cut 마스크가 아니므로
    // 실제 끝이다 -> 접합면까지의 마지막 조각 e(2화소)가 온전한 절편 하나 -> N = 2.
    let lines = [v_line(7, 0), v_line(3, 1)];
    let up = intercepts(&labels, &upper, None, &UNIT, &lines, 4).unwrap();
    let run = &up.lines[0].runs[0];
    assert_eq!((run.start, run.end, run.k), (1, 6, 1));
    assert_eq!(run.boundaries, vec![4]);
    assert_eq!(
        (run.start_kind, run.end_kind),
        (EndKind::Real, EndKind::Real)
    );
    assert_eq!(run.weighted_count(), 2.0);
    // 열 3: a만(1..6) -> k = 0, N = 1. 세로 합: 길이 10, N = 3.
    assert_eq!(up.lines[1].runs[0].k, 0);
    assert_some_close(up.vertical.mean_nm, 10.0 / 3.0);
    // 분포에도 접합면에 닿은 조각이 들어간다: 3, 2, 5
    assert_all_close(&up.vertical.complete_lengths_nm, &[3.0, 2.0, 5.0]);

    // 아래 pad의 같은 열: 구간 y = 6..11, e(6..8) d(8..11) -> 경계 y = 8, N = 2. 위 끝이 접합면(실제 끝).
    let lo = intercepts(&labels, &lower, None, &UNIT, &lines, 4).unwrap();
    let run = &lo.lines[0].runs[0];
    assert_eq!((run.start, run.end, run.k), (6, 11, 1));
    assert_eq!(run.boundaries, vec![8]);
    assert_eq!(
        (run.start_kind, run.end_kind),
        (EndKind::Real, EndKind::Real)
    );
    assert_all_close(&lo.vertical.complete_lengths_nm, &[2.0, 3.0, 5.0]);

    // 접합면에서 나누지 않고 한 덩어리로 세면 열 7의 절편은 b, e, d의 3개다.
    // 나눠 세면 위 2개 + 아래 2개 = 4개: 접합면을 넘어 자란 grain은 위아래 두 조각으로 센다.
    let whole = intercepts(&labels, &pair, None, &UNIT, &lines[..1], 4).unwrap();
    assert_eq!(whole.lines[0].runs[0].k, 2);
    assert_eq!(whole.vertical.weighted_count, 3.0);
    assert_eq!(
        up.lines[0].runs[0].weighted_count() + lo.lines[0].runs[0].weighted_count(),
        4.0
    );

    // ECD: 접합면에 닿은 조각은 잘리지 않은 grain이다.
    // 위 pad: a = 4 x 5 = 20, b = 4 x 3 = 12, e의 위 조각 = 4 x 2 = 8
    let e_up = ecd(&labels, &upper, None, &UNIT).unwrap();
    assert_eq!(
        e_up.grains
            .iter()
            .map(|g| (g.label, g.area_px, g.cut))
            .collect::<Vec<_>>(),
        vec![(1, 20, false), (2, 12, false), (5, 8, false)]
    );
    let mean = (ecd_of(20.0, 1.0) + ecd_of(12.0, 1.0) + ecd_of(8.0, 1.0)) / 3.0;
    assert_some_close(e_up.mean_ecd_nm, mean);
    // e의 위 조각: x = 6..10, y = 4..6 -> 무게중심 (8, 5)
    assert_close(e_up.grains[2].centroid_x, 8.0);
    assert_close(e_up.grains[2].centroid_y, 5.0);
    // 아래 pad: c = 20, d = 12, e의 아래 조각 = 8
    let e_lo = ecd(&labels, &lower, None, &UNIT).unwrap();
    assert_eq!(
        e_lo.grains
            .iter()
            .map(|g| (g.label, g.area_px, g.cut))
            .collect::<Vec<_>>(),
        vec![(3, 20, false), (4, 12, false), (5, 8, false)]
    );
    assert_some_close(e_lo.mean_ecd_nm, mean);
}
