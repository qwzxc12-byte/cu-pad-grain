//! 알고리즘 안쪽의 고정값. 보통은 고칠 일이 없다(조절은 `settings.rs`의 값으로 한다).

/// 작업 영상의 최대 폭(화소). 이보다 넓은 영상은 정수 배율로 줄여서 찾는다.
pub(super) const WORK_MAX_W: usize = 1024;
/// 작업 영상의 최대 화소 수.
pub(super) const WORK_MAX_PX: usize = 4_000_000;
/// 다룰 수 있는 원본 영상의 최대 화소 수. 이보다 크면 찾지 않는다.
pub(super) const MAX_PIXELS: usize = 200_000_000;
/// 씨앗 구간의 최소 길이(작업 화소). 이보다 짧으면 고른지 판단할 수 없다.
pub(super) const MIN_WINDOW: usize = 32;
/// 화소 잡음을 재는 가로 간격(작업 화소). 줄무늬·잡음을 줄이며 생긴 이웃 사이의 상관이 끝나는 거리다.
pub(super) const NOISE_LAG: usize = 4;
/// 잡음을 재는 세로 간격(작업 행).
pub(super) const ROW_LAG: usize = 4;
/// 고른 줄이 영상 왼쪽·오른쪽 끝에서 이 화소 수(작업 화소) 안에서 시작하면 영상 끝에 닿은 것으로 본다.
pub(super) const EDGE_TOL: usize = 8;
/// 고른 구간으로 보는 퍼짐에 더하는 여유(DN). 8비트 반올림과 아주 약한 얼룩을 받아 준다.
pub(super) const FLAT_FLOOR_DN: f64 = 1.5;
/// 윤곽 단순화 허용 오차(작업 화소).
pub(super) const SIMPLIFY_EPS: f64 = 1.0;
/// 윤곽 꼭짓점 수의 한도. 넘으면 허용 오차를 키워 다시 줄인다.
pub(super) const MAX_VERTICES: usize = 400;
/// ROI로 인정하는 최소 넓이(화소).
pub(super) const MIN_AREA_PX: f64 = 64.0;
/// 그 모양을 만들 때 가로줄 메우기와 세로줄 메우기를 번갈아 되풀이하는 횟수의 한도. 보통 한두 번에 끝난다.
pub(super) const ORTHO_FILL_PASSES: usize = 8;
/// 곧은 변 맞춤의 허용 오차 하한(작업 화소). 비스듬한 변을 화소로 칠할 때 생기는 1화소 턱보다는 커야 한다.
pub(super) const FIT_TOL_MIN: f64 = 2.0;
/// 이웃한 두 변의 방향이 이만큼(사인 값, 약 6도)도 벌어지지 않으면 두 직선이 만나는 점을 믿지 않는다.
/// 거의 나란한 두 직선은 자리가 조금만 달라져도 만나는 점이 멀리 달아난다.
pub(super) const FIT_PARALLEL_SIN: f64 = 0.1;
/// 두 직선이 만나는 점은 윤곽의 그 모서리에서 허용 오차의 이 배수 안에 있어야 한다. 허용 오차 안에서 한 점으로
/// 줄어든 둥근 모서리의 뾰족한 끝은 그 점에서 허용 오차의 1.4배 안에 있고, 두 변이 윤곽에서 벗어난 만큼이 더해진다.
pub(super) const FIT_CORNER_REACH: f64 = 4.0;
/// 꼭짓점이 양옆 꼭짓점을 이은 선분에서 이만큼(작업 화소)도 벗어나지 않으면 변의 중간이므로 지운다.
pub(super) const FIT_FLAT_PX: f64 = 0.5;
/// 윤곽 점 수의 한도 = 작업 영상의 (폭 + 높이)의 이 배수. 구조물 하나의 둘레는 영상 둘레를 크게 넘지 않는다.
/// 넘으면(아주 들쭉날쭉한 윤곽) 곧은 변으로 맞추지 않는다.
pub(super) const FIT_MAX_PERIMETER: usize = 16;
/// 이은 자리의 밝기를 잴 때 양옆 Cu의 번짐(밝은 grain의 후광)을 피하려고 떼는 거리(작업 화소).
pub(super) const BRIDGE_HALO: usize = 3;
/// 이은 자리 가운데 번짐을 피해 잴 수 있는 화소가 이보다 적으면 얕은 자국으로 보고 묻지 않는다.
pub(super) const BRIDGE_MIN_PX: usize = 16;
/// 같은 행의 배경을 견주는 범위(작업 화소, 이은 자리의 양옆으로)와 그 묶음의 폭.
pub(super) const BRIDGE_REACH: usize = 96;
pub(super) const BRIDGE_BLOCK: usize = 8;
/// 이은 자리와 배경의 밝기 차가 배경 묶음들이 흩어진 정도의 이 배수를 넘으면 구별된다고 본다.
pub(super) const BRIDGE_SIGMAS: f64 = 3.0;
/// 변이 가로·세로 모두에서 이만큼(사인 값, 30도) 넘게 벗어나면 비스듬한 변이다. 옆벽의 기울기는 이보다 작다.
pub(super) const SLANT_SIN: f64 = 0.5;
/// 비스듬한 변이 잘라 낸 모서리가 영역의 이 비율을 넘으면 확인을 청한다.
pub(super) const SLANT_AREA: f64 = 0.01;
/// 무늬의 방향을 재는 창의 처음 반지름(작업 화소). 창의 한 변이 고른지 판단하는 최소 구간(`MIN_WINDOW`)과 같다.
/// grain이 이보다 크면 창을 두 배씩 키운다.
pub(super) const TEXTURE_R: usize = MIN_WINDOW / 2;
/// 가장 약한 방향의 밝기 변화(에너지)가 가장 강한 방향의 이 비율 이상이면 방향이 고루 퍼진 무늬로 본다.
/// grain 조각의 경계는 방향이 고루 퍼져 이 비가 1에 가깝고, 한 방향 줄무늬는 0에 가깝다.
pub(super) const ISO_RATIO: f64 = 0.25;
