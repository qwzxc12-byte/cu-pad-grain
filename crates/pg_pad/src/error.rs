//! 오류 자료형.

use std::fmt;

use pg_img::geom::GeomError;

/// 윤곽이 쓸 수 없는 이유.
#[derive(Debug, Clone, PartialEq)]
pub enum OutlineIssue {
    /// 꼭짓점이 3개 미만이다.
    TooFewVertices {
        /// 꼭짓점 수.
        got: usize,
    },
    /// 좌표에 NaN이나 무한대가 있다.
    NonFinite,
    /// 변이 서로 만난다(자기 교차).
    SelfIntersecting,
    /// 넓이가 너무 작다.
    TooSmall {
        /// 넓이(화소^2).
        area: f64,
        /// 필요한 최소 넓이(화소^2).
        min_area: f64,
    },
    /// 꼭짓점이 영상 밖에 있다.
    OutsideImage {
        /// 영상 밖에 있는 첫 꼭짓점의 번호.
        index: usize,
    },
    /// 역할 목록의 길이가 꼭짓점 수와 다르다.
    RoleCountMismatch {
        /// 꼭짓점 수.
        vertices: usize,
        /// 역할 수.
        roles: usize,
    },
}

impl fmt::Display for OutlineIssue {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            OutlineIssue::TooFewVertices { got } => {
                write!(f, "윤곽의 꼭짓점이 {got}개뿐입니다. 3개 이상이어야 합니다.")
            }
            OutlineIssue::NonFinite => write!(f, "윤곽 좌표에 숫자가 아닌 값이 있습니다."),
            OutlineIssue::SelfIntersecting => write!(
                f,
                "윤곽선이 자기 자신과 만납니다. 꼭짓점을 옮겨 선이 겹치지 않게 해 주세요."
            ),
            OutlineIssue::TooSmall { area, min_area } => write!(
                f,
                "윤곽이 너무 작습니다(넓이 {area:.0}픽셀, 최소 {min_area:.0}픽셀)."
            ),
            OutlineIssue::OutsideImage { index } => write!(
                f,
                "{}번째 꼭짓점이 영상 밖에 있습니다. 영상 안으로 옮겨 주세요.",
                index + 1
            ),
            OutlineIssue::RoleCountMismatch { vertices, roles } => {
                write!(f, "꼭짓점 수({vertices})와 역할 수({roles})가 다릅니다.")
            }
        }
    }
}

/// 이 crate의 함수가 돌려주는 오류.
#[derive(Debug, Clone, PartialEq)]
pub enum PadError {
    /// 윤곽이 유효하지 않다.
    Outline(OutlineIssue),
    /// 꼭짓점이나 변의 번호가 범위를 벗어났다.
    Index {
        /// 요청한 번호.
        index: usize,
        /// 꼭짓점(변) 수.
        len: usize,
    },
    /// 기하 계산 오류.
    Geom(GeomError),
    /// 영상이 너무 크다.
    TooLarge,
    /// JSON의 꼴이 맞지 않는다. 무엇이 틀렸는지 담는다.
    Json(String),
    /// 그 밖의 오류.
    Other(String),
}

impl fmt::Display for PadError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            PadError::Outline(issue) => write!(f, "{issue}"),
            PadError::Index { index, len } => {
                write!(f, "번호가 범위를 벗어났습니다(번호 {index}, 전체 {len}개).")
            }
            PadError::Geom(e) => write!(f, "{e}"),
            PadError::TooLarge => write!(f, "영상 크기가 너무 큽니다."),
            PadError::Json(why) => write!(f, "윤곽 자료(JSON)를 읽을 수 없습니다: {why}"),
            PadError::Other(why) => write!(f, "{why}"),
        }
    }
}

impl std::error::Error for PadError {}

impl From<OutlineIssue> for PadError {
    fn from(issue: OutlineIssue) -> Self {
        PadError::Outline(issue)
    }
}
