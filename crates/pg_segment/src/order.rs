//! 안쪽 공용 부품: 테두리를 덧댄 격자와 "높이 순서".
//!
//! 씨앗 찾기와 watershed는 화소를 높이 순으로 다루고 이웃 화소를 아주 자주 살핀다. 그래서
//! - 영상 둘레에 빈 칸을 덧댄 격자([`Pad`])를 써서 이웃 색인이 영상 밖으로 나가는지 검사하지 않아도 되게 하고,
//! - 마스크 안 화소를 높이가 큰 것부터(같으면 래스터 순) 한 번만 정렬해 두 단계가 함께 쓴다([`HeightOrder`]).

use crate::common::Connectivity;

/// "수준 없음"(마스크 밖이거나 덧댄 칸).
pub(crate) const NO_LEVEL: u32 = u32::MAX;

/// 테두리를 덧댄 격자의 모양.
///
/// 행마다 오른쪽에 빈 칸 하나, 위아래에 빈 행 하나씩, 맨 앞에 빈 칸 하나를 둔다.
/// 화소 `(x, y)`의 자리는 `(y + 1) * stride + x + 1`이다. 이렇게 하면 어떤 화소의 8이웃 색인도
/// 배열 안에 있고, 영상 밖 이웃은 언제나 빈 칸에 떨어진다. 색인의 크기 순서는 래스터 순서와 같다.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Pad {
    pub w: usize,
    pub h: usize,
    pub stride: usize,
    pub size: usize,
}

impl Pad {
    /// `w`, `h`는 이미 검사된 값이어야 한다(1 이상, [`crate::MAX_SIDE`] 이하).
    pub(crate) fn new(w: usize, h: usize) -> Self {
        let stride = w + 1;
        Pad {
            w,
            h,
            stride,
            size: stride * (h + 2) + 2,
        }
    }

    #[inline]
    pub(crate) fn index(&self, x: usize, y: usize) -> usize {
        (y + 1) * self.stride + x + 1
    }

    /// 덧댄 격자의 색인을 `(x, y)`로 되돌린다. 화소 자리에만 쓴다.
    #[inline]
    pub(crate) fn xy(&self, p: usize) -> (usize, usize) {
        let q = p - 1;
        (q % self.stride, q / self.stride - 1)
    }

    /// 이웃 색인 차이. 순서는 [`Connectivity::offsets`]와 같다.
    pub(crate) fn offsets(&self, conn: Connectivity) -> Vec<isize> {
        let s = self.stride as isize;
        conn.offsets()
            .iter()
            .map(|&(dx, dy)| dy as isize * s + dx as isize)
            .collect()
    }

    /// 보통 배열(`w * h`)을 덧댄 배열로 옮긴다. 빈 칸은 `fill`로 채운다(시험용).
    #[cfg(test)]
    pub(crate) fn pad_from<T: Copy>(&self, src: &[T], fill: T) -> Vec<T> {
        let mut out = vec![fill; self.size];
        for y in 0..self.h {
            let p = self.index(0, y);
            out[p..p + self.w].copy_from_slice(&src[y * self.w..(y + 1) * self.w]);
        }
        out
    }

    /// 덧댄 배열을 보통 배열(`w * h`)로 되돌린다.
    pub(crate) fn unpad<T: Copy>(&self, src: &[T]) -> Vec<T> {
        let mut out = Vec::with_capacity(self.w * self.h);
        for y in 0..self.h {
            let p = self.index(0, y);
            out.extend_from_slice(&src[p..p + self.w]);
        }
        out
    }
}

/// 마스크 안 화소의 높이 순서.
pub(crate) struct HeightOrder {
    /// 마스크 안 화소의 덧댄 격자 색인. 높이가 큰 것부터, 같은 높이는 래스터 순.
    pub order: Vec<u32>,
    /// 덧댄 격자 화소별 수준. 가장 높은 값이 0이고 낮아질수록 1씩 커진다. 마스크 밖은 [`NO_LEVEL`].
    pub level: Vec<u32>,
    /// 수준별 높이.
    pub level_height: Vec<f32>,
    /// 수준 `l`의 화소는 `order[level_start[l]..level_start[l + 1]]`에 놓인다. 길이는 수준 수 + 1.
    pub level_start: Vec<u32>,
}

/// 정렬 방법. 둘은 같은 결과를 낸다(시험에서 서로 견준다).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Strategy {
    /// 키 범위가 좁을 때: 세기 정렬.
    Counting,
    /// 키 범위가 넓을 때: 기수 정렬.
    Radix,
}

/// `f32`를 크기 순서가 같은 `u32` 키로 바꾼다(NaN은 없다고 본다). `-0.0`은 `+0.0`과 같은 키다.
#[inline]
pub(crate) fn f32_key(v: f32) -> u32 {
    let v = if v == 0.0 { 0.0 } else { v };
    let b = v.to_bits();
    if b & 0x8000_0000 != 0 {
        !b
    } else {
        b | 0x8000_0000
    }
}

/// [`f32_key`]의 역.
#[inline]
pub(crate) fn key_f32(k: u32) -> f32 {
    let b = if k & 0x8000_0000 != 0 {
        k & 0x7FFF_FFFF
    } else {
        !k
    };
    f32::from_bits(b)
}

impl HeightOrder {
    /// `f32` 높이(유한한 값이어야 한다)로 순서를 만든다. `height`와 `mask`는 보통 배열(`w * h`)이다.
    pub(crate) fn from_f32(height: &[f32], mask: &[u8], pad: &Pad) -> Self {
        let keys: Vec<u32> = height.iter().map(|&v| f32_key(v)).collect();
        Self::from_keys(&keys, mask, pad, key_f32, None)
    }

    /// 정수 키(클수록 높다)로 순서를 만든다. `key_to_height`는 키를 높이로 바꾼다.
    /// `force`로 정렬 방법을 고정할 수 있다(시험용). `None`이면 키 범위를 보고 고른다.
    pub(crate) fn from_keys(
        keys: &[u32],
        mask: &[u8],
        pad: &Pad,
        key_to_height: impl Fn(u32) -> f32,
        force: Option<Strategy>,
    ) -> Self {
        let (w, h) = (pad.w, pad.h);
        let mut count = 0usize;
        let (mut min_key, mut max_key) = (u32::MAX, 0u32);
        for i in 0..w * h {
            if mask[i] != 0 {
                count += 1;
                min_key = min_key.min(keys[i]);
                max_key = max_key.max(keys[i]);
            }
        }
        let mut level = vec![NO_LEVEL; pad.size];
        if count == 0 {
            return HeightOrder {
                order: Vec::new(),
                level,
                level_height: Vec::new(),
                level_start: vec![0],
            };
        }
        let range = (max_key - min_key) as u64;
        let strategy = force.unwrap_or(if range <= 2 * count as u64 + 65_536 {
            Strategy::Counting
        } else {
            Strategy::Radix
        });
        let mut order = vec![0u32; count];
        let mut level_height = Vec::new();
        let mut level_start: Vec<u32> = Vec::new();
        match strategy {
            Strategy::Counting => {
                // 통 b는 키 max_key - b를 담는다(높은 키가 앞).
                let nb = range as usize + 1;
                let mut start = vec![0u32; nb + 1];
                for i in 0..w * h {
                    if mask[i] != 0 {
                        start[(max_key - keys[i]) as usize + 1] += 1;
                    }
                }
                let mut level_of = vec![0u32; nb];
                for b in 0..nb {
                    if start[b + 1] > 0 {
                        level_of[b] = level_height.len() as u32;
                        level_height.push(key_to_height(max_key - b as u32));
                    }
                }
                for b in 0..nb {
                    if start[b + 1] > 0 {
                        level_start.push(start[b]);
                    }
                    start[b + 1] += start[b];
                }
                for y in 0..h {
                    let base = pad.index(0, y);
                    for x in 0..w {
                        let i = y * w + x;
                        if mask[i] != 0 {
                            let b = (max_key - keys[i]) as usize;
                            order[start[b] as usize] = (base + x) as u32;
                            start[b] += 1;
                            level[base + x] = level_of[b];
                        }
                    }
                }
            }
            Strategy::Radix => {
                // 위 32비트에 뒤집은 키(작을수록 높다), 아래 32비트에 색인을 담아 위 32비트로만 안정 정렬한다.
                let mut items: Vec<u64> = Vec::with_capacity(count);
                for y in 0..h {
                    let base = pad.index(0, y);
                    for x in 0..w {
                        let i = y * w + x;
                        if mask[i] != 0 {
                            items.push(((!keys[i]) as u64) << 32 | (base + x) as u64);
                        }
                    }
                }
                let items = radix_sort_high32(items);
                let mut prev_key = 0u32;
                for (n, &it) in items.iter().enumerate() {
                    let key = !((it >> 32) as u32);
                    let p = (it & 0xFFFF_FFFF) as u32;
                    if n == 0 || key != prev_key {
                        level_height.push(key_to_height(key));
                        level_start.push(n as u32);
                        prev_key = key;
                    }
                    order[n] = p;
                    level[p as usize] = level_height.len() as u32 - 1;
                }
            }
        }
        level_start.push(count as u32);
        HeightOrder {
            order,
            level,
            level_height,
            level_start,
        }
    }
}

/// `u64` 배열을 위 32비트 기준 오름차순으로 안정 정렬한다(11·11·10비트 세 번).
fn radix_sort_high32(mut a: Vec<u64>) -> Vec<u64> {
    let n = a.len();
    let mut b = vec![0u64; n];
    let mut shift = 32u32;
    for bits in [11u32, 11, 10] {
        let buckets = 1usize << bits;
        let digit_mask = (buckets - 1) as u64;
        let mut start = vec![0usize; buckets + 1];
        for &v in &a {
            start[((v >> shift) & digit_mask) as usize + 1] += 1;
        }
        // 모두 한 통에 들어가면 이 자리로는 순서가 바뀌지 않는다.
        if start.contains(&n) {
            shift += bits;
            continue;
        }
        for k in 0..buckets {
            start[k + 1] += start[k];
        }
        for &v in &a {
            let d = ((v >> shift) & digit_mask) as usize;
            b[start[d]] = v;
            start[d] += 1;
        }
        std::mem::swap(&mut a, &mut b);
        shift += bits;
    }
    a
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testutil::Rng;

    #[test]
    fn pad_layout_keeps_neighbors_inside() {
        let pad = Pad::new(3, 2);
        assert_eq!(pad.stride, 4);
        assert_eq!(pad.size, 18);
        let src: Vec<u8> = (1..=6).collect();
        let padded = pad.pad_from(&src, 0);
        assert_eq!(pad.unpad(&padded), src);
        for y in 0..2 {
            for x in 0..3 {
                let p = pad.index(x, y);
                assert_eq!(pad.xy(p), (x, y));
                assert_eq!(padded[p], src[y * 3 + x]);
                let offs = pad.offsets(Connectivity::Eight);
                for (&o, &(dx, dy)) in offs.iter().zip(Connectivity::Eight.offsets()) {
                    let q = p as isize + o;
                    assert!(q >= 0 && (q as usize) < pad.size);
                    let (nx, ny) = (x as i32 + dx, y as i32 + dy);
                    let inside = nx >= 0 && ny >= 0 && nx < 3 && ny < 2;
                    if inside {
                        assert_eq!(padded[q as usize], src[ny as usize * 3 + nx as usize]);
                    } else {
                        assert_eq!(padded[q as usize], 0, "영상 밖 이웃은 빈 칸이어야 한다");
                    }
                }
            }
        }
    }

    #[test]
    fn f32_keys_preserve_order() {
        let vals = [-3.5f32, -1.0, -0.0, 0.0, 1e-20, 0.5, 1.0, 2.0, 1e30];
        for pair in vals.windows(2) {
            let (a, b) = (f32_key(pair[0]), f32_key(pair[1]));
            if pair[0] == pair[1] {
                assert_eq!(a, b);
            } else {
                assert!(a < b, "{} < {}", pair[0], pair[1]);
            }
        }
        for &v in &vals {
            assert_eq!(key_f32(f32_key(v)), v);
        }
    }

    #[test]
    fn order_is_descending_with_raster_ties() {
        let pad = Pad::new(4, 2);
        let height = [1.0f32, 3.0, 3.0, 0.5, 2.0, 3.0, 9.0, 1.0];
        let mask = [1u8, 1, 1, 1, 1, 1, 0, 1];
        let ho = HeightOrder::from_f32(&height, &mask, &pad);
        let xy: Vec<(usize, usize)> = ho.order.iter().map(|&p| pad.xy(p as usize)).collect();
        assert_eq!(
            xy,
            vec![(1, 0), (2, 0), (1, 1), (0, 1), (0, 0), (3, 1), (3, 0)]
        );
        assert_eq!(ho.level_height, vec![3.0, 2.0, 1.0, 0.5]);
        assert_eq!(ho.level_start, vec![0, 3, 4, 6, 7]);
        assert_eq!(ho.level[pad.index(1, 0)], 0);
        assert_eq!(ho.level[pad.index(0, 1)], 1);
        assert_eq!(ho.level[pad.index(3, 1)], 2);
        assert_eq!(ho.level[pad.index(3, 0)], 3);
        assert_eq!(ho.level[pad.index(2, 1)], NO_LEVEL);
    }

    #[test]
    fn counting_and_radix_agree() {
        let mut rng = Rng::new(0x5EED_0003);
        let (w, h) = (37usize, 23usize);
        let pad = Pad::new(w, h);
        for &span in &[1u32, 7, 300, 70_000, u32::MAX] {
            let keys: Vec<u32> = (0..w * h)
                .map(|_| {
                    if span == u32::MAX {
                        rng.next_u64() as u32
                    } else {
                        rng.below(span)
                    }
                })
                .collect();
            let mask: Vec<u8> = (0..w * h).map(|_| u8::from(rng.below(10) < 8)).collect();
            let to_h = |k: u32| k as f32;
            let b = HeightOrder::from_keys(&keys, &mask, &pad, to_h, Some(Strategy::Radix));
            // 기준: 표준 라이브러리의 안정 정렬(키 내림차순, 같은 키는 래스터 순).
            let mut naive: Vec<(u32, u32)> = Vec::new();
            for y in 0..h {
                for x in 0..w {
                    if mask[y * w + x] != 0 {
                        naive.push((keys[y * w + x], pad.index(x, y) as u32));
                    }
                }
            }
            naive.sort_by_key(|a| std::cmp::Reverse(a.0));
            let naive_order: Vec<u32> = naive.iter().map(|&(_, p)| p).collect();
            assert_eq!(b.order, naive_order, "span {span}");
            // 수준은 키가 바뀔 때마다 1씩 커진다.
            let mut lv = 0u32;
            for (n, &(k, p)) in naive.iter().enumerate() {
                if n > 0 && k != naive[n - 1].0 {
                    lv += 1;
                }
                assert_eq!(b.level[p as usize], lv);
                assert_eq!(b.level_height[lv as usize], k as f32);
                // 수준의 시작 자리부터 다음 수준의 시작 자리 앞까지가 그 수준의 화소다.
                let (lo, hi) = (
                    b.level_start[lv as usize] as usize,
                    b.level_start[lv as usize + 1] as usize,
                );
                assert!(lo <= n && n < hi);
            }
            assert_eq!(b.level_start.len(), b.level_height.len() + 1);
            assert_eq!(*b.level_start.last().unwrap() as usize, naive.len());
            // 키 범위가 좁으면 세기 정렬도 같은 결과를 내야 한다(넓은 범위는 통이 너무 많아 쓰지 않는다).
            if span <= 70_000 {
                let a = HeightOrder::from_keys(&keys, &mask, &pad, to_h, Some(Strategy::Counting));
                assert_eq!(a.order, b.order, "span {span}");
                assert_eq!(a.level, b.level);
                assert_eq!(a.level_height, b.level_height);
                assert_eq!(a.level_start, b.level_start);
            }
        }
    }

    #[test]
    fn strategy_is_chosen_by_key_range() {
        // 범위가 넓은 키를 줘도 통 배열이 화소 수에 비례하는 크기를 넘지 않아야 한다(기수 정렬로 간다).
        let pad = Pad::new(2, 1);
        let ho = HeightOrder::from_keys(&[0, u32::MAX], &[1, 1], &pad, |k| k as f32, None);
        assert_eq!(
            ho.order,
            vec![pad.index(1, 0) as u32, pad.index(0, 0) as u32]
        );
        assert_eq!(ho.level_height.len(), 2);
    }

    #[test]
    fn empty_mask_gives_empty_order() {
        let pad = Pad::new(3, 3);
        let ho = HeightOrder::from_f32(&[1.0; 9], &[0; 9], &pad);
        assert!(ho.order.is_empty());
        assert!(ho.level_height.is_empty());
        assert_eq!(ho.level_start, vec![0]);
        assert!(ho.level.iter().all(|&l| l == NO_LEVEL));
    }
}
