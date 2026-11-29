//! 접합면 넘김(bridge)과 BIF: 목표한 비율이 번호 지도에서 그대로 재어지는지,
//! 넘김 목록의 폭·깊이가 번호 지도와 맞는지 본다.

mod common;

use common::{measured_bif, quiet, rows_about_line, spec_with};
use pg_synth::{BridgeKind, BridgeRecord, Case, Layout, SynthSpec, Truth, generate};

fn bonded(target: f64, seed: u64, case: Case) -> SynthSpec {
    spec_with(|s| {
        s.seed = seed;
        s.case = case;
        s.layout = Layout::Bonded;
        s.bridge.target_bif = target;
    })
}

/// 번호 지도에서 `label`이 접합선 바로 위와 바로 아래 화소에 모두 있는 열의 수.
fn bridged_columns(t: &Truth, label: u32) -> usize {
    let line = t.bond_line.expect("접합선");
    let (w, h) = (t.width, t.scan_height as i64);
    let mut n = 0;
    for x in 0..w {
        let (ru, rl) = rows_about_line(&line, x);
        if ru < 0 || rl >= h {
            continue;
        }
        if t.labels.data[ru as usize * w + x] == label
            && t.labels.data[rl as usize * w + x] == label
        {
            n += 1;
        }
    }
    n
}

/// `label`의 화소 가운데 접합선 위쪽(`upper_side`)이나 아래쪽에 있는 것의,
/// 화소 중심에서 접합선까지의 가장 큰 세로 거리(화소). 그쪽에 화소가 없으면 `None`.
fn reach_px(t: &Truth, label: u32, upper_side: bool) -> Option<f64> {
    let line = t.bond_line.expect("접합선");
    let (w, h) = (t.width, t.scan_height);
    let mut best: Option<f64> = None;
    for y in 0..h {
        for x in 0..w {
            if t.labels.data[y * w + x] != label {
                continue;
            }
            let d = y as f64 + 0.5 - line.y_at(x as f64 + 0.5);
            let on_side = if upper_side { d < 0.0 } else { d >= 0.0 };
            if on_side {
                best = Some(best.map_or(d.abs(), |b| b.max(d.abs())));
            }
        }
    }
    best
}

/// 번호마다 (접합선 위쪽 화소 수, 아래쪽 화소 수).
fn side_counts(t: &Truth) -> Vec<(u32, u32)> {
    let line = t.bond_line.expect("접합선");
    let (w, h) = (t.width, t.scan_height);
    let mut out = vec![(0u32, 0u32); t.grains.len()];
    for y in 0..h {
        for x in 0..w {
            let l = t.labels.data[y * w + x];
            if l == 0 {
                continue;
            }
            if (y as f64 + 0.5) < line.y_at(x as f64 + 0.5) {
                out[l as usize - 1].0 += 1;
            } else {
                out[l as usize - 1].1 += 1;
            }
        }
    }
    out
}

#[test]
fn measured_bif_follows_target() {
    for &target in &[0.0, 0.3, 0.7] {
        for case in [Case::Case1, Case::Case2] {
            for seed in 1..=4u64 {
                let out = generate(&bonded(target, seed, case)).expect("생성");
                let t = &out.truth;
                let (bif, both) = measured_bif(t);
                let (a, b) = t.overlap_px.expect("겹친 구간");
                assert!(
                    (both as f64 - (b - a)).abs() <= 2.0,
                    "겹친 열 {both}, 답 {:.1}",
                    b - a
                );
                eprintln!(
                    "{case:?} 씨앗 {seed}: 목표 {target}, 넣은 값 {:.3}, 잰 값 {bif:.3}, 넘김 {}개",
                    t.bif_designed,
                    t.bridges.len()
                );
                assert_eq!(t.bif_target, target);
                assert!(
                    (bif - target).abs() <= 0.1,
                    "{case:?} 씨앗 {seed}: 목표 {target}, 번호 지도에서 잰 값 {bif:.3}"
                );
                assert!(
                    (t.bif_designed - target).abs() <= 0.05,
                    "{case:?} 씨앗 {seed}: 목표 {target}, 넣은 값 {:.3}",
                    t.bif_designed
                );
                assert!(
                    (bif - t.bif_designed).abs() <= 0.03,
                    "{case:?} 씨앗 {seed}: 넣은 값 {:.3}, 잰 값 {bif:.3}",
                    t.bif_designed
                );
            }
        }
    }
}

#[test]
fn zero_target_has_no_bridges() {
    for case in [Case::Case1, Case::Case2] {
        let out = generate(&bonded(0.0, 11, case)).expect("생성");
        let t = &out.truth;
        assert!(t.bridges.is_empty());
        assert_eq!(t.bif_designed, 0.0);
        assert!(t.grains.iter().all(|g| !g.spans_bond));
        assert_eq!(measured_bif(t).0, 0.0);
        // 접합선을 사이에 둔 이웃 쌍은 있고, 모두 눈에 보이는 경계다.
        let across: Vec<_> = t.neighbor_pairs.iter().filter(|p| p.across_bond).collect();
        assert!(across.len() >= 10);
        assert!(across.iter().all(|p| !p.invisible));
    }
    // 단독 pad에는 접합선도 넘김도 없다.
    let single = spec_with(|s| {
        s.layout = Layout::Single;
        s.bridge.target_bif = 0.7;
    });
    let t = generate(&single).expect("생성").truth;
    assert!(t.bond_line.is_none() && t.bridges.is_empty());
    assert_eq!((t.bif_target, t.bif_designed), (0.0, 0.0));
    assert!(t.grains.iter().all(|g| !g.spans_bond));
}

#[test]
fn spanning_grains_are_exactly_the_bridges() {
    for (seed, case, target) in [
        (1u64, Case::Case1, 0.3),
        (2, Case::Case2, 0.5),
        (3, Case::Case1, 0.7),
    ] {
        let t = generate(&bonded(target, seed, case)).expect("생성").truth;
        let sides = side_counts(&t);
        let mut from_map: Vec<u32> = Vec::new();
        for (k, g) in t.grains.iter().enumerate() {
            let (up, low) = sides[k];
            assert_eq!(up + low, g.pixels);
            assert_eq!(
                g.spans_bond,
                up > 0 && low > 0,
                "grain {}: 위 {up}화소, 아래 {low}화소",
                g.label
            );
            if g.spans_bond {
                from_map.push(g.label);
            }
        }
        let mut from_list: Vec<u32> = t.bridges.iter().map(|b| b.label).collect();
        from_list.sort_unstable();
        let before = from_list.len();
        from_list.dedup();
        assert_eq!(before, from_list.len(), "한 grain에 넘김이 둘 이상 적혔다");
        assert_eq!(from_map, from_list, "{case:?} 씨앗 {seed}");
        assert!(!from_list.is_empty());
    }
}

#[test]
fn bridge_records_match_label_map() {
    let mut bulges = 0usize;
    let mut bulge_width_ok = 0usize;
    let mut bulge_depth_ok = 0usize;
    let mut merges = 0usize;
    let mut merge_width_ok = 0usize;
    for (seed, case) in [
        (1u64, Case::Case1),
        (2, Case::Case2),
        (3, Case::Case1),
        (4, Case::Case2),
    ] {
        let t = generate(&bonded(0.5, seed, case)).expect("생성").truth;
        let line = t.bond_line.expect("접합선");
        let (w, h) = (t.width, t.scan_height as i64);
        let (ov_a, ov_b) = t.overlap_px.expect("겹친 구간");
        let mut sorted: Vec<&BridgeRecord> = t.bridges.iter().collect();
        sorted.sort_by(|p, q| p.x_start_px.total_cmp(&q.x_start_px));
        // 구간은 겹친 구간 안에 있고 서로 겹치지 않는다.
        for pair in sorted.windows(2) {
            assert!(pair[0].x_end_px <= pair[1].x_start_px + 1e-9);
        }
        let mut width_sum = 0.0;
        for br in &t.bridges {
            let want = br.x_end_px - br.x_start_px;
            assert!(want > 0.0);
            assert!(br.x_start_px >= ov_a - 1e-9 && br.x_end_px <= ov_b + 1e-9);
            assert!((br.width_nm - want * t.px_w_nm).abs() <= 1e-6 * br.width_nm.max(1.0));
            width_sum += want;

            // 구간 안쪽 열에서는 접합선 위아래가 모두 이 grain이다.
            let first = (br.x_start_px + 1.5).ceil() as i64;
            let last = (br.x_end_px - 1.5).floor() as i64 - 1;
            let mut inside = 0;
            let mut inside_ok = 0;
            for x in first.max(0)..=last.min(w as i64 - 1) {
                let x = x as usize;
                let (ru, rl) = rows_about_line(&line, x);
                if ru < 0 || rl >= h {
                    continue;
                }
                inside += 1;
                if t.labels.data[ru as usize * w + x] == br.label
                    && t.labels.data[rl as usize * w + x] == br.label
                {
                    inside_ok += 1;
                }
            }
            let run = bridged_columns(&t, br.label) as f64;
            match br.kind {
                BridgeKind::Merged => {
                    merges += 1;
                    // 합친 grain의 경계는 접합선을 비스듬히 지나므로 접합선 위아래 반 화소에서 조금 다르다.
                    assert!(
                        (run - want).abs() <= 8.0 && inside_ok + 6 >= inside,
                        "{case:?} 씨앗 {seed} grain {}: 합친 폭 {want:.1}px, 번호 지도 {run}열, 안쪽 {inside_ok}/{inside}",
                        br.label
                    );
                    if (run - want).abs() <= 2.5 {
                        merge_width_ok += 1;
                    }
                    // 깊이는 넓이가 작은 쪽을 번호 지도에서 잰 값이다.
                    let g = &t.grains[br.label as usize - 1];
                    let sides = side_counts(&t)[br.label as usize - 1];
                    assert_eq!(sides.0 + sides.1, g.pixels);
                    let small_is_upper = sides.0 <= sides.1;
                    let reach = reach_px(&t, br.label, small_is_upper).expect("양쪽에 화소가 있다");
                    let depth = (reach + 0.5) * t.px_h_nm;
                    assert!(
                        (depth - br.depth_nm).abs() <= 1e-6 * depth,
                        "합친 grain {} 깊이 {depth:.3} nm, 기록 {:.3} nm",
                        br.label,
                        br.depth_nm
                    );
                }
                BridgeKind::UpperIntoLower | BridgeKind::LowerIntoUpper => {
                    bulges += 1;
                    assert_eq!(inside_ok, inside, "grain {} 구간 안쪽", br.label);
                    assert!(
                        run <= want + 1.5 && run >= want - 6.0,
                        "{case:?} 씨앗 {seed} grain {}: 넘김 폭 {want:.1}px, 번호 지도 {run}열",
                        br.label
                    );
                    if (run - want).abs() <= 1.5 {
                        bulge_width_ok += 1;
                    }
                    let into_upper = br.kind == BridgeKind::LowerIntoUpper;
                    let reach = reach_px(&t, br.label, into_upper).expect("넘어간 화소가 있다");
                    let got = reach + 0.5;
                    let want_depth = br.depth_nm / t.px_h_nm;
                    assert!(
                        (got - want_depth).abs() <= 4.0,
                        "{case:?} 씨앗 {seed} grain {}: 깊이 {want_depth:.1}px, 번호 지도 {got:.1}px",
                        br.label
                    );
                    if (got - want_depth).abs() <= 1.0 {
                        bulge_depth_ok += 1;
                    }
                }
            }
        }
        // 넣은 BIF는 구간 폭의 합을 겹친 길이로 나눈 값이다.
        let designed = width_sum / (ov_b - ov_a);
        assert!(
            (designed - t.bif_designed).abs() <= 1e-9,
            "{designed} / {}",
            t.bif_designed
        );
    }
    eprintln!(
        "반타원 {bulges}개(폭 맞음 {bulge_width_ok}, 깊이 맞음 {bulge_depth_ok}), 합침 {merges}개(폭 맞음 {merge_width_ok})"
    );
    assert!(
        bulges >= 10 && merges >= 3,
        "반타원 {bulges}개, 합침 {merges}개"
    );
    assert!(
        bulge_width_ok * 10 >= bulges * 9,
        "폭이 맞는 반타원 넘김 {bulge_width_ok}/{bulges}"
    );
    assert!(
        bulge_depth_ok * 10 >= bulges * 9,
        "깊이가 맞는 반타원 넘김 {bulge_depth_ok}/{bulges}"
    );
    assert!(
        merge_width_ok * 10 >= merges * 7,
        "폭이 맞는 합침 {merge_width_ok}/{merges}"
    );
}

#[test]
fn merged_fraction_controls_kinds() {
    let mut merged_len = [0.0f64; 2];
    let mut bulge_len = [0.0f64; 2];
    for seed in 1..=3u64 {
        for (k, mf) in [0.0, 1.0].into_iter().enumerate() {
            let mut s = bonded(0.5, seed, Case::Case1);
            s.bridge.merged_fraction = mf;
            // 쌍정이 없으면 모든 grain이 합침 후보가 된다.
            s.grain.twin_fraction = 0.0;
            let t = generate(&s).expect("생성").truth;
            for br in &t.bridges {
                if br.kind == BridgeKind::Merged {
                    merged_len[k] += br.width_nm;
                } else {
                    bulge_len[k] += br.width_nm;
                }
            }
            assert!((measured_bif(&t).0 - 0.5).abs() <= 0.1);
        }
    }
    eprintln!("합친 비율 0: {merged_len:?} / 반타원 {bulge_len:?}");
    assert_eq!(merged_len[0], 0.0, "합친 비율 0인데 합친 grain이 있다");
    assert!(bulge_len[0] > 0.0);
    assert!(
        merged_len[1] > 2.0 * bulge_len[1],
        "합친 비율 1: 합침 {:.0} nm, 반타원 {:.0} nm",
        merged_len[1],
        bulge_len[1]
    );
}

#[test]
fn bridges_work_with_misalignment_rotation_and_sizes() {
    let variants: Vec<(&str, SynthSpec)> = vec![
        ("어긋남", {
            let mut s = bonded(0.4, 5, Case::Case1);
            s.misalign_nm = 500.0;
            s
        }),
        ("회전", {
            let mut s = bonded(0.4, 6, Case::Case2);
            s.rotation_deg = 3.0;
            s
        }),
        ("회전과 어긋남", {
            let mut s = bonded(0.6, 7, Case::Case1);
            s.rotation_deg = -2.0;
            s.misalign_nm = -350.0;
            s.lower.width_nm = 3400.0;
            s
        }),
        ("작은 영상", {
            let mut s = SynthSpec::preset(
                pg_synth::Preset::Normal,
                Layout::Bonded,
                Case::Case1,
                8,
                640,
                420,
            );
            s.bridge.target_bif = 0.5;
            s
        }),
        ("큰 grain", {
            let mut s = bonded(0.3, 9, Case::Case1);
            s.grain.mean_size_nm = 600.0;
            s
        }),
        ("작은 grain", {
            let mut s = bonded(0.7, 10, Case::Case2);
            s.grain.mean_size_nm = 150.0;
            s
        }),
    ];
    for (name, spec) in variants {
        let t = generate(&spec).expect("생성").truth;
        let (bif, both) = measured_bif(&t);
        let (a, b) = t.overlap_px.expect("겹친 구간");
        assert!(
            (both as f64 - (b - a)).abs() <= 3.0,
            "{name}: 겹친 열 {both}, 답 {:.1}",
            b - a
        );
        assert!(
            (bif - spec.bridge.target_bif).abs() <= 0.1,
            "{name}: 목표 {}, 넣은 값 {:.3}, 잰 값 {bif:.3}",
            spec.bridge.target_bif,
            t.bif_designed
        );
        // 접합선을 넘은 grain은 넘김 목록에 있는 것뿐이다.
        let mut listed: Vec<u32> = t.bridges.iter().map(|b| b.label).collect();
        listed.sort_unstable();
        let spanning: Vec<u32> = t
            .grains
            .iter()
            .filter(|g| g.spans_bond)
            .map(|g| g.label)
            .collect();
        assert_eq!(listed, spanning, "{name}");
    }
}

#[test]
fn bridged_grain_is_one_tone_across_the_line() {
    let mut s = bonded(0.5, 21, Case::Case1);
    quiet(&mut s);
    let out = generate(&s).expect("생성");
    let t = &out.truth;
    let line = t.bond_line.expect("접합선");
    let (w, h) = (t.width, t.scan_height as i64);
    let mut checked = 0;
    for br in &t.bridges {
        let tone = t.grains[br.label as usize - 1].tone;
        let first = (br.x_start_px + 3.0).ceil() as i64;
        let last = (br.x_end_px - 3.0).floor() as i64 - 1;
        for x in first.max(0)..=last.min(w as i64 - 1) {
            let x = x as usize;
            let (ru, rl) = rows_about_line(&line, x);
            if ru < 1 || rl + 1 >= h {
                continue;
            }
            // 접합선 위아래 두 화소씩이 모두 이 grain이면 밝기가 기록한 값 그대로다(선이 보이지 않는다).
            let rows = [ru - 1, ru, rl, rl + 1];
            if rows
                .iter()
                .any(|&r| t.labels.data[r as usize * w + x] != br.label)
            {
                continue;
            }
            for r in [ru, rl] {
                let v = out.gray8.data[r as usize * w + x] as f32;
                assert!(
                    (v - tone).abs() <= 0.5,
                    "grain {} ({x}, {r}): 영상 {v}, 기록 {tone}",
                    br.label
                );
            }
            checked += 1;
        }
    }
    assert!(checked >= 100, "확인한 열이 {checked}개뿐이다");
}
