//! grain 지도 그림 인코딩.
//!
//! 회색 영상은 긴 변이 [`MAX_SIDE`]화소를 넘으면 면적 평균으로 줄이고 JPEG 품질 [`JPEG_QUALITY`]로 쓴다.
//! 경계 마스크는 같은 크기로 줄이되(줄인 칸 안에 경계 화소가 하나라도 있으면 경계) 2색 색인 PNG(경계 = 노란색,
//! 나머지 = 투명)로 쓴다. 이미지 20장 보고서가 15MB를 넘지 않게 하려는 것이다.
//!
//! 정수 연산만 쓰므로 같은 입력이면 바이트까지 같은 결과가 나온다.

use pg_enc::jpeg::encode_gray_jpeg;
use pg_enc::png::{PngOptions, encode_indexed};

use crate::ReportError;
use crate::model::Figure;

/// 줄인 그림의 긴 변(화소).
pub const MAX_SIDE: u32 = 1280;
/// JPEG 품질.
pub const JPEG_QUALITY: u8 = 85;
/// 경계 색(R, G, B).
pub const BOUNDARY_RGB: [u8; 3] = [255, 214, 0];

/// 인코딩한 그림.
#[derive(Debug, Clone, PartialEq)]
pub struct EncodedFigure {
    /// 줄인 가로(화소).
    pub width: u32,
    /// 줄인 세로(화소).
    pub height: u32,
    /// 회색 영상 JPEG.
    pub jpeg: Vec<u8>,
    /// 경계 PNG(투명 바탕). 경계 마스크가 없으면 `None`.
    pub boundary_png: Option<Vec<u8>>,
}

/// 줄일 크기: 긴 변이 `max_side`를 넘으면 비율을 지켜 줄인다(각 변 1화소 이상).
pub fn target_size(w: u32, h: u32, max_side: u32) -> (u32, u32) {
    let long = w.max(h);
    let max_side = max_side.max(1);
    if long <= max_side || long == 0 {
        return (w, h);
    }
    let scale = |v: u32| -> u32 {
        let num = u64::from(v) * u64::from(max_side) + u64::from(long) / 2;
        u32::try_from(num / u64::from(long))
            .unwrap_or(max_side)
            .max(1)
    };
    (scale(w), scale(h))
}

/// 줄인 칸 `i`가 덮는 원본 구간 `[a, b)`(비어 있지 않음).
fn span(i: u32, src: u32, dst: u32) -> (usize, usize) {
    let a = u64::from(i) * u64::from(src) / u64::from(dst);
    let b = (u64::from(i) + 1) * u64::from(src) / u64::from(dst);
    let a = usize::try_from(a).unwrap_or(0);
    let b = usize::try_from(b).unwrap_or(a + 1).max(a + 1);
    (a, b.min(src as usize).max(a + 1))
}

/// 회색 영상을 면적 평균으로, 경계 마스크를 "하나라도 있으면"으로 줄인다.
fn downscale(fig: &Figure, dw: u32, dh: u32) -> (Vec<u8>, Vec<u8>) {
    let (w, h) = (fig.width as usize, fig.height as usize);
    let n = (dw as usize) * (dh as usize);
    let mut gray = Vec::with_capacity(n);
    let has_b = !fig.boundary.is_empty();
    let mut bnd = Vec::with_capacity(if has_b { n } else { 0 });
    let cols: Vec<(usize, usize)> = (0..dw).map(|x| span(x, fig.width, dw)).collect();
    for y in 0..dh {
        let (y0, y1) = span(y, fig.height, dh);
        let y1 = y1.min(h);
        for &(x0, x1) in &cols {
            let x1 = x1.min(w);
            let mut sum: u64 = 0;
            let mut cnt: u64 = 0;
            let mut any = false;
            for yy in y0..y1 {
                let row = yy * w;
                if let Some(px) = fig.gray.get(row + x0..row + x1) {
                    sum += px.iter().map(|&v| u64::from(v)).sum::<u64>();
                    cnt += px.len() as u64;
                }
                if has_b
                    && !any
                    && let Some(b) = fig.boundary.get(row + x0..row + x1)
                {
                    any = b.iter().any(|&v| v != 0);
                }
            }
            let v = (sum + cnt / 2).checked_div(cnt).unwrap_or(0);
            gray.push(u8::try_from(v).unwrap_or(255));
            if has_b {
                bnd.push(u8::from(any));
            }
        }
    }
    (gray, bnd)
}

/// 그림을 줄이고 인코딩한다.
///
/// - 오류: 그림 크기가 0이거나 자료 길이가 맞지 않으면 [`ReportError::InvalidInput`], 인코더 오류는
///   [`ReportError::Encode`].
pub fn encode_figure(
    fig: &Figure,
    max_side: u32,
    quality: u8,
) -> Result<EncodedFigure, ReportError> {
    let n = u64::from(fig.width) * u64::from(fig.height);
    if fig.width == 0 || fig.height == 0 || fig.gray.len() as u64 != n {
        return Err(ReportError::InvalidInput {
            item: "그림".into(),
            reason: "그림 크기와 회색 영상 길이가 맞지 않습니다.".into(),
        });
    }
    if !fig.boundary.is_empty() && fig.boundary.len() as u64 != n {
        return Err(ReportError::InvalidInput {
            item: "그림".into(),
            reason: "경계 마스크 길이가 그림 크기와 맞지 않습니다.".into(),
        });
    }
    let (dw, dh) = target_size(fig.width, fig.height, max_side);
    let (gray, bnd) = if (dw, dh) == (fig.width, fig.height) {
        (
            fig.gray.clone(),
            fig.boundary.iter().map(|&v| u8::from(v != 0)).collect(),
        )
    } else {
        downscale(fig, dw, dh)
    };
    let jpeg = encode_gray_jpeg(dw, dh, &gray, quality.clamp(1, 100))
        .map_err(|e| ReportError::Encode(e.to_string()))?;
    let boundary_png = if bnd.is_empty() {
        None
    } else {
        let opt = PngOptions::default();
        Some(
            encode_indexed(dw, dh, &bnd, &[[0, 0, 0], BOUNDARY_RGB], &[0, 255], &opt)
                .map_err(|e| ReportError::Encode(e.to_string()))?,
        )
    };
    Ok(EncodedFigure {
        width: dw,
        height: dh,
        jpeg,
        boundary_png,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn target_size_keeps_ratio() {
        assert_eq!(target_size(3072, 2048, 1280), (1280, 853));
        assert_eq!(target_size(2048, 3072, 1280), (853, 1280));
        assert_eq!(target_size(800, 600, 1280), (800, 600));
        assert_eq!(target_size(100_000, 1, 1280), (1280, 1));
    }

    #[test]
    fn downscale_keeps_thin_boundaries() {
        let (w, h) = (40u32, 20u32);
        let mut boundary = vec![0u8; 800];
        for y in 0..20 {
            boundary[y * 40 + 17] = 1;
        }
        let fig = Figure {
            width: w,
            height: h,
            gray: vec![100; 800],
            boundary,
        };
        let (g, b) = downscale(&fig, 10, 5);
        assert!(g.iter().all(|&v| v == 100));
        // 17번 열은 줄인 4번 칸(16..20)에 들어간다.
        for y in 0..5 {
            assert_eq!(b[y * 10 + 4], 1);
            assert_eq!(b[y * 10 + 3], 0);
        }
        let e = encode_figure(&fig, 10, 85).unwrap();
        assert_eq!((e.width, e.height), (10, 5));
        assert!(e.boundary_png.is_some());
        assert_eq!(e, encode_figure(&fig, 10, 85).unwrap());
    }

    #[test]
    fn rejects_bad_lengths() {
        let fig = Figure {
            width: 4,
            height: 4,
            gray: vec![0; 15],
            boundary: Vec::new(),
        };
        assert!(encode_figure(&fig, 1280, 85).is_err());
    }
}
