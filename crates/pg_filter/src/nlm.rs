//! Non-local means 잡음 제거(8비트 한 채널).
//!
//! 이 구현은 OpenCV(Apache License 2.0)의 `fastNlMeansDenoising` 동작을 따라 Rust로 다시 쓴 것이다.
//! OpenCV 소스를 옮겨 적지 않고, 소스로 정해진 계산 규칙(테두리 처리, 고정소수 가중치 표, 반올림)을 그대로
//! 지키도록 새로 작성했다. 저작권·라이선스 고지는 crate의 `NOTICE.md`에 있다.
//! 목표는 OpenCV 4.13의 `cv2.fastNlMeansDenoising(src, None, h, templateWindowSize, searchWindowSize)`와
//! 화소 단위로 같은 출력이며, `tests/nlm_reference.rs`가 이 PC의 OpenCV 4.13 기준 출력과 비교한다.
//!
//! # 계산 규칙
//!
//! 1. 창 크기는 반 크기(`크기 / 2`)로 바꿨다가 `2 * 반 + 1`로 되돌려 홀수로 만든다(6 → 7, 20 → 21).
//!    아래에서 `t`는 template 창의 반 크기, `s`는 search 창의 반 크기다.
//! 2. 영상을 `s + t`만큼 `BORDER_REFLECT_101`(가장자리 화소를 되풀이하지 않는 거울 반사)로 넓힌다.
//!    영상이 테두리보다 작으면 반사를 여러 번 되풀이하고, 길이가 1이면 그 화소를 되풀이한다.
//! 3. 출력 화소 `p`와 search 창 안의 위치 `q`(`p` 자신 포함)마다 template 창끼리의 차 제곱 합 `ssd(p, q)`를
//!    정수로 정확히 구한다.
//! 4. template 넓이 이상인 가장 작은 2의 거듭제곱을 `2^shift`라 할 때 `a = ssd >> shift`로 평균 거리를 근사하고,
//!    표 `weight[a] = round(M * exp(-a * (2^shift / 넓이) / h^2))`에서 가중치를 읽는다.
//!    `M = floor((2^31 - 1) / (search 넓이 * 255))`이고, 반올림은 가장 가까운 짝수 쪽이며,
//!    `0.001 * M`보다 작은 가중치는 0으로 만든다. `h^2`은 f32로 계산한다.
//! 5. 출력 = `floor((Σ weight * 화소값 + floor(Σ weight / 2)) / Σ weight)` (부호 없는 32비트 정수 연산).
//!
//! # 구현
//!
//! 탐색 위치(오프셋 `d`)마다 차 제곱의 세로 합을 한 줄씩 굴리고, 가로로 다시 굴려 template 합을 얻는다.
//! `ssd(p, p + d) = ssd(p + d, p)`이므로 오프셋의 절반만 계산해 양쪽 화소에 함께 더한다.
//! 누적 버퍼가 캐시에 들어가도록 영상을 작은 조각(타일)으로 나눠 처리하고, 행 띠 단위로 스레드에 나눠 준다.
//! 안쪽 반복문은 컴파일러가 SSE2로 벡터화하기 쉬운 모양(8·16비트 중간값, 단계별 한 줄 버퍼)으로 나눠 두었다.
//! 모든 연산이 정수이고 화소마다 계산이 독립이라 스레드 수와 조각 크기는 결과에 영향을 주지 않는다.
//! `exp`는 [`crate::exact_exp`]의 것을 써서 PC가 달라도 같은 가중치 표가 나온다.

use crate::exact_exp::exp_neg;
use crate::{FilterError, check_image, reflect101, resolve_threads, try_vec};
use pg_img::Gray8;
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

/// `template_window`로 줄 수 있는 가장 큰 값. 차 제곱 합이 32비트 정수를 넘지 않는 범위 안에서 넉넉히 잡았다.
pub const MAX_TEMPLATE_WINDOW: u32 = 63;
/// `search_window`로 줄 수 있는 가장 큰 값. 계산 시간이 창 넓이에 비례하므로 실용 범위로 묶는다.
pub const MAX_SEARCH_WINDOW: u32 = 255;
/// [`nl_means_tiled`]에 줄 수 있는 조각 한 변의 최댓값(화소).
pub const MAX_TILE_SIZE: usize = 4096;

/// 한 번에 처리하는 조각의 폭(화소). 결과와는 무관하고 속도에만 영향을 준다.
/// 이 PC(i7-13620H)에서 128~1024 사이는 속도 차이가 측정 흔들림 안이었다.
const TILE_W: usize = 512;
/// 한 번에 처리하는 조각의 높이(화소). 스레드에 나눠 주는 행 띠의 높이이기도 하다.
/// 작을수록 스레드에 고르게 나뉘고, 클수록 조각 위쪽으로 덧붙여 계산하는 줄의 비율이 준다.
const TILE_H: usize = 48;

/// Non-local means로 잡음을 줄인 영상을 돌려준다.
///
/// 받는 것
/// - `src`: 8비트 회색 영상.
/// - `h`: 잡음 제거 세기(0 이상인 유한한 값). 클수록 많이 뭉갠다. OpenCV의 `h`와 같다.
/// - `template_window`: 비교하는 조각의 한 변(화소). 1~[`MAX_TEMPLATE_WINDOW`]. 짝수는 하나 큰 홀수로 본다. 권장 7.
/// - `search_window`: 비슷한 조각을 찾는 창의 한 변(화소). 1~[`MAX_SEARCH_WINDOW`]. 짝수는 하나 큰 홀수로 본다. 권장 21.
/// - `threads`: 쓸 스레드 수. 0이면 이 PC의 논리 코어 수만큼 쓴다. 몇을 주든 결과는 같다.
///
/// 돌려주는 것
/// - `src`와 크기가 같은 영상. `cv2.fastNlMeansDenoising(src, None, h, template_window, search_window)`
///   (OpenCV 4.13, 8비트 한 채널)과 같은 값이다.
/// - 영상이 비었거나 `data` 길이가 맞지 않거나 매개변수가 범위를 벗어나면 [`FilterError`].
///
/// 걸리는 시간은 `화소 수 * search_window^2`에 비례하고, 메모리는 영상의 약 2배(넓힌 사본 + 출력)와
/// 스레드마다 수백 KB를 쓴다.
pub fn nl_means(
    src: &Gray8,
    h: f32,
    template_window: u32,
    search_window: u32,
    threads: usize,
) -> Result<Gray8, FilterError> {
    nl_means_tiled(
        src,
        h,
        template_window,
        search_window,
        threads,
        TILE_W,
        TILE_H,
    )
}

/// [`nl_means`]와 같지만 한 번에 처리하는 조각의 크기를 직접 정한다. 속도를 맞춰 보거나 시험할 때 쓴다.
///
/// 받는 것
/// - `src`, `h`, `template_window`, `search_window`, `threads`: [`nl_means`]와 같다.
/// - `tile_w`, `tile_h`: 조각의 폭과 높이(화소). 1~[`MAX_TILE_SIZE`]. 영상보다 크면 영상 크기로 줄인다.
///   `tile_h`는 스레드에 나눠 주는 행 띠의 높이이기도 하다.
///
/// 돌려주는 것
/// - [`nl_means`]와 같은 영상. 조각 크기는 속도와 스레드별 메모리(약 `tile_w * tile_h * 8`바이트)만 바꾸고
///   결과는 바꾸지 않는다.
/// - 입력이나 매개변수가 잘못되면 [`FilterError`].
pub fn nl_means_tiled(
    src: &Gray8,
    h: f32,
    template_window: u32,
    search_window: u32,
    threads: usize,
    tile_w: usize,
    tile_h: usize,
) -> Result<Gray8, FilterError> {
    nl_means_impl(
        src,
        h,
        template_window,
        search_window,
        threads,
        tile_w,
        tile_h,
        None,
    )
}

/// [`nl_means`]와 같지만 계산 도중에 `cancel` 깃발을 본다. 깃발이 켜지면 남은 계산을 버리고
/// [`FilterError::Cancelled`]를 돌려준다.
///
/// 받는 것
/// - `src`, `h`, `template_window`, `search_window`, `threads`: [`nl_means`]와 같다.
/// - `cancel`: 취소 깃발(없으면 [`nl_means`]와 똑같이 끝까지 계산한다).
///
/// 돌려주는 것
/// - 끝까지 계산했으면 [`nl_means`]와 바이트 단위로 같은 영상. 깃발은 조각 하나의 탐색 오프셋 한 줄
///   (`search_window`개 오프셋)마다 보므로, search 창이 아주 커도 몇 분의 1초 안에 멈춘다.
/// - 계산을 마치기 전에 깃발이 켜졌으면 [`FilterError::Cancelled`]. 입력이 잘못되면 다른 [`FilterError`].
pub fn nl_means_cancellable(
    src: &Gray8,
    h: f32,
    template_window: u32,
    search_window: u32,
    threads: usize,
    cancel: Option<&AtomicBool>,
) -> Result<Gray8, FilterError> {
    nl_means_impl(
        src,
        h,
        template_window,
        search_window,
        threads,
        TILE_W,
        TILE_H,
        cancel,
    )
}

#[allow(clippy::too_many_arguments)]
fn nl_means_impl(
    src: &Gray8,
    h: f32,
    template_window: u32,
    search_window: u32,
    threads: usize,
    tile_w: usize,
    tile_h: usize,
    cancel: Option<&AtomicBool>,
) -> Result<Gray8, FilterError> {
    check_image(src)?;
    if !h.is_finite() || h < 0.0 {
        return Err(FilterError::BadParam {
            name: "h",
            reason: "0 이상인 유한한 수여야 합니다.".to_string(),
        });
    }
    if template_window == 0 || template_window > MAX_TEMPLATE_WINDOW {
        return Err(FilterError::BadParam {
            name: "template_window",
            reason: format!(
                "1 이상 {MAX_TEMPLATE_WINDOW} 이하여야 합니다(받은 값 {template_window})."
            ),
        });
    }
    if search_window == 0 || search_window > MAX_SEARCH_WINDOW {
        return Err(FilterError::BadParam {
            name: "search_window",
            reason: format!("1 이상 {MAX_SEARCH_WINDOW} 이하여야 합니다(받은 값 {search_window})."),
        });
    }
    for (name, value) in [("tile_w", tile_w), ("tile_h", tile_h)] {
        if value == 0 || value > MAX_TILE_SIZE {
            return Err(FilterError::BadParam {
                name,
                reason: format!("1 이상 {MAX_TILE_SIZE} 이하여야 합니다(받은 값 {value})."),
            });
        }
    }
    let t = (template_window / 2) as usize;
    let s = (search_window / 2) as usize;
    let table = WeightTable::new(h, 2 * t + 1, 2 * s + 1);
    let border = s + t;
    let (ext, ew) = extend_reflect101(src, border)?;
    let geometry = Geometry {
        ext: &ext,
        ew,
        w: src.w,
        h: src.h,
        t,
        s,
        border,
        shift: table.shift,
        tile_w: tile_w.min(src.w),
        tile_h: tile_h.min(src.h),
    };
    // 가중치가 16비트에 들어가면(search 창 13 이상) 좁은 표를 써서 곱셈을 16비트 벡터 연산으로 할 수 있게 한다.
    let data = if table.weights[0] <= u32::from(u16::MAX) {
        let narrow: Vec<u16> = table.weights.iter().map(|&w| w as u16).collect();
        run(&geometry, &narrow, threads, cancel)?
    } else {
        run(&geometry, &table.weights, threads, cancel)?
    };
    Ok(Gray8 {
        w: src.w,
        h: src.h,
        data,
    })
}

/// 가중치를 담는 정수 타입(u16 또는 u32). 값은 같고 안쪽 반복문의 벡터 폭만 달라진다.
trait Weight: Copy + Default + Send + Sync {
    fn to_u32(self) -> u32;
}

impl Weight for u16 {
    #[inline]
    fn to_u32(self) -> u32 {
        u32::from(self)
    }
}

impl Weight for u32 {
    #[inline]
    fn to_u32(self) -> u32 {
        self
    }
}

/// 근사 평균 거리에서 가중치를 읽는 표.
struct WeightTable {
    /// `weights[a]`는 `ssd >> shift == a`일 때의 가중치다. 값은 뒤로 갈수록 작아지고,
    /// 마지막 원소가 0이면 그 뒤의 거리는 모두 가중치 0이다.
    weights: Vec<u32>,
    /// template 넓이 이상인 가장 작은 2의 거듭제곱의 지수.
    shift: u32,
}

impl WeightTable {
    /// `h`와 홀수로 맞춘 창 크기(`tws`, `sws`)로 표를 만든다. 모듈 문서의 계산 규칙 4를 그대로 따른다.
    fn new(h: f32, tws: usize, sws: usize) -> Self {
        // 고정소수 배율. search 창이 MAX_SEARCH_WINDOW 이하이므로 1 이상이다.
        let fixed_point_mult = (i32::MAX as u64 / (sws as u64 * sws as u64 * 255)) as u32;
        let tws_sq = tws * tws;
        let mut shift = 0u32;
        while (1usize << shift) < tws_sq {
            shift += 1;
        }
        let almost_to_actual = (1u64 << shift) as f64 / tws_sq as f64;
        let max_dist = 255.0 * 255.0;
        let len = (max_dist / almost_to_actual + 1.0) as usize;
        // OpenCV는 h * h를 f32로 계산한 뒤 f64 나눗셈에 쓴다.
        let h2 = f64::from(h * h);
        let mult = f64::from(fixed_point_mult);
        let threshold = 0.001 * mult;
        let mut weights = Vec::new();
        for almost_dist in 0..len {
            let dist = almost_dist as f64 * almost_to_actual;
            let x = -dist / h2;
            // h = 0이면 0/0 = NaN이 되고, OpenCV는 이때 가중치를 1로 둔다.
            let w = if x.is_nan() { 1.0 } else { exp_neg(x) };
            let mut weight = (mult * w).round_ties_even();
            if weight < threshold {
                weight = 0.0;
            }
            let weight = weight as u32;
            weights.push(weight);
            if weight == 0 {
                // 가중치는 거리에 따라 줄기만 하므로 이 뒤는 모두 0이다. 표를 여기서 끊고 색인을 이 칸으로 모은다.
                break;
            }
        }
        WeightTable { weights, shift }
    }
}

/// 영상을 사방으로 `border`만큼 `BORDER_REFLECT_101`로 넓힌 사본과 그 폭을 돌려준다.
fn extend_reflect101(src: &Gray8, border: usize) -> Result<(Vec<u8>, usize), FilterError> {
    let ew = src.w.checked_add(2 * border).ok_or(FilterError::TooLarge)?;
    let eh = src.h.checked_add(2 * border).ok_or(FilterError::TooLarge)?;
    let n = ew.checked_mul(eh).ok_or(FilterError::TooLarge)?;
    let cols: Vec<usize> = (0..ew)
        .map(|i| reflect101(i as isize - border as isize, src.w))
        .collect();
    let mut ext = try_vec(n, 0u8)?;
    for (ey, row) in ext.chunks_exact_mut(ew).enumerate() {
        let sy = reflect101(ey as isize - border as isize, src.h);
        let src_row = &src.data[sy * src.w..(sy + 1) * src.w];
        row[border..border + src.w].copy_from_slice(src_row);
        for (d, &c) in row[..border].iter_mut().zip(&cols[..border]) {
            *d = src_row[c];
        }
        for (d, &c) in row[border + src.w..]
            .iter_mut()
            .zip(&cols[border + src.w..])
        {
            *d = src_row[c];
        }
    }
    Ok((ext, ew))
}

/// 한 번의 호출 동안 바뀌지 않는 값들.
struct Geometry<'a> {
    /// 넓힌 영상(행 우선).
    ext: &'a [u8],
    /// 넓힌 영상의 폭.
    ew: usize,
    /// 원래 영상의 폭과 높이.
    w: usize,
    h: usize,
    /// template 창의 반 크기.
    t: usize,
    /// search 창의 반 크기.
    s: usize,
    /// 넓힌 폭(`s + t`). 출력 화소 `(x, y)`는 넓힌 영상의 `(x + border, y + border)`다.
    border: usize,
    /// 차 제곱 합을 근사 평균 거리로 바꾸는 오른쪽 시프트.
    shift: u32,
    /// 조각의 폭과 높이(영상 크기 이하).
    tile_w: usize,
    tile_h: usize,
}

/// 취소 깃발이 켜졌는지(깃발이 없으면 늘 아니다).
#[inline]
fn cancelled(cancel: Option<&AtomicBool>) -> bool {
    cancel.is_some_and(|c| c.load(Ordering::Relaxed))
}

/// 행 띠를 스레드에 나눠 주며 출력 전체를 계산한다. `cancel`이 켜지면 남은 띠를 버리고
/// [`FilterError::Cancelled`]를 돌려준다(끝까지 계산한 띠의 값은 깃발과 상관없이 같다).
fn run<W: Weight>(
    g: &Geometry<'_>,
    weights: &[W],
    threads: usize,
    cancel: Option<&AtomicBool>,
) -> Result<Vec<u8>, FilterError> {
    let mut out = try_vec(g.w * g.h, 0u8)?;
    let band_count = g.h.div_ceil(g.tile_h);
    let thread_count = resolve_threads(threads, band_count);
    let done = AtomicUsize::new(0);
    {
        // 행 띠를 하나씩 꺼내 가는 줄. 띠마다 출력의 서로 다른 구간을 쓰므로 스레드끼리 겹치지 않는다.
        let queue = Mutex::new(out.chunks_mut(g.tile_h * g.w).enumerate());
        let worker = || {
            let Ok(mut scratch) = Scratch::<W>::new(g) else {
                return;
            };
            loop {
                if cancelled(cancel) {
                    break;
                }
                let next = queue.lock().unwrap_or_else(|e| e.into_inner()).next();
                let Some((band_index, band)) = next else {
                    break;
                };
                let y0 = band_index * g.tile_h;
                let y1 = y0 + band.len() / g.w;
                let mut x0 = 0;
                let mut finished = true;
                while x0 < g.w {
                    let x1 = (x0 + g.tile_w).min(g.w);
                    if !process_tile(g, weights, &mut scratch, y0, y1, x0, x1, band, cancel) {
                        finished = false;
                        break;
                    }
                    x0 = x1;
                }
                if !finished {
                    break;
                }
                done.fetch_add(1, Ordering::Relaxed);
            }
        };
        if thread_count <= 1 {
            worker();
        } else {
            std::thread::scope(|scope| {
                for _ in 1..thread_count {
                    // 스레드를 못 띄워도 남은 스레드(적어도 이 스레드)가 일을 마저 한다.
                    let _ = std::thread::Builder::new().spawn_scoped(scope, worker);
                }
                worker();
            });
        }
    }
    if done.load(Ordering::Relaxed) != band_count {
        if cancelled(cancel) {
            return Err(FilterError::Cancelled);
        }
        // 모든 스레드가 작업 버퍼를 얻지 못한 경우에만 여기로 온다.
        return Err(FilterError::TooLarge);
    }
    Ok(out)
}

/// 스레드마다 하나씩 갖는 작업 버퍼.
struct Scratch<W> {
    /// 조각 안 화소별 `Σ weight * 화소값`.
    est: Vec<u32>,
    /// 조각 안 화소별 `Σ weight`.
    wsum: Vec<u32>,
    /// 최근 `template 높이 + 1`줄의 차 제곱(한 줄이 `ring_stride`칸).
    ring: Vec<u16>,
    /// `ring` 한 줄의 칸 수.
    ring_stride: usize,
    /// 차 제곱의 세로 합(template 높이만큼).
    col: Vec<u32>,
    /// 가로로 한 칸 옮길 때 template 합이 바뀌는 양.
    delta: Vec<u32>,
    /// 한 줄의 가중치.
    wrow: Vec<W>,
}

impl<W: Weight> Scratch<W> {
    fn new(g: &Geometry<'_>) -> Result<Self, FilterError> {
        let n = g.tile_w * g.tile_h;
        let win = 2 * g.t + 1;
        // p가 도는 열은 조각 폭 + |dx|까지, 세로 합은 거기에 template 폭 - 1을 더한 만큼이다.
        let pw_max = g.tile_w + g.s;
        let cw_max = pw_max + 2 * g.t;
        Ok(Scratch {
            est: try_vec(n, 0u32)?,
            wsum: try_vec(n, 0u32)?,
            ring: try_vec((win + 1) * cw_max, 0u16)?,
            ring_stride: cw_max,
            col: try_vec(cw_max, 0u32)?,
            delta: try_vec(pw_max, 0u32)?,
            wrow: try_vec(pw_max, W::default())?,
        })
    }
}

/// 출력의 `[x0, x1) x [y0, y1)` 조각을 계산해 `band`(행 `y0`부터 시작하는 전체 폭의 출력 띠)에 쓴다.
/// 탐색 오프셋 한 줄(같은 `dy`)을 마칠 때마다 `cancel`을 보고, 켜졌으면 출력을 쓰지 않고 `false`를 돌려준다.
#[allow(clippy::too_many_arguments)]
fn process_tile<W: Weight>(
    g: &Geometry<'_>,
    weights: &[W],
    scratch: &mut Scratch<W>,
    y0: usize,
    y1: usize,
    x0: usize,
    x1: usize,
    band: &mut [u8],
    cancel: Option<&AtomicBool>,
) -> bool {
    let tw = x1 - x0;
    let th = y1 - y0;
    // 자기 자신(오프셋 0): 차 제곱 합이 0이므로 가중치는 표의 첫 칸이다.
    let w0 = weights[0].to_u32();
    {
        let est = &mut scratch.est;
        let wsum = &mut scratch.wsum;
        for ty in 0..th {
            let src_row = &g.ext[(g.border + y0 + ty) * g.ew + g.border + x0..][..tw];
            let est = &mut est[ty * tw..][..tw];
            let wsum = &mut wsum[ty * tw..][..tw];
            for ((e, ws), &v) in est.iter_mut().zip(wsum.iter_mut()).zip(src_row) {
                *e = w0 * u32::from(v);
                *ws = w0;
            }
        }
    }
    // 나머지 오프셋은 (dy, dx)와 (-dy, -dx)를 한 쌍으로 묶어 절반만 돈다.
    let s = g.s as isize;
    for dy in 0..=g.s {
        let dx_from = if dy == 0 { 1 } else { -s };
        for dx in dx_from..=s {
            accumulate_pair(g, weights, scratch, y0, y1, x0, x1, dy, dx);
        }
        if cancelled(cancel) {
            return false;
        }
    }
    let est = &scratch.est;
    let wsum = &scratch.wsum;
    for ty in 0..th {
        let out_row = &mut band[ty * g.w + x0..][..tw];
        let est = &est[ty * tw..][..tw];
        let wsum = &wsum[ty * tw..][..tw];
        for ((o, &e), &ws) in out_row.iter_mut().zip(est).zip(wsum) {
            // 가중치 합은 자기 자신의 가중치(1 이상)를 포함하므로 0이 아니다. max(1)은 만일을 위한 것이다.
            *o = (e.wrapping_add(ws / 2) / ws.max(1)).min(255) as u8;
        }
    }
    true
}

/// 오프셋 `d = (dx, dy)`(`dy >= 0`)의 가중치를 조각에 더한다.
///
/// `p`가 조각 안이면 `p`에 이웃 `p + d`를, `p + d`가 조각 안이면 `p + d`에 이웃 `p`를 같은 가중치로 더한다.
/// 그래서 `p`는 조각을 위로 `dy`, 옆으로 `|dx|`만큼 넓힌 범위를 돈다.
#[allow(clippy::too_many_arguments)]
fn accumulate_pair<W: Weight>(
    g: &Geometry<'_>,
    weights: &[W],
    scratch: &mut Scratch<W>,
    y0: usize,
    y1: usize,
    x0: usize,
    x1: usize,
    dy: usize,
    dx: isize,
) {
    let Scratch {
        est,
        wsum,
        ring,
        ring_stride,
        col,
        delta,
        wrow,
    } = scratch;
    let stride = *ring_stride;
    let tw = x1 - x0;
    let t = g.t;
    let win = 2 * t + 1;
    let dx_pos = dx.max(0) as usize;
    let dx_neg = (-dx).max(0) as usize;
    // p가 도는 열 수와, 그 양옆으로 template 반 크기만큼 더한 세로 합의 열 수.
    let pw = tw + dx_pos + dx_neg;
    let cw = pw + 2 * t;
    // 세로 합 첫 열의 넓힌 좌표: a쪽(p 둘레)과 b쪽(p + d 둘레).
    let ca0 = g.border + x0 - dx_pos - t;
    let cb0 = ca0.wrapping_add_signed(dx);
    let ext = g.ext;
    let ew = g.ew;
    let row = |ey: usize, c0: usize| -> &[u8] { &ext[ey * ew + c0..][..cw] };

    let ey_first = g.border + y0 - dy;
    let ey_tile = g.border + y0;
    let ey_end = g.border + y1;
    let col = &mut col[..cw];
    let delta = &mut delta[..pw];
    let wrow = &mut wrow[..pw];
    // 첫 줄: template 높이만큼의 차 제곱 줄을 ring에 채우고 세로 합을 만든다.
    col.fill(0);
    for i in 0..win {
        let ra = ey_first - t + i;
        let slot = &mut ring[i * stride..][..cw];
        sq_diff_row(slot, row(ra, ca0), row(ra + dy, cb0));
        add_row(col, slot);
    }
    // ring에서 가장 오래된 줄과 비어 있는 줄의 번호.
    let mut oldest = 0;
    let mut spare = win;
    for ey in ey_first..ey_end {
        if ey > ey_first {
            // 세로 합을 한 줄 아래로 굴린다: 새 줄을 더하고 가장 오래된 줄을 뺀다.
            let rn = ey + t;
            sq_diff_row(
                &mut ring[spare * stride..][..cw],
                row(rn, ca0),
                row(rn + dy, cb0),
            );
            slide_rows(
                col,
                &ring[spare * stride..][..cw],
                &ring[oldest * stride..][..cw],
            );
            spare = oldest;
            oldest = (oldest + 1) % (win + 1);
        }
        // 가로로 굴리기: 첫 template 합과, 한 칸 옮길 때마다 바뀌는 양(마지막 칸 뒤로는 더 굴리지 않는다).
        let first_sum = col[..win].iter().fold(0u32, |acc, &v| acc.wrapping_add(v));
        diff_rows(&mut delta[..pw - 1], &col[win..], &col[..pw - 1]);
        delta[pw - 1] = 0;
        weights_row(first_sum, delta, g.shift, weights, wrow);
        if ey >= ey_tile {
            // p가 조각 안: 이웃 p + d의 값을 더한다.
            let ty = ey - ey_tile;
            let c0 = (g.border + x0).wrapping_add_signed(dx);
            let vals = &ext[(ey + dy) * ew + c0..][..tw];
            accumulate(
                &mut est[ty * tw..][..tw],
                &mut wsum[ty * tw..][..tw],
                &wrow[dx_pos..][..tw],
                vals,
            );
        }
        if ey + dy < ey_end {
            // p + d가 조각 안: 그 화소에 이웃 p의 값을 더한다.
            let ty = ey + dy - ey_tile;
            let c0 = (g.border + x0).wrapping_add_signed(-dx);
            let vals = &ext[ey * ew + c0..][..tw];
            accumulate(
                &mut est[ty * tw..][..tw],
                &mut wsum[ty * tw..][..tw],
                &wrow[dx_neg..][..tw],
                vals,
            );
        }
    }
}

// 아래 줄 단위 함수들은 일부러 인라인하지 않는다. 따로 떨어진 함수로 두면 "쓰는 슬라이스는 다른 인자와
// 겹치지 않는다"는 보장이 컴파일러에 그대로 전해져 반복문이 조건 없이 벡터화된다. 인라인하면 컴파일러가
// 버퍼 주소를 실행 중에 비교하는 검사를 넣는데, 버퍼가 메모리에서 서로 가까이 놓이면 그 검사가 "겹칠 수
// 있다"로 판정해 느린 반복문을 탄다(같은 프로그램이 버퍼 배치에 따라 1.5배쯤 느려지는 것을 측정했다).

/// `out[i] = (a[i] - b[i])^2`. 255^2 = 65025라 16비트에 들어간다.
#[inline(never)]
fn sq_diff_row(out: &mut [u16], a: &[u8], b: &[u8]) {
    for ((o, &a), &b) in out.iter_mut().zip(a).zip(b) {
        let d = u16::from(a.abs_diff(b));
        *o = d * d;
    }
}

/// `col[i] += row[i]`.
#[inline(never)]
fn add_row(col: &mut [u32], row: &[u16]) {
    for (c, &v) in col.iter_mut().zip(row) {
        *c = c.wrapping_add(u32::from(v));
    }
}

/// `col[i] += new[i] - old[i]`.
#[inline(never)]
fn slide_rows(col: &mut [u32], new: &[u16], old: &[u16]) {
    for ((c, &n), &o) in col.iter_mut().zip(new).zip(old) {
        *c = c.wrapping_add(u32::from(n)).wrapping_sub(u32::from(o));
    }
}

/// `out[i] = lead[i] - trail[i]`.
#[inline(never)]
fn diff_rows(out: &mut [u32], lead: &[u32], trail: &[u32]) {
    for ((o, &l), &t) in out.iter_mut().zip(lead).zip(trail) {
        *o = l.wrapping_sub(t);
    }
}

/// template 합을 `first_sum`에서 시작해 `delta`만큼씩 굴리며 표에서 가중치를 읽어 `wrow`에 쓴다.
/// 표를 벗어나는 큰 합은 표의 마지막 칸(가중치 0)으로 모은다.
#[inline(never)]
fn weights_row<W: Weight>(
    first_sum: u32,
    delta: &[u32],
    shift: u32,
    weights: &[W],
    wrow: &mut [W],
) {
    let last = weights.len() - 1;
    let mut sum = first_sum;
    for (w, &d) in wrow.iter_mut().zip(delta) {
        let index = ((sum >> shift) as usize).min(last);
        *w = weights[index];
        sum = sum.wrapping_add(d);
    }
}

/// `est[i] += w[i] * v[i]`, `wsum[i] += w[i]`.
#[inline(never)]
fn accumulate<W: Weight>(est: &mut [u32], wsum: &mut [u32], w: &[W], v: &[u8]) {
    for (((e, ws), &w), &v) in est.iter_mut().zip(wsum.iter_mut()).zip(w).zip(v) {
        let w = w.to_u32();
        *e = e.wrapping_add(w.wrapping_mul(u32::from(v)));
        *ws = ws.wrapping_add(w);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 시험용 고정 시드 난수(xorshift64*).
    struct Rng(u64);

    impl Rng {
        fn next(&mut self) -> u64 {
            self.0 ^= self.0 >> 12;
            self.0 ^= self.0 << 25;
            self.0 ^= self.0 >> 27;
            self.0.wrapping_mul(0x2545_F491_4F6C_DD1D)
        }
        fn below(&mut self, n: u64) -> u64 {
            (self.next() >> 11) % n
        }
    }

    fn random_image(rng: &mut Rng, w: usize, h: usize, lo: u8, span: u8) -> Gray8 {
        let data = (0..w * h)
            .map(|_| lo + rng.below(u64::from(span)) as u8)
            .collect();
        Gray8 { w, h, data }
    }

    /// 계산 규칙을 정의 그대로 옮긴 느린 구현. 빠른 구현의 조각 나누기·대칭 계산을 검산한다.
    fn nl_means_naive(src: &Gray8, h: f32, template_window: u32, search_window: u32) -> Gray8 {
        let t = (template_window / 2) as isize;
        let s = (search_window / 2) as isize;
        let table = WeightTable::new(h, (2 * t + 1) as usize, (2 * s + 1) as usize);
        let last = table.weights.len() - 1;
        // 넓힌 영상의 (ex, ey) 화소. 넓힌 좌표에서 테두리를 뺀 뒤 한 번만 접는다.
        let b = t + s;
        let ext_at = |ex: isize, ey: isize| -> i64 {
            i64::from(src.data[reflect101(ey - b, src.h) * src.w + reflect101(ex - b, src.w)])
        };
        let mut out = vec![0u8; src.data.len()];
        for y in 0..src.h as isize {
            for x in 0..src.w as isize {
                let mut est = 0u64;
                let mut wsum = 0u64;
                for dy in -s..=s {
                    for dx in -s..=s {
                        let mut ssd = 0i64;
                        for ty in -t..=t {
                            for tx in -t..=t {
                                let a = ext_at(x + b + tx, y + b + ty);
                                let c = ext_at(x + b + dx + tx, y + b + dy + ty);
                                ssd += (a - c) * (a - c);
                            }
                        }
                        let index = ((ssd >> table.shift) as usize).min(last);
                        let w = u64::from(table.weights[index]);
                        est += w * ext_at(x + b + dx, y + b + dy) as u64;
                        wsum += w;
                    }
                }
                out[y as usize * src.w + x as usize] = ((est + wsum / 2) / wsum) as u8;
            }
        }
        Gray8 {
            w: src.w,
            h: src.h,
            data: out,
        }
    }

    #[test]
    fn reflect101_follows_opencv_rule() {
        assert_eq!(
            (-3..8).map(|p| reflect101(p, 5)).collect::<Vec<_>>(),
            vec![3, 2, 1, 0, 1, 2, 3, 4, 3, 2, 1]
        );
        assert_eq!(
            (-5..6).map(|p| reflect101(p, 2)).collect::<Vec<_>>(),
            vec![1, 0, 1, 0, 1, 0, 1, 0, 1, 0, 1]
        );
        assert_eq!(
            (-4..5).map(|p| reflect101(p, 3)).collect::<Vec<_>>(),
            vec![0, 1, 2, 1, 0, 1, 2, 1, 0]
        );
        assert!((-9..9).all(|p| reflect101(p, 1) == 0));
    }

    #[test]
    fn weight_table_for_default_windows() {
        let table = WeightTable::new(10.0, 7, 21);
        assert_eq!(table.shift, 6);
        assert_eq!(table.weights[0], 19096);
        // 0이 아닌 칸 528개 뒤에 0 한 칸(Python으로 OpenCV 식을 그대로 계산한 값).
        assert_eq!(table.weights.len(), 529);
        assert_eq!(table.weights[528], 0);
        assert!(table.weights[527] > 0);
        assert!(table.weights.windows(2).all(|p| p[0] >= p[1]));
    }

    #[test]
    fn weight_table_edge_strengths() {
        // h = 0: 거리가 0인 칸만 가중치가 있다.
        let zero = WeightTable::new(0.0, 7, 21);
        assert_eq!(zero.weights, vec![19096, 0]);
        // h가 아주 크면 h*h가 f32에서 무한대가 되어 모든 칸이 같은 가중치다.
        let huge = WeightTable::new(f32::MAX, 3, 9);
        assert_eq!(huge.shift, 4);
        assert_eq!(huge.weights.len(), 36577);
        assert!(huge.weights.iter().all(|&w| w == 103_969));
        // template 1x1: 시프트 0, 표 길이 255*255 + 1.
        let single = WeightTable::new(1000.0, 1, 1);
        assert_eq!(single.shift, 0);
        assert_eq!(single.weights.len(), 65026);
        assert_eq!(single.weights[0], 8_421_504);
    }

    #[test]
    fn weight_table_matches_std_exp_for_common_strengths() {
        // 이 PC의 표준 exp로 만든 표와 같아야 한다(OpenCV는 C 라이브러리의 exp를 쓴다).
        for &(h, tws, sws) in &[
            (3.0f32, 7usize, 21usize),
            (10.0, 7, 21),
            (30.0, 5, 15),
            (7.3, 9, 11),
            (100.0, 3, 9),
        ] {
            let table = WeightTable::new(h, tws, sws);
            let mult = f64::from((i32::MAX as u64 / (sws as u64 * sws as u64 * 255)) as u32);
            let scale = (1u64 << table.shift) as f64 / (tws * tws) as f64;
            let h2 = f64::from(h * h);
            for (a, &w) in table.weights.iter().enumerate() {
                let mut expected = (mult * (-(a as f64 * scale) / h2).exp()).round_ties_even();
                if expected < 0.001 * mult {
                    expected = 0.0;
                }
                assert_eq!(f64::from(w), expected, "h={h} tws={tws} sws={sws} a={a}");
            }
        }
    }

    #[test]
    fn fast_matches_naive_on_random_small_images() {
        let mut rng = Rng(0x9E37_79B9_7F4A_7C15);
        let cases: &[(usize, usize, f32, u32, u32)] = &[
            (1, 1, 10.0, 7, 21),
            (2, 3, 10.0, 7, 21),
            (9, 4, 6.0, 3, 5),
            (23, 17, 12.0, 5, 9),
            (16, 31, 20.0, 7, 11),
            (40, 9, 4.0, 1, 7),
            (13, 13, 0.0, 3, 7),
            (11, 30, 300.0, 3, 3),
            (30, 20, 8.0, 9, 1),
            (7, 5, 15.0, 4, 6),
            // search 창 13 이상은 16비트 가중치 경로를 탄다.
            (23, 17, 12.0, 5, 13),
            (16, 31, 20.0, 3, 15),
            (12, 10, 9.0, 3, 12),
        ];
        for &(w, h, strength, template, search) in cases {
            let src = random_image(&mut rng, w, h, 90, 60);
            let fast = nl_means(&src, strength, template, search, 3).unwrap();
            let naive = nl_means_naive(&src, strength, template, search);
            assert_eq!(
                fast.data, naive.data,
                "{w}x{h} h={strength} template={template} search={search}"
            );
        }
    }

    #[test]
    fn tiles_and_bands_do_not_change_the_result() {
        // 기본 조각 경계(폭 512, 높이 48)를 넘는 영상에서 느린 구현과 같아야 한다.
        let mut rng = Rng(42);
        let src = random_image(&mut rng, 530, 55, 100, 40);
        let naive = nl_means_naive(&src, 12.0, 3, 5);
        for threads in [1, 2, 5] {
            let fast = nl_means(&src, 12.0, 3, 5, threads).unwrap();
            assert_eq!(fast.data, naive.data, "threads={threads}");
        }
    }

    #[test]
    fn tile_size_does_not_change_the_result() {
        let mut rng = Rng(4242);
        let src = random_image(&mut rng, 45, 28, 100, 40);
        // search 5는 32비트 가중치, 13은 16비트 가중치 경로다.
        for (template, search) in [(3, 5), (5, 13)] {
            let naive = nl_means_naive(&src, 11.0, template, search);
            for (tile_w, tile_h) in [(1, 1), (3, 5), (7, 2), (16, 9), (45, 28), (4096, 4096)] {
                let fast = nl_means_tiled(&src, 11.0, template, search, 3, tile_w, tile_h).unwrap();
                assert_eq!(
                    fast.data, naive.data,
                    "search={search} 조각 {tile_w}x{tile_h}"
                );
            }
        }
    }

    #[test]
    fn cancellable_matches_plain_and_stops_when_flag_is_set() {
        let mut rng = Rng(31337);
        let src = random_image(&mut rng, 530, 101, 100, 40);
        let plain = nl_means(&src, 12.0, 5, 13, 3).unwrap();
        // 깃발이 없거나 꺼져 있으면 바이트 단위로 같다.
        let off = AtomicBool::new(false);
        for threads in [1, 3] {
            assert_eq!(
                nl_means_cancellable(&src, 12.0, 5, 13, threads, None).unwrap(),
                plain
            );
            assert_eq!(
                nl_means_cancellable(&src, 12.0, 5, 13, threads, Some(&off)).unwrap(),
                plain
            );
        }
        // 처음부터 켜져 있으면 계산하지 않고 취소를 돌려준다.
        let on = AtomicBool::new(true);
        for threads in [1, 3] {
            assert_eq!(
                nl_means_cancellable(&src, 12.0, 5, 13, threads, Some(&on)),
                Err(FilterError::Cancelled)
            );
        }
    }

    #[test]
    fn cancel_during_a_heavy_run_returns_quickly() {
        // search 창을 크게 잡아 끝까지 돌면 오래 걸리는 계산을 띄우고 도중에 깃발을 켠다.
        let mut rng = Rng(99);
        let src = random_image(&mut rng, 600, 400, 100, 40);
        let flag = AtomicBool::new(false);
        let started = std::time::Instant::now();
        let result = std::thread::scope(|scope| {
            let job = scope.spawn(|| nl_means_cancellable(&src, 10.0, 7, 151, 2, Some(&flag)));
            std::thread::sleep(std::time::Duration::from_millis(100));
            flag.store(true, Ordering::Relaxed);
            let stop = std::time::Instant::now();
            let r = job.join().expect("계산 스레드가 멈추지 않았습니다");
            (r, stop.elapsed())
        });
        assert_eq!(result.0, Err(FilterError::Cancelled));
        assert!(
            result.1 < std::time::Duration::from_secs(3),
            "취소 뒤 {:?} 걸렸습니다(전체 {:?})",
            result.1,
            started.elapsed()
        );
    }

    #[test]
    fn constant_image_is_unchanged() {
        let src = Gray8 {
            w: 37,
            h: 21,
            data: vec![77; 37 * 21],
        };
        assert_eq!(nl_means(&src, 10.0, 7, 21, 0).unwrap(), src);
    }

    #[test]
    fn zero_strength_keeps_isolated_values() {
        let mut rng = Rng(7);
        let src = random_image(&mut rng, 25, 25, 0, 255);
        // h = 0이면 조각이 거의 같은 위치만 평균에 들어온다. 잡음 영상에서는 자기 자신뿐이다.
        assert_eq!(nl_means(&src, 0.0, 7, 21, 1).unwrap(), src);
    }

    #[test]
    fn rejects_bad_input_without_panicking() {
        let ok = Gray8 {
            w: 4,
            h: 4,
            data: vec![1; 16],
        };
        let empty = Gray8 {
            w: 0,
            h: 4,
            data: vec![],
        };
        assert_eq!(
            nl_means(&empty, 10.0, 7, 21, 1),
            Err(FilterError::EmptyImage)
        );
        let empty_h = Gray8 {
            w: 4,
            h: 0,
            data: vec![],
        };
        assert_eq!(
            nl_means(&empty_h, 10.0, 7, 21, 1),
            Err(FilterError::EmptyImage)
        );
        let short = Gray8 {
            w: 4,
            h: 4,
            data: vec![1; 15],
        };
        assert_eq!(
            nl_means(&short, 10.0, 7, 21, 1),
            Err(FilterError::BadImage {
                w: 4,
                h: 4,
                len: 15
            })
        );
        let huge = Gray8 {
            w: usize::MAX,
            h: 2,
            data: vec![1; 2],
        };
        assert!(matches!(
            nl_means(&huge, 10.0, 7, 21, 1),
            Err(FilterError::BadImage { .. })
        ));
        for h in [f32::NAN, f32::INFINITY, -1.0] {
            assert!(matches!(
                nl_means(&ok, h, 7, 21, 1),
                Err(FilterError::BadParam { name: "h", .. })
            ));
        }
        for template in [0, MAX_TEMPLATE_WINDOW + 1, u32::MAX] {
            assert!(matches!(
                nl_means(&ok, 10.0, template, 21, 1),
                Err(FilterError::BadParam {
                    name: "template_window",
                    ..
                })
            ));
        }
        for search in [0, MAX_SEARCH_WINDOW + 1, u32::MAX] {
            assert!(matches!(
                nl_means(&ok, 10.0, 7, search, 1),
                Err(FilterError::BadParam {
                    name: "search_window",
                    ..
                })
            ));
        }
        for (tile_w, tile_h) in [(0, 8), (8, 0), (MAX_TILE_SIZE + 1, 8), (8, usize::MAX)] {
            assert!(matches!(
                nl_means_tiled(&ok, 10.0, 7, 21, 1, tile_w, tile_h),
                Err(FilterError::BadParam {
                    name: "tile_w" | "tile_h",
                    ..
                })
            ));
        }
        // 허용 범위의 끝 값은 돌아간다.
        assert!(nl_means(&ok, 10.0, MAX_TEMPLATE_WINDOW, 3, 1).is_ok());
        assert!(nl_means(&ok, 10.0, 3, MAX_SEARCH_WINDOW, 1).is_ok());
        assert!(nl_means(&ok, f32::MAX, 1, 1, 1000).is_ok());
    }
}
