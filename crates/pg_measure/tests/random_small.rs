//! 무작위로 만든 작은 지도 수천 개를 "가장 단순하게 다시 짠 계산"과 견준다.
//!
//! 구멍 난 영역, 한 화소짜리 구간, 영상 테두리에 붙은 영역, 한 줄짜리 영상처럼 손으로 만든 지도에
//! 잘 나오지 않는 모양에서 panic이 없고 값이 정의와 맞는지 본다. 난수는 고정 시드라 언제나 같은 지도가 나온다.

mod common;

use std::collections::BTreeMap;

use common::{Rng, assert_close};
use pg_img::{Labels, Mask};
use pg_measure::{
    BondLine, CutPiece, Dir, EndKind, Scale, Side, TestLine, bond_metrics, cut_labels_at_line, ecd,
    intercepts, split_mask_at_line, test_lines,
};

/// 무작위 지도 하나: 번호 지도, 영역 마스크, cut 마스크.
struct Case {
    w: usize,
    h: usize,
    labels: Labels,
    region: Mask,
    cut: Mask,
}

fn random_case(rng: &mut Rng) -> Case {
    let w = 1 + rng.below(16);
    let h = 1 + rng.below(14);
    // 영역: 절반은 영상 전체, 절반은 직사각형 하나. 거기서 화소를 드문드문 뺀다(구멍과 들쭉날쭉한 가장자리).
    let (x0, y0, x1, y1) = if rng.unit() < 0.5 {
        (0, 0, w, h)
    } else {
        let (x0, y0) = (rng.below(w), rng.below(h));
        (
            x0,
            y0,
            x0 + 1 + rng.below(w - x0),
            y0 + 1 + rng.below(h - y0),
        )
    };
    let hole_rate = [0.0, 0.03, 0.2][rng.below(3)];
    // 번호: 씨앗 몇 개의 Voronoi 덩어리(위아래로 이어지는 grain이 생긴다)에 낱알 잡음을 조금 섞는다.
    let seeds: Vec<(f64, f64)> = (0..1 + rng.below(6))
        .map(|_| (rng.unit() * w as f64, rng.unit() * h as f64))
        .collect();
    let noise_rate = [0.0, 0.0, 0.1][rng.below(3)];
    let mut labels = Labels::new(w, h);
    let mut region = Mask::new(w, h);
    let mut cut = Mask::new(w, h);
    for y in 0..h {
        for x in 0..w {
            let (cx, cy) = (x as f64 + 0.5, y as f64 + 0.5);
            let mut current = 1u32;
            let mut best = f64::INFINITY;
            for (i, &(sx, sy)) in seeds.iter().enumerate() {
                let d = (sx - cx) * (sx - cx) + (sy - cy) * (sy - cy);
                if d < best {
                    best = d;
                    current = i as u32 + 1;
                }
            }
            if rng.unit() < noise_rate {
                current = 7 + rng.below(3) as u32;
            }
            // 영역 밖에도 아무 번호나 둔다(0 포함). 영역 밖 번호는 결과에 영향을 주면 안 된다.
            labels.set(x, y, if rng.unit() < 0.5 { current } else { 0 });
            let inside = x >= x0 && x < x1 && y >= y0 && y < y1 && rng.unit() >= hole_rate;
            if inside {
                region.set(x, y, 1);
                labels.set(x, y, current);
            }
            // cut 마스크는 영역 안팎 가리지 않고 뿌린다(영역 안의 것은 무시돼야 한다).
            if rng.unit() < 0.25 {
                cut.set(x, y, 1);
            }
        }
    }
    Case {
        w,
        h,
        labels,
        region,
        cut,
    }
}

/// 시험선 하나를 정의 그대로 다시 센다: (구간 시작, 끝, k, 시작이 잘림, 끝이 잘림).
fn brute_runs(
    case: &Case,
    region: &Mask,
    cut: Option<&Mask>,
    line: &TestLine,
    min_run: usize,
) -> Vec<(usize, usize, usize, bool, bool)> {
    let n = match line.dir {
        Dir::Horizontal => case.w,
        Dir::Vertical => case.h,
    };
    let xy = |i: usize| match line.dir {
        Dir::Horizontal => (i, line.pos),
        Dir::Vertical => (line.pos, i),
    };
    let inside = |i: usize| {
        let (x, y) = xy(i);
        region.get(x, y) != 0
    };
    let label = |i: usize| {
        let (x, y) = xy(i);
        case.labels.get(x, y)
    };
    let in_cut = |i: usize| {
        let (x, y) = xy(i);
        cut.is_some_and(|c| c.get(x, y) != 0)
    };
    let mut out = Vec::new();
    for start in 0..n {
        // 구간의 시작: 영역 안이고, 바로 앞 화소가 없거나 영역 밖이다.
        if !inside(start) || (start > 0 && inside(start - 1)) {
            continue;
        }
        let mut end = start;
        while end < n && inside(end) {
            end += 1;
        }
        if end - start < min_run {
            continue;
        }
        let k = (start + 1..end)
            .filter(|&i| label(i) != label(i - 1))
            .count();
        let start_cut = start == 0 || in_cut(start - 1);
        let end_cut = end == n || in_cut(end);
        out.push((start, end, k, start_cut, end_cut));
    }
    out
}

/// 2진 van der Corput 값을 점화식으로 구한다: v(1) = 1/2, v(2j) = v(j)/2, v(2j+1) = v(j)/2 + 1/2.
/// 돌려주는 것은 (분자, 분모)이고 분모는 2의 거듭제곱이다.
fn vdc_fraction(j: u64) -> (u128, u128) {
    if j == 1 {
        return (1, 2);
    }
    let (num, den) = vdc_fraction(j / 2);
    if j.is_multiple_of(2) {
        (num, den * 2)
    } else {
        (num + den, den * 2)
    }
}

/// 시험선 위치를 정의 그대로 다시 구한다.
fn brute_positions(region: &Mask, dir: Dir, count: usize) -> Vec<usize> {
    let mut lo = usize::MAX;
    let mut hi = 0usize;
    for y in 0..region.h {
        for x in 0..region.w {
            if region.get(x, y) != 0 {
                let p = if dir == Dir::Horizontal { y } else { x };
                lo = lo.min(p);
                hi = hi.max(p);
            }
        }
    }
    if lo == usize::MAX || hi - lo < 4 {
        return Vec::new();
    }
    let (start, len) = (lo + 2, hi - lo + 1 - 4);
    let mut out = Vec::new();
    let mut j = 1u64;
    while out.len() < count.min(len) {
        let (num, den) = vdc_fraction(j);
        let pos = start + (num * len as u128 / den) as usize;
        if !out.contains(&pos) {
            out.push(pos);
        }
        j += 1;
    }
    out
}

#[test]
fn random_maps_match_the_plain_definition_of_intercepts() {
    let mut rng = Rng(0x1A7E_5EED);
    let mut checked_runs = 0usize;
    let mut cut_ends_seen = 0u64;
    for round in 0..3000 {
        let case = random_case(&mut rng);
        let scale = Scale {
            px_w_nm: 0.5 + 9.5 * rng.unit(),
            px_h_nm: 0.5 + 9.5 * rng.unit(),
        };
        let min_run = [0usize, 1, 2, 4][rng.below(4)];
        let use_cut = rng.unit() < 0.7;
        let cut = if use_cut { Some(&case.cut) } else { None };

        // 시험선 위치: 고정 순서 규칙과 같은지.
        for dir in [Dir::Horizontal, Dir::Vertical] {
            let count = rng.below(20);
            let got: Vec<usize> = test_lines(&case.region, dir, count)
                .iter()
                .map(|l| l.pos)
                .collect();
            assert_eq!(
                got,
                brute_positions(&case.region, dir, count),
                "{round}번째 지도의 시험선 위치"
            );
        }

        // 모든 행과 모든 열을 시험선으로 넣는다(순서는 뒤섞는다).
        let mut lines: Vec<TestLine> = (0..case.h)
            .map(|y| TestLine {
                dir: Dir::Horizontal,
                pos: y,
                order: y,
            })
            .chain((0..case.w).map(|x| TestLine {
                dir: Dir::Vertical,
                pos: x,
                order: x,
            }))
            .collect();
        for i in (1..lines.len()).rev() {
            lines.swap(i, rng.below(i + 1));
        }
        let r = intercepts(&case.labels, &case.region, cut, &scale, &lines, min_run).unwrap();
        assert_eq!(r.lines.len(), lines.len());

        let mut totals = [(0u64, 0u64, 0u64, 0u64), (0u64, 0u64, 0u64, 0u64)];
        for (rec, line) in r.lines.iter().zip(&lines) {
            assert_eq!(rec.line, *line);
            let want = brute_runs(&case, &case.region, cut, line, min_run);
            let got: Vec<_> = rec
                .runs
                .iter()
                .map(|run| {
                    (
                        run.start,
                        run.end,
                        run.k,
                        run.start_kind == EndKind::Cut,
                        run.end_kind == EndKind::Cut,
                    )
                })
                .collect();
            assert_eq!(got, want, "{round}번째 지도의 {line:?}");
            let slot = &mut totals[usize::from(line.dir == Dir::Vertical)];
            for run in &rec.runs {
                checked_runs += 1;
                // 기록이 서로 맞는지: 길이, 경계 수, 조각 길이의 합.
                assert_eq!(run.length_px, run.end - run.start);
                assert_eq!(run.k, run.boundaries.len());
                assert!(
                    run.boundaries
                        .windows(2)
                        .all(|p| p[0] < p[1] && p[0] > run.start && p[1] < run.end)
                );
                let pieces = run.pieces();
                assert_eq!(pieces.len(), run.k + 1);
                assert_eq!(
                    pieces.iter().map(|p| p.end - p.start).sum::<usize>(),
                    run.length_px
                );
                slot.0 += run.length_px as u64;
                slot.1 += run.k as u64;
                slot.2 += run.cut_ends() as u64;
                slot.3 += 1;
            }
        }
        for (d, (len, k, cuts, runs), px) in [
            (&r.horizontal, totals[0], scale.px_w_nm),
            (&r.vertical, totals[1], scale.px_h_nm),
        ] {
            assert_eq!(
                (d.total_length_px, d.boundaries, d.cut_ends, d.runs as u64),
                (len, k, cuts, runs)
            );
            cut_ends_seen += cuts;
            let weighted = (k + runs) as f64 - 0.5 * cuts as f64;
            assert_eq!(d.weighted_count, weighted);
            match d.mean_nm {
                Some(mean) => assert_close(mean, len as f64 * px / weighted),
                None => assert_eq!(weighted, 0.0),
            }
        }
        match (r.horizontal.mean_nm, r.vertical.mean_nm) {
            (Some(a), Some(b)) => {
                assert_close(r.mean_nm.unwrap(), (a + b) / 2.0);
                assert_close(r.v_over_h.unwrap(), b / a);
            }
            _ => assert_eq!((r.mean_nm, r.v_over_h), (None, None)),
        }
        // 짧은 구간을 버리지 않으면 가로 길이 합과 세로 길이 합이 모두 영역 화소 수다.
        if min_run <= 1 {
            let pixels = case.region.data.iter().filter(|&&v| v != 0).count() as u64;
            assert_eq!(r.horizontal.total_length_px, pixels);
            assert_eq!(r.vertical.total_length_px, pixels);
        }
    }
    // 시험이 실제로 많은 구간과 잘린 끝을 지나갔는지 확인한다.
    println!("무작위 절편: 구간 {checked_runs}개, 잘린 끝 {cut_ends_seen}개를 확인했습니다");
    assert!(checked_runs > 20_000, "확인한 구간 수 {checked_runs}");
    assert!(cut_ends_seen > 5_000, "잘린 끝 수 {cut_ends_seen}");
}

/// grain별 (넓이, x 합, y 합, 잘림)을 화소 쪽에서 본 정의대로 다시 센다.
fn brute_grains(
    case: &Case,
    region: &Mask,
    cut: Option<&Mask>,
) -> BTreeMap<u32, (u64, u64, u64, bool)> {
    let mut out: BTreeMap<u32, (u64, u64, u64, bool)> = BTreeMap::new();
    let (w, h) = (case.w, case.h);
    for y in 0..h {
        for x in 0..w {
            if region.get(x, y) == 0 {
                continue;
            }
            let entry = out.entry(case.labels.get(x, y)).or_default();
            entry.0 += 1;
            entry.1 += x as u64;
            entry.2 += y as u64;
            // 영상 테두리의 화소이거나, 네 이웃 가운데 "영역 밖이면서 cut 마스크인 화소"가 있으면 잘린 grain.
            let mut is_cut = x == 0 || y == 0 || x + 1 == w || y + 1 == h;
            if let Some(c) = cut {
                let neighbours = [
                    (x.wrapping_sub(1), y),
                    (x + 1, y),
                    (x, y.wrapping_sub(1)),
                    (x, y + 1),
                ];
                for (nx, ny) in neighbours {
                    if nx < w && ny < h && region.get(nx, ny) == 0 && c.get(nx, ny) != 0 {
                        is_cut = true;
                    }
                }
            }
            entry.3 |= is_cut;
        }
    }
    out
}

/// 잘리지 않은 grain의 ECD 평균과 개수(번호 오름차순으로 더한다).
fn brute_mean_ecd(grains: &BTreeMap<u32, (u64, u64, u64, bool)>, scale: &Scale) -> (usize, f64) {
    let mut count = 0usize;
    let mut sum = 0.0f64;
    for &(area, _, _, is_cut) in grains.values() {
        if !is_cut {
            count += 1;
            sum +=
                (4.0 * area as f64 * scale.px_w_nm * scale.px_h_nm / std::f64::consts::PI).sqrt();
        }
    }
    (count, sum)
}

#[test]
fn random_maps_match_the_plain_definition_of_ecd() {
    let mut rng = Rng(0x0ECD_0ECD);
    let mut cut_grains = 0usize;
    let mut uncut_grains = 0usize;
    for round in 0..3000 {
        let case = random_case(&mut rng);
        let scale = Scale {
            px_w_nm: 0.5 + 9.5 * rng.unit(),
            px_h_nm: 0.5 + 9.5 * rng.unit(),
        };
        let cut = if rng.unit() < 0.7 {
            Some(&case.cut)
        } else {
            None
        };
        let e = ecd(&case.labels, &case.region, cut, &scale).unwrap();
        let want = brute_grains(&case, &case.region, cut);
        assert_eq!(e.grains.len(), want.len(), "{round}번째 지도의 grain 수");
        for (g, (&label, &(area, sx, sy, is_cut))) in e.grains.iter().zip(&want) {
            assert_eq!(
                (g.label, g.area_px, g.cut),
                (label, area, is_cut),
                "{round}번째 지도"
            );
            let px_area = scale.px_w_nm * scale.px_h_nm;
            assert_close(g.area_nm2, area as f64 * px_area);
            assert_close(
                g.ecd_nm,
                (4.0 * area as f64 * px_area / std::f64::consts::PI).sqrt(),
            );
            assert_close(g.centroid_x, sx as f64 / area as f64 + 0.5);
            assert_close(g.centroid_y, sy as f64 / area as f64 + 0.5);
            if is_cut {
                cut_grains += 1;
            } else {
                uncut_grains += 1;
            }
        }
        let (count, sum) = brute_mean_ecd(&want, &scale);
        assert_eq!(e.uncut_count, count);
        match e.mean_ecd_nm {
            Some(mean) => assert_close(mean, sum / count as f64),
            None => assert_eq!(count, 0),
        }
        assert_eq!(e.uncut_ecds_nm().len(), count);
        // 넓이의 합은 영역 화소 수.
        let pixels = case.region.data.iter().filter(|&&v| v != 0).count() as u64;
        assert_eq!(e.grains.iter().map(|g| g.area_px).sum::<u64>(), pixels);
    }
    println!("무작위 ECD: 잘린 grain {cut_grains}개, 온전한 grain {uncut_grains}개를 확인했습니다");
    assert!(
        cut_grains > 3_000 && uncut_grains > 500,
        "잘린 grain {cut_grains}, 온전한 grain {uncut_grains}"
    );
}

#[test]
fn random_pairs_match_the_plain_definition_of_bond_metrics() {
    let mut rng = Rng(0xB1F_6BD);
    let mut bridges_seen = 0usize;
    let mut narrow_seen = 0usize;
    let mut upper_opposite = 0usize;
    let mut lower_opposite = 0usize;
    for round in 0..3000 {
        let case = random_case(&mut rng);
        let (w, h) = (case.w, case.h);
        let scale = Scale {
            px_w_nm: 0.5 + 9.5 * rng.unit(),
            px_h_nm: 0.5 + 9.5 * rng.unit(),
        };
        // 접합선: 가로선(정수·반정수 포함)과 기운 선을 섞는다. 기울기는 -1~1.
        let slope = match rng.below(4) {
            0 => 0.0,
            1 => (rng.unit() - 0.5) * 0.2,
            _ => (rng.unit() - 0.5) * 2.0,
        };
        let y0 = match rng.below(3) {
            0 => rng.below(h + 1) as f64,
            1 => rng.below(h + 1) as f64 + 0.5,
            _ => -1.0 + rng.unit() * (h as f64 + 2.0),
        };
        let line = BondLine { y0, slope };
        let cut = if rng.unit() < 0.5 {
            Some(&case.cut)
        } else {
            None
        };

        // 화소 중심이 선보다 위인지로 직접 가른다.
        let above = |x: usize, y: usize| (y as f64 + 0.5) < y0 + slope * (x as f64 + 0.5);
        let (upper, lower) = split_mask_at_line(&case.region, &line).unwrap();
        for y in 0..h {
            for x in 0..w {
                let inside = case.region.get(x, y) != 0;
                assert_eq!(
                    upper.get(x, y) != 0,
                    inside && above(x, y),
                    "{round}번째 지도"
                );
                assert_eq!(
                    lower.get(x, y) != 0,
                    inside && !above(x, y),
                    "{round}번째 지도"
                );
            }
        }

        // 자른 번호 지도: (원래 번호, 쪽)의 오름차순으로 1부터.
        let cut_map = cut_labels_at_line(&case.labels, &line).unwrap();
        let mut pairs: Vec<(u32, Side)> = Vec::new();
        for y in 0..h {
            for x in 0..w {
                let label = case.labels.get(x, y);
                if label != 0 {
                    let side = if above(x, y) {
                        Side::Upper
                    } else {
                        Side::Lower
                    };
                    pairs.push((label, side));
                }
            }
        }
        pairs.sort();
        pairs.dedup();
        let want_pieces: Vec<CutPiece> = pairs
            .iter()
            .map(|&(source, side)| CutPiece { source, side })
            .collect();
        assert_eq!(cut_map.pieces, want_pieces, "{round}번째 지도의 조각 출처");
        for y in 0..h {
            for x in 0..w {
                let label = case.labels.get(x, y);
                let want = if label == 0 {
                    0
                } else {
                    let side = if above(x, y) {
                        Side::Upper
                    } else {
                        Side::Lower
                    };
                    pairs.iter().position(|&p| p == (label, side)).unwrap() as u32 + 1
                };
                assert_eq!(cut_map.labels.get(x, y), want);
            }
        }

        // 접합면 지표. 최소 폭은 0, 1.5열, 2.5열 가운데 하나(폭이 문턱과 딱 겹치지 않게).
        let col_len = (scale.px_w_nm * scale.px_w_nm
            + (slope * scale.px_h_nm) * (slope * scale.px_h_nm))
            .sqrt();
        let min_cols = [0usize, 2, 3][rng.below(3)];
        let min_bridge = if min_cols == 0 {
            0.0
        } else {
            (min_cols as f64 - 0.5) * col_len
        };
        let m = bond_metrics(&case.labels, &upper, &lower, cut, &line, &scale, min_bridge).unwrap();
        assert_close(m.col_length_nm, col_len);

        // 겹침 열과, 같은 번호로 넘어간 열 묶음.
        let mut overlap = 0usize;
        let mut crossing: Vec<Option<u32>> = Vec::new();
        for x in 0..w {
            let s = (0..h).filter(|&y| above(x, y)).count();
            let mut c = None;
            if s >= 1 && s < h && upper.get(x, s - 1) != 0 && lower.get(x, s) != 0 {
                overlap += 1;
                if case.labels.get(x, s - 1) == case.labels.get(x, s) {
                    c = Some(case.labels.get(x, s));
                }
            }
            crossing.push(c);
        }
        let mut want_bridges = Vec::new();
        let mut want_narrow = Vec::new();
        let mut x = 0;
        while x < w {
            let Some(label) = crossing[x] else {
                x += 1;
                continue;
            };
            let start = x;
            while x < w && crossing[x] == Some(label) {
                x += 1;
            }
            if x - start >= min_cols {
                want_bridges.push((label, start, x));
            } else {
                want_narrow.push((label, start, x));
            }
        }
        let triple = |b: &pg_measure::Bridge| (b.label, b.x_start, b.x_end);
        assert_eq!(m.overlap_cols, overlap, "{round}번째 지도의 겹침 열 수");
        assert_eq!(
            m.bridges.iter().map(triple).collect::<Vec<_>>(),
            want_bridges
        );
        assert_eq!(
            m.narrow_candidates.iter().map(triple).collect::<Vec<_>>(),
            want_narrow
        );
        for b in m.bridges.iter().chain(&m.narrow_candidates) {
            assert_close(b.width_nm, (b.x_end - b.x_start) as f64 * col_len);
        }
        let bridge_cols: usize = want_bridges.iter().map(|b| b.2 - b.1).sum();
        assert_eq!(m.bridge_cols, bridge_cols);
        assert_close(m.overlap_length_nm, overlap as f64 * col_len);
        assert_close(m.bridge_length_nm, bridge_cols as f64 * col_len);
        match m.bif {
            Some(bif) => assert_close(bif, bridge_cols as f64 / overlap as f64),
            None => assert_eq!(overlap, 0),
        }
        bridges_seen += want_bridges.len();
        narrow_seen += want_narrow.len();

        // 걸친 grain의 반대쪽과 깊이: 화소의 네 모서리에서 점과 직선 사이의 거리(물리 좌표)를 모두 구한다.
        let mut want_labels: Vec<u32> = want_bridges.iter().map(|b| b.0).collect();
        want_labels.sort_unstable();
        want_labels.dedup();
        assert_eq!(
            m.straddlers.iter().map(|s| s.label).collect::<Vec<_>>(),
            want_labels
        );
        let (dx, dy) = (scale.px_w_nm, slope * scale.px_h_nm);
        let norm = (dx * dx + dy * dy).sqrt();
        let mut depth_sum = 0.0;
        for s in &m.straddlers {
            let area = |mask: &Mask| {
                (0..w * h)
                    .filter(|&i| mask.data[i] != 0 && case.labels.data[i] == s.label)
                    .count() as u64
            };
            let (up_area, lo_area) = (area(&upper), area(&lower));
            assert_eq!((s.upper_area_px, s.lower_area_px), (up_area, lo_area));
            let opposite = if lo_area <= up_area {
                Side::Lower
            } else {
                Side::Upper
            };
            assert_eq!(s.opposite, opposite);
            let side_mask = if opposite == Side::Lower {
                &lower
            } else {
                &upper
            };
            let mut depth = 0.0f64;
            for y in 0..h {
                for x in 0..w {
                    if side_mask.get(x, y) == 0 || case.labels.get(x, y) != s.label {
                        continue;
                    }
                    for (cx, cy) in [(x, y), (x + 1, y), (x, y + 1), (x + 1, y + 1)] {
                        let px = cx as f64 * scale.px_w_nm;
                        let py = cy as f64 * scale.px_h_nm - y0 * scale.px_h_nm;
                        depth = depth.max((dx * py - dy * px).abs() / norm);
                    }
                }
            }
            // 거리 공식이 달라 반올림이 조금 다르다: 상대 오차 1e-9로 견준다.
            assert!(
                (s.depth_nm - depth).abs() <= 1e-9 * depth.max(1e-9),
                "{round}번째 지도 grain {}: 깊이 {} / {}",
                s.label,
                s.depth_nm,
                depth
            );
            assert!(s.depth_nm > 0.0);
            depth_sum += s.depth_nm;
            if opposite == Side::Lower {
                lower_opposite += 1;
            } else {
                upper_opposite += 1;
            }
        }
        assert_eq!(m.depth_count, want_labels.len());
        assert_close(m.depth_sum_nm, depth_sum);

        // pad별 평균 ECD와 GPD.
        let (up_count, up_sum) = brute_mean_ecd(&brute_grains(&case, &upper, cut), &scale);
        let (lo_count, lo_sum) = brute_mean_ecd(&brute_grains(&case, &lower, cut), &scale);
        assert_eq!((m.upper_ecd_count, m.lower_ecd_count), (up_count, lo_count));
        let mean = |count: usize, sum: f64| (count > 0).then(|| sum / count as f64);
        let (up_mean, lo_mean) = (mean(up_count, up_sum), mean(lo_count, lo_sum));
        for (got, want) in [
            (m.upper_mean_ecd_nm, up_mean),
            (m.lower_mean_ecd_nm, lo_mean),
        ] {
            match (got, want) {
                (Some(g), Some(w)) => assert_close(g, w),
                (None, None) => {}
                _ => panic!("{round}번째 지도: 평균 ECD {got:?} / {want:?}"),
            }
        }
        let d_max = match (up_mean, lo_mean) {
            (Some(a), Some(b)) => Some(a.max(b)),
            (a, b) => a.or(b),
        };
        match (m.d_max_nm, d_max) {
            (Some(g), Some(w)) => assert_close(g, w),
            (None, None) => {}
            other => panic!("{round}번째 지도: D_max {other:?}"),
        }
        match (m.gpd, d_max, want_labels.is_empty()) {
            (Some(gpd), Some(d), false) => {
                assert_close(gpd, depth_sum / want_labels.len() as f64 / d)
            }
            (None, _, true) | (None, None, _) => {}
            other => panic!("{round}번째 지도: GPD {other:?}"),
        }
    }
    // 시험이 다리, 좁은 후보, 두 가지 반대쪽을 모두 충분히 지나갔는지 확인한다.
    println!(
        "무작위 접합면: 다리 {bridges_seen}개, 좁은 후보 {narrow_seen}개, 반대쪽이 위 {upper_opposite}개·아래 {lower_opposite}개를 확인했습니다"
    );
    assert!(
        bridges_seen > 1_000 && narrow_seen > 300,
        "다리 {bridges_seen}, 좁은 후보 {narrow_seen}"
    );
    assert!(
        upper_opposite > 150 && lower_opposite > 150,
        "반대쪽이 위 {upper_opposite}, 아래 {lower_opposite}"
    );
}
