//! Canny 경계 검출(8비트 한 채널, 3x3 Sobel).
//!
//! OpenCV 4.13의 `cv::Canny(src, dst, threshold1, threshold2, 3, L2gradient)`와 화소 하나까지 같은
//! 결과를 낸다(이 PC의 `cv2.Canny` 출력과 비교해 확인한다. `tests/reference.rs`).
//!
//! 고지: 이 파일은 OpenCV 4.13.0의 `modules/imgproc/src/canny.cpp`(Apache License 2.0)가 하는 계산을
//! 따라 Rust로 다시 쓴 것이다. 원본의 저작권 표시와 바꾼 점은 crate의 `NOTICE.md`에 있다.
//!
//! 계산 순서
//! 1. 흐림 없이 3x3 Sobel `dx`, `dy`를 구한다(테두리 복제, [`crate::sobel`]).
//! 2. 기울기 크기 `m`: L1이면 `|dx| + |dy|`, L2면 `dx² + dy²`(문턱도 제곱해서 견준다).
//! 3. 비최대 억제: `m > low`인 화소만 본다. 영상 밖의 크기는 0으로 본다.
//!    기울기 방향을 `|dy| * 2^15`와 `|dx| * tan(22.5°) * 2^15`, `|dx| * tan(67.5°) * 2^15`의 정수 비교로
//!    가로·세로·대각 셋으로 나누고, 그 방향의 두 이웃보다 커야 남긴다.
//!    - 가로(`|dy| < |dx| tan 22.5°`): `m > 왼쪽` 이고 `m >= 오른쪽`
//!    - 세로(`|dy| > |dx| tan 67.5°`): `m > 위` 이고 `m >= 아래`
//!    - 대각: `dx`, `dy`의 부호가 같으면 `m > 왼쪽 위` 이고 `m > 오른쪽 아래`,
//!      다르면 `m > 오른쪽 위` 이고 `m > 왼쪽 아래`
//! 4. 이력 문턱: 남은 화소 가운데 `m > high`는 강한 경계, 나머지는 후보다.
//!    강한 경계에서 8이웃으로 이어진 후보를 모두 경계로 한다.
//!
//! 모두 정수 연산이고 한 스레드에서 계산한다. 이력 문턱의 결과는 "강한 경계와 8이웃으로 이어진 후보의
//! 집합"이라 훑는 순서와 무관하다.

use crate::sobel::{SobelScratch, magnitude_l1_row, magnitude_l2_squared_row, sobel_row};
use crate::{EdgeError, check_image};
use pg_img::{Gray8, Image, Mask};

/// `tan(22.5°) * 2^15`를 반올림한 값(0.41421356... * 32768 = 13573.07...).
const TG22: i32 = 13_573;
/// 방향을 가를 때 `|dy|`에 곱하는 `2^15`의 지수.
const DIRECTION_SHIFT: u32 = 15;
/// L2 기울기에서 제곱하기 전에 문턱을 자르는 상한(제곱해도 `i32`에 들어간다).
const L2_THRESHOLD_CAP: f64 = 32_767.0;

/// 경계 지도 값: 약한 문턱은 넘었고 억제도 통과했지만 강한 경계와 이어졌는지 아직 모르는 후보.
const MAP_CANDIDATE: u8 = 0;
/// 경계 지도 값: 경계가 될 수 없는 화소(지도의 바깥 테두리도 이 값이다).
const MAP_NOT_EDGE: u8 = 1;
/// 경계 지도 값: 강한 경계(크기가 높은 문턱을 넘은 화소).
const MAP_STRONG: u8 = 2;
/// 경계 지도 값: 강한 경계와 이어져 경계로 올라간 후보. 이웃은 쌓아 둔 목록에서 따로 살핀다.
const MAP_LINKED: u8 = 3;
/// 경계 지도 값이 이 값 이상이면 경계다([`MAP_STRONG`], [`MAP_LINKED`]).
const MAP_EDGE_MIN: u8 = 2;

/// Canny 경계 검출. `cv2.Canny(src, low, high, apertureSize=3, L2gradient=l2_gradient)`와 같은 화소를 고른다.
///
/// 받는 것
/// - `src`: 8비트 회색 영상. 미리 흐리지 않는다(잡음 제거는 부르는 쪽이 먼저 한다).
/// - `low`, `high`: 이력 문턱 두 개. 0 이상의 유한한 수여야 한다. `low > high`로 주면 OpenCV처럼 맞바꿔 쓴다.
///   L1에서는 소수점 아래를 버린 정수와 `|dx| + |dy|`(0 ~ 2040)를 견주고, L2에서는 문턱을
///   32767 이하로 자른 뒤 제곱해 소수점 아래를 버린 값과 `dx² + dy²`를 견준다.
/// - `l2_gradient`: `false`면 L1 크기 `|dx| + |dy|`, `true`면 L2 크기.
///
/// 돌려주는 것: `src`와 크기가 같은 마스크. 경계 화소는 1, 나머지는 0이다(OpenCV의 255를 1로 적는다).
///
/// 오류
/// - 폭이나 높이가 0이면 [`EdgeError::EmptyImage`], 자료 길이가 `w * h`와 다르면 [`EdgeError::BadBuffer`].
/// - 문턱이 NaN, 무한대, 음수면 [`EdgeError::BadThreshold`]. (OpenCV는 음수를 0과 같게 다루고,
///   L1에서 2^31 이상의 문턱·무한대·NaN은 정수 변환이 넘쳐 엉뚱한 결과를 낸다. 여기서는 2^31 이상의
///   유한한 문턱을 "아주 큰 문턱"으로 다뤄 경계가 하나도 나오지 않는다.)
/// - 영상이 너무 커서 테두리를 붙인 지도의 크기를 셀 수 없으면 [`EdgeError::TooLarge`].
pub fn canny(src: &Gray8, low: f64, high: f64, l2_gradient: bool) -> Result<Mask, EdgeError> {
    gradient_edges(src, low, high, l2_gradient, GradientOperator::Sobel)
}

/// 기울기 방향의 비최대 억제와 이력 문턱에 전달할 응답.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum GradientOperator {
    Sobel,
    Scharr,
    Farid,
    Morphological,
}

pub fn gradient_edges(
    src: &Gray8,
    low: f64,
    high: f64,
    l2_gradient: bool,
    operator: GradientOperator,
) -> Result<Mask, EdgeError> {
    check_image(src)?;
    let (low, high) = integer_thresholds(low, high, l2_gradient)?;
    let (w, h) = (src.w, src.h);
    // 지도와 크기 행에는 사방으로 한 화소씩 테두리를 붙여 이웃을 볼 때 범위 검사가 필요 없게 한다.
    let map_w = w.checked_add(2).ok_or(EdgeError::TooLarge)?;
    let map_len = h
        .checked_add(2)
        .and_then(|map_h| map_h.checked_mul(map_w))
        .ok_or(EdgeError::TooLarge)?;
    let mut map = vec![MAP_NOT_EDGE; map_len];

    suppress_non_maxima(src, low, high, l2_gradient, operator, map_w, &mut map);
    link_edges(&mut map, map_w, w, h);

    let mut out = vec![0u8; src.data.len()];
    let map_rows = map.chunks_exact(map_w).skip(1);
    for (out_row, map_row) in out.chunks_exact_mut(w).zip(map_rows) {
        for (o, &m) in out_row.iter_mut().zip(&map_row[1..=w]) {
            *o = u8::from(m >= MAP_EDGE_MIN);
        }
    }
    Ok(Image { w, h, data: out })
}

/// 두 문턱을 OpenCV와 같은 방법으로 크기 지도와 견줄 정수로 바꾼다. `(low, high)`를 돌려준다.
fn integer_thresholds(low: f64, high: f64, l2_gradient: bool) -> Result<(i32, i32), EdgeError> {
    let usable = |t: f64| t.is_finite() && t >= 0.0;
    if !usable(low) || !usable(high) {
        return Err(EdgeError::BadThreshold);
    }
    let (mut low, mut high) = if low > high { (high, low) } else { (low, high) };
    if l2_gradient {
        low = low.min(L2_THRESHOLD_CAP);
        high = high.min(L2_THRESHOLD_CAP);
        low *= low;
        high *= high;
    }
    // `as i32`는 범위를 넘는 값을 i32 끝값으로 자른다(L1의 아주 큰 문턱).
    Ok((low.floor() as i32, high.floor() as i32))
}

/// 비최대 억제에 쓰는 크기 행 셋(위, 가운데, 아래). 각 행은 양 끝에 0을 하나씩 붙여 길이가 `w + 2`다.
struct MagnitudeRows<'a> {
    prev: &'a [i32],
    cur: &'a [i32],
    next: &'a [i32],
}

/// 1~3단계: 행마다 Sobel과 크기를 구하고 비최대 억제를 해 지도에 후보·강한 경계를 적는다.
fn suppress_non_maxima(
    src: &Gray8,
    low: i32,
    high: i32,
    l2_gradient: bool,
    operator: GradientOperator,
    map_w: usize,
    map: &mut [u8],
) {
    let (w, h) = (src.w, src.h);
    let magnitude_row = if l2_gradient {
        magnitude_l2_squared_row
    } else {
        magnitude_l1_row
    };
    let mut scratch = SobelScratch::new(w);
    // 가운데 행과 아래 행의 기울기, 위·가운데·아래 행의 크기를 돌려 쓴다.
    let (mut dx_cur, mut dy_cur) = (vec![0i16; w], vec![0i16; w]);
    let (mut dx_next, mut dy_next) = (vec![0i16; w], vec![0i16; w]);
    let mut mag_prev = vec![0i32; map_w];
    let mut mag_cur = vec![0i32; map_w];
    let mut mag_next = vec![0i32; map_w];

    // 맨 위 행: 위쪽 이웃은 자기 자신(복제), 아래쪽 이웃은 1번 행(높이가 1이면 자기 자신).
    let mut response_row = |y: usize, dx: &mut [i16], dy: &mut [i16], mag: &mut [i32]| {
        let above = src.row(y.saturating_sub(1));
        let row = src.row(y);
        let below = src.row((y + 1).min(h - 1));
        match operator {
            GradientOperator::Sobel | GradientOperator::Morphological => {
                sobel_row(above, row, below, &mut scratch, dx, dy);
            }
            GradientOperator::Scharr => {
                for x in 0..w {
                    let l = x.saturating_sub(1);
                    let r = (x + 1).min(w - 1);
                    let diff = |a: u8, b: u8| i16::from(a) - i16::from(b);
                    // 계단 응답을 기존 Sobel의 단위로 맞춘다.
                    dx[x] = (3 * (diff(above[r], above[l]) + diff(below[r], below[l]))
                        + 10 * diff(row[r], row[l]))
                        / 4;
                    dy[x] = (3 * (diff(below[l], above[l]) + diff(below[r], above[r]))
                        + 10 * diff(below[x], above[x]))
                        / 4;
                }
            }
            GradientOperator::Farid => farid_row(src, y, dx, dy),
        }
        if operator == GradientOperator::Morphological {
            for (x, strength) in mag.iter_mut().enumerate() {
                let l = x.saturating_sub(1);
                let r = (x + 1).min(w - 1);
                let (mut min, mut max) = (255, 0);
                for v in [&above[l..=r], &row[l..=r], &below[l..=r]]
                    .into_iter()
                    .flatten()
                {
                    min = min.min(*v);
                    max = max.max(*v);
                }
                let range = 4 * i32::from(max - min);
                *strength = if l2_gradient { range * range } else { range };
            }
        } else {
            magnitude_row(dx, dy, mag);
        }
    };
    response_row(0, &mut dx_cur, &mut dy_cur, &mut mag_cur[1..=w]);
    for (y, map_row) in map.chunks_exact_mut(map_w).skip(1).take(h).enumerate() {
        if y + 1 < h {
            response_row(y + 1, &mut dx_next, &mut dy_next, &mut mag_next[1..=w]);
        } else {
            // 맨 아래 행의 아래쪽 이웃은 0이다.
            mag_next.fill(0);
        }
        let rows = MagnitudeRows {
            prev: &mag_prev,
            cur: &mag_cur,
            next: &mag_next,
        };
        suppress_row(&rows, &dx_cur, &dy_cur, low, high, &mut map_row[1..=w]);

        std::mem::swap(&mut mag_prev, &mut mag_cur);
        std::mem::swap(&mut mag_cur, &mut mag_next);
        std::mem::swap(&mut dx_cur, &mut dx_next);
        std::mem::swap(&mut dy_cur, &mut dy_next);
    }
}

/// Farid–Simoncelli (2004), 표 I의 5탭 평활·미분 필터. Sobel과 같은 선형 램프 단위로 환산한다.
fn farid_row(src: &Gray8, y: usize, dx: &mut [i16], dy: &mut [i16]) {
    const P: [f64; 5] = [0.037659, 0.249153, 0.426375, 0.249153, 0.037659];
    const D: [f64; 5] = [-0.109604, -0.276691, 0.0, 0.276691, 0.109604];
    let rows =
        std::array::from_fn::<_, 5, _>(|i| src.row((y + i).saturating_sub(2).min(src.h - 1)));
    for x in 0..src.w {
        let mut gx = 0.0;
        let mut gy = 0.0;
        for (j, row) in rows.iter().enumerate() {
            let mut smooth = 0.0;
            let mut deriv = 0.0;
            for i in 0..5 {
                let v = f64::from(row[(x + i).saturating_sub(2).min(src.w - 1)]);
                smooth += P[i] * v;
                deriv += D[i] * v;
            }
            gx += P[j] * deriv;
            gy += D[j] * smooth;
        }
        dx[x] = (8.0 * gx).round() as i16;
        dy[x] = (8.0 * gy).round() as i16;
    }
}

/// 한 행의 비최대 억제. `out[x]`에 후보(0), 경계 아님(1), 강한 경계(2)를 적는다.
///
/// `mag`의 세 행은 좌우 테두리를 포함해 길이가 `out.len() + 2`다.
fn suppress_row(
    mag: &MagnitudeRows<'_>,
    dx: &[i16],
    dy: &[i16],
    low: i32,
    high: i32,
    out: &mut [u8],
) {
    // 크기 행은 테두리 때문에 한 칸 밀려 있다: 화소 x의 왼쪽·가운데·오른쪽이 창의 0·1·2번이다.
    let windows = mag
        .prev
        .windows(3)
        .zip(mag.cur.windows(3))
        .zip(mag.next.windows(3));
    let gradients = dx.iter().zip(dy);
    for ((o, ((prev, cur), next)), (&gx, &gy)) in out.iter_mut().zip(windows).zip(gradients) {
        // 먼저 "경계 아님"으로 적어 두고, 아래 조건을 모두 지난 화소만 고쳐 적는다.
        *o = MAP_NOT_EDGE;
        // 창의 길이는 항상 3이라 이 무늬는 늘 맞는다(맞지 않으면 그 화소는 "경계 아님"으로 남는다).
        let &[left, m, right] = cur else { continue };
        // 잡음을 줄인 영상에서는 대부분의 화소가 여기서 걸러진다.
        if m <= low {
            continue;
        }
        let (&[up_left, up, up_right], &[down_left, down, down_right]) = (prev, next) else {
            continue;
        };
        // 낮은 문턱을 넘은 화소는 세 방향의 조건을 모두 계산한 뒤 논리 연산으로 고른다. 잡음이 많은
        // 영상에서는 방향이 화소마다 달라 조건 분기가 잘 맞지 않으므로 갈림 없이 쓴 것이다(결과는 같다).
        let (gx, gy) = (i32::from(gx), i32::from(gy));
        let x = gx.abs();
        let y = gy.abs() << DIRECTION_SHIFT;
        let tg22x = x * TG22;
        let tg67x = tg22x + (x << (DIRECTION_SHIFT + 1));
        // tg22x <= tg67x 이므로 가로와 세로가 함께 참일 수는 없다. 둘 다 아니면 대각이다.
        let is_horizontal = y < tg22x;
        let is_vertical = y > tg67x;
        let is_diagonal = !(is_horizontal | is_vertical);
        // 대각: 부호가 다르면 오른쪽 위·왼쪽 아래, 같으면 왼쪽 위·오른쪽 아래와 견준다.
        let signs_differ = (gx ^ gy) < 0;

        let horizontal_max = (m > left) & (m >= right);
        let vertical_max = (m > up) & (m >= down);
        let anti_diagonal_max = (m > up_right) & (m > down_left);
        let main_diagonal_max = (m > up_left) & (m > down_right);
        let diagonal_max = (signs_differ & anti_diagonal_max) | (!signs_differ & main_diagonal_max);
        let keep = (is_horizontal & horizontal_max)
            | (is_vertical & vertical_max)
            | (is_diagonal & diagonal_max);
        // 남지 못하면 1(경계 아님), 남고 높은 문턱을 넘으면 2(강한 경계), 남았지만 못 넘으면 0(후보).
        let strong = keep & (m > high);
        *o = u8::from(!keep) * MAP_NOT_EDGE + u8::from(strong) * MAP_STRONG;
    }
}

/// 4단계: 강한 경계에서 8이웃으로 이어진 후보를 모두 경계로 올린다.
///
/// 지도를 한 번 훑으며 강한 경계를 만날 때마다 거기서 이어진 후보를 끝까지 따라간다.
/// 올라간 후보는 [`MAP_LINKED`]로 적어 두므로 훑을 때 다시 살피지 않는다(화소마다 이웃을 한 번만 본다).
fn link_edges(map: &mut [u8], map_w: usize, w: usize, h: usize) {
    let mut stack: Vec<usize> = Vec::new();
    for y in 0..h {
        let start = (y + 1) * map_w + 1;
        for i in start..start + w {
            if map[i] != MAP_STRONG {
                continue;
            }
            promote_neighbours(map, map_w, i, &mut stack);
            while let Some(j) = stack.pop() {
                promote_neighbours(map, map_w, j, &mut stack);
            }
        }
    }
}

/// 지도 위치 `i`(테두리가 아닌 안쪽 화소)의 8이웃 가운데 후보를 경계로 바꾸고 쌓아 둔다.
fn promote_neighbours(map: &mut [u8], map_w: usize, i: usize, stack: &mut Vec<usize>) {
    let up = i - map_w;
    let down = i + map_w;
    for j in [up - 1, up, up + 1, i - 1, i + 1, down - 1, down, down + 1] {
        if map[j] == MAP_CANDIDATE {
            map[j] = MAP_LINKED;
            stack.push(j);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sobel::{magnitude_l1, magnitude_l2_squared, sobel_3x3};

    /// 테스트용 고정 시드 난수(xorshift64).
    struct TestRng(u64);

    impl TestRng {
        fn next(&mut self) -> u64 {
            self.0 ^= self.0 << 13;
            self.0 ^= self.0 >> 7;
            self.0 ^= self.0 << 17;
            self.0
        }
    }

    /// 덩어리 무늬에 잡음을 얹은 영상. 평평한 곳, 계단, 잡음이 섞여 여러 방향의 경계가 나온다.
    fn blocky_image(w: usize, h: usize, seed: u64, block: usize, noise: u64) -> Gray8 {
        let mut rng = TestRng(seed | 1);
        let (bw, bh) = (w.div_ceil(block), h.div_ceil(block));
        let levels: Vec<u64> = (0..bw * bh)
            .map(|_| 30 + (rng.next() >> 40) % 180)
            .collect();
        let mut img: Gray8 = Image::new(w, h);
        for y in 0..h {
            for x in 0..w {
                let base = levels[(y / block) * bw + x / block];
                let n = if noise > 0 {
                    (rng.next() >> 40) % noise
                } else {
                    0
                };
                img.set(x, y, (base + n).min(255) as u8);
            }
        }
        img
    }

    /// 공개된 Sobel 함수로 전체 영상을 한꺼번에 계산하는 느린 Canny. 행을 돌려 쓰는 본 구현과 견준다.
    fn canny_slow(src: &Gray8, low: f64, high: f64, l2: bool) -> Vec<u8> {
        let (low, high) = integer_thresholds(low, high, l2).unwrap();
        let (w, h) = (src.w as i64, src.h as i64);
        let (dx, dy) = sobel_3x3(src).unwrap();
        let mag = if l2 {
            magnitude_l2_squared(&dx, &dy)
        } else {
            magnitude_l1(&dx, &dy)
        }
        .unwrap();
        let m_at = |x: i64, y: i64| -> i32 {
            if x < 0 || y < 0 || x >= w || y >= h {
                0
            } else {
                mag.get(x as usize, y as usize)
            }
        };
        // 0: 탈락, 1: 후보, 2: 강한 경계
        let mut state = vec![0u8; src.data.len()];
        for y in 0..h {
            for x in 0..w {
                let m = m_at(x, y);
                if m <= low {
                    continue;
                }
                let gx = i64::from(dx.get(x as usize, y as usize));
                let gy = i64::from(dy.get(x as usize, y as usize));
                // tan(22.5°) = sqrt(2) - 1, tan(67.5°) = sqrt(2) + 1 을 OpenCV와 같은 고정 소수점으로.
                let ay = gy.abs() * 32768;
                let t22 = gx.abs() * 13573;
                let t67 = t22 + gx.abs() * 65536;
                let keep = if ay < t22 {
                    m > m_at(x - 1, y) && m >= m_at(x + 1, y)
                } else if ay > t67 {
                    m > m_at(x, y - 1) && m >= m_at(x, y + 1)
                } else {
                    let s = if (gx < 0) != (gy < 0) { -1 } else { 1 };
                    m > m_at(x - s, y - 1) && m > m_at(x + s, y + 1)
                };
                if keep {
                    state[(y * w + x) as usize] = if m > high { 2 } else { 1 };
                }
            }
        }
        // 강한 경계에서 번져 나간다.
        let mut queue: Vec<(i64, i64)> = Vec::new();
        for y in 0..h {
            for x in 0..w {
                if state[(y * w + x) as usize] == 2 {
                    queue.push((x, y));
                }
            }
        }
        while let Some((x, y)) = queue.pop() {
            for (nx, ny) in (-1..=1).flat_map(|oy| (-1..=1).map(move |ox| (x + ox, y + oy))) {
                if nx < 0 || ny < 0 || nx >= w || ny >= h {
                    continue;
                }
                let k = (ny * w + nx) as usize;
                if state[k] == 1 {
                    state[k] = 2;
                    queue.push((nx, ny));
                }
            }
        }
        state.iter().map(|&s| u8::from(s == 2)).collect()
    }

    #[test]
    fn vertical_step_gives_one_pixel_line() {
        // 왼쪽 8열은 0, 오른쪽 8열은 255: 크기 1020이 x = 7, 8 두 열에 나오고,
        // 가로 방향 규칙(m > 왼쪽, m >= 오른쪽)으로 왼쪽 열(x = 7)만 남는다.
        let mut src: Gray8 = Image::new(16, 6);
        for y in 0..6 {
            for x in 8..16 {
                src.set(x, y, 255);
            }
        }
        for l2 in [false, true] {
            let edges = canny(&src, 50.0, 150.0, l2).unwrap();
            assert_eq!((edges.w, edges.h), (16, 6));
            for y in 0..6 {
                for x in 0..16 {
                    assert_eq!(edges.get(x, y), u8::from(x == 7), "({x}, {y}) l2={l2}");
                }
            }
        }
    }

    #[test]
    fn horizontal_step_gives_one_pixel_line() {
        // 위 4행은 0, 아래 4행은 200: 세로 방향 규칙(m > 위, m >= 아래)으로 위쪽 행(y = 3)만 남는다.
        let mut src: Gray8 = Image::new(9, 8);
        for y in 4..8 {
            for x in 0..9 {
                src.set(x, y, 200);
            }
        }
        let edges = canny(&src, 100.0, 300.0, false).unwrap();
        for y in 0..8 {
            for x in 0..9 {
                assert_eq!(edges.get(x, y), u8::from(y == 3), "({x}, {y})");
            }
        }
    }

    #[test]
    fn constant_image_has_no_edges() {
        let src: Gray8 = Image::filled(31, 17, 128);
        for l2 in [false, true] {
            let edges = canny(&src, 0.0, 0.0, l2).unwrap();
            assert!(edges.data.iter().all(|&v| v == 0));
        }
    }

    /// 마스크를 행마다 '0'/'1' 글자로 적는다(기대값을 눈으로 읽기 쉽게).
    fn rows_as_text(mask: &Mask) -> Vec<String> {
        mask.data
            .chunks_exact(mask.w)
            .map(|row| {
                row.iter()
                    .map(|&v| if v == 1 { '1' } else { '0' })
                    .collect()
            })
            .collect()
    }

    #[test]
    fn unlinked_weak_edge_is_dropped() {
        // 세로 계단 둘: x = 5|6 에서 0 -> 200 (L1 크기 800), x = 12|13 에서 200 -> 220 (크기 80).
        // 두 계단은 일곱 열 떨어져 있어 서로 이어지지 않는다.
        let mut src: Gray8 = Image::new(20, 6);
        for y in 0..6 {
            for x in 6..20 {
                src.set(x, y, if x < 13 { 200 } else { 220 });
            }
        }
        // 약한 계단(80)은 낮은 문턱 50은 넘지만 높은 문턱 400은 못 넘고, 강한 경계와 떨어져 있어 버려진다.
        let strong_only = canny(&src, 50.0, 400.0, false).unwrap();
        assert!(
            rows_as_text(&strong_only)
                .iter()
                .all(|r| r == "00000100000000000000")
        );
        // 높은 문턱을 60으로 낮추면 약한 계단도 스스로 강한 경계가 된다.
        let both = canny(&src, 50.0, 60.0, false).unwrap();
        assert!(
            rows_as_text(&both)
                .iter()
                .all(|r| r == "00000100000010000000")
        );
        // 낮은 문턱이 100이면 약한 계단은 후보도 되지 못한다.
        let cut = canny(&src, 100.0, 400.0, false).unwrap();
        assert_eq!(cut, strong_only);
    }

    #[test]
    fn weak_edge_linked_to_strong_edge_is_kept() {
        // 왼쪽 여섯 열은 0. 오른쪽은 위 여섯 행이 200, 아래 여섯 행이 20.
        // 세로 경계(x = 5)의 크기는 위쪽 800, 아래쪽 80이고, 오른쪽에는 200 -> 20의 가로 경계가 있다.
        // 아래 기대값은 cv2.Canny의 출력과 같다(손으로도 따라가 확인했다).
        let mut src: Gray8 = Image::new(12, 12);
        for y in 0..12 {
            for x in 6..12 {
                src.set(x, y, if y < 6 { 200 } else { 20 });
            }
        }
        // 아래쪽 약한 세로 경계(80)는 (6, 6)의 강한 경계와 대각으로 이어져 남는다.
        let linked = canny(&src, 50.0, 400.0, false).unwrap();
        let want_linked = [
            "000001000000",
            "000001000000",
            "000001000000",
            "000001000000",
            "000001000000",
            "000000111111",
            "000000100000",
            "000001000000",
            "000001000000",
            "000001000000",
            "000001000000",
            "000001000000",
        ];
        assert_eq!(rows_as_text(&linked), want_linked);
        // 낮은 문턱을 100으로 올리면 약한 세로 경계는 후보가 되지 못해 사라진다.
        let cut = canny(&src, 100.0, 400.0, false).unwrap();
        let mut want_cut = want_linked.map(String::from);
        for row in &mut want_cut[7..] {
            *row = "000000000000".to_string();
        }
        assert_eq!(rows_as_text(&cut), want_cut);
        // 가장 큰 크기가 1160이다. 강한 경계는 "크기 > 높은 문턱"이라 1160에서는 아무것도 남지 않고,
        // 1159에서는 그 화소가 강한 경계가 되어 이어진 화소가 모두 남는다.
        let none = canny(&src, 50.0, 1160.0, false).unwrap();
        assert!(none.data.iter().all(|&v| v == 0));
        assert_eq!(canny(&src, 50.0, 1159.0, false).unwrap(), linked);
    }

    #[test]
    fn swapped_thresholds_give_same_result() {
        let src = blocky_image(64, 48, 7, 8, 12);
        for l2 in [false, true] {
            let a = canny(&src, 40.0, 120.0, l2).unwrap();
            let b = canny(&src, 120.0, 40.0, l2).unwrap();
            assert_eq!(a, b);
            assert!(a.data.contains(&1), "경계가 하나는 나와야 한다");
        }
    }

    #[test]
    fn threshold_conversion_follows_opencv() {
        assert_eq!(integer_thresholds(10.0, 30.0, false), Ok((10, 30)));
        assert_eq!(integer_thresholds(30.0, 10.0, false), Ok((10, 30)));
        assert_eq!(integer_thresholds(12.7, 40.2, false), Ok((12, 40)));
        // L2: 제곱한 뒤 소수점 아래를 버린다. 12.7² = 161.29, 40.2² = 1616.04
        assert_eq!(integer_thresholds(12.7, 40.2, true), Ok((161, 1616)));
        assert_eq!(integer_thresholds(0.0, 0.0, true), Ok((0, 0)));
        // L2 문턱은 32767에서 잘린다.
        assert_eq!(
            integer_thresholds(1e9, 1e12, true),
            Ok((1_073_676_289, 1_073_676_289))
        );
        // L1의 아주 큰 문턱은 i32 끝값으로 잘린다.
        assert_eq!(integer_thresholds(5.0, 1e300, false), Ok((5, i32::MAX)));
        for bad in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY, -1.0, -0.001] {
            assert_eq!(
                integer_thresholds(bad, 10.0, false),
                Err(EdgeError::BadThreshold)
            );
            assert_eq!(
                integer_thresholds(10.0, bad, true),
                Err(EdgeError::BadThreshold)
            );
        }
    }

    #[test]
    fn huge_thresholds_give_no_edges() {
        let src = blocky_image(40, 30, 3, 5, 20);
        for l2 in [false, true] {
            let edges = canny(&src, 1e12, 1e15, l2).unwrap();
            assert!(edges.data.iter().all(|&v| v == 0), "l2={l2}");
        }
    }

    #[test]
    fn rejects_bad_inputs() {
        let empty = Gray8 {
            w: 0,
            h: 5,
            data: Vec::new(),
        };
        assert_eq!(
            canny(&empty, 10.0, 30.0, false).err(),
            Some(EdgeError::EmptyImage)
        );
        let short = Gray8 {
            w: 5,
            h: 5,
            data: vec![0; 24],
        };
        assert_eq!(
            canny(&short, 10.0, 30.0, false).err(),
            Some(EdgeError::BadBuffer {
                w: 5,
                h: 5,
                len: 24
            })
        );
        let ok: Gray8 = Image::new(5, 5);
        assert_eq!(
            canny(&ok, f64::NAN, 30.0, false).err(),
            Some(EdgeError::BadThreshold)
        );
        assert_eq!(
            canny(&ok, 10.0, -30.0, true).err(),
            Some(EdgeError::BadThreshold)
        );
        assert_eq!(
            canny(&ok, 10.0, f64::INFINITY, false).err(),
            Some(EdgeError::BadThreshold)
        );
    }

    #[test]
    fn matches_slow_whole_image_version() {
        let sizes = [
            (1, 1),
            (2, 2),
            (3, 1),
            (1, 3),
            (5, 5),
            (17, 9),
            (64, 48),
            (97, 61),
        ];
        let thresholds = [
            (0.0, 0.0),
            (10.0, 30.0),
            (50.0, 150.0),
            (30.0, 10.0),
            (12.7, 40.2),
        ];
        let mut edge_pixels = 0usize;
        for (i, &(w, h)) in sizes.iter().enumerate() {
            for (block, noise) in [(1, 0), (4, 0), (6, 25)] {
                // block 1은 화소마다 다른 값(순수 잡음)이다.
                let src = blocky_image(w, h, 0xC0FFEE + i as u64, block, noise);
                for &(low, high) in &thresholds {
                    for l2 in [false, true] {
                        let fast = canny(&src, low, high, l2).unwrap();
                        let slow = canny_slow(&src, low, high, l2);
                        assert_eq!(
                            fast.data, slow,
                            "{w}x{h} block={block} ({low}, {high}) l2={l2}"
                        );
                        edge_pixels += slow.iter().filter(|&&v| v == 1).count();
                    }
                }
            }
        }
        assert!(
            edge_pixels > 1000,
            "비교가 의미 있으려면 경계가 충분히 나와야 한다: {edge_pixels}"
        );
    }
}
