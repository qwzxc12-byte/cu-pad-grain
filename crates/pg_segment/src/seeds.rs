//! 씨앗 찾기: 높이 지도의 봉우리 가운데 깊이(dynamics)가 충분한 것만 고른다.
//!
//! 봉우리의 깊이는 "봉우리 높이 - (더 높은 봉우리로 가는 길 가운데 가장 덜 내려가는 길의 가장 낮은 곳, 곧
//! 가장 높은 안장의 높이)"다. 깊이가 `h` 이상인 봉우리만 남기는 것은 형태학의 h-maxima와 같은 뜻이다.
//! 거리 지도에서는 화소 격자 때문에 생기는 얕은 봉우리(깊이 1 화소 안팎)를 버리고, 목이 충분히 잘록한
//! 곳에서만 씨앗이 둘로 나뉘게 하는 역할을 한다.
//!
//! 계산: 화소를 높은 것부터 차례로 물에서 드러나게 하면서 서로소 집합으로 섬을 합친다. 두 섬이 어떤
//! 화소에서 만나면 그 화소 높이가 안장이고, 봉우리가 낮은 쪽 섬의 깊이가 그때 정해진다.

use crate::common::{Connectivity, SegmentError, check_image, check_same};
use crate::order::{HeightOrder, Pad};
use pg_img::{GrayF32, Image, Labels, Mask};

/// 씨앗 하나.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Seed {
    /// 씨앗 화소의 x. 봉우리가 높이가 같은 여러 화소로 된 평평한 곳이면 래스터 순으로 첫 화소다.
    pub x: u32,
    /// 씨앗 화소의 y.
    pub y: u32,
    /// 봉우리 높이.
    pub height: f32,
    /// 깊이. 마스크의 연결 성분에서 가장 높은 봉우리는 `f32::INFINITY`다.
    pub depth: f32,
}

/// 씨앗 목록과 표시 지도.
#[derive(Debug, Clone, PartialEq)]
pub struct SeedSet {
    /// 씨앗 화소에 씨앗 번호(1부터)를 적은 지도. 나머지 화소는 0이다. `seeds[i]`의 번호가 `i + 1`이다.
    pub markers: Labels,
    /// 씨앗 목록. 씨앗 화소의 래스터 순서로 놓인다.
    pub seeds: Vec<Seed>,
}

/// 높이 지도에서 깊이가 `h` 이상인 봉우리를 씨앗으로 고른다.
///
/// - `dist`: 높이 지도(보통 거리 변환 결과). 마스크 안 화소의 값은 유한해야 한다.
/// - `mask`: 살필 영역. 0이 아닌 값은 모두 1로 본다. 마스크 밖 화소로는 길이 이어지지 않는다.
/// - `h`: 최소 깊이(0 이상의 유한한 값). 0이면 모든 봉우리가 씨앗이 된다.
/// - `conn`: 길을 잇는 이웃 관계.
///
/// 규칙:
/// - 마스크의 연결 성분마다 가장 높은 봉우리는 깊이와 상관없이 씨앗이 된다(성분마다 씨앗이 적어도 하나).
/// - 높이가 같은 봉우리끼리는 래스터 순서로 앞선 쪽을 "더 높은" 봉우리로 본다.
/// - 평평한 봉우리(높이가 같은 화소가 이어진 곳)는 씨앗 하나로 센다.
/// - `h`를 키우면 씨앗은 줄기만 한다(늘지 않는다).
///
/// 오류: 영상 크기가 0이거나 서로 다르거나 너무 클 때, `h`가 음수이거나 유한하지 않을 때,
/// 마스크 안에 NaN·무한대 높이가 있을 때.
pub fn find_seeds(
    dist: &GrayF32,
    mask: &Mask,
    h: f32,
    conn: Connectivity,
) -> Result<SeedSet, SegmentError> {
    check_image(dist, "높이 지도")?;
    check_same(dist, mask, "씨앗 마스크")?;
    check_depth(h)?;
    check_finite(dist, mask, "높이 지도")?;
    let pad = Pad::new(dist.w, dist.h);
    let order = HeightOrder::from_f32(&dist.data, &mask.data, &pad);
    let found = seeds_core(&order, &pad, h, conn);
    Ok(seed_set(&found, &order, &pad))
}

/// 최소 깊이 값 검사.
pub(crate) fn check_depth(h: f32) -> Result<(), SegmentError> {
    if !h.is_finite() || h < 0.0 {
        return Err(SegmentError::BadParam {
            name: "seed_h",
            reason: "0 이상의 유한한 값이어야 합니다.",
        });
    }
    Ok(())
}

/// 마스크 안 화소의 값이 모두 유한한지 검사한다.
pub(crate) fn check_finite(
    img: &GrayF32,
    mask: &Mask,
    what: &'static str,
) -> Result<(), SegmentError> {
    for (i, (&v, &m)) in img.data.iter().zip(&mask.data).enumerate() {
        if m != 0 && !v.is_finite() {
            return Err(SegmentError::NonFinite {
                what,
                x: i % img.w,
                y: i / img.w,
            });
        }
    }
    Ok(())
}

/// 찾은 씨앗(덧댄 색인, 깊이)을 공개 형식으로 바꾼다.
pub(crate) fn seed_set(found: &[(u32, f32)], order: &HeightOrder, pad: &Pad) -> SeedSet {
    let mut markers = vec![0u32; pad.w * pad.h];
    let mut seeds = Vec::with_capacity(found.len());
    for (n, &(p, depth)) in found.iter().enumerate() {
        let (x, y) = pad.xy(p as usize);
        markers[y * pad.w + x] = n as u32 + 1;
        let height = order.level_height[order.level[p as usize] as usize];
        seeds.push(Seed {
            x: x as u32,
            y: y as u32,
            height,
            depth,
        });
    }
    SeedSet {
        markers: Image {
            w: pad.w,
            h: pad.h,
            data: markers,
        },
        seeds,
    }
}

const NONE: u32 = u32::MAX;

/// 서로소 집합에서 뿌리를 찾는다(길 절반 줄이기).
#[inline]
fn find(parent: &mut [u32], mut x: u32) -> u32 {
    loop {
        let p = parent[x as usize];
        if p == x {
            return x;
        }
        let g = parent[p as usize];
        parent[x as usize] = g;
        x = g;
    }
}

/// 씨앗 찾기의 몸통. `(덧댄 색인, 깊이)`를 색인 오름차순(래스터 순)으로 돌려준다.
///
/// 섬의 뿌리는 언제나 그 섬에서 가장 높은 봉우리 화소(같은 높이면 래스터 순으로 첫 화소)다.
pub(crate) fn seeds_core(
    order: &HeightOrder,
    pad: &Pad,
    h_min: f32,
    conn: Connectivity,
) -> Vec<(u32, f32)> {
    let level = &order.level;
    let offsets = pad.offsets(conn);
    let mut parent = vec![NONE; pad.size];
    let mut found: Vec<(u32, f32)> = Vec::new();
    for &p in &order.order {
        let pu = p as usize;
        parent[pu] = p;
        let saddle_level = level[pu];
        let mut root = p;
        for &o in &offsets {
            let q = (pu as isize + o) as usize;
            let pq = parent[q];
            if pq == NONE || pq == root {
                // 마스크 밖이거나 아직 물 밑이다. 또는 이미 같은 섬이다(뿌리를 바로 가리키는 흔한 경우).
                continue;
            }
            let rq = find(&mut parent, q as u32);
            if rq == root {
                continue;
            }
            // 두 섬이 p에서 만난다. 봉우리가 높은 쪽(같으면 래스터 순으로 앞선 쪽)이 남는다.
            let (lr, lq) = (level[root as usize], level[rq as usize]);
            let (hi, lo) = if lq < lr || (lq == lr && rq < root) {
                (rq, root)
            } else {
                (root, rq)
            };
            let lo_level = level[lo as usize];
            if lo_level != saddle_level {
                let depth = order.level_height[lo_level as usize]
                    - order.level_height[saddle_level as usize];
                if depth >= h_min {
                    found.push((lo, depth));
                }
            }
            parent[lo as usize] = hi;
            root = hi;
        }
    }
    // 끝까지 남은 뿌리는 그 연결 성분에서 가장 높은 봉우리다.
    for &p in &order.order {
        if parent[p as usize] == p {
            found.push((p, f32::INFINITY));
        }
    }
    found.sort_by_key(|&(p, _)| p);
    found
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testutil::Rng;

    fn img(w: usize, h: usize, v: &[f32]) -> GrayF32 {
        Image {
            w,
            h,
            data: v.to_vec(),
        }
    }

    fn positions(s: &SeedSet) -> Vec<(u32, u32)> {
        s.seeds.iter().map(|s| (s.x, s.y)).collect()
    }

    #[test]
    fn depth_rule_on_a_line() {
        // 높이: 봉우리 5(x=1), 안장 3(x=3), 봉우리 4.5(x=4), 안장 1(x=6), 봉우리 9(x=8).
        let d = img(10, 1, &[1.0, 5.0, 4.0, 3.0, 4.5, 2.0, 1.0, 6.0, 9.0, 2.0]);
        let m = Mask::filled(10, 1, 1);
        // 깊이: x=8은 가장 높아 무한대, x=1은 5-1=4, x=4는 4.5-3=1.5.
        let s = find_seeds(&d, &m, 0.0, Connectivity::Four).unwrap();
        assert_eq!(positions(&s), vec![(1, 0), (4, 0), (8, 0)]);
        assert_eq!(s.seeds[0].depth, 4.0);
        assert_eq!(s.seeds[1].depth, 1.5);
        assert!(s.seeds[2].depth.is_infinite());
        assert_eq!(s.seeds[0].height, 5.0);
        assert_eq!(s.markers.data, vec![0, 1, 0, 0, 2, 0, 0, 0, 3, 0]);
        // 깊이가 정확히 h인 봉우리는 남는다("h 이상").
        let s = find_seeds(&d, &m, 1.5, Connectivity::Four).unwrap();
        assert_eq!(positions(&s), vec![(1, 0), (4, 0), (8, 0)]);
        let s = find_seeds(&d, &m, 1.6, Connectivity::Four).unwrap();
        assert_eq!(positions(&s), vec![(1, 0), (8, 0)]);
        let s = find_seeds(&d, &m, 4.0, Connectivity::Four).unwrap();
        assert_eq!(positions(&s), vec![(1, 0), (8, 0)]);
        let s = find_seeds(&d, &m, 4.5, Connectivity::Four).unwrap();
        assert_eq!(positions(&s), vec![(8, 0)]);
        // 아무리 크게 잡아도 성분마다 하나는 남는다.
        let s = find_seeds(&d, &m, 1e6, Connectivity::Four).unwrap();
        assert_eq!(positions(&s), vec![(8, 0)]);
    }

    #[test]
    fn every_mask_component_gets_a_seed() {
        // 마스크가 둘로 끊겨 있으면 낮은 쪽 성분에도 씨앗이 하나 생긴다.
        let d = img(7, 1, &[1.0, 2.0, 1.0, 9.0, 5.0, 8.0, 5.0]);
        let m = Mask {
            w: 7,
            h: 1,
            data: vec![1, 1, 1, 0, 1, 1, 1],
        };
        let s = find_seeds(&d, &m, 100.0, Connectivity::Four).unwrap();
        assert_eq!(positions(&s), vec![(1, 0), (5, 0)]);
        assert!(s.seeds.iter().all(|s| s.depth.is_infinite()));
        // 마스크가 비면 씨앗도 없다.
        let s = find_seeds(&d, &Mask::filled(7, 1, 0), 1.0, Connectivity::Four).unwrap();
        assert!(s.seeds.is_empty());
        assert!(s.markers.data.iter().all(|&v| v == 0));
    }

    #[test]
    fn plateau_counts_once_even_when_u_shaped() {
        // 높이 5인 평평한 곳이 U자 모양이다. 래스터 순으로는 두 팔이 따로 드러나지만 씨앗은 하나여야 한다.
        #[rustfmt::skip]
        let d = img(5, 4, &[
            1.0, 5.0, 1.0, 5.0, 1.0,
            1.0, 5.0, 1.0, 5.0, 1.0,
            1.0, 5.0, 5.0, 5.0, 1.0,
            1.0, 1.0, 1.0, 1.0, 1.0,
        ]);
        let m = Mask::filled(5, 4, 1);
        let s = find_seeds(&d, &m, 0.0, Connectivity::Four).unwrap();
        assert_eq!(positions(&s), vec![(1, 0)]);
        // 완전히 평평한 지도도 씨앗 하나다(첫 화소).
        let flat = GrayF32::filled(4, 3, 2.0);
        let s = find_seeds(&flat, &Mask::filled(4, 3, 1), 0.0, Connectivity::Four).unwrap();
        assert_eq!(positions(&s), vec![(0, 0)]);
    }

    #[test]
    fn equal_peaks_keep_the_first_as_higher() {
        // 높이가 같은 두 봉우리: 앞선 쪽이 "더 높은" 봉우리가 되고 뒤쪽의 깊이는 7-2=5다.
        let d = img(5, 1, &[7.0, 3.0, 2.0, 7.0, 1.0]);
        let m = Mask::filled(5, 1, 1);
        let s = find_seeds(&d, &m, 0.0, Connectivity::Four).unwrap();
        assert_eq!(positions(&s), vec![(0, 0), (3, 0)]);
        assert!(s.seeds[0].depth.is_infinite());
        assert_eq!(s.seeds[1].depth, 5.0);
    }

    #[test]
    fn connectivity_changes_the_saddle() {
        // 두 봉우리가 대각선으로만 이어진다. 4연결에서는 낮은 길(0)로 돌아가야 하고 8연결에서는 바로 만난다.
        #[rustfmt::skip]
        let d = img(3, 3, &[
            9.0, 6.0, 0.0,
            6.0, 0.0, 6.0,
            0.0, 6.0, 8.0,
        ]);
        let m = Mask::filled(3, 3, 1);
        let s4 = find_seeds(&d, &m, 0.0, Connectivity::Four).unwrap();
        assert_eq!(positions(&s4), vec![(0, 0), (2, 2)]);
        assert_eq!(s4.seeds[1].depth, 8.0);
        let s8 = find_seeds(&d, &m, 0.0, Connectivity::Eight).unwrap();
        assert_eq!(positions(&s8), vec![(0, 0), (2, 2)]);
        assert_eq!(s8.seeds[1].depth, 2.0);
    }

    /// 정의 그대로 구한 깊이: 봉우리 화소에서 시작해, 높이 t 이상인 화소만 밟아 "더 높은" 봉우리에 닿을 수 있는
    /// 가장 큰 t를 찾는다.
    fn brute_depths(d: &GrayF32, m: &Mask, conn: Connectivity) -> Vec<((u32, u32), f32)> {
        let (w, h) = (d.w, d.h);
        let better =
            |a: usize, b: usize| d.data[a] > d.data[b] || (d.data[a] == d.data[b] && a < b);
        let neighbors = |i: usize| -> Vec<usize> {
            let (x, y) = ((i % w) as i32, (i / w) as i32);
            conn.offsets()
                .iter()
                .filter_map(|&(dx, dy)| {
                    let (nx, ny) = (x + dx, y + dy);
                    (nx >= 0 && ny >= 0 && nx < w as i32 && ny < h as i32)
                        .then(|| ny as usize * w + nx as usize)
                })
                .filter(|&q| m.data[q] != 0)
                .collect()
        };
        // 같은 높이로 이어진 화소 묶음(평평한 곳)의 대표 = 래스터 순 첫 화소.
        let plateau = |start: usize| -> Vec<usize> {
            let mut seen = vec![start];
            let mut stack = vec![start];
            while let Some(p) = stack.pop() {
                for q in neighbors(p) {
                    if d.data[q] == d.data[start] && !seen.contains(&q) {
                        seen.push(q);
                        stack.push(q);
                    }
                }
            }
            seen.sort_unstable();
            seen
        };
        let mut out = Vec::new();
        for i in 0..w * h {
            if m.data[i] == 0 {
                continue;
            }
            let pl = plateau(i);
            if pl[0] != i {
                continue;
            }
            // 평평한 곳 둘레에 더 높은 화소가 있으면 봉우리가 아니다.
            let is_peak = pl
                .iter()
                .all(|&p| neighbors(p).iter().all(|&q| d.data[q] <= d.data[i]));
            if !is_peak {
                continue;
            }
            // 문턱 후보는 모든 높이 값. 높은 문턱부터 시도한다.
            let mut cands: Vec<f32> = d.data.iter().copied().filter(|&v| v <= d.data[i]).collect();
            cands.sort_by(|a, b| b.partial_cmp(a).unwrap());
            cands.dedup();
            let mut depth = f32::INFINITY;
            'outer: for &t in &cands {
                let mut seen = vec![false; w * h];
                let mut stack = vec![i];
                seen[i] = true;
                while let Some(p) = stack.pop() {
                    if better(p, i) {
                        depth = d.data[i] - t;
                        break 'outer;
                    }
                    for q in neighbors(p) {
                        if !seen[q] && d.data[q] >= t {
                            seen[q] = true;
                            stack.push(q);
                        }
                    }
                }
            }
            if depth > 0.0 {
                out.push((((i % w) as u32, (i / w) as u32), depth));
            }
        }
        out
    }

    #[test]
    fn matches_definition_on_random_maps() {
        let mut rng = Rng::new(0x5EED_0004);
        for round in 0..40 {
            let (w, h) = (3 + rng.below(8) as usize, 2 + rng.below(7) as usize);
            // 값의 가짓수를 줄여 같은 높이(평평한 곳, 같은 높이 봉우리)가 자주 나오게 한다.
            let levels = 3 + rng.below(6);
            let data: Vec<f32> = (0..w * h).map(|_| rng.below(levels) as f32).collect();
            let mask: Vec<u8> = (0..w * h).map(|_| u8::from(rng.below(10) < 8)).collect();
            let d = Image { w, h, data };
            let m = Image { w, h, data: mask };
            for conn in [Connectivity::Four, Connectivity::Eight] {
                let expect = brute_depths(&d, &m, conn);
                for hmin in [0.0f32, 1.0, 2.0, 3.5] {
                    let got = find_seeds(&d, &m, hmin, conn).unwrap();
                    let want: Vec<((u32, u32), f32)> = expect
                        .iter()
                        .copied()
                        .filter(|&(_, dep)| dep >= hmin)
                        .collect();
                    let have: Vec<((u32, u32), f32)> =
                        got.seeds.iter().map(|s| ((s.x, s.y), s.depth)).collect();
                    assert_eq!(have, want, "round {round} {conn:?} h={hmin}");
                }
            }
        }
    }

    #[test]
    fn seed_count_is_monotone_in_h() {
        let mut rng = Rng::new(0x5EED_0005);
        let (w, h) = (40usize, 30usize);
        let data: Vec<f32> = (0..w * h).map(|_| rng.below(1000) as f32 / 10.0).collect();
        let d = Image { w, h, data };
        let m = Mask::filled(w, h, 1);
        let mut prev = usize::MAX;
        for hmin in [0.0f32, 0.5, 1.0, 5.0, 20.0, 60.0, 200.0] {
            let n = find_seeds(&d, &m, hmin, Connectivity::Four)
                .unwrap()
                .seeds
                .len();
            assert!(n <= prev, "h={hmin}: {n} > {prev}");
            assert!(n >= 1);
            prev = n;
        }
        assert_eq!(prev, 1);
    }

    #[test]
    fn rejects_bad_input() {
        let d = GrayF32::filled(3, 2, 1.0);
        let m = Mask::filled(3, 2, 1);
        assert!(find_seeds(&d, &Mask::filled(2, 3, 1), 1.0, Connectivity::Four).is_err());
        assert!(find_seeds(&d, &m, -1.0, Connectivity::Four).is_err());
        assert!(find_seeds(&d, &m, f32::NAN, Connectivity::Four).is_err());
        assert!(find_seeds(&d, &m, f32::INFINITY, Connectivity::Four).is_err());
        let mut bad = d.clone();
        bad.data[4] = f32::NAN;
        assert_eq!(
            find_seeds(&bad, &m, 1.0, Connectivity::Four),
            Err(SegmentError::NonFinite {
                what: "높이 지도",
                x: 1,
                y: 1
            })
        );
        // 마스크 밖의 NaN은 보지 않는다.
        let mut m2 = m.clone();
        m2.data[4] = 0;
        assert!(find_seeds(&bad, &m2, 1.0, Connectivity::Four).is_ok());
        bad.data[4] = f32::INFINITY;
        assert!(find_seeds(&bad, &m, 1.0, Connectivity::Four).is_err());
    }
}
