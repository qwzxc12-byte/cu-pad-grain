//! 시험선 배치: 영역의 bbox 안에서 고정된 순서(2진 van der Corput 수열)로 화소 행·열을 고른다.

use pg_img::Mask;

/// 시험선 방향.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Dir {
    /// 가로선: 화소 행 하나. 위치(`pos`)는 행 번호 `y`이고, 선은 그 행의 가운데(`y + 0.5`)를 지난다.
    Horizontal,
    /// 세로선: 화소 열 하나. 위치(`pos`)는 열 번호 `x`이고, 선은 그 열의 가운데(`x + 0.5`)를 지난다.
    Vertical,
}

/// 시험선 하나.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct TestLine {
    /// 방향.
    pub dir: Dir,
    /// 위치: 가로선이면 행 번호 `y`, 세로선이면 열 번호 `x`.
    pub pos: usize,
    /// 고정된 순서에서 몇 번째로 뽑힌 선인지(0부터). 개수를 늘려도 앞의 선은 순서와 위치가 그대로다.
    pub order: usize,
}

/// 자동 분석에서 방향마다 긋는 시험선의 기본 개수.
pub const DEFAULT_LINES_PER_DIR: usize = 64;

/// 시험선을 놓지 않는 bbox 양 끝의 화소 수.
pub const LINE_MARGIN_PX: usize = 2;

/// 마스크가 0이 아닌 화소의 bbox(양 끝 포함).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct BBox {
    pub(crate) x0: usize,
    pub(crate) y0: usize,
    pub(crate) x1: usize,
    pub(crate) y1: usize,
}

/// 마스크가 0이 아닌 화소의 bbox. 그런 화소가 없거나 영상이 올바르지 않으면 `None`.
pub(crate) fn mask_bbox(mask: &Mask) -> Option<BBox> {
    if mask.w == 0 || mask.h == 0 || mask.w.checked_mul(mask.h) != Some(mask.data.len()) {
        return None;
    }
    let mut bbox: Option<BBox> = None;
    for (y, row) in mask.data.chunks_exact(mask.w).enumerate() {
        let Some(first) = row.iter().position(|&v| v != 0) else {
            continue;
        };
        let last = row.iter().rposition(|&v| v != 0).unwrap_or(first);
        bbox = Some(match bbox {
            None => BBox {
                x0: first,
                y0: y,
                x1: last,
                y1: y,
            },
            Some(b) => BBox {
                x0: b.x0.min(first),
                y0: b.y0,
                x1: b.x1.max(last),
                y1: y,
            },
        });
    }
    bbox
}

/// 2진 van der Corput 수열의 `j`번째 값 `v(j)`(1/2, 1/4, 3/4, 1/8, 5/8, 3/8, 7/8, ...)에 대해
/// `floor(v(j) * len)`을 정수 계산으로 돌려준다. `j`는 1 이상이어야 하고 결과는 항상 `len`보다 작다.
pub(crate) fn van_der_corput_floor(j: u64, len: u64) -> u64 {
    if j == 0 {
        return 0;
    }
    // v(j) = (j의 비트를 뒤집은 수) / 2^(j의 비트 수)
    let bits = 64 - j.leading_zeros();
    let reversed = j.reverse_bits() >> (64 - bits);
    ((u128::from(reversed) * u128::from(len)) >> bits) as u64
}

/// 영역 마스크에 그을 시험선을 고정된 순서로 `count`개까지 돌려준다.
///
/// - `region`: 영역 마스크(0이 아니면 영역 안).
/// - `dir`: 가로선이면 행을, 세로선이면 열을 고른다.
/// - `count`: 원하는 시험선 수. 자동 분석의 기본값은 [`DEFAULT_LINES_PER_DIR`].
///
/// 위치를 고르는 범위는 영역 bbox에서 양 끝 [`LINE_MARGIN_PX`]화소씩을 뺀 구간이다.
/// `j = 1, 2, 3, ...`에 대해 2진 van der Corput 값 `v(j)`로
/// `위치 = 범위 시작 + floor(v(j) * 범위 길이)`를 정하고, 이미 고른 위치는 건너뛴다.
/// 처음 `count`개가 결과이므로 `count`를 늘려도 앞의 선은 그대로다(`order`가 그 순서다).
/// 범위의 위치를 다 쓰면 거기서 끝나므로 결과는 `count`보다 적을 수 있다.
/// 영역이 비었거나 bbox가 너무 얇거나(범위 길이 0) 영상이 올바르지 않으면 빈 목록을 돌려준다.
pub fn test_lines(region: &Mask, dir: Dir, count: usize) -> Vec<TestLine> {
    let Some(bbox) = mask_bbox(region) else {
        return Vec::new();
    };
    let (lo, hi) = match dir {
        Dir::Horizontal => (bbox.y0, bbox.y1),
        Dir::Vertical => (bbox.x0, bbox.x1),
    };
    let span = hi - lo + 1;
    if span <= 2 * LINE_MARGIN_PX {
        return Vec::new();
    }
    let start = lo + LINE_MARGIN_PX;
    let len = span - 2 * LINE_MARGIN_PX;
    let want = count.min(len);
    let mut used = vec![false; len];
    let mut out = Vec::with_capacity(want);
    // 분모가 `len`보다 큰 2의 거듭제곱이 되는 단계까지 가면 모든 위치가 한 번씩 나오므로
    // `j`는 `2 * len`을 넘기 전에 끝난다.
    let mut j: u64 = 1;
    while out.len() < want {
        let p = van_der_corput_floor(j, len as u64) as usize;
        if let Some(slot) = used.get_mut(p)
            && !*slot
        {
            *slot = true;
            out.push(TestLine {
                dir,
                pos: start + p,
                order: out.len(),
            });
        }
        j = match j.checked_add(1) {
            Some(next) => next,
            None => break,
        };
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn van_der_corput_sequence_matches_definition() {
        // v(1..=7) = 1/2, 1/4, 3/4, 1/8, 5/8, 3/8, 7/8 -> len = 8이면 4, 2, 6, 1, 5, 3, 7
        let got: Vec<u64> = (1..=7).map(|j| van_der_corput_floor(j, 8)).collect();
        assert_eq!(got, vec![4, 2, 6, 1, 5, 3, 7]);
        // v(8) = 1/16 -> floor(8/16) = 0
        assert_eq!(van_der_corput_floor(8, 8), 0);
        // len이 2의 거듭제곱이 아닐 때: len = 5 -> floor(2.5)=2, floor(1.25)=1, floor(3.75)=3, floor(0.625)=0, floor(3.125)=3
        let got: Vec<u64> = (1..=5).map(|j| van_der_corput_floor(j, 5)).collect();
        assert_eq!(got, vec![2, 1, 3, 0, 3]);
        // 아주 큰 값에서도 넘치지 않고 len보다 작다.
        assert!(van_der_corput_floor(u64::MAX, u64::MAX) < u64::MAX);
        assert_eq!(van_der_corput_floor(0, 10), 0);
    }

    #[test]
    fn bbox_of_mask() {
        let mut m = Mask::new(7, 5);
        assert_eq!(mask_bbox(&m), None);
        m.set(2, 1, 1);
        m.set(5, 3, 1);
        m.set(1, 2, 1);
        assert_eq!(
            mask_bbox(&m),
            Some(BBox {
                x0: 1,
                y0: 1,
                x1: 5,
                y1: 3
            })
        );
        // 자료 길이가 맞지 않는 영상은 None.
        let broken = Mask {
            w: 3,
            h: 3,
            data: vec![1; 8],
        };
        assert_eq!(mask_bbox(&broken), None);
    }
}
