//! 배경만큼 어두운 grain이 빠진 자리를 잇는다.

use super::*;

/// 한 줄(`start`부터 `stride` 간격으로 `len`칸)에서 켜진 토막 사이의 끊긴 자리를 잇는다. 끊긴 길이가 양쪽 토막을
/// 더한 길이의 `max_gap`배 이하일 때만 잇는다(0.5면 그 줄의 3분의 1까지만 가려진 셈이다). 이었으면 `true`.
pub(super) fn bridge_line(
    on: &mut [u8],
    (start, stride, len): (usize, usize, usize),
    max_gap: f64,
) -> bool {
    let mut changed = false;
    // 앞 토막: (길이, 끝 다음 칸). 이으면 하나의 토막으로 이어 간다.
    let mut prev: Option<(usize, usize)> = None;
    let mut i = 0;
    while i < len {
        if on[start + i * stride] == 0 {
            i += 1;
            continue;
        }
        let a = i;
        while i < len && on[start + i * stride] != 0 {
            i += 1;
        }
        let mut run = i - a;
        if let Some((before, end)) = prev {
            let gap = a - end;
            if gap as f64 <= max_gap * (before + run) as f64 {
                for k in end..a {
                    on[start + k * stride] = 1;
                }
                run += before + gap;
                changed = true;
            }
        }
        prev = Some((run, i));
    }
    changed
}

/// 배경만큼 어두운 grain이 빠진 자리를 잇는다.
///
/// 근거: 대상 구조(사각·사다리꼴·T자·십자)는 어느 가로줄·세로줄로 잘라도 Cu가 한 토막이다. 계단은 줄을 끊지
/// 않으므로 메워지지 않고, 변의 가운데가 빠진 자리만 이어진다.
///
/// 돌려주는 것: 이은 영역과, 이은 자리가 배경과 구별되지 않아 확인이 필요한지. 이을 곳이 없으면 `None`.
pub(super) fn bridge_dents(
    main: &Mask,
    f: &Field,
    max_gap: f64,
) -> Result<Option<(Mask, bool)>, &'static str> {
    let (w, h) = (f.w, f.h);
    let hull = op(trace_outline(main))?.ok_or(NOT_FOUND)?;
    let body = hull.rasterize(w, h).map_err(|_| NO_MEMORY)?;
    let mut on = body.clone();
    for _ in 0..ORTHO_FILL_PASSES {
        let mut changed = false;
        for y in 0..h {
            changed |= bridge_line(&mut on.data, (y * w, 1, w), max_gap);
        }
        for x in 0..w {
            changed |= bridge_line(&mut on.data, (x, w, h), max_gap);
        }
        if !changed {
            break;
        }
    }
    if count(&on) == count(&body) {
        return Ok(None);
    }
    // 이은 자리 가운데 양옆 Cu의 번짐이 닿지 않는 화소를 덩어리마다 배경과 견준다.
    let near = op(mask_dilate(&body, BRIDGE_HALO))?;
    let core = Mask {
        w,
        h,
        data: on
            .data
            .iter()
            .zip(&near.data)
            .map(|(&o, &n)| u8::from(o != 0 && n == 0))
            .collect(),
    };
    let around_cu = op(mask_dilate(&on, BRIDGE_HALO))?;
    let (labels, blobs) = label_blobs(&core, &f.bg).ok_or(NO_MEMORY)?;
    let unsure = blobs
        .iter()
        .enumerate()
        .filter(|(_, b)| b.area >= BRIDGE_MIN_PX)
        .any(|(i, _)| !differs_from_background(f, &labels, i as u32 + 1, &around_cu));
    Ok(Some((on, unsure)))
}

/// 번호 `id`의 덩어리가 같은 행의 배경과 밝기로 구별되는지. 배경은 가로로 고르므로, 행마다 배경의 밝기를 뺀 값의
/// 평균을 낸다. 배경도 폭 [`BRIDGE_BLOCK`]의 묶음마다 같은 평균을 내어 그 흩어진 정도(커튼 줄무늬 등)를 기준으로
/// 삼는다. 견줄 배경이 모자라면 `false`.
pub(super) fn differs_from_background(
    f: &Field,
    labels: &[u32],
    id: u32,
    around_cu: &Mask,
) -> bool {
    let (w, h) = (f.w, f.h);
    let (mut x0, mut x1, mut y0, mut y1) = (w, 0usize, h, 0usize);
    for (i, _) in labels.iter().enumerate().filter(|(_, l)| **l == id) {
        let (x, y) = (i % w, i / w);
        (x0, x1) = (x0.min(x), x1.max(x));
        (y0, y1) = (y0.min(y), y1.max(y));
    }
    if x0 > x1 {
        return false;
    }
    let (lo, hi) = (
        x0.saturating_sub(BRIDGE_REACH),
        (x1 + BRIDGE_REACH + 1).min(w),
    );
    // 묶음마다의 (합, 개수)와 덩어리의 (합, 개수).
    let mut blocks = vec![(0.0f64, 0usize); (hi - lo).div_ceil(BRIDGE_BLOCK)];
    let (mut sum, mut n) = (0.0f64, 0usize);
    for y in y0..=y1 {
        let row = y * w;
        let is_bg = |x: usize| f.bg[row + x] == 1 && around_cu.data[row + x] == 0;
        let (mut s, mut c) = (0.0f64, 0usize);
        for x in (lo..hi).filter(|&x| is_bg(x)) {
            s += f64::from(f.t[row + x]);
            c += 1;
        }
        if c < BRIDGE_BLOCK {
            continue;
        }
        let level = s / c as f64;
        for x in lo..hi {
            let v = f64::from(f.t[row + x]) - level;
            if labels[row + x] == id {
                sum += v;
                n += 1;
            } else if is_bg(x) {
                let b = &mut blocks[(x - lo) / BRIDGE_BLOCK];
                b.0 += v;
                b.1 += 1;
            }
        }
    }
    let rows = y1 - y0 + 1;
    let means: Vec<f64> = blocks
        .iter()
        .filter(|b| 2 * b.1 >= rows * BRIDGE_BLOCK)
        .map(|b| b.0 / b.1 as f64)
        .collect();
    if n < BRIDGE_MIN_PX || means.len() < 4 {
        return false;
    }
    let mid = means.iter().sum::<f64>() / means.len() as f64;
    let var = means.iter().map(|m| (m - mid) * (m - mid)).sum::<f64>() / (means.len() - 1) as f64;
    let diff = (sum / n as f64 - mid).abs();
    diff > BRIDGE_SIGMAS * var.sqrt() && diff >= FLAT_FLOOR_DN * 16.0
}
