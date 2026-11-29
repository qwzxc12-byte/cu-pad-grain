//! 입력 검사(crate 안에서만 쓴다).

use pg_img::Image;

use crate::error::MeasureError;

pub(crate) const NAME_LABELS: &str = "번호 지도";
pub(crate) const NAME_REGION: &str = "영역 마스크";
pub(crate) const NAME_CUT: &str = "cut 마스크";
pub(crate) const NAME_UPPER: &str = "위 pad 마스크";
pub(crate) const NAME_LOWER: &str = "아래 pad 마스크";
pub(crate) const NAME_MASK: &str = "pad 마스크";
pub(crate) const NAME_VOIDS: &str = "void 표시 지도";

/// 영상의 크기가 0이 아니고 자료 길이가 `w * h`인지 본다.
pub(crate) fn check_image<T>(img: &Image<T>, name: &'static str) -> Result<(), MeasureError> {
    if img.w == 0 || img.h == 0 {
        return Err(MeasureError::EmptyImage { name });
    }
    if img.w.checked_mul(img.h) != Some(img.data.len()) {
        return Err(MeasureError::BadBuffer {
            name,
            w: img.w,
            h: img.h,
            len: img.data.len(),
        });
    }
    Ok(())
}

/// `other`가 올바른 영상이고 기준 영상 `base`와 크기가 같은지 본다.
pub(crate) fn check_same<T, U>(
    base: &Image<T>,
    other: &Image<U>,
    name: &'static str,
) -> Result<(), MeasureError> {
    check_image(other, name)?;
    if base.w != other.w || base.h != other.h {
        return Err(MeasureError::SizeMismatch {
            name,
            expected: (base.w, base.h),
            actual: (other.w, other.h),
        });
    }
    Ok(())
}

/// 영역 안(마스크가 0이 아닌 곳)에 번호 0이 없는지 본다. 있으면 처음 찾은 위치를 담아 오류.
pub(crate) fn check_no_zero_label(
    labels: &[u32],
    region: &[u8],
    w: usize,
) -> Result<(), MeasureError> {
    for (i, (&label, &inside)) in labels.iter().zip(region.iter()).enumerate() {
        if inside != 0 && label == 0 {
            return Err(MeasureError::ZeroLabelInRegion { x: i % w, y: i / w });
        }
    }
    Ok(())
}
