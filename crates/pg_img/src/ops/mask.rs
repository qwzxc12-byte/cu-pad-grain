//! 마스크 연산: 논리 연산, 정사각형 침식·팽창, 감싸는 상자, 선으로 나누기, 가장 큰 덩어리.

use super::{OpError, Rect, alloc, check, check_pair};
use crate::Mask;
use crate::geom::LineY;
use crate::util::centers_below;

/// 침식할 때 영상 밖을 무엇으로 볼지.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Outside {
    /// 영상 밖은 0(마스크 밖)이다. 영상 테두리에 닿은 마스크도 테두리 쪽에서 깎인다.
    Zero,
    /// 영상 밖은 1(마스크 안)이다. 영상 테두리는 마스크의 경계로 치지 않아, 테두리 쪽에서는 깎이지 않는다.
    One,
}

/// 두 마스크의 교집합(둘 다 0이 아닌 화소만 1).
pub fn mask_and(a: &Mask, b: &Mask) -> Result<Mask, OpError> {
    check_pair(a, b)?;
    let mut out = alloc(a.w, a.h, 0u8)?;
    for ((o, &p), &q) in out.data.iter_mut().zip(&a.data).zip(&b.data) {
        *o = u8::from(p != 0 && q != 0);
    }
    Ok(out)
}

/// 두 마스크의 합집합(하나라도 0이 아닌 화소는 1).
pub fn mask_or(a: &Mask, b: &Mask) -> Result<Mask, OpError> {
    check_pair(a, b)?;
    let mut out = alloc(a.w, a.h, 0u8)?;
    for ((o, &p), &q) in out.data.iter_mut().zip(&a.data).zip(&b.data) {
        *o = u8::from(p != 0 || q != 0);
    }
    Ok(out)
}

/// 마스크를 뒤집는다(0은 1로, 0이 아닌 값은 0으로).
pub fn mask_not(a: &Mask) -> Result<Mask, OpError> {
    check(a)?;
    let mut out = alloc(a.w, a.h, 0u8)?;
    for (o, &p) in out.data.iter_mut().zip(&a.data) {
        *o = u8::from(p == 0);
    }
    Ok(out)
}

/// 켜진(0이 아닌) 화소 수.
pub fn mask_count(a: &Mask) -> Result<u64, OpError> {
    check(a)?;
    Ok(a.data.iter().filter(|&&v| v != 0).count() as u64)
}

/// 켜진 화소를 모두 담는 가장 작은 직사각형. 켜진 화소가 없으면 `None`.
pub fn mask_bbox(a: &Mask) -> Result<Option<Rect>, OpError> {
    check(a)?;
    let (mut x0, mut x1) = (usize::MAX, 0usize);
    let (mut y0, mut y1) = (usize::MAX, 0usize);
    for (y, row) in a.data.chunks_exact(a.w).enumerate() {
        let Some(first) = row.iter().position(|&v| v != 0) else {
            continue;
        };
        let last = row.iter().rposition(|&v| v != 0).unwrap_or(first);
        x0 = x0.min(first);
        x1 = x1.max(last);
        y0 = y0.min(y);
        y1 = y;
    }
    if y0 == usize::MAX {
        return Ok(None);
    }
    Ok(Some(Rect {
        x: x0,
        y: y0,
        w: x1 - x0 + 1,
        h: y1 - y0 + 1,
    }))
}

/// 한 줄(길이 `len`)에서 창 `[i-r, i+r]` 안의 켜진 화소 수로 침식·팽창 결과를 정한다.
#[derive(Clone, Copy)]
enum Rule {
    /// 창이 줄 안에 통째로 들어가고 모두 켜져 있어야 1.
    ErodeZero,
    /// 창에서 줄 안에 있는 화소가 모두 켜져 있으면 1.
    ErodeOne,
    /// 창 안에 켜진 화소가 하나라도 있으면 1.
    Dilate,
}

impl Rule {
    /// 자리 `i`, 반지름 `r`, 줄 길이 `len`, 창 안(줄 안쪽 부분)의 켜진 화소 수 `ones`.
    #[inline]
    fn decide(self, i: usize, r: usize, len: usize, ones: usize) -> bool {
        let lo = i.saturating_sub(r);
        let hi = i.saturating_add(r).min(len - 1);
        match self {
            Rule::Dilate => ones > 0,
            Rule::ErodeOne => ones == hi - lo + 1,
            Rule::ErodeZero => {
                i >= r && i.checked_add(r).is_some_and(|e| e < len) && ones == hi - lo + 1
            }
        }
    }
}

/// 정사각형 `(2r+1) x (2r+1)` 창의 침식·팽창. 가로로 한 번, 세로로 한 번 나눠서 한다.
fn morph(a: &Mask, r: usize, rule: Rule) -> Result<Mask, OpError> {
    check(a)?;
    let (w, h) = (a.w, a.h);
    let mut out = alloc(w, h, 0u8)?;
    if r == 0 {
        for (o, &v) in out.data.iter_mut().zip(&a.data) {
            *o = u8::from(v != 0);
        }
        return Ok(out);
    }
    // 가로: 행마다 누적 개수로 창 안의 켜진 화소 수를 구한다.
    let mut tmp = alloc(w, h, 0u8)?;
    let mut prefix: Vec<usize> = vec![0; w + 1];
    for (src, dst) in a.data.chunks_exact(w).zip(tmp.data.chunks_exact_mut(w)) {
        for (x, &v) in src.iter().enumerate() {
            prefix[x + 1] = prefix[x] + usize::from(v != 0);
        }
        for (x, d) in dst.iter_mut().enumerate() {
            let lo = x.saturating_sub(r);
            let hi = x.saturating_add(r).min(w - 1);
            *d = u8::from(rule.decide(x, r, w, prefix[hi + 1] - prefix[lo]));
        }
    }
    // 세로: 열마다 창 안의 켜진 화소 수를 들고 다니며 한 행씩 내려간다.
    let mut ones: Vec<usize> = vec![0; w];
    for row in tmp.data.chunks_exact(w).take(r.saturating_add(1).min(h)) {
        for (c, &v) in ones.iter_mut().zip(row) {
            *c += usize::from(v);
        }
    }
    for y in 0..h {
        for (x, o) in out.data[y * w..(y + 1) * w].iter_mut().enumerate() {
            *o = u8::from(rule.decide(y, r, h, ones[x]));
        }
        // 다음 행의 창으로 옮긴다: 아래에서 한 행이 들어오고 위에서 한 행이 나간다.
        if let Some(enter) = y
            .checked_add(r)
            .and_then(|v| v.checked_add(1))
            .filter(|&v| v < h)
        {
            for (c, &v) in ones.iter_mut().zip(&tmp.data[enter * w..(enter + 1) * w]) {
                *c += usize::from(v);
            }
        }
        if y >= r {
            let leave = y - r;
            for (c, &v) in ones.iter_mut().zip(&tmp.data[leave * w..(leave + 1) * w]) {
                *c -= usize::from(v);
            }
        }
    }
    Ok(out)
}

/// 정사각형 창(반지름 `r`, 한 변 `2r+1`)으로 **침식**한다.
///
/// 결과 화소는 그 화소를 가운데 둔 창 안의 화소가 모두 켜져 있을 때만 1이다. 영상 밖으로 나간 창 부분을
/// 어떻게 볼지는 `outside`로 정한다([`Outside::Zero`]면 꺼진 것으로 봐서 영상 테두리에서 `r`화소 안쪽까지는
/// 항상 0, [`Outside::One`]이면 켜진 것으로 본다). `r == 0`이면 마스크를 0/1로 정리해 그대로 돌려준다.
/// `r`이 영상보다 커도 된다.
pub fn mask_erode(a: &Mask, r: usize, outside: Outside) -> Result<Mask, OpError> {
    morph(
        a,
        r,
        match outside {
            Outside::Zero => Rule::ErodeZero,
            Outside::One => Rule::ErodeOne,
        },
    )
}

/// 정사각형 창(반지름 `r`, 한 변 `2r+1`)으로 **팽창**한다.
///
/// 결과 화소는 그 화소를 가운데 둔 창 안에 켜진 화소가 하나라도 있으면 1이다. 영상 밖은 꺼진 것으로 본다.
/// `r == 0`이면 마스크를 0/1로 정리해 그대로 돌려준다. `r`이 영상보다 커도 된다.
pub fn mask_dilate(a: &Mask, r: usize) -> Result<Mask, OpError> {
    morph(a, r, Rule::Dilate)
}

/// 마스크를 선 하나로 위·아래 둘로 나눈다. `(선 위쪽 마스크, 선 아래쪽 마스크)`를 돌려준다.
///
/// 켜진 화소마다 **화소 중심**이 선보다 위(`y`가 작은 쪽)면 위쪽 마스크에, 아니면(선 위에 정확히 놓인
/// 중심 포함) 아래쪽 마스크에 넣는다. 두 마스크는 겹치지 않고 합치면 원래 마스크(0/1로 정리한 것)가 된다.
///
/// 다각형을 [`crate::geom::Polygon::split_by_line`]으로 가른 뒤 조각을 칠한 것과 같은 결과가 나온다.
/// 다른 곳은 화소 중심이 선 위에 **정확히** 놓인 화소뿐이다: 여기서는 늘 아래쪽에 넣지만, 조각을 칠할 때는
/// 다각형의 경계 규칙을 따르므로 오른쪽 아래로 내려가는 선(`slope > 0`)에서는 위 조각에 들어간다
/// (가로선과 `slope < 0`인 선에서는 여기와 같이 아래 조각에 들어간다).
///
/// 오류: 선의 계수가 유한하지 않으면 [`OpError::BadParam`].
pub fn split_mask_by_line(a: &Mask, line: &LineY) -> Result<(Mask, Mask), OpError> {
    check(a)?;
    if !line.is_finite() {
        return Err(OpError::BadParam("선의 계수가 유한한 수가 아닙니다"));
    }
    let (w, h) = (a.w, a.h);
    let mut above = alloc(w, h, 0u8)?;
    let mut below = alloc(w, h, 0u8)?;
    // 열마다 "중심이 선보다 위인 행의 수"를 구해 두면 그 위쪽 행은 위, 나머지는 아래다.
    let cut: Vec<usize> = (0..w)
        .map(|x| centers_below(line.y_at(x as f64 + 0.5), h))
        .collect();
    for y in 0..h {
        for x in 0..w {
            if a.data[y * w + x] != 0 {
                if y < cut[x] {
                    above.data[y * w + x] = 1;
                } else {
                    below.data[y * w + x] = 1;
                }
            }
        }
    }
    Ok((above, below))
}

/// 한 행에서 이어진 켜진 화소 묶음.
#[derive(Clone, Copy)]
pub(super) struct MaskRun {
    pub(super) y: usize,
    pub(super) x0: usize,
    /// 마지막 화소 다음 열.
    pub(super) x1: usize,
}

/// 마스크에서 **가장 큰 덩어리**(4방향으로 이어진 켜진 화소의 묶음)의 화소 묶음 목록을 찾는다.
/// 켜진 화소가 없으면 빈 목록. 묶음은 행, 열 순서로 정렬돼 있다.
pub(super) fn largest_component_runs(a: &Mask) -> Vec<MaskRun> {
    let (w, h) = (a.w, a.h);
    // 1. 행마다 묶음을 만든다.
    let mut runs: Vec<MaskRun> = Vec::new();
    let mut row_start: Vec<usize> = Vec::with_capacity(h + 1);
    for (y, row) in a.data.chunks_exact(w).enumerate() {
        row_start.push(runs.len());
        let mut x = 0;
        while x < w {
            if row[x] == 0 {
                x += 1;
                continue;
            }
            let x0 = x;
            while x < w && row[x] != 0 {
                x += 1;
            }
            runs.push(MaskRun { y, x0, x1: x });
        }
    }
    row_start.push(runs.len());
    if runs.is_empty() {
        return runs;
    }
    // 2. 위아래 행에서 열 범위가 겹치는 묶음을 한 덩어리로 묶는다(union-find).
    let mut parent: Vec<usize> = (0..runs.len()).collect();
    fn find(parent: &mut [usize], mut i: usize) -> usize {
        while parent[i] != i {
            parent[i] = parent[parent[i]];
            i = parent[i];
        }
        i
    }
    for y in 1..h {
        let (mut p, p_end) = (row_start[y - 1], row_start[y]);
        let (mut q, q_end) = (row_start[y], row_start[y + 1]);
        while p < p_end && q < q_end {
            let (up, down) = (runs[p], runs[q]);
            if up.x0 < down.x1 && down.x0 < up.x1 {
                let (ra, rb) = (find(&mut parent, p), find(&mut parent, q));
                if ra != rb {
                    // 번호가 작은 쪽(먼저 나온 묶음)을 대표로 삼아 결과가 훑는 순서에만 달리게 한다.
                    let (lo, hi) = if ra < rb { (ra, rb) } else { (rb, ra) };
                    parent[hi] = lo;
                }
            }
            if up.x1 <= down.x1 {
                p += 1;
            } else {
                q += 1;
            }
        }
    }
    // 3. 덩어리마다 화소 수를 세어 가장 큰 것을 고른다. 같으면 맨 위·맨 왼쪽 화소가 먼저 나오는 덩어리.
    let mut size: Vec<u64> = vec![0; runs.len()];
    for (i, run) in runs.iter().enumerate() {
        let root = find(&mut parent, i);
        size[root] += (run.x1 - run.x0) as u64;
    }
    let mut best = 0usize;
    for i in 0..runs.len() {
        // 대표는 덩어리에서 번호가 가장 작은 묶음이므로, 번호 순으로 보면 먼저 나오는 덩어리가 먼저 보인다.
        if parent[i] == i && size[i] > size[best] {
            best = i;
        }
    }
    let best = find(&mut parent, best);
    let mut out: Vec<MaskRun> = Vec::new();
    for (i, run) in runs.iter().enumerate() {
        if find(&mut parent, i) == best {
            out.push(*run);
        }
    }
    out
}

/// 마스크에서 가장 큰 덩어리만 남긴 마스크를 돌려준다. 켜진 화소가 없으면 `None`.
///
/// 덩어리는 **4방향**(위·아래·왼쪽·오른쪽)으로 이어진 켜진 화소의 묶음이다. 대각으로만 닿은 화소는 다른
/// 덩어리로 친다. 화소 수가 같은 덩어리가 여럿이면 행 우선 순서로 첫 화소가 먼저 나오는(맨 위, 그다음
/// 맨 왼쪽) 덩어리를 고른다.
pub fn largest_component(a: &Mask) -> Result<Option<Mask>, OpError> {
    check(a)?;
    let runs = largest_component_runs(a);
    if runs.is_empty() {
        return Ok(None);
    }
    let mut out = alloc(a.w, a.h, 0u8)?;
    for r in &runs {
        out.data[r.y * a.w + r.x0..r.y * a.w + r.x1].fill(1);
    }
    Ok(Some(out))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Image;

    /// 그림 문자열('#'는 1, 그 밖은 0)로 마스크를 만든다.
    fn mask(rows: &[&str]) -> Mask {
        let w = rows[0].len();
        let data: Vec<u8> = rows
            .iter()
            .flat_map(|r| r.bytes().map(|b| u8::from(b == b'#')))
            .collect();
        Mask::from_vec(w, rows.len(), data).unwrap()
    }

    /// 정의 그대로 계산한 침식·팽창.
    fn brute(a: &Mask, r: usize, rule: Rule) -> Mask {
        let (w, h) = (a.w as i64, a.h as i64);
        let r = r.min(1 << 20) as i64;
        let mut out: Mask = Image::new(a.w, a.h);
        for y in 0..h {
            for x in 0..w {
                let (mut all, mut any) = (true, false);
                for yy in y - r..=y + r {
                    for xx in x - r..=x + r {
                        let inside = xx >= 0 && yy >= 0 && xx < w && yy < h;
                        let on = if inside {
                            a.get(xx as usize, yy as usize) != 0
                        } else {
                            matches!(rule, Rule::ErodeOne)
                        };
                        all &= on;
                        any |= on && inside;
                    }
                }
                let v = match rule {
                    Rule::Dilate => any,
                    _ => all,
                };
                out.set(x as usize, y as usize, u8::from(v));
            }
        }
        out
    }

    #[test]
    fn logic_ops() {
        let a = Mask::from_vec(4, 1, vec![0, 0, 1, 9]).unwrap();
        let b = Mask::from_vec(4, 1, vec![0, 1, 0, 1]).unwrap();
        assert_eq!(mask_and(&a, &b).unwrap().data, vec![0, 0, 0, 1]);
        assert_eq!(mask_or(&a, &b).unwrap().data, vec![0, 1, 1, 1]);
        assert_eq!(mask_not(&a).unwrap().data, vec![1, 1, 0, 0]);
        assert_eq!(mask_count(&a), Ok(2));
        let c: Mask = Image::new(1, 4);
        assert_eq!(
            mask_and(&a, &c),
            Err(OpError::SizeMismatch {
                a: (4, 1),
                b: (1, 4)
            })
        );
        assert_eq!(
            mask_or(&a, &c),
            Err(OpError::SizeMismatch {
                a: (4, 1),
                b: (1, 4)
            })
        );
        let e: Mask = Image::new(0, 0);
        assert_eq!(mask_not(&e), Err(OpError::Empty));
        assert_eq!(mask_count(&e), Err(OpError::Empty));
    }

    #[test]
    fn bbox() {
        let m = mask(&[".....", "..#..", ".##..", "....#", "....."]);
        assert_eq!(mask_bbox(&m), Ok(Some(Rect::new(1, 1, 4, 3))));
        assert_eq!(mask_bbox(&mask(&["...", "..."])), Ok(None));
        assert_eq!(mask_bbox(&mask(&["#"])), Ok(Some(Rect::new(0, 0, 1, 1))));
        assert_eq!(mask_bbox(&mask(&["..#"])), Ok(Some(Rect::new(2, 0, 1, 1))));
    }

    #[test]
    fn erode_and_dilate_by_hand() {
        let m = mask(&[".......", ".#####.", ".#####.", ".#####.", "......."]);
        let e = mask_erode(&m, 1, Outside::Zero).unwrap();
        assert_eq!(
            e,
            mask(&[".......", ".......", "..###..", ".......", ".......",])
        );
        let d = mask_dilate(
            &mask(&[".......", ".......", "...#...", ".......", "......."]),
            1,
        )
        .unwrap();
        assert_eq!(
            d,
            mask(&[".......", "..###..", "..###..", "..###..", ".......",])
        );
        // 영상 테두리에 닿은 마스크: 밖을 0으로 보면 테두리 쪽에서도 깎이고, 1로 보면 깎이지 않는다.
        let full = mask(&["####", "####", "####"]);
        assert_eq!(
            mask_erode(&full, 1, Outside::Zero).unwrap(),
            mask(&["....", ".##.", "...."])
        );
        assert_eq!(mask_erode(&full, 1, Outside::One).unwrap(), full);
        let corner = mask(&["###.", "###.", "...."]);
        assert_eq!(
            mask_erode(&corner, 1, Outside::One).unwrap(),
            mask(&["##..", "....", "...."])
        );
        assert_eq!(
            mask_erode(&corner, 1, Outside::Zero).unwrap(),
            mask(&["....", "....", "...."])
        );
        // 반지름 0은 0/1로 정리만 한다.
        let raw = Mask::from_vec(3, 1, vec![0, 5, 1]).unwrap();
        assert_eq!(
            mask_erode(&raw, 0, Outside::Zero).unwrap().data,
            vec![0, 1, 1]
        );
        assert_eq!(mask_dilate(&raw, 0).unwrap().data, vec![0, 1, 1]);
        // 영상보다 큰 반지름
        assert_eq!(
            mask_dilate(&corner, 100).unwrap(),
            mask(&["####", "####", "####"])
        );
        assert_eq!(
            mask_dilate(&corner, usize::MAX).unwrap(),
            mask(&["####", "####", "####"])
        );
        assert_eq!(
            mask_erode(&full, 100, Outside::Zero).unwrap(),
            mask(&["....", "....", "...."])
        );
        assert_eq!(mask_erode(&full, usize::MAX, Outside::One).unwrap(), full);
        assert_eq!(
            mask_erode(&corner, usize::MAX, Outside::One).unwrap(),
            mask(&["....", "....", "...."])
        );
        let e: Mask = Image::new(0, 3);
        assert_eq!(mask_erode(&e, 1, Outside::Zero), Err(OpError::Empty));
        assert_eq!(mask_dilate(&e, 1), Err(OpError::Empty));
    }

    #[test]
    fn erode_and_dilate_match_brute_force() {
        let mut state = 0x1234_5678_9ABC_DEF1u64;
        let mut next = || {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            state
        };
        for &(w, h, density) in &[
            (1usize, 1usize, 50u64),
            (1, 9, 70),
            (9, 1, 70),
            (17, 13, 85),
            (24, 31, 95),
            (8, 8, 100),
        ] {
            let data: Vec<u8> = (0..w * h)
                .map(|_| u8::from(next() % 100 < density))
                .collect();
            let m = Mask::from_vec(w, h, data).unwrap();
            for r in [0usize, 1, 2, 3, 5, 40] {
                assert_eq!(
                    mask_erode(&m, r, Outside::Zero).unwrap(),
                    brute(&m, r, Rule::ErodeZero),
                    "침식0 {w}x{h} r={r}"
                );
                assert_eq!(
                    mask_erode(&m, r, Outside::One).unwrap(),
                    brute(&m, r, Rule::ErodeOne),
                    "침식1 {w}x{h} r={r}"
                );
                assert_eq!(
                    mask_dilate(&m, r).unwrap(),
                    brute(&m, r, Rule::Dilate),
                    "팽창 {w}x{h} r={r}"
                );
            }
        }
    }

    #[test]
    fn erosion_and_dilation_are_dual() {
        // not(팽창(a)) == 침식(not(a), 밖은 1)
        let m = mask(&["#..#.", ".....", "..#..", "#....", "....#", "....."]);
        for r in 0..4 {
            let lhs = mask_not(&mask_dilate(&m, r).unwrap()).unwrap();
            let rhs = mask_erode(&mask_not(&m).unwrap(), r, Outside::One).unwrap();
            assert_eq!(lhs, rhs, "r={r}");
        }
    }

    #[test]
    fn split_by_horizontal_and_slanted_line() {
        let full = mask(&["####", "####", "####", "####"]);
        // y = 2: 중심 0.5, 1.5는 위, 2.5, 3.5는 아래
        let (up, down) = split_mask_by_line(&full, &LineY::horizontal(2.0)).unwrap();
        assert_eq!(up, mask(&["####", "####", "....", "...."]));
        assert_eq!(down, mask(&["....", "....", "####", "####"]));
        // y = 1.5: 중심이 선 위에 정확히 놓인 행 1은 아래쪽
        let (up, down) = split_mask_by_line(&full, &LineY::horizontal(1.5)).unwrap();
        assert_eq!(up, mask(&["####", "....", "....", "...."]));
        assert_eq!(down, mask(&["....", "####", "####", "####"]));
        // y = x: 중심 (x+0.5, y+0.5)에서 y < x 인 화소만 위
        let (up, down) = split_mask_by_line(&full, &LineY::new(0.0, 1.0)).unwrap();
        assert_eq!(up, mask(&[".###", "..##", "...#", "...."]));
        assert_eq!(down, mask(&["#...", "##..", "###.", "####"]));
        // 꺼진 화소는 어느 쪽에도 들어가지 않는다.
        let m = mask(&["#.#.", "....", ".#.#", "####"]);
        let (up, down) = split_mask_by_line(&m, &LineY::horizontal(2.0)).unwrap();
        assert_eq!(up, mask(&["#.#.", "....", "....", "...."]));
        assert_eq!(down, mask(&["....", "....", ".#.#", "####"]));
        assert_eq!(mask_or(&up, &down).unwrap(), m);
        // 선이 영상 밖
        let (up, down) = split_mask_by_line(&m, &LineY::horizontal(-5.0)).unwrap();
        assert_eq!((mask_count(&up), down), (Ok(0), m.clone()));
        let (up, down) = split_mask_by_line(&m, &LineY::horizontal(1e9)).unwrap();
        assert_eq!((up, mask_count(&down)), (m.clone(), Ok(0)));
        assert!(matches!(
            split_mask_by_line(&m, &LineY::new(f64::NAN, 0.0)),
            Err(OpError::BadParam(_))
        ));
    }

    #[test]
    fn largest_component_picks_biggest_and_breaks_ties_by_position() {
        let m = mask(&["##...#", "#....#", ".....#", ".##..#"]);
        // 오른쪽 세로 막대(4화소)가 가장 크다.
        assert_eq!(
            largest_component(&m).unwrap(),
            Some(mask(&[".....#", ".....#", ".....#", ".....#",]))
        );
        // 크기가 같으면 먼저 나오는(맨 위, 맨 왼쪽) 덩어리.
        let tie = mask(&["##..", "....", "..##"]);
        assert_eq!(
            largest_component(&tie).unwrap(),
            Some(mask(&["##..", "....", "...."]))
        );
        // 대각으로만 닿은 화소는 다른 덩어리다.
        let diag = mask(&["#..", ".##", "..."]);
        assert_eq!(
            largest_component(&diag).unwrap(),
            Some(mask(&["...", ".##", "..."]))
        );
        // U자: 위에서 따로 시작한 두 줄기가 맨 아래 행에서 합쳐져 하나가 된다.
        let u = mask(&["#.#", "#.#", "###"]);
        assert_eq!(largest_component(&u).unwrap(), Some(u.clone()));
        // 뒤집힌 U자: 맨 위 행에서 이어져 있다.
        let n = mask(&["###", "#.#", "#.#", "..."]);
        assert_eq!(largest_component(&n).unwrap(), Some(n.clone()));
        assert_eq!(largest_component(&mask(&["...", "..."])).unwrap(), None);
        let e: Mask = Image::new(3, 0);
        assert_eq!(largest_component(&e), Err(OpError::Empty));
    }
}
