//! 사전 설정: 열화 정도(Clean / Normal / Degraded)와 grain 모습(Look)을 따로 고른다.
//!
//! 세 사전 설정은 모두 FIB 이온 채널링 이미지다운 밝기 구성을 기본으로 한다: 절연막은 어둡고
//! 고르며(25 DN), Cu grain은 절연막만큼 어두운 것부터 아주 밝은 것까지 넓게 흩어지되 중간 회색이
//! 가장 잦고(32~205 DN, 101 DN 근처가 가장 잦은 삼각형 분포),
//! barrier는 분해되지 않으며, 단독 pad 위에는 평균 밝기가 Cu와 겹치는 고른 Pt 띠가, 영상 위·아래에는
//! 폭 전체에 걸친 고른 층(위쪽 웨이퍼·기판)이 있다. 사전 설정끼리는 열화 정도만 다르다.
//!
//! **씨앗마다 바뀌는 것.** 분석기가 한 가지 모습에 맞춰지지 않도록 구조와 일부 생김새를 씨앗으로
//! 흔든다(같은 씨앗이면 사전 설정·모습이 달라도 구조 치수는 같다):
//! pad 접합면 폭 2400~3400 nm, 높이 620~980 nm, 옆벽 각 78~90도(pad마다 따로),
//! 위아래 어긋남(크기는 표 값의 0.3~1.5배에 ±30 nm, 방향 무작위), Cu 상자 중심 자리(가로 ±6 %,
//! 세로 ±4 %), 위쪽 층과 위 pad 사이 간격 0~300 nm, 기판과 아래 pad 사이 간격 200~600 nm,
//! 기판 위 가장자리의 밝은 테 5~30 DN, 위쪽 층 아래 가장자리의 어두운 띠 0~25 DN,
//! 단독 pad의 Pt 아래쪽 어두운 띠 10~35 DN(150 nm), 흐림 시그마(표 값의 0.75~1.35배),
//! Cu-Cu 접합면 어두운 선(0에서 표 값까지, 15 %는 없음), 절연막 접합선(밝은 선 65 %, 어두운 선 35 %,
//! 세기는 표 값의 0.7~1.3배), 가짜 가로선 세기(표 값의 0.6~1.4배).
//! 노출·잡음·커튼·pore·얼룩 같은 영상만 바꾸는 효과의 난수는 사전 설정·모습·배치·CASE마다 달라
//! (`SynthSpec::effects_salt`) 같은 씨앗이라도 사전 설정끼리 같은 값을 나눠 갖지 않는다.
//!
//! | 항목 | Clean | Normal | Degraded |
//! |---|---|---|---|
//! | 흐림 시그마(px, 씨앗마다 0.75~1.35배) | 0.6 | 1.0 | 1.5 |
//! | 흐림 시그마의 자리별 흔들림 | ±20 % | ±30 % | ±35 % |
//! | 잡음 시그마(DN, 밝기 110 DN에서) | 2 | 4 | 9 |
//! | 바닥 잡음(DN) | 0.4 | 0.5 | 0.8 |
//! | 잡음 가운데 상관 잡음 몫(분산) | 0.4 | 0.8 | 0.85 |
//! | 상관 잡음 가로 시그마(px) / 세로/가로 비 | 0.7 / 2.2 | 0.7 / 2.2 | 0.8 / 2.2 |
//! | 신호 비례 잡음 비율 | 0 | 0.01 | 0.02 |
//! | 가로 줄 잡음(DN) | 0 | 1 | 2.5 |
//! | 가는 커튼 수(폭 1536px 기준) / 가장 센 세기(DN) | 0 / 0 | 220 / 55 | 320 / 65 |
//! | 가는 커튼 가운데 재질 경계·pore에서 시작하는 것 | - | 50 % | 50 % |
//! | 넓은 줄무늬 수(폭 1536px 기준) / 세기(DN) | 0 / 0 | 0 / 0 | 8 / 10 |
//! | 밝기 기울기 가로/세로(DN) | 0 / 0 | 0 / 0 | 14 / -10 |
//! | grain 안 얼룩(DN) / 기울기(DN) | 1.5 / 1 | 3 / 1.5 | 6 / 4 |
//! | pore(µm²당) | 0 | 3 | 8 |
//! | 재질 경계 흐림 시그마(px) | 1.0 | 2.0 | 3.0 |
//! | 이웃 최소 밝기 차(DN) | 25 | 12 | 8 |
//! | 약한 경계로 고르는 쌍의 비율(밝기 차 2.5 DN~최소 차, 넣을 수 있는 만큼) | 10 % | 25 % | 30 % |
//! | 보이지 않는 경계 비율 | 0 % | 2 % | 4 % |
//! | 노출 흔들기 gain / offset(DN) | ±0.04 / ±4 | ±0.06 / ±6 | ±0.08 / ±8 |
//! | 위아래 pad 어긋남(nm, 씨앗마다 흔듦) | 0 | 80 | 200 |
//! | 턱 모서리 틈 | 없음 | 있음 | 있음 |
//! | Cu-Cu 접합면 물결 진폭(px) | 0 | 1.0 | 2.5 |
//! | Cu-Cu 접합면 어두운 선(DN, 가장 센 값) | -15 | -40 | -40 |
//! | 절연막 접합선 세기(DN) | 14 | 10 | 7 |
//! | 절연막 층(접합선 양쪽 60 nm) | 없음 | +6 DN | +5 DN |
//! | pad 윗면·아랫면 높이의 밝은 가로선(가짜 후보, DN) | 없음 | +8 | +12 |
//!
//! 공통: 시야 폭 6144 nm(1536px이면 4 nm/px), 접합 쌍의 목표 BIF 0.3(넘김의 70 %는 다각형),
//! 절연막 25 DN, grain 밝기 32~205 DN(가운데 가중), barrier 분해되지 않음, Cu 면 바로 바깥의 어두운 선
//! (8 DN, 2.5px), Pt 띠 115 DN(무늬 3 DN), 위쪽 층 95 DN, 아래쪽 기판 155 DN,
//! 잡음 세기는 밝기의 0.9제곱에 비례(어두운 절연막이 Cu보다 3~4배 조용하다), 가는 커튼의 밝기 차는
//! 그 자리 밝기에 비례(110 DN에서 표 값, 절연막에서는 약 1/4), pore 반지름 8~24 nm,
//! 구멍 12 DN, 테 215 DN(폭 1.5px, 한쪽이 밝은 초승달, 모양 흔들림 0.25, grain 경계·면 쪽으로 쏠림 0.75,
//! 흐림 뒤에 그림).
//!
//! 모습(Look):
//!
//! | 항목 | 등축(Equiaxed) | 나노쌍정(Nanotwin) | 기둥형(Columnar) |
//! |---|---|---|---|
//! | 평균 grain 크기(nm) | 300 | 160 | 기둥 높이와 폭에서 정함 |
//! | 세로/가로 비 | 1.0 | 1.4 | 기둥 높이(가장 낮은 pad 높이의 95 %) / 기둥 폭(110~170 nm) |
//! | 쌍정 grain 비율 | 사전 설정 값(15/25/30 %) | 85 % | 사전 설정 값 |
//! | grain당 띠 수 | 1~3 | 4~12 | 1~3 |
//! | 띠 폭(nm) | 25~90 | 8~25 | 25~90 |
//! | 띠 방향 | 무작위 | 거의 가로(±8도) | 무작위 |
//! | grain 안에서 끝나는 띠 | 40 % | 35 % | 30 % |
//! | 띠 간격의 불규칙함 | 0.5 | 1.2 | 0.5 |
//! | 경계 휘기(grain 크기 비율) | 0.14 | 0.12 | 0.05 |
//!
//! 기둥형은 기둥 높이가 pad 높이에 가깝게 세로로 긴 Voronoi 조각을 써서 옆면이 거의 평행한
//! 기둥이 층 두께를 가로지르게 한다.
//!
//! 이 값들은 회사 이미지를 보기 전의 제안값이며, 만든 `SynthSpec`의 필드를 고쳐 바꿀 수 있다.
//! 절연막이 중간 회색인 변형은 `SynthSpec::use_mid_gray_dielectric`로 만든다.

use crate::model::stream;
use crate::rng::{Rng, mix64};
use crate::spec::{
    BarrierLook, BondLineLook, BondLineSpec, Case, DielectricLayer, DielectricLine, Layout,
    PadDims, StemSpec, Stratum, SynthSpec, TwinOrientation,
};

/// 사전 설정의 종류(열화 정도).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Preset {
    /// 깨끗한 이미지: 흐림·잡음이 작고 대부분의 경계가 잘 보인다.
    Clean,
    /// 보통 이미지: 상관 잡음, 가는 커튼 여러 줄, pore, 약한 경계와 보이지 않는 경계가 있다.
    Normal,
    /// 열화 이미지: 잡음·흐림·커튼이 세고 pore가 많고 밝기 기울기가 있다.
    Degraded,
}

/// grain 모습.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Look {
    /// 등축 grain(어닐링 쌍정이 여러 방향).
    Equiaxed,
    /// 나노쌍정 Cu(작고 세로로 긴 grain 안에 촘촘하고 간격이 불규칙한 가로 줄).
    Nanotwin,
    /// 기둥형 grain(옆면이 거의 평행하고 층 두께를 가로지르는 grain).
    Columnar,
}

/// 사전 설정 하나의 값 묶음. 뜻은 모듈 문서의 표와 같다.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PresetValues {
    /// 가우시안 흐림 시그마(화소). 씨앗마다 0.75~1.35배로 흔든다.
    pub blur_sigma_px: f64,
    /// 밝기 110 DN에서의 잡음 시그마(DN). 다른 밝기에서는 밝기의 0.9제곱에 비례한다.
    pub noise_sigma_dn: f64,
    /// 신호에 비례하는 잡음 비율.
    pub noise_signal_ratio: f64,
    /// 영상 폭 1536화소 기준 넓은 커튼 줄무늬 수. 다른 폭에서는 폭에 비례해 바꾼다.
    pub curtain_count_per_1536: u32,
    /// 넓은 커튼 세기(DN).
    pub curtain_strength_dn: f64,
    /// 가로 밝기 기울기(DN).
    pub gradient_x_dn: f64,
    /// 세로 밝기 기울기(DN).
    pub gradient_y_dn: f64,
    /// 이웃 grain 사이 최소 밝기 차(DN).
    pub min_neighbor_diff_dn: f64,
    /// 보이지 않는 경계(밝기를 거의 같게 만든 이웃 쌍)의 비율.
    pub invisible_fraction: f64,
    /// 쌍정 띠를 가진 grain의 비율(등축·기둥형 모습에서 쓴다).
    pub twin_fraction: f64,
    /// grain 안 얼룩 세기(DN, 예전의 영상 전체 무늬). 이온 이미지 사전 설정에서는 0이고
    /// grain마다 다른 얼룩(`blotch_dn`)을 쓴다.
    pub mottle_dn: f64,
    /// 위아래 pad의 좌우 어긋남(nm). 씨앗마다 크기(0.3~1.5배, ±30 nm)와 방향을 흔든다.
    pub misalign_nm: f64,
    /// 절연막 접합선의 주변 대비 밝기 차(DN, 크기). 밝은 선인지 어두운 선인지는 씨앗으로 정한다.
    pub bond_line_delta_dn: f64,
    /// 접합선 양쪽 60 nm 절연막 층의 기본 밝기 대비 차(DN). 0이면 층을 넣지 않는다.
    pub layer_delta_dn: f64,
    /// pad 윗면·아랫면 높이의 가는 밝은 가로선(접합선이 아닌 가짜 후보)을 넣을지.
    pub distractor_lines: bool,
    /// 그 가로선의 밝기 차(DN).
    pub distractor_delta_dn: f64,
    /// 잡음 분산 가운데 상관 잡음의 몫.
    pub noise_corr_fraction: f64,
    /// 상관 잡음 가로 시그마(화소).
    pub noise_corr_sigma_px: f64,
    /// 가로 줄 잡음(DN).
    pub line_noise_dn: f64,
    /// 영상 폭 1536화소 기준 가는 커튼 수.
    pub thin_curtain_count_per_1536: u32,
    /// 가는 커튼 가장 센 세기(DN). 줄마다 이 값의 0.25~1배다.
    pub thin_curtain_strength_dn: f64,
    /// grain마다 다른 얼룩 세기(DN).
    pub blotch_dn: f64,
    /// grain마다 다른 밝기 기울기(DN).
    pub tilt_dn: f64,
    /// pore 밀도(µm²당).
    pub pore_density_per_um2: f64,
    /// 재질 경계 흐림 시그마(화소).
    pub transition_sigma_px: f64,
    /// 노출 gain 흔들기.
    pub gain_jitter: f64,
    /// 노출 offset 흔들기(DN).
    pub offset_jitter_dn: f64,
    /// Cu-Cu 접합면 물결 진폭(화소).
    pub wave_amplitude_px: f64,
    /// 턱 모서리 틈을 넣을지.
    pub step_void: bool,
    /// Cu-Cu 접합면 선의 가장 센 밝기(DN, 음수면 어둡다). 씨앗마다 0에서 이 값 사이로 정한다.
    pub cu_line_dn: f64,
    /// 약한 경계 비율(밝기 차가 보이지 않는 경계보다 크고 최소 차보다 작은 이웃 쌍).
    pub weak_fraction: f64,
    /// 흐림 시그마가 자리마다 바뀌는 정도.
    pub blur_vary: f64,
    /// 상관 잡음의 세로/가로 시그마 비.
    pub noise_corr_aspect: f64,
    /// 밝기와 상관없는 바닥 잡음(DN).
    pub noise_floor_dn: f64,
    /// 가는 커튼 가운데 맨 위 재질 경계나 pore 아래에서 시작하는 것의 비율.
    pub thin_curtain_anchor_fraction: f64,
}

/// `Preset::Clean`의 값.
pub const PRESET_CLEAN: PresetValues = PresetValues {
    blur_sigma_px: 0.6,
    noise_sigma_dn: 2.0,
    noise_signal_ratio: 0.0,
    curtain_count_per_1536: 0,
    curtain_strength_dn: 0.0,
    gradient_x_dn: 0.0,
    gradient_y_dn: 0.0,
    min_neighbor_diff_dn: 25.0,
    invisible_fraction: 0.0,
    twin_fraction: 0.15,
    mottle_dn: 0.0,
    misalign_nm: 0.0,
    bond_line_delta_dn: 14.0,
    layer_delta_dn: 0.0,
    distractor_lines: false,
    distractor_delta_dn: 0.0,
    noise_corr_fraction: 0.4,
    noise_corr_sigma_px: 0.7,
    line_noise_dn: 0.0,
    thin_curtain_count_per_1536: 0,
    thin_curtain_strength_dn: 0.0,
    blotch_dn: 1.5,
    tilt_dn: 1.0,
    pore_density_per_um2: 0.0,
    transition_sigma_px: 1.0,
    gain_jitter: 0.04,
    offset_jitter_dn: 4.0,
    wave_amplitude_px: 0.0,
    step_void: false,
    cu_line_dn: -15.0,
    weak_fraction: 0.10,
    blur_vary: 0.2,
    noise_corr_aspect: 2.2,
    noise_floor_dn: 0.4,
    thin_curtain_anchor_fraction: 0.0,
};

/// `Preset::Normal`의 값.
pub const PRESET_NORMAL: PresetValues = PresetValues {
    blur_sigma_px: 1.0,
    noise_sigma_dn: 4.0,
    noise_signal_ratio: 0.01,
    curtain_count_per_1536: 0,
    curtain_strength_dn: 0.0,
    gradient_x_dn: 0.0,
    gradient_y_dn: 0.0,
    min_neighbor_diff_dn: 12.0,
    invisible_fraction: 0.02,
    twin_fraction: 0.25,
    mottle_dn: 0.0,
    misalign_nm: 80.0,
    bond_line_delta_dn: 10.0,
    layer_delta_dn: 6.0,
    distractor_lines: true,
    distractor_delta_dn: 8.0,
    noise_corr_fraction: 0.8,
    noise_corr_sigma_px: 0.7,
    line_noise_dn: 1.0,
    thin_curtain_count_per_1536: 220,
    thin_curtain_strength_dn: 55.0,
    blotch_dn: 3.0,
    tilt_dn: 1.5,
    pore_density_per_um2: 3.0,
    transition_sigma_px: 2.0,
    gain_jitter: 0.06,
    offset_jitter_dn: 6.0,
    wave_amplitude_px: 1.0,
    step_void: true,
    cu_line_dn: -40.0,
    weak_fraction: 0.25,
    blur_vary: 0.3,
    noise_corr_aspect: 2.2,
    noise_floor_dn: 0.5,
    thin_curtain_anchor_fraction: 0.5,
};

/// `Preset::Degraded`의 값.
pub const PRESET_DEGRADED: PresetValues = PresetValues {
    blur_sigma_px: 1.5,
    noise_sigma_dn: 9.0,
    noise_signal_ratio: 0.02,
    curtain_count_per_1536: 8,
    curtain_strength_dn: 10.0,
    gradient_x_dn: 14.0,
    gradient_y_dn: -10.0,
    min_neighbor_diff_dn: 8.0,
    invisible_fraction: 0.04,
    twin_fraction: 0.30,
    mottle_dn: 0.0,
    misalign_nm: 200.0,
    bond_line_delta_dn: 7.0,
    layer_delta_dn: 5.0,
    distractor_lines: true,
    distractor_delta_dn: 12.0,
    noise_corr_fraction: 0.85,
    noise_corr_sigma_px: 0.8,
    line_noise_dn: 2.5,
    thin_curtain_count_per_1536: 320,
    thin_curtain_strength_dn: 65.0,
    blotch_dn: 6.0,
    tilt_dn: 4.0,
    pore_density_per_um2: 8.0,
    transition_sigma_px: 3.0,
    gain_jitter: 0.08,
    offset_jitter_dn: 8.0,
    wave_amplitude_px: 2.5,
    step_void: true,
    cu_line_dn: -40.0,
    weak_fraction: 0.30,
    blur_vary: 0.35,
    noise_corr_aspect: 2.2,
    noise_floor_dn: 0.8,
    thin_curtain_anchor_fraction: 0.5,
};

/// 모습 하나의 값 묶음. 뜻은 모듈 문서의 표와 같다.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct LookValues {
    /// 세로/가로 비(`column_fit`이면 쓰지 않는다).
    pub aspect: f64,
    /// 쌍정 grain 비율. 음수면 사전 설정의 값을 쓴다.
    pub twin_fraction: f64,
    /// grain당 띠 수 범위.
    pub twin_bands: (u32, u32),
    /// 띠 폭 범위(nm).
    pub twin_width_nm: (f64, f64),
    /// 띠 방향 분포.
    pub twin_orientation: TwinOrientation,
    /// 경계 휘기.
    pub boundary_warp: f64,
    /// 평균 grain 크기(nm, `column_fit`이면 쓰지 않는다).
    pub mean_size_nm: f64,
    /// grain 안에서 끝나는 띠의 비율.
    pub twin_end_fraction: f64,
    /// 띠 간격의 불규칙함.
    pub twin_gap_spread: f64,
    /// 기둥형: grain 높이를 가장 낮은 pad 높이의 95 %로, 폭을 `column_width_nm`에서 뽑아
    /// 세로/가로 비와 평균 크기를 정한다.
    pub column_fit: bool,
    /// 기둥 폭 범위(nm, `column_fit`일 때만).
    pub column_width_nm: (f64, f64),
}

/// `Look::Equiaxed`의 값.
pub const LOOK_EQUIAXED: LookValues = LookValues {
    aspect: 1.0,
    twin_fraction: -1.0,
    twin_bands: (1, 3),
    twin_width_nm: (25.0, 90.0),
    twin_orientation: TwinOrientation::Random,
    boundary_warp: 0.14,
    mean_size_nm: 300.0,
    twin_end_fraction: 0.4,
    twin_gap_spread: 0.5,
    column_fit: false,
    column_width_nm: (0.0, 0.0),
};

/// `Look::Nanotwin`의 값.
pub const LOOK_NANOTWIN: LookValues = LookValues {
    aspect: 1.4,
    twin_fraction: 0.85,
    twin_bands: (4, 12),
    twin_width_nm: (8.0, 25.0),
    twin_orientation: TwinOrientation::NearHorizontal { spread_deg: 8.0 },
    boundary_warp: 0.12,
    mean_size_nm: 160.0,
    twin_end_fraction: 0.35,
    twin_gap_spread: 1.2,
    column_fit: false,
    column_width_nm: (0.0, 0.0),
};

/// `Look::Columnar`의 값.
pub const LOOK_COLUMNAR: LookValues = LookValues {
    aspect: 5.0,
    twin_fraction: -1.0,
    twin_bands: (1, 3),
    twin_width_nm: (25.0, 90.0),
    twin_orientation: TwinOrientation::Random,
    boundary_warp: 0.05,
    mean_size_nm: 330.0,
    twin_end_fraction: 0.3,
    twin_gap_spread: 0.5,
    column_fit: true,
    column_width_nm: (110.0, 170.0),
};

/// 사전 설정의 시야 폭(nm). 영상 폭이 1536화소이면 화소 크기가 4 nm가 된다.
pub const PRESET_FOV_NM: f64 = 6144.0;
/// 사전 설정에서 접합 쌍에 주는 목표 BIF.
pub const PRESET_TARGET_BIF: f64 = 0.3;
/// 사전 설정에서 접합선 양쪽에 넣는 절연막 층의 두께(nm).
pub const PRESET_LAYER_NM: f64 = 60.0;
/// 사전 설정의 잡음 기준 밝기(DN): 이 밝기에서 잡음 시그마가 표 값이다.
pub const PRESET_NOISE_REF_DN: f64 = 110.0;
/// 사전 설정의 잡음 세기 지수(잡음 시그마가 밝기의 이 제곱에 비례한다).
pub const PRESET_NOISE_EXPONENT: f64 = 0.9;

impl Preset {
    /// 이 사전 설정의 값 묶음.
    pub fn values(self) -> &'static PresetValues {
        match self {
            Preset::Clean => &PRESET_CLEAN,
            Preset::Normal => &PRESET_NORMAL,
            Preset::Degraded => &PRESET_DEGRADED,
        }
    }

    /// 세 사전 설정을 정해진 순서로 돌려준다.
    pub fn all() -> [Preset; 3] {
        [Preset::Clean, Preset::Normal, Preset::Degraded]
    }

    /// 파일 이름 등에 쓰는 짧은 영문 이름.
    pub fn name(self) -> &'static str {
        match self {
            Preset::Clean => "clean",
            Preset::Normal => "normal",
            Preset::Degraded => "degraded",
        }
    }
}

impl Look {
    /// 이 모습의 값 묶음.
    pub fn values(self) -> &'static LookValues {
        match self {
            Look::Equiaxed => &LOOK_EQUIAXED,
            Look::Nanotwin => &LOOK_NANOTWIN,
            Look::Columnar => &LOOK_COLUMNAR,
        }
    }

    /// 세 모습을 정해진 순서로 돌려준다.
    pub fn all() -> [Look; 3] {
        [Look::Equiaxed, Look::Nanotwin, Look::Columnar]
    }

    /// 파일 이름 등에 쓰는 짧은 영문 이름.
    pub fn name(self) -> &'static str {
        match self {
            Look::Equiaxed => "equiaxed",
            Look::Nanotwin => "nanotwin",
            Look::Columnar => "columnar",
        }
    }
}

/// 영상 폭 1536화소 기준 개수를 영상 폭에 맞춘다(0은 0, 그 밖에는 1 이상).
fn per_width(count_per_1536: u32, width: usize, max: f64) -> u32 {
    if count_per_1536 == 0 {
        return 0;
    }
    let scaled = (count_per_1536 as f64 * width as f64 / 1536.0).round();
    scaled.clamp(1.0, max) as u32
}

/// 씨앗으로 pad 치수 하나를 뽑는다.
fn draw_dims(rng: &mut Rng) -> PadDims {
    PadDims {
        width_nm: rng.range(2400.0, 3400.0),
        height_nm: rng.range(620.0, 980.0),
        sidewall_deg: rng.range(78.0, 90.0),
        stem: None,
    }
}

/// 실제 대상의 단면 모양(한 이미지에 구조물 하나). 사전 설정(`Preset`)·모습(`Look`)과 따로 고른다.
///
/// | 모양 | 배치 | CASE | 모양을 정하는 값(씨앗마다 흔듦) |
/// |---|---|---|---|
/// | 십자 접합(`CrossJoint`) | 접합 쌍 | CASE 1 | 위·아래 pad 접합면 폭 같음, 어긋남 0, 옆벽 84~90도, 위 pad는 위로·아래 pad는 아래로 stem(폭 비율 0.35~0.6, 높이 450~850 nm, 어긋남 ±4 %) |
/// | 직사각형(`RectPad`) | 단독 | CASE 2 | 옆벽 90도, stem 없음 |
/// | 사다리꼴(`TrapezoidPad`) | 단독 | CASE 2 | 옆벽 66~76도(윗변이 넓다), stem 없음 |
/// | T자(`TPad`) | 단독 | CASE 2 | 옆벽 86~90도, 아래로 stem(폭 비율 0.3~0.55, 높이 500~1000 nm, 어긋남 ±4 %) |
///
/// 나머지(pad 폭·높이, 층 간격, 열화, grain)는 사전 설정과 모습을 그대로 따른다.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Shape {
    /// CASE 1 십자(+)형 접합: 가운데 넓은 띠(위·아래 pad)와 그 위아래로 계단처럼 이어지는 좁은 stem.
    CrossJoint,
    /// CASE 2 직사각형 단독 pad.
    RectPad,
    /// CASE 2 사다리꼴 단독 pad(윗변이 넓고 옆벽이 기운다).
    TrapezoidPad,
    /// CASE 2 T자 단독 pad(넓은 윗부분 아래로 좁은 stem이 계단으로 이어진다).
    TPad,
}

impl Shape {
    /// 네 모양을 정해진 순서로 돌려준다.
    pub fn all() -> [Shape; 4] {
        [
            Shape::CrossJoint,
            Shape::RectPad,
            Shape::TrapezoidPad,
            Shape::TPad,
        ]
    }

    /// 파일 이름 등에 쓰는 짧은 영문 이름.
    pub fn name(self) -> &'static str {
        match self {
            Shape::CrossJoint => "cross",
            Shape::RectPad => "rect",
            Shape::TrapezoidPad => "trapezoid",
            Shape::TPad => "tpad",
        }
    }

    /// 이 모양의 배치.
    pub fn layout(self) -> Layout {
        match self {
            Shape::CrossJoint => Layout::Bonded,
            _ => Layout::Single,
        }
    }

    /// 이 모양의 측정 CASE.
    pub fn case(self) -> Case {
        match self {
            Shape::CrossJoint => Case::Case1,
            _ => Case::Case2,
        }
    }
}

/// 씨앗으로 stem 하나를 뽑는다.
fn draw_stem(rng: &mut Rng, width: (f64, f64), height: (f64, f64)) -> StemSpec {
    StemSpec {
        width_frac: rng.range(width.0, width.1),
        height_nm: rng.range(height.0, height.1),
        offset_frac: rng.range(-0.04, 0.04),
    }
}

/// 모양에 맞게 pad 치수를 바꾼다(화소 크기를 정하기 전에 부른다). 난수는 따로 뽑아 사전 설정의
/// 흔들기 순서를 건드리지 않는다.
fn apply_shape_dims(s: &mut SynthSpec, shape: Shape, seed: u64) {
    let mut r = Rng::fork(seed, stream::SHAPE_JITTER);
    match shape {
        Shape::CrossJoint => {
            s.lower.width_nm = s.upper.width_nm;
            s.upper.sidewall_deg = r.range(84.0, 90.0);
            s.lower.sidewall_deg = r.range(84.0, 90.0);
            s.upper.stem = Some(draw_stem(&mut r, (0.35, 0.6), (450.0, 850.0)));
            s.lower.stem = Some(draw_stem(&mut r, (0.35, 0.6), (450.0, 850.0)));
        }
        Shape::RectPad => {
            s.single.sidewall_deg = 90.0;
        }
        Shape::TrapezoidPad => {
            s.single.sidewall_deg = r.range(66.0, 76.0);
        }
        Shape::TPad => {
            s.single.sidewall_deg = r.range(86.0, 90.0);
            s.single.stem = Some(draw_stem(&mut r, (0.3, 0.55), (500.0, 1000.0)));
        }
    }
}

/// 사전 설정·모습·배치·CASE마다 다른, 0이 아닌 효과 난수 소금.
fn salt_of(preset: Preset, look: Look, layout: Layout, case: Case) -> u64 {
    let p = preset as u64;
    let l = look as u64;
    let a = match layout {
        Layout::Single => 0u64,
        Layout::Bonded => 1,
    };
    let c = match case {
        Case::Case1 => 0u64,
        Case::Case2 => 1,
    };
    mix64(0x5EED_0000 + p + 3 * l + 9 * a + 18 * c) | 1
}

impl SynthSpec {
    /// 사전 설정으로 `SynthSpec`을 만든다(모습은 등축 grain).
    ///
    /// 받는 것: 사전 설정, 배치(단독/접합 쌍), CASE, 난수 씨앗, 스캔 영역의 폭·높이(화소).
    /// 돌려주는 것: 시야 폭이 6144 nm가 되도록 화소 크기를 정한 설정. 1536x1024이면 4 nm/px,
    /// 3072x2048이면 2 nm/px이다. 영상이 납작해서 구조가 세로로 들어가지 않으면
    /// 구조 높이가 영상 높이의 72%에 들어오도록 화소 크기를 더 키운다.
    /// pad 치수·자리, 층 간격 같은 구조와 일부 생김새는 씨앗마다 흔든다(모듈 문서 참고).
    /// 폭이나 높이가 0이어도 panic하지 않으며, 그런 설정은 `generate`가 오류로 돌려준다.
    pub fn preset(
        preset: Preset,
        layout: Layout,
        case: Case,
        seed: u64,
        width: usize,
        height: usize,
    ) -> SynthSpec {
        SynthSpec::preset_with_look(preset, Look::Equiaxed, layout, case, seed, width, height)
    }

    /// 사전 설정과 모습으로 `SynthSpec`을 만든다. 나머지는 `preset`과 같다.
    pub fn preset_with_look(
        preset: Preset,
        look: Look,
        layout: Layout,
        case: Case,
        seed: u64,
        width: usize,
        height: usize,
    ) -> SynthSpec {
        preset_impl(preset, look, layout, case, None, seed, width, height)
    }

    /// 모양(`Shape`)·사전 설정·모습으로 `SynthSpec`을 만든다. 배치와 CASE는 모양이 정한다
    /// (십자 접합은 접합 쌍 CASE 1, 나머지는 단독 pad CASE 2). 나머지는 `preset`과 같다.
    /// 화소 크기와 위아래 층 자리는 stem까지 넣은 전체 높이로 정한다.
    pub fn preset_shape(
        shape: Shape,
        preset: Preset,
        look: Look,
        seed: u64,
        width: usize,
        height: usize,
    ) -> SynthSpec {
        preset_impl(
            preset,
            look,
            shape.layout(),
            shape.case(),
            Some(shape),
            seed,
            width,
            height,
        )
    }

    /// CASE 1 십자(+)형 접합(`Shape::CrossJoint`).
    pub fn cross_joint(
        preset: Preset,
        look: Look,
        seed: u64,
        width: usize,
        height: usize,
    ) -> SynthSpec {
        SynthSpec::preset_shape(Shape::CrossJoint, preset, look, seed, width, height)
    }

    /// CASE 2 직사각형 단독 pad(`Shape::RectPad`).
    pub fn rect_pad(
        preset: Preset,
        look: Look,
        seed: u64,
        width: usize,
        height: usize,
    ) -> SynthSpec {
        SynthSpec::preset_shape(Shape::RectPad, preset, look, seed, width, height)
    }

    /// CASE 2 사다리꼴 단독 pad(`Shape::TrapezoidPad`).
    pub fn trapezoid_pad(
        preset: Preset,
        look: Look,
        seed: u64,
        width: usize,
        height: usize,
    ) -> SynthSpec {
        SynthSpec::preset_shape(Shape::TrapezoidPad, preset, look, seed, width, height)
    }

    /// CASE 2 T자 단독 pad(`Shape::TPad`).
    pub fn t_pad(preset: Preset, look: Look, seed: u64, width: usize, height: usize) -> SynthSpec {
        SynthSpec::preset_shape(Shape::TPad, preset, look, seed, width, height)
    }
}

/// 사전 설정의 본체. `shape`가 `None`이면 모양을 바꾸지 않는다(이전 판과 같은 설정).
#[allow(clippy::too_many_arguments)]
fn preset_impl(
    preset: Preset,
    look: Look,
    layout: Layout,
    case: Case,
    shape: Option<Shape>,
    seed: u64,
    width: usize,
    height: usize,
) -> SynthSpec {
    let v = preset.values();
    let lv = look.values();
    let mut s = SynthSpec {
        seed,
        width,
        height,
        case,
        layout,
        ..SynthSpec::default()
    };
    s.effects_salt = salt_of(preset, look, layout, case);
    if let Some(sh) = shape {
        s.effects_salt = mix64(s.effects_salt ^ (0x5A4E_0000 + sh as u64)) | 1;
    }

    // 씨앗마다 흔드는 값. 배치·모습과 상관없이 늘 같은 순서로 뽑는다.
    let mut jr = Rng::fork(seed, stream::PRESET_JITTER);
    s.upper = draw_dims(&mut jr);
    s.lower = draw_dims(&mut jr);
    s.single = draw_dims(&mut jr);
    let mis_scale = jr.range(0.3, 1.5);
    let mis_sign = if jr.chance(0.5) { 1.0 } else { -1.0 };
    let mis_extra = jr.range(-30.0, 30.0);
    let cx = 0.5 + jr.range(-0.06, 0.06);
    let cy = jr.range(-0.04, 0.04);
    let gap_up = jr.range(0.0, 300.0);
    let gap_low = jr.range(200.0, 600.0);
    let up_edge = -jr.range(0.0, 25.0);
    let low_edge = jr.range(5.0, 30.0);
    let pt_dark = jr.range(10.0, 35.0);
    let cu_line_scale = if jr.chance(0.15) {
        0.0
    } else {
        jr.range(0.0, 1.0)
    };
    let blur_scale = jr.range(0.75, 1.35);
    let seam_dark = jr.chance(0.35);
    let seam_scale = jr.range(0.7, 1.3);
    let distractor_scale = jr.range(0.6, 1.4);
    let column_w = jr.range(lv.column_width_nm.0, lv.column_width_nm.1);
    if let Some(sh) = shape {
        apply_shape_dims(&mut s, sh, seed);
    }

    // 화소 크기: 시야 폭을 지키되 구조가 세로로 들어가게 한다(stem까지 넣은 높이).
    let ky = case.height_factor();
    let stack_nm = match layout {
        Layout::Bonded => s.upper.total_height_nm() + s.lower.total_height_nm(),
        Layout::Single => 1.4 * s.single.total_height_nm(),
    };
    let mut px = 4.0;
    if width > 0 && height > 0 {
        px = PRESET_FOV_NM / width as f64;
        let need = stack_nm * ky / (0.72 * height as f64);
        if need > px {
            px = need;
        }
    }
    s.px_nm = px;
    s.center_frac = match layout {
        Layout::Single => (cx, 0.56 + cy),
        Layout::Bonded => (cx, 0.5 + cy),
    };

    // 이온 이미지다운 밝기 구성.
    s.dielectric.brightness = 25.0;
    s.tone.range = (32.0, 205.0);
    s.tone.mid_weight = 1.0;
    s.tone.mid_peak = 0.4;
    s.barrier.look = BarrierLook::Unresolved;
    s.protective.brightness = 115.0;
    s.protective.texture_dn = 3.0;
    s.protective.above_brightness = 20.0;
    s.protective.bottom_dark_dn = pt_dark;
    s.protective.bottom_dark_nm = 150.0;
    s.edges.face_line = true;
    s.edges.face_line_thickness_nm = 2.5 * px;
    s.edges.face_line_brightness = 8.0;
    s.exposure.gain_jitter = v.gain_jitter;
    s.exposure.offset_jitter_dn = v.offset_jitter_dn;

    // 열화.
    let q = &mut s.degrade;
    q.blur_sigma_px = v.blur_sigma_px * blur_scale;
    q.blur_vary = v.blur_vary;
    q.noise_sigma_dn = v.noise_sigma_dn;
    q.noise_signal_ratio = v.noise_signal_ratio;
    q.noise_level_ref_dn = PRESET_NOISE_REF_DN;
    q.noise_level_exponent = PRESET_NOISE_EXPONENT;
    q.noise_floor_dn = v.noise_floor_dn;
    q.noise_corr_fraction = v.noise_corr_fraction;
    q.noise_corr_sigma_px = v.noise_corr_sigma_px;
    q.noise_corr_aspect = v.noise_corr_aspect;
    q.line_noise_dn = v.line_noise_dn;
    q.curtain_strength_dn = v.curtain_strength_dn;
    q.curtain_count = per_width(v.curtain_count_per_1536, width, 1000.0);
    q.thin_curtain_strength_dn = v.thin_curtain_strength_dn;
    q.thin_curtain_count = per_width(v.thin_curtain_count_per_1536, width, 5000.0);
    q.thin_curtain_min_strength_frac = 0.25;
    q.thin_curtain_anchor_fraction = v.thin_curtain_anchor_fraction;
    q.thin_curtain_ref_dn = PRESET_NOISE_REF_DN;
    q.gradient_x_dn = v.gradient_x_dn;
    q.gradient_y_dn = v.gradient_y_dn;
    s.tone.min_neighbor_diff_dn = v.min_neighbor_diff_dn;
    s.tone.invisible_fraction = v.invisible_fraction;
    s.tone.weak_fraction = v.weak_fraction;
    s.tone.mottle_dn = v.mottle_dn;
    s.tone.blotch_dn = v.blotch_dn;
    s.tone.blotch_scale = 0.35;
    s.tone.tilt_dn = v.tilt_dn;
    s.pores.density_per_um2 = v.pore_density_per_um2;
    s.pores.irregularity = 0.25;
    s.pores.rim_crescent = 0.7;
    s.pores.boundary_bias = 0.75;
    s.pores.after_blur = true;
    s.edges.transition_sigma_px = v.transition_sigma_px;

    // 모습.
    let g = &mut s.grain;
    g.twin_fraction = if lv.twin_fraction < 0.0 {
        v.twin_fraction
    } else {
        lv.twin_fraction
    };
    g.twin_bands = lv.twin_bands;
    g.twin_width_nm = lv.twin_width_nm;
    g.twin_orientation = lv.twin_orientation;
    g.boundary_warp = lv.boundary_warp;
    g.twin_end_fraction = lv.twin_end_fraction;
    g.twin_gap_spread = lv.twin_gap_spread;
    if lv.column_fit {
        let low_h = match layout {
            Layout::Bonded => s.upper.height_nm.min(s.lower.height_nm),
            Layout::Single => s.single.height_nm,
        };
        let col_h = 0.95 * low_h;
        g.aspect = (col_h / column_w).clamp(1.0, 8.0);
        g.mean_size_nm = (col_h * column_w).sqrt();
    } else {
        g.aspect = lv.aspect;
        g.mean_size_nm = lv.mean_size_nm;
    }

    // 절연막 접합선은 밝은 선 또는 어두운 선이고 두께는 화소로 2픽셀쯤이다.
    let seam_look = if seam_dark {
        BondLineLook::Dark
    } else {
        BondLineLook::Bright
    };
    s.dielectric.bond_line =
        BondLineSpec::with_look(seam_look, 2.0 * px, v.bond_line_delta_dn * seam_scale);

    let bar = s.barrier.thickness_nm;
    match layout {
        Layout::Bonded => {
            s.misalign_nm = if shape == Some(Shape::CrossJoint) {
                // 십자 접합은 접합선 높이에서 옆벽이 계단 없이 이어진다.
                0.0
            } else {
                mis_sign * v.misalign_nm * mis_scale + mis_extra
            };
            s.bridge.target_bif = PRESET_TARGET_BIF;
            s.bridge.polygon_fraction = 0.7;
            s.bond.wave_amplitude_px = v.wave_amplitude_px;
            s.bond.step_void = v.step_void;
            s.bond.cu_line_dn = v.cu_line_dn * cu_line_scale;
            s.bond.cu_line_thickness_nm = 1.5 * px;
            // 위쪽 웨이퍼(고른 회색, 아래 가장자리가 조금 어둡다)와 아래쪽 기판(밝은 회색, 위 테가 밝다).
            s.strata.push(Stratum {
                top_nm: -(s.upper.total_height_nm() + bar + gap_up) - 1.0e6,
                thickness_nm: 1.0e6,
                brightness: 95.0,
                edge_dn: up_edge,
                edge_nm: 120.0,
            });
            s.strata.push(Stratum {
                top_nm: s.lower.total_height_nm() + bar + gap_low,
                thickness_nm: 1.0e6,
                brightness: 155.0,
                edge_dn: low_edge,
                edge_nm: 80.0,
            });
        }
        Layout::Single => {
            s.bridge.target_bif = 0.0;
            s.strata.push(Stratum {
                top_nm: s.single.total_height_nm() + bar + gap_low,
                thickness_nm: 1.0e6,
                brightness: 155.0,
                edge_dn: low_edge,
                edge_nm: 80.0,
            });
        }
    }

    let base = s.dielectric.brightness;
    if v.layer_delta_dn != 0.0 {
        let brightness = (base + v.layer_delta_dn).clamp(0.0, 255.0);
        if layout == Layout::Bonded {
            s.dielectric.layers.push(DielectricLayer {
                top_nm: -PRESET_LAYER_NM,
                thickness_nm: PRESET_LAYER_NM,
                brightness,
            });
        }
        s.dielectric.layers.push(DielectricLayer {
            top_nm: 0.0,
            thickness_nm: PRESET_LAYER_NM,
            brightness,
        });
    }
    if v.distractor_lines {
        // pad 윗면·아랫면(접합면 반대쪽 면) 높이를 지나는 가는 밝은 선. 절연막 전체에 걸친다.
        let thickness_nm = 2.0 * px;
        let delta_dn = v.distractor_delta_dn * distractor_scale;
        let below = match layout {
            Layout::Bonded => s.lower.height_nm,
            Layout::Single => s.single.height_nm,
        };
        s.dielectric.extra_lines.push(DielectricLine {
            y_nm: below,
            thickness_nm,
            delta_dn,
        });
        if layout == Layout::Bonded {
            s.dielectric.extra_lines.push(DielectricLine {
                y_nm: -s.upper.height_nm,
                thickness_nm,
                delta_dn,
            });
        }
    }
    s
}

impl SynthSpec {
    /// 절연막이 중간 회색인 변형으로 바꾼다(전자빔 이미지나 다른 검출기 설정을 흉내 낸다).
    /// 절연막 105 DN, 절연막 층은 그 위로 같은 차이, barrier는 어두운 선(pad 둘레가 어둡게 보인다).
    pub fn use_mid_gray_dielectric(&mut self) {
        let old = self.dielectric.brightness;
        let new = 105.0;
        self.dielectric.brightness = new;
        for layer in self.dielectric.layers.iter_mut() {
            layer.brightness = (layer.brightness - old + new).clamp(0.0, 255.0);
        }
        self.barrier.look = BarrierLook::Dark;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn presets_are_valid_for_common_sizes() {
        for seed in 0..12u64 {
            for preset in Preset::all() {
                for look in Look::all() {
                    for layout in [Layout::Single, Layout::Bonded] {
                        for case in [Case::Case1, Case::Case2] {
                            for (w, h) in [(1536, 1024), (3072, 2048), (320, 200), (640, 200)] {
                                let s = SynthSpec::preset_with_look(
                                    preset, look, layout, case, seed, w, h,
                                );
                                assert_eq!(
                                    s.validate(),
                                    Ok(()),
                                    "{preset:?} {look:?} {layout:?} {case:?} {w}x{h} 씨앗 {seed}"
                                );
                            }
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn default_size_gives_4nm_pixels() {
        for seed in 0..20 {
            let s = SynthSpec::preset(Preset::Clean, Layout::Bonded, Case::Case1, seed, 1536, 1024);
            assert_eq!(s.px_nm, 4.0);
            let s = SynthSpec::preset(Preset::Clean, Layout::Bonded, Case::Case1, seed, 3072, 2048);
            assert_eq!(s.px_nm, 2.0);
        }
    }

    #[test]
    fn preset_table_matches_constants() {
        assert_eq!(Preset::Clean.values().noise_sigma_dn, 2.0);
        assert_eq!(Preset::Normal.values().min_neighbor_diff_dn, 12.0);
        assert_eq!(Preset::Degraded.values().thin_curtain_strength_dn, 65.0);
        let s = SynthSpec::preset(Preset::Degraded, Layout::Bonded, Case::Case2, 9, 1536, 1024);
        assert_eq!(s.degrade.curtain_count, 8);
        assert_eq!(s.degrade.thin_curtain_count, 320);
        assert_eq!(s.degrade.noise_corr_fraction, 0.85);
        assert_eq!(s.degrade.noise_level_ref_dn, PRESET_NOISE_REF_DN);
        assert_eq!(s.dielectric.layers.len(), 2);
        assert_eq!(s.dielectric.extra_lines.len(), 2);
        assert_eq!(s.strata.len(), 2);
        assert_eq!(s.grain.twin_fraction, 0.30);
        assert_eq!(s.dielectric.brightness, 25.0);
        assert_eq!(s.barrier.look, BarrierLook::Unresolved);
        assert_eq!(s.tone.weak_fraction, 0.30);
        // 폭이 두 배면 커튼 수도 두 배다.
        let s = SynthSpec::preset(Preset::Normal, Layout::Single, Case::Case1, 9, 3072, 2048);
        assert_eq!(s.degrade.thin_curtain_count, 440);
        assert_eq!(s.degrade.curtain_count, 0);
        assert_eq!(s.strata.len(), 1);
        assert_eq!(s.bond.wave_amplitude_px, 0.0);
        let b = SynthSpec::preset(Preset::Normal, Layout::Bonded, Case::Case1, 9, 3072, 2048);
        assert_eq!(b.bond.wave_amplitude_px, 1.0);
        assert!(b.bond.cu_line_dn <= 0.0 && b.bond.cu_line_dn >= -40.0);
        // 깨끗한 이미지에는 커튼·pore가 없다.
        let c = SynthSpec::preset(Preset::Clean, Layout::Bonded, Case::Case1, 9, 1536, 1024);
        assert_eq!(c.tone.blotch_dn, 1.5);
        assert_eq!(c.degrade.thin_curtain_count, 0);
        assert_eq!(c.pores.density_per_um2, 0.0);
    }

    #[test]
    fn structure_changes_with_the_seed_within_bounds() {
        let mut widths = Vec::new();
        let mut angles = Vec::new();
        let mut signs = (0, 0);
        for seed in 0..40u64 {
            let s = SynthSpec::preset(
                Preset::Normal,
                Layout::Bonded,
                Case::Case1,
                seed,
                1536,
                1024,
            );
            for d in [s.upper, s.lower] {
                assert!((2400.0..=3400.0).contains(&d.width_nm));
                assert!((620.0..=980.0).contains(&d.height_nm));
                assert!((78.0..=90.0).contains(&d.sidewall_deg));
                widths.push(d.width_nm);
                angles.push(d.sidewall_deg);
            }
            if s.misalign_nm > 0.0 {
                signs.0 += 1;
            } else {
                signs.1 += 1;
            }
            assert!(s.misalign_nm.abs() <= 1.5 * 80.0 + 30.0);
            assert!((s.center_frac.0 - 0.5).abs() <= 0.06);
            assert!(s.bond.cu_line_dn <= 0.0 && s.bond.cu_line_dn >= -40.0);
        }
        let spread = |v: &[f64]| {
            v.iter().cloned().fold(f64::MIN, f64::max) - v.iter().cloned().fold(f64::MAX, f64::min)
        };
        assert!(spread(&widths) > 600.0, "폭이 거의 같다");
        assert!(spread(&angles) > 8.0, "옆벽 각이 거의 같다");
        assert!(signs.0 > 5 && signs.1 > 5, "어긋남 방향 {signs:?}");
    }

    #[test]
    fn effect_salt_differs_between_presets_but_structure_does_not() {
        let mut salts = Vec::new();
        for preset in Preset::all() {
            for look in Look::all() {
                for layout in [Layout::Single, Layout::Bonded] {
                    for case in [Case::Case1, Case::Case2] {
                        let s =
                            SynthSpec::preset_with_look(preset, look, layout, case, 5, 800, 600);
                        assert_ne!(s.effects_salt, 0);
                        salts.push(s.effects_salt);
                    }
                }
            }
        }
        let n = salts.len();
        salts.sort_unstable();
        salts.dedup();
        assert_eq!(salts.len(), n, "소금이 겹친다");
        // 같은 씨앗이면 사전 설정이 달라도 구조 치수는 같다(열화만 비교할 수 있다).
        let a = SynthSpec::preset(Preset::Clean, Layout::Bonded, Case::Case1, 5, 800, 600);
        let b = SynthSpec::preset(Preset::Degraded, Layout::Bonded, Case::Case1, 5, 800, 600);
        assert_eq!((a.upper, a.lower), (b.upper, b.lower));
    }

    #[test]
    fn looks_change_only_the_grains() {
        let a = SynthSpec::preset_with_look(
            Preset::Normal,
            Look::Equiaxed,
            Layout::Bonded,
            Case::Case1,
            4,
            800,
            600,
        );
        let b = SynthSpec::preset_with_look(
            Preset::Normal,
            Look::Nanotwin,
            Layout::Bonded,
            Case::Case1,
            4,
            800,
            600,
        );
        assert_eq!(a.degrade, b.degrade);
        assert_eq!(a.tone, b.tone);
        assert_eq!(
            (a.upper, a.lower, a.misalign_nm),
            (b.upper, b.lower, b.misalign_nm)
        );
        assert_ne!(a.grain, b.grain);
        assert_eq!(b.grain.twin_fraction, 0.85);
        assert_eq!(
            b.grain.twin_orientation,
            TwinOrientation::NearHorizontal { spread_deg: 8.0 }
        );
        assert_eq!(
            a,
            SynthSpec::preset(Preset::Normal, Layout::Bonded, Case::Case1, 4, 800, 600)
        );
        // 기둥형은 grain 높이가 가장 낮은 pad 높이에 가깝다.
        let c = SynthSpec::preset_with_look(
            Preset::Normal,
            Look::Columnar,
            Layout::Bonded,
            Case::Case1,
            4,
            800,
            600,
        );
        let col_h = c.grain.mean_size_nm * c.grain.aspect.sqrt();
        let low_h = c.upper.height_nm.min(c.lower.height_nm);
        assert!(
            (col_h - 0.95 * low_h).abs() < 1e-6 * low_h,
            "{col_h} vs {low_h}"
        );
        let mut m = a.clone();
        m.use_mid_gray_dielectric();
        assert_eq!(m.dielectric.brightness, 105.0);
        assert_eq!(m.validate(), Ok(()));
    }

    #[test]
    fn zero_size_does_not_panic() {
        let s = SynthSpec::preset(Preset::Normal, Layout::Single, Case::Case1, 1, 0, 0);
        assert!(s.validate().is_err());
    }
}
