//! CLAHE(대비 제한 적응 히스토그램 평활화), 8비트 한 채널.
//!
//! OpenCV 4.13의 `cv::createCLAHE(clipLimit, Size(tilesX, tilesY))->apply(src)`와 같은 결과를 낸다
//! (이 PC의 `cv2.createCLAHE(...).apply(...)` 출력과 비교해 확인한다. `tests/reference.rs`).
//!
//! 고지: 이 파일은 OpenCV 4.13.0의 `modules/imgproc/src/clahe.cpp`(Apache License 2.0)가 하는 계산을
//! 따라 Rust로 다시 쓴 것이다. 원본의 저작권 표시와 바꾼 점은 crate의 `NOTICE.md`에 있다.
//!
//! 계산 순서
//! 1. 타일 크기 정하기: 폭이 `tiles_x`로, 높이가 `tiles_y`로 **둘 다** 나누어떨어지면 그대로 나눈다.
//!    하나라도 나누어떨어지지 않으면 오른쪽으로 `tiles_x - w % tiles_x`, 아래로 `tiles_y - h % tiles_y`
//!    화소만큼 영상을 넓힌 것으로 보고 나눈다(이미 나누어떨어지는 쪽도 타일 수만큼 넓어진다. OpenCV와 같다).
//!    넓힌 곳의 화소는 테두리 화소를 축으로 접은 값이다(BORDER_REFLECT_101).
//! 2. 타일마다 256칸 히스토그램을 만들고, `clip_limit > 0`이면 칸마다
//!    `max(1, floor(clip_limit * 타일 화소 수 / 256))`개를 넘는 몫을 잘라 모든 칸에 고르게 나눠 준다.
//!    256으로 나눈 나머지는 `max(256 / 나머지, 1)`칸 간격으로 앞에서부터 하나씩 준다.
//! 3. 누적합에 `255 / 타일 화소 수`를 곱해(32비트 실수) 가장 가까운 정수로 반올림한 것이 그 타일의 변환표다.
//! 4. 원래 크기의 화소마다 둘레 네 타일의 변환표 값을 타일 중심까지의 거리로 겹선형 보간한다.
//!    가중치와 보간은 OpenCV와 같은 순서의 32비트 실수 연산이고, 결과는 가장 가까운 정수로 반올림한다.
//!
//! 반올림은 OpenCV의 `saturate_cast<uchar>(float)`처럼 반(.5)을 짝수 쪽으로 보낸다.

use crate::{EdgeError, check_image};
use pg_img::{Gray8, Image};

/// 타일 수(`tiles_x * tiles_y`)의 상한. 변환표가 타일마다 256바이트라서 16 MiB를 넘지 않게 한다.
pub const MAX_TILES: u64 = 65_536;

/// 히스토그램 칸 수(8비트).
const HIST_SIZE: usize = 256;

/// CLAHE 대비 보정. `cv2.createCLAHE(clipLimit=clip_limit, tileGridSize=(tiles_x, tiles_y)).apply(src)`와 같다.
///
/// 받는 것
/// - `src`: 8비트 회색 영상.
/// - `clip_limit`: 대비 제한. 0 이상의 유한한 수. 클수록 대비를 더 세게 올린다.
///   0은 OpenCV처럼 "자르지 않음"(제한 없는 적응 히스토그램 평활화)이다.
/// - `tiles_x`, `tiles_y`: 가로·세로 타일 수. 둘 다 1 이상이고 곱이 [`MAX_TILES`] 이하여야 한다.
///   영상 크기가 타일 수로 나누어떨어지지 않아도 되고, 타일 수가 화소 수보다 많아도 된다.
///
/// 돌려주는 것: `src`와 크기가 같은 8비트 영상.
///
/// 오류
/// - 폭이나 높이가 0이면 [`EdgeError::EmptyImage`], 자료 길이가 `w * h`와 다르면 [`EdgeError::BadBuffer`].
/// - `clip_limit`이 NaN, 무한대, 음수면 [`EdgeError::BadClipLimit`]. (OpenCV는 음수를 0과 같게 다룬다.)
/// - 타일 수가 범위를 벗어나면 [`EdgeError::BadTileGrid`].
/// - 타일 하나의 화소 수가 `i32`를 넘으면 [`EdgeError::TooLarge`].
///
/// OpenCV와 다른 점: `clip_limit * 타일 화소 수 / 256`이 2^31 이상이면 OpenCV는 정수 변환이 넘쳐
/// 칸마다 1개로 자른 결과를 낸다. 여기서는 그런 값을 "아주 큰 제한"으로 다뤄 자르지 않은 결과를 낸다.
pub fn clahe(src: &Gray8, clip_limit: f64, tiles_x: u32, tiles_y: u32) -> Result<Gray8, EdgeError> {
    check_image(src)?;
    if !clip_limit.is_finite() || clip_limit < 0.0 {
        return Err(EdgeError::BadClipLimit);
    }
    let tile_count = u64::from(tiles_x) * u64::from(tiles_y);
    if tiles_x == 0 || tiles_y == 0 || tile_count > MAX_TILES {
        return Err(EdgeError::BadTileGrid { tiles_x, tiles_y });
    }
    let grid = TileGrid::new(src.w, src.h, tiles_x as usize, tiles_y as usize)?;
    let luts = tile_luts(src, &grid, clip_count(clip_limit, grid.area));
    Ok(interpolate(src, &grid, &luts))
}

/// 타일 나누기.
struct TileGrid {
    /// 가로 타일 수.
    tiles_x: usize,
    /// 세로 타일 수.
    tiles_y: usize,
    /// 타일 하나의 폭(화소).
    tile_w: usize,
    /// 타일 하나의 높이(화소).
    tile_h: usize,
    /// 타일 하나의 화소 수. `i32::MAX` 이하다.
    area: usize,
    /// 넓힌 가로 좌표 -> 원래 가로 좌표. 길이는 `tiles_x * tile_w`.
    x_map: Vec<usize>,
    /// 넓힌 세로 좌표 -> 원래 세로 좌표. 길이는 `tiles_y * tile_h`.
    y_map: Vec<usize>,
}

impl TileGrid {
    fn new(w: usize, h: usize, tiles_x: usize, tiles_y: usize) -> Result<Self, EdgeError> {
        let (ext_w, ext_h) = if w.is_multiple_of(tiles_x) && h.is_multiple_of(tiles_y) {
            (w, h)
        } else {
            // 한쪽이라도 나누어떨어지지 않으면 양쪽 모두 넓힌다(나누어떨어지는 쪽은 타일 수만큼).
            let ext_w = w
                .checked_add(tiles_x - w % tiles_x)
                .ok_or(EdgeError::TooLarge)?;
            let ext_h = h
                .checked_add(tiles_y - h % tiles_y)
                .ok_or(EdgeError::TooLarge)?;
            (ext_w, ext_h)
        };
        let tile_w = ext_w / tiles_x;
        let tile_h = ext_h / tiles_y;
        let area = tile_w
            .checked_mul(tile_h)
            .filter(|&a| i32::try_from(a).is_ok())
            .ok_or(EdgeError::TooLarge)?;
        Ok(TileGrid {
            tiles_x,
            tiles_y,
            tile_w,
            tile_h,
            area,
            x_map: (0..ext_w).map(|x| reflect101(x, w)).collect(),
            y_map: (0..ext_h).map(|y| reflect101(y, h)).collect(),
        })
    }
}

/// OpenCV `borderInterpolate(p, len, BORDER_REFLECT_101)`의 `p >= 0`인 경우.
///
/// 범위를 벗어난 좌표를 끝 화소를 축으로 접는다(`... 2 1 | 0 1 2 ... n-1 | n-2 n-3 ...`, 끝 화소는
/// 되풀이하지 않는다). 넓히는 양이 영상보다 크면 여러 번 접히므로 주기 `2 * (len - 1)`로 계산한다.
fn reflect101(p: usize, len: usize) -> usize {
    if len == 1 {
        return 0;
    }
    let period = 2 * (len - 1);
    let q = p % period;
    if q < len { q } else { period - q }
}

/// 히스토그램 한 칸에 남길 수 있는 화소 수. 0이면 자르지 않는다.
fn clip_count(clip_limit: f64, area: usize) -> i64 {
    if clip_limit > 0.0 {
        // OpenCV: static_cast<int>(clipLimit * tileSizeTotal / histSize), 그리고 1 이상으로.
        // `as i64`는 소수점 아래를 버리고, 너무 큰 값은 끝값으로 자른다.
        let count = (clip_limit * area as f64 / HIST_SIZE as f64) as i64;
        count.max(1)
    } else {
        0
    }
}

/// OpenCV `saturate_cast<uchar>(float)`: 가장 가까운 정수로(반은 짝수로) 반올림하고 0~255로 자른다.
///
/// `0 <= v < 2^23`에서는 `2^23`을 더했다 빼면 덧셈의 반올림(가장 가까운 값, 반은 짝수)이 곧 정수 반올림이다.
/// 그 밖의 값(음수, 아주 큰 값, NaN)은 어차피 0이나 255로 잘린다.
#[inline]
fn round_saturate_u8(v: f32) -> u8 {
    const TWO_POW_23: f32 = 8_388_608.0;
    let rounded = (v + TWO_POW_23) - TWO_POW_23;
    (rounded as i32).clamp(0, 255) as u8
}

/// 모든 타일의 변환표를 만든다. 타일 `(tx, ty)`의 표는 `luts[ty * tiles_x + tx]`다.
fn tile_luts(src: &Gray8, grid: &TileGrid, clip: i64) -> Vec<[u8; HIST_SIZE]> {
    let w = src.w;
    // OpenCV: lutScale = static_cast<float>(histSize - 1) / tileSizeTotal
    let lut_scale = 255.0f32 / grid.area as f32;
    let mut luts = vec![[0u8; HIST_SIZE]; grid.tiles_x * grid.tiles_y];
    for (index, lut) in luts.iter_mut().enumerate() {
        let x0 = (index % grid.tiles_x) * grid.tile_w;
        let y0 = (index / grid.tiles_x) * grid.tile_h;
        let x1 = x0 + grid.tile_w;

        let mut hist = [0u32; HIST_SIZE];
        for &sy in &grid.y_map[y0..y0 + grid.tile_h] {
            let row = src.row(sy);
            if x1 <= w {
                // 원래 영상 안쪽: 화소가 이어져 있다.
                for &v in &row[x0..x1] {
                    hist[usize::from(v)] += 1;
                }
            } else {
                for &sx in &grid.x_map[x0..x1] {
                    hist[usize::from(row[sx])] += 1;
                }
            }
        }
        lut_from_histogram(&hist, clip, lut_scale, lut);
    }
    luts
}

/// 히스토그램을 자르고 다시 나눠 준 뒤 누적합으로 변환표를 만든다.
fn lut_from_histogram(
    hist: &[u32; HIST_SIZE],
    clip: i64,
    lut_scale: f32,
    lut: &mut [u8; HIST_SIZE],
) {
    let mut bins = [0i64; HIST_SIZE];
    for (b, &count) in bins.iter_mut().zip(hist) {
        *b = i64::from(count);
    }
    if clip > 0 {
        // 칸마다 clip을 넘는 몫을 모은다.
        let mut clipped = 0i64;
        for b in &mut bins {
            if *b > clip {
                clipped += *b - clip;
                *b = clip;
            }
        }
        // 모은 것을 모든 칸에 고르게 나눠 주고,
        let batch = clipped / HIST_SIZE as i64;
        let mut residual = clipped - batch * HIST_SIZE as i64;
        for b in &mut bins {
            *b += batch;
        }
        // 나머지는 일정한 간격으로 앞에서부터 하나씩 준다.
        if residual != 0 {
            let step = (HIST_SIZE as i64 / residual).max(1) as usize;
            let mut i = 0;
            while i < HIST_SIZE && residual > 0 {
                bins[i] += 1;
                i += step;
                residual -= 1;
            }
        }
    }
    let mut sum = 0i64;
    for (out, &b) in lut.iter_mut().zip(&bins) {
        sum += b;
        // OpenCV: saturate_cast<uchar>(sum * lutScale), 정수 합을 float로 바꿔 float끼리 곱한다.
        *out = round_saturate_u8(sum as f32 * lut_scale);
    }
}

/// 한 축(가로 또는 세로)의 보간 정보: 좌표마다 앞뒤 두 타일 번호와 가중치.
struct AxisWeights {
    /// 앞 타일 번호.
    first: Vec<usize>,
    /// 뒤 타일 번호.
    second: Vec<usize>,
    /// 뒤 타일의 가중치(OpenCV의 `xa`, `ya`).
    weight_second: Vec<f32>,
    /// 앞 타일의 가중치(OpenCV의 `xa1`, `ya1`). `1 - weight_second`.
    weight_first: Vec<f32>,
}

/// 좌표 `0..n`에 대해 타일 중심 기준의 보간 가중치를 구한다(OpenCV와 같은 32비트 연산 순서).
fn axis_weights(n: usize, tile_size: usize, tiles: usize) -> AxisWeights {
    let inv = 1.0f32 / tile_size as f32;
    let mut axis = AxisWeights {
        first: Vec::with_capacity(n),
        second: Vec::with_capacity(n),
        weight_second: Vec::with_capacity(n),
        weight_first: Vec::with_capacity(n),
    };
    let last = (tiles - 1) as i64;
    for i in 0..n {
        // 타일 중심이 정수가 되는 좌표: 화소 i는 (i / 타일 크기 - 0.5)번째 타일 중심에 있다.
        let position = i as f32 * inv - 0.5;
        let floor = position.floor();
        let a = position - floor;
        let tile = floor as i64;
        axis.first.push(tile.clamp(0, last) as usize);
        axis.second.push((tile + 1).clamp(0, last) as usize);
        axis.weight_second.push(a);
        axis.weight_first.push(1.0 - a);
    }
    axis
}

/// 가로 방향으로 앞뒤 타일이 같은 화소들의 구간 `start..end`.
struct ColumnRun {
    start: usize,
    end: usize,
    first: usize,
    second: usize,
}

/// 가로 좌표를 앞뒤 타일 번호가 같은 구간으로 묶는다.
fn column_runs(axis: &AxisWeights) -> Vec<ColumnRun> {
    let mut runs: Vec<ColumnRun> = Vec::new();
    for (x, (&first, &second)) in axis.first.iter().zip(&axis.second).enumerate() {
        match runs.last_mut() {
            Some(run) if run.first == first && run.second == second => run.end = x + 1,
            _ => runs.push(ColumnRun {
                start: x,
                end: x + 1,
                first,
                second,
            }),
        }
    }
    runs
}

/// 화소마다 둘레 네 타일의 변환표 값을 겹선형 보간해 출력 영상을 만든다.
fn interpolate(src: &Gray8, grid: &TileGrid, luts: &[[u8; HIST_SIZE]]) -> Gray8 {
    let (w, h) = (src.w, src.h);
    let xs = axis_weights(w, grid.tile_w, grid.tiles_x);
    let ys = axis_weights(h, grid.tile_h, grid.tiles_y);
    let runs = column_runs(&xs);
    let mut out = vec![0u8; src.data.len()];

    let rows = src.data.chunks_exact(w).zip(out.chunks_exact_mut(w));
    for (y, (src_row, out_row)) in rows.enumerate() {
        let upper = &luts[ys.first[y] * grid.tiles_x..][..grid.tiles_x];
        let lower = &luts[ys.second[y] * grid.tiles_x..][..grid.tiles_x];
        let (ya, ya1) = (ys.weight_second[y], ys.weight_first[y]);
        for run in &runs {
            let (lut11, lut12) = (&upper[run.first], &upper[run.second]);
            let (lut21, lut22) = (&lower[run.first], &lower[run.second]);
            let span = run.start..run.end;
            let pixels = out_row[span.clone()].iter_mut().zip(&src_row[span.clone()]);
            let weights = xs.weight_second[span.clone()]
                .iter()
                .zip(&xs.weight_first[span]);
            for ((o, &v), (&xa, &xa1)) in pixels.zip(weights) {
                let v = usize::from(v);
                // OpenCV와 같은 묶음 순서: (위 왼쪽*xa1 + 위 오른쪽*xa)*ya1 + (아래 왼쪽*xa1 + 아래 오른쪽*xa)*ya
                let res = (f32::from(lut11[v]) * xa1 + f32::from(lut12[v]) * xa) * ya1
                    + (f32::from(lut21[v]) * xa1 + f32::from(lut22[v]) * xa) * ya;
                *o = round_saturate_u8(res);
            }
        }
    }
    Image { w, h, data: out }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rounding_matches_round_ties_even() {
        // 1/64 간격으로 0 ~ 300, 그리고 반(.5) 값들.
        for k in 0..=(300 * 64) {
            let v = k as f32 / 64.0;
            let want = (v.round_ties_even() as i32).clamp(0, 255) as u8;
            assert_eq!(round_saturate_u8(v), want, "v = {v}");
        }
        assert_eq!(round_saturate_u8(0.5), 0);
        assert_eq!(round_saturate_u8(1.5), 2);
        assert_eq!(round_saturate_u8(2.5), 2);
        assert_eq!(round_saturate_u8(127.5), 128);
        assert_eq!(round_saturate_u8(254.5), 254);
        assert_eq!(round_saturate_u8(255.4), 255);
        assert_eq!(round_saturate_u8(255.5), 255);
        assert_eq!(round_saturate_u8(1.0e9), 255);
        assert_eq!(round_saturate_u8(-0.4), 0);
        assert_eq!(round_saturate_u8(-3.0), 0);
        assert_eq!(round_saturate_u8(f32::NAN), 0);
        // 반 바로 아래·위의 값은 반올림 방향이 갈린다.
        assert_eq!(round_saturate_u8(f32::from_bits(2.5f32.to_bits() - 1)), 2);
        assert_eq!(round_saturate_u8(f32::from_bits(2.5f32.to_bits() + 1)), 3);
        assert_eq!(round_saturate_u8(f32::from_bits(3.5f32.to_bits() - 1)), 3);
    }

    #[test]
    fn reflect101_matches_opencv_loop() {
        // cv::borderInterpolate의 반복문을 그대로 옮긴 것과 견준다.
        fn by_loop(p: usize, len: usize) -> usize {
            if len == 1 {
                return 0;
            }
            let (mut p, len) = (p as i64, len as i64);
            while p < 0 || p >= len {
                p = if p < 0 { -p } else { 2 * len - 2 - p };
            }
            p as usize
        }
        for len in 1..=9 {
            for p in 0..60 {
                assert_eq!(reflect101(p, len), by_loop(p, len), "p={p} len={len}");
            }
        }
        let folded: Vec<usize> = (0..9).map(|p| reflect101(p, 3)).collect();
        assert_eq!(folded, vec![0, 1, 2, 1, 0, 1, 2, 1, 0]);
        let folded: Vec<usize> = (5..9).map(|p| reflect101(p, 5)).collect();
        assert_eq!(folded, vec![3, 2, 1, 0]);
    }

    #[test]
    fn tile_grid_extends_both_axes_when_either_does_not_divide() {
        // 둘 다 나누어떨어진다: 넓히지 않는다.
        let g = TileGrid::new(640, 480, 8, 8).unwrap();
        assert_eq!((g.tile_w, g.tile_h, g.area), (80, 60, 4800));
        assert_eq!((g.x_map.len(), g.y_map.len()), (640, 480));
        // 높이만 나누어떨어지지 않는다: 폭도 타일 수(8)만큼 넓어진다.
        let g = TileGrid::new(1000, 333, 8, 8).unwrap();
        assert_eq!((g.tile_w, g.tile_h), (126, 42));
        assert_eq!((g.x_map.len(), g.y_map.len()), (1008, 336));
        assert_eq!(&g.x_map[998..1003], &[998, 999, 998, 997, 996]);
        assert_eq!(&g.y_map[331..336], &[331, 332, 331, 330, 329]);
        // 타일이 화소보다 많다: 타일 하나가 1화소가 된다.
        let g = TileGrid::new(5, 5, 8, 8).unwrap();
        assert_eq!((g.tile_w, g.tile_h, g.area), (1, 1, 1));
        assert_eq!(g.x_map, vec![0, 1, 2, 3, 4, 3, 2, 1]);
    }

    #[test]
    fn clip_count_follows_opencv() {
        assert_eq!(clip_count(0.0, 4800), 0);
        assert_eq!(clip_count(2.0, 4800), 37); // 2 * 4800 / 256 = 37.5
        assert_eq!(clip_count(40.0, 4800), 750);
        assert_eq!(clip_count(0.5, 64), 1); // 0.125 -> 0 -> 1 이상으로
        assert_eq!(clip_count(1e-9, 4800), 1);
        assert_eq!(clip_count(1e300, 4800), i64::MAX);
    }

    #[test]
    fn constant_image() {
        let src: Gray8 = Image::filled(16, 16, 100);
        // 자르지 않으면 누적 비율이 1이라 255가 된다.
        let out = clahe(&src, 0.0, 2, 2).unwrap();
        assert!(out.data.iter().all(|&v| v == 255));
        // 타일 8x8 = 64화소, clip 4.0 -> 칸마다 1개. 넘친 63개는 4칸 간격으로 0, 4, ..., 248번 칸에 하나씩.
        // 100번 칸까지의 누적합 = 26(0..=100의 4의 배수) + 1 = 27, 27 * 255 / 64 = 107.58 -> 108
        let out = clahe(&src, 4.0, 2, 2).unwrap();
        assert!(out.data.iter().all(|&v| v == 108), "{:?}", &out.data[..4]);
        // 타일 16x16 = 256화소, clip 40 -> 칸마다 40개. 넘친 216개는 0..216번 칸에 하나씩.
        // 누적합 = 100 + 41 = 141, 141 * 255 / 256 = 140.45 -> 140
        let out = clahe(&src, 40.0, 1, 1).unwrap();
        assert!(out.data.iter().all(|&v| v == 140), "{:?}", &out.data[..4]);
    }

    #[test]
    fn largest_residual_is_fully_redistributed() {
        // 257x1 = 257화소: 값 10이 256개, 값 254가 1개. 타일 하나, clip 1.0 -> 칸마다 1개.
        // 10번 칸에서 넘친 255개는 256으로 나눈 나머지가 255라서 0..=254번 칸에 하나씩 간다.
        // 254번 칸까지의 누적합 = 255(나눠 준 것) + 1(10번 칸) + 1(254번 칸) = 257 -> 255
        // 10번 칸까지의 누적합 = 11 + 1 = 12, 12 * 255 / 257 = 11.9 -> 12   (cv2 출력과 같다)
        let mut data = vec![10u8; 257];
        data[100] = 254;
        let src = Gray8::from_vec(257, 1, data).unwrap();
        let out = clahe(&src, 1.0, 1, 1).unwrap();
        for (x, &v) in out.data.iter().enumerate() {
            assert_eq!(v, if x == 100 { 255 } else { 12 }, "x = {x}");
        }
    }

    #[test]
    fn lut_rounds_half_to_even() {
        // 17x6 = 102화소, 값이 모두 다르다(0..=101). 타일 하나, 자르지 않음.
        // 변환표[k] = (k + 1) * 255 / 102 = (k + 1) * 2.5 를 반은 짝수로 반올림한 값. (cv2 출력과 같다)
        let src = Gray8::from_vec(17, 6, (0..102).collect()).unwrap();
        let out = clahe(&src, 0.0, 1, 1).unwrap();
        assert_eq!(&out.data[..8], &[2, 5, 8, 10, 12, 15, 18, 20]);
        assert_eq!(out.data[101], 255);
    }

    #[test]
    fn interpolates_between_tiles() {
        // 4x4 영상을 2x2 타일(타일 하나가 2x2 화소)로. cv2 출력과 같고 손으로도 확인한 값이다.
        // 예: (2, 0)의 값 32는 왼쪽 타일 표에서 128, 오른쪽 타일 표에서 64이고 두 타일 중심의 한가운데라 96.
        let src = Gray8::from_vec(4, 4, (0..16).map(|k| k * 16).collect()).unwrap();
        let want = [
            64, 128, 96, 128, 191, 255, 223, 255, 160, 192, 176, 192, 191, 255, 223, 255,
        ];
        assert_eq!(clahe(&src, 0.0, 2, 2).unwrap().data, want);
        // 값이 모두 달라 칸마다 1개뿐이므로 clip을 걸어도 같다.
        assert_eq!(clahe(&src, 2.0, 2, 2).unwrap().data, want);
    }

    #[test]
    fn single_pixel_and_more_tiles_than_pixels() {
        let one = Gray8::from_vec(1, 1, vec![37]).unwrap();
        for (tx, ty) in [(1, 1), (8, 8), (3, 5)] {
            assert_eq!(
                clahe(&one, 2.0, tx, ty).unwrap().data,
                vec![255],
                "{tx}x{ty}"
            );
        }
        let tiny = Gray8::from_vec(3, 2, vec![10, 20, 30, 40, 50, 60]).unwrap();
        let out = clahe(&tiny, 2.0, 16, 8).unwrap();
        assert_eq!((out.w, out.h, out.data.len()), (3, 2, 6));
    }

    #[test]
    fn huge_clip_limit_means_no_clipping() {
        let src =
            Gray8::from_vec(8, 8, (0..64).map(|k| ((k * 37) % 11) as u8 * 20).collect()).unwrap();
        let unclipped = clahe(&src, 0.0, 2, 2).unwrap();
        assert_eq!(clahe(&src, 256.0, 2, 2).unwrap(), unclipped);
        assert_eq!(clahe(&src, 1e300, 2, 2).unwrap(), unclipped);
        // 작은 clip은 실제로 결과를 바꾼다.
        assert_ne!(clahe(&src, 1.0, 2, 2).unwrap(), unclipped);
    }

    #[test]
    fn rejects_bad_inputs() {
        let ok: Gray8 = Image::new(8, 8);
        let empty = Gray8 {
            w: 8,
            h: 0,
            data: Vec::new(),
        };
        assert_eq!(clahe(&empty, 2.0, 8, 8).err(), Some(EdgeError::EmptyImage));
        let short = Gray8 {
            w: 8,
            h: 8,
            data: vec![0; 63],
        };
        assert_eq!(
            clahe(&short, 2.0, 8, 8).err(),
            Some(EdgeError::BadBuffer {
                w: 8,
                h: 8,
                len: 63
            })
        );
        for bad in [f64::NAN, f64::INFINITY, -1.0, -1e-9] {
            assert_eq!(clahe(&ok, bad, 8, 8).err(), Some(EdgeError::BadClipLimit));
        }
        for (tx, ty) in [
            (0, 8),
            (8, 0),
            (0, 0),
            (257, 256),
            (u32::MAX, u32::MAX),
            (65_537, 1),
        ] {
            assert_eq!(
                clahe(&ok, 2.0, tx, ty).err(),
                Some(EdgeError::BadTileGrid {
                    tiles_x: tx,
                    tiles_y: ty
                }),
                "{tx}x{ty}"
            );
        }
        // 상한에 딱 맞는 타일 수는 받는다.
        assert!(clahe(&ok, 2.0, 256, 256).is_ok());
        assert!(clahe(&ok, 2.0, 65_536, 1).is_ok());
    }
}
