//! 접합면 넘김(다리) 만들기.
//!
//! 접합선 위에서 Cu끼리 맞닿은 구간을 두 가지로 자른다. "접촉 구간"은 한쪽 pad의 조각 하나가
//! 접합선에 닿아 있는 구간이고(조각이 볼록하므로 조각마다 하나), "기본 구간"은 위쪽 조각과
//! 아래쪽 조각이 모두 바뀌지 않는 구간이다. 넘김은 두 가지다:
//! (a) 통째로 합치기: 기본 구간 하나의 위아래 조각을 한 묶음(한 번호·한 밝기)으로 만든다.
//!     걸친 폭은 그 기본 구간의 길이다.
//! (b) 반타원으로 파고들기: 조각 하나가 자기 접촉 구간 안의 폭 `w`에서 반대쪽으로 깊이 `d`의
//!     반타원 모양으로 들어간다. 걸친 폭은 `w`다.
//!
//! 넘김의 접합선 구간은 서로 겹치지 않게 놓으므로 넣은 폭의 합이 곧 걸친 길이의 합이다.
//! 조각 하나는 넘김을 많아야 하나만 "가진다"(반타원의 출발 조각, 또는 합친 두 조각).

use crate::frame::Structure;
use crate::grains::{PadGrains, RawInfo};
use crate::rng::Rng;
use crate::spec::SynthSpec;
use crate::truth::BridgeKind;

/// 반대쪽 pad로 파고든 반타원(또는 다각형) 하나.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Bulge {
    /// 접합선 위 시작 `x`(nm).
    pub x0: f64,
    /// 접합선 위 끝 `x`(nm).
    pub x1: f64,
    /// 깊이(nm). 다각형이면 가장 깊은 꼭짓점의 깊이다.
    pub depth: f64,
    /// 파고든 조각의 raw 번호.
    pub src_raw: u32,
    /// 다각형 꼭짓점 `(폭에 대한 자리 0~1, 깊이에 대한 비율 0~1)`. `corners`개만 쓴다.
    /// 양 끝 `(0, 0)`과 `(1, 0)`은 따로 두지 않는다. `corners`가 0이면 반타원이다.
    pub prof: [(f64, f64); 4],
    pub corners: u8,
}

impl Bulge {
    /// 반타원 넘김.
    #[cfg(test)]
    pub fn ellipse(x0: f64, x1: f64, depth: f64, src_raw: u32) -> Bulge {
        Bulge {
            x0,
            x1,
            depth,
            src_raw,
            prof: [(0.0, 0.0); 4],
            corners: 0,
        }
    }

    /// 접합선에서 `d`만큼 들어간 점 `x`가 넘김 안인지.
    #[inline]
    pub fn contains(&self, x: f64, d: f64) -> bool {
        if self.corners == 0 {
            let half = 0.5 * (self.x1 - self.x0);
            let ex = (x - 0.5 * (self.x0 + self.x1)) / half;
            let ey = d / self.depth;
            return ex * ex + ey * ey < 1.0;
        }
        let u = (x - self.x0) / (self.x1 - self.x0);
        if !(u > 0.0 && u < 1.0) {
            return false;
        }
        // 꼭짓점을 곧게 이은 깊이 윤곽.
        let n = self.corners as usize;
        let (mut pu, mut pf) = (0.0, 0.0);
        for k in 0..=n {
            let (qu, qf) = if k < n { self.prof[k] } else { (1.0, 0.0) };
            if u <= qu {
                let span = (qu - pu).max(1e-12);
                let f = pf + (qf - pf) * (u - pu) / span;
                return d < f * self.depth;
            }
            pu = qu;
            pf = qf;
        }
        false
    }
}

/// 넣은 넘김 하나(물리 좌표).
#[derive(Debug, Clone, Copy)]
pub(crate) struct BridgeEvent {
    pub kind: BridgeKind,
    pub x0: f64,
    pub x1: f64,
    /// 반타원의 설계 깊이. 합친 것은 0(번호 지도에서 나중에 잰다).
    pub depth: f64,
    /// 넘김을 가진 조각의 raw 번호(합친 것은 위쪽 조각).
    pub owner_raw: u32,
}

/// 넘김 계획.
#[derive(Debug, Clone, Default)]
pub(crate) struct BridgePlan {
    /// 아래 조각이 위 pad로 파고든 반타원(`x0` 오름차순, 서로 겹치지 않는다).
    pub into_upper: Vec<Bulge>,
    /// 위 조각이 아래 pad로 파고든 반타원.
    pub into_lower: Vec<Bulge>,
    /// 넣은 넘김(`x0` 오름차순).
    pub events: Vec<BridgeEvent>,
    /// 넣은 폭의 합 / 겹침 구간 길이.
    pub designed_bif: f64,
    /// 반타원 깊이의 최댓값(위 pad 쪽, 아래 pad 쪽).
    pub max_depth: [f64; 2],
}

/// 접합선 위에서 조각이 바뀌는 자리를 찾는다. `(시작 x, raw 번호)`의 목록을 돌려준다.
fn contact_runs(pg: &PadGrains, xa: f64, xb: f64, step: f64) -> Vec<(f64, u32)> {
    let mut runs = Vec::new();
    let mut cur = pg.raw_at(xa, 0.0);
    runs.push((xa, cur));
    let n = ((xb - xa) / step).ceil().max(1.0) as usize;
    let mut prev_x = xa;
    for i in 1..=n {
        let x = if i == n { xb } else { xa + i as f64 * step };
        let raw = pg.raw_at(x, 0.0);
        let mut lo = prev_x;
        let mut guard = 0;
        while cur != raw && guard < 16 {
            // [lo, x] 안에서 cur가 끝나는 자리를 이분법으로 찾는다.
            let mut a = lo;
            let mut b = x;
            for _ in 0..48 {
                let m = 0.5 * (a + b);
                if pg.raw_at(m, 0.0) == cur {
                    a = m;
                } else {
                    b = m;
                }
            }
            cur = pg.raw_at(b, 0.0);
            runs.push((b, cur));
            lo = b;
            guard += 1;
        }
        cur = raw;
        if runs.last().is_some_and(|r| r.1 != raw) {
            runs.push((x, raw));
        }
        prev_x = x;
    }
    runs
}

/// 기본 구간: 위쪽 조각과 아래쪽 조각이 모두 일정한 접합선 구간.
#[derive(Debug, Clone, Copy)]
struct Segment {
    x0: f64,
    x1: f64,
    up: u32,
    lo: u32,
}

fn segments(up: &[(f64, u32)], lo: &[(f64, u32)], xb: f64) -> Vec<Segment> {
    let mut out = Vec::new();
    let (mut i, mut j) = (0usize, 0usize);
    if up.is_empty() || lo.is_empty() {
        return out;
    }
    let mut x = up[0].0.max(lo[0].0);
    while i < up.len() && j < lo.len() {
        let up_end = if i + 1 < up.len() { up[i + 1].0 } else { xb };
        let lo_end = if j + 1 < lo.len() { lo[j + 1].0 } else { xb };
        let end = up_end.min(lo_end);
        if end > x {
            out.push(Segment {
                x0: x,
                x1: end,
                up: up[i].1,
                lo: lo[j].1,
            });
        }
        x = end.max(x);
        if up_end <= end {
            i += 1;
        }
        if lo_end <= end {
            j += 1;
        }
    }
    out
}

/// 넣기로 한 반타원 하나(깊이를 정하기 전).
#[derive(Debug, Clone, Copy)]
struct Planned {
    /// 출발 조각이 위 pad의 것인지.
    from_upper: bool,
    raw: u32,
    /// 출발 조각의 접촉 구간.
    run: (f64, f64),
    x0: f64,
    x1: f64,
}

/// `[a, b]`에서 이미 쓴 구간들을 뺀 나머지 가운데 가장 긴 조각.
fn longest_free(a: f64, b: f64, occupied: &[(f64, f64)]) -> (f64, f64) {
    let mut cuts: Vec<(f64, f64)> = occupied
        .iter()
        .copied()
        .filter(|o| o.1 > a && o.0 < b)
        .collect();
    cuts.sort_by(|p, q| p.0.total_cmp(&q.0));
    let mut best = (a, a);
    let mut cursor = a;
    for (o0, o1) in cuts {
        if o0 - cursor > best.1 - best.0 {
            best = (cursor, o0);
        }
        cursor = cursor.max(o1);
    }
    if b - cursor > best.1 - best.0 {
        best = (cursor, b);
    }
    best
}

/// 목표 BIF에 맞춰 넘김을 고른다.
///
/// 받는 것: 구조, 설정, `[위, 아래]` grain 모형, 조각 정보(합치면 아래 조각의 묶음 번호를
/// 위 조각의 것으로 바꾼다), 난수.
/// 돌려주는 것: 넘김 계획. 단독 pad이거나 목표가 0이면 빈 계획이다.
///
/// 순서: (1) 목표 길이의 `merged_fraction`만큼을 통째로 합치기로 채운다(쌍정이 없는 조각끼리만).
/// (2) 나머지는 접촉 구간을 무작위 순서로 돌며 반타원으로 채운다. (3) 그래도 모자라면
/// 넣어 둔 반타원을 접촉 구간 안에서 넓힌다. 접촉 구간이 최소 폭보다 짧은 곳은 걸칠 수 없으므로
/// 아주 높은 목표는 다 채우지 못할 수 있다(`designed_bif`에 실제 값이 남는다).
pub(crate) fn plan_bridges(
    st: &Structure,
    spec: &SynthSpec,
    grains: &[PadGrains],
    raws: &mut [RawInfo],
    rng: &mut Rng,
) -> BridgePlan {
    let mut plan = BridgePlan::default();
    if st.pads.len() != 2 || grains.len() != 2 || spec.bridge.target_bif <= 0.0 {
        return plan;
    }
    let (xa, xb) = st.overlap();
    let total = xb - xa;
    if total <= 0.0 {
        return plan;
    }
    let px = spec.px_nm;
    let step = (0.25 * px).max(total / 400_000.0);
    let up_runs = contact_runs(&grains[0], xa, xb, step);
    let lo_runs = contact_runs(&grains[1], xa, xb, step);
    let segs = segments(&up_runs, &lo_runs, xb);

    let margin = 2.0 * px;
    let min_w = spec.bridge.width_nm.0.max(4.0 * px);
    let max_w = spec.bridge.width_nm.1.max(min_w);
    let tol = 0.5 * px;
    let need = spec.bridge.target_bif * total;

    // 조각이 자기 pad 쪽으로 접합선에서 1화소 안까지 실제로 있는지(얇은 쌍정 칸이 접합선에 겨우
    // 걸친 경우를 걸러 낸다. 그런 조각은 화소 중심에 잡히지 않아 넘김이 끊긴다).
    let depth_px = st.frame.py_nm;
    let present = |from_upper: bool, raw: u32, xs: &[f64]| -> bool {
        let (pg, y) = if from_upper {
            (&grains[0], -depth_px)
        } else {
            (&grains[1], depth_px)
        };
        xs.iter().all(|&x| pg.raw_at(x, y) == raw)
    };
    let class_count = raws.iter().map(|r| r.class as usize + 1).max().unwrap_or(0);
    let mut class_size = vec![0u32; class_count];
    for r in raws.iter() {
        class_size[r.class as usize] += 1;
    }
    let mut used = vec![false; raws.len()];
    let mut occupied: Vec<(f64, f64)> = Vec::new();
    let mut acc = 0.0;

    // 1) 통째로 합치기.
    let need_merge = spec.bridge.merged_fraction * need;
    if need_merge > tol {
        let mut order: Vec<usize> = (0..segs.len())
            .filter(|&k| {
                let s = &segs[k];
                let (u, l) = (s.up as usize, s.lo as usize);
                s.x1 - s.x0 >= min_w
                    && u < raws.len()
                    && l < raws.len()
                    && class_size[raws[u].class as usize] == 1
                    && class_size[raws[l].class as usize] == 1
            })
            .collect();
        rng.shuffle(&mut order);
        for &k in &order {
            let rem = need_merge - acc;
            if rem <= tol {
                break;
            }
            let seg = segs[k];
            let len = seg.x1 - seg.x0;
            // 넣으면 목표에서 더 멀어지는 구간은 건너뛴다.
            if len - rem > rem {
                continue;
            }
            let (u, l) = (seg.up as usize, seg.lo as usize);
            if used[u] || used[l] {
                continue;
            }
            let xm = [0.5 * (seg.x0 + seg.x1)];
            if !present(true, seg.up, &xm) || !present(false, seg.lo, &xm) {
                continue;
            }
            used[u] = true;
            used[l] = true;
            raws[l].class = raws[u].class;
            plan.events.push(BridgeEvent {
                kind: BridgeKind::Merged,
                x0: seg.x0,
                x1: seg.x1,
                depth: 0.0,
                owner_raw: seg.up,
            });
            occupied.push((seg.x0, seg.x1));
            acc += len;
        }
    }

    // 2) 반타원: 접촉 구간을 무작위 순서로 돈다.
    let mut candidates: Vec<(bool, u32, f64, f64)> = Vec::new();
    for (from_upper, runs) in [(true, &up_runs), (false, &lo_runs)] {
        for (k, &(a, raw)) in runs.iter().enumerate() {
            let b = if k + 1 < runs.len() {
                runs[k + 1].0
            } else {
                xb
            };
            if b - a >= min_w && (raw as usize) < raws.len() {
                candidates.push((from_upper, raw, a, b));
            }
        }
    }
    rng.shuffle(&mut candidates);
    let mut planned: Vec<Planned> = Vec::new();
    for &(from_upper, raw, a, b) in &candidates {
        let rem = need - acc;
        if rem <= tol {
            break;
        }
        if used[raw as usize] {
            continue;
        }
        let (fa, fb) = longest_free(a, b, &occupied);
        let len = fb - fa;
        if len < min_w {
            continue;
        }
        let room = len - 2.0 * margin;
        let (mut w, mut full) = if room >= min_w {
            (rng.range(min_w, room.min(max_w)), false)
        } else {
            (len, true)
        };
        if w > rem + tol {
            // 남은 양보다 크다: 남은 양에 맞추거나, 최소 폭으로 넣는 편이 더 가까우면 그렇게 한다.
            let smallest = if room >= min_w { min_w } else { len };
            if rem >= smallest && room >= min_w {
                w = rem;
                full = false;
            } else if smallest - rem < rem {
                w = smallest;
                full = room < min_w;
            } else {
                continue;
            }
        }
        let (x0, x1) = if full {
            (fa, fb)
        } else {
            let slack = (room - w).max(0.0);
            let x0 = fa + margin + rng.f64() * slack;
            (x0, x0 + w)
        };
        let q = 0.25 * (x1 - x0);
        if !present(from_upper, raw, &[x0 + q, 0.5 * (x0 + x1), x1 - q]) {
            continue;
        }
        used[raw as usize] = true;
        occupied.push((x0, x1));
        planned.push(Planned {
            from_upper,
            raw,
            run: (a, b),
            x0,
            x1,
        });
        acc += x1 - x0;
    }

    // 3) 모자라면 넣어 둔 반타원을 자기 접촉 구간 안에서 넓힌다.
    let merged_n = plan.events.len();
    for k in 0..planned.len() {
        let rem = need - acc;
        if rem <= tol {
            break;
        }
        let p = planned[k];
        let mut left = p.run.0;
        let mut right = p.run.1;
        for (j, o) in occupied.iter().enumerate() {
            if j == merged_n + k {
                continue;
            }
            if o.1 <= p.x0 + 1e-9 {
                left = left.max(o.1);
            } else if o.0 >= p.x1 - 1e-9 {
                right = right.min(o.0);
            }
        }
        let add_right = (right - p.x1).max(0.0).min(rem);
        let add_left = (p.x0 - left).max(0.0).min(rem - add_right);
        planned[k].x1 = p.x1 + add_right;
        planned[k].x0 = p.x0 - add_left;
        occupied[merged_n + k] = (planned[k].x0, planned[k].x1);
        acc += add_right + add_left;
    }

    // 4) 깊이를 정해 반타원을 만든다.
    let (d_lo, d_hi) = spec.bridge.depth_nm;
    let min_depth = 2.0 * st.frame.py_nm;
    for p in &planned {
        let target = if p.from_upper {
            &st.pads[1]
        } else {
            &st.pads[0]
        };
        let w = p.x1 - p.x0;
        let mut depth = rng.range(d_lo, d_hi).min(0.85 * target.h).min(2.0 * w);
        // 가장 깊은 점이 반대쪽 pad의 옆벽 안에 들어오게 한다.
        let xc = 0.5 * (p.x0 + p.x1);
        if target.wall_clearance(xc, depth) < margin && target.cot > 0.0 {
            let fit = (target.half_w - (xc - target.cx).abs() - margin) / target.cot;
            depth = depth.min(fit.max(0.0));
        }
        let polygon =
            spec.bridge.polygon_fraction > 0.0 && rng.chance(spec.bridge.polygon_fraction);
        if polygon && target.cot > 0.0 {
            // 다각형은 깊은 꼭짓점이 양 끝 가까이에도 올 수 있어 양 끝에서도 옆벽 안에 들게 한다.
            for xe in [p.x0, p.x1] {
                if target.wall_clearance(xe, depth) < margin {
                    let fit = (target.half_w - (xe - target.cx).abs() - margin) / target.cot;
                    depth = depth.min(fit.max(0.0));
                }
            }
        }
        depth = depth.max(min_depth);
        let mut bulge = Bulge {
            x0: p.x0,
            x1: p.x1,
            depth,
            src_raw: p.raw,
            prof: [(0.0, 0.0); 4],
            corners: 0,
        };
        if polygon {
            // 꼭짓점 2~4개: 첫 꼭짓점은 왼쪽 끝 가까이, 마지막은 오른쪽 끝 가까이(가파른 옆변),
            // 그 사이는 고르게. 가장 깊은 꼭짓점이 설계 깊이다.
            let n = 2 + rng.below(3) as usize;
            let mut us = [0.0f64; 4];
            us[0] = rng.range(0.04, 0.3);
            us[n - 1] = rng.range(0.7, 0.96);
            let (lo_u, hi_u) = (us[0] + 0.02, us[n - 1] - 0.02);
            for u in us.iter_mut().take(n - 1).skip(1) {
                *u = rng.range(lo_u, hi_u);
            }
            us[..n].sort_by(f64::total_cmp);
            let deepest = rng.below(n as u64) as usize;
            for k in 0..n {
                let f = if k == deepest {
                    1.0
                } else {
                    rng.range(0.45, 1.0)
                };
                bulge.prof[k] = (us[k], f);
            }
            bulge.corners = n as u8;
        }
        if p.from_upper {
            plan.into_lower.push(bulge);
            plan.max_depth[1] = plan.max_depth[1].max(depth);
        } else {
            plan.into_upper.push(bulge);
            plan.max_depth[0] = plan.max_depth[0].max(depth);
        }
        plan.events.push(BridgeEvent {
            kind: if p.from_upper {
                BridgeKind::UpperIntoLower
            } else {
                BridgeKind::LowerIntoUpper
            },
            x0: p.x0,
            x1: p.x1,
            depth,
            owner_raw: p.raw,
        });
    }
    plan.into_upper.sort_by(|p, q| p.x0.total_cmp(&q.x0));
    plan.into_lower.sort_by(|p, q| p.x0.total_cmp(&q.x0));
    plan.events.sort_by(|p, q| p.x0.total_cmp(&q.x0));
    plan.designed_bif = acc / total;
    plan
}

/// `x`를 품은 반타원을 찾는다(목록은 `x0` 오름차순이고 서로 겹치지 않는다).
#[inline]
pub(crate) fn find_bulge(list: &[Bulge], x: f64) -> Option<&Bulge> {
    // x0 <= x인 마지막 반타원.
    let idx = list.partition_point(|b| b.x0 <= x);
    if idx == 0 {
        return None;
    }
    let b = &list[idx - 1];
    if x < b.x1 { Some(b) } else { None }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::grains::build_pad_grains;
    use crate::voronoi::place_seeds;

    fn setup(spec: &SynthSpec) -> (Structure, Vec<PadGrains>, Vec<RawInfo>) {
        let st = Structure::new(spec);
        let mut raws = Vec::new();
        let mut classes = 0;
        let mut grains = Vec::new();
        let mut parent_base = 0;
        for (i, pad) in st.pads.iter().enumerate() {
            let seeds =
                place_seeds(pad, &spec.grain, &mut Rng::fork(spec.seed, 10 + i as u64)).unwrap();
            let n = seeds.len() as u32;
            let (pg, _) = build_pad_grains(
                i,
                spec,
                seeds,
                parent_base,
                &mut Rng::fork(spec.seed, 20 + i as u64),
                &mut raws,
                &mut classes,
            );
            parent_base += n;
            grains.push(pg);
        }
        (st, grains, raws)
    }

    #[test]
    fn runs_cover_the_overlap_and_match_point_queries() {
        let spec = SynthSpec::default();
        let (st, grains, _) = setup(&spec);
        let (xa, xb) = st.overlap();
        for pg in &grains {
            let runs = contact_runs(pg, xa, xb, 1.0);
            assert_eq!(runs[0].0, xa);
            assert!(runs.len() >= 5);
            for w in runs.windows(2) {
                assert!(w[0].0 < w[1].0);
                assert_ne!(w[0].1, w[1].1);
                // 구간 가운데에서 물어본 조각이 기록과 같다.
                let mid = 0.5 * (w[0].0 + w[1].0);
                assert_eq!(pg.raw_at(mid, 0.0), w[0].1);
            }
        }
    }

    #[test]
    fn segments_partition_the_overlap() {
        let spec = SynthSpec::default();
        let (st, grains, _) = setup(&spec);
        let (xa, xb) = st.overlap();
        let up = contact_runs(&grains[0], xa, xb, 1.0);
        let lo = contact_runs(&grains[1], xa, xb, 1.0);
        let segs = segments(&up, &lo, xb);
        assert_eq!(segs.len(), up.len() + lo.len() - 1);
        assert_eq!(segs[0].x0, xa);
        assert_eq!(segs[segs.len() - 1].x1, xb);
        for w in segs.windows(2) {
            assert_eq!(w[0].x1, w[1].x0);
            // 이웃한 구간은 위쪽이나 아래쪽 가운데 하나만 바뀐다.
            assert!((w[0].up != w[1].up) != (w[0].lo != w[1].lo));
        }
    }

    #[test]
    fn longest_free_piece() {
        assert_eq!(longest_free(0.0, 10.0, &[]), (0.0, 10.0));
        assert_eq!(longest_free(0.0, 10.0, &[(2.0, 3.0)]), (3.0, 10.0));
        assert_eq!(
            longest_free(0.0, 10.0, &[(6.0, 9.0), (-5.0, 1.0)]),
            (1.0, 6.0)
        );
        assert_eq!(longest_free(0.0, 10.0, &[(20.0, 30.0)]), (0.0, 10.0));
        let (a, b) = longest_free(0.0, 10.0, &[(-1.0, 11.0)]);
        assert_eq!(b - a, 0.0);
    }

    #[test]
    fn plan_hits_target_and_keeps_events_apart() {
        for &target in &[0.1, 0.3, 0.5, 0.7, 0.9] {
            for seed in 1..6u64 {
                let mut spec = SynthSpec::default();
                spec.bridge.target_bif = target;
                spec.seed = seed;
                let (st, grains, mut raws) = setup(&spec);
                let plan = plan_bridges(&st, &spec, &grains, &mut raws, &mut Rng::fork(seed, 30));
                // 접촉 구간이 짧은 곳은 걸칠 수 없어서 아주 높은 목표는 조금 모자랄 수 있다.
                let slack = if target > 0.8 { 0.12 } else { 0.03 };
                assert!(
                    plan.designed_bif < target + 0.03 && plan.designed_bif > target - slack,
                    "target {target} seed {seed}: {}",
                    plan.designed_bif
                );
                let widths: f64 = plan.events.iter().map(|e| e.x1 - e.x0).sum();
                assert!((widths / 3000.0 - plan.designed_bif).abs() < 1e-9);
                for w in plan.events.windows(2) {
                    assert!(w[0].x1 <= w[1].x0 + 1e-9, "넘김 구간이 겹친다");
                }
                // 조각 하나는 넘김을 하나만 갖는다.
                let mut owners: Vec<u32> = plan.events.iter().map(|e| e.owner_raw).collect();
                owners.sort_unstable();
                let before = owners.len();
                owners.dedup();
                assert_eq!(owners.len(), before);
                for b in plan.into_upper.iter().chain(plan.into_lower.iter()) {
                    assert!(b.depth > 0.0 && b.x1 - b.x0 >= 16.0 - 1e-9);
                }
                // 합친 것과 반타원이 섞여 있다(기본 비율 0.3).
                if target >= 0.3 {
                    let merged = plan
                        .events
                        .iter()
                        .filter(|e| e.kind == BridgeKind::Merged)
                        .count();
                    assert!(merged >= 1 && merged < plan.events.len());
                }
            }
        }
    }

    #[test]
    fn zero_target_or_single_pad_gives_empty_plan() {
        let spec = SynthSpec::default();
        let (st, grains, mut raws) = setup(&spec);
        let plan = plan_bridges(&st, &spec, &grains, &mut raws, &mut Rng::new(1));
        assert!(plan.events.is_empty());
        assert_eq!(plan.designed_bif, 0.0);
    }

    #[test]
    fn find_bulge_uses_half_open_ranges() {
        let list = vec![
            Bulge::ellipse(0.0, 10.0, 5.0, 1),
            Bulge::ellipse(20.0, 30.0, 5.0, 2),
        ];
        assert!(find_bulge(&list, -1.0).is_none());
        assert_eq!(find_bulge(&list, 0.0).map(|b| b.src_raw), Some(1));
        assert!(find_bulge(&list, 10.0).is_none());
        assert_eq!(find_bulge(&list, 25.0).map(|b| b.src_raw), Some(2));
        assert!(find_bulge(&list, 31.0).is_none());
        assert!(list[0].contains(5.0, 4.9));
        assert!(!list[0].contains(5.0, 5.1));
        assert!(!list[0].contains(0.5, 4.0));
    }

    #[test]
    fn polygon_bulge_follows_its_corners() {
        let mut b = Bulge::ellipse(0.0, 100.0, 40.0, 3);
        b.prof = [(0.1, 1.0), (0.8, 0.5), (0.0, 0.0), (0.0, 0.0)];
        b.corners = 2;
        // 꼭짓점에서의 깊이: 10 nm에서 40, 80 nm에서 20. 그 사이는 곧게 잇는다.
        assert!(b.contains(10.0, 39.9) && !b.contains(10.0, 40.1));
        assert!(b.contains(80.0, 19.9) && !b.contains(80.0, 20.1));
        assert!(b.contains(45.0, 29.9) && !b.contains(45.0, 30.1));
        // 양 끝으로 곧게 0이 된다(가파른 왼쪽 변).
        assert!(b.contains(5.0, 19.9) && !b.contains(5.0, 20.1));
        assert!(!b.contains(0.0, 0.1) && !b.contains(100.0, 0.1));
        assert!(!b.contains(-1.0, 0.0) && !b.contains(101.0, 0.0));
    }

    #[test]
    fn polygon_bulges_keep_the_target_and_their_depth() {
        let mut spec = SynthSpec::default();
        spec.bridge.target_bif = 0.4;
        spec.bridge.polygon_fraction = 1.0;
        spec.bridge.merged_fraction = 0.0;
        let (st, grains, mut raws) = setup(&spec);
        let plan = plan_bridges(&st, &spec, &grains, &mut raws, &mut Rng::fork(3, 30));
        assert!((plan.designed_bif - 0.4).abs() < 0.03);
        let all: Vec<&Bulge> = plan
            .into_upper
            .iter()
            .chain(plan.into_lower.iter())
            .collect();
        assert!(!all.is_empty());
        for b in all {
            assert!((2..=4).contains(&b.corners));
            let n = b.corners as usize;
            // 꼭짓점은 왼쪽에서 오른쪽 순서이고 가장 깊은 꼭짓점의 깊이가 설계 깊이다.
            for k in 1..n {
                assert!(b.prof[k - 1].0 <= b.prof[k].0);
            }
            let deepest = b.prof[..n].iter().map(|p| p.1).fold(0.0, f64::max);
            assert_eq!(deepest, 1.0);
        }
    }
}
