//! 조건 비교가 실패했을 때 돌려주는 오류.

use std::fmt;

use pg_stats::StatsError;

/// 조건 비교를 끝낼 수 없는 이유.
///
/// 자료가 모자라 낼 수 없는 값(이미지 1장의 신뢰구간, 걸친 grain이 없는 GPD 등)은 오류가 아니라
/// 결과 안의 상태값으로 나온다. 이 오류는 입력 자체가 잘못됐을 때만 나온다.
#[derive(Debug, Clone, PartialEq)]
pub enum CompareError {
    /// 이미지별 결과의 값이 잘못됐다(NaN·무한대, 0 이하 길이, 빈 이름 등).
    InvalidInput {
        /// 어느 항목인지(예: "이미지 img_03").
        item: String,
        /// 필드 이름.
        field: &'static str,
        /// 잘못된 이유.
        reason: &'static str,
    },
    /// 하나만 있어야 하는 항목이 두 번 나왔다.
    Duplicate {
        /// 무엇이 겹쳤는지(예: "이미지별 결과").
        kind: &'static str,
        /// 겹친 이름.
        id: String,
    },
    /// 같은 이미지에 대한 자료끼리 맞지 않는다(조건이나 CASE가 다름).
    Inconsistent {
        /// 이미지 id.
        image_id: String,
        /// 맞지 않는 점.
        reason: &'static str,
    },
    /// 항목 수가 상한을 넘었다.
    TooMany {
        /// 무엇의 수인지.
        what: &'static str,
        /// 받은 수.
        count: usize,
        /// 상한.
        limit: usize,
    },
    /// 비교 설정 값이 잘못됐다.
    InvalidOption {
        /// 설정 이름.
        name: &'static str,
        /// 잘못된 이유.
        reason: &'static str,
    },
    /// 통계 계산이 실패했다(입력 검사를 지난 뒤에는 보통 넘침일 때만 나온다).
    Stats {
        /// 무엇을 계산하다 실패했는지.
        context: &'static str,
        /// pg_stats의 오류.
        error: StatsError,
    },
}

impl CompareError {
    /// pg_stats 오류에 맥락을 붙인다.
    pub(crate) fn stats(context: &'static str) -> impl FnOnce(StatsError) -> CompareError {
        move |error| CompareError::Stats { context, error }
    }
}

impl fmt::Display for CompareError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            CompareError::InvalidInput {
                item,
                field,
                reason,
            } => write!(f, "{item}의 {field} 값을 쓸 수 없습니다. {reason}"),
            CompareError::Duplicate { kind, id } => {
                write!(
                    f,
                    "{kind}에 '{id}'가 두 번 들어 있습니다. 하나만 남겨 주세요."
                )
            }
            CompareError::Inconsistent { image_id, reason } => {
                write!(
                    f,
                    "이미지 '{image_id}'의 자료가 서로 맞지 않습니다. {reason}"
                )
            }
            CompareError::TooMany { what, count, limit } => {
                write!(
                    f,
                    "{what}가 {count}개로 너무 많습니다. {limit}개까지만 받습니다."
                )
            }
            CompareError::InvalidOption { name, reason } => {
                write!(f, "비교 설정 {name}을(를) 쓸 수 없습니다. {reason}")
            }
            CompareError::Stats { context, error } => {
                write!(f, "{context} 계산에 실패했습니다: {error}")
            }
        }
    }
}

impl std::error::Error for CompareError {}
