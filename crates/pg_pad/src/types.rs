//! 결과와 설정의 자료형.

use pg_img::geom::{LineY, Polygon, Pt};

/// pad 유형.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PadKind {
    /// 접합 전 단독 pad(윗면 위에 FIB 보호층이 있다).
    Single,
    /// 접합된 pad 한 쌍(위 pad와 아래 pad).
    Bonded,
}

/// 자동 판정을 얼마나 믿을 수 있는지.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Confidence {
    /// 근거가 충분하다.
    Sure,
    /// 근거가 모자라거나 서로 어긋난다. 사용자가 확인해야 한다.
    NeedsConfirm,
}

/// 윤곽의 상태.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OutlineStatus {
    /// 자동으로 찾았고 자기 점검을 통과했다.
    Auto,
    /// 찾았지만 자기 점검에서 걸렸다. 사유는 [`PadDetection::reasons`]에 있다.
    NeedsConfirm,
    /// 찾지 못했다. 윤곽은 영상 가운데의 기본 사각형이다(사용자가 끌어 고칠 출발점).
    NotFound,
}

/// 접합선의 상태.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BondStatus {
    /// 양쪽 절연막에서 찾았고 모든 점이 직선에서 허용 거리 안이다.
    Auto,
    /// 후보 선은 있지만 확인이 필요하다(한쪽에서만 찾음, 후보가 여럿, 옆벽이 꺾이는 높이와 다름 등).
    NeedsConfirm,
    /// 찾지 못했다. 다른 단서로 만든 약한 후보가 있으면 [`BondLine::weak_candidate`]에 있다.
    NotFound,
    /// 단독 pad라서 접합선이 없다.
    NotApplicable,
}

/// pad의 어느 부분인지.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PadPart {
    /// 단독 pad(또는 위아래를 나누지 못한 전체).
    Single,
    /// 접합 쌍의 위 pad.
    Upper,
    /// 접합 쌍의 아래 pad.
    Lower,
}

/// 왼쪽/오른쪽.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Side {
    /// 왼쪽.
    Left,
    /// 오른쪽.
    Right,
}

/// pad 하나의 네 모서리.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Corner {
    /// 왼쪽 위.
    TopLeft,
    /// 오른쪽 위.
    TopRight,
    /// 오른쪽 아래.
    BottomRight,
    /// 왼쪽 아래.
    BottomLeft,
}

/// 윤곽 꼭짓점의 역할.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum VertexRole {
    /// pad의 모서리.
    Corner {
        /// 어느 pad의 모서리인지.
        pad: PadPart,
        /// 그 pad의 어느 모서리인지.
        corner: Corner,
        /// 접합선 위에 있는 꼭짓점인지(접합선을 옮기면 함께 움직인다).
        on_bond: bool,
        /// 위 pad와 아래 pad의 모서리가 0.5픽셀 안에서 만나 하나로 합친 꼭짓점인지.
        /// 합친 꼭짓점은 `pad`가 `Upper`이고 `corner`가 위 pad의 아래 모서리다.
        merged: bool,
    },
    /// 사용자가 끼워 넣은 꼭짓점(정해진 역할이 없다).
    Extra,
}

impl VertexRole {
    /// 접합선 위의 꼭짓점인지.
    pub fn is_on_bond(&self) -> bool {
        matches!(self, VertexRole::Corner { on_bond: true, .. })
    }
}

/// 경계 위치를 정한 방법.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EdgeMethod {
    /// 경계를 따라 나눈 띠들 사이의 밝기 흩어짐이 시작되는 곳(Cu 안은 grain마다 밝기가 다르다는 성질).
    /// barrier나 보호층의 밝기와 상관없이 Cu가 시작되는 면을 가리킨다.
    Dispersion,
    /// 평균 밝기 윤곽의 계단(Cu 안의 밝기가 고를 때 쓰는 대안).
    MeanStep,
    /// 다듬지 못해 거친 후보점 직선을 그대로 썼다.
    Coarse,
    /// 찾지 못해 영상 테두리나 어림값을 썼다.
    Fallback,
}

/// 옆벽 하나의 맞춤 정보. 직선은 `x = x0 + slope * y`다.
#[derive(Debug, Clone, PartialEq)]
pub struct WallFit {
    /// 왼쪽/오른쪽.
    pub side: Side,
    /// 어느 pad의 옆벽인지.
    pub part: PadPart,
    /// `y = 0`에서의 `x`(화소). 윤곽을 안쪽으로 들이기 전의 Cu 면 위치다.
    pub x0: f64,
    /// 기울기(`y`가 1 늘 때 `x`가 느는 양).
    pub slope: f64,
    /// 맞춤에 쓴 세로 범위의 위쪽 끝(화소 y).
    pub y_start: f64,
    /// 맞춤에 쓴 세로 범위의 아래쪽 끝(화소 y).
    pub y_end: f64,
    /// 거친 단계에서 이 벽의 세로 범위에 있던 후보점 수.
    pub n_points: usize,
    /// 그 가운데 거친 직선에서 허용 거리 안에 든 후보점 수.
    pub n_inliers: usize,
    /// 거친 직선에 대한 안쪽 후보점의 잔차 RMS(화소).
    pub rms: f64,
    /// 최종 위치를 정한 방법.
    pub method: EdgeMethod,
    /// 벽 안쪽(Cu)의 띠 사이 밝기 흩어짐(DN). 클수록 경계가 뚜렷하다.
    pub contrast_dn: f64,
    /// 이 벽에서 찾은 barrier 두께(화소). 뚜렷하지 않으면 `None`.
    pub barrier_px: Option<f64>,
}

impl WallFit {
    /// `y`에서의 `x`.
    pub fn x_at(&self, y: f64) -> f64 {
        self.x0 + self.slope * y
    }
}

/// 윗면 또는 아랫면의 맞춤 정보.
#[derive(Debug, Clone, PartialEq)]
pub struct FaceFit {
    /// 면이 지나는 직선(윤곽을 안쪽으로 들이기 전의 Cu 면 위치).
    pub line: LineY,
    /// 맞춤에 쓴 가로 범위의 왼쪽 끝(화소 x).
    pub x_start: f64,
    /// 맞춤에 쓴 가로 범위의 오른쪽 끝(화소 x).
    pub x_end: f64,
    /// 위치를 정한 방법. `Fallback`이면 찾지 못해 어림값을 쓴 것이다.
    pub method: EdgeMethod,
    /// 면 안쪽(Cu)의 띠 사이 밝기 흩어짐(DN).
    pub contrast_dn: f64,
    /// 이 면에서 찾은 barrier 두께(화소). 뚜렷하지 않으면 `None`.
    pub barrier_px: Option<f64>,
}

/// 접합선 결과.
#[derive(Debug, Clone, PartialEq)]
pub struct BondLine {
    /// 상태.
    pub status: BondStatus,
    /// 접합선(상태가 `Auto`나 `NeedsConfirm`일 때 있다). `NeedsConfirm`이면 확인받을 후보 선이다.
    pub line: Option<LineY>,
    /// pad 왼쪽 절연막에서 찾은 점들.
    pub left_points: Vec<Pt>,
    /// pad 오른쪽 절연막에서 찾은 점들.
    pub right_points: Vec<Pt>,
    /// 점들이 직선에서 벗어난 세로 거리의 최댓값(화소). 점이 없으면 0.
    pub max_residual: f64,
    /// 점들의 잔차 RMS(화소). 점이 없으면 0.
    pub rms: f64,
    /// 약한 후보: 절연막에서 선을 찾지 못했을 때 옆벽이 꺾이거나 어긋나는 높이로 만든 선.
    pub weak_candidate: Option<LineY>,
    /// 옆벽이 꺾이거나 어긋나는 높이(화소 y, pad 가운데 x에서). 그런 곳이 없으면 `None`.
    pub kink_y: Option<f64>,
    /// 상태의 사유(한국어).
    pub reasons: Vec<String>,
}

impl BondLine {
    /// 접합선이 없는(단독 pad) 결과.
    pub(crate) fn not_applicable() -> BondLine {
        BondLine {
            status: BondStatus::NotApplicable,
            line: None,
            left_points: Vec::new(),
            right_points: Vec::new(),
            max_residual: 0.0,
            rms: 0.0,
            weak_candidate: None,
            kink_y: None,
            reasons: Vec::new(),
        }
    }

    /// 분석에 쓸 수 있는 선: 접합선이 있으면 그것, 없으면 약한 후보.
    pub fn best_line(&self) -> Option<LineY> {
        self.line.or(self.weak_candidate)
    }
}

/// 디버그용 정보(겹쳐 그려 확인하는 데 쓴다).
#[derive(Debug, Clone, PartialEq, Default)]
pub struct DebugInfo {
    /// 왼쪽에서 안으로 훑어 찾은 옆벽 후보점.
    pub left_candidates: Vec<Pt>,
    /// 오른쪽에서 안으로 훑어 찾은 옆벽 후보점.
    pub right_candidates: Vec<Pt>,
    /// 원본 해상도에서 띠마다 잰 옆벽 위치(왼쪽 벽, 오른쪽 벽 순서). 옆벽 직선은 이 점들에 맞춘다.
    pub wall_points: Vec<Pt>,
    /// 절연막에서 찾은 가는 가로 선 후보(왼쪽 창). `(점, 세기 DN)`.
    pub left_lines: Vec<(Pt, f64)>,
    /// 절연막에서 찾은 가는 가로 선 후보(오른쪽 창). `(점, 세기 DN)`.
    pub right_lines: Vec<(Pt, f64)>,
    /// 옆벽 후보점을 고를 때 쓴 가로 밝기 차 문턱(DN).
    pub edge_threshold_dn: f64,
    /// 작업 격자 한 칸의 크기(화소). 영상 폭이 `work_width`보다 크면 2 이상이다.
    pub grid_px: usize,
    /// 유형 판정 점수 `(접합 쌍, 단독)`.
    pub kind_scores: (f64, f64),
}

/// pad 찾기 결과.
#[derive(Debug, Clone, PartialEq)]
pub struct PadDetection {
    /// pad 유형(호출자가 지정했으면 그 값).
    pub kind: PadKind,
    /// 유형 판정의 신뢰도. 호출자가 유형을 지정했으면 `Sure`.
    pub kind_status: Confidence,
    /// 유형 판정의 근거(한국어).
    pub kind_reasons: Vec<String>,
    /// Cu 바깥 윤곽(화면에서 시계 방향, 왼쪽 위 꼭짓점부터). barrier의 Cu 쪽 면에서
    /// `outline_inset_px`만큼 안으로 들인 선이다.
    pub outline: Polygon,
    /// 꼭짓점마다의 역할(`outline.pts`와 같은 순서, 같은 길이).
    pub vertex_roles: Vec<VertexRole>,
    /// 옆벽 맞춤 정보(단독은 2개, 접합 쌍은 4개까지).
    pub walls: Vec<WallFit>,
    /// 윗면 맞춤 정보.
    pub top: Option<FaceFit>,
    /// 아랫면 맞춤 정보.
    pub bottom: Option<FaceFit>,
    /// 접합선.
    pub bond: BondLine,
    /// 찾은 barrier 두께(화소, 옆벽과 면에서 찾은 값의 중앙값). 뚜렷한 barrier가 없으면 `None`.
    pub barrier_px: Option<f64>,
    /// 윤곽의 상태.
    pub outline_status: OutlineStatus,
    /// 윤곽 상태의 사유(한국어). `Auto`면 비어 있다.
    pub reasons: Vec<String>,
    /// 디버그용 정보.
    pub debug: DebugInfo,
}

/// pad 찾기 설정.
///
/// 길이 설정은 대부분 "작업 격자 칸" 단위다. 격자 한 칸은 `max(1, round(영상 폭 / work_width))`화소이므로
/// 영상이 커지면 창도 같은 비율로 커진다(1536화소 폭은 2화소, 3072화소 폭은 3화소).
/// 값은 합성 이미지에서 고른 잠정값이며 회사 이미지로 확인해야 한다.
#[derive(Debug, Clone, PartialEq)]
pub struct PadParams {
    /// 작업 격자를 정하는 기준 폭(화소). 기본 1024.
    pub work_width: usize,
    /// 가로 밝기 차를 잴 때 양쪽 창의 폭(격자 칸). 기본 6.
    /// 크게 하면 잡음에 강해지지만 가는 것(좁은 pad, 테두리 가까운 벽)을 놓친다.
    pub step_arm: usize,
    /// 두 창 사이에 띄우는 간격의 절반(격자 칸). 기본 1. 경계가 여러 화소에 걸쳐 변해도 차이가 다 잡히게 한다.
    pub step_gap: usize,
    /// 옆벽 후보점을 찾을 때 세로로 평균하는 반높이(격자 칸). 기본 4(위아래 4칸씩).
    pub row_half: usize,
    /// 가로 밝기 차 문턱: 영상에서 잰 잡음 수준의 몇 배인지. 기본 6.
    pub edge_k_sigma: f64,
    /// 가로 밝기 차 문턱의 바닥: 영상 밝기 범위(2%~98%)의 이 비율. 기본 0.04.
    pub edge_rel_range: f64,
    /// 가로 밝기 차 문턱의 바닥(DN). 기본 2.
    pub edge_min_dn: f64,
    /// 이 폭(격자 칸)보다 좁고 양쪽 밝기가 같은 세로 줄은 커튼 줄무늬로 보고 건너뛴다. 기본 8.
    pub stripe_max: usize,
    /// 옆벽 직선의 기울기 한도(`|dx/dy|`). 기본 0.30(수직에서 약 17도).
    pub max_wall_slope: f64,
    /// 옆벽으로 인정하는 최소 길이(영상 높이에 대한 비율). 기본 0.04.
    pub min_wall_frac: f64,
    /// 윗면·아랫면·접합선의 기울기 한도(`|dy/dx|`). 기본 0.06(약 3.4도).
    pub max_tilt_slope: f64,
    /// barrier로 볼 수 있는 최대 두께(격자 칸). 기본 5.
    pub barrier_max: usize,
    /// 윤곽을 Cu 면에서 안쪽으로 들이는 거리(화소). 기본 1.0.
    /// 경계에 걸친 화소(barrier가 섞인 화소)를 분석 영역에서 빼기 위한 값이다. 잡음·커튼이 있는 영상에서
    /// 자동으로 찾은 Cu 면은 1화소까지 틀릴 수 있어, 그만큼 들여야 barrier가 영역에 들어가지 않는다.
    pub outline_inset_px: f64,
    /// 띠 사이 밝기 흩어짐으로 경계를 정할 때 필요한 최소 흩어짐(DN). 기본 3.
    pub min_dispersion_dn: f64,
    /// 접합선: 좌우 점들이 직선에서 이 거리(화소) 안이면 자동으로 쓴다. 기본 2.
    pub bond_tolerance_px: f64,
    /// 접합선 후보로 인정하는 세기: 절연막 윤곽 잡음의 몇 배인지. 기본 5.
    pub bond_k_sigma: f64,
    /// 접합선 후보의 최소 세기(DN). 기본 1.
    pub bond_min_dn: f64,
    /// 접합선으로 보는 가는 선의 반폭(화소). 기본 1(가운데 3행 평균).
    pub bond_line_half_px: usize,
    /// 다른 후보의 세기가 가장 센 후보의 이 비율을 넘으면 "후보가 여럿"으로 본다. 기본 0.6.
    pub bond_rival_ratio: f64,
    /// 접합선을 찾는 절연막 창을 옆벽에서 띄우는 거리(격자 칸, barrier 최대 두께에 더한다). 기본 3.
    pub bond_wall_gap: usize,
    /// pad 윗면·아랫면에서 이 비율(pad 전체 높이 대비) 안의 가로 선은 접합선 후보에서 뺀다. 기본 0.08.
    pub bond_face_margin: f64,
    /// 단독 pad의 보호층으로 보는, 윗면 높이에서의 절연막 창 밝기 계단의 최소 크기(DN). 기본 8.
    pub protective_step_dn: f64,
    /// 자기 점검: 좌우 옆벽의 위아래 범위 차이가 pad 높이의 이 비율을 넘으면 확인 필요. 기본 0.25.
    pub check_extent_ratio: f64,
    /// 자기 점검: 거친 직선의 잔차 RMS가 이 값(격자 칸)을 넘으면 확인 필요. 기본 1.2.
    pub check_rms: f64,
}

impl Default for PadParams {
    fn default() -> Self {
        PadParams {
            work_width: 1024,
            step_arm: 6,
            step_gap: 1,
            row_half: 4,
            edge_k_sigma: 6.0,
            edge_rel_range: 0.04,
            edge_min_dn: 2.0,
            stripe_max: 8,
            max_wall_slope: 0.30,
            min_wall_frac: 0.04,
            max_tilt_slope: 0.06,
            barrier_max: 5,
            outline_inset_px: 1.0,
            min_dispersion_dn: 3.0,
            bond_tolerance_px: 2.0,
            bond_k_sigma: 5.0,
            bond_min_dn: 1.0,
            bond_line_half_px: 1,
            bond_rival_ratio: 0.6,
            bond_wall_gap: 3,
            bond_face_margin: 0.08,
            protective_step_dn: 8.0,
            check_extent_ratio: 0.25,
            check_rms: 1.2,
        }
    }
}

/// 설정값을 안전한 범위로 고친 사본(잘못된 값으로 panic하거나 끝없이 돌지 않게 한다).
pub(crate) fn sanitized(p: &PadParams) -> PadParams {
    fn fin(v: f64, lo: f64, hi: f64, default: f64) -> f64 {
        if v.is_finite() {
            v.clamp(lo, hi)
        } else {
            default
        }
    }
    let d = PadParams::default();
    PadParams {
        work_width: p.work_width.clamp(64, 1 << 20),
        step_arm: p.step_arm.clamp(1, 64),
        step_gap: p.step_gap.min(16),
        row_half: p.row_half.min(64),
        edge_k_sigma: fin(p.edge_k_sigma, 1.0, 100.0, d.edge_k_sigma),
        edge_rel_range: fin(p.edge_rel_range, 0.0, 1.0, d.edge_rel_range),
        edge_min_dn: fin(p.edge_min_dn, 0.1, 255.0, d.edge_min_dn),
        stripe_max: p.stripe_max.min(256),
        max_wall_slope: fin(p.max_wall_slope, 0.0, 1.0, d.max_wall_slope),
        min_wall_frac: fin(p.min_wall_frac, 0.005, 1.0, d.min_wall_frac),
        max_tilt_slope: fin(p.max_tilt_slope, 0.0, 0.5, d.max_tilt_slope),
        barrier_max: p.barrier_max.min(64),
        outline_inset_px: fin(p.outline_inset_px, 0.0, 16.0, d.outline_inset_px),
        min_dispersion_dn: fin(p.min_dispersion_dn, 0.1, 255.0, d.min_dispersion_dn),
        bond_tolerance_px: fin(p.bond_tolerance_px, 0.1, 100.0, d.bond_tolerance_px),
        bond_k_sigma: fin(p.bond_k_sigma, 1.0, 100.0, d.bond_k_sigma),
        bond_min_dn: fin(p.bond_min_dn, 0.0, 255.0, d.bond_min_dn),
        bond_line_half_px: p.bond_line_half_px.min(16),
        bond_rival_ratio: fin(p.bond_rival_ratio, 0.0, 1.0, d.bond_rival_ratio),
        bond_wall_gap: p.bond_wall_gap.min(256),
        bond_face_margin: fin(p.bond_face_margin, 0.0, 0.45, d.bond_face_margin),
        protective_step_dn: fin(p.protective_step_dn, 0.1, 255.0, d.protective_step_dn),
        check_extent_ratio: fin(p.check_extent_ratio, 0.0, 10.0, d.check_extent_ratio),
        check_rms: fin(p.check_rms, 0.0, 100.0, d.check_rms),
    }
}
