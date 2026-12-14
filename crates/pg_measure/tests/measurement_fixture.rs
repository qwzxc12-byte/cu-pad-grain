//! 8 × 6 합성 번호 지도를 편집기와 측정기에서 같은 규칙으로 검산한다.
//! 같은 입력은 tests/cu_measurement_fixture.mjs에 있다.

mod common;

use common::{assert_close, h_line, map_from, v_line};
use pg_measure::{DEFAULT_MIN_RUN_PX, Scale, ecd, intercepts};

const GRID: [&str; 6] = ["aaaabbbb", "accabbbb", "accabbbb", "aaaadd..", "eeeedd..", "eeeedd.."];

#[test]
fn full_areas_and_uncut_distribution_are_distinct() {
    let (labels, region) = map_from(&GRID);
    for (x, y) in [(500., 500.), (250., 250.), (250., 500.)] {
        let scale = Scale::new(x, y).unwrap();
        let m = ecd(&labels, &region, None, &scale).unwrap();
        assert_eq!(m.grains.len(), 5);
        for (g, px) in m.grains.iter().zip([12, 12, 4, 6, 8]) {
            assert_eq!(g.area_px, px);
            assert_close(g.area_nm2, px as f64 * x * y);
            assert_eq!(g.cut, g.label != 3);
        }
        assert_eq!(m.uncut_count, 1);
        assert_close(m.mean_ecd_nm.unwrap(), (16. * x * y / std::f64::consts::PI).sqrt());
    }
}

#[test]
fn one_lost_contact_changes_the_intercept_without_changing_uncut_ecd() {
    let scale = Scale::new(500., 500.).unwrap();
    let mut lines = (0..6).map(|y| h_line(y, y)).collect::<Vec<_>>();
    lines.extend((0..8).map(|x| v_line(x, x)));
    let mut merged = GRID;
    merged[3..].fill("eeeeaa..");
    merged[3] = "aaaaaa..";
    for (rows, crossings, count, largest) in [(GRID, 10, 5, 12), (merged, 9, 4, 18)] {
        let (labels, region) = map_from(&rows);
        let sizes = ecd(&labels, &region, None, &scale).unwrap();
        assert_eq!(sizes.grains.len(), count);
        assert_eq!(sizes.grains.iter().map(|g| g.area_px).max(), Some(largest));
        assert_close(sizes.mean_ecd_nm.unwrap(), 1128.3791670955125);
        let r = intercepts(&labels, &region, None, &scale, &lines, DEFAULT_MIN_RUN_PX).unwrap();
        // 가로 6구간에 잘린 끝이 9개다. 세로 마지막 두 열의 3 px 구간은 제외한다.
        assert_eq!(r.horizontal.boundaries, crossings);
        assert_eq!(r.horizontal.cut_ends, 9);
        assert_eq!(r.vertical.valid_lines, 6);
        assert_eq!(r.vertical.boundaries, 10);
        let horizontal = 42. * 500. / (crossings as f64 + 6. - 4.5);
        let vertical = 36. * 500. / 10.;
        assert_close(r.horizontal.mean_nm.unwrap(), horizontal);
        assert_close(r.vertical.mean_nm.unwrap(), vertical);
        assert_close(r.mean_nm.unwrap(), (horizontal + vertical) / 2.);
    }
}
