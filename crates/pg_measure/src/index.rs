//! grain 번호를 0부터 이어지는 색인으로 바꾸는 표(crate 안에서만 쓴다).
//!
//! 번호는 `u32` 전체 범위를 쓸 수 있으므로 "가장 큰 번호 + 1" 크기의 배열을 무턱대고 잡지 않는다.
//! 가장 큰 번호가 화소 수 이하일 때만 촘촘한 표를 쓰고(할당이 입력 크기에 비례),
//! 그보다 크면 정렬한 번호 목록에서 이분 탐색으로 찾는다. 두 길 모두 색인은 번호 오름차순이다.

/// 표에 없는 번호를 나타내는 값.
const ABSENT: u32 = u32::MAX;

/// 번호 -> 색인(번호 오름차순) 표.
pub(crate) struct LabelIndex {
    /// 들어 있는 번호(오름차순, 중복 없음). `uniq[색인] == 번호`.
    uniq: Vec<u32>,
    /// 촘촘한 표: `dense[번호] == 색인`(없으면 `ABSENT`). 번호가 너무 크면 비어 있다.
    dense: Vec<u32>,
}

impl LabelIndex {
    /// `inside(i)`가 참인 화소 `i`의 번호만 모아 표를 만든다.
    pub(crate) fn build(labels: &[u32], inside: impl Fn(usize) -> bool) -> LabelIndex {
        let mut max = 0u32;
        let mut any = false;
        for (i, &label) in labels.iter().enumerate() {
            if inside(i) {
                any = true;
                if label > max {
                    max = label;
                }
            }
        }
        if !any {
            return LabelIndex {
                uniq: Vec::new(),
                dense: Vec::new(),
            };
        }
        if u64::from(max) <= labels.len() as u64 {
            // 촘촘한 표: 크기는 화소 수 + 1 이하.
            let mut dense = vec![ABSENT; max as usize + 1];
            for (i, &label) in labels.iter().enumerate() {
                if inside(i) {
                    dense[label as usize] = 0;
                }
            }
            let mut uniq = Vec::new();
            for (label, slot) in dense.iter_mut().enumerate() {
                if *slot != ABSENT {
                    // 번호 종류는 가장 큰 번호 이하이므로 `u32`에 들어간다.
                    *slot = uniq.len() as u32;
                    uniq.push(label as u32);
                }
            }
            LabelIndex { uniq, dense }
        } else {
            // 번호가 화소 수보다 크다: 번호가 바뀌는 곳만 모아 정렬한다.
            let mut uniq = Vec::new();
            let mut prev: Option<u32> = None;
            for (i, &label) in labels.iter().enumerate() {
                if inside(i) && prev != Some(label) {
                    uniq.push(label);
                    prev = Some(label);
                }
            }
            uniq.sort_unstable();
            uniq.dedup();
            LabelIndex {
                uniq,
                dense: Vec::new(),
            }
        }
    }

    /// 들어 있는 번호의 수.
    pub(crate) fn len(&self) -> usize {
        self.uniq.len()
    }

    /// 색인에 해당하는 번호들(오름차순).
    pub(crate) fn labels(&self) -> &[u32] {
        &self.uniq
    }

    /// 번호의 색인. 표에 없는 번호면 `None`.
    #[inline]
    pub(crate) fn index_of(&self, label: u32) -> Option<usize> {
        if self.dense.is_empty() {
            self.uniq.binary_search(&label).ok()
        } else {
            match self.dense.get(label as usize) {
                Some(&slot) if slot != ABSENT => Some(slot as usize),
                _ => None,
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dense_and_sparse_paths_agree() {
        // 촘촘한 길: 가장 큰 번호(7)가 화소 수(8) 이하.
        let labels = [3u32, 3, 7, 1, 1, 0, 7, 5];
        let idx = LabelIndex::build(&labels, |i| labels[i] != 0);
        assert_eq!(idx.labels(), &[1, 3, 5, 7]);
        assert_eq!(idx.len(), 4);
        assert_eq!(idx.index_of(1), Some(0));
        assert_eq!(idx.index_of(7), Some(3));
        assert_eq!(idx.index_of(2), None);
        assert_eq!(idx.index_of(0), None);
        assert_eq!(idx.index_of(4_000_000_000), None);

        // 성긴 길: 가장 큰 번호가 화소 수보다 크다.
        let labels = [4_000_000_000u32, 9, 9, 4_000_000_000, 100, 0];
        let idx = LabelIndex::build(&labels, |i| labels[i] != 0);
        assert!(idx.dense.is_empty());
        assert_eq!(idx.labels(), &[9, 100, 4_000_000_000]);
        assert_eq!(idx.index_of(9), Some(0));
        assert_eq!(idx.index_of(100), Some(1));
        assert_eq!(idx.index_of(4_000_000_000), Some(2));
        assert_eq!(idx.index_of(10), None);
    }

    #[test]
    fn empty_selection_gives_empty_table() {
        let labels = [1u32, 2, 3];
        let idx = LabelIndex::build(&labels, |_| false);
        assert_eq!(idx.len(), 0);
        assert_eq!(idx.index_of(1), None);
    }
}
