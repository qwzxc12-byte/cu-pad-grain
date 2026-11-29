//! 측정 오류.

use std::fmt;

use crate::bond::Side;
use crate::lines::Dir;
use crate::scale::Scale;

/// 측정을 할 수 없는 이유. 어떤 입력이 왜 잘못됐는지 담는다.
#[derive(Debug, Clone, PartialEq)]
pub enum MeasureError {
    /// 영상의 폭이나 높이가 0이다. `name`은 어느 입력인지(예: "영역 마스크").
    EmptyImage { name: &'static str },
    /// 영상 자료 길이가 `w * h`와 다르다.
    BadBuffer {
        name: &'static str,
        w: usize,
        h: usize,
        len: usize,
    },
    /// `name` 영상의 크기가 번호 지도(또는 기준 영상)와 다르다. 크기는 `(폭, 높이)`.
    SizeMismatch {
        name: &'static str,
        expected: (usize, usize),
        actual: (usize, usize),
    },
    /// 화소 크기가 유한한 양수가 아니거나 허용 범위(`Scale::MIN_PX_NM`~`Scale::MAX_PX_NM`) 밖이다.
    BadScale { px_w_nm: f64, px_h_nm: f64 },
    /// 영역 안에 번호 0인 화소가 있다. 처음 찾은 위치를 담는다.
    ZeroLabelInRegion { x: usize, y: usize },
    /// 시험선 위치가 영상 밖이다. `limit`은 그 방향의 화소 수(허용 위치는 `0..limit`).
    LineOutOfRange { dir: Dir, pos: usize, limit: usize },
    /// 방향과 위치가 같은 시험선이 두 번 들어 있다.
    DuplicateLine { dir: Dir, pos: usize },
    /// 접합선 값이 유한하지 않거나 기울기의 절댓값이 `BondLine::MAX_ABS_SLOPE`를 넘는다.
    BadBondLine { y0: f64, slope: f64 },
    /// 최소 다리 폭이 유한한 0 이상의 값이 아니다.
    BadMinBridge { value_nm: f64 },
    /// pad 마스크가 접합선 반대쪽으로 넘어간다. `side`는 어느 pad 마스크인지.
    MaskCrossesLine { side: Side, x: usize, y: usize },
    /// 수동으로 센 값이 가리키는 시험선·구간이 자동 결과에 없다.
    ManualIndexOutOfRange { line: usize, run: usize },
    /// 같은 구간의 수동 값이 두 번 들어 있다.
    ManualDuplicate { line: usize, run: usize },
    /// 개수 합이 너무 커서 셀 수 없다.
    CountOverflow,
    /// grain 번호 종류가 너무 많아 다시 매길 수 없다.
    TooManyLabels,
}

fn dir_name(dir: Dir) -> &'static str {
    match dir {
        Dir::Horizontal => "가로선",
        Dir::Vertical => "세로선",
    }
}

impl fmt::Display for MeasureError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            MeasureError::EmptyImage { name } => write!(f, "{name}의 크기가 0입니다."),
            MeasureError::BadBuffer { name, w, h, len } => {
                write!(
                    f,
                    "{name}의 화소 수가 맞지 않습니다(폭 {w} x 높이 {h}, 자료 {len}개)."
                )
            }
            MeasureError::SizeMismatch {
                name,
                expected,
                actual,
            } => write!(
                f,
                "{name}의 크기({} x {})가 번호 지도의 크기({} x {})와 다릅니다.",
                actual.0, actual.1, expected.0, expected.1
            ),
            MeasureError::BadScale { px_w_nm, px_h_nm } => write!(
                f,
                "화소 크기가 올바르지 않습니다(가로 {px_w_nm} nm, 세로 {px_h_nm} nm). {} nm에서 {} nm 사이의 값을 넣어 주세요.",
                Scale::MIN_PX_NM,
                Scale::MAX_PX_NM
            ),
            MeasureError::ZeroLabelInRegion { x, y } => {
                write!(
                    f,
                    "분석 영역 안에 grain 번호가 없는 화소가 있습니다(x={x}, y={y})."
                )
            }
            MeasureError::LineOutOfRange { dir, pos, limit } => write!(
                f,
                "시험선 위치가 영상 밖입니다({} {pos}, 영상에는 {limit}줄이 있습니다).",
                dir_name(*dir)
            ),
            MeasureError::DuplicateLine { dir, pos } => {
                write!(
                    f,
                    "같은 시험선이 두 번 들어 있습니다({} {pos}).",
                    dir_name(*dir)
                )
            }
            MeasureError::BadBondLine { y0, slope } => write!(
                f,
                "접합선 값이 올바르지 않습니다(y0={y0}, 기울기={slope}). 기울기는 -1에서 1 사이여야 합니다."
            ),
            MeasureError::BadMinBridge { value_nm } => write!(
                f,
                "최소 다리 폭이 올바르지 않습니다({value_nm} nm). 0 이상의 값을 넣어 주세요."
            ),
            MeasureError::MaskCrossesLine { side, x, y } => match side {
                Side::Upper => {
                    write!(f, "위 pad 마스크가 접합선 아래로 넘어갑니다(x={x}, y={y}).")
                }
                Side::Lower => {
                    write!(f, "아래 pad 마스크가 접합선 위로 넘어갑니다(x={x}, y={y}).")
                }
            },
            MeasureError::ManualIndexOutOfRange { line, run } => write!(
                f,
                "수동으로 센 값이 없는 구간을 가리킵니다(시험선 {line}, 구간 {run})."
            ),
            MeasureError::ManualDuplicate { line, run } => write!(
                f,
                "같은 구간의 수동 값이 두 번 들어 있습니다(시험선 {line}, 구간 {run})."
            ),
            MeasureError::CountOverflow => write!(f, "개수가 너무 커서 합을 낼 수 없습니다."),
            MeasureError::TooManyLabels => {
                write!(f, "grain 번호가 너무 많아 다시 매길 수 없습니다.")
            }
        }
    }
}

impl std::error::Error for MeasureError {}
