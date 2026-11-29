//! 통계 계산이 실패했을 때 돌려주는 오류.

use std::fmt;

/// 통계 계산이 실패한 이유.
///
/// "값이 모자라서 낼 수 없는 결과"(예: 이미지가 한 장뿐이라 신뢰구간이 없음)는 오류가 아니다.
/// 그런 경우 함수는 `Ok`와 함께 해당 칸을 `None`으로 돌려준다. 이 오류는 입력 자체가 잘못됐거나
/// 계산을 끝낼 수 없을 때만 나온다.
#[derive(Debug, Clone, PartialEq)]
pub enum StatsError {
    /// 입력 값 가운데 NaN이나 무한대가 있다. `index`는 그 값의 위치(0부터)다.
    NonFinite {
        /// 어떤 입력인지(매개변수 이름).
        what: &'static str,
        /// 문제가 된 값의 위치(0부터).
        index: usize,
    },
    /// 매개변수가 허용 범위 밖이다.
    InvalidParam {
        /// 매개변수 이름.
        name: &'static str,
        /// 받은 값.
        value: f64,
        /// 허용 범위를 설명하는 문장.
        expected: &'static str,
    },
    /// 짝을 이뤄야 하는 두 목록의 길이가 다르다.
    LengthMismatch {
        /// 첫 목록의 길이.
        left: usize,
        /// 둘째 목록의 길이.
        right: usize,
    },
    /// 짝을 이룬 값 한 쌍을 쓸 수 없다(예: (분자, 분모)에서 분모가 음수, (자동, 수동) 길이가 0 이하).
    InvalidPair {
        /// 문제가 된 쌍의 위치(0부터).
        index: usize,
        /// 쓸 수 없는 이유.
        reason: &'static str,
    },
    /// 결과가 f64로 나타낼 수 있는 범위를 넘는다.
    Overflow {
        /// 어떤 값을 계산하다 넘쳤는지.
        what: &'static str,
    },
    /// 반복 계산이 정해 둔 횟수 안에 수렴하지 않았다.
    NoConvergence {
        /// 어떤 계산인지.
        what: &'static str,
    },
}

impl fmt::Display for StatsError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            StatsError::NonFinite { what, index } => {
                write!(
                    f,
                    "{what}의 {}번째 값이 숫자가 아니거나 무한대입니다.",
                    index.saturating_add(1)
                )
            }
            StatsError::InvalidParam {
                name,
                value,
                expected,
            } => {
                write!(f, "{name} 값 {value}은(는) 쓸 수 없습니다. {expected}")
            }
            StatsError::LengthMismatch { left, right } => {
                write!(f, "두 목록의 길이가 다릅니다({left}개와 {right}개).")
            }
            StatsError::InvalidPair { index, reason } => {
                write!(
                    f,
                    "{}번째 쌍을 쓸 수 없습니다. {reason}",
                    index.saturating_add(1)
                )
            }
            StatsError::Overflow { what } => {
                write!(f, "{what} 계산 결과가 너무 커서 나타낼 수 없습니다.")
            }
            StatsError::NoConvergence { what } => {
                write!(f, "{what} 계산이 수렴하지 않았습니다.")
            }
        }
    }
}

impl std::error::Error for StatsError {}
