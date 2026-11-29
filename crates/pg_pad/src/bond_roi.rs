//! Cu ROI 안에서 접합선 찾기(분석 2: CASE 1 접합 pad).
//!
//! pad 바깥 절연막에 기대는 [`crate::detect_pad`]의 접합선과 달리, Cu 자동 ROI 안의 단서만으로 접합면을 찾는다.
//! 결과 선은 `y = y0 + slope·x`(영상 화소 가장자리 좌표)다.
//!
//! # 원리
//!
//! 하이브리드 본딩의 접합면은 따로 만든 위·아래 pad가 맞닿은 평평한 면이다. 그래서 영상에 세 가지 흔적이 남는다.
//! 이 세 가지를 따로 찾고, 같은 높이를 가리키는지 본다.
//!
//! 1. **가로 경계가 한 높이에 늘어섬**: 접합 전에 따로 자란 grain들이 접합면에서 끝나므로, 접합면 높이에는
//!    가로 grain 경계가 pad 폭 내내 이어진다(접합면을 넘어 자란 grain이 있는 곳만 끊긴다). 다른 높이에서는
//!    가로 경계가 grain 하나 폭만큼만 이어지고 grain마다 높이가 다르다. 거의 수평인 직선마다 "그 선을 따라
//!    가로 경계가 놓인 열의 비율"을 재고, 그 비율이 다른 높이들에 견주어 유난히 큰 선을 찾는다.
//! 2. **ROI 가장자리의 계단**: 위·아래 pad는 폭이 다르거나 서로 어긋나 있어서, Cu 영역의 왼쪽·오른쪽
//!    가장자리가 접합면 높이에서 계단처럼 옆으로 꺾인다. 가장자리가 몇 행 사이에 옆으로 뛴 크기를 행마다 재고,
//!    둘레 행들(옆벽의 기울기·곡선)과 그 가장자리의 거칠기에 견주어 유난히 큰 곳을 찾는다. pad 경계의 계단은
//!    한쪽으로만 뛰므로, 뛰었다가 되돌아오는 곳(가장자리의 grain 하나가 빠진 자국)은 계단으로 보지 않는다.
//!    계단의 턱은 넓은 pad의 접합면이 절연막과 맞닿은 곳이므로, 턱이 걸친 열에서 Cu와 절연막의 경계를
//!    영상에서 다시 찾아 계단의 높이로 삼는다(ROI 윤곽을 안으로 들인 만큼의 치우침을 없앤다).
//! 3. **줄 선 void**: 덜 붙은 곳은 접합면을 따라 작은 검은 점으로 남는다. ROI 안의 작고 검은 덩어리가
//!    거의 수평인 한 줄에 셋 이상, ROI 폭의 절반 이상에 걸쳐 서 있고, 고르게 흩어진 덩어리가 우연히 그렇게
//!    설 확률이 아주 낮으면 그 줄이다. void로 세는 덩어리는 [`crate::detect_bond_voids`]와 같은 밝기 규칙을 따른다
//!    (속이 검정까지 내려가야 한다). 어두운 grain·쌍정 조각과 잡음 점이 덩어리 수를 불려 우연 확률을 흐리지 않게 한다.
//!
//! # 넓은 띠 (pad에 좁은 stem·via가 이어진 십자형)
//!
//! 접합면에서 마주 붙는 것은 pad이고, pad는 그 뒤로 이어지는 stem·via보다 넓다. 그래서 Cu 영역이 위에서
//! 아래로 가며 **넓어졌다가(위쪽 턱) 다시 좁아지면(아래쪽 턱)** 그 사이의 넓은 띠가 마주 붙은 두 pad이고,
//! 접합면은 그 띠 **안**에 있다. 이때 띠의 위·아래 턱은 pad와 stem 사이의 계단이지 접합면이 아니다.
//!
//! - 띠를 찾았으면 가로 경계 선과 void 줄을 띠의 **가운데 절반**에서만 찾는다. 마주 붙은 두 pad는 같은 종류의
//!   공정으로 만든 것이라 두께가 세 배 넘게 다르지 않다고 보면, 접합면은 띠의 위·아래 끝에서 높이의 1/4보다
//!   안쪽에 있다. 위·아래 턱은 2번 단서로 세지 않고, 띠 안쪽에 계단이 더 있으면(위·아래 pad의 폭이 다르거나
//!   어긋남) 그것만 2번 단서다.
//! - 띠가 있으면 접합면이 그 안에 있다는 것은 모양이 알려 주므로, 혼자서도 뚜렷한 가로 경계 선이 그 안에
//!   있으면 `Auto`다(모양과 무늬가 서로 다른 근거로 같은 답을 가리킨다). void 줄은 Cu 안의 pore나 어두운 쌍정
//!   조각이 우연히 줄 선 것일 수 있어, 띠 안에 있어도 다른 단서와 같은 높이일 때만 `Auto`다.
//! - 뚜렷한 단서가 없으면 띠의 가운데 절반 안에서 덜 뚜렷하게 보이는 가로 경계 선을, 그다음은 우연 확률이 덜 낮은
//!   (10 % 아래) void 줄을, 그것도 없으면 띠의 가운데 높이를 후보로 준다(`NeedsConfirm`). 띠의 가운데는 두 pad의
//!   두께가 같을 때만 맞는 짐작이라, 줄 선 검은 점이 있으면 그쪽이 낫다.
//! - 띠 안쪽의 계단이 한쪽 가장자리에만 있으면 선의 자리를 정하는 데 쓰지 않는다(위·아래 pad의 폭 차이나 어긋남은
//!   양쪽 가장자리에 함께 계단을 낸다. 한쪽만이면 거친 가장자리의 흔들림일 수 있다). 다른 단서와 높이가 다르면
//!   확인을 청하는 데만 쓴다.
//! - 띠는 왼쪽·오른쪽 가장자리가 모두 넓어졌다가 좁아질 때만 본다. 넓어지기만 하거나 좁아지기만 하는 모양
//!   (폭이 다른 두 pad, T자 단독 pad)에는 띠가 없다. 아래 판정을 그대로 쓴다.
//! - 잡음이나 거친 가장자리 때문에 턱이 계단으로 드러나지 않으면 행마다의 ROI 폭으로 띠를 찾는다: 위·아래 끝이
//!   둘 다 가운데보다 좁고, 폭이 몇 행 안에 바뀌는(수평한 턱) 가장 긴 넓은 구간이다.
//!
//! 기준값은 모두 그 영상에서 잰 값에 대한 상대값이다(밝기 잡음, 높이마다의 비율의 흩어짐, 가장자리의 거칠기,
//! ROI의 높이와 폭, 검정 수준). 특정 영상의 밝기·배율·화소 크기·좌표에 맞춘 값은 없다.
//!
//! # 판정
//!
//! - 두 가지 이상이 같은 높이를 가리키고 다른 높이를 가리키는 단서가 없으면 `Auto`.
//! - 한 가지뿐이거나 단서끼리 높이가 다르면 `NeedsConfirm`(후보 선을 주고 확인을 청한다).
//! - 아무것도 없으면 `NotFound`.
//!
//! 1번 단서는 혼자서는 높은 기준(흩어짐의 6배)을 넘어야 받고, 가장 뚜렷한 선이 다른 단서와 같은 높이에
//! 놓였을 때는 낮은 기준(3배)으로 받는다. 수많은 높이 가운데 가장 큰 값이 하필 다른 단서가 가리킨 높이에
//! 놓이는 일은 우연으로는 드물기 때문이다.
//! 선의 자리는 믿을 만한 순서로 고른다: 혼자서도 뚜렷한 가로 경계 선(경계에 맞춘 직선), 계단과 같은 높이의
//! void 줄(void 중심을 이은 직선)이나 가로 경계 선, 계단을 이은 선, 계단이 없을 때의 void 줄.
//!
//! # 한계
//!
//! - 위·아래 pad의 폭이 같고 어긋남도 없으면 계단이 없다. 그때는 가로 경계 하나만 남아 `NeedsConfirm`이다.
//! - 가로 쌍정이 촘촘한 Cu(나노쌍정)에서는 어느 높이에나 가로 경계가 깔려 있어 1번 단서가 드러나지 않는다.
//!   계단만으로 후보를 낸다(`NeedsConfirm`). 턱에 놓인 grain이 절연막만큼 어두워 턱의 면이 보이지 않으면
//!   그 선은 ROI 윤곽을 안으로 들인 만큼(몇 화소) 넓은 pad 쪽으로 치우친다.
//! - 접합면을 넘어 자란 grain이 접합면의 대부분을 차지하면(접합선이 거의 사라진 영상) 가로 경계가 드러나지 않는다.
//! - ROI에 Cu가 아닌 층(배선층·절연막)이 들어 있으면 그 층의 경계가 가장 긴 가로 경계로 잡힌다.
//! - 가로 grain 경계가 pad 폭 내내 한 높이에 놓인 영상(기둥형 grain이 같은 높이에서 끝나는 경우)에서는
//!   그 선이 후보가 될 수 있다(`NeedsConfirm`).
//! - 범프 접합처럼 가장자리가 접합면에서 패였다가 되돌아오는 모양은 계단으로 보지 않는다.
//! - 넓은 띠는 위·아래가 모두 좁아질 때만 안다. stem이 한쪽에만 있고 두 pad의 폭이 다르면(좁아졌다 넓어지는
//!   순서가 십자형과 같다) 띠의 경계에 놓인 접합면을 띠 안에서 찾게 되어 틀린 후보를 낼 수 있다.
//! - T자 단독 pad(넓은 pad 아래 좁은 stem)는 모양만으로는 "폭이 다른 두 pad"와 구별하지 못한다. 턱의 높이를
//!   후보(`NeedsConfirm`)로 내고, 드물게 가로 경계가 우연히 그 높이에 늘어서면 `Auto`가 될 수 있다.
//! - 넓은 띠의 가운데 후보는 두 pad의 두께가 같을 때만 맞는다(두께가 다르면 그 차이의 절반만큼 어긋난다).
//!   두 pad의 두께가 세 배 넘게 다르면 접합면이 띠의 가운데 절반 밖에 있어 찾지 못한다.
//! - 자동 ROI의 가장자리가 패였으면(가장자리 grain이 배경과 밝기가 같아 빠진 곳) 턱을 놓쳐 띠를 찾지 못할 수 있다.
//!   stem이 pad의 한쪽 벽에 붙어 서 있어 턱이 한쪽에만 있는 구조도 띠로 보지 않는다.
//! - 선은 직선 하나다. 접합면이 휘었거나 계단진 영상은 평균 높이만 맞는다.
//!
//! 합성 이미지로만 검증했다. 회사 이미지로 확인해야 하는 잠정 구현이다.

use pg_img::geom::{LineY, Polygon};
use pg_img::{Gray8, Mask};

use crate::types::OutlineStatus;

/// 다룰 수 있는 영상의 최대 화소 수.
const MAX_PIXELS: usize = 200_000_000;
/// ROI의 폭·높이가 이 화소 수에 못 미치면 찾지 않는다(단서를 잴 행·열이 모자라다).
const MIN_SIDE: usize = 32;
/// 길이의 단위 = ROI 높이 / 이 값(최소 2화소). 평균 창·여백·허용 오차를 모두 이 단위로 잡아
/// 배율이 달라도 같은 비율로 본다.
const UNIT_DIV: usize = 64;
/// 접합선 기울기의 한도(약 3.4도). 시료를 눕힐 때 생기는 작은 기울기만 받는다.
const MAX_SLOPE: f64 = 0.06;
/// 살펴볼 기울기 수의 한도(한쪽 방향). 아주 넓고 낮은 ROI에서 계산이 끝없이 늘지 않게 한다.
const MAX_SLOPE_STEPS: usize = 100;
/// 선 하나를 따라 살펴볼 열 수의 한도.
const MAX_SCAN_COLUMNS: usize = 1024;
/// 접합면은 두 pad 사이에 있으므로 ROI 위·아래 끝에서 높이의 1/이 값 안에는 없다고 본다
/// (pad 하나의 두께가 적어도 그만큼은 된다). 위·아랫면의 경계를 접합면으로 잡지 않게 한다.
const END_DIV: usize = 8;
/// 가로 경계로 보는 세로 밝기 차 = grain 안에서 잰 잡음 시그마의 이 배수 이상.
const EDGE_SIGMAS: f64 = 3.0;
/// 그 기준의 하한(DN). 잡음이 없는 영상에서 8비트 반올림을 경계로 보지 않게 한다.
const EDGE_FLOOR_DN: f64 = 1.0;
/// 1번 단서: 선을 따라 가로 경계가 놓인 열의 비율이 다른 높이들의 중앙값보다 흩어짐(시그마)의 이 배수 넘게 커야 한다.
const LINE_SIGMAS: f64 = 6.0;
/// 가장 뚜렷한 선이 다른 단서와 같은 높이일 때 1번 단서를 받는 기준(시그마의 배수).
const LINE_SIGMAS_AT_CUE: f64 = 3.0;
/// 2번 단서: 가장자리가 옆으로 뛴 크기가 그 가장자리의 거칠기의 이 배수 이상이어야 한다.
const STEP_OVER_ROUGH: f64 = 3.0;
/// 가장자리의 거칠기로 삼는 순위: 행마다 잰 "옆으로 뛴 크기" 가운데 작은 쪽에서 이 비율째 값.
/// 계단 하나가 차지하는 행은 전체의 몇 %뿐이라 이 값에는 계단이 아닌 곳의 흔들림만 남는다.
const ROUGH_RANK: f64 = 0.9;
/// 그 기준의 하한(화소). 비스듬한 가장자리를 화소로 칠할 때 생기는 1화소 계단을 넘어야 한다.
const STEP_FLOOR_PX: f64 = 2.0;
/// 계단은 ROI 폭의 이 비율 이상이어야 한다. ROI 윤곽 자체가 그만큼은 흔들리므로 그보다 작은 어긋남은 믿지 않는다.
const STEP_MIN_FRAC: f64 = 0.01;
/// 계단의 턱을 영상에서 다시 찾을 때 훑는 거리의 하한(화소). ROI 윤곽은 Cu 경계에서 몇 화소 안으로 들여져
/// 있으므로([`crate::CuRoiParams::inset_px`]의 기본값 3화소) 그 2배는 훑어야 턱의 면에 닿는다.
const LEDGE_REACH_MIN_PX: usize = 6;
/// 한쪽 가장자리에서 찾는 계단 수의 한도. stem-pad-pad-stem으로 쌓인 구조의 한쪽 가장자리에는 계단이
/// 많아야 셋이다. 하나 더 볼 수 있게 넷까지 찾는다.
const EDGE_STEPS_MAX: usize = 4;
/// 넓은 띠 안에서 접합선을 찾는 범위: 띠의 위·아래 끝에서 띠 높이의 1/이 값보다 안쪽(가운데 절반).
/// 마주 붙은 두 pad의 두께가 세 배 넘게 다르지 않으면 접합면은 이 안에 있다.
const BAND_END_DIV: f64 = 4.0;
/// 3번 단서: 한 줄에 서야 하는 void 수. 두 점은 늘 한 줄이므로 셋부터 줄이다.
const VOID_ROW_MIN: usize = 3;
/// 3번 단서: 고르게 흩어진 덩어리가 우연히 그만큼 한 줄에 설 확률이 이 값 아래여야 한다.
const VOID_CHANCE: f64 = 0.01;
/// 넓은 띠 안에서 다른 단서가 없을 때 후보 선을 void 줄에 놓는 기준(우연 확률). 그때의 다른 선택은 "띠의 가운데"라는
/// 짐작(두 pad의 두께가 같을 때만 맞는다)뿐이므로, 우연일 확률이 이 값 아래인 줄이면 짐작보다 낫다. 후보로만 쓴다.
const VOID_CHANCE_CANDIDATE: f64 = 0.1;
/// 줄 선 void는 ROI 폭의 이 비율 이상에 걸쳐 있어야 한다(접합면을 따라 늘어선 것이지 한 grain 안에 뭉친 것이 아니다).
const VOID_SPAN_FRAC: f64 = 0.5;
/// void 덩어리의 최소 화소 수(2x2). 이보다 작으면 잡음과 구별하지 못한다.
const VOID_MIN_PX: usize = 4;
/// void 덩어리의 높이는 ROI 높이의 1/이 값 이하(grain보다 훨씬 작다). 검정에 가까운 grain을 void로 보지 않게 한다.
const VOID_HEIGHT_DIV: usize = 16;
/// 덩어리가 이보다 많으면 void가 아니라 무늬로 보고 3번 단서를 쓰지 않는다.
const VOID_MAX_BLOBS: usize = 4096;

// 사유 문구. 화면에 그대로 보이므로 결과와 사용자가 할 일만 적는다.
const REASON_BAD_INPUT: &str =
    "영상이나 분석 영역이 올바르지 않아 접합선을 찾지 못했습니다. 그림에서 선을 끌어 놓아 주세요.";
const REASON_TOO_SMALL: &str =
    "분석 영역이 너무 작아 접합선을 찾지 못했습니다. 그림에서 선을 끌어 놓아 주세요.";
const REASON_NO_MEMORY: &str =
    "메모리가 모자라 접합선을 찾지 못했습니다. 그림에서 선을 끌어 놓아 주세요.";
const REASON_NOT_FOUND: &str = "접합선을 찾지 못했습니다. 그림에서 선을 끌어 놓아 주세요.";
const REASON_ONE_CUE: &str =
    "접합선 후보를 찾았습니다. 맞는지 봐 주세요. 틀리면 선을 끌어 옮기세요.";
const REASON_CONFLICT: &str = "접합선으로 보이는 높이가 둘 이상입니다. 그은 선이 맞는지 봐 주세요. 틀리면 선을 끌어 옮기세요.";
const REASON_BAND_VOIDS: &str = "접합선이 뚜렷하게 보이지 않아 넓은 부분 안에 줄지어 선 검은 점(void)을 따라 후보 선을 그었습니다. 맞는지 봐 주세요. 틀리면 선을 끌어 옮기세요.";
const REASON_BAND_CENTER: &str = "접합선이 뚜렷하게 보이지 않아 넓은 부분의 가운데에 후보 선을 그었습니다. 맞는지 봐 주세요. 틀리면 선을 끌어 옮기세요.";

/// ROI 안 접합선 찾기 결과.
#[derive(Debug, Clone, PartialEq)]
pub struct RoiBondDetection {
    /// 찾은 선. 못 찾았으면 `None`.
    pub line: Option<LineY>,
    /// `Auto`: 자신 있음(확인 없이 써도 됨). `NeedsConfirm`: 후보(눈으로 확인 필요). `NotFound`: 못 찾음.
    pub status: OutlineStatus,
    /// 상태의 사유(한국어 한 줄씩, 화면에 그대로 보임). `Auto`면 비어 있다.
    pub reasons: Vec<String>,
}

/// 회색 영상과 Cu ROI를 받아 ROI 안의 접합선을 찾는다. 같은 입력이면 늘 같은 결과다.
///
/// 영상·ROI가 올바르지 않거나 너무 작으면 panic하지 않고 `NotFound`와 사유를 돌려준다.
pub fn detect_bond_in_roi(gray: &Gray8, roi: &Polygon) -> RoiBondDetection {
    let found = analyze(gray, roi).map(|a| a.decide());
    match found {
        Ok(Some((line, reason))) => RoiBondDetection {
            line: Some(line),
            status: if reason.is_some() {
                OutlineStatus::NeedsConfirm
            } else {
                OutlineStatus::Auto
            },
            reasons: reason.iter().map(|r| r.to_string()).collect(),
        },
        Ok(None) => not_found(REASON_NOT_FOUND),
        Err(reason) => not_found(reason),
    }
}

/// 찾지 못한 결과.
fn not_found(reason: &str) -> RoiBondDetection {
    RoiBondDetection {
        line: None,
        status: OutlineStatus::NotFound,
        reasons: vec![reason.to_string()],
    }
}

/// 메모리가 모자라면 `None`을 돌려주는 버퍼 할당.
fn try_vec<T: Copy>(n: usize, value: T) -> Option<Vec<T>> {
    let mut v = Vec::new();
    v.try_reserve_exact(n).ok()?;
    v.resize(n, value);
    Some(v)
}

/// 값들의 중앙값(순서는 바뀐다). 비어 있으면 0.
fn median(values: &mut [f64]) -> f64 {
    if values.is_empty() {
        return 0.0;
    }
    let mid = values.len() / 2;
    *values.select_nth_unstable_by(mid, f64::total_cmp).1
}

/// 중앙값과 흩어짐(중앙값 절대 편차로 잰 시그마).
fn center_and_spread(values: &mut [f64]) -> (f64, f64) {
    let med = median(values);
    values.iter_mut().for_each(|v| *v = (*v - med).abs());
    (med, 1.4826 * median(values))
}

/// ROI의 기하. 좌표는 ROI를 둘러싼 상자 안의 것이다(열 `0..bw`, 행 `0..bh`).
/// 세로 자리는 화소 가장자리 좌표로 센다: 가장자리 `j`는 행 `j - 1`과 행 `j` 사이다.
struct Geo {
    /// 상자의 왼쪽 위(영상 좌표).
    x0: usize,
    y0: usize,
    /// 상자의 폭과 높이.
    bw: usize,
    bh: usize,
    /// 열마다 ROI의 첫 행과 마지막 행(ROI가 없는 열은 `top > bot`).
    top: Vec<usize>,
    bot: Vec<usize>,
    /// 행마다 ROI의 첫 열과 마지막 열(ROI가 없는 행은 `lft > rgt`).
    lft: Vec<usize>,
    rgt: Vec<usize>,
    /// 길이의 단위(화소).
    unit: usize,
    /// 세로 평균 창의 행 수이자 선 둘레에서 경계를 받는 반폭(단위의 절반, 최소 1).
    half: usize,
    /// 접합선이 있을 수 있는 가장자리 좌표의 범위(양 끝 포함).
    lo: usize,
    hi: usize,
    /// 살펴볼 기울기들(0, +, -, ... 순서).
    slopes: Vec<f64>,
}

impl Geo {
    /// 마스크에서 기하를 잰다. ROI가 없거나 너무 작으면 `None`.
    fn measure(mask: &Mask) -> Option<Geo> {
        let (w, h) = (mask.w, mask.h);
        let (mut x0, mut x1, mut y0, mut y1) = (usize::MAX, 0usize, usize::MAX, 0usize);
        for (y, row) in mask.data.chunks_exact(w).enumerate() {
            let Some(first) = row.iter().position(|&m| m != 0) else {
                continue;
            };
            let last = row.iter().rposition(|&m| m != 0).unwrap_or(first);
            x0 = x0.min(first);
            x1 = x1.max(last);
            y0 = y0.min(y);
            y1 = y1.max(y);
        }
        if x0 > x1 || y0 > y1 || y1 >= h {
            return None;
        }
        let (bw, bh) = (x1 - x0 + 1, y1 - y0 + 1);
        if bw < MIN_SIDE || bh < MIN_SIDE {
            return None;
        }
        let mut top = vec![usize::MAX; bw];
        let mut bot = vec![0usize; bw];
        let mut lft = vec![usize::MAX; bh];
        let mut rgt = vec![0usize; bh];
        for y in 0..bh {
            let row = &mask.data[(y0 + y) * w + x0..(y0 + y) * w + x0 + bw];
            for (x, &m) in row.iter().enumerate() {
                if m != 0 {
                    top[x] = top[x].min(y);
                    bot[x] = y;
                    lft[y] = lft[y].min(x);
                    rgt[y] = x;
                }
            }
        }
        let unit = (bh / UNIT_DIV).max(2);
        let half = (unit / 2).max(1);
        // 이웃한 두 기울기의 선이 ROI 양 끝에서 `half`행 넘게 벌어지지 않게 촘촘히 잡는다.
        let mut ds = 2.0 * half as f64 / bw as f64;
        let mut steps = (MAX_SLOPE / ds).floor() as usize;
        if steps > MAX_SLOPE_STEPS {
            steps = MAX_SLOPE_STEPS;
            ds = MAX_SLOPE / steps as f64;
        }
        let mut slopes = vec![0.0];
        for k in 1..=steps {
            slopes.push(k as f64 * ds);
            slopes.push(-(k as f64) * ds);
        }
        Some(Geo {
            x0,
            y0,
            bw,
            bh,
            top,
            bot,
            lft,
            rgt,
            unit,
            half,
            lo: bh / END_DIV,
            hi: bh - bh / END_DIV,
            slopes,
        })
    }

    /// 상자의 가로 가운데(화소 가장자리 좌표).
    fn xc(&self) -> f64 {
        self.bw as f64 / 2.0
    }

    /// 열 `x`의 화소 중심이 가운데에서 떨어진 거리.
    fn dx(&self, x: usize) -> f64 {
        x as f64 + 0.5 - self.xc()
    }

    /// 단서끼리 "같은 높이"로 보는 거리(화소): 단위의 2배, 최소 4화소.
    fn tolerance(&self) -> f64 {
        (2 * self.unit).max(4) as f64
    }

    /// 계단의 턱을 영상에서 다시 찾을 때 훑는 거리(화소): 단위의 2배, 최소 [`LEDGE_REACH_MIN_PX`].
    fn ledge_reach(&self) -> usize {
        (2 * self.unit).max(LEDGE_REACH_MIN_PX)
    }
}

/// 상자 좌표의 선: 가운데 열에서의 높이(가장자리 좌표)와 기울기.
#[derive(Debug, Clone, Copy, PartialEq)]
struct BoxLine {
    yc: f64,
    slope: f64,
}

impl BoxLine {
    /// 가운데에서 `dx`만큼 떨어진 곳의 높이.
    fn y_at(&self, dx: f64) -> f64 {
        self.yc + self.slope * dx
    }
}

/// 가로 경계 지도: 세로 밝기 차와, 열마다 위에서부터 센 경계의 수.
struct Edges {
    /// `(bh + 1) x bw`. 가장자리 `j`, 열 `x`에서 아래쪽 평균 - 위쪽 평균(DN). 볼 수 없는 곳은 NaN.
    grad: Vec<f32>,
    /// `(bh + 2) x bw`. `pre[r * bw + x]` = 열 `x`에서 가장자리 `j < r`에 놓인 경계의 수.
    pre: Vec<u32>,
    /// 열마다 볼 수 있는 가장자리 범위(양 끝 포함). 볼 수 없는 열은 `(1, 0)`.
    span: Vec<(usize, usize)>,
    /// 경계로 보는 세로 밝기 차의 기준(DN). 이 영상의 잡음에서 정한 값이다.
    limit: f64,
}

impl Edges {
    /// 가로 경계 지도를 만든다.
    ///
    /// 근거(1번 단서): 접합면에서는 위아래 grain의 밝기가 다르므로 세로로 밝기가 바뀐다. 가로로 `2·unit + 1`
    /// 화소를 평균해 세로 경계는 지우고 가로 경계만 남긴다. ROI 위·아랫면에서 `unit` 안쪽은 보지 않는다
    /// (면의 번진 경계를 grain 경계로 세지 않게).
    fn build(gray: &Gray8, mask: &Mask, g: &Geo) -> Option<Edges> {
        let (w, bw, bh) = (gray.w, g.bw, g.bh);
        let (u, v) = (g.unit, g.half);
        // 가로 평균(ROI 안의 화소만).
        let mut smooth = try_vec(bw.checked_mul(bh)?, f32::NAN)?;
        let mut sum = vec![0u32; bw + 1];
        let mut cnt = vec![0u32; bw + 1];
        for y in 0..bh {
            let at = (g.y0 + y) * w + g.x0;
            for x in 0..bw {
                let inside = mask.data[at + x] != 0;
                sum[x + 1] = sum[x]
                    + if inside {
                        u32::from(gray.data[at + x])
                    } else {
                        0
                    };
                cnt[x + 1] = cnt[x] + u32::from(inside);
            }
            for x in 0..bw {
                if mask.data[at + x] != 0 {
                    let (a, b) = (x.saturating_sub(u), (x + u + 1).min(bw));
                    smooth[y * bw + x] = (sum[b] - sum[a]) as f32 / (cnt[b] - cnt[a]) as f32;
                }
            }
        }
        // 세로 밝기 차: 가장자리 아래 `v`행 평균 - 위 `v`행 평균.
        let mut grad = try_vec((bh + 1).checked_mul(bw)?, f32::NAN)?;
        let mut span = vec![(1usize, 0usize); bw];
        let margin = u + v;
        // 열마다 위에서부터의 누적합(ROI의 구멍은 0으로 두고 따로 센다).
        let mut acc = vec![0.0f64; bh + 1];
        let mut holes = vec![0u32; bh + 1];
        for x in 0..bw {
            if g.top[x] > g.bot[x] || g.bot[x] + 1 < g.top[x] + 2 * margin {
                continue;
            }
            for y in 0..bh {
                let s = smooth[y * bw + x];
                acc[y + 1] = acc[y] + if s.is_finite() { f64::from(s) } else { 0.0 };
                holes[y + 1] = holes[y] + u32::from(!s.is_finite());
            }
            let (a, b) = (g.top[x] + margin, g.bot[x] + 1 - margin);
            span[x] = (a, b);
            for j in a..=b {
                // 창에 구멍이 걸리면 그 자리는 볼 수 없는 곳으로 남긴다.
                if holes[j + v] == holes[j - v] {
                    let (up, down) = (acc[j] - acc[j - v], acc[j + v] - acc[j]);
                    grad[j * bw + x] = ((down - up) / v as f64) as f32;
                }
            }
        }
        drop(smooth);
        // 잡음: 대부분의 자리는 grain 안이므로 |밝기 차|의 중앙값이 잡음 수준이다(1/16 DN 칸으로 센다).
        let mut hist = vec![0u64; 4096];
        let mut total = 0u64;
        for &d in &grad {
            if d.is_finite() {
                hist[((d.abs() * 16.0) as usize).min(4095)] += 1;
                total += 1;
            }
        }
        if total == 0 {
            return None;
        }
        let mut acc = 0u64;
        let mid = hist
            .iter()
            .position(|&c| {
                acc += c;
                acc * 2 >= total
            })
            .unwrap_or(0);
        let sigma = (mid as f64 + 0.5) / 16.0 / 0.6745;
        let limit = (EDGE_SIGMAS * sigma).max(EDGE_FLOOR_DN) as f32;
        // 경계: 기준을 넘고, 그 열에서 위아래 이웃보다 작지 않은 곳(번진 경계의 가운데).
        let mut pre = try_vec((bh + 2).checked_mul(bw)?, 0u32)?;
        let size = |j: usize, x: usize| {
            let d = grad[j * bw + x];
            if d.is_finite() { d.abs() } else { 0.0 }
        };
        for j in 0..=bh {
            for x in 0..bw {
                let d = size(j, x);
                let edge = d >= limit
                    && (j == 0 || d >= size(j - 1, x))
                    && (j == bh || d >= size(j + 1, x));
                pre[(j + 1) * bw + x] = pre[j * bw + x] + u32::from(edge);
            }
        }
        Some(Edges {
            grad,
            pre,
            span,
            limit: f64::from(limit),
        })
    }

    /// 열 `x`에서 가장자리 `j` 둘레 `half` 안에 경계가 있는지.
    fn has_edge(&self, g: &Geo, x: usize, j: usize) -> bool {
        let a = j.saturating_sub(g.half);
        let b = (j + g.half + 1).min(g.bh + 1);
        self.pre[b * g.bw + x] > self.pre[a * g.bw + x]
    }
}

/// 높이마다(가운데 열의 가장자리 좌표 `lo..=hi`) 가장 좋은 기울기에서의 "가로 경계가 놓인 열의 비율".
struct Coverage {
    /// 비율. 선이 ROI를 충분히 지나지 않는 높이는 NaN.
    cov: Vec<f64>,
    /// 그 비율을 낸 기울기.
    slope: Vec<f64>,
    /// 높이들에 걸친 중앙값과 흩어짐.
    med: f64,
    sigma: f64,
}

impl Coverage {
    /// 근거(1번 단서): 접합면에서는 가로 경계가 pad 폭 내내 이어지고, 다른 높이에서는 grain 하나 폭만큼만 이어진다.
    fn scan(e: &Edges, g: &Geo) -> Coverage {
        let n = g.hi - g.lo + 1;
        let mut cov = vec![f64::NAN; n];
        let mut slope = vec![0.0f64; n];
        // 가로로 `2·unit + 1`화소를 평균했으므로 이웃 열은 같은 것을 본다. `half`열마다 하나씩만 센다.
        let stride = g.half.max(g.bw.div_ceil(MAX_SCAN_COLUMNS));
        let xs: Vec<usize> = (0..g.bw).step_by(stride).collect();
        // 선이 ROI 폭의 1/4도 지나지 않으면 pad 폭에 걸친 선이 아니다.
        let need = (xs.len() / 4).max(8);
        let mut dy = vec![0i64; xs.len()];
        for &s in &g.slopes {
            for (d, &x) in dy.iter_mut().zip(&xs) {
                *d = (s * g.dx(x)).round() as i64;
            }
            for (k, (best, best_slope)) in cov.iter_mut().zip(slope.iter_mut()).enumerate() {
                let yc = (g.lo + k) as i64;
                let (mut hits, mut valid) = (0usize, 0usize);
                for (&d, &x) in dy.iter().zip(&xs) {
                    let j = yc + d;
                    let (a, b) = e.span[x];
                    if j < a as i64 || j > b as i64 {
                        continue;
                    }
                    valid += 1;
                    hits += usize::from(e.has_edge(g, x, j as usize));
                }
                if valid < need {
                    continue;
                }
                let c = hits as f64 / valid as f64;
                if best.is_nan() || c > *best {
                    *best = c;
                    *best_slope = s;
                }
            }
        }
        let mut seen: Vec<f64> = cov.iter().copied().filter(|c| c.is_finite()).collect();
        let (med, sigma) = center_and_spread(&mut seen);
        Coverage {
            cov,
            slope,
            med,
            // 비율이 어디서나 같은 영상에서 0으로 나누지 않게 하는 하한(비율 1 %).
            sigma: sigma.max(0.01),
        }
    }

    /// 비율이 가장 큰 높이의 선과, 그 비율이 중앙값보다 흩어짐의 몇 배 큰지.
    ///
    /// `range`(가운데 열에서의 높이 범위)를 주면 그 안의 높이만 본다. 견주는 중앙값과 흩어짐은 늘 모든 높이의 것이다.
    fn peak(&self, g: &Geo, range: Option<(f64, f64)>) -> Option<(BoxLine, f64)> {
        let inside = |k: usize| {
            let y = (g.lo + k) as f64;
            range.is_none_or(|(a, b)| y >= a && y <= b)
        };
        let mut best: Option<(usize, f64)> = None;
        for (k, &c) in self.cov.iter().enumerate() {
            if c.is_finite() && inside(k) && best.is_none_or(|(_, bc)| c > bc) {
                best = Some((k, c));
            }
        }
        let (k, c) = best?;
        let line = BoxLine {
            yc: (g.lo + k) as f64,
            slope: self.slope[k],
        };
        Some((line, (c - self.med) / self.sigma))
    }
}

/// 찾은 선을 그 둘레의 경계에 맞춰 다듬는다: 열마다 선 둘레에서 가장 뚜렷한 경계의 자리를 모아 직선을 맞춘다.
fn refine(e: &Edges, g: &Geo, line: BoxLine) -> BoxLine {
    // 최소제곱 합: 개수, Σdx, Σr, Σdx², Σdx·r (r = 경계 자리 - 선).
    let (mut n, mut sx, mut sr, mut sxx, mut sxr) = (0.0f64, 0.0f64, 0.0f64, 0.0f64, 0.0f64);
    for x in 0..g.bw {
        let dx = g.dx(x);
        let y = line.y_at(dx);
        let j = y.round() as i64;
        let (a, b) = e.span[x];
        if j < a as i64 || j > b as i64 || !e.has_edge(g, x, j as usize) {
            continue;
        }
        let j = j as usize;
        let (from, to) = (j.saturating_sub(g.half).max(a), (j + g.half).min(b));
        let mut best = (j, -1.0f32);
        for r in from..=to {
            let d = e.grad[r * g.bw + x];
            if d.is_finite() && d.abs() > best.1 {
                best = (r, d.abs());
            }
        }
        let r = best.0 as f64 - y;
        n += 1.0;
        sx += dx;
        sr += r;
        sxx += dx * dx;
        sxr += dx * r;
    }
    if n < 2.0 {
        return line;
    }
    let det = n * sxx - sx * sx;
    let (shift, tilt) = if det > 1e-9 {
        ((sxx * sr - sx * sxr) / det, (n * sxr - sx * sr) / det)
    } else {
        (sr / n, 0.0)
    };
    BoxLine {
        yc: line.yc + shift,
        slope: (line.slope + tilt).clamp(-MAX_SLOPE, MAX_SLOPE),
    }
}

/// ROI 가장자리의 계단 하나: 자리(가운데에서 떨어진 가로 거리, 가장자리 좌표의 높이)와 옆으로 뛴 크기.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Step {
    dx: f64,
    y: f64,
    size: f64,
    /// 계단 바로 위와 바로 아래에서 가장자리가 놓인 열(상자 좌표). 그 사이가 계단의 턱이다.
    above: usize,
    below: usize,
}

impl Step {
    /// 가장자리가 아래로 가며 오른쪽으로 뛰는지.
    fn moves_right(&self) -> bool {
        self.below > self.above
    }
}

/// 한쪽 가장자리에서 행마다 "옆으로 뛴 크기"를 잰다: `2·unit`행 사이에 가장자리가 옆으로 움직인 양에서
/// 둘레(위아래 `4·unit`행)의 중앙값을 뺀 값. 옆벽의 기울기와 둥근 모양은 중앙값으로 빠지고 계단만 남는다.
/// 잴 수 없는 행은 NaN. 가장자리가 너무 짧으면 `None`.
fn edge_excess(edge: &[Option<usize>], g: &Geo) -> Option<Vec<f64>> {
    let (k, n) = (g.unit, edge.len());
    if n < 2 * k + 1 {
        return None;
    }
    // 행 y에서 가장자리가 `2k`행 사이에 옆으로 움직인 양.
    let jump: Vec<f64> = (0..n)
        .map(|y| {
            if y < k || y + k >= n {
                return f64::NAN;
            }
            match (edge[y - k], edge[y + k]) {
                (Some(a), Some(b)) => b as f64 - a as f64,
                _ => f64::NAN,
            }
        })
        .collect();
    // 둘레(위아래 4k행)의 중앙값을 뺀다.
    let mut buf: Vec<f64> = Vec::with_capacity(8 * k + 1);
    Some(
        (0..n)
            .map(|y| {
                if !jump[y].is_finite() {
                    return f64::NAN;
                }
                buf.clear();
                buf.extend(
                    jump[y.saturating_sub(4 * k)..(y + 4 * k + 1).min(n)]
                        .iter()
                        .filter(|v| v.is_finite()),
                );
                jump[y] - median(&mut buf)
            })
            .collect(),
    )
}

/// 계단으로 보는 "옆으로 뛴 크기"의 기준. `sizes`는 접합선이 있을 수 있는 높이에서 잰 |뛴 크기|들이다(순서는 바뀐다).
/// 그 가장자리의 거칠기(높은 순위 값)의 몇 배, ROI 폭의 일정 비율, 화소 계단 가운데 가장 큰 값이다.
fn step_limit(sizes: &mut [f64], g: &Geo) -> Option<f64> {
    if sizes.is_empty() {
        return None;
    }
    let rank = ((ROUGH_RANK * (sizes.len() - 1) as f64) as usize).min(sizes.len() - 1);
    let rough = *sizes.select_nth_unstable_by(rank, f64::total_cmp).1;
    Some(
        (STEP_OVER_ROUGH * rough)
            .max(STEP_MIN_FRAC * g.bw as f64)
            .max(STEP_FLOOR_PX),
    )
}

/// 행 `y`에서 가장 크게 뛴 계단 하나의 자리와 크기를 정한다. 돌려주는 것: 계단과, 그 계단이 걸친 행 범위.
/// 계단 하나는 `2·unit`행에 걸쳐 같은 값을 낸다. 그 구간의 가운데가 계단의 자리다.
fn step_at(
    edge: &[Option<usize>],
    excess: &[f64],
    y: usize,
    g: &Geo,
) -> Option<(Step, (usize, usize))> {
    let (k, n) = (g.unit, edge.len());
    let top = excess[y];
    let same = |v: f64| v.is_finite() && v * top > 0.0 && v.abs() >= 0.5 * top.abs();
    let (mut a, mut b) = (y, y);
    while a > 0 && same(excess[a - 1]) {
        a -= 1;
    }
    while b + 1 < n && same(excess[b + 1]) {
        b += 1;
    }
    let row = (a + b) as f64 / 2.0;
    let (ya, yb) = (a.saturating_sub(k), (b + k).min(n - 1));
    let (p, q) = match (edge[ya], edge[yb]) {
        (Some(p), Some(q)) => (p, q),
        _ => return None,
    };
    let step = Step {
        dx: (p + q) as f64 / 2.0 + 0.5 - g.xc(),
        y: row + 0.5,
        size: top.abs(),
        above: p,
        below: q,
    };
    Some((step, (a, b)))
}

/// 한쪽 가장자리(행마다의 열 번호. 없는 행은 `None`)에서 가장 큰 계단을 찾는다.
///
/// 근거(2번 단서): 위·아래 pad의 폭이 다르거나 어긋나 있으면 Cu 가장자리가 접합면 높이에서 옆으로 뛴다.
/// - 옆벽의 기울기와 둥근 모양은 둘레 행들의 중앙값으로 빼고, 남은 값이 그 가장자리의 거칠기보다 훨씬 클 때만 계단이다.
/// - pad 경계의 계단은 한쪽으로만 뛴다(뛴 뒤에는 다른 pad의 옆벽이 이어진다). 같은 가장자리에 반대쪽으로
///   되돌아오는 곳이 있으면 가장자리의 grain 하나가 빠지거나 불거진 자국이므로 계단으로 보지 않는다.
fn find_step(edge: &[Option<usize>], g: &Geo) -> Option<Step> {
    let n = edge.len();
    let excess = edge_excess(edge, g)?;
    // 가장자리의 거칠기: 접합선이 있을 수 있는 높이에서 잰 |남은 값|의 높은 순위 값.
    let mut sizes: Vec<f64> = excess[g.lo.min(n)..g.hi.min(n)]
        .iter()
        .filter(|v| v.is_finite())
        .map(|v| v.abs())
        .collect();
    let limit = step_limit(&mut sizes, g)?;
    // 접합선이 있을 수 있는 높이에서 가장 큰 곳.
    let mut best: Option<usize> = None;
    for y in g.lo..g.hi.min(n) {
        if excess[y].is_finite() && best.is_none_or(|b| excess[y].abs() > excess[b].abs()) {
            best = Some(y);
        }
    }
    let y = best?;
    let top = excess[y];
    if top.abs() < limit {
        return None;
    }
    // 한쪽으로만 뛰는지: 반대쪽으로 절반 넘게 되돌아오는 곳이 있으면 계단이 아니다.
    let returns = excess[g.lo.min(n)..g.hi.min(n)]
        .iter()
        .any(|&v| v.is_finite() && v * top < 0.0 && v.abs() >= 0.5 * top.abs());
    if returns {
        return None;
    }
    step_at(edge, &excess, y, g).map(|(step, _)| step)
}

/// 한쪽 가장자리의 계단을 모두 찾는다(위에서 아래 순서). 넓은 띠를 찾는 데 쓴다.
///
/// [`find_step`]과 같은 값(둘레의 중앙값을 뺀 "옆으로 뛴 크기")과 같은 기준을 쓰되,
/// - 가장 큰 것부터 차례로 여럿을 찾는다. 이미 찾은 계단이 걸친 행은 거칠기를 잴 때 뺀다(계단이 여럿이면
///   계단 자신이 거칠기로 잡혀 기준이 올라가는 것을 막는다).
/// - ROI 위·아래 끝 가까이도 본다. pad와 stem 사이의 턱은 stem이 짧으면 끝 가까이에 있다.
///   대신 계단의 바로 위와 바로 아래에 옆벽이 `2·unit`행씩 이어져야 한다. 옆벽은 45도보다 가파르므로 그 사이에
///   가장자리가 옆으로 `2·unit`화소 넘게 움직이지 않는다. 조금 기운 윗면·아랫면이 ROI 끝의 몇 행에 걸쳐 가장자리를
///   옆으로 길게 끄는 것(계단처럼 보이지만 그 너머에 Cu가 없다)을 계단으로 세지 않기 위해서다.
/// - 밖으로 나갔다가 되돌아오는 계단은 그대로 둔다. 십자형의 가장자리는 위쪽 턱에서 밖으로 나갔다가 아래쪽
///   턱에서 되돌아온다. 반대로 안으로 패였다가 되돌아오는 곳(안으로 뛴 바로 다음 계단이 밖으로 뛰고 크기가
///   비슷하다)은 [`find_step`]과 같이 가장자리의 grain 하나가 빠진 자국으로 보고 둘 다 뺀다.
///
/// `left`는 왼쪽 가장자리인지다(왼쪽 가장자리는 오른쪽으로 뛰면 안으로 들어간다).
fn find_steps(edge: &[Option<usize>], g: &Geo, left: bool) -> Vec<Step> {
    let (k, n) = (g.unit, edge.len());
    let Some(excess) = edge_excess(edge, g) else {
        return Vec::new();
    };
    let mut taken = vec![false; n];
    let mut out: Vec<Step> = Vec::new();
    // 한 번 볼 때마다 적어도 `2·unit`행(높이의 1/32)을 쓴 것으로 치므로 `UNIT_DIV`번이면 모든 행을 다 본다.
    for _ in 0..UNIT_DIV {
        if out.len() >= EDGE_STEPS_MAX {
            break;
        }
        let mut sizes: Vec<f64> = (g.lo.min(n)..g.hi.min(n))
            .filter(|&y| !taken[y] && excess[y].is_finite())
            .map(|y| excess[y].abs())
            .collect();
        let Some(limit) = step_limit(&mut sizes, g) else {
            break;
        };
        let mut best: Option<usize> = None;
        for y in 0..n {
            if !taken[y]
                && excess[y].is_finite()
                && best.is_none_or(|b| excess[y].abs() > excess[b].abs())
            {
                best = Some(y);
            }
        }
        let Some(y) = best.filter(|&y| excess[y].abs() >= limit) else {
            break;
        };
        // 계단 둘레(턱이 뭉개져 값이 덜 뛴 행)까지 쓴 것으로 친다. 계단을 정하지 못했으면 그 행 둘레만 친다.
        let found = step_at(edge, &excess, y, g);
        let (a, b) = found.map_or((y, y), |(_, run)| run);
        for t in &mut taken[a.saturating_sub(k)..(b + k + 1).min(n)] {
            *t = true;
        }
        let Some((step, _)) = found else {
            continue;
        };
        // 행 `from`과 `from + 2k` 사이가 옆벽인지: 두 행 모두 가장자리가 있고 옆으로 `2k`화소 넘게 움직이지 않는다.
        let wall = |from: Option<usize>| {
            let Some(from) = from.filter(|&f| f + 2 * k < n) else {
                return false;
            };
            match (edge[from], edge[from + 2 * k]) {
                (Some(p), Some(q)) => p.abs_diff(q) <= 2 * k,
                _ => false,
            }
        };
        if wall(a.checked_sub(3 * k)) && wall(Some(b + k)) {
            out.push(step);
        }
    }
    out.sort_by(|p, q| p.y.total_cmp(&q.y));
    // 안으로 패였다가 되돌아오는 곳을 뺀다.
    let inward = |s: &Step| s.moves_right() == left;
    let mut i = 0;
    while i + 1 < out.len() {
        let (a, b) = (out[i], out[i + 1]);
        if inward(&a) && !inward(&b) && a.size.min(b.size) >= 0.5 * a.size.max(b.size) {
            out.drain(i..i + 2);
            i = i.saturating_sub(1);
        } else {
            i += 1;
        }
    }
    out
}

/// 넓은 띠: Cu 영역이 위에서 아래로 가며 넓어졌다가 다시 좁아질 때 그 사이(마주 붙은 두 pad).
#[derive(Debug, Clone, Copy, PartialEq)]
struct Band {
    /// 띠의 위·아래 경계(턱의 높이, 가장자리 좌표).
    top: f64,
    bottom: f64,
    /// 띠의 가운데를 지나는 선(위·아래 턱의 한가운데).
    mid: BoxLine,
    /// 띠 안쪽에 있는 계단(왼쪽·오른쪽 가장자리에서 가장 큰 것). 위·아래 pad의 폭이 다르거나 어긋난 자리다.
    inner: [Option<Step>; 2],
}

impl Band {
    /// 왼쪽·오른쪽 가장자리의 계단들(위에서 아래 순서)에서 넓은 띠를 찾는다.
    ///
    /// 근거: 접합면에서 마주 붙는 것은 pad이고 pad는 그 뒤의 stem·via보다 넓다. 그래서 위에서 아래로 가며
    /// 맨 처음 만나는 계단에서 넓어지고(stem → pad) 맨 마지막 계단에서 좁아지면(pad → stem), 그 사이가 두 pad다.
    /// - **양쪽 가장자리가 모두** 그래야 한다. stem은 pad의 안쪽에 서 있어 턱이 pad 양쪽에 생긴다. 한쪽 가장자리만
    ///   넓어졌다 좁아지는 것은 ROI 가장자리의 흠(모서리의 grain 하나가 빠진 자국)일 수 있어 띠로 보지 않는다.
    /// - 넓어지기만 하거나 좁아지기만 하면(폭이 다른 두 pad, T자 단독 pad), 또는 한쪽은 좁아지고 다른 쪽은
    ///   넓어지면(옆으로 어긋난 두 pad) 띠가 없다.
    /// - 가장자리마다 따로 보므로 시료가 조금 기울어 왼쪽과 오른쪽 턱의 높이가 달라도 된다.
    fn find(steps: &[Vec<Step>; 2], g: &Geo) -> Option<Band> {
        // 가장자리마다 (맨 위 계단, 맨 아래 계단, 그 사이의 계단들). 왼쪽 가장자리는 왼쪽으로, 오른쪽 가장자리는
        // 오른쪽으로 뛰면 넓어지는 것이다. 맨 위가 넓어지고 맨 아래가 좁아져야 한다.
        let ends = |side: usize| {
            let list = &steps[side];
            let widens = |s: &Step| s.moves_right() == (side == 1);
            let (first, last) = (list.first()?, list.last()?);
            (list.len() >= 2 && widens(first) && !widens(last))
                .then(|| (*first, *last, &list[1..list.len() - 1]))
        };
        let (left, right) = (ends(0)?, ends(1)?);
        let (top, bottom) = (left.0.y.max(right.0.y), left.1.y.min(right.1.y));
        // 위·아래 턱이 서로 다른 높이로 갈릴 만큼은 떨어져 있어야 한다.
        if bottom - top <= 2.0 * g.tolerance() {
            return None;
        }
        // 가운데 선: 가장자리마다 위 턱과 아래 턱의 한가운데 점을 잡아 잇는다(시료가 조금 기울어도 따라간다).
        let mid_of = |e: &(Step, Step, &[Step])| ((e.0.dx + e.1.dx) / 2.0, (e.0.y + e.1.y) / 2.0);
        let (l, r) = (mid_of(&left), mid_of(&right));
        let slope = if r.0 > l.0 {
            (r.1 - l.1) / (r.0 - l.0)
        } else {
            f64::NAN
        };
        let mid = if slope.abs() <= MAX_SLOPE {
            BoxLine {
                yc: l.1 - slope * l.0,
                slope,
            }
        } else {
            BoxLine {
                yc: (l.1 + r.1) / 2.0,
                slope: 0.0,
            }
        };
        let mut band = Band {
            top,
            bottom,
            mid,
            inner: [None, None],
        };
        // 띠 안쪽의 계단: 가장자리마다 가장 큰 것. 접합선이 있을 수 있는 높이(띠의 가운데 절반)의 것만 받는다.
        // 턱 바로 옆의 작은 계단은 뭉개진 턱의 일부다.
        let (from, to) = band.range();
        let (from, to) = (from.max(g.lo as f64), to.min(g.hi as f64));
        let biggest = |list: &[Step]| {
            let mut best: Option<Step> = None;
            for s in list {
                if s.y >= from && s.y <= to && best.is_none_or(|b| s.size > b.size) {
                    best = Some(*s);
                }
            }
            best
        };
        band.inner = [biggest(left.2), biggest(right.2)];
        Some(band)
    }

    /// 행마다의 ROI 폭에서 넓은 띠를 찾는다. 가장자리의 계단([`Band::find`])을 찾지 못했을 때만 쓴다.
    ///
    /// 근거: 십자형이면 위·아래 끝(stem)이 가운데(마주 붙은 두 pad)보다 좁다. 잡음이나 거친 가장자리 때문에 턱이
    /// 계단으로 드러나지 않아도 행마다의 폭에는 넓은 띠가 그대로 남는다.
    /// - 위·아래 끝 행들(높이의 1/8)의 폭 중앙값이 **둘 다** 가운데 절반 행들의 폭 중앙값보다 "같은 높이" 거리의
    ///   2배 넘게 좁아야 한다(양옆에 턱이 하나씩). 한쪽 끝만 좁으면(T자, 폭이 다른 두 pad) 띠가 없다.
    /// - 띠는 폭이 두 값(넓은 끝의 폭과 가운데 폭)의 가운데를 넘는 행이 가장 길게 이어진 구간이다. `2·unit`행보다
    ///   짧은 끊김(가장자리 grain 하나가 빠진 자국)은 잇는다.
    /// - 띠의 위·아래 끝에서 폭이 몇 행 안에 바뀌어야 한다(턱은 수평한 면이다). 기운 벽이나 돌아간 시료의 모서리처럼
    ///   천천히 좁아지는 것은 띠의 끝이 아니다.
    fn from_widths(g: &Geo) -> Option<Band> {
        let width = |y: usize| (g.lft[y] <= g.rgt[y]).then(|| (g.rgt[y] - g.lft[y] + 1) as f64);
        let med = |a: usize, b: usize| {
            let mut v: Vec<f64> = (a..b.min(g.bh)).filter_map(width).collect();
            (!v.is_empty()).then(|| median(&mut v))
        };
        let (top_end, bot_end) = (med(0, g.lo)?, med(g.hi, g.bh)?);
        let middle = med(g.bh / 4, g.bh - g.bh / 4)?;
        let narrower = 2.0 * g.tolerance();
        if middle - top_end.max(bot_end) <= narrower {
            return None;
        }
        let limit = (top_end.max(bot_end) + middle) / 2.0;
        // 폭이 기준을 넘는 행의 가장 긴 구간(짧은 끊김은 잇는다).
        let gap_max = 2 * g.unit;
        let (mut best, mut run, mut last): (Option<(usize, usize)>, Option<usize>, Option<usize>) =
            (None, None, None);
        for y in 0..g.bh {
            if !width(y).is_some_and(|v| v >= limit) {
                continue;
            }
            let start = match (run, last) {
                (Some(r), Some(l)) if y - l <= gap_max => r,
                _ => y,
            };
            run = Some(start);
            last = Some(y);
            if best.is_none_or(|(a, b)| y - start > b - a) {
                best = Some((start, y));
            }
        }
        let (a, b) = best?;
        let (top, bottom) = (a as f64, (b + 1) as f64);
        // 띠의 위·아래가 모두 ROI 안에 있어야 한다(끝까지 넓으면 십자형이 아니다).
        if a == 0 || b + 1 >= g.bh || bottom - top <= 2.0 * g.tolerance() {
            return None;
        }
        // 띠의 위·아래 끝은 턱이어야 한다. 턱은 수평한 면이라 폭이 몇 행 안에 stem의 폭에서 pad의 폭으로 바뀐다.
        // 기운 벽(사다리꼴 pad)이나 돌아간 시료의 모서리는 폭이 여러 행에 걸쳐 천천히 바뀌므로 턱이 아니다.
        // 띠의 끝에서 바깥으로 가며, 폭이 "끝 폭과 가운데 폭의 차"의 3/4 아래로 처음 내려간 행과 1/4 아래로 처음
        // 내려간 행 사이가 "같은 높이" 거리 안이어야 한다.
        let sharp = |end: f64, ys: &mut dyn Iterator<Item = usize>| {
            let (near, far) = (end + 0.75 * (middle - end), end + 0.25 * (middle - end));
            let mut start: Option<usize> = None;
            for y in ys {
                let Some(v) = width(y) else {
                    continue;
                };
                if start.is_none() && v < near {
                    start = Some(y);
                }
                if v <= far {
                    return start.is_some_and(|s| (s.abs_diff(y) as f64) <= g.tolerance());
                }
            }
            false
        };
        if !sharp(top_end, &mut (0..a).rev()) || !sharp(bot_end, &mut (b + 1..g.bh)) {
            return None;
        }
        Some(Band {
            top,
            bottom,
            mid: BoxLine {
                yc: (top + bottom) / 2.0,
                slope: 0.0,
            },
            inner: [None, None],
        })
    }

    /// 띠 안에서 선을 찾는 높이 범위(가운데 열에서의 높이): 띠의 가운데 절반.
    /// 근거: 마주 붙은 두 pad의 두께가 세 배 넘게 다르지 않으면 접합면은 띠의 위·아래 끝에서 높이의 1/4보다 안쪽에 있다.
    /// 범위를 좁히면 수많은 높이 가운데 우연히 두드러진 곳을 접합면으로 잡는 일도 준다.
    fn range(&self) -> (f64, f64) {
        let end = (self.bottom - self.top) / BAND_END_DIV;
        (self.top + end, self.bottom - end)
    }
}

/// 계단의 높이를 영상에서 찾은 턱의 면에 맞춘다. `left`는 왼쪽 가장자리의 계단인지다.
///
/// 근거(2번 단서): 계단의 턱은 넓은 pad의 접합면이 절연막과 맞닿은 곳이므로 접합면과 같은 평면이다.
/// ROI 윤곽은 Cu 경계에서 안으로 들여져 있어, 윤곽의 계단은 넓은 pad 속으로 그만큼 치우쳐 있다. 그래서 턱이
/// 걸친 열들의 평균 밝기를 윤곽의 계단에서 좁은 pad 쪽으로 조금만 훑어, 세로 밝기 변화가 가장 큰 높이(Cu와
/// 절연막의 경계)를 턱의 면으로 삼는다. 잡음을 넘는 변화가 없으면(면이 보이지 않으면) 그대로 둔다.
fn snap_to_ledge(gray: &Gray8, g: &Geo, edge_limit: f64, left: bool, step: Step) -> Step {
    let (w, h) = (gray.w, gray.h);
    let v = g.half as i64;
    // 양쪽 벽에서 `unit` 안쪽의 열만 쓴다(벽의 번진 경계를 피한다). 턱이 좁으면 그대로 쓴다.
    let (lo, hi) = (step.above.min(step.below), step.above.max(step.below));
    let (mut xa, mut xb) = (g.x0 + lo, (g.x0 + hi).min(w));
    if xb > xa + 2 * g.unit + 1 {
        xa += g.unit;
        xb -= g.unit;
    }
    if xa >= xb {
        return step;
    }
    // 좁은 pad가 위쪽이면 위로(-1), 아래쪽이면 아래로(+1) 훑는다.
    let narrow_above = if left {
        step.above > step.below
    } else {
        step.above < step.below
    };
    let dir: i64 = if narrow_above { -1 } else { 1 };
    let mean = |y: i64| -> Option<f64> {
        let y = usize::try_from(y).ok().filter(|&y| y < h)?;
        let row = &gray.data[y * w + xa..y * w + xb];
        Some(row.iter().map(|&p| f64::from(p)).sum::<f64>() / row.len() as f64)
    };
    // 가장자리 `j`(행 `j - 1`과 `j` 사이)에서 아래 `v`행 평균과 위 `v`행 평균의 차.
    let change = |j: i64| -> f64 {
        let (mut below, mut above) = (0.0, 0.0);
        for k in 0..v {
            match (mean(j + k), mean(j - 1 - k)) {
                (Some(b), Some(a)) => {
                    below += b;
                    above += a;
                }
                _ => return 0.0,
            }
        }
        (below - above).abs() / v as f64
    };
    let start = (g.y0 as f64 + step.y).round() as i64;
    let reach = g.ledge_reach() as i64;
    let mut best: Option<(i64, f64)> = None;
    for o in -v..=reach {
        let j = start + dir * o;
        let d = change(j);
        if d >= edge_limit && best.is_none_or(|(_, b)| d > b) {
            best = Some((j, d));
        }
    }
    match best {
        Some((j, _)) if j >= g.y0 as i64 => Step {
            y: (j - g.y0 as i64) as f64,
            ..step
        },
        _ => step,
    }
}

/// ROI 안에서 한 줄에 선 void를 찾는다. 돌려주는 것: 그 줄.
///
/// 근거(3번 단서): 덜 붙은 곳은 접합면을 따라 작은 검은 덩어리로 남는다. Cu 안의 다른 pore는 높이가 제각각이다.
///
/// `range`는 줄을 찾는 높이 범위(가운데 열에서의 높이)다. 돌려주는 것: 가장 많은 덩어리가 선 줄과,
/// 고르게 흩어진 덩어리가 우연히 그만큼 설 확률의 어림(기준과 견주는 것은 부르는 쪽이 한다).
fn find_void_row(gray: &Gray8, mask: &Mask, g: &Geo, range: (f64, f64)) -> Option<(BoxLine, f64)> {
    let (w, bw, bh) = (gray.w, g.bw, g.bh);
    // void 밝기 기준은 void 검출([`crate::detect_bond_voids`])과 같은 규칙으로 정한다: 검정 수준(ROI가 걸친 행 전체의
    // 가장 어두운 쪽)과 "Cu의 어두운 끝"(3x3 평균의 어두운 쪽 1 %) 사이 가운데보다 어둡고, 덩어리의 속이 검정 쪽
    // 1/4 안까지 내려가야 void다. 재료가 없는 곳만 검정까지 내려가므로, 어두운 grain·쌍정 띠의 조각과 잡음 점이
    // 덩어리 수를 불려 줄의 우연 확률을 흐리지 않는다. 기준 화소는 ROI 가장자리에서 `unit` 안쪽에서 고른다.
    let levels = crate::voids::roi_void_levels(gray, mask, 4 * g.unit)?;
    let (dark, core_limit) = (levels.limit, levels.core_limit);
    // ROI 가장자리에서 `unit` 안쪽의 어두운 화소(가장자리에 번진 절연막을 void로 세지 않게).
    let u = g.unit;
    let is_dark = |x: usize, y: usize| {
        let i = (g.y0 + y) * w + g.x0 + x;
        mask.data[i] != 0
            && f64::from(gray.data[i]) < dark
            && y >= g.top[x].saturating_add(u)
            && y + u <= g.bot[x]
            && x >= g.lft[y].saturating_add(u)
            && x + u <= g.rgt[y]
    };
    // 이어진 덩어리(8방향)를 묶어 작은 것의 중심만 남긴다. 훑는 순서가 정해져 있어 결과가 늘 같다.
    let mut seen = try_vec(bw.checked_mul(bh)?, 0u8)?;
    let mut stack: Vec<usize> = Vec::new();
    let mut blobs: Vec<(f64, f64)> = Vec::new();
    let max_h = (bh / VOID_HEIGHT_DIV).max(3);
    for start in 0..bw * bh {
        let (sx, sy) = (start % bw, start / bw);
        if seen[start] != 0 || !is_dark(sx, sy) {
            continue;
        }
        seen[start] = 1;
        stack.push(start);
        let (mut area, mut sum_x, mut sum_y) = (0usize, 0.0f64, 0.0f64);
        let (mut y_min, mut y_max) = (sy, sy);
        let mut levels = [0u64; 256];
        while let Some(p) = stack.pop() {
            let (x, y) = (p % bw, p / bw);
            levels[gray.data[(g.y0 + y) * w + g.x0 + x] as usize] += 1;
            area += 1;
            sum_x += x as f64;
            sum_y += y as f64;
            y_min = y_min.min(y);
            y_max = y_max.max(y);
            for ny in y.saturating_sub(1)..=(y + 1).min(bh - 1) {
                for nx in x.saturating_sub(1)..=(x + 1).min(bw - 1) {
                    let q = ny * bw + nx;
                    if seen[q] == 0 && is_dark(nx, ny) {
                        seen[q] = 1;
                        stack.push(q);
                    }
                }
            }
        }
        // 덩어리의 속(어두운 쪽 1/4)이 검정 쪽까지 내려가는지.
        let core_reached = {
            let target = area.div_ceil(4) as u64;
            let mut acc = 0u64;
            let core = levels
                .iter()
                .position(|&c| {
                    acc += c;
                    acc >= target
                })
                .unwrap_or(255);
            core as f64 <= core_limit
        };
        if area >= VOID_MIN_PX && y_max - y_min < max_h && core_reached {
            if blobs.len() >= VOID_MAX_BLOBS {
                return None;
            }
            // 덩어리 중심(가운데에서 떨어진 가로 거리, 가장자리 좌표의 높이).
            blobs.push((
                sum_x / area as f64 + 0.5 - g.xc(),
                sum_y / area as f64 + 0.5,
            ));
        }
    }
    if blobs.len() < VOID_ROW_MIN {
        return None;
    }
    // 기울기마다, 선에서 `unit` 안에 가장 많은 덩어리가 서는 높이를 찾는다.
    // 한 grain 안에 뭉친 어두운 조각은 줄이 아니므로, 가로로 ROI 폭의 절반 이상 퍼진 묶음만 센다.
    let (lo, hi) = range;
    if hi.partial_cmp(&lo) != Some(std::cmp::Ordering::Greater) {
        return None;
    }
    let band = 2.0 * u as f64;
    let min_span = VOID_SPAN_FRAC * bw as f64;
    let mut best: Option<(usize, BoxLine)> = None;
    let mut in_range = 0usize;
    let mut t: Vec<(f64, f64)> = Vec::with_capacity(blobs.len());
    for &s in &g.slopes {
        t.clear();
        t.extend(
            blobs
                .iter()
                .map(|&(dx, y)| (y - s * dx, dx))
                .filter(|&(v, _)| v >= lo && v <= hi),
        );
        t.sort_by(|p, q| p.0.total_cmp(&q.0).then(p.1.total_cmp(&q.1)));
        in_range = in_range.max(t.len());
        let mut a = 0;
        for b in 0..t.len() {
            while t[b].0 - t[a].0 > band {
                a += 1;
            }
            let count = b - a + 1;
            if best.is_some_and(|(c, _)| count <= c) {
                continue;
            }
            let left = t[a..=b].iter().map(|p| p.1).fold(f64::INFINITY, f64::min);
            let right = t[a..=b]
                .iter()
                .map(|p| p.1)
                .fold(f64::NEG_INFINITY, f64::max);
            if right - left >= min_span {
                best = Some((count, fit_points(&t[a..=b], s)));
            }
        }
    }
    let (count, line) = best?;
    // 덩어리가 고르게 흩어졌다면 한 띠에 드는 수는 평균 `expected`의 포아송 분포를 따른다.
    // 띠를 놓을 수 있는 자리(높이 x 기울기)마다 한 번씩 뽑는 셈이므로, 그 가운데 어디서든 우연히
    // `count` 이상이 설 확률을 어림해 기준과 견준다.
    let expected = in_range as f64 * band / (hi - lo).max(band);
    let places = ((hi - lo) / band).ceil().max(1.0) * g.slopes.len() as f64;
    let by_chance = poisson_tail(expected, count) * places;
    (count >= VOID_ROW_MIN).then_some((line, by_chance))
}

/// 기울기 `slope`로 눕힌 점들 `(높이 - slope·dx, dx)`에 직선을 맞춘다(void는 접합면 위에 놓이므로 중심들을 잇는다).
fn fit_points(pts: &[(f64, f64)], slope: f64) -> BoxLine {
    let n = pts.len() as f64;
    let (mut sx, mut st, mut sxx, mut sxt) = (0.0f64, 0.0f64, 0.0f64, 0.0f64);
    for &(t, dx) in pts {
        sx += dx;
        st += t;
        sxx += dx * dx;
        sxt += dx * t;
    }
    let det = n * sxx - sx * sx;
    let (yc, tilt) = if det > 1e-9 {
        ((sxx * st - sx * sxt) / det, (n * sxt - sx * st) / det)
    } else {
        (st / n.max(1.0), 0.0)
    };
    BoxLine {
        yc,
        slope: (slope + tilt).clamp(-MAX_SLOPE, MAX_SLOPE),
    }
}

/// 평균이 `mean`인 포아송 분포에서 `count` 이상이 나올 확률.
fn poisson_tail(mean: f64, count: usize) -> f64 {
    if mean.is_nan() || mean <= 0.0 {
        return if count == 0 { 1.0 } else { 0.0 };
    }
    // P(X >= count) = 1 - Σ_{i < count} e^{-mean}·mean^i / i!
    let mut term = (-mean).exp();
    let mut below = 0.0;
    for i in 0..count {
        below += term;
        term *= mean / (i + 1) as f64;
    }
    (1.0 - below).clamp(0.0, 1.0)
}

/// 세 단서를 잰 결과.
struct Analysis {
    geo: Geo,
    edges: Edges,
    coverage: Coverage,
    /// 넓은 띠(십자형일 때만).
    band: Option<Band>,
    /// 왼쪽·오른쪽 가장자리의 계단(2번 단서). 넓은 띠가 있으면 띠 안쪽의 계단만이다.
    steps: [Option<Step>; 2],
    /// 줄 선 void(우연 확률이 [`VOID_CHANCE`] 아래). 넓은 띠가 있으면 띠 안에서 찾은 것이다.
    voids: Option<BoxLine>,
    /// 넓은 띠 안에서 우연 확률이 [`VOID_CHANCE_CANDIDATE`] 아래인 void 줄(후보 자리로만 쓴다).
    band_voids: Option<BoxLine>,
}

/// 영상과 ROI를 검사하고 세 단서를 잰다. 잴 수 없으면 사유를 돌려준다.
fn analyze(gray: &Gray8, roi: &Polygon) -> Result<Analysis, &'static str> {
    let (w, h) = (gray.w, gray.h);
    let n = w.checked_mul(h).unwrap_or(0);
    if n == 0 || n != gray.data.len() || n > MAX_PIXELS {
        return Err(REASON_BAD_INPUT);
    }
    let mask = match roi.rasterize(w, h) {
        Ok(m) if m.w == w && m.h == h && m.data.len() == n => m,
        _ => return Err(REASON_BAD_INPUT),
    };
    let geo = Geo::measure(&mask).ok_or(REASON_TOO_SMALL)?;
    let edges = Edges::build(gray, &mask, &geo).ok_or(REASON_NO_MEMORY)?;
    let coverage = Coverage::scan(&edges, &geo);
    let side = |pick: &dyn Fn(usize) -> usize| -> Vec<Option<usize>> {
        (0..geo.bh)
            .map(|y| (geo.lft[y] <= geo.rgt[y]).then(|| pick(y)))
            .collect()
    };
    let snap = |left: bool, s: Step| snap_to_ledge(gray, &geo, edges.limit, left, s);
    let (left, right) = (side(&|y| geo.lft[y]), side(&|y| geo.rgt[y]));
    // 넓은 띠: 가장자리마다 계단을 모두 찾아 턱의 면에 맞춘 뒤, 넓어졌다가 좁아지는지 본다.
    let all_steps = [
        find_steps(&left, &geo, true)
            .into_iter()
            .map(|s| snap(true, s))
            .collect::<Vec<_>>(),
        find_steps(&right, &geo, false)
            .into_iter()
            .map(|s| snap(false, s))
            .collect::<Vec<_>>(),
    ];
    // 계단으로 찾지 못하면 행마다의 폭으로 찾는다.
    let band = Band::find(&all_steps, &geo).or_else(|| Band::from_widths(&geo));
    // 2번 단서와 void 줄: 띠가 있으면 띠 안에서만, 없으면 접합선이 있을 수 있는 높이 전체에서.
    let (steps, void_range) = match &band {
        Some(b) => {
            let (a, z) = b.range();
            (b.inner, (a.max(geo.lo as f64), z.min(geo.hi as f64)))
        }
        None => (
            [
                find_step(&left, &geo).map(|s| snap(true, s)),
                find_step(&right, &geo).map(|s| snap(false, s)),
            ],
            (geo.lo as f64, geo.hi as f64),
        ),
    };
    let row = find_void_row(gray, &mask, &geo, void_range);
    let voids = row.filter(|(_, p)| *p <= VOID_CHANCE).map(|(l, _)| l);
    let band_voids = row
        .filter(|(_, p)| band.is_some() && *p <= VOID_CHANCE_CANDIDATE)
        .map(|(l, _)| l);
    Ok(Analysis {
        geo,
        edges,
        coverage,
        band,
        steps,
        voids,
        band_voids,
    })
}

impl Analysis {
    /// 계단이 가리키는 선: 양쪽 계단을 잇는 선(기울기가 한도 안일 때), 아니면 더 큰 계단 높이의 가로선.
    fn step_line(&self) -> Option<BoxLine> {
        match self.steps {
            [Some(l), Some(r)] => {
                let slope = if r.dx > l.dx {
                    (r.y - l.y) / (r.dx - l.dx)
                } else {
                    f64::NAN
                };
                if slope.abs() <= MAX_SLOPE {
                    Some(BoxLine {
                        yc: l.y - slope * l.dx,
                        slope,
                    })
                } else {
                    let big = if l.size >= r.size { l } else { r };
                    Some(BoxLine {
                        yc: big.y,
                        slope: 0.0,
                    })
                }
            }
            [Some(s), None] | [None, Some(s)] => Some(BoxLine {
                yc: s.y,
                slope: 0.0,
            }),
            [None, None] => None,
        }
    }

    /// 넓은 띠 안쪽의 계단이 한쪽 가장자리에만 있는지.
    ///
    /// 근거: 띠 안쪽의 계단은 위·아래 pad의 폭이 다르거나(양쪽이 반대로 뛴다) 옆으로 어긋나서(양쪽이 같은 쪽으로
    /// 뛴다) 생기므로 보통 양쪽 가장자리에 같은 높이로 함께 난다. 한쪽에만 있는 것은 어긋남이 폭 차이의 절반과
    /// 꼭 같은 드문 경우가 아니면 거친 가장자리의 흔들림이다. 그래서 선의 자리를 정하는 데는 쓰지 않고,
    /// 다른 단서와 높이가 다르면 확인을 청하는 데만 쓴다.
    fn lone_band_step(&self) -> bool {
        self.band.is_some() && self.steps.iter().flatten().count() == 1
    }

    /// 단서를 모아 선과 확인 사유(없으면 자동)를 정한다. 단서가 하나도 없으면 `None`.
    fn decide(&self) -> Option<(LineY, Option<&'static str>)> {
        let g = &self.geo;
        let tol = g.tolerance();
        // 1번 단서: 모든 높이에서 가로 경계가 가장 길게 늘어선 선. 혼자서도 뚜렷하면 받는다.
        // 덜 뚜렷해도 다른 단서(계단·void 줄)와 같은 높이면 받는다: 수많은 높이 가운데 가장 큰 값이
        // 하필 다른 단서가 가리킨 높이에 놓이는 일은 우연으로는 드물다.
        let at_step = |l: &BoxLine| {
            self.steps
                .iter()
                .flatten()
                .any(|s| (l.y_at(s.dx) - s.y).abs() <= tol)
        };
        let at_voids = |l: &BoxLine| self.voids.is_some_and(|v| (v.yc - l.yc).abs() <= tol);
        // 넓은 띠가 있으면 가로 경계 선도 띠의 가운데 절반에서만 찾는다(위·아래 턱은 pad와 stem 사이의 계단이다).
        let band = self.band.as_ref();
        let peak = self.coverage.peak(g, band.map(|b| b.range()));
        let strong = peak
            .filter(|(_, z)| *z >= LINE_SIGMAS)
            .map(|(l, _)| refine(&self.edges, g, l));
        let weak = peak
            .filter(|(l, z)| *z >= LINE_SIGMAS_AT_CUE && (at_step(l) || at_voids(l)))
            .map(|(l, _)| refine(&self.edges, g, l));
        let has_edge_line = strong.is_some() || weak.is_some();

        // 넓은 띠 안에서 다른 단서 없이 덜 뚜렷하게만 보이는 가로 경계 선과, 띠의 가운데. 둘 다 후보로만 쓴다:
        // 띠가 있으면 접합면이 그 안에 있는 것은 분명하므로, 못 찾았다고 하지 않고 가장 그럴듯한 자리를 보여 준다.
        let faint = band.and(peak).and_then(|(l, z)| {
            (z >= LINE_SIGMAS_AT_CUE && !has_edge_line).then(|| refine(&self.edges, g, l))
        });
        let located = strong
            .or_else(|| self.voids.filter(at_step))
            .or_else(|| weak.filter(at_step))
            .or_else(|| self.step_line().filter(|_| !self.lone_band_step()))
            .or(self.voids);
        // 선의 자리는 믿을 만한 순서로 고른다.
        // 1) 혼자서도 뚜렷한 가로 경계 선. 2) 계단과 같은 높이의 void 줄(void는 접합면 위에 놓인다)이나
        // 가로 경계 선. 3) 계단(턱의 면에 맞춘 높이). 4) 계단이 없을 때의 void 줄.
        // 5) 넓은 띠 안의 덜 뚜렷한 가로 경계 선. 6) 넓은 띠 안의 덜 뚜렷한 void 줄. 7) 넓은 띠의 가운데.
        let line = located
            .or(faint)
            .or(self.band_voids)
            .or(band.map(|b| b.mid))?;
        // 단서마다 기준 선과 같은 높이인지 본다. (있는지, 같은 높이인지)
        let steps_agree: Vec<bool> = self
            .steps
            .iter()
            .flatten()
            .map(|s| (line.y_at(s.dx) - s.y).abs() <= tol)
            .collect();
        let voids_agree = self.voids.map(|v| (v.yc - line.yc).abs() <= tol);
        // 넓은 띠는 "접합면이 이 안에 있다"는 모양 쪽의 단서다. 혼자서도 뚜렷한 가로 경계 선이 띠의 가운데 절반에
        // 있으면 모양과 무늬가 서로 다른 근거로 같은 답을 가리킨 것으로 센다. void 줄은 세지 않는다: Cu 안의 pore나
        // 어두운 쌍정 조각이 우연히 줄 서는 일이 있어, 띠 안에 있다는 것만으로는 접합면이라 할 수 없다.
        let in_band = band.is_some() && strong.is_some();
        let kinds = usize::from(has_edge_line)
            + usize::from(steps_agree.contains(&true))
            + usize::from(voids_agree == Some(true))
            + usize::from(in_band);
        let conflict = steps_agree.contains(&false) || voids_agree == Some(false);
        let reason = if located.is_none() && faint.is_none() && self.band_voids.is_some() {
            Some(REASON_BAND_VOIDS)
        } else if located.is_none() && faint.is_none() {
            Some(REASON_BAND_CENTER)
        } else if conflict {
            Some(REASON_CONFLICT)
        } else if kinds < 2 {
            Some(REASON_ONE_CUE)
        } else {
            None
        };
        // 영상 좌표로: y = y0 + yc + slope·(x - (x0 + xc)).
        let slope = line.slope.clamp(-MAX_SLOPE, MAX_SLOPE);
        let y0 = g.y0 as f64 + line.yc - slope * (g.x0 as f64 + g.xc());
        let out = LineY::new(y0, slope);
        out.is_finite().then_some((out, reason))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 폭 `bw`, 높이 `bh`의 사각형 ROI 기하(가장자리 자료는 시험마다 따로 준다).
    fn geo(bw: usize, bh: usize) -> Geo {
        let mask = Mask::filled(bw, bh, 1);
        Geo::measure(&mask).expect("기하")
    }

    #[test]
    fn step_is_found_at_the_row_where_the_edge_jumps() {
        let g = geo(400, 256);
        // 기울어진 벽이 120행에서 20화소 옆으로 뛴다.
        let edge: Vec<Option<usize>> = (0..256)
            .map(|y| Some(100 + y / 8 + if y >= 120 { 20 } else { 0 }))
            .collect();
        let s = find_step(&edge, &g).expect("계단");
        assert!((s.y - 120.0).abs() <= 1.0, "자리 {}", s.y);
        assert!((s.size - 20.0).abs() <= 1.0, "크기 {}", s.size);
    }

    #[test]
    fn straight_wall_dent_and_tiny_shift_are_not_steps() {
        let g = geo(400, 256);
        // 곧게 기울어진 벽.
        let wall: Vec<Option<usize>> = (0..256).map(|y| Some(100 + y / 5)).collect();
        assert_eq!(find_step(&wall, &g), None);
        // 패였다가 되돌아오는 곳(가장자리의 grain 하나가 빠진 자국).
        let dent: Vec<Option<usize>> = (0..256)
            .map(|y| Some(100 + if (100..140).contains(&y) { 15 } else { 0 }))
            .collect();
        assert_eq!(find_step(&dent, &g), None);
        // ROI 폭의 1 %(4화소)에 못 미치는 어긋남.
        let tiny: Vec<Option<usize>> = (0..256)
            .map(|y| Some(100 + if y >= 120 { 3 } else { 0 }))
            .collect();
        assert_eq!(find_step(&tiny, &g), None);
        // ROI 위·아래 끝(높이의 1/8 안)의 계단은 pad의 면이지 접합면이 아니다.
        let top: Vec<Option<usize>> = (0..256)
            .map(|y| Some(100 + if y >= 12 { 30 } else { 0 }))
            .collect();
        assert_eq!(find_step(&top, &g), None);
    }

    /// 왼쪽·오른쪽 가장자리(행마다의 열)에서 넓은 띠를 찾는다.
    fn band_of(
        g: &Geo,
        left: &dyn Fn(usize) -> usize,
        right: &dyn Fn(usize) -> usize,
    ) -> Option<Band> {
        let l: Vec<Option<usize>> = (0..g.bh).map(|y| Some(left(y))).collect();
        let r: Vec<Option<usize>> = (0..g.bh).map(|y| Some(right(y))).collect();
        Band::find(&[find_steps(&l, g, true), find_steps(&r, g, false)], g)
    }

    #[test]
    fn all_steps_of_a_cross_edge_are_found_in_order() {
        let g = geo(400, 256);
        // 십자형의 왼쪽 가장자리: 60행에서 왼쪽으로 80, 200행에서 오른쪽으로 70.
        let edge: Vec<Option<usize>> = (0..256)
            .map(|y| {
                Some(if (60..200).contains(&y) {
                    40
                } else if y < 60 {
                    120
                } else {
                    110
                })
            })
            .collect();
        // 되돌아오는 모양이라 접합면의 계단(2번 단서)으로는 보지 않는다.
        assert_eq!(find_step(&edge, &g), None);
        let steps = find_steps(&edge, &g, true);
        assert_eq!(steps.len(), 2, "{steps:?}");
        assert!(
            (steps[0].y - 60.0).abs() <= 1.0 && !steps[0].moves_right(),
            "{steps:?}"
        );
        assert!(
            (steps[1].y - 200.0).abs() <= 1.0 && steps[1].moves_right(),
            "{steps:?}"
        );
        // 곧은 벽에는 계단이 없다.
        let wall: Vec<Option<usize>> = (0..256).map(|y| Some(100 + y / 5)).collect();
        assert!(find_steps(&wall, &g, true).is_empty());
    }

    #[test]
    fn band_is_between_the_widening_and_the_narrowing_ledges() {
        let g = geo(400, 256);
        // 십자형: 60행에서 넓어지고 200행에서 좁아진다. 띠는 그 사이, 가운데는 130.
        let band = band_of(
            &g,
            &|y| if (60..200).contains(&y) { 40 } else { 120 },
            &|y| if (60..200).contains(&y) { 360 } else { 280 },
        )
        .expect("띠");
        assert!(
            (band.top - 60.0).abs() <= 1.0 && (band.bottom - 200.0).abs() <= 1.0,
            "{band:?}"
        );
        assert!(
            (band.mid.yc - 130.0).abs() <= 1.0 && band.mid.slope.abs() < 1e-9,
            "{band:?}"
        );
        assert_eq!(band.inner, [None, None]);
        // 띠 안쪽에서 위·아래 pad의 폭이 달라지면(130행) 그 계단이 띠 안쪽의 계단이다.
        let band = band_of(
            &g,
            &|y| match y {
                0..60 => 120,
                60..130 => 60,
                130..200 => 40,
                _ => 120,
            },
            &|y| if (60..200).contains(&y) { 360 } else { 280 },
        )
        .expect("띠");
        let inner = band.inner[0].expect("띠 안쪽의 계단");
        assert!((inner.y - 130.0).abs() <= 1.0, "{inner:?}");
        assert_eq!(band.inner[1], None);
    }

    #[test]
    fn shapes_that_only_narrow_only_widen_or_shift_have_no_band() {
        let g = geo(400, 256);
        // T자: 좁아지기만 한다.
        let t = band_of(&g, &|y| if y < 120 { 40 } else { 130 }, &|y| {
            if y < 120 { 360 } else { 270 }
        });
        assert_eq!(t, None);
        // 폭이 다른 두 pad: 넓어지기만 한다.
        let pair = band_of(&g, &|y| if y < 120 { 80 } else { 40 }, &|y| {
            if y < 120 { 320 } else { 360 }
        });
        assert_eq!(pair, None);
        // 어긋난 두 pad: 한 높이에서 왼쪽은 좁아지고 오른쪽은 넓어진다.
        let shifted = band_of(&g, &|y| if y < 120 { 40 } else { 70 }, &|y| {
            if y < 120 { 330 } else { 360 }
        });
        assert_eq!(shifted, None);
        // 모래시계(좁아졌다가 넓어진다)와 곧은 사각형.
        let hourglass = band_of(
            &g,
            &|y| if (60..200).contains(&y) { 120 } else { 40 },
            &|y| if (60..200).contains(&y) { 280 } else { 360 },
        );
        assert_eq!(hourglass, None);
        assert_eq!(band_of(&g, &|_| 40, &|_| 360), None);
        // 한쪽 가장자리만 넓어졌다가 좁아진다(모서리의 grain 하나가 빠진 ROI). 다른 쪽은 좁아지기만 한다.
        let one_side = band_of(
            &g,
            &|y| match y {
                0..50 => 60,
                50..130 => 40,
                _ => 90,
            },
            &|y| if y < 130 { 360 } else { 330 },
        );
        assert_eq!(one_side, None);
    }

    #[test]
    fn poisson_tail_matches_known_values() {
        assert_eq!(poisson_tail(1.0, 0), 1.0);
        assert!((poisson_tail(1.0, 1) - 0.632_120_6).abs() < 1e-6);
        assert!((poisson_tail(2.0, 3) - 0.323_323_6).abs() < 1e-6);
        assert_eq!(poisson_tail(0.0, 1), 0.0);
        assert_eq!(poisson_tail(f64::NAN, 2), 0.0);
        assert!(poisson_tail(0.2, 5) < 1e-5);
    }
}
