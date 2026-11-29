//! 합성 이미지를 만들 수 없는 이유.

use std::fmt;

/// `generate`가 돌려주는 오류. 잘못된 설정에서는 panic하지 않고 이 값을 돌려준다.
#[derive(Debug, Clone, PartialEq)]
pub enum SynthError {
    /// 스캔 영역의 폭이나 높이가 0이다.
    ZeroSize,
    /// 화소 수(스캔 영역 + 데이터 바)가 상한을 넘는다.
    TooLarge {
        /// 요청한 화소 수(넘치면 `u64::MAX`).
        pixels: u64,
        /// 허용하는 최대 화소 수.
        max: u64,
    },
    /// 매개변수가 유한한 수가 아니다(NaN 또는 무한대). 값은 필드 이름이다.
    NotFinite(&'static str),
    /// 매개변수가 허용 범위 `[min, max]`를 벗어났다.
    OutOfRange {
        /// 필드 이름.
        field: &'static str,
        /// 허용하는 가장 작은 값.
        min: f64,
        /// 허용하는 가장 큰 값.
        max: f64,
        /// 받은 값.
        value: f64,
    },
    /// 매개변수 하나하나는 범위 안이지만 서로 맞지 않아 구조를 만들 수 없다. 값은 이유 설명이다.
    BadGeometry(&'static str),
    /// pad 넓이에 비해 grain이 너무 작아 grain 수가 상한을 넘는다.
    TooManyGrains {
        /// 필요한 grain 수.
        count: u64,
        /// 허용하는 최대 grain 수(pad 하나당).
        max: u64,
    },
    /// 만든 영상 안에 Cu 화소가 하나도 없다(pad가 영상 밖에 있다).
    NoCopperInImage,
}

impl fmt::Display for SynthError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            SynthError::ZeroSize => write!(f, "영상의 폭과 높이는 1 이상이어야 합니다."),
            SynthError::TooLarge { pixels, max } => {
                write!(f, "영상이 너무 큽니다(화소 {pixels}개, 최대 {max}개).")
            }
            SynthError::NotFinite(field) => {
                write!(f, "설정값 {field}이(가) 숫자가 아닙니다(NaN 또는 무한대).")
            }
            SynthError::OutOfRange {
                field,
                min,
                max,
                value,
            } => write!(
                f,
                "설정값 {field}={value}이(가) 허용 범위({min}~{max})를 벗어났습니다."
            ),
            SynthError::BadGeometry(reason) => write!(f, "구조를 만들 수 없습니다: {reason}"),
            SynthError::TooManyGrains { count, max } => write!(
                f,
                "grain이 너무 많습니다(pad 하나에 {count}개, 최대 {max}개). 평균 grain 크기를 키우거나 pad를 줄이세요."
            ),
            SynthError::NoCopperInImage => {
                write!(f, "영상 안에 Cu가 없습니다. pad 위치와 크기를 확인하세요.")
            }
        }
    }
}

impl std::error::Error for SynthError {}
