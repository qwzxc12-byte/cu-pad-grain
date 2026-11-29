//! 씨앗에서 시작하는 watershed(경계선 화소를 남기지 않는 방식).
//!
//! 씨앗 화소를 대기열에 넣고, 우선순위가 가장 높은 화소부터 꺼내 아직 번호가 없는 이웃에게 자기 번호를 준다.
//! 번호를 받은 이웃은 곧바로 대기열에 들어간다. 이때 우선순위는 **"자기 높이"와 "지금 꺼내고 있는 높이" 가운데
//! 낮은 쪽**이다. 곧 물이 이미 내려온 높이보다 높은 화소(씨앗이 없는 얕은 봉우리)는 새치기하지 않고 지금 높이의
//! 줄 맨 뒤에 선다. 우선순위가 같으면 먼저 들어간 화소가 먼저 나온다.
//!
//! 이것은 계층 대기열로 물을 채우는 고전적인 방식(Meyer)이다. scikit-image 0.26의
//! `watershed(-dist, markers, connectivity, mask=..., watershed_line=False)`와 견주어 보면, 씨앗 화소들의 높이가
//! 서로 다른 자료에서는 결과가 화소 단위로 같았다(`tests/reference.rs`: 같은 높이가 아주 많은 지도를 포함한
//! 기준 자료 넷, 4연결·8연결 모두 차이 0). 높이가 같은 씨앗 화소가 여럿이면 scikit-image는 그 씨앗들을 내부 힙이
//! 정하는 순서로 꺼내고 여기서는 래스터 순으로 꺼내므로, 두 물이 같은 순간에 닿는 화소에서 번호가 다를 수 있다.
//!
//! 높은 화소를 새치기시키지 않는 까닭: 씨앗 없는 얕은 봉우리에 두 영역의 물이 같은 높이에서 닿았을 때,
//! 새치기를 허용하면 먼저 꺼내진 한쪽이 봉우리 전체를 가져간다. 줄을 서게 하면 봉우리가 양쪽에서 번갈아
//! 한 겹씩 채워져 가운데에서 나뉜다.
//!
//! 대기열은 "수준(서로 다른 높이 값)마다 선입선출 줄 하나"로 만들어 화소 수에 비례하는 시간에 돈다.

use crate::common::{Connectivity, SegmentError, check_image, check_same};
#[cfg(doc)]
use crate::order::NO_LEVEL;
use crate::order::{HeightOrder, Pad};
use crate::seeds::check_finite;
use pg_img::{GrayF32, Image, Labels, Mask};

/// 씨앗 표시에서 시작해 마스크 안을 높이가 큰 화소부터 채운다.
///
/// - `dist`: 높이 지도(보통 거리 변환 결과). 마스크 안 화소의 값은 유한해야 한다.
/// - `markers`: 씨앗 표시. 0이 아닌 화소가 그 번호의 씨앗이다(여러 화소여도 된다). 마스크 밖의 표시는 무시한다.
/// - `mask`: 채울 영역. 0이 아닌 값은 모두 1로 본다.
/// - `conn`: 번호가 퍼지는 이웃 관계.
///
/// 돌려주는 번호 지도에서, 마스크 안이고 씨앗과 (마스크 안에서) 이어진 화소는 모두 씨앗 번호 가운데 하나를
/// 갖는다. 영역 사이에 번호 없는 경계선 화소를 남기지 않는다. 씨앗이 하나도 없는 마스크 성분과 마스크 밖은 0이다.
///
/// 결정 규칙: 처음에 씨앗 화소를 래스터 순으로, 자기 높이를 우선순위로 넣는다. 꺼낼 때는 우선순위가 높은
/// 화소부터, 우선순위가 같으면 먼저 넣은 것부터 꺼낸다. 꺼낸 화소의 이웃은 위·왼쪽·오른쪽·아래(8연결이면
/// 이어서 왼쪽 위·오른쪽 위·왼쪽 아래·오른쪽 아래) 순으로 살피고, 번호 없는 이웃은 그 자리에서 번호를 받고
/// 대기열에 들어간다. 이웃의 우선순위는 "이웃의 높이"와 "꺼낸 화소의 우선순위" 가운데 낮은 쪽이다.
///
/// 오류: 영상 크기가 0이거나 서로 다르거나 너무 클 때, 마스크 안에 NaN·무한대 높이가 있을 때.
pub fn watershed(
    dist: &GrayF32,
    markers: &Labels,
    mask: &Mask,
    conn: Connectivity,
) -> Result<Labels, SegmentError> {
    check_image(dist, "높이 지도")?;
    check_same(dist, markers, "씨앗 표시")?;
    check_same(dist, mask, "watershed 마스크")?;
    check_finite(dist, mask, "높이 지도")?;
    let (w, h) = (dist.w, dist.h);
    let pad = Pad::new(w, h);
    let mut order = HeightOrder::from_f32(&dist.data, &mask.data, &pad);
    let mut init: Vec<(u32, u32)> = Vec::new();
    for y in 0..h {
        for x in 0..w {
            let m = markers.data[y * w + x];
            if m != 0 {
                init.push((pad.index(x, y) as u32, m));
            }
        }
    }
    let padded = watershed_core(&mut order, &pad, &init, conn);
    Ok(Image {
        w,
        h,
        data: pad.unpad(&padded),
    })
}

/// 수준 값에 붙이는 "이미 번호를 받았다" 표시. 수준 수는 2^30 이하라서 이 비트와 겹치지 않는다.
/// [`NO_LEVEL`]도 이 비트가 켜져 있으므로 마스크 밖 칸은 "번호를 줄 수 없는 칸"으로 함께 걸러진다.
const CLAIMED: u32 = 0x8000_0000;

/// watershed의 몸통. 모든 배열은 덧댄 격자 기준이다.
///
/// - `order`: 마스크 안 화소의 높이 순서. 이 함수가 안의 배열을 작업 공간으로 고쳐 쓰므로 부른 뒤에는 쓸 수 없다.
/// - `init`: `(색인, 번호)` 씨앗 목록. 넣는 순서대로 대기열에 들어간다(보통 래스터 순).
///
/// 돌려주는 것은 덧댄 격자의 번호 배열이다.
///
/// 대기열은 "수준(서로 다른 높이 값)마다 선입선출 줄 하나"이고, 수준을 높은 것부터 차례로 비운다.
/// 우선순위는 지금 수준보다 높아질 수 없으므로(위 규칙) 한 번 지나간 수준으로 되돌아갈 일이 없다.
///
/// 수준 `l`의 줄은 두 토막이다.
/// - 앞 토막: 더 높은 수준을 비우는 동안 미리 들어온 화소. 모두 높이가 수준 `l`인 화소이고 화소는 한 번만
///   줄을 서므로 많아야 그 수준의 화소 수만큼이다. 그래서 `order.order`의 수준 `l` 구간을 그대로 저장 공간으로 쓴다.
/// - 뒤 토막(`late`): 수준 `l`을 비우는 동안 들어온 화소(높이가 수준 `l`이거나 그보다 높은 화소).
///   앞 토막보다 늦게 들어왔으므로 앞 토막을 다 꺼낸 뒤에 넣은 순서대로 꺼낸다. 수준이 바뀌면 비운다.
///   길이는 마스크 안 화소 수를 넘지 않는다.
pub(crate) fn watershed_core(
    order: &mut HeightOrder,
    pad: &Pad,
    init: &[(u32, u32)],
    conn: Connectivity,
) -> Vec<u32> {
    let offsets = pad.offsets(conn);
    let n_levels = order.level_height.len();
    let HeightOrder {
        order: queue,
        level,
        level_start,
        ..
    } = order;
    let mut labels = vec![0u32; pad.size];
    // 수준별 앞 토막의 쓸 자리.
    let mut wr: Vec<u32> = level_start[..n_levels].to_vec();

    for &(p, label) in init {
        let pu = p as usize;
        if label == 0 || pu >= pad.size {
            continue;
        }
        let l = level[pu];
        if l & CLAIMED != 0 {
            continue; // 마스크 밖이거나 이미 다른 씨앗이 차지했다.
        }
        level[pu] = l | CLAIMED;
        labels[pu] = label;
        let l = l as usize;
        queue[wr[l] as usize] = p;
        wr[l] += 1;
    }

    let mut late: Vec<u32> = Vec::new();
    for now in 0..n_levels {
        // 이 수준을 비우는 동안 들어오는 화소는 모두 `late`로 가므로 앞 토막의 끝은 여기서 정해진다.
        let (mut next, end) = (level_start[now] as usize, wr[now] as usize);
        if next == end {
            continue; // 미리 들어온 화소가 없으면 이 수준에서 할 일이 없다.
        }
        let now = now as u32;
        let mut late_next = 0usize;
        loop {
            let p = if next < end {
                next += 1;
                queue[next - 1] as usize
            } else if late_next < late.len() {
                late_next += 1;
                late[late_next - 1] as usize
            } else {
                break;
            };
            let label = labels[p];
            for &o in &offsets {
                let q = (p as isize + o) as usize;
                let l = level[q];
                if l & CLAIMED != 0 {
                    continue;
                }
                level[q] = l | CLAIMED;
                labels[q] = label;
                if l <= now {
                    // 지금 수준과 같거나 더 높은 화소: 지금 수준의 줄 맨 뒤에 선다.
                    late.push(q as u32);
                } else {
                    let l = l as usize;
                    queue[wr[l] as usize] = q as u32;
                    wr[l] += 1;
                }
            }
        }
        late.clear();
    }
    labels
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::order::f32_key;
    use crate::testutil::{Rng, labels_from, mask_from};

    fn line(v: &[f32]) -> GrayF32 {
        Image {
            w: v.len(),
            h: 1,
            data: v.to_vec(),
        }
    }

    fn marks(n: usize, at: &[(usize, u32)]) -> Labels {
        let mut m = Labels::new(n, 1);
        for &(x, l) in at {
            m.data[x] = l;
        }
        m
    }

    #[test]
    fn splits_at_the_valley() {
        // 두 봉우리(x=1, x=5) 사이의 골짜기는 x=3이다. 골짜기 화소는 먼저 닿는 쪽이 갖는다.
        let d = line(&[2.0, 5.0, 3.0, 1.0, 2.5, 6.0, 4.0]);
        let m = Mask::filled(7, 1, 1);
        let l = watershed(&d, &marks(7, &[(1, 1), (5, 2)]), &m, Connectivity::Four).unwrap();
        // 꺼내는 순서: 6.0(x=5) → 5.0(x=1) → 4.0(x=6) → 3.0(x=2) → 2.5(x=4) → 2.0(x=0) → 1.0(x=3).
        // x=3은 x=2(3.0)가 x=4(2.5)보다 먼저 꺼내지므로 1번이 갖는다.
        assert_eq!(l.data, vec![1, 1, 1, 1, 2, 2, 2]);
    }

    #[test]
    fn equal_priority_is_first_in_first_out() {
        // 완전히 평평하면 두 씨앗이 번갈아 한 칸씩 퍼지고, 가운데 화소는 먼저 넣은 씨앗이 갖는다.
        let d = line(&[1.0; 7]);
        let m = Mask::filled(7, 1, 1);
        let l = watershed(&d, &marks(7, &[(0, 1), (6, 2)]), &m, Connectivity::Four).unwrap();
        assert_eq!(l.data, vec![1, 1, 1, 1, 2, 2, 2]);
        // 번호가 아니라 넣은 순서(래스터 순)가 기준이다.
        let l = watershed(&d, &marks(7, &[(0, 9), (6, 3)]), &m, Connectivity::Four).unwrap();
        assert_eq!(l.data, vec![9, 9, 9, 9, 3, 3, 3]);
    }

    #[test]
    fn low_bump_without_seed_goes_to_whoever_arrives_first() {
        // x=3의 얕은 봉우리(4.0)에는 씨앗이 없다. 왼쪽 씨앗의 물이 높은 안장(x=2, 3.5)을 먼저 넘어 봉우리를 차지한다.
        let d = line(&[9.0, 5.0, 3.5, 4.0, 2.0, 1.0, 7.0]);
        let m = Mask::filled(7, 1, 1);
        let l = watershed(&d, &marks(7, &[(0, 1), (6, 2)]), &m, Connectivity::Four).unwrap();
        // 순서: 9(x0): x1에 1번 → 7(x6): x5에 2번 → 5(x1): x2에 1번 → 3.5(x2): x3에 1번
        //       → x3(높이 4.0이지만 물은 이미 3.5까지 내려왔으므로 3.5의 줄에 선다): x4에 1번 → 2.0(x4) → 1.0(x5).
        assert_eq!(l.data, vec![1, 1, 1, 1, 1, 2, 2]);
    }

    #[test]
    fn higher_pixel_waits_in_line_at_the_current_level() {
        // 지금 물 높이보다 높은 화소가 새치기하지 않는다는 규칙이 결과를 바꾸는 가장 작은 보기 가운데 하나.
        // (scikit-image 0.26의 watershed(-height, markers, connectivity=1)도 아래와 같은 답을 낸다.)
        let d = Image {
            w: 4,
            h: 3,
            data: vec![
                0.0, 2.0, 1.0, 2.0, //
                0.0, 0.0, 0.0, 1.0, //
                0.0, 1.0, 1.0, 0.0, //
            ],
        };
        let m = Mask::filled(4, 3, 1);
        let mut mk = Labels::new(4, 3);
        mk.set(0, 0, 1);
        mk.set(1, 0, 2);
        // 높이 2: (1,0)이 (2,0)과 (1,1)에 2번을 준다. 높이 1: (2,0)이 (3,0)과 (2,1)에, (3,0)이 (3,1)에,
        // (3,1)이 (3,2)에 2번을 준다. 높이 0의 줄은 넣은 순서대로 (0,0), (1,1), (2,1), (3,2)다.
        // (0,0)이 (0,1)에 1번을 주고, (1,1)이 (1,2)에 2번을 준다. (1,2)는 높이가 1이지만 높이 0의 줄 뒤에
        // 서므로, 먼저 줄을 선 (0,1)이 (0,2)를 차지한다. 새치기를 허용하면 (1,2)가 먼저 나와 (0,2)가 2번이 된다.
        let l = watershed(&d, &mk, &m, Connectivity::Four).unwrap();
        assert_eq!(
            l,
            labels_from(&[
                "1222", //
                "1222", //
                "1222", //
            ])
        );
    }

    #[test]
    fn mask_blocks_and_unreached_parts_stay_zero() {
        let d = GrayF32::filled(5, 3, 1.0);
        let m = mask_from(&[
            "##.##", //
            "##.##", //
            "##.##", //
        ]);
        let mut mk = Labels::new(5, 3);
        mk.set(0, 0, 4);
        mk.set(2, 1, 8); // 마스크 밖의 씨앗은 무시한다.
        let l = watershed(&d, &mk, &m, Connectivity::Eight).unwrap();
        assert_eq!(
            l,
            labels_from(&[
                "44...", //
                "44...", //
                "44...", //
            ])
        );
    }

    #[test]
    fn diagonal_gap_is_open_only_for_eight_connectivity() {
        let d = GrayF32::filled(3, 3, 1.0);
        let m = mask_from(&[
            "##.", //
            "#.#", //
            ".##", //
        ]);
        let mut mk = Labels::new(3, 3);
        mk.set(0, 0, 1);
        let l4 = watershed(&d, &mk, &m, Connectivity::Four).unwrap();
        assert_eq!(l4, labels_from(&["11.", "1..", "..."]));
        let l8 = watershed(&d, &mk, &m, Connectivity::Eight).unwrap();
        assert_eq!(l8, labels_from(&["11.", "1.1", ".11"]));
    }

    /// 기준 구현: (우선순위, 넣은 차례) 우선순위 큐를 그대로 쓴다.
    /// 우선순위는 "자기 높이"와 "자기에게 번호를 준 화소의 우선순위" 가운데 낮은 쪽이다.
    fn reference(d: &GrayF32, mk: &Labels, m: &Mask, conn: Connectivity) -> Vec<u32> {
        use std::cmp::Reverse;
        use std::collections::BinaryHeap;
        let (w, h) = (d.w, d.h);
        let mut out = vec![0u32; w * h];
        let mut heap: BinaryHeap<(u32, Reverse<u64>, usize)> = BinaryHeap::new();
        let mut age = 0u64;
        for i in 0..w * h {
            if mk.data[i] != 0 && m.data[i] != 0 {
                out[i] = mk.data[i];
                heap.push((f32_key(d.data[i]), Reverse(age), i));
                age += 1;
            }
        }
        while let Some((now, _, p)) = heap.pop() {
            let (x, y) = ((p % w) as i32, (p / w) as i32);
            for &(dx, dy) in conn.offsets() {
                let (nx, ny) = (x + dx, y + dy);
                if nx < 0 || ny < 0 || nx >= w as i32 || ny >= h as i32 {
                    continue;
                }
                let q = ny as usize * w + nx as usize;
                if m.data[q] != 0 && out[q] == 0 {
                    out[q] = out[p];
                    heap.push((f32_key(d.data[q]).min(now), Reverse(age), q));
                    age += 1;
                }
            }
        }
        out
    }

    #[test]
    fn matches_plain_priority_queue_on_random_maps() {
        let mut rng = Rng::new(0x5EED_0006);
        for round in 0..30 {
            let (w, h) = (4 + rng.below(20) as usize, 3 + rng.below(15) as usize);
            // 같은 높이가 많이 나오게 값의 가짓수를 줄인 판과, 거의 겹치지 않는 판을 번갈아 쓴다.
            let levels = if round % 2 == 0 {
                4 + rng.below(5)
            } else {
                100_000
            };
            let data: Vec<f32> = (0..w * h)
                .map(|_| rng.below(levels) as f32 * 0.25)
                .collect();
            let mask: Vec<u8> = (0..w * h).map(|_| u8::from(rng.below(10) < 8)).collect();
            let mut mk = vec![0u32; w * h];
            for _ in 0..1 + rng.below(6) {
                let i = rng.below((w * h) as u32) as usize;
                mk[i] = 1 + rng.below(5);
            }
            let d = Image { w, h, data };
            let m = Image { w, h, data: mask };
            let mk = Image { w, h, data: mk };
            for conn in [Connectivity::Four, Connectivity::Eight] {
                let got = watershed(&d, &mk, &m, conn).unwrap();
                assert_eq!(
                    got.data,
                    reference(&d, &mk, &m, conn),
                    "round {round} {conn:?}"
                );
            }
        }
    }

    #[test]
    fn every_reachable_pixel_gets_a_label() {
        let mut rng = Rng::new(0x5EED_0007);
        let (w, h) = (30usize, 20usize);
        let data: Vec<f32> = (0..w * h).map(|_| rng.below(50) as f32).collect();
        let d = Image { w, h, data };
        let m = Mask::filled(w, h, 1);
        let mut mk = Labels::new(w, h);
        mk.set(3, 3, 1);
        mk.set(25, 15, 2);
        let l = watershed(&d, &mk, &m, Connectivity::Four).unwrap();
        assert!(l.data.iter().all(|&v| v == 1 || v == 2));
        assert_eq!(l.get(3, 3), 1);
        assert_eq!(l.get(25, 15), 2);
    }

    #[test]
    fn rejects_bad_input() {
        let d = GrayF32::filled(3, 2, 1.0);
        let m = Mask::filled(3, 2, 1);
        let mk = Labels::new(3, 2);
        assert!(watershed(&d, &Labels::new(2, 2), &m, Connectivity::Four).is_err());
        assert!(watershed(&d, &mk, &Mask::filled(3, 3, 1), Connectivity::Four).is_err());
        let mut bad = d.clone();
        bad.data[0] = f32::NAN;
        assert!(watershed(&bad, &mk, &m, Connectivity::Four).is_err());
        // 씨앗이 없으면 모두 0이다.
        assert!(
            watershed(&d, &mk, &m, Connectivity::Four)
                .unwrap()
                .data
                .iter()
                .all(|&v| v == 0)
        );
    }
}
