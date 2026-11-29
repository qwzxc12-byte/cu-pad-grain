//! 합성 이미지의 답(`Truth`)과 결과 묶음(`SynthImage`).
//!
//! 화소 좌표는 화소 `(i, j)`가 `[i, i+1) x [j, j+1)`를 차지하는 실수 좌표계다(화소 가장자리 좌표계).
//! 지도(번호 지도, 마스크)는 모두 화소 중심 `(i+0.5, j+0.5)`이 어디에 속하는지로 정한다.

use pg_img::{Gray8, Gray16, Image, Labels, Mask};

use crate::spec::{Case, Layout};

/// 재료 구분 지도(`Truth::material`)의 값.
pub mod material {
    /// 절연막(접합선과 가로 선 포함).
    pub const DIELECTRIC: u8 = 0;
    /// Cu.
    pub const CU: u8 = 1;
    /// barrier.
    pub const BARRIER: u8 = 2;
    /// FIB 보호층(단독 pad 위).
    pub const PROTECTIVE: u8 = 3;
    /// 보호층 위의 빈 배경.
    pub const ABOVE: u8 = 4;
    /// 데이터 바.
    pub const DATABAR: u8 = 5;
    /// 영상 폭 전체에 걸친 층(기판, 위쪽 웨이퍼 등, `SynthSpec::strata`).
    pub const LAYER: u8 = 6;
}

/// 어느 pad인지.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PadSide {
    /// 단독 pad.
    Single,
    /// 접합 쌍의 위 pad.
    Upper,
    /// 접합 쌍의 아래 pad.
    Lower,
}

/// 옆벽이 pad의 왼쪽인지 오른쪽인지.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WallSide {
    /// 왼쪽 옆벽.
    Left,
    /// 오른쪽 옆벽.
    Right,
}

/// 옆벽 선분 하나(화소 좌표).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Sidewall {
    /// 어느 pad의 옆벽인지.
    pub pad: PadSide,
    /// 왼쪽/오른쪽.
    pub side: WallSide,
    /// 접합면(단독 pad는 윗면) 쪽 끝점.
    pub near: (f64, f64),
    /// 접합면 반대쪽 끝점.
    pub far: (f64, f64),
}

/// 화소 좌표의 직선 `y = y0 + slope * x`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct LinePx {
    /// `x = 0`에서의 `y`.
    pub y0: f64,
    /// 기울기(`x`가 1 늘 때 `y`가 느는 양).
    pub slope: f64,
}

impl LinePx {
    /// `x`에서의 `y`.
    #[inline]
    pub fn y_at(&self, x: f64) -> f64 {
        self.y0 + self.slope * x
    }
}

/// CD로 쓸 pad 폭의 참값(nm).
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum CdTruth {
    /// 단독 pad: 윗면 폭.
    Single {
        /// 윗면(CMP된 면)의 폭(nm).
        top_width_nm: f64,
    },
    /// 접합 쌍: 위 pad와 아래 pad 각각의 접합면 폭.
    Bonded {
        /// 위 pad의 접합면 폭(nm).
        upper_nm: f64,
        /// 아래 pad의 접합면 폭(nm).
        lower_nm: f64,
    },
}

/// 쌍정 띠의 모양.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct TwinBandInfo {
    /// 물리 좌표에서 띠에 수직으로 잰 폭(nm).
    pub width_nm: f64,
    /// 화소 좌표에서 띠에 수직으로 잰 폭(화소). CASE 2의 눌림과 회전이 들어간 값이다.
    pub width_px: f64,
    /// 화소 좌표에서 띠에 수직인 단위 벡터.
    pub normal_px: (f64, f64),
}

/// grain 하나의 기록. `Truth::grains[label - 1]`에 있다.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct GrainRecord {
    /// 번호(1부터).
    pub label: u32,
    /// 화소 수.
    pub pixels: u32,
    /// 잡음·흐림·얼룩을 넣기 전의 밝기(DN, 노출을 넣은 뒤의 값).
    pub tone: f32,
    /// 쌍정 띠인지.
    pub twin_band: bool,
    /// 이 grain이 나온 부모 Voronoi 조각의 번호(1부터, 위·아래 pad를 통틀어 고유).
    /// 쌍정 띠와 띠로 갈라진 부모 조각들은 같은 번호를 갖는다.
    pub parent: u32,
    /// 부모 조각이 속한 pad.
    pub pad: PadSide,
    /// 접합면을 넘은 grain인지: 실제 접합면(물결선) 양쪽에 화소가 있다. 접합 쌍에서 이 값이 참인
    /// grain은 넘김 목록(`Truth::bridges`)에 있는 grain뿐이다. 물결 때문에 접합선 직선 너머로 나온
    /// 얇은 조각만 가진 grain은 넘은 grain이 아니다.
    pub spans_bond: bool,
    /// 쌍정 띠이면 그 모양.
    pub band: Option<TwinBandInfo>,
}

/// 맞닿은 grain 한 쌍(4-이웃 기준).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct NeighborPair {
    /// 작은 쪽 번호.
    pub a: u32,
    /// 큰 쪽 번호.
    pub b: u32,
    /// 두 grain의 밝기 차(DN, 절댓값).
    pub diff_dn: f32,
    /// 맞닿은 화소 변의 수(경계 길이의 근사).
    pub edge_px: u32,
    /// 일부러 밝기를 거의 같게 만든 쌍인지(보이지 않는 경계).
    pub invisible: bool,
    /// 일부러 밝기 차를 보장값(`ToneSpec::min_neighbor_diff_dn`) 아래로 만든 약한 경계인지.
    /// 약한 쌍의 밝기 차는 보이지 않는 쌍의 상한보다 크고 보장값보다 작다.
    pub weak: bool,
    /// 접합선을 사이에 두고 맞닿은 변이 있는지.
    pub across_bond: bool,
}

/// 접합면 넘김의 종류.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BridgeKind {
    /// 위 pad의 grain이 아래 pad로 반타원(또는 다각형) 모양으로 파고들었다.
    UpperIntoLower,
    /// 아래 pad의 grain이 위 pad로 반타원(또는 다각형) 모양으로 파고들었다.
    LowerIntoUpper,
    /// 마주 본 위아래 grain을 통째로 한 grain으로 합쳤다.
    Merged,
}

/// 넣은 넘김 하나. grain 하나는 넘김을 많아야 하나 가진다.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct BridgeRecord {
    /// 접합선을 넘은 grain의 번호.
    pub label: u32,
    /// 넘김의 종류(방향).
    pub kind: BridgeKind,
    /// 접합선 위에서 걸친 구간이 시작하는 화소 x.
    pub x_start_px: f64,
    /// 접합선 위에서 걸친 구간이 끝나는 화소 x.
    pub x_end_px: f64,
    /// 걸친 구간의 폭(nm, 접합선을 따라 잰 물리 길이).
    pub width_nm: f64,
    /// 반대쪽으로 넘어간 깊이(nm, 물리 좌표에서 접합선에 수직).
    /// 파고든 넘김은 설계한 깊이(다각형은 가장 깊은 꼭짓점), 통째로 합친 것은 넓이가 작은 쪽 조각을
    /// 번호 지도에서 잰 깊이다.
    pub depth_nm: f64,
}

/// 넣은 커튼 줄무늬 하나.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct CurtainRecord {
    /// 줄무늬 중심의 화소 x.
    pub x_center_px: f64,
    /// 줄무늬 폭(화소). 넓은 줄무늬는 반치폭, 가는 커튼은 덮는 폭이다.
    pub width_px: f64,
    /// 진폭(DN). 양수면 밝은 줄, 음수면 어두운 줄이다.
    pub amplitude_dn: f64,
    /// 줄무늬가 시작하는 화소 y(음수면 영상 위에서 이미 시작했다).
    pub y_start_px: f64,
    /// 줄무늬가 끝나는 화소 y. 넓은 줄무늬는 스캔 영역 아래 끝까지 이어진다.
    pub y_end_px: f64,
    /// 가는 커튼(폭 1~2화소, 아래로 가며 약해짐)이면 참, 넓고 느린 줄무늬면 거짓.
    pub thin: bool,
}

/// 구멍의 종류.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum VoidKind {
    /// Cu 안의 pore(밝은 테를 두른 어두운 원). 번호 지도에서는 둘레 grain에 속한다.
    Pore,
    /// 위아래 pad 폭이 어긋난 턱 모서리의 틈(Cu 밖 절연막 쪽, 사분 타원).
    StepCorner,
}

/// 넣은 구멍 하나.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct VoidRecord {
    /// 종류.
    pub kind: VoidKind,
    /// 중심(화소 좌표). 턱 모서리 틈은 모서리 점이다.
    pub center_px: (f64, f64),
    /// 가로·세로 반지름(화소).
    pub radius_px: (f64, f64),
}

/// 합성 이미지의 답.
#[derive(Debug, Clone, PartialEq)]
pub struct Truth {
    /// 영상 전체의 폭(화소).
    pub width: usize,
    /// 영상 전체의 높이(화소, 데이터 바 포함).
    pub height: usize,
    /// 스캔 영역의 높이(화소). 그 아래 `databar_px`줄은 데이터 바다.
    pub scan_height: usize,
    /// 데이터 바 높이(화소).
    pub databar_px: usize,
    /// 화소의 실제 가로 크기(nm).
    pub px_w_nm: f64,
    /// 화소의 실제 세로 크기(nm). CASE 2면 `px_w_nm / sin(52도)`.
    pub px_h_nm: f64,
    /// 측정 CASE.
    pub case: Case,
    /// pad 배치.
    pub layout: Layout,
    /// grain 번호 지도. Cu 밖은 0, grain 번호는 1부터. 접합면을 넘은 grain은 한 번호다.
    /// pore 자리도 둘레 grain의 번호다(pore는 `void_mask`에 따로 있다).
    pub labels: Labels,
    /// Cu 마스크(번호 지도가 0이 아닌 화소).
    pub cu_mask: Mask,
    /// 위 pad 마스크(접합 쌍만): 접합선 직선보다 위에 있는 Cu. 물결이 있으면 실제 접합면과
    /// 조금 다르다(실제 접합면은 `bond_interface_px`).
    pub upper_mask: Option<Mask>,
    /// 아래 pad 마스크(접합 쌍만): 접합선 직선보다 아래에 있는 Cu.
    pub lower_mask: Option<Mask>,
    /// 구멍 마스크: 화소 중심이 pore 또는 턱 모서리 틈 안인 화소. pore 화소는 늘 Cu 화소이고,
    /// 틈 화소는 늘 Cu 밖이다.
    pub void_mask: Mask,
    /// 접합면 void 마스크(`SynthSpec::interface_voids`를 줬을 때만 0이 아닌 화소가 있다): 화소 중심이
    /// 접합면을 따라 놓인 렌즈 모양 void 안인 화소. pore(`void_mask`)와 따로 적는다. 렌즈끼리는 3화소 넘게 떨어져 있다.
    pub interface_void_mask: Mask,
    /// 넣은 접합면 void 수.
    pub interface_void_count: usize,
    /// barrier 마스크.
    pub barrier_mask: Mask,
    /// 재료 구분 지도. 값은 [`material`]의 상수다.
    pub material: Image<u8>,
    /// Cu 바깥 윤곽 다각형(화소 좌표, 화면에서 시계 방향). stem이 있으면 계단까지 따라간다.
    pub cu_outline: Vec<(f64, f64)>,
    /// 위 pad의 윤곽(접합 쌍만).
    pub upper_outline: Option<Vec<(f64, f64)>>,
    /// 아래 pad의 윤곽(접합 쌍만).
    pub lower_outline: Option<Vec<(f64, f64)>>,
    /// 옆벽 선분 목록. pad 넓은 부분(사다리꼴)의 옆벽만이고 stem 옆벽은 들어가지 않는다
    /// (stem까지 넣은 모양은 `cu_outline`에 있다).
    pub sidewalls: Vec<Sidewall>,
    /// 접합선(접합 쌍만). 접합면에 물결이 있어도 물결의 평균인 직선이다.
    pub bond_line: Option<LinePx>,
    /// 실제 Cu-Cu 접합면의 화소 y(접합 쌍만, 열마다 하나, 열 중심 `x + 0.5`에서 잰 값).
    /// 물결이 없으면 `bond_line`과 같다. 회전이 있으면 열 방향 어긋남을 무시한 근사값이다.
    pub bond_interface_px: Option<Vec<f64>>,
    /// 단독 pad의 윗면(CMP된 면)이 지나는 직선(단독 pad만).
    pub surface_line: Option<LinePx>,
    /// Cu끼리 맞닿은 접합선 구간의 화소 x 범위(접합 쌍만).
    pub overlap_px: Option<(f64, f64)>,
    /// CD로 쓸 pad 폭의 참값.
    pub cd: CdTruth,
    /// grain별 기록. `grains[label - 1]`.
    pub grains: Vec<GrainRecord>,
    /// 맞닿은 grain 쌍 목록. `(a, b)` 오름차순.
    pub neighbor_pairs: Vec<NeighborPair>,
    /// 모든 이웃 쌍의 밝기 차 가운데 최솟값(DN). 쌍이 없으면 무한대.
    pub min_neighbor_diff_dn: f32,
    /// 일부러 같게 만든 쌍과 일부러 약하게 만든 쌍을 뺀 이웃 쌍(보장한 쌍)의 밝기 차 가운데
    /// 최솟값(DN). 쌍이 없으면 무한대.
    pub min_visible_diff_dn: f32,
    /// 이웃 최소 밝기 차 보장을 보장한 쌍(보이지 않는 쌍·약한 쌍을 뺀 쌍) 모두에서 지켰는지.
    pub tone_guarantee_met: bool,
    /// 넣은 넘김 목록(접합선 위 왼쪽부터). 일부러 넣은 넘김(반타원, 통째로 합치기)만 있고,
    /// 접합면 물결 때문에 접합선 직선 너머로 나온 얇은 조각은 넘김이 아니다. 넘김의 폭·깊이는
    /// 접합선 직선을 기준으로 잰 값이다.
    pub bridges: Vec<BridgeRecord>,
    /// 요청한 목표 BIF.
    pub bif_target: f64,
    /// 설계한 BIF: 넣은 넘김의 폭 합을 겹침 구간 길이로 나눈 값.
    pub bif_designed: f64,
    /// 쌍정으로 나누기 전 Voronoi 조각의 수(영상 밖 포함).
    pub parents_total: u32,
    /// 쌍정 띠를 넣은 Voronoi 조각의 수(영상 밖 포함).
    pub parents_twinned: u32,
    /// 넣은 커튼 줄무늬(넓은 줄무늬 다음에 가는 커튼).
    pub curtains: Vec<CurtainRecord>,
    /// 넣은 구멍(pore 다음에 턱 모서리 틈).
    pub voids: Vec<VoidRecord>,
    /// 이 영상의 노출 gain. 재료 밝기와 grain 밝기 범위는 `gain * v + offset`으로 바뀌었다.
    pub exposure_gain: f64,
    /// 이 영상의 노출 offset(DN).
    pub exposure_offset_dn: f64,
    /// 노출을 넣은 뒤의 grain 밝기 범위(DN). grain의 `tone`은 이 안에 있다.
    pub tone_range: (f64, f64),
}

impl Truth {
    /// 밝기 차가 `min_diff_dn` DN 미만인 이웃 grain을 합친 번호 지도를 만든다.
    /// 눈에 보이는 경계만 남긴 답이다.
    ///
    /// 받는 것: 합칠 기준이 되는 밝기 차(DN). 0 이하나 `NaN`이면 아무것도 합치지 않는다.
    /// 돌려주는 것: `(번호 지도, grain 수)`. 번호는 1부터이고 처음 나타나는 순서
    /// (위에서 아래로, 왼쪽에서 오른쪽으로)로 다시 매긴다. Cu 밖은 0이다.
    pub fn visible_labels(&self, min_diff_dn: f32) -> (Labels, u32) {
        let n = self.grains.len();
        let mut parent: Vec<u32> = (0..=n as u32).collect();
        fn find(parent: &mut [u32], mut i: u32) -> u32 {
            while parent[i as usize] != i {
                let up = parent[parent[i as usize] as usize];
                parent[i as usize] = up;
                i = up;
            }
            i
        }
        for p in &self.neighbor_pairs {
            if p.diff_dn < min_diff_dn && (p.a as usize) <= n && (p.b as usize) <= n {
                let ra = find(&mut parent, p.a);
                let rb = find(&mut parent, p.b);
                if ra != rb {
                    let (lo, hi) = if ra < rb { (ra, rb) } else { (rb, ra) };
                    parent[hi as usize] = lo;
                }
            }
        }
        let mut renum = vec![0u32; n + 1];
        let mut count = 0u32;
        let mut out = Labels::filled(self.labels.w, self.labels.h, 0);
        for (dst, &src) in out.data.iter_mut().zip(self.labels.data.iter()) {
            if src == 0 || src as usize > n {
                continue;
            }
            let root = find(&mut parent, src) as usize;
            if renum[root] == 0 {
                count += 1;
                renum[root] = count;
            }
            *dst = renum[root];
        }
        (out, count)
    }

    /// 화소 하나의 넓이(nm^2).
    pub fn pixel_area_nm2(&self) -> f64 {
        self.px_w_nm * self.px_h_nm
    }
}

/// `generate`의 결과: 영상과 답.
#[derive(Debug, Clone, PartialEq)]
pub struct SynthImage {
    /// 8비트 영상(데이터 바 포함). 16비트를 요청해도 항상 채운다.
    pub gray8: Gray8,
    /// 16비트 영상. `SynthSpec::bits16`이 참일 때만 있다. 8비트와 같은 밝기를
    /// 0~65535로 펴서(255 -> 65535) 더 잘게 양자화한 것이다.
    pub gray16: Option<Gray16>,
    /// 답.
    pub truth: Truth,
}
