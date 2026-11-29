//! 미리보기 영상: 주 영상을 8비트 회색으로 바꾸고 박스 평균으로 줄인다.
//!
//! 응답 본문: `"PGPV"`(4바이트) + 폭 u32 LE + 높이 u32 LE + 축소 배율 f32 LE + 8비트 회색 화소(행 우선).
//! 축소 배율은 "원본 몇 화소가 미리보기 1화소인지"다(1이면 줄이지 않았다). 미리보기의 긴 변은 `max`를
//! 넘지 않는다. 16비트는 0.1~99.9 백분위 창으로 8비트화한다(`pg_tiff::Raster::to_u8_percentile`).

use pg_tiff::{DEFAULT_HI_PERCENT, DEFAULT_LO_PERCENT, Gray8, TiffError};

/// 미리보기 머리말의 처음 네 바이트.
pub const MAGIC: &[u8; 4] = b"PGPV";
/// 머리말 길이(바이트).
pub const HEADER_LEN: usize = 16;
/// 긴 변의 기본값.
pub const DEFAULT_MAX_SIDE: usize = 1600;
/// 긴 변으로 받는 범위.
pub const MIN_MAX_SIDE: usize = 16;
/// 긴 변으로 받는 범위.
pub const MAX_MAX_SIDE: usize = 8192;

/// 파일 바이트에서 주 영상의 미리보기 본문을 만든다.
pub fn preview_bytes(bytes: &[u8], max_side: usize) -> Result<Vec<u8>, TiffError> {
    let file = pg_tiff::parse(bytes)?;
    // 보고(report.rs)와 같이 끝이 잘린 파일도 남은 화소를 보인다(못 읽은 행은 검게).
    let lenient = pg_tiff::DecodeOptions {
        allow_truncated: true,
    };
    let raster = pg_tiff::decode_page_with(bytes, &file, file.main_page_index(), &lenient)?;
    let gray = raster
        .into_gray()
        .to_u8_percentile(DEFAULT_LO_PERCENT, DEFAULT_HI_PERCENT)
        .image;
    encode(&gray, max_side)
}

/// 8비트 영상을 줄여 미리보기 본문으로 만든다.
pub fn encode(image: &Gray8, max_side: usize) -> Result<Vec<u8>, TiffError> {
    let (small, factor) = downscale(image, max_side)?;
    let width = u32::try_from(small.width)
        .map_err(|_| TiffError::TooLarge("미리보기 폭이 너무 큽니다.".to_string()))?;
    let height = u32::try_from(small.height)
        .map_err(|_| TiffError::TooLarge("미리보기 높이가 너무 큽니다.".to_string()))?;
    let mut out = Vec::new();
    out.try_reserve_exact(HEADER_LEN + small.data.len())
        .map_err(|_| TiffError::TooLarge("미리보기 메모리를 확보하지 못했습니다.".to_string()))?;
    out.extend_from_slice(MAGIC);
    out.extend_from_slice(&width.to_le_bytes());
    out.extend_from_slice(&height.to_le_bytes());
    out.extend_from_slice(&(factor as f32).to_le_bytes());
    out.extend_from_slice(&small.data);
    Ok(out)
}

/// 긴 변이 `max_side` 이하가 되게 정수 배율 k로 줄인다(k×k 칸의 박스 평균, 반올림). 돌려주는 수는 k다.
///
/// 오른쪽·아래 끝의 모자란 칸은 있는 화소만으로 평균한다. 결과는 언제나 같다(정수 계산).
pub fn downscale(image: &Gray8, max_side: usize) -> Result<(Gray8, usize), TiffError> {
    let (w, h) = (image.width, image.height);
    let expected = w
        .checked_mul(h)
        .ok_or_else(|| TiffError::TooLarge("영상 크기가 너무 큽니다.".to_string()))?;
    let data = image
        .data
        .get(..expected)
        .ok_or_else(|| TiffError::Corrupt("영상 화소 수가 폭×높이보다 적습니다.".to_string()))?;
    if w == 0 || h == 0 {
        return Ok((
            Gray8 {
                width: w,
                height: h,
                data: Vec::new(),
            },
            1,
        ));
    }
    let max_side = max_side.max(1);
    let k = w.max(h).div_ceil(max_side).max(1);
    if k == 1 {
        return Ok((
            Gray8 {
                width: w,
                height: h,
                data: data.to_vec(),
            },
            1,
        ));
    }
    let out_w = w.div_ceil(k);
    let out_h = h.div_ceil(k);
    let mut out = Vec::with_capacity(out_w * out_h);
    let mut sums = vec![0_u64; out_w];
    for oy in 0..out_h {
        sums.iter_mut().for_each(|s| *s = 0);
        let y0 = oy * k;
        let y1 = (y0 + k).min(h);
        for row in data.chunks_exact(w).take(y1).skip(y0) {
            for (ox, chunk) in row.chunks(k).enumerate() {
                if let Some(slot) = sums.get_mut(ox) {
                    *slot += chunk.iter().map(|&v| u64::from(v)).sum::<u64>();
                }
            }
        }
        let rows = (y1 - y0) as u64;
        for (ox, &sum) in sums.iter().enumerate() {
            let x0 = ox * k;
            let cols = ((x0 + k).min(w) - x0) as u64;
            let n = rows * cols;
            out.push(((sum + n / 2) / n) as u8);
        }
    }
    Ok((
        Gray8 {
            width: out_w,
            height: out_h,
            data: out,
        },
        k,
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn image(width: usize, height: usize, f: impl Fn(usize, usize) -> u8) -> Gray8 {
        let mut data = Vec::new();
        for y in 0..height {
            for x in 0..width {
                data.push(f(x, y));
            }
        }
        Gray8 {
            width,
            height,
            data,
        }
    }

    #[test]
    fn small_images_are_kept() {
        let img = image(10, 7, |x, y| (x + y) as u8);
        let (out, k) = downscale(&img, 16).unwrap();
        assert_eq!(k, 1);
        assert_eq!(out, img);
    }

    #[test]
    fn box_average_rounds_and_handles_edges() {
        let img = image(5, 3, |x, _| if x % 2 == 0 { 0 } else { 255 });
        let (out, k) = downscale(&img, 2).unwrap();
        assert_eq!(k, 3);
        assert_eq!((out.width, out.height), (2, 1));
        // 첫 칸: 0,255,0 세 열 × 3행 → 85. 둘째 칸: 255,0 두 열 → 127.5 → 128.
        assert_eq!(out.data, vec![85, 128]);
    }

    #[test]
    fn long_side_never_exceeds_max() {
        for (w, h, max) in [
            (3072, 2188, 1600),
            (1601, 10, 1600),
            (100, 9999, 333),
            (7, 7, 1),
        ] {
            let img = image(w, h, |_, _| 9);
            let (out, k) = downscale(&img, max).unwrap();
            assert!(out.width.max(out.height) <= max.max(1), "{w}x{h} {max}");
            assert_eq!(out.data.len(), out.width * out.height);
            assert!(out.data.iter().all(|&v| v == 9));
            assert_eq!(out.width, w.div_ceil(k));
        }
    }

    #[test]
    fn header_layout() {
        let img = image(40, 20, |_, _| 1);
        let bytes = encode(&img, 16).unwrap();
        assert_eq!(&bytes[..4], MAGIC);
        assert_eq!(u32::from_le_bytes(bytes[4..8].try_into().unwrap()), 14);
        assert_eq!(u32::from_le_bytes(bytes[8..12].try_into().unwrap()), 7);
        assert_eq!(f32::from_le_bytes(bytes[12..16].try_into().unwrap()), 3.0);
        assert_eq!(bytes.len(), HEADER_LEN + 14 * 7);
    }

    #[test]
    fn short_data_is_an_error() {
        let img = Gray8 {
            width: 10,
            height: 10,
            data: vec![0; 5],
        };
        assert!(downscale(&img, 4).is_err());
    }
}
