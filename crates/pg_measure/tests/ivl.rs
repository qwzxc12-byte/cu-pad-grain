//! IVL(접합선 열 가운데 확정 void가 놓인 열의 비율)과 void 목록 크기 계산.
//!
//! 지도(20 x 10, 접합선 y = 5): 0~4행은 위 pad(번호 1), 5~9행은 아래 pad(번호 2). 20열이 모두 겹침 구간이다.

mod common;

use common::{assert_close, assert_some_close};
use pg_img::{Image, Labels, Mask};
use pg_measure::{
    BondLine, BondMetrics, Scale, VoidGrade, bond_metrics, bond_metrics_with_voids,
    split_mask_at_line, summarize_voids, void_blobs, void_class,
};

const W: usize = 20;
const H: usize = 10;
const LINE_Y: f64 = 5.0;

fn scale() -> Scale {
    Scale {
        px_w_nm: 10.0,
        px_h_nm: 10.0,
    }
}

fn setup() -> (Labels, Mask, Mask, BondLine) {
    let mut labels = Labels::new(W, H);
    let mut pair = Mask::new(W, H);
    for y in 0..H {
        for x in 0..W {
            labels.set(x, y, if y < 5 { 1 } else { 2 });
            pair.set(x, y, 1);
        }
    }
    let line = BondLine::horizontal(LINE_Y);
    let (up, lo) = split_mask_at_line(&pair, &line).unwrap();
    (labels, up, lo, line)
}

/// 모두 '보았고 void 없음'인 지도.
fn reviewed() -> Image<u8> {
    Image::<u8>::filled(W, H, void_class::NONE)
}

/// `[x0, x1) x [y0, y1)`에 등급 `v`를 칠한다.
fn paint(m: &mut Image<u8>, x0: usize, x1: usize, y0: usize, y1: usize, v: u8) {
    for y in y0..y1 {
        for x in x0..x1 {
            m.data[y * W + x] = v;
        }
    }
}

fn metrics(voids: Option<&Image<u8>>) -> BondMetrics {
    let (labels, up, lo, line) = setup();
    bond_metrics_with_voids(&labels, &up, &lo, None, voids, &line, &scale(), 40.0).unwrap()
}

#[test]
fn no_void_gives_zero_ivl() {
    let m = metrics(Some(&reviewed()));
    assert_eq!(m.overlap_cols, 20);
    assert_some_close(m.ivl, 0.0);
    assert_some_close(m.ivl_with_suspected, 0.0);
    assert_close(m.void_length_nm, 0.0);
    assert!(!m.ivl_provisional());
}

#[test]
fn void_over_half_the_columns_gives_fifty_percent() {
    let mut v = reviewed();
    // 0~9열, 접합선 바로 위아래(4·5행)에 확정 void.
    paint(&mut v, 0, 10, 4, 6, void_class::CONFIRMED);
    let m = metrics(Some(&v));
    assert_eq!(m.void_cols, 10);
    assert_some_close(m.ivl, 0.5);
    assert_some_close(m.ivl_with_suspected, 0.5);
    assert_close(m.void_length_nm, 100.0);
    assert_close(m.overlap_length_nm, 200.0);
    // void가 놓인 열은 다리에서도 끊긴다(BIF와 같은 열 집합).
    assert_eq!(m.bridge_cols, 0);
}

#[test]
fn void_near_the_line_counts_but_far_pore_does_not() {
    let mut v = reviewed();
    // 0~4열, 6·7행(두께 20 nm): 접합선(y = 5)에서 한 화소 떨어짐 → 틈 10 nm ≤ 두께 20 nm → 계면 void.
    paint(&mut v, 0, 5, 6, 8, void_class::CONFIRMED);
    // 10~14열, 9행(두께 10 nm): 틈 40 nm > 두께 → 계면 근처 pore, IVL에 넣지 않음.
    paint(&mut v, 10, 15, 9, 10, void_class::CONFIRMED);
    let m = metrics(Some(&v));
    assert_some_close(m.ivl, 5.0 / 20.0);
    assert_close(m.void_length_nm, 50.0);
    // 다리를 끊는 열은 선 바로 위아래 화소의 void만이라 그대로 0이다.
    assert_eq!(m.void_cols, 0);
}

#[test]
fn suspected_only_counts_in_the_suspected_ivl() {
    let mut v = reviewed();
    paint(&mut v, 2, 6, 4, 6, void_class::SUSPECTED);
    let m = metrics(Some(&v));
    assert_some_close(m.ivl, 0.0);
    assert_some_close(m.ivl_with_suspected, 4.0 / 20.0);
    assert_eq!(m.any_void_cols, 4);
    assert_close(m.any_void_length_nm, 40.0);
}

#[test]
fn confirmed_and_suspected_on_the_same_column_count_once() {
    let mut v = reviewed();
    paint(&mut v, 0, 4, 4, 5, void_class::CONFIRMED);
    paint(&mut v, 2, 6, 5, 6, void_class::SUSPECTED);
    let m = metrics(Some(&v));
    assert_some_close(m.ivl, 4.0 / 20.0);
    assert_some_close(m.ivl_with_suspected, 6.0 / 20.0);
}

#[test]
fn void_away_from_the_line_is_listed_but_not_in_ivl() {
    let mut v = reviewed();
    paint(&mut v, 3, 7, 0, 2, void_class::CONFIRMED);
    let m = metrics(Some(&v));
    assert_some_close(m.ivl, 0.0);
    let list = void_blobs(&v, &BondLine::horizontal(LINE_Y), &scale()).unwrap();
    assert_eq!(list.len(), 1);
    assert_eq!(list[0].grade, VoidGrade::Confirmed);
}

#[test]
fn unreviewed_columns_make_ivl_provisional() {
    let mut v = reviewed();
    paint(&mut v, 15, 20, 0, H, void_class::UNREVIEWED);
    let m = metrics(Some(&v));
    assert_eq!(m.reviewed_cols, 15);
    assert!(m.ivl_provisional());
    assert_some_close(m.ivl, 0.0);
    // void 표시 지도가 아예 없으면 IVL은 미산출이다(0 %가 아니다).
    let (labels, up, lo, line) = setup();
    let m = bond_metrics(&labels, &up, &lo, None, &line, &scale(), 40.0).unwrap();
    assert_eq!(m.ivl, None);
    assert_eq!(m.ivl_with_suspected, None);
    assert!(m.ivl_provisional());
}

#[test]
fn rectangle_void_has_known_width_thickness_and_area() {
    let mut v = reviewed();
    // 4~11열(8열) x 3~6행(4행).
    paint(&mut v, 4, 12, 3, 7, void_class::CONFIRMED);
    let line = BondLine::horizontal(LINE_Y);
    let list = void_blobs(&v, &line, &scale()).unwrap();
    assert_eq!(list.len(), 1);
    let b = &list[0];
    assert_eq!(b.area_px, 32);
    assert_eq!((b.x_min, b.x_max, b.y_min, b.y_max), (4, 11, 3, 6));
    assert_close(b.width_nm, 80.0);
    assert_close(b.thickness_nm, 40.0);
    assert_close(b.area_nm2, 3200.0);
    // 위치: 4~12 열 가장자리의 가운데 = 8열 = 80 nm.
    assert_close(b.x_center_nm, 80.0);

    // CASE 2처럼 세로 화소가 1/sin 52°만큼 긴 경우: 두께와 넓이만 늘어난다.
    let k = 1.0 / 52f64.to_radians().sin();
    let s2 = Scale {
        px_w_nm: 10.0,
        px_h_nm: 10.0 * k,
    };
    let list = void_blobs(&v, &line, &s2).unwrap();
    let b = &list[0];
    assert_close(b.width_nm, 80.0);
    assert_close(b.thickness_nm, 40.0 * k);
    assert_close(b.area_nm2, 3200.0 * k);
}

#[test]
fn grades_are_separate_blobs_sorted_along_the_line() {
    let mut v = reviewed();
    // 오른쪽 확정 void(12~15열)와, 바로 붙은 왼쪽 의심 void(8~11열), 멀리 왼쪽 확정 void(1~2열).
    paint(&mut v, 12, 16, 4, 6, void_class::CONFIRMED);
    paint(&mut v, 8, 12, 4, 6, void_class::SUSPECTED);
    paint(&mut v, 1, 3, 4, 7, void_class::CONFIRMED);
    let list = void_blobs(&v, &BondLine::horizontal(LINE_Y), &scale()).unwrap();
    let got: Vec<(VoidGrade, usize, usize)> =
        list.iter().map(|b| (b.grade, b.x_min, b.x_max)).collect();
    assert_eq!(
        got,
        vec![
            (VoidGrade::Confirmed, 1, 2),
            (VoidGrade::Suspected, 8, 11),
            (VoidGrade::Confirmed, 12, 15),
        ]
    );
    let s = summarize_voids(&list);
    assert_eq!(s.count, 2);
    assert_eq!(s.pore_count, 0);
    assert_eq!(s.suspected_count, 1);
    // 확정만: 폭 20 nm와 40 nm, 넓이 6화소와 8화소.
    assert_some_close(s.mean_width_nm, 30.0);
    assert_some_close(s.max_width_nm, 40.0);
    assert_close(s.area_nm2, 1400.0);
    // 접합선에서 자기 두께보다 멀리 떨어진 확정 덩어리(0행 하나, 두께 10 nm, 틈 40 nm)는 주변 pore로만 센다.
    paint(&mut v, 17, 19, 0, 1, void_class::CONFIRMED);
    let list = void_blobs(&v, &BondLine::horizontal(LINE_Y), &scale()).unwrap();
    let p = summarize_voids(&list);
    assert_eq!((p.count, p.pore_count, p.suspected_count), (2, 1, 1));
    assert_some_close(p.max_width_nm, 40.0);
    assert_close(p.area_nm2, 1400.0);
    // 빈 목록.
    let e = summarize_voids(&[]);
    assert_eq!(e.count, 0);
    assert_eq!(e.pore_count, 0);
    assert_eq!(e.mean_width_nm, None);
    assert_eq!(e.max_width_nm, None);
}

#[test]
fn sloped_line_measures_along_the_line() {
    // 기울기 0.5: 열 하나를 가면 접합선을 따라 sqrt(10^2 + 5^2) nm 간다.
    let line = BondLine {
        y0: 2.0,
        slope: 0.5,
    };
    let mut v = reviewed();
    v.data[3 * W + 4] = void_class::CONFIRMED;
    let list = void_blobs(&v, &line, &scale()).unwrap();
    let b = &list[0];
    let len = (100.0f64 + 25.0).sqrt();
    let (ux, uy) = (10.0 / len, 5.0 / len);
    // 화소 하나의 접합선 방향 폭과 수직 두께는 그 직사각형을 비춘 길이다.
    assert_close(b.width_nm, 10.0 * ux + 10.0 * uy);
    assert_close(b.thickness_nm, 10.0 * uy + 10.0 * ux);
    // 위치: 화소 중심 (45, 35) nm를 접합선 원점 (0, 20) nm에서 u 방향으로 비춘 값.
    assert_close(b.x_center_nm, 45.0 * ux + 15.0 * uy);
}

#[test]
fn bad_inputs_are_errors() {
    let empty = Image::<u8> {
        w: 0,
        h: 0,
        data: Vec::new(),
    };
    assert!(void_blobs(&empty, &BondLine::horizontal(1.0), &scale()).is_err());
    let bad = Image::<u8> {
        w: 4,
        h: 4,
        data: vec![0; 3],
    };
    assert!(void_blobs(&bad, &BondLine::horizontal(1.0), &scale()).is_err());
    let ok = Image::<u8>::filled(4, 4, void_class::CONFIRMED);
    assert!(
        void_blobs(
            &ok,
            &BondLine {
                y0: f64::NAN,
                slope: 0.0
            },
            &scale()
        )
        .is_err()
    );
    let tiny = Scale {
        px_w_nm: 0.0,
        px_h_nm: 1.0,
    };
    assert!(void_blobs(&ok, &BondLine::horizontal(1.0), &tiny).is_err());
}
