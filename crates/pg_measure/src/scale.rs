//! 화소 크기.

use crate::error::MeasureError;
use crate::lines::Dir;

/// 화소 하나의 실제 크기(nm).
///
/// 가로 길이 = 화소 수 x `px_w_nm`, 세로 길이 = 화소 수 x `px_h_nm`,
/// 넓이 = 화소 수 x `px_w_nm` x `px_h_nm`로 쓴다.
/// CASE 2(52° 비스듬히 관찰)의 세로 보정(1/sin 52°)은 호출자가 `px_h_nm`에 미리 곱해 넣는다.
/// 이 crate는 보정을 더 곱하지 않으므로 보정은 한 번만 들어간다.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Scale {
    /// 화소 폭(nm).
    pub px_w_nm: f64,
    /// 화소 높이(nm). CASE 2면 세로 보정을 이미 곱한 값.
    pub px_h_nm: f64,
}

impl Scale {
    /// 받아들이는 가장 작은 화소 크기(nm).
    pub const MIN_PX_NM: f64 = 1e-6;
    /// 받아들이는 가장 큰 화소 크기(nm).
    pub const MAX_PX_NM: f64 = 1e9;

    /// 화소 폭과 높이(nm)를 받아 검사한 `Scale`을 돌려준다.
    /// 유한한 값이 아니거나 `MIN_PX_NM`~`MAX_PX_NM` 밖이면 `MeasureError::BadScale`.
    pub fn new(px_w_nm: f64, px_h_nm: f64) -> Result<Scale, MeasureError> {
        let scale = Scale { px_w_nm, px_h_nm };
        scale.validate()?;
        Ok(scale)
    }

    /// 두 값이 모두 `MIN_PX_NM`~`MAX_PX_NM` 안의 유한한 수인지 본다. 아니면 `MeasureError::BadScale`.
    pub fn validate(&self) -> Result<(), MeasureError> {
        let ok = |v: f64| (Scale::MIN_PX_NM..=Scale::MAX_PX_NM).contains(&v);
        if ok(self.px_w_nm) && ok(self.px_h_nm) {
            Ok(())
        } else {
            Err(MeasureError::BadScale {
                px_w_nm: self.px_w_nm,
                px_h_nm: self.px_h_nm,
            })
        }
    }

    /// 시험선 방향으로 화소 하나의 길이(nm). 가로선이면 `px_w_nm`, 세로선이면 `px_h_nm`.
    pub fn px_nm(&self, dir: Dir) -> f64 {
        match dir {
            Dir::Horizontal => self.px_w_nm,
            Dir::Vertical => self.px_h_nm,
        }
    }

    /// 화소 하나의 넓이(nm^2).
    pub fn px_area_nm2(&self) -> f64 {
        self.px_w_nm * self.px_h_nm
    }
}
