//! 그림 만들기: 분석용 영상의 PNG·JPEG, 경계 겹쳐 그리기용 투명 PNG(한 가지 색), 줄인 미리보기.
//!
//! 큰 영상은 정수 배율로 줄인다(박스 평균). 줄인 배율(원본 몇 화소가 그림 1화소인지)을 함께 돌려준다.
//! 경계 겹쳐 그리기는 한 가지 색만 쓴다(grain 크기가 색으로 드러나지 않게).

use pg_enc::deflate::Level;
use pg_enc::jpeg::encode_gray_jpeg;
use pg_enc::png::{PngOptions, encode_gray8, encode_indexed, encode_rgb8};
use pg_img::ops::resize_box;
use pg_img::{Gray8, Mask};
use pg_pipeline::{PreviewKind, ProcessPreviews};

use crate::error::{SessionError, SessionResult};

/// 그림의 긴 변 최솟값·최댓값(요청 값을 이 범위로 맞춘다).
pub const MIN_SIDE: usize = 16;
/// 그림의 긴 변 최댓값.
pub const MAX_SIDE: usize = 8192;

/// 경계를 그리는 색(노랑).
pub const BOUNDARY_RGB: [u8; 3] = [255, 214, 0];

/// 그림 형식.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Format {
    /// PNG.
    Png,
    /// JPEG(품질 88).
    Jpeg,
}

impl Format {
    /// MIME 형식.
    pub fn mime(self) -> &'static str {
        match self {
            Format::Png => "image/png",
            Format::Jpeg => "image/jpeg",
        }
    }
}

/// 만든 그림.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Picture {
    /// 바이트.
    pub bytes: Vec<u8>,
    /// MIME 형식.
    pub mime: &'static str,
    /// 그림 폭.
    pub width: usize,
    /// 그림 높이.
    pub height: usize,
    /// 줄인 배율: 원본 몇 화소가 그림 1화소인지(1이면 줄이지 않음).
    pub scale: usize,
}

/// 긴 변이 `max_side` 이하가 되는 가장 작은 정수 배율.
pub fn factor_for(w: usize, h: usize, max_side: usize) -> usize {
    let max_side = max_side.clamp(MIN_SIDE, MAX_SIDE);
    let long = w.max(h).max(1);
    long.div_ceil(max_side).max(1)
}

fn png_opts() -> PngOptions {
    PngOptions {
        level: Level::Fast,
        ..PngOptions::default()
    }
}

fn enc_err(e: pg_enc::EncError) -> SessionError {
    SessionError::internal(format!("그림을 만들지 못했습니다: {e}"))
}

fn dims(w: usize, h: usize) -> SessionResult<(u32, u32)> {
    match (u32::try_from(w), u32::try_from(h)) {
        (Ok(a), Ok(b)) if a > 0 && b > 0 => Ok((a, b)),
        _ => Err(SessionError::internal("그림 크기가 올바르지 않습니다.")),
    }
}

/// 회색 영상을 줄여 PNG나 JPEG로.
pub fn gray_picture(img: &Gray8, max_side: usize, format: Format) -> SessionResult<Picture> {
    let factor = factor_for(img.w, img.h, max_side);
    let small = resize_box(img, factor)
        .map_err(|e| SessionError::internal(format!("영상을 줄이지 못했습니다: {e}")))?;
    let (w, h) = dims(small.w, small.h)?;
    let bytes = match format {
        Format::Png => encode_gray8(w, h, &small.data, &png_opts()),
        Format::Jpeg => encode_gray_jpeg(w, h, &small.data, 88),
    }
    .map_err(enc_err)?;
    Ok(Picture {
        bytes,
        mime: format.mime(),
        width: small.w,
        height: small.h,
        scale: factor,
    })
}

/// 마스크를 같은 배율로 줄인다: 상자 안에 하나라도 켜진 화소가 있으면 켠다.
pub fn shrink_any(mask: &Mask, factor: usize) -> Mask {
    let factor = factor.max(1);
    if mask.w == 0 || mask.h == 0 || mask.data.len() != mask.w.saturating_mul(mask.h) {
        return Mask {
            w: 0,
            h: 0,
            data: Vec::new(),
        };
    }
    let ow = mask.w.div_ceil(factor);
    let oh = mask.h.div_ceil(factor);
    let mut out = vec![0u8; ow * oh];
    for y in 0..mask.h {
        let row = &mask.data[y * mask.w..(y + 1) * mask.w];
        let oy = y / factor;
        for (x, &v) in row.iter().enumerate() {
            if v != 0 {
                out[oy * ow + x / factor] = 1;
            }
        }
    }
    Mask {
        w: ow,
        h: oh,
        data: out,
    }
}

/// 중간 그림의 값에 맞는 팔레트를 적용하고, 축소 비율은 원본 기준으로 돌려준다.
pub(crate) fn preview_picture(p: &ProcessPreviews, kind: PreviewKind, max_side: usize) -> SessionResult<Picture> {
    let src = p.image(kind);
    let step = factor_for(src.w, src.h, max_side);
    let width = src.w.div_ceil(step);
    let height = src.h.div_ceil(step);
    let sampled;
    let pixels = if step == 1 {
        &src.data[..]
    } else {
        let mut data = Vec::with_capacity(width * height);
        for y in (0..src.h).step_by(step) {
            for x in (0..src.w).step_by(step) {
                let right = (x + step).min(src.w);
                let bottom = (y + step).min(src.h);
                let pixel = match kind {
                    PreviewKind::Seeds | PreviewKind::Edges => (y..bottom)
                        .flat_map(|row| &src.data[row * src.w + x..row * src.w + right])
                        .copied().max().unwrap_or(0),
                    _ => src.data[((y + bottom) / 2) * src.w + (x + right) / 2],
                };
                data.push(pixel);
            }
        }
        sampled = data;
        &sampled[..]
    };
    let (w, h) = dims(width, height)?;
    let palette: Vec<_> = (0..=255u8).map(|i| match kind {
        PreviewKind::Seeds if i == 255 => [255, 45, 45],
        PreviewKind::Watershed if i != 0 => {
            let v = u32::from(i).wrapping_mul(0x9e37_79b9);
            [65 + ((v >> 24) % 185) as u8, 65 + ((v >> 12) % 185) as u8, 65 + (v % 185) as u8]
        }
        _ => [i, i, i],
    }).collect();
    let bytes = encode_indexed(w, h, pixels, &palette, &[], &png_opts()).map_err(enc_err)?;
    Ok(Picture { bytes, mime: "image/png", width, height, scale: step * p.image_scale(kind) })
}

/// 경계 겹쳐 그리기용 투명 PNG(색인 색 2개: 투명, 노랑).
pub fn overlay_picture(boundary: &Mask, max_side: usize) -> SessionResult<Picture> {
    let factor = factor_for(boundary.w, boundary.h, max_side);
    let small = shrink_any(boundary, factor);
    let (w, h) = dims(small.w, small.h)?;
    let bytes = encode_indexed(
        w,
        h,
        &small.data,
        &[[0, 0, 0], BOUNDARY_RGB],
        &[0],
        &png_opts(),
    )
    .map_err(enc_err)?;
    Ok(Picture {
        bytes,
        mime: "image/png",
        width: small.w,
        height: small.h,
        scale: factor,
    })
}

/// void 등급 겹쳐 그리기용 투명 PNG: 의심(2)은 주황, 확정(3)은 빨강, 나머지는 투명. 줄일 때는 상자 안의 가장 높은 등급.
pub fn void_picture(grades: &Gray8, max_side: usize) -> SessionResult<Picture> {
    if grades.w == 0 || grades.h == 0 || grades.data.len() != grades.w.saturating_mul(grades.h) {
        return Err(SessionError::internal(
            "void 지도의 크기가 올바르지 않습니다.",
        ));
    }
    let factor = factor_for(grades.w, grades.h, max_side);
    let ow = grades.w.div_ceil(factor);
    let oh = grades.h.div_ceil(factor);
    let mut out = vec![0u8; ow * oh];
    for (y, row) in grades.data.chunks_exact(grades.w).enumerate() {
        let oy = y / factor;
        for (x, &v) in row.iter().enumerate() {
            let g = match v {
                2 => 1u8,
                3 => 2u8,
                _ => 0u8,
            };
            let slot = &mut out[oy * ow + x / factor];
            *slot = (*slot).max(g);
        }
    }
    let (w, h) = dims(ow, oh)?;
    let bytes = encode_indexed(
        w,
        h,
        &out,
        &[[0, 0, 0], VOID_SUSPECTED_RGB, VOID_CONFIRMED_RGB],
        &[0],
        &png_opts(),
    )
    .map_err(enc_err)?;
    Ok(Picture {
        bytes,
        mime: "image/png",
        width: ow,
        height: oh,
        scale: factor,
    })
}

/// void 의심을 그리는 색(주황).
pub const VOID_SUSPECTED_RGB: [u8; 3] = [255, 140, 0];
/// void 확정을 그리는 색(빨강).
pub const VOID_CONFIRMED_RGB: [u8; 3] = [230, 30, 60];

/// 회색 영상 위에 경계를 한 가지 색으로 그린 RGB PNG(보고서용).
pub fn composite_picture(img: &Gray8, boundary: &Mask, max_side: usize) -> SessionResult<Picture> {
    if !img.same_size(boundary) {
        return Err(SessionError::internal(
            "영상과 경계 지도의 크기가 다릅니다.",
        ));
    }
    let factor = factor_for(img.w, img.h, max_side);
    let small = resize_box(img, factor)
        .map_err(|e| SessionError::internal(format!("영상을 줄이지 못했습니다: {e}")))?;
    let edges = shrink_any(boundary, factor);
    let mut rgb = Vec::with_capacity(small.data.len() * 3);
    for (i, &g) in small.data.iter().enumerate() {
        if edges.data.get(i).copied().unwrap_or(0) != 0 {
            rgb.extend_from_slice(&BOUNDARY_RGB);
        } else {
            rgb.extend_from_slice(&[g, g, g]);
        }
    }
    let (w, h) = dims(small.w, small.h)?;
    let bytes = encode_rgb8(w, h, &rgb, &png_opts()).map_err(enc_err)?;
    Ok(Picture {
        bytes,
        mime: "image/png",
        width: small.w,
        height: small.h,
        scale: factor,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn factor_and_shrink() {
        assert_eq!(factor_for(3072, 2048, 1600), 2);
        assert_eq!(factor_for(100, 50, 1600), 1);
        assert_eq!(factor_for(100, 50, 0), 7); // 16까지 올림
        let mut m = Mask::new(5, 3);
        m.set(4, 2, 1);
        let s = shrink_any(&m, 2);
        assert_eq!((s.w, s.h), (3, 2));
        assert_eq!(s.data, vec![0, 0, 0, 0, 0, 1]);
    }

    #[test]
    fn pictures_are_made() {
        let img = Gray8::filled(40, 30, 100);
        let p = gray_picture(&img, 16, Format::Png).unwrap();
        assert_eq!((p.width, p.height, p.scale), (14, 10, 3));
        assert_eq!(&p.bytes[1..4], b"PNG");
        let j = gray_picture(&img, 100, Format::Jpeg).unwrap();
        assert_eq!(&j.bytes[..2], &[0xFF, 0xD8]);
        let mut b = Mask::new(40, 30);
        b.set(3, 3, 1);
        let o = overlay_picture(&b, 100).unwrap();
        assert_eq!(o.scale, 1);
        let c = composite_picture(&img, &b, 100).unwrap();
        assert_eq!(c.width, 40);
    }
}
