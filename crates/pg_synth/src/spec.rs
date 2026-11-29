//! 합성 이미지 설정(`SynthSpec`)과 검사.
//!
//! 길이는 모두 nm, 각도는 도, 밝기는 0~255 DN이다(따로 적은 것만 화소 단위).
//! 구조 좌표계는 접합선(단독 pad는 CMP된 윗면)이 `y = 0`, 아래가 `+y`, 오른쪽이 `+x`다.

use crate::dmath;
use crate::error::SynthError;

/// CASE 2에서 단면을 보는 각도(도). 세로가 `sin(52도)`배로 눌려 찍힌다.
pub const CASE2_TILT_DEG: f64 = 52.0;
/// 만들 수 있는 최대 화소 수(스캔 영역 + 데이터 바).
pub const MAX_PIXELS: u64 = 40_000_000;
/// pad 하나에 둘 수 있는 최대 grain(Voronoi 조각) 수.
pub const MAX_GRAINS_PER_PAD: u64 = 200_000;
/// 평균 grain 크기가 화소로 이 값보다 작으면 만들지 않는다.
pub const MIN_GRAIN_PX: f64 = 3.0;

/// CASE 2의 세로 눌림 배율 `sin(52도)`(약 0.788).
pub fn case2_height_factor() -> f64 {
    dmath::sin_cos(dmath::deg_to_rad(CASE2_TILT_DEG)).0
}

/// 측정 CASE.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Case {
    /// 단면을 정면에서 본 이미지. 가로·세로 화소 크기가 같다.
    Case1,
    /// 52도 비스듬히 본 이미지. 세로가 `sin(52도)`배로 눌려 찍힌다(가로는 그대로).
    Case2,
}

impl Case {
    /// 세로 눌림 배율(CASE 1은 1, CASE 2는 `sin(52도)`).
    pub fn height_factor(self) -> f64 {
        match self {
            Case::Case1 => 1.0,
            Case::Case2 => case2_height_factor(),
        }
    }
}

/// pad 배치.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Layout {
    /// 접합 전 단독 pad. CMP된 윗면이 위를 향하고 그 위에 FIB 보호층이 있다.
    Single,
    /// 접합된 pad 한 쌍. 위 pad가 뒤집혀 넓은 면끼리 맞닿는다.
    Bonded,
}

/// pad 하나의 치수. 넓은 면(접합면 = CMP된 면)에서 멀어질수록 좁아지는 사다리꼴이고,
/// 고르면 접합면 반대쪽 면에 좁은 stem(via)이 계단으로 붙는다.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PadDims {
    /// 접합면(단독 pad는 윗면)의 폭(nm). CD로 쓰는 폭이다.
    pub width_nm: f64,
    /// pad 높이(nm). stem은 들어가지 않는다(넓은 부분의 높이).
    pub height_nm: f64,
    /// 옆벽이 접합면과 이루는 안쪽 각(도, 45~90). 90이면 수직이다.
    pub sidewall_deg: f64,
    /// 접합면 반대쪽 면에 붙는 좁은 Cu 부분(via·stem). `None`이면 없다(기본값, 이전과 같은 동작).
    pub stem: Option<StemSpec>,
}

/// pad의 접합면 반대쪽 면에 붙는 좁은 Cu 부분(via·stem). 옆벽이 수직인 직사각형이다.
///
/// 단독 pad는 아래로, 접합 쌍의 위 pad는 위로, 아래 pad는 아래로 뻗는다. stem도 같은 Cu이며
/// pad와 한 grain 지도로 나뉘어(grain이 계단을 넘어 이어질 수 있다) 답의 Cu 마스크·pad 마스크·윤곽에
/// 들어간다. barrier는 stem 옆벽과 끝 면을 따라 둘러싼다.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct StemSpec {
    /// stem 폭을 pad 접합면 폭(`PadDims::width_nm`)에 대한 비율로(0.05~0.95).
    pub width_frac: f64,
    /// stem 높이(nm). 넓은 부분의 먼 쪽 면에서 잰다.
    pub height_nm: f64,
    /// stem 중심이 pad 중심에서 오른쪽으로 어긋난 거리를 접합면 폭에 대한 비율로(-0.45~0.45, 기본 0).
    pub offset_frac: f64,
}

impl Default for StemSpec {
    fn default() -> Self {
        StemSpec {
            width_frac: 0.45,
            height_nm: 600.0,
            offset_frac: 0.0,
        }
    }
}

/// barrier가 영상에서 보이는 모습. 어느 모습이든 답의 barrier 마스크는 같다(물리적 자리).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BarrierLook {
    /// `BarrierSpec::brightness`를 그대로 쓴다(기본값, 이전과 같은 동작).
    Custom,
    /// 밝은 선(225 DN).
    Bright,
    /// 어두운 선(8 DN).
    Dark,
    /// 분해되지 않음: 절연막 바탕 밝기로 칠해 영상에서는 보이지 않는다.
    Unresolved,
    /// 중간 밝기의 단: 절연막 바탕 밝기와 grain 밝기 범위 가운데 값의 중간.
    MidStep,
}

/// barrier(Ta/TaN). Cu와 절연막 사이의 가는 선이며 옆벽과 접합면 반대쪽 면에만 있다.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct BarrierSpec {
    /// barrier를 그릴지. 끄면 barrier 마스크도 비고 그 자리는 절연막이 된다.
    pub enabled: bool,
    /// 두께(nm). 옆벽에서는 벽에 수직으로 잰 두께다.
    pub thickness_nm: f64,
    /// 밝기(DN). `look`이 `Custom`일 때만 쓴다.
    pub brightness: f64,
    /// 영상에서 보이는 모습.
    pub look: BarrierLook,
}

/// 절연막 안의 가로 층 하나. 구조 좌표 `y`가 `[top_nm, top_nm + thickness_nm)`인 띠다.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct DielectricLayer {
    /// 층 위쪽 가장자리의 `y`(nm). 접합선(단독 pad는 윗면)이 0이고 아래가 +다.
    pub top_nm: f64,
    /// 층 두께(nm).
    pub thickness_nm: f64,
    /// 층 밝기(DN).
    pub brightness: f64,
}

/// 절연막 안의 가는 가로 선(접합선이 아닌 층 경계. 접합선 찾기를 방해하는 요소).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct DielectricLine {
    /// 선 중심의 `y`(nm).
    pub y_nm: f64,
    /// 선 두께(nm).
    pub thickness_nm: f64,
    /// 주변 대비 밝기 차(DN). 음수면 어둡다.
    pub delta_dn: f64,
}

/// 절연막 접합선의 모양. 접합 쌍에서 pad 바깥쪽 절연막에만 그린다.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct BondLineSpec {
    /// 접합선이 보이는지.
    pub visible: bool,
    /// 선 두께(nm). 보통 1~3화소에 해당하는 값을 준다.
    pub thickness_nm: f64,
    /// 주변 대비 밝기 차(DN). 음수면 어둡다.
    pub delta_dn: f64,
}

/// 절연막 접합선의 모습(사전 설정과 `BondLineSpec::with_look`에서 쓴다).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BondLineLook {
    /// 주변보다 조금 밝은 선.
    Bright,
    /// 주변보다 조금 어두운 선.
    Dark,
    /// 보이지 않음.
    Hidden,
}

impl BondLineSpec {
    /// 모습·두께(nm)·세기(DN, 0 이상)로 접합선 설정을 만든다. `Hidden`이면 세기와 상관없이 보이지 않는다.
    pub fn with_look(look: BondLineLook, thickness_nm: f64, strength_dn: f64) -> BondLineSpec {
        let s = strength_dn.abs();
        match look {
            BondLineLook::Bright => BondLineSpec {
                visible: true,
                thickness_nm,
                delta_dn: s,
            },
            BondLineLook::Dark => BondLineSpec {
                visible: true,
                thickness_nm,
                delta_dn: -s,
            },
            BondLineLook::Hidden => BondLineSpec {
                visible: false,
                thickness_nm,
                delta_dn: 0.0,
            },
        }
    }
}

/// 절연막(SiO2, SiCN).
#[derive(Debug, Clone, PartialEq)]
pub struct DielectricSpec {
    /// 기본 밝기(DN).
    pub brightness: f64,
    /// 밝기가 다른 가로 층(없어도 된다). 뒤에 적은 층이 앞의 층을 덮는다.
    pub layers: Vec<DielectricLayer>,
    /// 접합선 모양.
    pub bond_line: BondLineSpec,
    /// 접합선이 아닌 가로 선(방해 요소).
    pub extra_lines: Vec<DielectricLine>,
}

/// FIB 보호층(증착한 Pt/C). 단독 pad의 윗면 위에만 있다.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ProtectiveSpec {
    /// 보호층 두께(nm). 그 위는 `above_brightness`의 빈 배경이다.
    pub thickness_nm: f64,
    /// 보호층 밝기(DN).
    pub brightness: f64,
    /// 거친 무늬의 세기(DN, 최대 진폭).
    pub texture_dn: f64,
    /// 무늬 알갱이 크기(nm).
    pub texture_scale_nm: f64,
    /// 보호층 위 배경의 밝기(DN).
    pub above_brightness: f64,
    /// 보호층 아래쪽(Cu 윗면 쪽)이 어두워지는 정도(DN). 윗면에서 이만큼 어둡고 `bottom_dark_nm` 위에서
    /// 0이 되도록 곧게 줄어든다. 0이면 끈다.
    pub bottom_dark_dn: f64,
    /// 어두워지는 띠의 두께(nm).
    pub bottom_dark_nm: f64,
}

/// 쌍정 띠 방향의 분포.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum TwinOrientation {
    /// 부모 grain마다 무작위 방향(어닐링 쌍정).
    Random,
    /// 거의 가로(나노쌍정 Cu). 띠의 기울기가 `±spread_deg`도 안에서 고르게 흩어진다.
    NearHorizontal {
        /// 가로에서 벗어나는 최대 각(도, 0~90).
        spread_deg: f64,
    },
}

/// grain 모양.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct GrainSpec {
    /// 평균 grain 크기(nm). 쌍정으로 나누기 전 Voronoi 조각의 평균 넓이가
    /// `pi/4 * mean_size_nm^2`(지름이 이 값인 원의 넓이)가 되게 조각 수를 정한다.
    pub mean_size_nm: f64,
    /// 크기 흩어짐(0~1). 0이면 조각 크기가 고르고 1이면 완전히 무작위로 놓은 씨앗과 같다.
    pub size_spread: f64,
    /// 세로로 긴 정도(높이/폭). 1이면 둥글고 2면 세로가 가로의 두 배다.
    pub aspect: f64,
    /// 쌍정 띠를 가진 grain의 비율(0~1).
    pub twin_fraction: f64,
    /// 쌍정 띠를 가진 grain 하나에 넣는 띠 수의 범위(최소, 최대).
    pub twin_bands: (u32, u32),
    /// 띠 폭의 범위(nm).
    pub twin_width_nm: (f64, f64),
    /// 띠 폭의 하한(화소). 띠와 띠 사이 부모 조각의 폭에도 적용한다.
    pub twin_min_width_px: f64,
    /// 쌍정 띠 방향의 분포. 한 부모 안의 띠는 모두 평행하다.
    pub twin_orientation: TwinOrientation,
    /// grain 경계를 휘게 하는 정도(평균 grain 크기에 대한 비율, 0~0.15). 0이면 Voronoi의 곧은 경계다.
    /// 공간을 매끄럽게 비틀어 경계만 휘게 하므로 grain은 여전히 한 덩어리이고 쌍정 띠는 곧다.
    pub boundary_warp: f64,
    /// 부모 grain 안에서 끝나는 쌍정 띠의 비율(0~1). 0이면 모든 띠가 부모를 끝까지 가로지른다.
    /// 끝나는 띠는 한쪽 또는 양쪽 끝이 뾰족하게 좁아지는 렌즈 모양이고, 띠 옆의 부모 조각은
    /// 띠 끝을 돌아 한 grain으로 이어진다.
    pub twin_end_fraction: f64,
    /// 띠 사이 간격의 불규칙한 정도(0~3). 0이면 간격을 평균 띠 폭의 0.6~2배에서 고르게 뽑고,
    /// 0보다 크면 지수분포처럼 짧은 간격이 잦고 가끔 긴 간격이 있다(나노쌍정의 불규칙한 줄).
    pub twin_gap_spread: f64,
}

/// grain 밝기.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ToneSpec {
    /// grain 밝기 범위(DN, 최소·최대).
    pub range: (f64, f64),
    /// 이웃한 grain 사이에 보장하는 최소 밝기 차(DN). 0이면 보장하지 않는다.
    pub min_neighbor_diff_dn: f64,
    /// 일부러 밝기를 거의 같게 만드는 이웃 쌍의 비율(0~0.5). 보이지 않는 경계가 된다.
    pub invisible_fraction: f64,
    /// 보이지 않는 쌍의 밝기 차 상한(DN).
    pub invisible_max_diff_dn: f64,
    /// 약한 경계로 만드는 이웃 쌍의 비율(0~0.5). 약한 쌍의 밝기 차는 `invisible_max_diff_dn`보다
    /// 0.5 DN 큰 값부터 `min_neighbor_diff_dn` 미만까지에서 고르게 뽑는다(보장 차 아래를 채운다).
    /// 이웃과의 보장 차를 깨지 않고 넣을 수 있는 쌍에만 넣으므로 요청보다 적을 수 있다.
    pub weak_fraction: f64,
    /// grain 안 얼룩의 세기(DN, 최대 진폭).
    pub mottle_dn: f64,
    /// 얼룩 크기(nm).
    pub mottle_scale_nm: f64,
    /// Cu가 절연막·보호층과 직접 맞닿은 grain의 밝기를 그 재료 밝기에서 이만큼(DN) 떨어뜨린다.
    /// 가능할 때만 지키는 권장값이고 0이면 끈다.
    pub surround_min_diff_dn: f64,
    /// grain마다 따로 주는 느린 밝기 얼룩의 세기(DN, 최대 진폭). 0이면 끈다.
    /// grain 경계에서 얼룩이 끊기므로(grain마다 다른 무늬) 경계가 국소적으로 약해질 수 있다.
    pub blotch_dn: f64,
    /// 얼룩 크기(평균 grain 크기에 대한 비율, 보통 0.25~0.5).
    pub blotch_scale: f64,
    /// grain마다 방향이 다른 약한 밝기 기울기(DN). grain 크기만큼 가면 이만큼 변한다. 0이면 끈다.
    pub tilt_dn: f64,
    /// grain 밝기를 범위 가운데 쪽에서 더 자주 뽑는 정도(0~1). 0이면 범위 안에서 고르게 뽑는다.
    /// 1이면 `mid_peak`에서 가장 잦고 양 끝으로 갈수록 드문 삼각형 분포다. 이웃 최소 밝기 차 보장은 그대로다.
    pub mid_weight: f64,
    /// 가장 자주 뽑는 자리(범위에 대한 비율, 0~1).
    pub mid_peak: f64,
}

/// 영상마다 조금씩 다른 전체 밝기·대비. 씨앗으로 `gain`과 `offset`을 뽑아 모든 재료 밝기와
/// grain 밝기 범위를 `v -> gain * v + offset`으로 바꾼다(0~255로 자른다).
/// 이웃 grain 사이 최소 밝기 차는 바꾼 뒤의 밝기에서 지킨다.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ExposureSpec {
    /// gain을 `1 ± gain_jitter` 안에서 고르게 뽑는다(0~0.5). 0이면 1이다.
    pub gain_jitter: f64,
    /// offset을 `± offset_jitter_dn` 안에서 고르게 뽑는다(DN, 0~64). 0이면 0이다.
    pub offset_jitter_dn: f64,
}

/// 재질 경계의 모습.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct EdgeSpec {
    /// 재질 경계(Cu·barrier·절연막·보호층·층 사이)에만 더하는 흐림의 시그마(화소). 0이면 끈다.
    /// 옆벽이 여러 화소에 걸쳐 바뀌는 모습을 만든다. grain 사이 경계에는 따로 더하지 않는다.
    pub transition_sigma_px: f64,
    /// Cu 위·아래 면(접합면 반대쪽 면, 단독 pad는 윗면도)의 바로 바깥에 그리는 선을 켤지.
    pub face_line: bool,
    /// 그 선의 두께(nm).
    pub face_line_thickness_nm: f64,
    /// 그 선의 밝기(DN). 어두운 선이면 작은 값을 준다.
    pub face_line_brightness: f64,
}

/// pore: 밝은 테를 두른 작은 어두운 구멍. Cu 안에만 놓는다.
/// 답의 번호 지도는 바꾸지 않고(구멍 자리도 둘레 grain의 번호), `Truth::void_mask`에 따로 적는다.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PoreSpec {
    /// Cu 넓이 1 µm²당 pore 수. 0이면 넣지 않는다.
    pub density_per_um2: f64,
    /// 반지름 범위(nm).
    pub radius_nm: (f64, f64),
    /// 구멍 안 밝기(DN).
    pub core_dn: f64,
    /// 테의 밝기(DN).
    pub rim_dn: f64,
    /// 테의 폭(화소). 0이면 테가 없다.
    pub rim_width_px: f64,
    /// 모양의 불규칙한 정도(0~0.5). 0이면 원이고, 0보다 크면 반지름이 방향에 따라 매끄럽게 바뀐다.
    pub irregularity: f64,
    /// 테가 한쪽으로 몰린 정도(0~1). 0이면 고르게 두르고, 1이면 한쪽(주로 위나 아래)만 밝은 초승달이다.
    pub rim_crescent: f64,
    /// grain 경계·삼중점과 Cu 면 가까이에 놓는 쏠림(0~1). 0이면 Cu 안에 고르게 놓는다.
    pub boundary_bias: f64,
    /// 전체 흐림 뒤에 그려 또렷하게 할지. 거짓이면 흐림 전에 그린다(이전 동작).
    pub after_blur: bool,
}

/// 접합면 void(접합 쌍만): Cu-Cu 접합면을 따라 놓인 납작한 렌즈 모양 구멍.
///
/// 렌즈는 가로 폭 `W`, 가운데 두께 `T`이고, 가운데에서 `u`(양 끝 ±1)만큼 간 자리의 두께가 `T(1 - u²)`인
/// 양 끝이 뾰족한 모양이다. 가운데 선은 실제 접합면(물결 포함)을 따른다. 구멍은 재료가 없어 검정 수준으로
/// 어둡고, `bright_rim_fraction`만큼은 가장자리에 밝은 테가 번진다. 겹침 구간(위아래 Cu가 맞닿은 구간)
/// 안에만 놓고 서로 겹치지 않게 한다. 흐림 뒤에 그린다(pore와 같은 때). 답의 번호 지도는 바꾸지 않고
/// `Truth::interface_void_mask`에 따로 적는다(pore의 `Truth::void_mask`와 구별).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct InterfaceVoidSpec {
    /// 넣을 개수 범위(양 끝 포함). 겹침 구간에 자리가 모자라면 덜 넣는다.
    pub count: (u32, u32),
    /// 가로 폭 범위(nm).
    pub width_nm: (f64, f64),
    /// 가운데 두께 범위(nm, 접합면에 수직).
    pub thickness_nm: (f64, f64),
    /// 가장자리가 밝게 번지는 void의 비율(0~1).
    pub bright_rim_fraction: f64,
    /// 구멍 안 밝기(DN).
    pub core_dn: f64,
    /// 밝은 테의 밝기(DN).
    pub rim_dn: f64,
    /// 밝은 테의 폭(화소).
    pub rim_width_px: f64,
}

/// 영상 폭 전체에 걸친 층(기판, 위쪽 웨이퍼, 보호층 등). 구조 좌표 `y`가
/// `[top_nm, top_nm + thickness_nm)`인 띠이고 Cu·barrier가 아닌 자리를 덮는다.
/// 재료 지도에서는 `material::LAYER`다. 뒤에 적은 층이 앞의 층을 덮는다.
/// 단독 pad에서는 윗면 위(`y < 0`)가 보호층이므로 그 부분은 무시된다.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Stratum {
    /// 층 위쪽 가장자리의 `y`(nm).
    pub top_nm: f64,
    /// 층 두께(nm).
    pub thickness_nm: f64,
    /// 밝기(DN). 무늬 없이 고르다.
    pub brightness: f64,
    /// 구조(`y = 0`) 쪽 가장자리에서 더하는 밝기(DN, 음수면 어둡다). 가장자리에서 이만큼이고
    /// 층 안쪽으로 `edge_nm`마다 1/e로 줄어든다. 0이면 끈다(기판 위 가장자리의 밝은 테 등).
    pub edge_dn: f64,
    /// 그 밝기가 줄어드는 길이(nm).
    pub edge_nm: f64,
}

/// 접합면의 모습(접합 쌍만).
///
/// 물결: 위아래 Cu가 맞닿는 실제 접합면을 `y = 0` 직선에서 위아래로 조금 흔든다. 답의 접합선
/// (`Truth::bond_line`)은 물결의 평균인 직선 그대로이고, 실제 접합면은 `Truth::bond_interface_px`에 있다.
/// grain의 `spans_bond`와 넘김 목록은 실제 접합면을 넘었는지로 정하므로, 물결 때문에 직선 너머로
/// 나온 얇은 조각은 "넘은 grain"이 아니다.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct BondSpec {
    /// Cu-Cu 접합면 물결의 진폭(화소, 0~8). 0이면 곧다.
    pub wave_amplitude_px: f64,
    /// 물결의 파장(nm).
    pub wave_wavelength_nm: f64,
    /// 위아래 pad 폭이 어긋난 턱의 모서리(절연막 쪽)에 작은 검은 틈을 넣을지.
    pub step_void: bool,
    /// 틈의 가로 크기(nm).
    pub step_void_width_nm: f64,
    /// 틈의 세로 크기(nm).
    pub step_void_height_nm: f64,
    /// 틈의 밝기(DN).
    pub step_void_dn: f64,
    /// Cu-Cu 접합면을 따라 더하는 밝기(DN, 음수면 어두운 선). 0이면 끈다.
    /// 접합면을 넘은 grain 안에는 그리지 않는다. 답의 번호 지도는 바꾸지 않는다.
    pub cu_line_dn: f64,
    /// 그 선의 두께(nm).
    pub cu_line_thickness_nm: f64,
}

/// 화질 열화.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct DegradeSpec {
    /// 가우시안 흐림의 시그마(화소). 0이면 흐리지 않는다.
    pub blur_sigma_px: f64,
    /// 더하는 잡음의 표준편차(DN).
    pub noise_sigma_dn: f64,
    /// 신호에 비례하는 잡음의 비율. 화소 밝기 `v`에 표준편차 `ratio * v`의 잡음을 더 얹는다.
    pub noise_signal_ratio: f64,
    /// 커튼 줄무늬 수.
    pub curtain_count: u32,
    /// 줄무늬 폭의 범위(화소, 반치폭).
    pub curtain_width_px: (f64, f64),
    /// 줄무늬 세기(DN, 가장 센 줄무늬의 진폭).
    pub curtain_strength_dn: f64,
    /// 가로 밝기 기울기(DN). 왼쪽 끝에서 오른쪽 끝까지 이만큼 변한다.
    pub gradient_x_dn: f64,
    /// 세로 밝기 기울기(DN). 위쪽 끝에서 아래쪽 끝까지 이만큼 변한다.
    pub gradient_y_dn: f64,
    /// 잡음 분산 가운데 화소 사이에 상관이 있는 몫(0~1). 0이면 흰 잡음뿐이다.
    /// 상관 잡음은 흰 잡음을 가우시안(`noise_corr_sigma_px`)으로 거른 뒤 표준편차를 1로 다시 맞춘 것이라
    /// 몫과 상관없이 전체 표준편차는 `noise_sigma_dn`(과 신호 비례 몫) 그대로다.
    pub noise_corr_fraction: f64,
    /// 상관 잡음을 만드는 가우시안의 시그마(화소, 0.3~5).
    pub noise_corr_sigma_px: f64,
    /// 가로 스캔 줄 잡음: 행마다 더하는 밝기의 표준편차(DN). 0이면 끈다.
    pub line_noise_dn: f64,
    /// 가는 커튼 수: 폭 1~2화소의 세로 줄로, 위쪽 임의 높이에서 시작해 아래로 가며 약해진다.
    pub thin_curtain_count: u32,
    /// 가는 커튼의 폭 범위(화소).
    pub thin_curtain_width_px: (f64, f64),
    /// 가는 커튼의 세기(DN, 가장 센 줄의 진폭).
    pub thin_curtain_strength_dn: f64,
    /// 가는 커튼 가운데 어두운 줄의 비율(0~1). 나머지는 밝은 줄이다.
    pub thin_curtain_dark_fraction: f64,
    /// 가는 커튼 길이의 범위(스캔 영역 높이에 대한 비율).
    pub thin_curtain_length_frac: (f64, f64),
    /// 줄 바로 양옆 1화소에 반대 부호로 주는 몫(0~1, 진폭에 대한 비율).
    pub thin_curtain_flank: f64,
    /// 가는 커튼 하나의 진폭을 `thin_curtain_strength_dn`의 몇 배부터 뽑을지(0~1). 진폭은
    /// `[이 값, 1] x 세기`에서 고르게 뽑는다. 기본 0.5.
    pub thin_curtain_min_strength_frac: f64,
    /// 가는 커튼 가운데 맨 위 재질 경계(위쪽 층·보호층 아래 끝)나 pore 바로 아래에서 시작하는 것의
    /// 비율(0~1). 나머지는 임의 높이에서 시작한다.
    pub thin_curtain_anchor_fraction: f64,
    /// 가는 커튼의 밝기 차를 그 자리 밝기에 비례시키는 기준 밝기(DN, 0~255). 0보다 크면 밝기 `v`에서
    /// 진폭이 `진폭 x v / 이 값`이다(어두운 절연막에서는 약하고 밝은 Cu에서는 세다). 0이면 어디서나
    /// 같은 DN이다.
    pub thin_curtain_ref_dn: f64,
    /// 흐림 시그마가 영상 안 자리마다 바뀌는 정도(0~0.9). 시그마가 `blur_sigma_px * (1 ± 이 값)`
    /// 사이에서 넓은 무늬로 매끄럽게 바뀐다. 0이면 어디서나 같다.
    pub blur_vary: f64,
    /// 상관 잡음의 세로 시그마 / 가로 시그마(0.2~8). 1이면 방향성이 없고, 1보다 크면 세로 결이 생긴다.
    pub noise_corr_aspect: f64,
    /// 잡음이 밝기에 따라 바뀌는 기준 밝기(DN, 0~255). 0이면 잡음 세기가 밝기와 상관없다.
    /// 0보다 크면 밝기 `v`에서 잡음 시그마가 `noise_sigma_dn * (v / 이 값)^noise_level_exponent`다
    /// (어두운 절연막이 밝은 Cu보다 조용하다).
    pub noise_level_ref_dn: f64,
    /// 그 지수(0~1.5). 0.5면 shot noise다.
    pub noise_level_exponent: f64,
    /// 밝기와 상관없이 늘 있는 잡음(DN). 위 잡음과 제곱해 더한다.
    pub noise_floor_dn: f64,
}

/// 접합면 넘김(다리). 접합 쌍에서만 쓴다.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct BridgeSpec {
    /// 목표 BIF(0~1): Cu끼리 겹친 접합선 길이 가운데 양쪽에 걸친 grain이 차지하는 비율.
    pub target_bif: f64,
    /// 반타원으로 파고드는 넘김의 접합선 위 폭 범위(nm).
    pub width_nm: (f64, f64),
    /// 넘어간 깊이 범위(nm).
    pub depth_nm: (f64, f64),
    /// 넘김 가운데 마주 본 위아래 grain을 통째로 합치는 것의 비율(0~1). 가능할 때만 합친다.
    pub merged_fraction: f64,
    /// 파고드는 넘김 가운데 반타원 대신 꼭짓점 2~4개의 다각형(곧은 변, 모난 끝)으로 만드는 것의
    /// 비율(0~1). 다각형의 깊이(`BridgeRecord::depth_nm`)는 가장 깊은 꼭짓점이다.
    pub polygon_fraction: f64,
}

/// 합성 이미지 설정. `Default`는 깨끗한 접합 쌍(1536x1024, 4 nm/px)이다.
#[derive(Debug, Clone, PartialEq)]
pub struct SynthSpec {
    /// 난수 씨앗. 같은 설정이면 같은 영상과 답이 나온다.
    pub seed: u64,
    /// 영상만 바꾸는 효과(노출, 잡음, 커튼, pore, 얼룩, 흐림 무늬)의 난수에 섞는 값. 0이면 `seed`만 쓴다.
    /// 사전 설정은 사전 설정·모습·배치·CASE마다 다른 값을 넣어, 같은 씨앗이라도 이 효과들이
    /// 사전 설정끼리 같은 난수를 나눠 갖지 않게 한다(grain 구조는 `seed`로만 정한다).
    pub effects_salt: u64,
    /// 스캔 영역의 폭(화소).
    pub width: usize,
    /// 스캔 영역의 높이(화소). 데이터 바는 여기에 들어가지 않는다.
    pub height: usize,
    /// 가로 화소 크기(nm). CASE 2의 세로 화소 크기는 `px_nm / sin(52도)`다.
    pub px_nm: f64,
    /// 측정 CASE.
    pub case: Case,
    /// pad 배치.
    pub layout: Layout,
    /// 단독 pad의 치수(`layout`이 `Single`일 때 쓴다).
    pub single: PadDims,
    /// 접합 쌍의 위 pad 치수.
    pub upper: PadDims,
    /// 접합 쌍의 아래 pad 치수.
    pub lower: PadDims,
    /// 위 pad 중심이 아래 pad 중심보다 오른쪽으로 어긋난 거리(nm, 음수면 왼쪽).
    pub misalign_nm: f64,
    /// 구조 전체의 회전(도, 화소 공간에서 시계 방향이 +). 접합선 기울기 시험용이다.
    pub rotation_deg: f64,
    /// Cu 전체를 둘러싼 상자의 중심이 놓이는 자리(스캔 영역 폭·높이에 대한 비율).
    pub center_frac: (f64, f64),
    /// barrier.
    pub barrier: BarrierSpec,
    /// 절연막.
    pub dielectric: DielectricSpec,
    /// 보호층(단독 pad).
    pub protective: ProtectiveSpec,
    /// grain 모양.
    pub grain: GrainSpec,
    /// grain 밝기.
    pub tone: ToneSpec,
    /// 화질 열화.
    pub degrade: DegradeSpec,
    /// 접합면 넘김.
    pub bridge: BridgeSpec,
    /// 영상마다 다른 전체 밝기·대비.
    pub exposure: ExposureSpec,
    /// 재질 경계의 모습.
    pub edges: EdgeSpec,
    /// pore.
    pub pores: PoreSpec,
    /// 접합면 void(접합 쌍만). `None`이면 넣지 않는다(기본값, 이전 출력과 같다).
    pub interface_voids: Option<InterfaceVoidSpec>,
    /// 영상 폭 전체에 걸친 층(16개까지).
    pub strata: Vec<Stratum>,
    /// 접합면의 모습(접합 쌍만).
    pub bond: BondSpec,
    /// 영상 아래에 붙이는 데이터 바의 높이(화소). 0이면 붙이지 않는다.
    pub databar_px: usize,
    /// 16비트 영상도 만들지.
    pub bits16: bool,
    /// 화소 한 변의 초표본 수(1~8). 3이면 화소마다 3x3개 점으로 덮임 비율을 구한다.
    pub supersample: u32,
}

impl Default for PadDims {
    fn default() -> Self {
        PadDims {
            width_nm: 3000.0,
            height_nm: 800.0,
            sidewall_deg: 85.0,
            stem: None,
        }
    }
}

impl Default for BarrierSpec {
    fn default() -> Self {
        BarrierSpec {
            enabled: true,
            thickness_nm: 16.0,
            brightness: 225.0,
            look: BarrierLook::Custom,
        }
    }
}

impl Default for BondLineSpec {
    fn default() -> Self {
        BondLineSpec {
            visible: true,
            thickness_nm: 8.0,
            delta_dn: -14.0,
        }
    }
}

impl Default for DielectricSpec {
    fn default() -> Self {
        DielectricSpec {
            brightness: 72.0,
            layers: Vec::new(),
            bond_line: BondLineSpec::default(),
            extra_lines: Vec::new(),
        }
    }
}

impl Default for ProtectiveSpec {
    fn default() -> Self {
        ProtectiveSpec {
            thickness_nm: 900.0,
            brightness: 150.0,
            texture_dn: 14.0,
            texture_scale_nm: 24.0,
            above_brightness: 20.0,
            bottom_dark_dn: 0.0,
            bottom_dark_nm: 150.0,
        }
    }
}

impl Default for GrainSpec {
    fn default() -> Self {
        GrainSpec {
            mean_size_nm: 300.0,
            size_spread: 0.5,
            aspect: 1.0,
            twin_fraction: 0.15,
            twin_bands: (1, 2),
            twin_width_nm: (40.0, 110.0),
            twin_min_width_px: 3.0,
            twin_orientation: TwinOrientation::Random,
            boundary_warp: 0.0,
            twin_end_fraction: 0.0,
            twin_gap_spread: 0.0,
        }
    }
}

impl Default for ToneSpec {
    fn default() -> Self {
        ToneSpec {
            range: (55.0, 205.0),
            min_neighbor_diff_dn: 25.0,
            invisible_fraction: 0.0,
            invisible_max_diff_dn: 2.0,
            weak_fraction: 0.0,
            mottle_dn: 1.5,
            mottle_scale_nm: 150.0,
            surround_min_diff_dn: 12.0,
            blotch_dn: 0.0,
            blotch_scale: 0.35,
            tilt_dn: 0.0,
            mid_weight: 0.0,
            mid_peak: 0.5,
        }
    }
}

impl Default for ExposureSpec {
    fn default() -> Self {
        ExposureSpec {
            gain_jitter: 0.0,
            offset_jitter_dn: 0.0,
        }
    }
}

impl Default for EdgeSpec {
    fn default() -> Self {
        EdgeSpec {
            transition_sigma_px: 0.0,
            face_line: false,
            face_line_thickness_nm: 10.0,
            face_line_brightness: 8.0,
        }
    }
}

impl Default for PoreSpec {
    fn default() -> Self {
        PoreSpec {
            density_per_um2: 0.0,
            radius_nm: (8.0, 24.0),
            core_dn: 12.0,
            rim_dn: 215.0,
            rim_width_px: 1.5,
            irregularity: 0.0,
            rim_crescent: 0.0,
            boundary_bias: 0.0,
            after_blur: false,
        }
    }
}

impl Default for InterfaceVoidSpec {
    /// 4 nm/px 영상에서 폭 24~100 nm(6~25화소), 두께 10~20 nm(2.5~5화소)인 void 3~6개, 절반은 밝은 테.
    fn default() -> Self {
        InterfaceVoidSpec {
            count: (3, 6),
            width_nm: (24.0, 100.0),
            thickness_nm: (10.0, 20.0),
            bright_rim_fraction: 0.5,
            core_dn: 12.0,
            rim_dn: 200.0,
            rim_width_px: 1.2,
        }
    }
}

impl Default for BondSpec {
    fn default() -> Self {
        BondSpec {
            wave_amplitude_px: 0.0,
            wave_wavelength_nm: 600.0,
            step_void: false,
            step_void_width_nm: 60.0,
            step_void_height_nm: 30.0,
            step_void_dn: 6.0,
            cu_line_dn: 0.0,
            cu_line_thickness_nm: 6.0,
        }
    }
}

impl Default for DegradeSpec {
    fn default() -> Self {
        DegradeSpec {
            blur_sigma_px: 0.6,
            noise_sigma_dn: 2.0,
            noise_signal_ratio: 0.0,
            curtain_count: 0,
            curtain_width_px: (4.0, 14.0),
            curtain_strength_dn: 0.0,
            gradient_x_dn: 0.0,
            gradient_y_dn: 0.0,
            noise_corr_fraction: 0.0,
            noise_corr_sigma_px: 1.0,
            line_noise_dn: 0.0,
            thin_curtain_count: 0,
            thin_curtain_width_px: (1.0, 2.0),
            thin_curtain_strength_dn: 0.0,
            thin_curtain_dark_fraction: 0.15,
            thin_curtain_length_frac: (0.2, 1.1),
            thin_curtain_flank: 0.3,
            thin_curtain_min_strength_frac: 0.5,
            thin_curtain_anchor_fraction: 0.0,
            thin_curtain_ref_dn: 0.0,
            blur_vary: 0.0,
            noise_corr_aspect: 1.0,
            noise_level_ref_dn: 0.0,
            noise_level_exponent: 0.5,
            noise_floor_dn: 0.0,
        }
    }
}

impl Default for BridgeSpec {
    fn default() -> Self {
        BridgeSpec {
            target_bif: 0.0,
            width_nm: (80.0, 260.0),
            depth_nm: (40.0, 160.0),
            merged_fraction: 0.3,
            polygon_fraction: 0.0,
        }
    }
}

impl Default for SynthSpec {
    fn default() -> Self {
        SynthSpec {
            seed: 1,
            effects_salt: 0,
            width: 1536,
            height: 1024,
            px_nm: 4.0,
            case: Case::Case1,
            layout: Layout::Bonded,
            single: PadDims::default(),
            upper: PadDims::default(),
            lower: PadDims::default(),
            misalign_nm: 0.0,
            rotation_deg: 0.0,
            center_frac: (0.5, 0.5),
            barrier: BarrierSpec::default(),
            dielectric: DielectricSpec::default(),
            protective: ProtectiveSpec::default(),
            grain: GrainSpec::default(),
            tone: ToneSpec::default(),
            degrade: DegradeSpec::default(),
            bridge: BridgeSpec::default(),
            exposure: ExposureSpec::default(),
            edges: EdgeSpec::default(),
            pores: PoreSpec::default(),
            interface_voids: None,
            strata: Vec::new(),
            bond: BondSpec::default(),
            databar_px: 0,
            bits16: false,
            supersample: 3,
        }
    }
}

/// 값이 유한한지 본다.
fn finite(field: &'static str, v: f64) -> Result<(), SynthError> {
    if v.is_finite() {
        Ok(())
    } else {
        Err(SynthError::NotFinite(field))
    }
}

/// 값이 유한하고 `[min, max]` 안인지 본다.
fn within(field: &'static str, v: f64, min: f64, max: f64) -> Result<(), SynthError> {
    finite(field, v)?;
    if v < min || v > max {
        return Err(SynthError::OutOfRange {
            field,
            min,
            max,
            value: v,
        });
    }
    Ok(())
}

/// `(lo, hi)` 범위 쌍을 검사한다: 둘 다 `[min, max]` 안이고 `lo <= hi`.
fn pair(field: &'static str, v: (f64, f64), min: f64, max: f64) -> Result<(), SynthError> {
    within(field, v.0, min, max)?;
    within(field, v.1, min, max)?;
    if v.0 > v.1 {
        return Err(SynthError::OutOfRange {
            field,
            min: v.0,
            max,
            value: v.1,
        });
    }
    Ok(())
}

impl PadDims {
    /// 옆벽 기울기의 여접선(`1 / tan(각)`). 깊이 `d`에서 한쪽 벽이 `d * cot`만큼 안으로 들어온다.
    pub(crate) fn cot(&self) -> f64 {
        // 90도 근처에서 정확히 0이 되도록 (90 - 각)의 탄젠트로 계산한다.
        let (s, c) = dmath::sin_cos(dmath::deg_to_rad(90.0 - self.sidewall_deg));
        s / c
    }

    /// 치수를 검사한다. `names`는 오류에 쓰는 필드 이름(폭, 높이, 옆벽 각, stem 폭 비율,
    /// stem 높이, stem 어긋남)이다.
    fn validate(&self, names: [&'static str; 6]) -> Result<(), SynthError> {
        within(names[0], self.width_nm, 1.0, 1.0e7)?;
        within(names[1], self.height_nm, 1.0, 1.0e7)?;
        within(names[2], self.sidewall_deg, 45.0, 90.0)?;
        let narrow = self.width_nm - 2.0 * self.height_nm * self.cot();
        if narrow < 0.05 * self.width_nm {
            return Err(SynthError::BadGeometry(
                "옆벽 각이 작거나 pad가 높아서 접합면 반대쪽 면의 폭이 거의 남지 않습니다.",
            ));
        }
        if let Some(stem) = &self.stem {
            within(names[3], stem.width_frac, 0.05, 0.95)?;
            within(names[4], stem.height_nm, 1.0, 1.0e7)?;
            within(names[5], stem.offset_frac, -0.45, 0.45)?;
            // stem은 먼 쪽 면 안에 들어가고 양옆에 계단(접합면 폭의 2 % 이상)이 남아야 한다.
            let half = 0.5 * stem.width_frac * self.width_nm;
            let reach = stem.offset_frac.abs() * self.width_nm + half;
            if reach > 0.5 * narrow - 0.02 * self.width_nm {
                return Err(SynthError::BadGeometry(
                    "stem이 접합면 반대쪽 면 밖으로 나가거나 계단이 거의 남지 않습니다. stem 폭이나 어긋남을 줄이세요.",
                ));
            }
        }
        Ok(())
    }

    /// stem까지 넣은 전체 높이(nm).
    pub fn total_height_nm(&self) -> f64 {
        self.height_nm + self.stem.map_or(0.0, |s| s.height_nm)
    }
}

impl SynthSpec {
    /// 영상만 바꾸는 효과에 쓰는 씨앗. `effects_salt`가 0이면 `seed` 그대로다.
    pub(crate) fn effects_seed(&self) -> u64 {
        if self.effects_salt == 0 {
            self.seed
        } else {
            crate::rng::mix64(self.seed ^ crate::rng::mix64(self.effects_salt).rotate_left(17))
        }
    }

    /// 설정을 검사한다. `generate`가 맨 먼저 부른다.
    /// 숫자가 아닌 값, 범위를 벗어난 값, 서로 맞지 않는 치수, 너무 큰 크기에 오류를 돌려준다.
    pub fn validate(&self) -> Result<(), SynthError> {
        if self.width == 0 || self.height == 0 {
            return Err(SynthError::ZeroSize);
        }
        let rows = (self.height as u64).checked_add(self.databar_px as u64);
        let pixels = rows.and_then(|r| r.checked_mul(self.width as u64));
        match pixels {
            Some(p) if p <= MAX_PIXELS => {}
            other => {
                return Err(SynthError::TooLarge {
                    pixels: other.unwrap_or(u64::MAX),
                    max: MAX_PIXELS,
                });
            }
        }
        within("px_nm", self.px_nm, 0.01, 1000.0)?;
        within("rotation_deg", self.rotation_deg, -10.0, 10.0)?;
        within("center_frac.0", self.center_frac.0, -2.0, 3.0)?;
        within("center_frac.1", self.center_frac.1, -2.0, 3.0)?;
        within("supersample", self.supersample as f64, 1.0, 8.0)?;
        within("databar_px", self.databar_px as f64, 0.0, 4096.0)?;

        match self.layout {
            Layout::Single => {
                self.single.validate([
                    "single.width_nm",
                    "single.height_nm",
                    "single.sidewall_deg",
                    "single.stem.width_frac",
                    "single.stem.height_nm",
                    "single.stem.offset_frac",
                ])?;
            }
            Layout::Bonded => {
                self.upper.validate([
                    "upper.width_nm",
                    "upper.height_nm",
                    "upper.sidewall_deg",
                    "upper.stem.width_frac",
                    "upper.stem.height_nm",
                    "upper.stem.offset_frac",
                ])?;
                self.lower.validate([
                    "lower.width_nm",
                    "lower.height_nm",
                    "lower.sidewall_deg",
                    "lower.stem.width_frac",
                    "lower.stem.height_nm",
                    "lower.stem.offset_frac",
                ])?;
                within("misalign_nm", self.misalign_nm, -1.0e7, 1.0e7)?;
                let half = 0.5 * self.misalign_nm;
                let left =
                    (half - 0.5 * self.upper.width_nm).max(-half - 0.5 * self.lower.width_nm);
                let right =
                    (half + 0.5 * self.upper.width_nm).min(-half + 0.5 * self.lower.width_nm);
                if right - left < 4.0 * self.px_nm {
                    return Err(SynthError::BadGeometry(
                        "위아래 pad가 접합면에서 4픽셀 이상 겹치지 않습니다. 어긋남을 줄이세요.",
                    ));
                }
            }
        }

        within(
            "barrier.thickness_nm",
            self.barrier.thickness_nm,
            0.0,
            1.0e4,
        )?;
        within("barrier.brightness", self.barrier.brightness, 0.0, 255.0)?;

        let d = &self.dielectric;
        within("dielectric.brightness", d.brightness, 0.0, 255.0)?;
        if d.layers.len() > 64 || d.extra_lines.len() > 64 {
            return Err(SynthError::BadGeometry(
                "절연막 층과 가로 선은 각각 64개까지 넣을 수 있습니다.",
            ));
        }
        for layer in &d.layers {
            within("dielectric.layers.top_nm", layer.top_nm, -1.0e7, 1.0e7)?;
            within(
                "dielectric.layers.thickness_nm",
                layer.thickness_nm,
                0.0,
                1.0e7,
            )?;
            within("dielectric.layers.brightness", layer.brightness, 0.0, 255.0)?;
        }
        for line in &d.extra_lines {
            within("dielectric.extra_lines.y_nm", line.y_nm, -1.0e7, 1.0e7)?;
            within(
                "dielectric.extra_lines.thickness_nm",
                line.thickness_nm,
                0.0,
                1.0e4,
            )?;
            within(
                "dielectric.extra_lines.delta_dn",
                line.delta_dn,
                -255.0,
                255.0,
            )?;
        }
        within(
            "dielectric.bond_line.thickness_nm",
            d.bond_line.thickness_nm,
            0.0,
            1.0e4,
        )?;
        within(
            "dielectric.bond_line.delta_dn",
            d.bond_line.delta_dn,
            -255.0,
            255.0,
        )?;

        let p = &self.protective;
        within("protective.thickness_nm", p.thickness_nm, 0.0, 1.0e7)?;
        within("protective.brightness", p.brightness, 0.0, 255.0)?;
        within("protective.texture_dn", p.texture_dn, 0.0, 128.0)?;
        within(
            "protective.texture_scale_nm",
            p.texture_scale_nm,
            0.01,
            1.0e6,
        )?;
        within(
            "protective.above_brightness",
            p.above_brightness,
            0.0,
            255.0,
        )?;

        let g = &self.grain;
        within("grain.mean_size_nm", g.mean_size_nm, 1.0, 1.0e6)?;
        if g.mean_size_nm < MIN_GRAIN_PX * self.px_nm {
            return Err(SynthError::BadGeometry(
                "평균 grain 크기가 3픽셀보다 작습니다. grain을 키우거나 화소 크기를 줄이세요.",
            ));
        }
        within("grain.size_spread", g.size_spread, 0.0, 1.0)?;
        within("grain.aspect", g.aspect, 0.2, 8.0)?;
        within("grain.twin_fraction", g.twin_fraction, 0.0, 1.0)?;
        within("grain.twin_bands.0", g.twin_bands.0 as f64, 1.0, 32.0)?;
        within(
            "grain.twin_bands.1",
            g.twin_bands.1 as f64,
            g.twin_bands.0 as f64,
            32.0,
        )?;
        pair("grain.twin_width_nm", g.twin_width_nm, 0.01, 1.0e6)?;
        within("grain.twin_min_width_px", g.twin_min_width_px, 0.0, 100.0)?;

        let t = &self.tone;
        pair("tone.range", t.range, 0.0, 255.0)?;
        within(
            "tone.min_neighbor_diff_dn",
            t.min_neighbor_diff_dn,
            0.0,
            255.0,
        )?;
        if t.min_neighbor_diff_dn > 0.0 && t.range.1 - t.range.0 < 5.0 * t.min_neighbor_diff_dn {
            return Err(SynthError::BadGeometry(
                "grain 밝기 범위가 이웃 최소 밝기 차의 5배보다 좁아 밝기 차를 보장할 수 없습니다.",
            ));
        }
        within("tone.invisible_fraction", t.invisible_fraction, 0.0, 0.5)?;
        within(
            "tone.invisible_max_diff_dn",
            t.invisible_max_diff_dn,
            0.0,
            255.0,
        )?;
        within("tone.mottle_dn", t.mottle_dn, 0.0, 64.0)?;
        within("tone.mottle_scale_nm", t.mottle_scale_nm, 0.01, 1.0e6)?;
        within(
            "tone.surround_min_diff_dn",
            t.surround_min_diff_dn,
            0.0,
            100.0,
        )?;

        let q = &self.degrade;
        within("degrade.blur_sigma_px", q.blur_sigma_px, 0.0, 20.0)?;
        within("degrade.noise_sigma_dn", q.noise_sigma_dn, 0.0, 128.0)?;
        within("degrade.noise_signal_ratio", q.noise_signal_ratio, 0.0, 1.0)?;
        within("degrade.curtain_count", q.curtain_count as f64, 0.0, 1000.0)?;
        pair("degrade.curtain_width_px", q.curtain_width_px, 0.5, 1000.0)?;
        within(
            "degrade.curtain_strength_dn",
            q.curtain_strength_dn,
            0.0,
            128.0,
        )?;
        within("degrade.gradient_x_dn", q.gradient_x_dn, -255.0, 255.0)?;
        within("degrade.gradient_y_dn", q.gradient_y_dn, -255.0, 255.0)?;

        let b = &self.bridge;
        within("bridge.target_bif", b.target_bif, 0.0, 1.0)?;
        pair("bridge.width_nm", b.width_nm, 0.01, 1.0e7)?;
        pair("bridge.depth_nm", b.depth_nm, 0.01, 1.0e7)?;
        within("bridge.merged_fraction", b.merged_fraction, 0.0, 1.0)?;
        within("bridge.polygon_fraction", b.polygon_fraction, 0.0, 1.0)?;
        self.validate_looks()
    }

    /// 실제 이미지의 생김새를 흉내 내는 설정(쌍정 방향, 얼룩, 상관 잡음, 커튼, pore, 층, 접합면)을 검사한다.
    fn validate_looks(&self) -> Result<(), SynthError> {
        let g = &self.grain;
        if let TwinOrientation::NearHorizontal { spread_deg } = g.twin_orientation {
            within("grain.twin_orientation.spread_deg", spread_deg, 0.0, 90.0)?;
        }
        within("grain.boundary_warp", g.boundary_warp, 0.0, 0.15)?;
        within("grain.twin_end_fraction", g.twin_end_fraction, 0.0, 1.0)?;
        within("grain.twin_gap_spread", g.twin_gap_spread, 0.0, 3.0)?;

        let t = &self.tone;
        within("tone.weak_fraction", t.weak_fraction, 0.0, 0.5)?;
        within("tone.blotch_dn", t.blotch_dn, 0.0, 64.0)?;
        within("tone.blotch_scale", t.blotch_scale, 0.05, 4.0)?;
        within("tone.tilt_dn", t.tilt_dn, 0.0, 64.0)?;
        within("tone.mid_weight", t.mid_weight, 0.0, 1.0)?;
        within("tone.mid_peak", t.mid_peak, 0.0, 1.0)?;

        let e = &self.exposure;
        within("exposure.gain_jitter", e.gain_jitter, 0.0, 0.5)?;
        within("exposure.offset_jitter_dn", e.offset_jitter_dn, 0.0, 64.0)?;

        let q = &self.degrade;
        within(
            "degrade.noise_corr_fraction",
            q.noise_corr_fraction,
            0.0,
            1.0,
        )?;
        within(
            "degrade.noise_corr_sigma_px",
            q.noise_corr_sigma_px,
            0.3,
            5.0,
        )?;
        within("degrade.line_noise_dn", q.line_noise_dn, 0.0, 64.0)?;
        within(
            "degrade.thin_curtain_count",
            q.thin_curtain_count as f64,
            0.0,
            5000.0,
        )?;
        pair(
            "degrade.thin_curtain_width_px",
            q.thin_curtain_width_px,
            0.5,
            8.0,
        )?;
        within(
            "degrade.thin_curtain_strength_dn",
            q.thin_curtain_strength_dn,
            0.0,
            128.0,
        )?;
        within(
            "degrade.thin_curtain_dark_fraction",
            q.thin_curtain_dark_fraction,
            0.0,
            1.0,
        )?;
        pair(
            "degrade.thin_curtain_length_frac",
            q.thin_curtain_length_frac,
            0.01,
            2.0,
        )?;
        within("degrade.thin_curtain_flank", q.thin_curtain_flank, 0.0, 1.0)?;
        within(
            "degrade.thin_curtain_min_strength_frac",
            q.thin_curtain_min_strength_frac,
            0.0,
            1.0,
        )?;
        within(
            "degrade.thin_curtain_anchor_fraction",
            q.thin_curtain_anchor_fraction,
            0.0,
            1.0,
        )?;
        within(
            "degrade.thin_curtain_ref_dn",
            q.thin_curtain_ref_dn,
            0.0,
            255.0,
        )?;
        within("degrade.blur_vary", q.blur_vary, 0.0, 0.9)?;
        within("degrade.noise_corr_aspect", q.noise_corr_aspect, 0.2, 8.0)?;
        within(
            "degrade.noise_level_ref_dn",
            q.noise_level_ref_dn,
            0.0,
            255.0,
        )?;
        within(
            "degrade.noise_level_exponent",
            q.noise_level_exponent,
            0.0,
            1.5,
        )?;
        within("degrade.noise_floor_dn", q.noise_floor_dn, 0.0, 64.0)?;
        if q.noise_corr_fraction > 0.0 && q.noise_corr_sigma_px * q.noise_corr_aspect > 20.0 {
            return Err(SynthError::BadGeometry(
                "상관 잡음의 세로 시그마(시그마 x 세로/가로 비)가 20화소를 넘습니다. 둘 중 하나를 줄이세요.",
            ));
        }
        let p = &self.protective;
        within("protective.bottom_dark_dn", p.bottom_dark_dn, -128.0, 128.0)?;
        within("protective.bottom_dark_nm", p.bottom_dark_nm, 0.01, 1.0e6)?;

        let ed = &self.edges;
        within(
            "edges.transition_sigma_px",
            ed.transition_sigma_px,
            0.0,
            10.0,
        )?;
        within(
            "edges.face_line_thickness_nm",
            ed.face_line_thickness_nm,
            0.0,
            1.0e4,
        )?;
        within(
            "edges.face_line_brightness",
            ed.face_line_brightness,
            0.0,
            255.0,
        )?;

        let p = &self.pores;
        within("pores.density_per_um2", p.density_per_um2, 0.0, 1000.0)?;
        pair("pores.radius_nm", p.radius_nm, 0.1, 1.0e4)?;
        within("pores.core_dn", p.core_dn, 0.0, 255.0)?;
        within("pores.rim_dn", p.rim_dn, 0.0, 255.0)?;
        within("pores.rim_width_px", p.rim_width_px, 0.0, 10.0)?;
        within("pores.irregularity", p.irregularity, 0.0, 0.5)?;
        within("pores.rim_crescent", p.rim_crescent, 0.0, 1.0)?;
        within("pores.boundary_bias", p.boundary_bias, 0.0, 1.0)?;
        if let Some(v) = &self.interface_voids {
            if v.count.0 > v.count.1 || v.count.1 > 1000 {
                return Err(SynthError::BadGeometry(
                    "접합면 void 개수 범위가 올바르지 않습니다(작은 값 <= 큰 값 <= 1000).",
                ));
            }
            pair("interface_voids.width_nm", v.width_nm, 0.1, 1.0e5)?;
            pair("interface_voids.thickness_nm", v.thickness_nm, 0.1, 1.0e4)?;
            within(
                "interface_voids.bright_rim_fraction",
                v.bright_rim_fraction,
                0.0,
                1.0,
            )?;
            within("interface_voids.core_dn", v.core_dn, 0.0, 255.0)?;
            within("interface_voids.rim_dn", v.rim_dn, 0.0, 255.0)?;
            within("interface_voids.rim_width_px", v.rim_width_px, 0.0, 10.0)?;
        }

        if self.strata.len() > 16 {
            return Err(SynthError::BadGeometry(
                "영상 폭 전체에 걸친 층은 16개까지 넣을 수 있습니다.",
            ));
        }
        for s in &self.strata {
            within("strata.top_nm", s.top_nm, -1.0e7, 1.0e7)?;
            within("strata.thickness_nm", s.thickness_nm, 0.0, 1.0e7)?;
            within("strata.brightness", s.brightness, 0.0, 255.0)?;
            within("strata.edge_dn", s.edge_dn, -128.0, 128.0)?;
            within("strata.edge_nm", s.edge_nm, 0.01, 1.0e6)?;
        }

        let b = &self.bond;
        within("bond.wave_amplitude_px", b.wave_amplitude_px, 0.0, 8.0)?;
        within("bond.wave_wavelength_nm", b.wave_wavelength_nm, 1.0, 1.0e7)?;
        within("bond.step_void_width_nm", b.step_void_width_nm, 0.0, 1.0e5)?;
        within(
            "bond.step_void_height_nm",
            b.step_void_height_nm,
            0.0,
            1.0e5,
        )?;
        within("bond.step_void_dn", b.step_void_dn, 0.0, 255.0)?;
        within("bond.cu_line_dn", b.cu_line_dn, -128.0, 128.0)?;
        within(
            "bond.cu_line_thickness_nm",
            b.cu_line_thickness_nm,
            0.0,
            1.0e4,
        )?;
        if self.layout == Layout::Bonded && b.wave_amplitude_px > 0.0 {
            // 물결은 pad 높이의 1/4을 넘지 않아야 위아래 pad의 모양이 그대로다.
            let amp_nm = b.wave_amplitude_px * self.px_nm / self.case.height_factor();
            if amp_nm > 0.25 * self.upper.height_nm.min(self.lower.height_nm) {
                return Err(SynthError::BadGeometry(
                    "접합면 물결의 진폭이 pad 높이의 1/4보다 큽니다. 진폭을 줄이세요.",
                ));
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_spec_is_valid() {
        assert_eq!(SynthSpec::default().validate(), Ok(()));
        let single = SynthSpec {
            layout: Layout::Single,
            ..SynthSpec::default()
        };
        assert_eq!(single.validate(), Ok(()));
    }

    #[test]
    fn case2_factor_is_sin_52() {
        assert!((case2_height_factor() - 0.788_010_753_606_722).abs() < 1e-15);
        assert_eq!(Case::Case1.height_factor(), 1.0);
    }

    #[test]
    fn vertical_wall_has_zero_cot() {
        let p = PadDims {
            sidewall_deg: 90.0,
            ..PadDims::default()
        };
        assert_eq!(p.cot(), 0.0);
        let q = PadDims::default();
        assert!((q.cot() - (85.0f64).to_radians().tan().recip()).abs() < 1e-12);
    }

    #[test]
    fn rejects_bad_values() {
        let s = SynthSpec {
            width: 0,
            ..SynthSpec::default()
        };
        assert_eq!(s.validate(), Err(SynthError::ZeroSize));

        let s = SynthSpec {
            px_nm: f64::NAN,
            ..SynthSpec::default()
        };
        assert_eq!(s.validate(), Err(SynthError::NotFinite("px_nm")));

        let s = SynthSpec {
            width: 100_000,
            height: 100_000,
            ..SynthSpec::default()
        };
        assert!(matches!(s.validate(), Err(SynthError::TooLarge { .. })));

        let s = SynthSpec {
            height: usize::MAX,
            databar_px: 10,
            ..SynthSpec::default()
        };
        assert!(matches!(s.validate(), Err(SynthError::TooLarge { .. })));

        let mut s = SynthSpec::default();
        s.upper.sidewall_deg = 30.0;
        assert!(matches!(s.validate(), Err(SynthError::OutOfRange { .. })));

        let mut s = SynthSpec::default();
        s.upper.height_nm = 20_000.0;
        s.upper.sidewall_deg = 60.0;
        assert!(matches!(s.validate(), Err(SynthError::BadGeometry(_))));

        let s = SynthSpec {
            misalign_nm: 5000.0,
            ..SynthSpec::default()
        };
        assert!(matches!(s.validate(), Err(SynthError::BadGeometry(_))));

        let mut s = SynthSpec::default();
        s.grain.mean_size_nm = 5.0;
        assert!(matches!(s.validate(), Err(SynthError::BadGeometry(_))));

        let mut s = SynthSpec::default();
        s.tone.range = (100.0, 120.0);
        assert!(matches!(s.validate(), Err(SynthError::BadGeometry(_))));

        let mut s = SynthSpec::default();
        s.grain.twin_width_nm = (100.0, 50.0);
        assert!(matches!(s.validate(), Err(SynthError::OutOfRange { .. })));

        let mut s = SynthSpec::default();
        s.degrade.noise_sigma_dn = f64::INFINITY;
        assert_eq!(
            s.validate(),
            Err(SynthError::NotFinite("degrade.noise_sigma_dn"))
        );
    }
}
