//! 떨어진 덩어리 나누기.

use super::*;

/// 영상 연산의 오류(메모리 부족 등)를 사유로 바꾼다.
pub(super) fn op<T>(r: Result<T, OpError>) -> Result<T, &'static str> {
    r.map_err(|_| NO_MEMORY)
}

/// Cu 후보 덩어리 하나의 크기.
#[derive(Clone, Copy)]
pub(super) struct Blob {
    /// 화소 수.
    pub(super) area: usize,
    /// grain 무늬가 있는(고른 곳으로 걸린 적이 없는) 화소 수.
    pub(super) textured: usize,
}

/// 후보 마스크에서 4방향으로 이어진 덩어리마다 번호(1부터)를 매기고 크기를 잰다.
/// 번호는 행 우선 순서로 먼저 나오는 덩어리부터 매기므로 결과가 늘 같다.
pub(super) fn label_blobs(cand: &Mask, bg: &[u8]) -> Option<(Vec<u32>, Vec<Blob>)> {
    let (w, h) = (cand.w, cand.h);
    let mut labels = try_vec(w * h, 0u32)?;
    let mut stack: Vec<u32> = Vec::new();
    let mut blobs: Vec<Blob> = Vec::new();
    for start in 0..w * h {
        if cand.data[start] == 0 || labels[start] != 0 {
            continue;
        }
        let id = blobs.len() as u32 + 1;
        let mut blob = Blob {
            area: 0,
            textured: 0,
        };
        labels[start] = id;
        stack.push(start as u32);
        while let Some(p) = stack.pop() {
            let p = p as usize;
            blob.area += 1;
            blob.textured += usize::from(bg[p] == 0);
            for q in around(p, w, h) {
                if cand.data[q] != 0 && labels[q] == 0 {
                    labels[q] = id;
                    stack.push(q as u32);
                }
            }
        }
        blobs.push(blob);
    }
    Some((labels, blobs))
}
