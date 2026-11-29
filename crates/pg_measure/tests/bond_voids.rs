//! void를 고려한 BIF·GPD(Kumar 2026 §2.3, 식 (1)·(3))를 손으로 계산한 지도에서 확인한다.
//!
//! 지도(24 x 12, 접합선 y = 6: 0~5행이 위 pad, 6~11행이 아래 pad). 두 pad는 x = 1..23의 22열에서 맞닿는다.
//! - a: x = 2..8(6열)에서 접합선을 넘는 진짜 다리. 위 3행(3~5), 아래 2행(6~7).
//! - v: x = 9..13(4열)에서 접합선을 넘는 영역. void 표시 지도에서 확인된 void로 둔다(void만 있는 가짜 다리).
//! - b: x = 14..21(7열)에서 넘는다. 위 2행(4~5), 아래 3행(6~8). x = 17 열의 접합선 바로 위아래 화소를
//!   확인된 void로 두면 3열 + 3열 조각으로 끊긴다.
//! - u는 위 pad에만, l은 아래 pad에만 있다.

mod common;

use common::{assert_close, assert_some_close, map_from};
use pg_img::Image;
use pg_measure::{
    BondLine, Scale, bond_metrics, bond_metrics_with_voids, split_mask_at_line, void_class,
};

const MAP: [&str; 12] = [
    "........................",
    ".uuuuuuuuuuuuuuuuuuuuuu.",
    ".uuuuuuuuuuuuuuuuuuuuuu.",
    ".uaaaaaauuuuuuuuuuuuuuu.",
    ".uaaaaaauvvvvubbbbbbbuu.",
    ".uaaaaaauvvvvubbbbbbbuu.",
    ".laaaaaalvvvvlbbbbbbbll.",
    ".laaaaaalvvvvlbbbbbbbll.",
    ".lllllllllllllbbbbbbbll.",
    ".llllllllllllllllllllll.",
    ".llllllllllllllllllllll.",
    "........................",
];

const LINE_Y: f64 = 6.0;
const A: u32 = 1; // 'a'
const B: u32 = 2; // 'b'
const V: u32 = 22; // 'v'

fn scale() -> Scale {
    Scale {
        px_w_nm: 10.0,
        px_h_nm: 10.0,
    }
}

/// 모든 Cu 화소를 '검토했고 void 없음'으로 두고, `v` 영역은 확인된 void로 둔 지도.
fn reviewed_voids(labels: &pg_img::Labels) -> Image<u8> {
    let mut m = Image::<u8>::filled(labels.w, labels.h, void_class::UNREVIEWED);
    for (i, &l) in labels.data.iter().enumerate() {
        if l != 0 {
            m.data[i] = if l == V {
                void_class::CONFIRMED
            } else {
                void_class::NONE
            };
        }
    }
    m
}

fn setup() -> (pg_img::Labels, pg_img::Mask, pg_img::Mask, BondLine) {
    let (labels, pair) = map_from(&MAP);
    let line = BondLine::horizontal(LINE_Y);
    let (up, lo) = split_mask_at_line(&pair, &line).unwrap();
    (labels, up, lo, line)
}

#[test]
fn without_void_map_a_void_region_is_counted_as_a_bridge() {
    // 예전 동작(void 표시 없음): v도 '같은 번호가 넘는다'로 다리가 된다. 검토 범위 0이라 잠정이어야 하는 경우.
    let (labels, up, lo, line) = setup();
    let m = bond_metrics(&labels, &up, &lo, None, &line, &scale(), 40.0).unwrap();
    assert_eq!(m.overlap_cols, 22);
    let mut got: Vec<(u32, usize, usize)> = m
        .bridges
        .iter()
        .map(|b| (b.label, b.x_start, b.x_end))
        .collect();
    got.sort();
    assert_eq!(got, vec![(A, 2, 8), (B, 14, 21), (V, 9, 13)]);
    assert_eq!(m.bridge_cols, 6 + 7 + 4);
    assert_eq!(m.reviewed_cols, 0);
    assert_some_close(m.void_coverage, 0.0);
}

#[test]
fn confirmed_void_is_in_the_denominator_but_never_a_bridge() {
    let (labels, up, lo, line) = setup();
    let voids = reviewed_voids(&labels);
    let m = bond_metrics_with_voids(&labels, &up, &lo, None, Some(&voids), &line, &scale(), 40.0)
        .unwrap();
    // 분모: 22열 그대로(void 4열 포함) = 220 nm.
    assert_eq!(m.overlap_cols, 22);
    assert_close(m.overlap_length_nm, 220.0);
    assert_eq!(m.void_cols, 4);
    assert_eq!(m.reviewed_cols, 22);
    assert_some_close(m.void_coverage, 1.0);
    // 다리: a(6열)와 b(7열). v는 다리가 아니다.
    let got: Vec<(u32, usize, usize)> = m
        .bridges
        .iter()
        .map(|b| (b.label, b.x_start, b.x_end))
        .collect();
    assert_eq!(got, vec![(A, 2, 8), (B, 14, 21)]);
    assert_close(m.bridge_length_nm, 130.0);
    assert_some_close(m.bif, 13.0 / 22.0);
    // 걸친 grain은 a, b 한 번씩. a는 아래가 작다(12 < 18) -> 아래로 2행 = 20 nm.
    // b는 위가 작다(14 < 21) -> 위로 2행 = 20 nm.
    let ids: Vec<u32> = m.straddlers.iter().map(|s| s.label).collect();
    assert_eq!(ids, vec![A, B]);
    assert_close(m.straddlers[0].depth_nm, 20.0);
    assert_close(m.straddlers[1].depth_nm, 20.0);
    assert_some_close(m.mean_depth_nm, 20.0);
    // 위·아래 평균 ECD와 D_max, GPD = 평균 깊이 / D_max를 따로 확인한다.
    let d_max = m
        .upper_mean_ecd_nm
        .unwrap()
        .max(m.lower_mean_ecd_nm.unwrap());
    assert_some_close(m.d_max_nm, d_max);
    assert_some_close(m.gpd, 20.0 / d_max);
}

#[test]
fn void_splitting_a_bridge_is_cut_before_the_minimum_width() {
    let (labels, up, lo, line) = setup();
    let mut voids = reviewed_voids(&labels);
    // x = 17의 접합선 바로 위(5행)·아래(6행) 화소를 확인된 void로.
    voids.data[5 * 24 + 17] = void_class::CONFIRMED;
    voids.data[6 * 24 + 17] = void_class::CONFIRMED;

    // 최소 폭 40 nm(4열): b는 3열 + 3열로 끊겨 둘 다 좁다 -> 다리 아님.
    let m = bond_metrics_with_voids(&labels, &up, &lo, None, Some(&voids), &line, &scale(), 40.0)
        .unwrap();
    assert_eq!(m.void_cols, 5);
    let got: Vec<(u32, usize, usize)> = m
        .bridges
        .iter()
        .map(|b| (b.label, b.x_start, b.x_end))
        .collect();
    assert_eq!(got, vec![(A, 2, 8)]);
    let narrow: Vec<(u32, usize, usize)> = m
        .narrow_candidates
        .iter()
        .map(|b| (b.label, b.x_start, b.x_end))
        .collect();
    assert_eq!(narrow, vec![(B, 14, 17), (B, 18, 21)]);
    assert_some_close(m.bif, 6.0 / 22.0);
    let ids: Vec<u32> = m.straddlers.iter().map(|s| s.label).collect();
    assert_eq!(ids, vec![A]);

    // 최소 폭 30 nm(3열): 두 조각 다 다리 -> 분자 6 + 3 + 3 = 12열. b는 GPD에 한 번만 든다.
    let m = bond_metrics_with_voids(&labels, &up, &lo, None, Some(&voids), &line, &scale(), 30.0)
        .unwrap();
    assert_eq!(m.bridge_cols, 12);
    assert_some_close(m.bif, 12.0 / 22.0);
    let ids: Vec<u32> = m.straddlers.iter().map(|s| s.label).collect();
    assert_eq!(ids, vec![A, B]);
    assert_eq!(m.depth_count, 2);
}

#[test]
fn confirmed_void_pixels_do_not_count_as_penetration_depth() {
    let (labels, up, lo, line) = setup();
    let mut voids = reviewed_voids(&labels);
    // a의 아래쪽 두 번째 행(7행, x = 2..8)을 확인된 void로: 아래쪽 고체 Cu는 6행 하나만.
    for x in 2..8 {
        voids.data[7 * 24 + x] = void_class::CONFIRMED;
    }
    let m = bond_metrics_with_voids(&labels, &up, &lo, None, Some(&voids), &line, &scale(), 40.0)
        .unwrap();
    // 접합선 바로 아래(6행)는 고체라 다리는 그대로다.
    assert!(
        m.bridges
            .iter()
            .any(|b| b.label == A && b.x_end - b.x_start == 6)
    );
    let a = m.straddlers.iter().find(|s| s.label == A).unwrap();
    assert_eq!(a.opposite, pg_measure::Side::Lower);
    assert_eq!(a.lower_area_px, 6);
    assert_close(a.depth_nm, 10.0);
}

#[test]
fn no_bridge_gives_bif_zero_and_gpd_unavailable() {
    // a, b, v를 모두 위·아래 grain으로 바꾼 지도: 넘는 grain이 없다.
    let rows: Vec<String> = MAP
        .iter()
        .enumerate()
        .map(|(y, r)| {
            r.chars()
                .map(|c| match c {
                    'a' | 'b' | 'v' => {
                        if (y as f64) < LINE_Y {
                            'u'
                        } else {
                            'l'
                        }
                    }
                    other => other,
                })
                .collect()
        })
        .collect();
    let refs: Vec<&str> = rows.iter().map(|s| s.as_str()).collect();
    let (labels, pair) = map_from(&refs);
    let line = BondLine::horizontal(LINE_Y);
    let (up, lo) = split_mask_at_line(&pair, &line).unwrap();
    let voids = reviewed_voids(&labels);
    let m = bond_metrics_with_voids(&labels, &up, &lo, None, Some(&voids), &line, &scale(), 40.0)
        .unwrap();
    assert_eq!(m.overlap_cols, 22);
    assert_some_close(m.bif, 0.0);
    assert!(m.straddlers.is_empty());
    assert_eq!(m.gpd, None);
    assert!(
        m.d_max_nm.is_some(),
        "D_max는 있어도 걸친 grain이 없으면 GPD는 미산출"
    );
}

#[test]
fn shifted_and_sloped_lines_change_only_the_measurement() {
    let (labels, pair) = map_from(&MAP);
    let voids = reviewed_voids(&labels);
    // 접합선을 한 행 내리면(y = 7) a는 위 4행·아래 1행, b는 위 3행·아래 2행.
    let line = BondLine::horizontal(7.0);
    let (up, lo) = split_mask_at_line(&pair, &line).unwrap();
    let m = bond_metrics_with_voids(&labels, &up, &lo, None, Some(&voids), &line, &scale(), 40.0)
        .unwrap();
    let got: Vec<(u32, usize, usize)> = m
        .bridges
        .iter()
        .map(|b| (b.label, b.x_start, b.x_end))
        .collect();
    assert_eq!(got, vec![(A, 2, 8), (B, 14, 21)]);
    let a = m.straddlers.iter().find(|s| s.label == A).unwrap();
    assert_close(a.depth_nm, 10.0); // 아래로 1행
    let b = m.straddlers.iter().find(|s| s.label == B).unwrap();
    assert_eq!(b.opposite, pg_measure::Side::Lower);
    assert_close(b.depth_nm, 20.0); // 아래로 2행(7, 8행)

    // 기울인 선: 같은 번호 지도에서 결과가 결정적이고, 분모는 기울기만큼 긴 열 길이로 잰다.
    let sloped = BondLine {
        y0: 5.5,
        slope: 0.05,
    };
    let (up2, lo2) = split_mask_at_line(&pair, &sloped).unwrap();
    let m1 = bond_metrics_with_voids(
        &labels,
        &up2,
        &lo2,
        None,
        Some(&voids),
        &sloped,
        &scale(),
        40.0,
    )
    .unwrap();
    let m2 = bond_metrics_with_voids(
        &labels,
        &up2,
        &lo2,
        None,
        Some(&voids),
        &sloped,
        &scale(),
        40.0,
    )
    .unwrap();
    assert_eq!(m1, m2);
    let col = (10.0f64 * 10.0 + (0.05f64 * 10.0).powi(2)).sqrt();
    assert_close(m1.col_length_nm, col);
    assert_close(m1.overlap_length_nm, m1.overlap_cols as f64 * col);
}
