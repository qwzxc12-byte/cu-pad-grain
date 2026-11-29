//! 접합면 지표 물리적 참값(`pg_eval::bond_truth`)의 시험.
//!
//! 손으로 만든 작은 번호 지도(화소 10 x 10 nm, 직선 접합선 y = 10)에서 답을 손으로 셈한 값과 견준다.
//!
//! ```text
//! 지도 40 x 20. 위 pad(0~9행): x 0~19는 grain 1, x 20~39는 grain 2.
//!            아래 pad(10~19행): x 2~19는 grain 3, x 20~39는 grain 4. x 0~1, 10~19행은 절연막(번호 0).
//! - grain 1(걸치지 않음): 물결 때문에 10행 x 2~9로 1행 나옴(8열). 실제 접합면은 이 열에서 y = 11.
//! - grain 3(걸침): 9행 x 12~15로 올라감(4열 = 40 nm, 최소 폭과 같음).
//! - grain 2(걸침): 10~13행 x 24~31로 내려감(8열, 4행).
//! - grain 4(걸침): 9행 x 35~36으로 올라감(2열 = 20 nm, 최소 폭보다 좁음).
//! - void: 9~10행 x 30~31(grain 2의 다리 안, 번호는 grain 2 그대로).
//!
//! 겹침 구간: 직선 바로 아래(10행)가 Cu인 열 = x 2~39 = 38열(절연막과 맞닿은 x 0~1은 뺀다).
//! 직선 기준 답 지도: 다리 grain 1(8) + grain 3(4) + grain 2(8) = 20열 -> BIF 20/38.
//! 물리적 참값: grain 1 빼고, void 열 x 30~31을 다리에서 뺌 -> grain 3(4) + grain 2(x 24~29, 6) = 10열 -> BIF 10/38.
//! 깊이: grain 2는 넓이가 작은 아래쪽으로 4행 = 40 nm, grain 3은 위쪽으로 1행 = 10 nm -> 평균 25 nm.
//! ```

use pg_eval::bond_truth::{
    BondTruthInput, bond_truth, physical_bond, spanning_labels, spanning_mismatch, truth_regions,
};
use pg_img::{Labels, Mask};
use pg_measure::{Scale, bond_metrics, split_mask_at_line};
use pg_pipeline::{BondLine, Regions, Settings};
use pg_synth::{Case, Layout, Preset, SynthSpec, generate};

const W: usize = 40;
const H: usize = 20;
const PX: f64 = 10.0;

fn fill(l: &mut Labels, x0: usize, x1: usize, y0: usize, y1: usize, v: u32) {
    for y in y0..y1 {
        for x in x0..x1 {
            l.set(x, y, v);
        }
    }
}

/// 위 모듈 문서의 지도: (번호 지도, void 마스크, 실제 접합면).
fn hand_map() -> (Labels, Mask, Vec<f64>) {
    let mut l = Labels::filled(W, H, 0);
    fill(&mut l, 0, 20, 0, 10, 1);
    fill(&mut l, 20, 40, 0, 10, 2);
    fill(&mut l, 2, 20, 10, 20, 3);
    fill(&mut l, 20, 40, 10, 20, 4);
    fill(&mut l, 2, 10, 10, 11, 1); // grain 1의 물결 조각
    fill(&mut l, 12, 16, 9, 10, 3); // grain 3의 다리(4열)
    fill(&mut l, 24, 32, 10, 14, 2); // grain 2의 다리(8열, 4행)
    fill(&mut l, 35, 37, 9, 10, 4); // grain 4의 좁은 다리(2열)
    let mut void = Mask::new(W, H);
    for y in 9..11 {
        for x in 30..32 {
            void.set(x, y, 1);
        }
    }
    let mut iface = vec![10.0; W];
    for v in iface.iter_mut().take(10).skip(2) {
        *v = 11.0; // 실제 접합면이 1행 아래: grain 1의 조각은 실제 접합면 위에 있다.
    }
    (l, void, iface)
}

fn full_region(l: &Labels) -> Regions {
    Regions::new(Mask {
        w: l.w,
        h: l.h,
        data: l.data.iter().map(|&v| u8::from(v != 0)).collect(),
    })
}

fn input<'a>(
    l: &'a Labels,
    r: &'a Regions,
    spanning: &'a [u32],
    void: Option<&'a Mask>,
    iface: Option<&'a [f64]>,
) -> BondTruthInput<'a> {
    BondTruthInput {
        labels: l,
        regions: r,
        line: BondLine::horizontal(10.0),
        spanning,
        void_mask: void,
        interface_px: iface,
        px_w_nm: PX,
        px_h_nm: PX,
    }
}

#[test]
fn wave_sliver_of_a_non_spanning_grain_is_not_a_bridge_but_spanning_grains_are() {
    let (l, void, iface) = hand_map();
    let r = full_region(&l);
    let spanning = [4, 2, 3, 3]; // 순서·중복 상관없음
    let bt = physical_bond(
        &input(&l, &r, &spanning, Some(&void), Some(&iface)),
        &Settings::default(),
        None,
    )
    .unwrap();

    // 직선 기준 답 지도(예전 참값).
    let s = &bt.straight.metrics;
    assert_eq!(s.overlap_cols, 38);
    assert_eq!(s.bridge_cols, 20);
    assert_eq!(bt.straight.bif.value, Some(20.0 / 38.0));
    let s_labels: Vec<u32> = s.straddlers.iter().map(|g| g.label).collect();
    assert_eq!(s_labels, vec![1, 2, 3]);
    assert_eq!(s.mean_depth_nm, Some(20.0)); // (10 + 40 + 10) / 3

    // 물리적 참값.
    assert_eq!(bt.min_bridge_nm, 40.0);
    assert_eq!(bt.overlap_cols, 38);
    assert_eq!(bt.overlap_length_nm, 380.0);
    assert_eq!(bt.bridge_cols, 10);
    assert_eq!(bt.bridge_length_nm, 100.0);
    assert_eq!(bt.bif, Some(10.0 / 38.0));
    let spans: Vec<(u32, usize, usize)> = bt
        .bridges
        .iter()
        .map(|b| (b.label, b.x_start, b.x_end))
        .collect();
    assert_eq!(spans, vec![(3, 12, 16), (2, 24, 30)]);
    let st: Vec<(u32, f64)> = bt
        .straddlers
        .iter()
        .map(|g| (g.label, g.depth_nm))
        .collect();
    assert_eq!(st, vec![(2, 40.0), (3, 10.0)]);
    assert_eq!(bt.mean_depth_nm, Some(25.0));
    assert_eq!(bt.d_max_nm, s.d_max_nm);
    let d = s.d_max_nm.unwrap();
    assert_eq!(bt.gpd, Some(25.0 / d));

    // 뺀 것과 진단 값.
    let ex: Vec<(u32, usize, usize)> = bt
        .excluded_bridges
        .iter()
        .map(|b| (b.label, b.x_start, b.x_end))
        .collect();
    assert_eq!(ex, vec![(1, 2, 10)]);
    assert_eq!(bt.spanning_grains, 3);
    assert_eq!(bt.spanning_without_bridge, vec![4]);
    let narrow: Vec<(u32, usize)> = bt
        .narrow_candidates
        .iter()
        .map(|b| (b.label, b.x_end - b.x_start))
        .collect();
    assert_eq!(narrow, vec![(4, 2)]);
    assert_eq!(bt.void_overlap_cols, 2);
    assert_eq!(bt.void_bridge_cols, 2);
    assert_eq!(bt.bulge_cols, Some(0));
    assert_eq!(bt.bif_grain_level, Some(10.0 / 38.0));
}

#[test]
fn spanning_grain_counts_only_where_it_crosses_the_real_interface() {
    // x 29에서 실제 접합면을 y = 15로 옮긴다. 그 열에서 grain 2(0~13행)는 실제 접합면 위에만 있고,
    // 실제 접합면 바로 위아래(14, 15행)는 grain 4다. 그러면 grain 2는 x 29에서 넘은 것이 아니고,
    // 직선 너머로 나온 10~13행은 물결 조각처럼 다룬다 -> grain 2의 다리는 x 24~28(5열).
    let (l, void, mut iface) = hand_map();
    iface[29] = 15.0;
    let r = full_region(&l);
    let spanning = [2, 3, 4];
    let s = Settings::default();
    let bt = physical_bond(
        &input(&l, &r, &spanning, Some(&void), Some(&iface)),
        &s,
        None,
    )
    .unwrap();
    let spans: Vec<(u32, usize, usize)> = bt
        .bridges
        .iter()
        .map(|b| (b.label, b.x_start, b.x_end))
        .collect();
    assert_eq!(spans, vec![(3, 12, 16), (2, 24, 29)]);
    assert_eq!(bt.bif, Some(9.0 / 38.0));
    assert_eq!(bt.bulge_cols, Some(1));
    // grain 단위로만 거르면 x 29도 다리로 센다.
    assert_eq!(bt.bif_grain_level, Some(10.0 / 38.0));
    // 깊이는 다른 열의 13행이 가장 깊으므로 그대로 4행.
    let st: Vec<(u32, f64)> = bt
        .straddlers
        .iter()
        .map(|g| (g.label, g.depth_nm))
        .collect();
    assert_eq!(st, vec![(2, 40.0), (3, 10.0)]);
    // 실제 접합면 자료가 없으면 열 단위 규칙을 쓰지 않는다.
    let none = physical_bond(&input(&l, &r, &spanning, Some(&void), None), &s, None).unwrap();
    assert_eq!(none.bif, Some(10.0 / 38.0));
    assert_eq!(none.bulge_cols, None);
}

#[test]
fn void_on_the_line_stays_in_the_denominator_and_is_never_a_bridge() {
    let (l, void, _) = hand_map();
    let r = full_region(&l);
    let spanning = [2, 3, 4];
    let s = Settings::default();
    let with_void = physical_bond(&input(&l, &r, &spanning, Some(&void), None), &s, None).unwrap();
    let no_void = physical_bond(&input(&l, &r, &spanning, None, None), &s, None).unwrap();
    // 분모는 void가 있어도 같다.
    assert_eq!(with_void.overlap_cols, 38);
    assert_eq!(no_void.overlap_cols, 38);
    // void를 모르면 void 열(x 30~31)도 grain 2의 다리로 센다.
    assert_eq!(no_void.bridge_cols, 12);
    assert_eq!(with_void.bridge_cols, 10);
    // void 열이 다리를 둘로 가르면 각 조각에 최소 폭이 따로 적용된다: void를 x 27~28로 옮기면
    // grain 2의 다리는 x 24~26(3열)과 x 29~31(3열)이 되어 둘 다 40 nm보다 좁다.
    let mut v2 = Mask::new(W, H);
    for y in 9..11 {
        for x in 27..29 {
            v2.set(x, y, 1);
        }
    }
    let split = physical_bond(&input(&l, &r, &spanning, Some(&v2), None), &s, None).unwrap();
    assert_eq!(split.bridge_cols, 4); // grain 3만 남는다
    assert_eq!(split.narrow_candidates.len(), 3); // grain 2의 두 조각 + grain 4
    assert_eq!(split.void_bridge_cols, 2);
}

#[test]
fn minimum_bridge_width_rule_is_the_same_as_the_measurement() {
    let (l, void, _) = hand_map();
    let r = full_region(&l);
    let spanning = [2, 3, 4];
    // 최소 폭 50 nm(5열): grain 3의 4열 다리가 빠지고 grain 2의 6열 다리만 남는다.
    let s = Settings {
        min_bridge_nm: 50.0,
        ..Settings::default()
    };
    let bt = physical_bond(&input(&l, &r, &spanning, Some(&void), None), &s, None).unwrap();
    assert_eq!(bt.min_bridge_nm, 50.0);
    assert_eq!(bt.bridge_cols, 6);
    assert_eq!(bt.bif, Some(6.0 / 38.0));
    let st: Vec<u32> = bt.straddlers.iter().map(|g| g.label).collect();
    assert_eq!(st, vec![2]);
    assert_eq!(bt.mean_depth_nm, Some(40.0));
    // 비교 묶음의 가장 큰 화소가 20 nm면 최소 폭은 3 x 20 = 60 nm(6열): 정확히 6열인 다리는 남는다.
    let bt = physical_bond(
        &input(&l, &r, &spanning, Some(&void), None),
        &Settings::default(),
        Some(20.0),
    )
    .unwrap();
    assert_eq!(bt.min_bridge_nm, 60.0);
    assert_eq!(bt.bridge_cols, 6);
    // 참값에는 걸친 grain 최소 깊이를 적용하지 않는다: 설정이 3이어도 결과가 같다.
    let deep = Settings {
        bridge_min_depth_px: 3,
        ..Settings::default()
    };
    let a = physical_bond(&input(&l, &r, &spanning, Some(&void), None), &deep, None).unwrap();
    let b = physical_bond(
        &input(&l, &r, &spanning, Some(&void), None),
        &Settings::default(),
        None,
    )
    .unwrap();
    assert_eq!(a, b);
    assert_eq!(a.straight.min_depth_px, 0);
}

#[test]
fn bad_inputs_give_errors_not_panics() {
    let (l, void, iface) = hand_map();
    let r = full_region(&l);
    let s = Settings::default();
    let small = Mask::new(3, 3);
    assert!(physical_bond(&input(&l, &r, &[2], Some(&small), None), &s, None).is_err());
    assert!(
        physical_bond(
            &input(&l, &r, &[2], Some(&void), Some(&iface[..5])),
            &s,
            None
        )
        .is_err()
    );
    let mut bad = input(&l, &r, &[2], None, None);
    bad.line = BondLine {
        y0: f64::NAN,
        slope: 0.0,
    };
    assert!(physical_bond(&bad, &s, None).is_err());
    // 화소 수보다 큰 번호: 새 번호 표를 입력 크기에 비례하게만 잡으므로 오류로 돌려준다.
    let mut huge = l.clone();
    huge.set(5, 5, u32::MAX);
    assert!(physical_bond(&input(&huge, &r, &[2], None, None), &s, None).is_err());
}

/// `pg_measure::bond_metrics`가 void를 계획서대로 다루는지 확인한다.
///
/// 계획서: "겹침 구간 안의 void는 분모에 넣는다", void는 grain이 아니므로 다리가 아니다.
/// `bond_metrics`에는 void 입력이 없어서, 자동 지도에서 접합선 위 void는 다음 둘 중 하나가 된다.
/// (가) void가 번호 하나를 받아 접합선 위아래에 걸치면 다리로 센다.
/// (나) void를 번호 0으로 두고 pad 마스크에서 빼면 그 열이 분모에서 빠진다.
/// 이 시험은 지금 동작을 그대로 적어 둔다(계획서와 다름. 결과 보고 open_issues에 적었다).
#[test]
fn bond_metrics_has_no_void_input_so_a_void_on_the_line_is_a_bridge_or_leaves_the_denominator() {
    let line = pg_measure::BondLine::horizontal(10.0);
    let scale = Scale {
        px_w_nm: PX,
        px_h_nm: PX,
    };
    let mut l = Labels::filled(W, H, 0);
    fill(&mut l, 0, W, 0, 10, 1);
    fill(&mut l, 0, W, 10, 20, 2);
    // (가) void(번호 9)가 8~11행, x 10~15(6열)에서 접합선을 가로지른다.
    fill(&mut l, 10, 16, 8, 12, 9);
    let all = Mask {
        w: W,
        h: H,
        data: vec![1; W * H],
    };
    let (up, lo) = split_mask_at_line(&all, &line).unwrap();
    let m = bond_metrics(&l, &up, &lo, None, &line, &scale, 40.0).unwrap();
    assert_eq!(m.overlap_cols, 40);
    assert_eq!(m.bridges.len(), 1);
    assert_eq!(m.bridges[0].label, 9);
    assert_eq!(m.bif, Some(6.0 / 40.0)); // 계획서대로면 0
    // (나) void를 번호 0으로 두고 마스크에서 뺀다.
    fill(&mut l, 10, 16, 8, 12, 0);
    let cu = Mask {
        w: W,
        h: H,
        data: l.data.iter().map(|&v| u8::from(v != 0)).collect(),
    };
    let (up, lo) = split_mask_at_line(&cu, &line).unwrap();
    let m = bond_metrics(&l, &up, &lo, None, &line, &scale, 40.0).unwrap();
    assert_eq!(m.overlap_cols, 34); // 계획서대로면 40
    assert_eq!(m.bif, Some(0.0));
}

#[test]
fn synthetic_truth_only_removes_bridges_of_non_spanning_grains_and_voids() {
    for (preset, seed) in [(Preset::Normal, 7u64), (Preset::Degraded, 11)] {
        let spec = SynthSpec::preset(preset, Layout::Bonded, Case::Case1, seed, 768, 512);
        let syn = generate(&spec).unwrap();
        let t = &syn.truth;
        assert_eq!(spanning_mismatch(t), 0, "spans_bond와 넘김 목록이 다르다");
        let regions = truth_regions(t);
        let s = Settings::default();
        let bt = bond_truth(t, &regions, &s, None).unwrap().unwrap();
        let again = bond_truth(t, &regions, &s, None).unwrap().unwrap();
        assert_eq!(bt, again, "결과가 결정적이지 않다");
        let spanning = spanning_labels(t);
        assert_eq!(bt.spanning_grains, spanning.len());
        // 참값의 걸친 grain은 모두 실제 접합면을 넘은 grain이다.
        for g in &bt.straddlers {
            assert!(spanning.binary_search(&g.label).is_ok());
        }
        // 뺀 다리는 모두 걸치지 않은 grain의 것이다.
        for b in &bt.excluded_bridges {
            assert!(spanning.binary_search(&b.label).is_err());
        }
        // 참값의 다리 열은 직선 기준 답 지도의 다리 열 안에 있다(빼기만 했다).
        let mut straight_col = vec![false; t.width];
        for b in &bt.straight.metrics.bridges {
            for c in &mut straight_col[b.x_start..b.x_end] {
                *c = true;
            }
        }
        for b in &bt.bridges {
            assert!(straight_col[b.x_start..b.x_end].iter().all(|&c| c));
        }
        assert_eq!(bt.overlap_cols, bt.straight.metrics.overlap_cols);
        assert!(bt.bridge_cols <= bt.straight.metrics.bridge_cols);
        let excluded: usize = bt
            .excluded_bridges
            .iter()
            .map(|b| b.x_end - b.x_start)
            .sum();
        assert!(bt.bridge_cols + excluded <= bt.straight.metrics.bridge_cols);
        // 물결이 있는 사전 설정에서는 직선 기준 답 지도가 걸치지 않은 grain의 조각을 다리로 센다.
        assert!(
            !bt.excluded_bridges.is_empty(),
            "{preset:?}: 뺀 다리가 없다"
        );
        assert!(bt.bif.unwrap() < bt.straight.bif.value.unwrap());
    }
}
