//! 화소 중심의 구역 지도에서 grain 번호 지도와 이웃 관계를 만든다.
//!
//! grain 하나는 "같은 밝기 묶음에 속하고 4-이웃으로 이어진 Cu 화소의 덩어리"다.
//! 그래서 쌍정 띠로 갈라진 부모 조각들은 서로 다른 번호가 되고, 접합면을 넘어 합쳐진
//! 조각과 파고든 반타원은 출발한 grain과 한 번호가 된다.
//! 번호는 위에서 아래로, 왼쪽에서 오른쪽으로 처음 나타나는 순서로 1부터 매긴다.
//!
//! 뾰족한 끝이 화소 격자에서 끊겨 생긴 부스러기(본체와 대각선으로만 닿는 몇 화소)는
//! grain으로 치지 않고 맞닿은 grain에 넣는다. 그래서 번호 하나는 늘 4-이웃으로 이어진 한 덩어리다.

use crate::model::{KIND_CU, Model, zone_index, zone_kind};

/// 맞닿은 grain 한 쌍(밝기를 정하기 전).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct LabelPair {
    /// 작은 쪽 번호.
    pub a: u32,
    /// 큰 쪽 번호.
    pub b: u32,
    /// 맞닿은 화소 변의 수.
    pub edge_px: u32,
    /// 접합선을 사이에 둔 변이 있는지.
    pub across: bool,
}

/// 번호 매기기의 결과. `[label - 1]`로 찾는 배열은 grain별 값이다.
#[derive(Debug, Clone)]
pub(crate) struct Labeled {
    /// 번호 지도(스캔 영역, 행 우선).
    pub labels: Vec<u32>,
    /// grain 수.
    pub count: u32,
    /// grain별 밝기 묶음 번호.
    pub class_of_label: Vec<u32>,
    /// grain별 화소 수.
    pub pixels: Vec<u32>,
    /// grain별 위쪽 pad 편(실제 접합면 위) 화소 수.
    pub upper_px: Vec<u32>,
    /// grain별 주 조각(화소가 가장 많은 조각)의 raw 번호.
    pub primary_raw: Vec<u32>,
    /// 조각(raw)별 주 grain 번호. 화소가 없으면 0.
    pub label_of_raw: Vec<u32>,
    /// 맞닿은 grain 쌍(`(a, b)` 오름차순).
    pub pairs: Vec<LabelPair>,
    /// 밝기 묶음별로, 직접 맞닿은 Cu 밖 재료(절연막·보호층·층·면 선)의 밝기 목록.
    pub surround: Vec<Vec<f32>>,
}

fn find(parent: &mut [u32], mut i: u32) -> u32 {
    while parent[i as usize] != i {
        let up = parent[parent[i as usize] as usize];
        parent[i as usize] = up;
        i = up;
    }
    i
}

/// 본체가 아닌 덩어리가 이 화소 수 이하이면 부스러기로 보고 맞닿은 grain에 넣는다.
const FRAGMENT_MAX_PX: u32 = 12;

/// 조각(raw)마다 `(grain 번호, 화소 수)` 목록을 만든다. 조각 하나는 보통 grain 하나에만 들어간다.
fn count_raw_labels(labels: &[u32], zones: &[u32], n_raws: usize) -> Vec<Vec<(u32, u32)>> {
    let mut counts: Vec<Vec<(u32, u32)>> = vec![Vec::new(); n_raws];
    let mut add_run = |raw: u32, label: u32, run: u32| {
        if run == 0 {
            return;
        }
        let list = &mut counts[raw as usize];
        match list.iter_mut().find(|e| e.0 == label) {
            Some(e) => e.1 += run,
            None => list.push((label, run)),
        }
    };
    let (mut run_raw, mut run_label, mut run_len) = (0u32, 0u32, 0u32);
    for (&l, &z) in labels.iter().zip(zones.iter()) {
        if l == 0 {
            continue;
        }
        let raw = zone_index(z);
        if raw == run_raw && l == run_label {
            run_len += 1;
        } else {
            add_run(run_raw, run_label, run_len);
            run_raw = raw;
            run_label = l;
            run_len = 1;
        }
    }
    add_run(run_raw, run_label, run_len);
    counts
}

/// 부스러기 덩어리의 화소를 맞닿은 grain의 번호로 바꾼다. 바꾼 화소가 있으면 `true`.
///
/// 부스러기란 어느 조각(raw)의 본체(그 조각의 화소가 가장 많은 덩어리)도 아니면서
/// `FRAGMENT_MAX_PX` 화소 이하인 덩어리다. 화소마다 4-이웃 가운데 부스러기가 아닌 grain 중
/// 가장 많이 닿은 것(같으면 번호가 작은 것)을 고른다. 다만 그렇게 넣으면 밝기 묶음이 같은
/// 다른 grain과 맞닿게 되는 후보는 고르지 않는다(같은 밝기의 두 grain이 붙으면 안 된다).
/// 접합면을 넘은 grain(실제 접합면 양쪽에 화소가 있는 grain)에도 넣지 않는다. 넣으면 그 grain이
/// 넘김 기록보다 넓게 접합면을 넘게 된다.
/// 넣을 곳이 없는 부스러기는 작은 grain으로 남는다. 화소는 정해진 순서로 하나씩 바꾼다.
/// 영상은 바꾼 뒤의 번호의 밝기 묶음으로 그리므로(그리기 단계가 `Labeled::labels`를 본다)
/// 영상과 번호 지도는 화소 단위로 맞는다.
fn dissolve_fragments(
    labels: &mut [u32],
    above: &[u8],
    w: usize,
    h: usize,
    class_of_label: &[u32],
    raw_counts: &[Vec<(u32, u32)>],
) -> bool {
    let count = class_of_label.len();
    let mut pixels = vec![0u32; count + 1];
    for &l in labels.iter() {
        pixels[l as usize] += 1;
    }
    let mut is_main = vec![false; count + 1];
    for list in raw_counts {
        let mut best = (0u32, 0u32);
        for &(label, c) in list {
            if c > best.1 || (c == best.1 && label < best.0) {
                best = (label, c);
            }
        }
        is_main[best.0 as usize] = true;
    }
    let fragment: Vec<bool> = (0..=count)
        .map(|l| l != 0 && !is_main[l] && pixels[l] <= FRAGMENT_MAX_PX)
        .collect();
    if !fragment.iter().any(|&f| f) {
        return false;
    }
    // 접합면 양쪽에 화소가 있는 grain(넘김)은 부스러기를 받지 않는다.
    let mut up = vec![0u32; count + 1];
    for (&l, &a) in labels.iter().zip(above.iter()) {
        up[l as usize] += a as u32;
    }
    let spans: Vec<bool> = (0..=count)
        .map(|l| l != 0 && up[l] > 0 && up[l] < pixels[l])
        .collect();
    let todo: Vec<usize> = (0..labels.len())
        .filter(|&i| fragment[labels[i] as usize])
        .collect();
    let mut changed_any = false;
    for _ in 0..8 {
        let mut changed = false;
        for &i in &todo {
            if !fragment[labels[i] as usize] {
                continue;
            }
            let (x, y) = (i % w, i / w);
            // 4-이웃의 Cu 번호(부스러기 포함)와, 그 이웃이 접합선의 같은 쪽에 있는지.
            let mut near = [(0u32, false); 4];
            let mut k = 0;
            for (ok, j) in [
                (x > 0, i.wrapping_sub(1)),
                (x + 1 < w, i + 1),
                (y > 0, i.wrapping_sub(w)),
                (y + 1 < h, i + w),
            ] {
                if ok && labels[j] != 0 && labels[j] != labels[i] {
                    near[k] = (labels[j], above[j] == above[i]);
                    k += 1;
                }
            }
            let near = &near[..k];
            let mut best = (0u32, 0u32);
            for &(cand, same_side) in near {
                // 접합선 건너편의 grain에는 넣지 않는다(넣으면 그 grain이 접합선을 넘은 것이 된다).
                if !same_side || fragment[cand as usize] || spans[cand as usize] {
                    continue;
                }
                let class = class_of_label[cand as usize - 1];
                // 같은 묶음의 다른 grain과 맞닿게 되면 안 된다.
                let clash = near
                    .iter()
                    .any(|&(v, _)| v != cand && class_of_label[v as usize - 1] == class);
                if clash {
                    continue;
                }
                let votes = near.iter().filter(|&&(v, side)| v == cand && side).count() as u32;
                if votes > best.1 || (votes == best.1 && cand < best.0) {
                    best = (cand, votes);
                }
            }
            if best.0 != 0 {
                labels[i] = best.0;
                changed = true;
            }
        }
        if !changed {
            break;
        }
        changed_any = true;
    }
    changed_any
}

/// 구역 지도에 번호를 매긴다.
///
/// 받는 것: 모형, 화소 중심의 구역 코드, 실제 접합면(물결선)보다 위쪽 pad 편인지의 표시
/// (`above`라는 이름이지만 접합 쌍에서는 물결선 기준이다), 스캔 영역 크기, Cu 밖 구역의 밝기를
/// 돌려주는 함수(Cu와 맞닿은 재료 밝기를 적는 데 쓴다. `None`이면 적지 않는다).
pub(crate) fn label_grains(
    model: &Model,
    zones: &[u32],
    above: &[u8],
    w: usize,
    h: usize,
    surround_tone: &dyn Fn(u32) -> Option<f32>,
) -> Labeled {
    let n = w * h;
    // 칠 코드: Cu는 밝기 묶음 번호, 나머지는 u32::MAX.
    let mut paint = vec![u32::MAX; n];
    for (p, &z) in paint.iter_mut().zip(zones.iter()) {
        if zone_kind(z) == KIND_CU {
            *p = model.paint_code(z);
        }
    }

    // 1) 임시 번호와 합집합-찾기.
    let mut labels = vec![0u32; n];
    let mut parent: Vec<u32> = vec![0];
    for y in 0..h {
        let row = y * w;
        for x in 0..w {
            let i = row + x;
            let p = paint[i];
            if p == u32::MAX {
                continue;
            }
            let left = if x > 0 && paint[i - 1] == p {
                labels[i - 1]
            } else {
                0
            };
            let up = if y > 0 && paint[i - w] == p {
                labels[i - w]
            } else {
                0
            };
            labels[i] = match (left, up) {
                (0, 0) => {
                    let id = parent.len() as u32;
                    parent.push(id);
                    id
                }
                (l, 0) => l,
                (0, u) => u,
                (l, u) => {
                    let rl = find(&mut parent, l);
                    let ru = find(&mut parent, u);
                    let (lo, hi) = if rl < ru { (rl, ru) } else { (ru, rl) };
                    parent[hi as usize] = lo;
                    lo
                }
            };
        }
    }

    // 2) 처음 나타나는 순서로 번호를 매긴다.
    let mut final_of_root = vec![0u32; parent.len()];
    let mut count = 0u32;
    let mut class_of_label: Vec<u32> = Vec::new();
    for i in 0..n {
        let l = labels[i];
        if l == 0 {
            continue;
        }
        let root = find(&mut parent, l) as usize;
        if final_of_root[root] == 0 {
            count += 1;
            final_of_root[root] = count;
            class_of_label.push(paint[i]);
        }
        labels[i] = final_of_root[root];
    }
    drop(parent);
    drop(final_of_root);

    // 3) 부스러기를 맞닿은 grain에 넣고, 없어진 번호를 메워 다시 매긴다.
    let mut raw_counts = count_raw_labels(&labels, zones, model.raws.len());
    if dissolve_fragments(&mut labels, above, w, h, &class_of_label, &raw_counts) {
        let mut renum = vec![0u32; count as usize + 1];
        let mut new_class: Vec<u32> = Vec::new();
        let mut next = 0u32;
        for l in labels.iter_mut() {
            if *l == 0 {
                continue;
            }
            let old = *l as usize;
            if renum[old] == 0 {
                next += 1;
                renum[old] = next;
                new_class.push(class_of_label[old - 1]);
            }
            *l = renum[old];
        }
        count = next;
        class_of_label = new_class;
        raw_counts = count_raw_labels(&labels, zones, model.raws.len());
    }

    // 4) grain별 화소 수와 조각별 주 grain.
    let nl = count as usize;
    let mut pixels = vec![0u32; nl];
    let mut upper_px = vec![0u32; nl];
    for i in 0..n {
        let l = labels[i];
        if l != 0 {
            pixels[l as usize - 1] += 1;
            upper_px[l as usize - 1] += above[i] as u32;
        }
    }

    let mut label_of_raw = vec![0u32; model.raws.len()];
    let mut primary_raw = vec![u32::MAX; nl];
    let mut primary_count = vec![0u32; nl];
    for (raw, list) in raw_counts.iter().enumerate() {
        let mut best = (0u32, 0u32);
        for &(label, c) in list {
            if c > best.1 || (c == best.1 && label < best.0) {
                best = (label, c);
            }
            let k = label as usize - 1;
            if c > primary_count[k] {
                primary_count[k] = c;
                primary_raw[k] = raw as u32;
            }
        }
        label_of_raw[raw] = best.0;
    }

    // 5) 이웃 쌍과, Cu가 직접 맞닿은 재료의 밝기.
    let mut adj: Vec<Vec<(u32, u32, bool)>> = vec![Vec::new(); nl];
    let mut add_edge = |p: u32, q: u32, across: bool| {
        let (a, b) = if p < q { (p, q) } else { (q, p) };
        let list = &mut adj[a as usize - 1];
        match list.iter_mut().find(|e| e.0 == b) {
            Some(e) => {
                e.1 += 1;
                e.2 |= across;
            }
            None => list.push((b, 1, across)),
        }
    };
    let mut surround: Vec<Vec<f32>> = vec![Vec::new(); model.class_count as usize];
    let mut note_surround = |class: u32, zone: u32| {
        let Some(tone) = surround_tone(zone) else {
            return;
        };
        let list = &mut surround[class as usize];
        if list.len() < 8 && !list.contains(&tone) {
            list.push(tone);
        }
    };
    for y in 0..h {
        let row = y * w;
        for x in 0..w {
            let i = row + x;
            let l = labels[i];
            if x + 1 < w {
                let r = labels[i + 1];
                if l != 0 && r != 0 {
                    if l != r {
                        add_edge(l, r, above[i] != above[i + 1]);
                    }
                } else if l != 0 {
                    note_surround(class_of_label[l as usize - 1], zones[i + 1]);
                } else if r != 0 {
                    note_surround(class_of_label[r as usize - 1], zones[i]);
                }
            }
            if y + 1 < h {
                let d = labels[i + w];
                if l != 0 && d != 0 {
                    if l != d {
                        add_edge(l, d, above[i] != above[i + w]);
                    }
                } else if l != 0 {
                    note_surround(class_of_label[l as usize - 1], zones[i + w]);
                } else if d != 0 {
                    note_surround(class_of_label[d as usize - 1], zones[i]);
                }
            }
        }
    }
    let mut pairs = Vec::new();
    for (k, list) in adj.iter_mut().enumerate() {
        list.sort_unstable_by_key(|e| e.0);
        for &(b, edge_px, across) in list.iter() {
            pairs.push(LabelPair {
                a: k as u32 + 1,
                b,
                edge_px,
                across,
            });
        }
    }

    Labeled {
        labels,
        count,
        class_of_label,
        pixels,
        upper_px,
        primary_raw,
        label_of_raw,
        pairs,
        surround,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{KIND_DIEL, KIND_PROT, center_zones};
    use crate::spec::SynthSpec;

    /// 시험용 둘레 밝기: 절연막과 보호층(150)만.
    fn run_label(model: &Model, spec: &SynthSpec) -> (Vec<u32>, Labeled) {
        let (w, h) = (spec.width, spec.height);
        let cz = center_zones(model, w, h);
        let tone = |z: u32| match zone_kind(z) {
            KIND_DIEL => Some(model.st.diel.tone(zone_index(z))),
            KIND_PROT => Some(150.0),
            _ => None,
        };
        let lab = label_grains(model, &cz.zones, &cz.upper, w, h, &tone);
        (cz.zones, lab)
    }

    fn small_spec() -> SynthSpec {
        let mut s = SynthSpec {
            width: 400,
            height: 260,
            px_nm: 10.0,
            ..SynthSpec::default()
        };
        s.grain.twin_fraction = 0.4;
        s.grain.twin_bands = (1, 2);
        s
    }

    #[test]
    fn labels_are_connected_classes_in_raster_order() {
        let spec = small_spec();
        let model = Model::build(&spec).unwrap();
        let (w, h) = (spec.width, spec.height);
        let (zones, lab) = run_label(&model, &spec);
        assert!(lab.count > 20);
        // 번호는 처음 나타나는 순서로 1, 2, 3, ...이다.
        let mut next = 1;
        for &l in &lab.labels {
            if l == next {
                next += 1;
            }
            assert!(l < next);
        }
        assert_eq!(next - 1, lab.count);
        // 화소 수의 합은 Cu 화소 수와 같다.
        let cu = zones.iter().filter(|&&z| zone_kind(z) == KIND_CU).count() as u32;
        assert_eq!(lab.pixels.iter().sum::<u32>(), cu);
        // 4-이웃으로 맞닿은 두 grain은 밝기 묶음이 다르고 쌍 목록에 있다.
        for y in 0..h {
            for x in 0..w {
                let i = y * w + x;
                let l = lab.labels[i];
                if l == 0 {
                    continue;
                }
                for j in [
                    if x + 1 < w { i + 1 } else { i },
                    if y + 1 < h { i + w } else { i },
                ] {
                    let r = lab.labels[j];
                    if r == 0 || r == l {
                        continue;
                    }
                    assert_ne!(
                        lab.class_of_label[l as usize - 1],
                        lab.class_of_label[r as usize - 1]
                    );
                    let key = (l.min(r), l.max(r));
                    assert!(lab.pairs.iter().any(|p| (p.a, p.b) == key));
                }
            }
        }
        // 번호 하나는 4-이웃으로 이어진 한 덩어리다.
        let mut seen = vec![false; w * h];
        let mut started = vec![false; lab.count as usize + 1];
        let mut stack = Vec::new();
        for start in 0..w * h {
            let l = lab.labels[start];
            if l == 0 || seen[start] {
                continue;
            }
            assert!(!started[l as usize], "grain {l}이 두 덩어리로 나뉘어 있다");
            started[l as usize] = true;
            seen[start] = true;
            stack.push(start);
            while let Some(i) = stack.pop() {
                let (x, y) = (i % w, i / w);
                let mut visit = |j: usize| {
                    if lab.labels[j] == l && !seen[j] {
                        seen[j] = true;
                        stack.push(j);
                    }
                };
                if x > 0 {
                    visit(i - 1);
                }
                if x + 1 < w {
                    visit(i + 1);
                }
                if y > 0 {
                    visit(i - w);
                }
                if y + 1 < h {
                    visit(i + w);
                }
            }
        }
        // 거의 모든 화소는 모형이 말하는 묶음의 grain에 있다(부스러기 화소만 다르다).
        let moved = (0..w * h)
            .filter(|&i| {
                lab.labels[i] != 0
                    && lab.class_of_label[lab.labels[i] as usize - 1] != model.paint_code(zones[i])
            })
            .count();
        assert!(moved * 500 < cu as usize, "옮긴 화소 {moved}개");
        // 쌍 목록은 오름차순이고 겹치지 않는다.
        for p in lab.pairs.windows(2) {
            assert!((p[0].a, p[0].b) < (p[1].a, p[1].b));
        }
        for p in &lab.pairs {
            assert!(p.a < p.b && p.edge_px > 0);
        }
        // 주 조각과 주 grain이 서로를 가리킨다.
        for (k, &raw) in lab.primary_raw.iter().enumerate() {
            assert_ne!(raw, u32::MAX);
            assert_eq!(lab.label_of_raw[raw as usize], k as u32 + 1);
        }
    }

    #[test]
    fn across_flag_marks_bond_line_neighbours() {
        let spec = small_spec();
        let model = Model::build(&spec).unwrap();
        let (_, lab) = run_label(&model, &spec);
        let across = lab.pairs.iter().filter(|p| p.across).count();
        assert!(across >= 5, "접합선을 사이에 둔 쌍이 {across}개뿐이다");
        for p in lab.pairs.iter().filter(|p| p.across) {
            // 두 grain 가운데 하나는 위쪽, 하나는 아래쪽 화소를 가진다.
            let ua = lab.upper_px[p.a as usize - 1];
            let ub = lab.upper_px[p.b as usize - 1];
            let la = lab.pixels[p.a as usize - 1] - ua;
            let lb = lab.pixels[p.b as usize - 1] - ub;
            assert!((ua > 0 && lb > 0) || (ub > 0 && la > 0));
        }
        // 절연막과 맞닿은 묶음이 없다(barrier가 둘러싸고 어긋남이 없다).
        assert!(lab.surround.iter().all(|s| s.is_empty()));
    }
}
