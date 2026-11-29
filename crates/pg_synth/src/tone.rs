//! grain 밝기 정하기.
//!
//! 밝기는 묶음(같은 밝기를 갖는 조각들) 단위로 정한다. 맞닿은 묶음끼리는 밝기 차가
//! 보장값 이상이어야 하고, 일부러 고른 "보이지 않는 쌍"만 거의 같은 밝기를 갖는다.
//!
//! 방법: (1) 보이지 않는 쌍을 한 정점으로 묶은 그래프를 만든다. (2) 차수가 작은 정점부터
//! 떼어 낸 순서를 거꾸로 따라가며, 보장값 간격으로 놓인 밝기 단계 가운데 이웃이 쓰지 않은
//! 단계를 고른다(평면 그래프는 단계가 6개면 반드시 풀린다). (3) 정점을 차례로 돌며 이웃과의
//! 간격을 지키는 범위 안에서 밝기를 다시 뽑아 단계 티가 나지 않게 한다.
//! 계산은 1/64 DN 단위의 정수로 해서 밝기 차가 f32에서도 정확히 나온다.

use std::cmp::Reverse;
use std::collections::BinaryHeap;

use crate::label::Labeled;
use crate::model::Model;
use crate::rng::Rng;
use crate::spec::SynthSpec;

/// 밝기 정수 단위: 1 DN = 64.
const UNIT: f64 = 64.0;
/// 밝기를 다시 뽑는 횟수(정점 전체를 도는 횟수).
const SWEEPS: usize = 4;

/// 밝기 배정 결과.
#[derive(Debug, Clone)]
pub(crate) struct ToneOut {
    /// 묶음별 밝기(DN).
    pub class_tone: Vec<f32>,
    /// `Labeled::pairs`의 쌍마다, 일부러 밝기를 같게 만든 쌍인지.
    pub pair_invisible: Vec<bool>,
    /// `Labeled::pairs`의 쌍마다, 일부러 밝기 차를 보장값 아래로 만든 약한 쌍인지.
    pub pair_weak: Vec<bool>,
    /// 이웃 최소 밝기 차를 보이지 않는 쌍과 약한 쌍을 뺀 모든 변에서 지켰는지.
    pub guarantee_met: bool,
}

/// `[lo, hi]`에서 막힌 구간들을 뺀 나머지(빈 구간들)를 돌려준다. 구간은 양 끝을 포함한다.
fn free_intervals(lo: i64, hi: i64, blocked: &mut [(i64, i64)], out: &mut Vec<(i64, i64)>) {
    out.clear();
    blocked.sort_unstable();
    let mut cursor = lo;
    for &(a, b) in blocked.iter() {
        if b < cursor {
            continue;
        }
        if a > hi {
            break;
        }
        if a > cursor {
            out.push((cursor, a - 1));
        }
        cursor = cursor.max(b + 1);
    }
    if cursor <= hi {
        out.push((cursor, hi));
    }
}

/// 빈 구간들에서 정수 하나를 고르게 뽑는다. 빈 구간이 없으면 `None`.
fn sample_free(free: &[(i64, i64)], rng: &mut Rng) -> Option<i64> {
    let total: i64 = free.iter().map(|&(a, b)| b - a + 1).sum();
    if total <= 0 {
        return None;
    }
    let mut r = rng.below(total as u64) as i64;
    for &(a, b) in free {
        let len = b - a + 1;
        if r < len {
            return Some(a + r);
        }
        r -= len;
    }
    None
}

/// 밝기 범위 안에서 가운데 쪽을 더 자주 뽑게 하는 가중치(최댓값 1).
/// `t = (v - lo) / (hi - lo)`에서 `1 - weight + weight * 삼각형(t)`이고 삼각형은 `peak`에서 1, 양 끝에서 0이다.
#[derive(Debug, Clone, Copy)]
struct MidWeight {
    lo: i64,
    hi: i64,
    weight: f64,
    peak: f64,
}

impl MidWeight {
    #[inline]
    fn at(&self, v: i64) -> f64 {
        let span = (self.hi - self.lo).max(1) as f64;
        let t = ((v - self.lo) as f64 / span).clamp(0.0, 1.0);
        let tri = if t <= self.peak {
            if self.peak > 0.0 { t / self.peak } else { 1.0 }
        } else if self.peak < 1.0 {
            (1.0 - t) / (1.0 - self.peak)
        } else {
            1.0
        };
        1.0 - self.weight + self.weight * tri
    }
}

/// 빈 구간들에서 정수 하나를 뽑는다. 가중치가 있으면 거부 표본으로 가운데 쪽을 더 자주 고른다
/// (16번 안에 받아들이지 못하면 마지막 후보를 쓴다). 빈 구간이 없으면 `None`.
fn sample_weighted(free: &[(i64, i64)], mid: Option<&MidWeight>, rng: &mut Rng) -> Option<i64> {
    let Some(m) = mid else {
        return sample_free(free, rng);
    };
    let mut last = None;
    for _ in 0..16 {
        let v = sample_free(free, rng)?;
        last = Some(v);
        if rng.f64() < m.at(v) {
            return last;
        }
    }
    last
}

/// 묶음별 밝기를 정한다.
///
/// 받는 것: 설정, 모형(조각의 부모와 넘김 주인을 본다), 번호 매기기 결과, 난수.
/// 돌려주는 것: 묶음별 밝기, 쌍별 "보이지 않는 쌍" 표시, 보장을 지켰는지.
pub(crate) fn assign_tones(
    spec: &SynthSpec,
    model: &Model,
    lab: &Labeled,
    rng: &mut Rng,
) -> ToneOut {
    let nc = model.class_count as usize;
    let t = &spec.tone;
    let lo = (t.range.0 * UNIT).ceil() as i64;
    let hi = ((t.range.1 * UNIT).floor() as i64).max(lo);
    let sep = (t.min_neighbor_diff_dn * UNIT).ceil() as i64;
    let soft = (t.surround_min_diff_dn * UNIT).ceil() as i64;
    let mid = (t.mid_weight > 0.0).then_some(MidWeight {
        lo,
        hi,
        weight: t.mid_weight,
        peak: t.mid_peak,
    });
    let mid = mid.as_ref();

    let class_of = |label: u32| lab.class_of_label[label as usize - 1];
    let mut visible = vec![false; nc];
    for &c in &lab.class_of_label {
        visible[c as usize] = true;
    }

    // 묶음 사이의 변: (작은 묶음, 큰 묶음, grain 쌍 수, 접합선을 건너는지).
    let mut raw_edges: Vec<(u32, u32, bool)> = lab
        .pairs
        .iter()
        .map(|p| {
            let (ca, cb) = (class_of(p.a), class_of(p.b));
            (ca.min(cb), ca.max(cb), p.across)
        })
        .collect();
    raw_edges.sort_unstable();
    let mut edges: Vec<(u32, u32, u32, bool)> = Vec::new();
    for &(a, b, across) in &raw_edges {
        match edges.last_mut() {
            Some(e) if e.0 == a && e.1 == b => {
                e.2 += 1;
                e.3 |= across;
            }
            _ => edges.push((a, b, 1, across)),
        }
    }

    // 보이지 않는 쌍 고르기. 접합선을 건너는 쌍, 넘김을 가진 묶음, 부모와 그 쌍정 띠는 뺀다.
    let mut class_parent = vec![u32::MAX; nc];
    for r in &model.raws {
        let c = r.class as usize;
        if class_parent[c] == u32::MAX {
            class_parent[c] = r.parent;
        }
    }
    let mut in_bridge = vec![false; nc];
    for e in &model.plan.events {
        in_bridge[model.raws[e.owner_raw as usize].class as usize] = true;
    }
    let mut mate = vec![u32::MAX; nc];
    let want = (t.invisible_fraction * lab.pairs.len() as f64).round() as u32;
    if want > 0 {
        let mut candidates: Vec<usize> = (0..edges.len())
            .filter(|&k| {
                let (a, b, _, across) = edges[k];
                let (a, b) = (a as usize, b as usize);
                !across && !in_bridge[a] && !in_bridge[b] && class_parent[a] != class_parent[b]
            })
            .collect();
        rng.shuffle(&mut candidates);
        let mut got = 0u32;
        for k in candidates {
            if got >= want {
                break;
            }
            let (a, b, pairs, _) = edges[k];
            if mate[a as usize] == u32::MAX && mate[b as usize] == u32::MAX {
                mate[a as usize] = b;
                mate[b as usize] = a;
                got += pairs;
            }
        }
    }

    // 정점: 화소가 있는 묶음 하나, 또는 보이지 않는 쌍 하나.
    let mut vertex_of = vec![u32::MAX; nc];
    let mut nv = 0usize;
    for c in 0..nc {
        if !visible[c] {
            continue;
        }
        let m = mate[c];
        if m != u32::MAX && (m as usize) < c && vertex_of[m as usize] != u32::MAX {
            vertex_of[c] = vertex_of[m as usize];
        } else {
            vertex_of[c] = nv as u32;
            nv += 1;
        }
    }
    let mut adj: Vec<Vec<u32>> = vec![Vec::new(); nv];
    for &(a, b, _, _) in &edges {
        let (va, vb) = (vertex_of[a as usize], vertex_of[b as usize]);
        if va != vb && va != u32::MAX && vb != u32::MAX {
            adj[va as usize].push(vb);
            adj[vb as usize].push(va);
        }
    }
    for list in adj.iter_mut() {
        list.sort_unstable();
        list.dedup();
    }
    // 정점별로 피하면 좋은 밝기(직접 맞닿은 절연막·보호층).
    let mut avoid: Vec<Vec<i64>> = vec![Vec::new(); nv];
    if soft > 0 {
        for c in 0..nc {
            let v = vertex_of[c];
            if v == u32::MAX {
                continue;
            }
            for &tone in &lab.surround[c] {
                let g = (tone as f64 * UNIT).round() as i64;
                if !avoid[v as usize].contains(&g) {
                    avoid[v as usize].push(g);
                }
            }
        }
    }

    let mut tone = vec![lo; nv];
    let mut blocked: Vec<(i64, i64)> = Vec::new();
    let mut free: Vec<(i64, i64)> = Vec::new();

    if sep > 0 && nv > 0 {
        // 차수가 가장 작은 정점부터 떼어 낸다.
        let mut deg: Vec<u32> = adj.iter().map(|l| l.len() as u32).collect();
        let mut removed = vec![false; nv];
        let mut heap: BinaryHeap<Reverse<(u32, u32)>> = (0..nv as u32)
            .map(|v| Reverse((deg[v as usize], v)))
            .collect();
        let mut order: Vec<u32> = Vec::with_capacity(nv);
        while let Some(Reverse((d, v))) = heap.pop() {
            if removed[v as usize] || d != deg[v as usize] {
                continue;
            }
            removed[v as usize] = true;
            order.push(v);
            for &n in &adj[v as usize] {
                if !removed[n as usize] {
                    deg[n as usize] -= 1;
                    heap.push(Reverse((deg[n as usize], n)));
                }
            }
        }
        // 거꾸로 돌며 밝기 단계를 고른다.
        let levels = (((hi - lo) / sep) + 1).max(1) as usize;
        let step = if levels > 1 {
            (hi - lo) / (levels as i64 - 1)
        } else {
            0
        };
        let mut level_of = vec![usize::MAX; nv];
        let mut taken = vec![false; levels];
        let mut options: Vec<usize> = Vec::with_capacity(levels);
        for &v in order.iter().rev() {
            let v = v as usize;
            taken.fill(false);
            for &n in &adj[v] {
                let ln = level_of[n as usize];
                if ln != usize::MAX {
                    taken[ln] = true;
                }
            }
            options.clear();
            for (k, &used) in taken.iter().enumerate() {
                let value = lo + k as i64 * step;
                if !used && !avoid[v].iter().any(|&g| (value - g).abs() < soft) {
                    options.push(k);
                }
            }
            if options.is_empty() {
                options.extend((0..levels).filter(|&k| !taken[k]));
            }
            let pick = if options.is_empty() {
                // 빈 단계가 없다: 이웃 단계에서 가장 먼 단계를 고른다(나중에 다시 뽑으며 고친다).
                let mut best = (0usize, -1i64);
                for k in 0..levels {
                    let mut near = i64::MAX;
                    for &n in &adj[v] {
                        let ln = level_of[n as usize];
                        if ln != usize::MAX {
                            near = near.min((ln as i64 - k as i64).abs());
                        }
                    }
                    if near > best.1 {
                        best = (k, near);
                    }
                }
                best.0
            } else {
                options[rng.below(options.len() as u64) as usize]
            };
            level_of[v] = pick;
            tone[v] = lo + pick as i64 * step;
        }
    }

    // 정점을 차례로 돌며, 이웃과의 간격을 지키는 범위 안에서 밝기를 다시 뽑는다.
    let sweeps = if sep > 0 { SWEEPS } else { 1 };
    for _ in 0..sweeps {
        for v in 0..nv {
            blocked.clear();
            if sep > 0 {
                for &n in &adj[v] {
                    let tn = tone[n as usize];
                    blocked.push((tn - sep + 1, tn + sep - 1));
                }
            }
            let hard = blocked.len();
            if soft > 0 {
                for &g in &avoid[v] {
                    blocked.push((g - soft + 1, g + soft - 1));
                }
            }
            free_intervals(lo, hi, &mut blocked, &mut free);
            let mut pick = sample_weighted(&free, mid, rng);
            if pick.is_none() && blocked.len() > hard {
                // 권장 간격까지 지킬 자리는 없다: 이웃 간격만 지킨다.
                blocked.clear();
                for &n in &adj[v] {
                    let tn = tone[n as usize];
                    blocked.push((tn - sep + 1, tn + sep - 1));
                }
                free_intervals(lo, hi, &mut blocked, &mut free);
                pick = sample_weighted(&free, mid, rng);
            }
            if let Some(value) = pick {
                tone[v] = value;
            }
        }
    }

    let mut guarantee_met = true;
    if sep > 0 {
        for (v, list) in adj.iter().enumerate() {
            for &n in list {
                if (tone[v] - tone[n as usize]).abs() < sep {
                    guarantee_met = false;
                }
            }
        }
    }

    // 묶음 밝기로 펼친다.
    let mid = (lo + hi) / 2;
    let mut class_tone: Vec<i64> = (0..nc)
        .map(|c| {
            let v = vertex_of[c];
            if v == u32::MAX { mid } else { tone[v as usize] }
        })
        .collect();
    // 보이지 않는 쌍에는 이웃과의 간격이 허락하는 만큼만 작은 차이를 준다.
    let eps = (t.invisible_max_diff_dn * UNIT).floor() as i64;
    let weak_want = (t.weak_fraction * lab.pairs.len() as f64).round() as u32;
    let mut cadj: Vec<Vec<u32>> = Vec::new();
    if eps > 0 || weak_want > 0 {
        cadj = vec![Vec::new(); nc];
        for &(a, b, _, _) in &edges {
            cadj[a as usize].push(b);
            cadj[b as usize].push(a);
        }
    }
    if eps > 0 {
        for a in 0..nc {
            let b = mate[a];
            if b == u32::MAX || (b as usize) < a {
                continue;
            }
            let b = b as usize;
            let base = class_tone[a];
            let mut slack = i64::MAX;
            if sep > 0 {
                for &n in cadj[a].iter().chain(cadj[b].iter()) {
                    let n = n as usize;
                    if n == a || n == b {
                        continue;
                    }
                    slack = slack.min((base - class_tone[n]).abs() - sep);
                }
            }
            let slack = slack.max(0);
            let delta = rng.below(eps as u64 + 1) as i64;
            let up = (delta / 2).min(slack).min(hi - base).max(0);
            let down = (delta - delta / 2).min(slack).min(base - lo).max(0);
            class_tone[a] = base + up;
            class_tone[b] = base - down;
        }
    }

    // 약한 경계: 고른 쌍의 한쪽 밝기를 다른 쪽에서 [약한 하한, 보장 차) 만큼 떨어진 값으로 옮긴다.
    // 옮기는 묶음의 다른 이웃과는 보장 차를 지키고, 한 묶음은 한 번만 옮기거나 기준이 된다.
    let mut weak_edge = vec![false; edges.len()];
    let weak_lo = (((t.invisible_max_diff_dn.max(0.0) + 0.5) * UNIT).ceil() as i64).max(1);
    if weak_want > 0 && sep > weak_lo {
        let mut candidates: Vec<usize> = (0..edges.len())
            .filter(|&k| {
                let (a, b, _, across) = edges[k];
                let (a, b) = (a as usize, b as usize);
                !across
                    && !in_bridge[a]
                    && !in_bridge[b]
                    && class_parent[a] != class_parent[b]
                    && mate[a] == u32::MAX
                    && mate[b] == u32::MAX
            })
            .collect();
        rng.shuffle(&mut candidates);
        // 한 묶음은 한 번만 옮긴다. 이미 약한 쌍을 가진 묶음을 옮길 때는 그 쌍의 밝기 차도
        // 약한 구간 안에 남게 한다.
        let mut moved = vec![false; nc];
        let mut partners: Vec<Vec<u32>> = vec![Vec::new(); nc];
        let mut got = 0u32;
        for k in candidates {
            if got >= weak_want {
                break;
            }
            let (a, b, pairs, _) = edges[k];
            let (a, b) = (a as usize, b as usize);
            if moved[a] && moved[b] {
                continue;
            }
            // 밝기 차를 몇 번 바꿔 뽑아 보며, 두 끝 가운데 하나를 위나 아래로 옮길 자리를 찾는다.
            let mut done = false;
            'try_move: for _ in 0..4 {
                let d = weak_lo + rng.below((sep - weak_lo) as u64) as i64;
                let sign = if rng.chance(0.5) { 1 } else { -1 };
                for (mv, fix) in [(b, a), (a, b)] {
                    if moved[mv] {
                        continue;
                    }
                    for s in [sign, -sign] {
                        let cand = class_tone[fix] + s * d;
                        if cand < lo || cand > hi {
                            continue;
                        }
                        let ok = cadj[mv].iter().all(|&n| {
                            let gap = (cand - class_tone[n as usize]).abs();
                            if n as usize == fix {
                                true
                            } else if partners[mv].contains(&n) {
                                gap >= weak_lo && gap < sep
                            } else {
                                gap >= sep
                            }
                        });
                        if ok {
                            class_tone[mv] = cand;
                            moved[mv] = true;
                            done = true;
                            break 'try_move;
                        }
                    }
                }
            }
            if done {
                partners[a].push(b as u32);
                partners[b].push(a as u32);
                weak_edge[k] = true;
                got += pairs;
            }
        }
    }

    let pair_invisible = lab
        .pairs
        .iter()
        .map(|p| {
            let (ca, cb) = (class_of(p.a), class_of(p.b));
            mate[ca as usize] == cb
        })
        .collect();
    let pair_weak = lab
        .pairs
        .iter()
        .map(|p| {
            let (ca, cb) = (class_of(p.a), class_of(p.b));
            let key = (ca.min(cb), ca.max(cb));
            edges
                .binary_search_by(|e| (e.0, e.1).cmp(&key))
                .is_ok_and(|k| weak_edge[k])
        })
        .collect();
    ToneOut {
        class_tone: class_tone
            .iter()
            .map(|&g| (g as f64 / UNIT) as f32)
            .collect(),
        pair_invisible,
        pair_weak,
        guarantee_met,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::label::label_grains;
    use crate::model::{KIND_DIEL, center_zones, stream, zone_index, zone_kind};

    fn run(spec: &SynthSpec) -> (Labeled, ToneOut) {
        let model = Model::build(spec).unwrap();
        let (w, h) = (spec.width, spec.height);
        let cz = center_zones(&model, w, h);
        let tone = |z: u32| (zone_kind(z) == KIND_DIEL).then(|| model.st.diel.tone(zone_index(z)));
        let lab = label_grains(&model, &cz.zones, &cz.upper, w, h, &tone);
        let out = assign_tones(spec, &model, &lab, &mut Rng::fork(spec.seed, stream::TONE));
        (lab, out)
    }

    fn base_spec() -> SynthSpec {
        let mut s = SynthSpec {
            width: 500,
            height: 300,
            px_nm: 8.0,
            ..SynthSpec::default()
        };
        s.grain.mean_size_nm = 160.0;
        s.grain.twin_fraction = 0.3;
        s
    }

    #[test]
    fn free_interval_arithmetic() {
        let mut blocked = vec![(5, 9), (-3, 1), (8, 12), (30, 40)];
        let mut free = Vec::new();
        free_intervals(0, 20, &mut blocked, &mut free);
        assert_eq!(free, vec![(2, 4), (13, 20)]);
        let mut rng = Rng::new(1);
        for _ in 0..200 {
            let v = sample_free(&free, &mut rng).unwrap();
            assert!((2..=4).contains(&v) || (13..=20).contains(&v));
        }
        let mut all = vec![(0, 20)];
        free_intervals(0, 20, &mut all, &mut free);
        assert!(free.is_empty());
        assert_eq!(sample_free(&free, &mut rng), None);
        let mut none = Vec::new();
        free_intervals(3, 7, &mut none, &mut free);
        assert_eq!(free, vec![(3, 7)]);
    }

    #[test]
    fn neighbours_keep_the_guaranteed_difference() {
        for seed in 1..5u64 {
            let mut spec = base_spec();
            spec.seed = seed;
            spec.tone.min_neighbor_diff_dn = 25.0;
            let (lab, out) = run(&spec);
            assert!(out.guarantee_met);
            assert!(lab.pairs.len() > 100);
            for p in &lab.pairs {
                let ta = out.class_tone[lab.class_of_label[p.a as usize - 1] as usize];
                let tb = out.class_tone[lab.class_of_label[p.b as usize - 1] as usize];
                assert!(
                    (ta - tb).abs() >= 25.0,
                    "쌍 ({}, {}) 밝기 차 {}",
                    p.a,
                    p.b,
                    (ta - tb).abs()
                );
                assert!((55.0..=205.0).contains(&ta) && (55.0..=205.0).contains(&tb));
            }
            assert!(out.pair_invisible.iter().all(|&b| !b));
        }
    }

    #[test]
    fn tones_are_spread_not_quantised() {
        let mut spec = base_spec();
        spec.tone.min_neighbor_diff_dn = 25.0;
        let (lab, out) = run(&spec);
        let mut tones: Vec<i64> = lab
            .class_of_label
            .iter()
            .map(|&c| (out.class_tone[c as usize] as f64 * 64.0).round() as i64)
            .collect();
        tones.sort_unstable();
        tones.dedup();
        // 단계는 7개뿐이지만 다시 뽑은 뒤에는 서로 다른 밝기가 훨씬 많다.
        assert!(tones.len() > 40, "서로 다른 밝기 {}개", tones.len());
    }

    #[test]
    fn invisible_pairs_follow_the_requested_fraction() {
        let mut spec = base_spec();
        spec.tone.min_neighbor_diff_dn = 12.0;
        spec.tone.invisible_fraction = 0.05;
        spec.tone.invisible_max_diff_dn = 2.0;
        let (lab, out) = run(&spec);
        assert!(out.guarantee_met);
        let invisible = out.pair_invisible.iter().filter(|&&b| b).count();
        let frac = invisible as f64 / lab.pairs.len() as f64;
        assert!((frac - 0.05).abs() < 0.015, "보이지 않는 쌍 비율 {frac}");
        for (p, &inv) in lab.pairs.iter().zip(out.pair_invisible.iter()) {
            let ta = out.class_tone[lab.class_of_label[p.a as usize - 1] as usize];
            let tb = out.class_tone[lab.class_of_label[p.b as usize - 1] as usize];
            if inv {
                assert!((ta - tb).abs() <= 2.0);
                assert!(!p.across);
            } else {
                assert!((ta - tb).abs() >= 12.0);
            }
        }
    }

    #[test]
    fn zero_guarantee_still_gives_tones_in_range() {
        let mut spec = base_spec();
        spec.tone.min_neighbor_diff_dn = 0.0;
        spec.tone.range = (100.0, 110.0);
        let (lab, out) = run(&spec);
        assert!(out.guarantee_met);
        for &c in &lab.class_of_label {
            let v = out.class_tone[c as usize];
            assert!((100.0..=110.0).contains(&v));
        }
    }
}
