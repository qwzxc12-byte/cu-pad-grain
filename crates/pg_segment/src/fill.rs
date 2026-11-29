//! 번호 없는 화소(경계 화소) 채우기.

use crate::common::{SegmentError, check_image, check_same};
use pg_img::{Image, Labels, Mask};

/// 채우기 결과.
#[derive(Debug, Clone, PartialEq)]
pub struct FillOutput {
    /// 채운 번호 지도.
    pub labels: Labels,
    /// 이번에 번호를 받은 화소 수.
    pub filled: u64,
    /// `domain` 안인데 어떤 번호와도 이어지지 않아 0으로 남은 화소 수.
    pub unreached: u64,
}

/// `domain` 안의 번호 없는(0) 화소를 가장 가까운 번호로 채운다.
///
/// - `labels`: 번호 지도. 0은 "아직 번호 없음"이다.
/// - `domain`: 채울 범위(보통 분석 영역). 0이 아닌 값은 모두 1로 본다.
///
/// 규칙(다중 출발 너비 우선 탐색):
/// - 출발점은 `domain` 안에서 이미 번호가 있는 모든 화소다.
/// - 거리는 `domain` 안에서 4이웃(위·아래·왼쪽·오른쪽)으로 한 칸씩 걸어간 걸음 수다. `domain` 밖으로는 지나가지 않는다.
/// - 번호 없는 화소는 걸음 수가 가장 적은 출발점의 번호를 받는다.
/// - 걸음 수가 같은 출발점이 여럿이면 그 가운데 가장 작은 번호를 받는다. 이 규칙은 화소를 살피는 순서와 무관하다.
///   (폭이 홀수인 경계 띠의 가운데 줄이 한쪽 영역에 고르게 붙으므로 경계가 들쭉날쭉해지지 않는다.)
/// - `domain` 밖 화소와 이미 번호가 있는 화소는 그대로 둔다.
/// - 어떤 번호와도 이어지지 않는 `domain` 화소는 0으로 남고 그 수를 `unreached`로 알려 준다.
///
/// 오류: 영상 크기가 0이거나 서로 다르거나 너무 클 때.
pub fn fill_unlabeled(labels: &Labels, domain: &Mask) -> Result<FillOutput, SegmentError> {
    check_image(labels, "번호 지도")?;
    check_same(labels, domain, "채울 범위 마스크")?;
    let (w, h) = (labels.w, labels.h);
    let n = w * h;
    let mut out = labels.data.clone();
    let dom = &domain.data;

    // 이웃 가운데 채울 화소가 있는 출발점만 첫 둘레로 삼는다.
    let mut frontier: Vec<u32> = Vec::new();
    let mut todo = 0u64;
    for y in 0..h {
        for x in 0..w {
            let i = y * w + x;
            if dom[i] == 0 {
                continue;
            }
            if out[i] == 0 {
                todo += 1;
                continue;
            }
            let open = |j: usize| dom[j] != 0 && out[j] == 0;
            if (x > 0 && open(i - 1))
                || (x + 1 < w && open(i + 1))
                || (y > 0 && open(i - w))
                || (y + 1 < h && open(i + w))
            {
                frontier.push(i as u32);
            }
        }
    }
    let mut filled = 0u64;
    if todo > 0 && !frontier.is_empty() {
        // 이번 바퀴에 번호를 받을 화소의 임시 번호. 바퀴가 끝나면 한꺼번에 확정한다.
        // (바퀴 도중에 확정하면 같은 걸음 수의 다른 출발점과 견줄 수 없다.)
        let mut pending = vec![0u32; n];
        let mut next: Vec<u32> = Vec::new();
        while !frontier.is_empty() {
            next.clear();
            for &p in &frontier {
                let p = p as usize;
                let label = out[p];
                let x = p % w;
                let mut visit = |q: usize| {
                    if dom[q] == 0 || out[q] != 0 {
                        return;
                    }
                    if pending[q] == 0 {
                        pending[q] = label;
                        next.push(q as u32);
                    } else if label < pending[q] {
                        pending[q] = label;
                    }
                };
                if p >= w {
                    visit(p - w);
                }
                if x > 0 {
                    visit(p - 1);
                }
                if x + 1 < w {
                    visit(p + 1);
                }
                if p + w < n {
                    visit(p + w);
                }
            }
            for &q in &next {
                out[q as usize] = pending[q as usize];
            }
            filled += next.len() as u64;
            std::mem::swap(&mut frontier, &mut next);
        }
    }
    Ok(FillOutput {
        labels: Image { w, h, data: out },
        filled,
        unreached: todo - filled,
    })
}

/// [`fill_unlabeled`]와 같은 일을 하되, 걸음 수가 같은 이웃 grain이 여럿이면 작은 번호 대신 "밝기가 더 닮은 grain"에 붙인다.
///
/// 이온 채널링 영상에서 grain 하나의 밝기는 결정 방위로 정해져 grain 안에서 거의 고르다. 경계 띠(팽창한 Canny 경계)의
/// 가운데 화소는 양쪽에서 걸음 수가 같은데, 작은 번호로 정하면 늘 한쪽(먼저 번호를 받은 쪽)으로 붙어 긴 경계(접합면 등)가
/// 한 방향으로 1~2화소 밀린다. 밝기로 정하면 그 화소가 밝기가 닮은 쪽으로 가 경계가 밝기 계단 자리에 놓인다.
/// 걸음 수를 먼저 보는 까닭: 밝기를 먼저 보면 잡음 많은 띠에서 경계가 들쭉날쭉해져 조각이 늘었다(합성 1536 보통 절편
/// 오차 5.7 % -> 18.6 %).
///
/// - `intensity`: 밝기 영상(잡음 제거 뒤). 크기가 `labels`와 같아야 한다.
/// - grain마다 평균 밝기는 이미 번호가 있는 `domain` 안 화소로 한 번 구하고 바꾸지 않는다.
/// - 우선순위: (걸음 수, `|밝기 - 그 grain 평균|`(반올림 DN), 번호, 화소 위치)가 작은 쪽. 그래서 순서와 무관하게 결정적이고,
///   밝기가 평평하면 [`fill_unlabeled`]와 같다.
/// - 어떤 번호와도 이어지지 않는 화소는 0으로 남는다(`unreached`).
///
/// 오류: 영상 크기가 0이거나 서로 다르거나 너무 클 때.
pub fn fill_unlabeled_by_intensity(
    labels: &Labels,
    domain: &Mask,
    intensity: &pg_img::Gray8,
) -> Result<FillOutput, SegmentError> {
    use std::cmp::Reverse;
    use std::collections::BinaryHeap;

    check_image(labels, "번호 지도")?;
    check_same(labels, domain, "채울 범위 마스크")?;
    check_same(labels, intensity, "밝기 영상")?;
    let (w, h) = (labels.w, labels.h);
    let n = w * h;
    let mut out = labels.data.clone();
    let dom = &domain.data;
    let int = &intensity.data;

    // grain별 평균 밝기(번호 있는 domain 안 화소). 번호는 영상 화소 수보다 클 수 없게 검사한다.
    let max_label = out
        .iter()
        .zip(dom)
        .filter(|&(_, &d)| d != 0)
        .map(|(&l, _)| l)
        .max()
        .unwrap_or(0) as usize;
    if max_label > n {
        return Err(SegmentError::LabelOutOfRange {
            what: "번호 지도",
            label: max_label as u32,
            max: u32::try_from(n).unwrap_or(u32::MAX),
        });
    }
    let mut sum = vec![0u64; max_label + 1];
    let mut cnt = vec![0u64; max_label + 1];
    let mut todo = 0u64;
    for i in 0..n {
        if dom[i] == 0 {
            continue;
        }
        let l = out[i] as usize;
        if l == 0 {
            todo += 1;
        } else {
            sum[l] += u64::from(int[i]);
            cnt[l] += 1;
        }
    }
    // 밝기 차는 반올림한 DN 정수로 비교한다(평균은 정수 합/개수라 결정적). 밝기 차가 같으면(밝기가 고른 곳)
    // 걸음 수가 적은 쪽, 그다음 작은 번호가 이긴다. 그래서 밝기가 평평한 곳에서는 [`fill_unlabeled`]와 같다.
    let cost = |i: usize, l: u32| -> u32 {
        let l = l as usize;
        let c = cnt[l].max(1);
        let diff = (u64::from(int[i]) * c).abs_diff(sum[l]);
        ((diff + c / 2) / c).min(u64::from(u32::MAX)) as u32
    };
    type Key = Reverse<(u32, u32, u32, u32)>; // (걸음 수, 밝기 차, 번호, 화소)
    let mut heap: BinaryHeap<Key> = BinaryHeap::new();
    let push_neighbors = |p: usize, l: u32, d: u32, out: &[u32], heap: &mut BinaryHeap<Key>| {
        let x = p % w;
        let mut try_q = |q: usize| {
            if dom[q] != 0 && out[q] == 0 {
                heap.push(Reverse((d + 1, cost(q, l), l, q as u32)));
            }
        };
        if p >= w {
            try_q(p - w);
        }
        if x > 0 {
            try_q(p - 1);
        }
        if x + 1 < w {
            try_q(p + 1);
        }
        if p + w < n {
            try_q(p + w);
        }
    };
    if todo > 0 {
        for p in 0..n {
            if dom[p] != 0 && out[p] != 0 {
                push_neighbors(p, out[p], 0, &out, &mut heap);
            }
        }
    }
    let mut filled = 0u64;
    while let Some(Reverse((d, _, l, q))) = heap.pop() {
        let q = q as usize;
        if out[q] != 0 {
            continue;
        }
        out[q] = l;
        filled += 1;
        push_neighbors(q, l, d, &out, &mut heap);
    }
    Ok(FillOutput {
        labels: Image { w, h, data: out },
        filled,
        unreached: todo - filled,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testutil::{Rng, labels_from, mask_from};

    #[test]
    fn intensity_fill_puts_the_boundary_at_the_brightness_step() {
        // 위 grain(밝기 200)과 아래 grain(밝기 40) 사이 세 줄짜리 띠. 띠의 밝기 200, 120, 40: 가운데 줄(120)은
        // 위(평균 200)와 80, 아래(평균 40)와 80 차이로 같아 (위치, 번호)가 작은 쪽, 첫 줄은 위, 셋째 줄은 아래로 간다.
        // 걸음 수 규칙이라면 가운데 줄이 작은 번호(2 = 아래)로 가서 경계가 한 줄 위로 밀린다.
        let l = labels_from(&["5555", "....", "....", "....", "2222"]);
        let mut g = pg_img::Gray8::new(4, 5);
        for x in 0..4 {
            for (y, v) in [(0, 200u8), (1, 200), (2, 121), (3, 40), (4, 40)] {
                g.set(x, y, v);
            }
        }
        let out = fill_unlabeled_by_intensity(&l, &Mask::filled(4, 5, 1), &g).unwrap();
        // 가운데 줄 121은 위 평균 200과 79, 아래 평균 40과 81 차이 -> 위.
        assert_eq!(
            out.labels,
            labels_from(&["5555", "5555", "5555", "2222", "2222"])
        );
        assert_eq!((out.filled, out.unreached), (12, 0));
        // 같은 입력이면 늘 같다.
        assert_eq!(
            fill_unlabeled_by_intensity(&l, &Mask::filled(4, 5, 1), &g).unwrap(),
            out
        );
    }

    #[test]
    fn nearest_label_wins_and_ties_go_to_the_smaller_label() {
        // 가운데 세 줄이 경계 띠다. 띠의 가운데 줄은 양쪽에서 두 걸음이라 작은 번호(2)가 갖는다.
        let l = labels_from(&[
            "5555", //
            "....", //
            "....", //
            "....", //
            "2222", //
        ]);
        let out = fill_unlabeled(&l, &Mask::filled(4, 5, 1)).unwrap();
        assert_eq!(
            out.labels,
            labels_from(&[
                "5555", //
                "5555", //
                "2222", //
                "2222", //
                "2222", //
            ])
        );
        assert_eq!((out.filled, out.unreached), (12, 0));
    }

    #[test]
    fn distance_is_measured_inside_the_domain() {
        // 오른쪽 위 칸은 3번과 붙어 있어 보이지만 그 사이가 domain 밖이라 돌아가야 한다. 1번이 더 가깝다.
        let l = labels_from(&[
            "1..", //
            "...", //
            "..3", //
        ]);
        let d = mask_from(&[
            "###", //
            "#..", //
            "###", //
        ]);
        let out = fill_unlabeled(&l, &d).unwrap();
        assert_eq!(
            out.labels,
            labels_from(&[
                "111", //
                "1..", //
                "133", //
            ])
        );
        // (0,2)는 1번에서 두 걸음, 3번에서도 두 걸음이라 작은 번호 1이 갖는다.
        assert_eq!(out.unreached, 0);
    }

    #[test]
    fn unreachable_pixels_stay_zero_and_outside_is_untouched() {
        let l = labels_from(&[
            "7....", //
            ".....", //
        ]);
        let d = mask_from(&[
            "##.##", //
            "##.##", //
        ]);
        let out = fill_unlabeled(&l, &d).unwrap();
        assert_eq!(
            out.labels,
            labels_from(&[
                "77...", //
                "77...", //
            ])
        );
        assert_eq!((out.filled, out.unreached), (3, 4));
        // domain 밖에 있는 번호는 출발점이 아니고, 값도 그대로 남는다.
        let l = labels_from(&["4..", "..."]);
        let d = mask_from(&[".##", "###"]);
        let out = fill_unlabeled(&l, &d).unwrap();
        assert_eq!(out.labels, l);
        assert_eq!((out.filled, out.unreached), (0, 5));
    }

    /// 정의 그대로: 화소마다 domain 안 4이웃 걸음 수가 가장 적은 출발점들 가운데 가장 작은 번호.
    fn brute(l: &Labels, d: &Mask) -> Vec<u32> {
        let (w, h) = (l.w, l.h);
        let mut out = l.data.clone();
        for t in 0..w * h {
            if d.data[t] == 0 || l.data[t] != 0 {
                continue;
            }
            // t에서 시작하는 너비 우선 탐색으로 걸음 수별 출발점을 찾는다.
            let mut dist = vec![u32::MAX; w * h];
            dist[t] = 0;
            let mut queue = std::collections::VecDeque::from([t]);
            let mut best: Option<(u32, u32)> = None;
            while let Some(p) = queue.pop_front() {
                if l.data[p] != 0 {
                    let cand = (dist[p], l.data[p]);
                    if best.is_none_or(|b| cand < b) {
                        best = Some(cand);
                    }
                    continue; // 출발점 너머로는 가지 않는다(더 먼 출발점은 볼 필요가 없다).
                }
                let (x, y) = (p % w, p / w);
                let mut nb = Vec::new();
                if y > 0 {
                    nb.push(p - w);
                }
                if x > 0 {
                    nb.push(p - 1);
                }
                if x + 1 < w {
                    nb.push(p + 1);
                }
                if y + 1 < h {
                    nb.push(p + w);
                }
                for q in nb {
                    if d.data[q] != 0 && dist[q] == u32::MAX {
                        dist[q] = dist[p] + 1;
                        queue.push_back(q);
                    }
                }
            }
            out[t] = best.map_or(0, |b| b.1);
        }
        out
    }

    #[test]
    fn matches_definition_on_random_maps() {
        let mut rng = Rng::new(0x5EED_0008);
        for round in 0..60 {
            let (w, h) = (2 + rng.below(12) as usize, 2 + rng.below(10) as usize);
            let dom: Vec<u8> = (0..w * h).map(|_| u8::from(rng.below(10) < 8)).collect();
            let lab: Vec<u32> = (0..w * h)
                .map(|_| {
                    if rng.below(10) < 2 {
                        1 + rng.below(6)
                    } else {
                        0
                    }
                })
                .collect();
            let l = Image { w, h, data: lab };
            let d = Image { w, h, data: dom };
            let got = fill_unlabeled(&l, &d).unwrap();
            assert_eq!(got.labels.data, brute(&l, &d), "round {round}");
        }
    }

    #[test]
    fn nothing_to_do_cases() {
        let l = Labels::filled(3, 2, 5);
        let out = fill_unlabeled(&l, &Mask::filled(3, 2, 1)).unwrap();
        assert_eq!(out.labels, l);
        assert_eq!((out.filled, out.unreached), (0, 0));
        let l = Labels::new(3, 2);
        let out = fill_unlabeled(&l, &Mask::filled(3, 2, 1)).unwrap();
        assert_eq!(out.labels, l);
        assert_eq!((out.filled, out.unreached), (0, 6));
        assert!(fill_unlabeled(&l, &Mask::filled(2, 3, 1)).is_err());
    }
}
