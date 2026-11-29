//! 흐름 함수: Canny 경계 지도에서 grain 번호 지도를 만든다.
//!
//! 계획서 "경계 찾는 순서"의 4(영역 나누기)와 5(정리)에 해당한다. 순서는 [`segment_grains`]에 적었다.

use crate::common::{Connectivity, SegmentError, check_image, check_same};
use crate::components::label_components;
use crate::edt::{edt_squared, sqrt_distance};
use crate::fill::fill_unlabeled_by_intensity;
use crate::morph::{dilate, erode};
use crate::order::{HeightOrder, Pad};
use crate::rag::{EdgeStat, RegionStat, build_rag};
use crate::seeds::{check_depth, seeds_core};
use crate::watershed::watershed_core;
use pg_img::{Gray8, Image, Labels, Mask};
use std::cmp::Reverse;
use std::collections::{BTreeMap, BinaryHeap};

/// 쌍정 띠로 보려면 길이가 폭의 몇 배 이상이어야 하는지.
///
/// 길이와 폭은 [`RegionStat::equivalent_rect`](넓이와 2차 모멘트가 같은 직사각형)로 잰다.
/// 2.5배보다 짧으면 둥근 조각(잡음이 만든 조각이나 아주 작은 grain)과 모양으로 구별하기 어렵다.
pub const TWIN_MIN_ASPECT: f64 = 2.5;

/// 쌍정 띠 판정에서 둘째로 긴 이웃을 "긴 변의 이웃"으로 치는 최소 몫(그 영역의 공유 경계 전체에 대한 비율).
///
/// 길이가 폭의 2.5배 이상인 띠가 양옆으로 서로 다른 두 영역과 맞닿으면 긴 변 하나가 전체 경계의
/// 약 36% 이상을 차지하고, 띠 끝(짧은 변)에 닿은 영역은 약 14% 이하를 차지한다. 그 사이인 20%를 문턱으로 삼았다.
pub const TWIN_SIDE_MIN_SHARE: f64 = 0.2;

/// 영역 나누기 설정.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SegmentParams {
    /// 경계 틈 메우기 반지름(화소). 0~3, 기본 1. Canny 경계를 이만큼 팽창해 짧은 틈을 막는다.
    /// 팽창한 경계는 양쪽으로 이만큼 두꺼워지므로, 두 경계선 사이가 `2 x edge_dilate` 화소 이하인
    /// 얇은 띠는 속이 남지 않는다. 그런 띠는 경계 화소로 빈틈없이 둘러싸여 있을 때만 따로 영역으로 남고
    /// ([`segment_grains`] 3-1단계), 경계에 틈이 있으면 틈 쪽 이웃 영역에 흡수된다.
    pub edge_dilate: u32,
    /// 씨앗 깊이(화소). 기본 1.5. 거리 지도의 봉우리 가운데 깊이가 이 값 이상인 것만 씨앗이 된다.
    /// 키우면 잘록한 목에서 덜 나뉜다.
    pub seed_h: f32,
    /// 최소 grain 넓이(화소). 기본 20. 이보다 작은 영역은 이웃에 합친다. 0이나 1이면 합치지 않는다.
    pub min_area_px: u32,
    /// 약한 경계 합치기. 기본 켬. 작은 영역 정리는 최소 넓이 설정을 따른다.
    pub merge_weak: bool,
    /// 약한 경계로 보는 밝기 차 문턱(DN). 기본 8.0. 경계 근처 밝기 차가 이보다 작아야 합친다.
    pub weak_contrast: f32,
    /// 약한 경계로 보는 받침 비율 문턱. 기본 0.35. 경계 받침 비율(0~1)이 이보다 작아야 합친다.
    /// 0이면 받침 조건을 만족하는 쌍이 없어 아무것도 합치지 않고, 1보다 크면 받침과 상관없이 밝기 차만으로 합친다.
    pub weak_support: f32,
    /// 쌍정 띠 남기기. 기본 켬. 작은 영역이라도 얇은 띠 모양이고 양쪽과 밝기 차가 크면 합치지 않는다.
    pub keep_twin_bands: bool,
    /// 쌍정 띠로 보는 최소 밝기 차(DN). 기본 12.0.
    pub twin_min_contrast: f32,
    /// 쌍정 띠로 남길 수 있는 최소 넓이(화소). 기본 6. 이보다 작은 영역은 띠 모양이어도 합친다.
    pub tiny_area_px: u32,
    /// 영역 가장자리 여백(화소). 0~16, 기본 3. 분석 영역 바깥(영상 테두리는 빼고)에서 이 거리 안에 있는 Canny 경계는
    /// 쓰지 않는다. pad 윤곽을 따라 Cu와 절연막·barrier 사이의 밝기 변화가 몇 화소에 걸쳐 영역 안으로 들어오는데,
    /// 그 변화가 윤곽과 나란한 경계로 잡혀 가장자리에 가느다란 가짜 영역이 생기는 것을 막는다.
    /// 옆벽에서 끝나는 진짜 grain 경계는 마지막 몇 화소만 받침이 없어질 뿐 watershed가 이어 준다.
    pub edge_margin: u32,
    /// 밝기 차가 없다고 보는 문턱(DN). 기본 2.0. 경계 양쪽의 밝기 차([`crate::EdgeStat::step`])가 이보다 작으면
    /// Canny 경계가 받치고 있어도 합친다. 가는 선(커튼 줄무늬, 구멍의 테, 접합면의 어두운 선) 하나가 한 grain을
    /// 가른 경계는 선이 뚜렷해도 양쪽 밝기가 같으므로 여기서 합쳐진다. 0이면 이 규칙을 쓰지 않는다.
    pub flat_contrast: f32,
    /// 구불구불한 경계에 쓰는 "밝기 차 없음" 문턱의 배수. 기본 2.5. 1이면 따로 두지 않는다. 경계의 구불구불함
    /// ([`crate::EdgeStat::tortuosity`])이 [`ROUGH_TORTUOSITY`] 이상이면 `flat_contrast`에 이 값을 곱한 문턱을 쓴다.
    pub rough_factor: f32,
    /// 최소 넓이의 상대 기준(0~1). 기본 0(쓰지 않음). 0보다 크면 6단계의 최소 넓이를
    /// `max(min_area_px, min_area_rel x 대표 넓이)`로 쓴다. 대표 넓이는 5단계 뒤 영역 넓이의 넓이 가중 가운데값
    /// (분석 영역의 절반이 이보다 큰 영역에 든다)이다. 화소 크기나 배율이 달라 grain이 화소로 크게 찍힌 이미지에서도
    /// "대표 grain에 견주어 아주 작은 조각"을 같은 기준으로 정리하려는 것이다.
    pub min_area_rel: f32,
    /// 대비 배수. 기본 1. DN으로 적은 세 문턱(`weak_contrast`, `flat_contrast`, `twin_min_contrast`)에 이 값을
    /// 곱해 쓴다. grain 밝기가 좁은 범위에 몰린(대비가 낮은) 영상에서는 같은 grain 경계의 밝기 차도 그만큼
    /// 작으므로, 호출자가 영상의 밝기 퍼짐을 재어 `퍼짐 / 기준 퍼짐`을 준다(`pg_pipeline`의 대비 맞춤).
    /// 그러면 세 문턱은 "기준 퍼짐의 영상에서의 DN"이라는 같은 뜻을 갖는다. 0보다 큰 유한한 값이어야 한다.
    pub contrast_scale: f32,
    /// 흐린 조각으로 볼 넓이의 배수. 기본 1(쓰지 않음). 1보다 크고 `faint_contrast`가 0보다 크면 6단계에서 넓이가
    /// `최소 넓이 x 이 값`보다 작은 영역도 살피되, 가장 비슷한 이웃과의 밝기 차가 `faint_contrast`보다 작을 때만 합친다.
    /// 잡음이 만든 조각은 작고 이웃과 밝기가 비슷하고, 진짜 작은 grain과 쌍정은 작아도 이웃과 밝기 차가 크다.
    /// 넓이만으로 정리하면 둘을 가르지 못하므로(최소 넓이를 올리면 진짜 작은 grain이 함께 사라진다)
    /// "작고 흐린" 것만 더 넓은 범위에서 정리한다. 1 이상의 유한한 값이어야 한다.
    pub faint_area_factor: f32,
    /// 흐린 조각으로 보는 밝기 차 문턱(DN). 기본 0(쓰지 않음). 호출자가 영상에서 잰 잡음 σ를 준다
    /// (`pg_pipeline`): 작은 영역의 평균 밝기가 이웃과 잡음 σ만큼도 다르지 않으면 그 차이를 믿을 수 없다.
    /// 대비 배수는 곱하지 않는다(이미 영상에서 잰 값이다). 0 이상의 유한한 값이어야 한다.
    pub faint_contrast: f32,
}

impl Default for SegmentParams {
    fn default() -> Self {
        SegmentParams {
            edge_dilate: 1,
            seed_h: 1.5,
            min_area_px: 20,
            merge_weak: true,
            weak_contrast: 8.0,
            weak_support: 0.35,
            keep_twin_bands: true,
            twin_min_contrast: 12.0,
            tiny_area_px: 6,
            edge_margin: 3,
            flat_contrast: 2.0,
            rough_factor: 2.5,
            min_area_rel: 0.0,
            contrast_scale: 1.0,
            faint_area_factor: 1.0,
            faint_contrast: 0.0,
        }
    }
}

/// 구불구불한 경계로 보는 구불구불함의 하한([`crate::EdgeStat::tortuosity`]).
pub const ROUGH_TORTUOSITY: f64 = 1.4;

/// 받침이 없다고 보는 받침 비율. 경계 받침 비율이 이보다 작은 경계는 Canny 경계 없이 watershed가 잘록한 곳에
/// 그은 선이므로, 약한 경계 합치기가 켜져 있으면 밝기 차와 상관없이 합친다.
pub const NO_SUPPORT_RATIO: f64 = 0.1;

/// `edge_margin`의 상한(화소).
pub const MAX_EDGE_MARGIN: u32 = 16;

impl SegmentParams {
    /// 설정값이 허용 범위 안인지 검사한다.
    ///
    /// `edge_dilate`는 0~3, `edge_margin`은 0~16, `seed_h`·`weak_contrast`·`weak_support`·`twin_min_contrast`·
    /// `flat_contrast`·`rough_factor`·`min_area_rel`은 0 이상의 유한한 값, `contrast_scale`은 0보다 큰 유한한 값이어야 한다.
    pub fn validate(&self) -> Result<(), SegmentError> {
        if self.edge_dilate > 3 {
            return Err(SegmentError::BadParam {
                name: "edge_dilate",
                reason: "0~3 사이여야 합니다.",
            });
        }
        check_depth(self.seed_h)?;
        let non_negative = |v: f32, name: &'static str| -> Result<(), SegmentError> {
            if v.is_finite() && v >= 0.0 {
                Ok(())
            } else {
                Err(SegmentError::BadParam {
                    name,
                    reason: "0 이상의 유한한 값이어야 합니다.",
                })
            }
        };
        non_negative(self.weak_contrast, "weak_contrast")?;
        non_negative(self.weak_support, "weak_support")?;
        non_negative(self.twin_min_contrast, "twin_min_contrast")?;
        non_negative(self.flat_contrast, "flat_contrast")?;
        non_negative(self.rough_factor, "rough_factor")?;
        non_negative(self.min_area_rel, "min_area_rel")?;
        non_negative(self.faint_contrast, "faint_contrast")?;
        if !(self.contrast_scale.is_finite() && self.contrast_scale > 0.0) {
            return Err(SegmentError::BadParam {
                name: "contrast_scale",
                reason: "0보다 큰 유한한 값이어야 합니다.",
            });
        }
        if !(self.faint_area_factor.is_finite() && self.faint_area_factor >= 1.0) {
            return Err(SegmentError::BadParam {
                name: "faint_area_factor",
                reason: "1 이상의 유한한 값이어야 합니다.",
            });
        }
        if self.edge_margin > MAX_EDGE_MARGIN {
            return Err(SegmentError::BadParam {
                name: "edge_margin",
                reason: "0~16 사이여야 합니다.",
            });
        }
        Ok(())
    }
}

/// 단계별 통계.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct SegmentStats {
    /// 씨앗 수(= watershed가 나눈 영역 수).
    pub seeds: u32,
    /// 팽창한 경계에 속이 모두 덮였지만 경계 화소로 빈틈없이 둘러싸여 있어 따로 번호를 받은 조각 수
    /// (폭이 `2 x edge_dilate` 화소 이하인 닫힌 띠나 경계 사이의 작은 틈새). `edge_dilate`가 0이면 언제나 0이다.
    pub enclosed_pieces: u32,
    /// 어느 번호에도 닿지 않아 새 번호를 받은 조각 수(경계 화소로만 이루어진 외딴 조각).
    pub orphan_pieces: u32,
    /// 약한 경계라서 합친 횟수.
    pub merged_weak: u32,
    /// 넓이가 작아서 합친 횟수.
    pub merged_small: u32,
    /// 넓이가 작지만 쌍정 띠로 보고 남긴 영역 수(최종 지도 기준).
    pub kept_twin_bands: u32,
}

/// 최종 영역 하나의 요약.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct RegionSummary {
    /// 넓이(화소 수).
    pub area: u32,
    /// 밝기 합.
    pub sum: u64,
    /// 평균 밝기(`intensity` 기준, DN).
    pub mean: f64,
}

/// 영역 나누기 결과.
#[derive(Debug, Clone, PartialEq)]
pub struct SegmentOutput {
    /// 번호 지도. `region` 안의 모든 화소가 `1..=n_regions` 번호를 갖고 밖은 0이다.
    /// 번호는 래스터 순서로 처음 나오는 영역부터 매긴다.
    pub labels: Labels,
    /// 영역 수.
    pub n_regions: u32,
    /// 단계별 통계.
    pub stats: SegmentStats,
    /// 영역별 넓이와 평균 밝기. `regions[i]`가 번호 `i + 1`이다.
    pub regions: Vec<RegionSummary>,
}

/// Canny 경계 지도에서 grain 번호 지도를 만든다.
///
/// - `intensity`: 잡음 제거 뒤(대비 보정 전) 영상. 영역 사이 밝기 차를 볼 때 쓴다.
/// - `edges`: Canny 결과(0이 아닌 값은 모두 경계 화소로 본다).
/// - `region`: 분석 영역(pad). 0이 아닌 값은 모두 영역 안으로 본다.
/// - `params`: 설정.
///
/// 순서:
/// 0. 쓸 경계 고르기: 분석 영역 안의 Canny 경계 가운데, 영역 바깥에서 `edge_margin` 화소 안에 있는 것은 버린다.
///    영역 윤곽(pad 벽, 접합 쌍의 바깥선)은 밝기가 급히 바뀌는 곳이라 Canny가 윤곽을 따라 선을 긋고,
///    그 선과 윤곽 사이에 가늘고 긴 가짜 영역이 생기기 때문이다. 영상 테두리는 영역 바깥으로 치지 않는다.
/// 1. 경계 틈 메우기: `E' = (0단계의 경계)`를 `edge_dilate`만큼 팽창한다. grain 속은 `G = region AND NOT E'`다.
/// 2. 거리 변환: `G`의 각 화소에서 `G` 밖(영역 밖, 영상 밖, `E'`)까지의 유클리드 거리 `D`.
/// 3. 씨앗과 watershed: `D`의 봉우리 가운데 깊이가 `seed_h` 이상인 것을 씨앗으로 삼아([`crate::find_seeds`])
///    `D`가 큰 화소부터 `G`를 채운다([`crate::watershed()`]).
///    이웃 관계는 `edge_dilate`가 0이면 4연결, 1 이상이면 8연결이다. 팽창하지 않은 폭 1 화소짜리 대각선 경계는
///    8연결로는 새기 때문에 4연결을 쓰고, 팽창한 경계는 8연결로도 새지 않는 대신 폭 1 화소로 남은 대각선
///    방향의 얇은 띠가 조각나지 않게 8연결을 쓴다.
///
///    3-1. 닫힌 얇은 조각 살리기(`edge_dilate`가 1 이상일 때): 경계 화소는 아닌데 팽창한 경계에 덮인 화소 가운데,
///    grain 속 `G`와 4이웃으로 이어지지 않는 것들은 "Canny 경계로 빈틈없이 둘러싸였지만 팽창 때문에 속이 남지 않은
///    조각"이다(두 경계선 사이가 `2 x edge_dilate` 화소 이하인 닫힌 띠, 경계가 모인 곳의 작은 틈새). 이런 조각은
///    4연결 성분마다 새 번호를 준다. 팽창은 경계의 틈을 메우려는 것이지 이미 닫혀 있는 영역을 없애려는 것이 아니고,
///    경계를 반전한 마스크의 닫힌 성분마다 영역이 하나 이상 나온다는 논문 순서의 성질을 지키기 위해서다.
///    경계에 틈이 있어 이웃 grain 속과 이어진 얇은 띠는 여기에 해당하지 않고 그 grain에 흡수된다.
/// 4. 경계 채우기: `E'` 화소를 밝기가 더 닮은 이웃 번호로 채운다([`crate::fill_unlabeled_by_intensity`]: grain 안은
///    밝기가 고르다는 채널링 대비의 성질로 경계를 밝기 계단 자리에 놓는다. 걸음 수·작은 번호 규칙은 경계를 한쪽으로 민다).
///    어느 번호에도 닿지 않는 조각(경계 화소뿐인 외딴 조각)은 4연결 성분마다 새 번호를 준다.
/// 5. 약한 경계 합치기(`merge_weak`가 켜져 있을 때만): 맞닿은 영역 쌍 가운데 아래 어느 하나에 해당하는 쌍을
///    밝기 차가 작은 것부터 하나씩 합친다. 합칠 때마다 통계를 고쳐 다시 판단한다. 밝기 차가 같으면 받침 비율이
///    낮은 쌍, 그것도 같으면 번호가 작은 쌍이 먼저다.
///    - 받침 없음: 경계 받침 비율 < [`NO_SUPPORT_RATIO`]. watershed가 Canny 경계 없이 grain 속을 가로질러 만든
///      선이다. 밝기 차와 상관없이 합친다(Canny가 경계를 보지 못한 곳은 경계로 삼지 않는다).
///      `weak_support`가 0이면 이 조건과 다음 조건을 쓰지 않는다.
///    - 약한 경계: 경계 받침 비율 < `weak_support` 이고 밝기 차 < `weak_contrast`.
///    - 밝기 차 없음: 밝기 차 < `flat_contrast`. Canny 경계가 받치고 있어도 양쪽 밝기가 같으면 grain 경계가
///      아니라 커튼 줄, 구멍의 테, 접합면의 선이 grain을 가른 것으로 본다.
///    - 구불구불한 경계: `rough_factor`가 1보다 크고, 밝기 차 < `flat_contrast x rough_factor`이며, 경계의
///      구불구불함([`crate::EdgeStat::tortuosity`])이 [`ROUGH_TORTUOSITY`] 이상. 잡음이 만든 경계는 밝기가
///      우연히 높거나 낮은 덩어리의 가장자리를 따라 구불구불하게 돌고, grain 경계는 곧거나 완만하게 휜다.
///
///    DN으로 적은 문턱(`weak_contrast`, `flat_contrast`, 6단계의 `twin_min_contrast`)에는 `contrast_scale`을 곱해 쓴다
///    ([`SegmentParams::contrast_scale`]: 호출자가 영상의 잡음과 밝기 퍼짐에서 정한 단위. 기본 1).
///
///    쓰는 값:
///    - 경계 받침 비율: 공유 경계 화소 쌍 가운데 Canny 경계 화소(0단계의 경계, 팽창 전)에 닿은 쌍의 비율.
///      경계에 수직인 방향으로 `edge_dilate` 화소까지 봐 준다([`crate::build_rag`]).
///    - 밝기 차: 경계에서 조금 떨어진 띠(흐려진 경계 화소와 경계선 자체를 건너뛴 곳)의 양쪽 평균의 차
///      ([`crate::EdgeStat::step`]). 띠에 화소가 모자라면 경계 바로 옆 화소로 잰다([`crate::EdgeStat::contrast`]).
/// 6. 작은 영역 정리: 넓이가 최소 넓이보다 작은 영역을 넓이가 작은 것부터(같으면 번호가 작은 것부터)
///    살펴, 밝기 차가 가장 작은 이웃에 합친다(같으면 공유 경계가 긴 이웃, 그것도 같으면 번호가 작은 이웃).
///    합쳐서 생긴 영역이 여전히 작으면 다시 살핀다. 맞닿은 영역이 없는 외딴 영역은 그대로 둔다.
///    단, `keep_twin_bands`가 켜져 있고 아래를 모두 만족하면 쌍정 띠로 본다.
///    - 넓이가 `tiny_area_px` 이상이다.
///    - 얇은 띠 모양이다: 넓이와 2차 모멘트가 같은 직사각형의 길이가 폭의 [`TWIN_MIN_ASPECT`]배 이상이다
///      ([`crate::RegionStat::equivalent_rect`]. 띠의 방향과 상관없이 길이와 폭을 잴 수 있고, 통계가 정수 합이라
///      영역을 합칠 때 그대로 더해진다).
///    - 공유 경계가 가장 긴 이웃과의 경계 근처 밝기 차가 `twin_min_contrast` 이상이다. 둘째로 긴 이웃도
///      그 공유 경계가 이 영역의 공유 경계 전체의 [`TWIN_SIDE_MIN_SHARE`] 이상이면(띠의 다른 긴 변이면)
///      같은 조건을 만족해야 한다. 띠가 한 grain 속에서 끝나 양옆이 같은 영역일 때는 첫째 이웃만 본다.
///
///    쌍정 띠는 긴 변에 닿은 이웃에는 합치지 않으므로 양쪽 경계가 모두 grain 경계로 남는다
///    (계획서: 얇은 쌍정 띠는 양쪽 경계를 모두 남긴다. 쌍정 경계도 grain 경계로 센다).
///    다만 띠의 끝에 맞닿은 이웃 가운데 밝기 차가 `twin_min_contrast`보다 작은 것이 있으면 그 가운데 가장
///    비슷한 이웃에 합친다. 얇은 띠가 여러 조각으로 나뉘어 나왔을 때 조각끼리 다시 이어 붙이기 위한 규칙이고,
///    이렇게 합쳐도 양쪽 긴 경계는 그대로다. 그런 이웃이 없으면 띠를 그대로 남긴다.
///    최소 넓이는 `min_area_px`와 `min_area_rel x 대표 넓이` 가운데 큰 값이다([`SegmentParams::min_area_rel`]).
///    `faint_area_factor`가 1보다 크면 넓이가 `최소 넓이 x faint_area_factor`보다 작은 영역도 같은 순서로 살피되,
///    최소 넓이 이상인 영역은 합칠 이웃과의 밝기 차가 `faint_contrast`(호출자가 잰 잡음 σ)보다 작을 때만 합친다
///    ("작고 흐린 조각". [`SegmentParams::faint_area_factor`]).
///    이 단계는 `min_area_px`에 대해 단조롭다: 값을 키우면 영역 수가 늘지 않는다
///    (살피는 순서와 판단이 `min_area_px`와 무관하고, 값이 크면 같은 순서를 더 멀리 이어 갈 뿐이다).
/// 7. 번호 다시 매기기: 래스터 순서로 처음 나오는 영역부터 1, 2, …를 준다.
///
/// 0, 5, 6은 논문에 없는 단계다. `edge_margin = 0`, `merge_weak = false`, `min_area_px = 0`, `min_area_rel = 0`으로
/// 두면 1~4와 7만 돈다.
///
/// 같은 입력과 설정이면 언제나 같은 결과를 낸다(한 스레드로 돌고, 순서에 기대는 곳은 모두 고정했다).
///
/// 오류: 영상 크기가 0이거나 서로 다르거나 너무 클 때, 설정값이 범위를 벗어날 때.
pub fn segment_grains(
    intensity: &Gray8,
    edges: &Mask,
    region: &Mask,
    params: &SegmentParams,
) -> Result<SegmentOutput, SegmentError> {
    segment_grains_with_piece_recovery(intensity, edges, region, params, true, None)
}

/// 측정에 사용한 중간 버퍼가 살아 있는 동안 읽기만 하는 관찰자.
pub trait BasinObserver {
    fn distance(&mut self, squared: &Image<u32>, max_squared: u32);
    fn mark_seed(&mut self, x: usize, y: usize);
    fn watershed(&mut self, labels: &Labels);
}

/// 전체 ROI 분할과 같은 경로에서 중간 그림도 얻는다.
pub fn segment_grains_observed(
    intensity: &Gray8,
    edges: &Mask,
    region: &Mask,
    params: &SegmentParams,
    observer: &mut dyn BasinObserver,
) -> Result<SegmentOutput, SegmentError> {
    segment_grains_with_piece_recovery(intensity, edges, region, params, true, Some(observer))
}

/// 전체 ROI를 분할한다. 닫힌 조각 복원을 끄면 경계 띠의 빈 화소는 인접 Watershed 영역에 배정한다.
/// `observer`는 경계 띠를 채우기 전의 씨앗과 Watershed 영역을 받는다.
pub fn segment_grains_with_piece_recovery(
    intensity: &Gray8,
    edges: &Mask,
    region: &Mask,
    params: &SegmentParams,
    restore_enclosed_pieces: bool,
    observer: Option<&mut dyn BasinObserver>,
) -> Result<SegmentOutput, SegmentError> {
    segment_impl(intensity, edges, region, None, params, restore_enclosed_pieces, observer)
}

/// [`segment_grains`]와 같되, 분석 영역을 구역(`zones`)으로 나눠 구역 사이의 선을 "경계 후보"로 넣는다.
///
/// - `zones`: 화소마다 구역 번호(0~255). 분석 영역 안에서 값이 같은 화소끼리 한 구역이다.
///   접합 쌍에서는 접합선 위쪽을 한 구역, 아래쪽을 다른 구역으로 준다.
///
/// 1~4단계(틈 메우기, 거리 변환, 씨앗과 watershed, 경계 채우기)를 구역마다 따로 한다. 그래서 어떤 영역도
/// 구역 사이의 선을 넘지 않고, 그 선이 모든 곳에서 경계 후보가 된다. 그다음 5·6단계(약한 경계 합치기, 작은 영역
/// 정리)는 구역을 가리지 않고 전체에 한 번에 한다. 구역 사이의 선도 다른 경계와 똑같은 규칙으로 판정하므로,
/// 선 근처에 Canny 경계가 없거나(받침 없음) 양쪽 밝기 차가 없는 곳은 다시 합쳐지고(접합면을 넘은 grain),
/// Canny 경계가 받치고 밝기 차가 있는 곳은 경계로 남는다.
///
/// 이렇게 하는 이유: 접합면 지표(BIF)는 접합선 바로 위아래 화소의 번호가 같은지로 정해지므로, grain 경계가
/// 접합선에서 한 화소만 어긋나도 넘지 않은 grain이 넘은 것으로 세어진다. Canny 경계의 자리는 흐림과 잡음 때문에
/// 한 화소쯤 흔들리고, 경계 화소를 채울 때의 동률 규칙(작은 번호)은 한쪽으로 치우친다. 접합선을 경계 후보로
/// 넣으면 접합선에 놓인 경계는 정확히 접합선에 놓이고, 위아래 어느 쪽에도 치우치지 않는다.
/// 약한 경계 합치기를 끄면 구역 사이의 선이 모두 경계로 남으므로 접합면을 넘은 grain이 없는 것으로 나온다.
///
/// 오류: [`segment_grains`]의 오류에 더해, `zones`의 크기가 영상과 다를 때.
pub fn segment_grains_zoned(
    intensity: &Gray8,
    edges: &Mask,
    region: &Mask,
    zones: &Image<u8>,
    params: &SegmentParams,
) -> Result<SegmentOutput, SegmentError> {
    segment_impl(intensity, edges, region, Some(zones), params, true, None)
}

/// 1~4단계의 결과(구역 하나).
struct Basins {
    labels: Labels,
    n_labels: u32,
    seeds: u32,
    enclosed: u32,
    orphans: u32,
}

fn segment_impl(
    intensity: &Gray8,
    edges: &Mask,
    region: &Mask,
    zones: Option<&Image<u8>>,
    params: &SegmentParams,
    restore_enclosed_pieces: bool,
    observer: Option<&mut dyn BasinObserver>,
) -> Result<SegmentOutput, SegmentError> {
    params.validate()?;
    let n = check_image(intensity, "밝기 영상")?;
    check_same(intensity, edges, "경계 마스크")?;
    check_same(intensity, region, "분석 영역 마스크")?;
    if let Some(z) = zones {
        check_same(intensity, z, "구역 지도")?;
    }
    let (w, h) = (intensity.w, intensity.h);

    // 0. 쓸 경계: 영역 안이고 영역 가장자리 여백 밖인 Canny 경계.
    let core = if params.edge_margin == 0 {
        None
    } else {
        Some(erode(region, params.edge_margin)?)
    };
    let edge_in: Mask = Image {
        w,
        h,
        data: (0..n)
            .map(|i| {
                let inside = match &core {
                    Some(c) => c.data[i] != 0,
                    None => region.data[i] != 0,
                };
                u8::from(edges.data[i] != 0 && inside)
            })
            .collect(),
    };

    // 1~4. 구역마다 따로 나눈 뒤 번호를 이어 붙인다.
    let mut labels: Labels;
    let mut n_labels: u32;
    let mut stats = SegmentStats::default();
    match zones {
        None => {
            let b = basins_of(&edge_in, region, intensity, params, restore_enclosed_pieces, observer)?;
            stats.seeds = b.seeds;
            stats.enclosed_pieces = b.enclosed;
            stats.orphan_pieces = b.orphans;
            labels = b.labels;
            n_labels = b.n_labels;
        }
        Some(z) => {
            let mut present = [false; 256];
            for (&r, &v) in region.data.iter().zip(&z.data) {
                if r != 0 {
                    present[v as usize] = true;
                }
            }
            labels = Image {
                w,
                h,
                data: vec![0u32; n],
            };
            n_labels = 0;
            for zone in 0..=255u8 {
                if !present[zone as usize] {
                    continue;
                }
                let part: Mask = Image {
                    w,
                    h,
                    data: region
                        .data
                        .iter()
                        .zip(&z.data)
                        .map(|(&r, &v)| u8::from(r != 0 && v == zone))
                        .collect(),
                };
                let part_edges: Mask = Image {
                    w,
                    h,
                    data: edge_in
                        .data
                        .iter()
                        .zip(&part.data)
                        .map(|(&e, &m)| u8::from(e != 0 && m != 0))
                        .collect(),
                };
                let b = basins_of(&part_edges, &part, intensity, params, restore_enclosed_pieces, None)?;
                for (dst, &src) in labels.data.iter_mut().zip(&b.labels.data) {
                    if src != 0 {
                        *dst = n_labels + src;
                    }
                }
                n_labels += b.n_labels;
                stats.seeds += b.seeds;
                stats.enclosed_pieces += b.enclosed;
                stats.orphan_pieces += b.orphans;
            }
        }
    }

    // 5·6. 정리. 할 일이 없으면 그래프를 만들지 않는다.
    let mut final_of: Vec<u32> = (0..=n_labels).collect();
    let small_on = params.min_area_px > 1 || params.min_area_rel > 0.0;
    if n_labels > 1 && (params.merge_weak || small_on) {
        let rag = build_rag(&labels, intensity, &edge_in, params.edge_dilate)?;
        let mut merger = Merger::new(rag.regions, &rag.edges);
        if params.merge_weak {
            stats.merged_weak = merger.merge_weak(&WeakRule::from_params(params));
        }
        if small_on {
            let (merged, kept) = merger.merge_small(params);
            stats.merged_small = merged;
            stats.kept_twin_bands = kept;
        }
        final_of = merger.resolve();
    }

    // 7. 래스터 순서로 번호 다시 매기기 + 영역 요약.
    let mut new_id = vec![0u32; n_labels as usize + 1];
    let mut regions: Vec<RegionSummary> = Vec::new();
    for i in 0..n {
        let l = labels.data[i];
        if l == 0 {
            continue;
        }
        let r = final_of[l as usize] as usize;
        if new_id[r] == 0 {
            regions.push(RegionSummary {
                area: 0,
                sum: 0,
                mean: 0.0,
            });
            new_id[r] = regions.len() as u32;
        }
        let id = new_id[r];
        labels.data[i] = id;
        let s = &mut regions[id as usize - 1];
        s.area += 1;
        s.sum += intensity.data[i] as u64;
    }
    for s in &mut regions {
        s.mean = s.sum as f64 / s.area as f64;
    }
    Ok(SegmentOutput {
        labels,
        n_regions: regions.len() as u32,
        stats,
        regions,
    })
}

/// 1~4단계: 경계 틈 메우기, 거리 변환, 씨앗과 watershed, 닫힌 조각 살리기, 경계 채우기.
///
/// `edge_in`은 쓸 경계(이미 영역과 여백으로 걸러 낸 것), `region`은 나눌 범위(영역 전체 또는 구역 하나)다.
/// 번호는 1부터 `n_labels`까지다.
fn basins_of(
    edge_in: &Mask,
    region: &Mask,
    intensity: &Gray8,
    params: &SegmentParams,
    restore_enclosed_pieces: bool,
    mut observer: Option<&mut dyn BasinObserver>,
) -> Result<Basins, SegmentError> {
    let (w, h) = (region.w, region.h);

    // 1. 경계 틈 메우기.
    let interior: Mask = {
        let thick = if params.edge_dilate == 0 {
            None
        } else {
            Some(dilate(edge_in, params.edge_dilate)?)
        };
        let blocked = thick.as_ref().unwrap_or(edge_in);
        Image {
            w,
            h,
            data: region
                .data
                .iter()
                .zip(&blocked.data)
                .map(|(&r, &e)| u8::from(r != 0 && e == 0))
                .collect(),
        }
    };

    // 2. 거리 변환(제곱 거리는 정수로 정확하다).
    let sq = edt_squared(&interior, true)?;

    // 3. 씨앗과 watershed.
    let conn = if params.edge_dilate == 0 {
        Connectivity::Four
    } else {
        Connectivity::Eight
    };
    let pad = Pad::new(w, h);
    let max_sq = sq
        .data
        .iter()
        .zip(&interior.data)
        .filter(|&(_, &m)| m != 0)
        .map(|(&d, _)| d)
        .max();
    let mut order = match max_sq {
        // 제곱 거리가 2^22 미만이면 제곱근(f32)의 크기 순서가 제곱 거리의 순서와 정확히 같으므로
        // 정수 키로 빠르게 정렬한다. 그보다 크면 공개 함수와 똑같이 f32 값으로 정렬한다.
        Some(m) if m < (1 << 22) => HeightOrder::from_keys(
            &sq.data,
            &interior.data,
            &pad,
            |k| (k as f64).sqrt() as f32,
            None,
        ),
        _ => {
            let dist = sqrt_distance(&sq)?;
            HeightOrder::from_f32(&dist.data, &interior.data, &pad)
        }
    };
    if let Some(view) = observer.as_deref_mut() {
        view.distance(&sq, max_sq.unwrap_or(0));
    }
    drop(sq);
    let found = seeds_core(&order, &pad, params.seed_h, conn);
    if let Some(view) = observer.as_deref_mut() {
        for &(index, _) in &found {
            let (x, y) = pad.xy(index as usize);
            view.mark_seed(x, y);
        }
    }
    let init: Vec<(u32, u32)> = found
        .iter()
        .enumerate()
        .map(|(i, &(p, _))| (p, i as u32 + 1))
        .collect();
    let n_seeds = found.len() as u32;
    let padded = watershed_core(&mut order, &pad, &init, conn);
    drop(order);
    let mut basins: Labels = Image {
        w,
        h,
        data: pad.unpad(&padded),
    };
    drop(padded);
    if let Some(view) = observer {
        view.watershed(&basins);
    }
    let mut n_labels = n_seeds;

    // 3-1. 팽창한 경계에 속이 모두 덮인 닫힌 조각에 새 번호.
    let enclosed = if restore_enclosed_pieces && params.edge_dilate > 0 {
        label_enclosed_pieces(&mut basins, edge_in, &interior, region, n_labels)?
    } else {
        0
    };
    n_labels += enclosed;

    // 4. 경계 화소 채우기(밝기가 더 닮은 이웃 grain에), 외딴 조각에 새 번호.
    let filled = fill_unlabeled_by_intensity(&basins, region, intensity)?;
    drop(basins);
    let mut labels = filled.labels;
    let mut orphans = 0u32;
    if filled.unreached > 0 {
        let orphan: Mask = Image {
            w,
            h,
            data: labels
                .data
                .iter()
                .zip(&region.data)
                .map(|(&l, &r)| u8::from(l == 0 && r != 0))
                .collect(),
        };
        let (pieces, count) = label_components(&orphan, Connectivity::Four)?;
        for (l, &p) in labels.data.iter_mut().zip(&pieces.data) {
            if p != 0 {
                *l = n_labels + p;
            }
        }
        n_labels += count;
        orphans = count;
    }
    Ok(Basins {
        labels,
        n_labels,
        seeds: n_seeds,
        enclosed,
        orphans,
    })
}

/// 3-1단계: 팽창한 경계에 속이 모두 덮인 닫힌 조각에 새 번호(`first + 1`부터)를 준다. 준 번호의 수를 돌려준다.
///
/// "덮인 화소"는 영역 안이고 경계 화소가 아닌데 팽창한 경계에 덮여 grain 속(`interior`)에서 빠진 화소다.
/// grain 속과 4이웃으로 맞닿은 덮인 화소에서 시작해 덮인 화소를 따라 이어진 곳을 모두 지우면, 남는 것이
/// "경계 화소로 빈틈없이 둘러싸였고 grain 속이 한 화소도 없는 조각"이다. 그 조각의 4연결 성분마다
/// 래스터 순서로 번호를 준다. 결과는 살피는 순서와 무관하다(이어져 있는지만 본다).
fn label_enclosed_pieces(
    basins: &mut Labels,
    edge_in: &Mask,
    interior: &Mask,
    region: &Mask,
    first: u32,
) -> Result<u32, SegmentError> {
    let (w, h) = (basins.w, basins.h);
    // 1 = 덮인 화소(아직 grain 속과 이어지는지 모른다), 0 = 그 밖의 화소이거나 이어진 것이 확인된 화소.
    let mut covered: Vec<u8> = region
        .data
        .iter()
        .zip(&edge_in.data)
        .zip(&interior.data)
        .map(|((&r, &e), &g)| u8::from(r != 0 && e == 0 && g == 0))
        .collect();
    let mut stack: Vec<u32> = Vec::new();
    for y in 0..h {
        for x in 0..w {
            let i = y * w + x;
            if covered[i] == 0 {
                continue;
            }
            let inside = |j: usize| interior.data[j] != 0;
            let touches = (x > 0 && inside(i - 1))
                || (x + 1 < w && inside(i + 1))
                || (y > 0 && inside(i - w))
                || (y + 1 < h && inside(i + w));
            if !touches {
                continue;
            }
            covered[i] = 0;
            stack.push(i as u32);
            while let Some(p) = stack.pop() {
                let p = p as usize;
                let px = p % w;
                let mut visit = |q: usize| {
                    if covered[q] != 0 {
                        covered[q] = 0;
                        stack.push(q as u32);
                    }
                };
                if p >= w {
                    visit(p - w);
                }
                if px > 0 {
                    visit(p - 1);
                }
                if px + 1 < w {
                    visit(p + 1);
                }
                if p + w < w * h {
                    visit(p + w);
                }
            }
        }
    }
    if !covered.contains(&1) {
        return Ok(0);
    }
    let left: Mask = Image {
        w,
        h,
        data: covered,
    };
    let (pieces, count) = label_components(&left, Connectivity::Four)?;
    for (b, &p) in basins.data.iter_mut().zip(&pieces.data) {
        if p != 0 {
            *b = first + p;
        }
    }
    Ok(count)
}

/// 영역 쌍의 열쇠(작은 번호가 앞).
#[inline]
fn key(p: u32, q: u32) -> (u32, u32) {
    (p.min(q), p.max(q))
}

/// 정렬된 목록에 값을 넣는다(이미 있으면 그대로).
fn insert_sorted(v: &mut Vec<u32>, x: u32) {
    if let Err(pos) = v.binary_search(&x) {
        v.insert(pos, x);
    }
}

/// 정렬된 목록에서 값을 뺀다(없으면 그대로).
fn remove_sorted(v: &mut Vec<u32>, x: u32) {
    if let Ok(pos) = v.binary_search(&x) {
        v.remove(pos);
    }
}

/// 작은 영역 하나를 어떻게 할지.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum SmallPlan {
    /// 이 이웃에 합친다.
    Merge(u32),
    /// 쌍정 띠로 보고 남긴다.
    KeepTwin,
    /// 맞닿은 영역이 없어 그대로 둔다.
    Isolated,
}

/// 5단계의 판정 규칙: 이웃한 두 영역 사이의 경계를 없앨지(합칠지).
///
/// 아래 가운데 하나라도 맞으면 합친다. 밝기 차는 [`EdgeStat::step`](경계에 붙은 두 화소를 건너뛴 띠의 평균 차)이다.
/// 1. 받침이 없다: 받침 비율 < [`NO_SUPPORT_RATIO`]. watershed가 Canny 경계 없이 그은 선이다.
/// 2. 약한 경계다: 받침 비율 < `weak_support` 이고 밝기 차 < `weak_contrast`.
/// 3. 밝기 차가 없다: 밝기 차 < `flat_contrast`. Canny 경계가 받쳐도 합친다(가는 선이 한 grain을 가른 곳).
#[derive(Debug, Clone, Copy)]
struct WeakRule {
    weak_support: f64,
    weak_contrast: f64,
    flat_contrast: f64,
    rough_factor: f64,
}

impl WeakRule {
    fn from_params(p: &SegmentParams) -> WeakRule {
        let scale = p.contrast_scale as f64;
        WeakRule {
            weak_support: p.weak_support as f64,
            weak_contrast: p.weak_contrast as f64 * scale,
            flat_contrast: p.flat_contrast as f64 * scale,
            rough_factor: p.rough_factor as f64,
        }
    }

    fn merges(&self, e: &EdgeStat) -> bool {
        let (c, s) = (e.step(), e.support_ratio());
        // `weak_support`가 0이면 받침 조건(1, 2)을 쓰지 않는다(이전 판과 같은 뜻).
        (self.weak_support > 0.0 && s < NO_SUPPORT_RATIO.min(self.weak_support))
            || (s < self.weak_support && c < self.weak_contrast)
            || c < self.flat_contrast
            || (self.rough_factor > 1.0
                && c < self.flat_contrast * self.rough_factor
                && e.tortuosity() >= ROUGH_TORTUOSITY)
    }
}

/// 영역을 합쳐 나가는 그래프. 통계는 모두 정수 합이라 합칠 때 더하기만 하면 된다.
struct Merger {
    /// `rep[l] == l`이면 살아 있는 영역, 아니면 `l`을 흡수한 영역의 번호.
    rep: Vec<u32>,
    stat: Vec<RegionStat>,
    /// 영역별 이웃 번호(오름차순, 살아 있는 영역만).
    adj: Vec<Vec<u32>>,
    /// 맞닿은 영역 쌍의 경계 통계. 순회 순서가 정해진 자료 구조만 쓴다.
    edges: BTreeMap<(u32, u32), EdgeStat>,
}

impl Merger {
    fn new(regions: Vec<RegionStat>, edges: &[EdgeStat]) -> Self {
        let n = regions.len();
        let mut adj = vec![Vec::new(); n];
        let mut map = BTreeMap::new();
        for e in edges {
            // `edges`는 (a, b) 오름차순이라 이웃 목록도 저절로 오름차순이 된다.
            adj[e.a as usize].push(e.b);
            map.insert((e.a, e.b), *e);
        }
        for e in edges {
            insert_sorted(&mut adj[e.b as usize], e.a);
        }
        Merger {
            rep: (0..n as u32).collect(),
            stat: regions,
            adj,
            edges: map,
        }
    }

    fn alive(&self, l: u32) -> bool {
        self.rep[l as usize] == l && self.stat[l as usize].area > 0
    }

    /// `from`을 `into`에 합친다. `from`의 경계는 `into`의 경계로 옮겨 더한다.
    fn merge(&mut self, from: u32, into: u32) {
        let from_adj = std::mem::take(&mut self.adj[from as usize]);
        for c in from_adj {
            let Some(e) = self.edges.remove(&key(from, c)) else {
                continue;
            };
            remove_sorted(&mut self.adj[c as usize], from);
            if c == into {
                continue;
            }
            // `from` 쪽 값을 `into` 쪽으로 옮겨 `into`-`c` 경계에 더한다.
            let k = key(into, c);
            let t = self.edges.entry(k).or_insert(EdgeStat {
                a: k.0,
                b: k.1,
                ..EdgeStat::default()
            });
            t.absorb_moved(&e, from, into);
            insert_sorted(&mut self.adj[into as usize], c);
            insert_sorted(&mut self.adj[c as usize], into);
        }
        let s = self.stat[from as usize];
        self.stat[into as usize].absorb(&s);
        self.stat[from as usize] = RegionStat::default();
        self.rep[from as usize] = into;
    }

    /// 5단계: 합칠 경계를 밝기 차가 작은 것부터 합친다. 합친 횟수를 돌려준다.
    fn merge_weak(&mut self, rule: &WeakRule) -> u32 {
        // 대기열 항목: (밝기 차, 받침 비율, 작은 번호, 큰 번호, 넣을 때의 경계 길이).
        // 밝기 차와 받침 비율은 0 이상의 유한한 값이라 비트 값의 크기 순서가 수의 크기 순서와 같다.
        type Item = (u64, u64, u32, u32, u64);
        let item = |e: &EdgeStat| -> Option<Item> {
            rule.merges(e).then(|| {
                (
                    e.step().to_bits(),
                    e.support_ratio().to_bits(),
                    e.a,
                    e.b,
                    e.len,
                )
            })
        };
        let mut heap: BinaryHeap<Reverse<Item>> =
            self.edges.values().filter_map(item).map(Reverse).collect();
        let mut merged = 0u32;
        while let Some(Reverse(it)) = heap.pop() {
            let (a, b) = (it.2, it.3);
            // 넣은 뒤에 통계가 바뀐 항목은 버린다(바뀐 통계로 새 항목이 이미 들어 있다).
            let Some(e) = self.edges.get(&(a, b)) else {
                continue;
            };
            if item(e) != Some(it) {
                continue;
            }
            self.merge(b, a);
            merged += 1;
            for i in 0..self.adj[a as usize].len() {
                let c = self.adj[a as usize][i];
                if let Some(next) = self.edges.get(&key(a, c)).and_then(item) {
                    heap.push(Reverse(next));
                }
            }
        }
        merged
    }

    /// 작은 영역 `r`을 어떻게 할지 정한다. 식과 이유는 [`segment_grains`] 6단계에 적었다.
    ///
    /// `twin_allowed`는 쌍정 띠 남기기가 켜져 있고 넓이가 `tiny_area_px` 이상인지다.
    fn plan_small(&self, r: u32, twin_allowed: bool, twin_contrast: f64) -> SmallPlan {
        // 이웃마다 (공유 경계 길이, 번호, 경계 근처 밝기 차).
        let mut sides: Vec<(u64, u32, f64)> = self.adj[r as usize]
            .iter()
            .filter_map(|&c| self.edges.get(&key(r, c)).map(|e| (e.len, c, e.step())))
            .collect();
        if sides.is_empty() {
            return SmallPlan::Isolated;
        }
        // 밝기 차가 가장 작은 이웃(같으면 공유 경계가 긴 쪽, 그다음 작은 번호).
        let most_similar = |cands: &[(u64, u32, f64)]| -> Option<u32> {
            cands
                .iter()
                .min_by_key(|s| (s.2.to_bits(), Reverse(s.0), s.1))
                .map(|s| s.1)
        };
        if twin_allowed {
            let (len, wid) = self.stat[r as usize].equivalent_rect();
            if len >= TWIN_MIN_ASPECT * wid {
                // 공유 경계가 긴 순서(같으면 번호가 작은 순서). 앞의 하나 또는 둘이 띠의 긴 변에 닿은 이웃이다.
                sides.sort_by(|x, y| y.0.cmp(&x.0).then(x.1.cmp(&y.1)));
                let total: u64 = sides.iter().map(|s| s.0).sum();
                let n_long = if sides.len() >= 2
                    && sides[1].0 as f64 >= TWIN_SIDE_MIN_SHARE * total as f64
                {
                    2
                } else {
                    1
                };
                if sides[..n_long].iter().all(|s| s.2 >= twin_contrast) {
                    // 쌍정 띠다. 긴 변 쪽으로는 합치지 않는다. 띠 끝에 밝기가 비슷한 이웃이 있을 때만 그쪽으로 합친다.
                    let ends: Vec<(u64, u32, f64)> = sides[n_long..]
                        .iter()
                        .copied()
                        .filter(|s| s.2 < twin_contrast)
                        .collect();
                    return match most_similar(&ends) {
                        Some(target) => SmallPlan::Merge(target),
                        None => SmallPlan::KeepTwin,
                    };
                }
            }
        }
        match most_similar(&sides) {
            Some(target) => SmallPlan::Merge(target),
            None => SmallPlan::Isolated,
        }
    }

    /// 살아 있는 영역 넓이의 넓이 가중 가운데값: 넓이가 큰 영역부터 더해 전체 넓이의 절반에 이르는 영역의 넓이.
    /// 영역이 없으면 0. 잘게 쪼개진 조각이 아무리 많아도 차지하는 넓이가 작으면 값이 거의 바뀌지 않는다.
    fn typical_area(&self) -> u64 {
        let mut areas: Vec<u64> = (1..self.rep.len() as u32)
            .filter(|&l| self.alive(l))
            .map(|l| self.stat[l as usize].area)
            .collect();
        areas.sort_unstable_by(|a, b| b.cmp(a));
        let total: u64 = areas.iter().sum();
        let mut acc = 0u64;
        for a in areas {
            acc += a;
            if acc.saturating_mul(2) >= total {
                return a;
            }
        }
        0
    }

    /// 6단계: 작은 영역을 가장 비슷한 이웃에 합친다. `(합친 횟수, 쌍정 띠로 남긴 영역 수)`를 돌려준다.
    fn merge_small(&mut self, params: &SegmentParams) -> (u32, u32) {
        let n = self.rep.len();
        let mut min_area = params.min_area_px as u64;
        if params.min_area_rel > 0.0 {
            let rel = (params.min_area_rel as f64 * self.typical_area() as f64).floor() as u64;
            min_area = min_area.max(rel);
        }
        if min_area <= 1 {
            return (0, 0);
        }
        let tiny = params.tiny_area_px as u64;
        let twin_contrast = params.twin_min_contrast as f64 * params.contrast_scale as f64;
        // 흐린 조각: 넓이가 `min_area` 이상 `faint_area` 미만이면 가장 비슷한 이웃과의 밝기 차가 이 값보다 작을 때만 합친다.
        let faint_contrast = params.faint_contrast as f64;
        let faint_area = if params.faint_area_factor > 1.0 && faint_contrast > 0.0 {
            ((min_area as f64) * params.faint_area_factor as f64).floor() as u64
        } else {
            min_area
        };
        let min_only = min_area;
        // 아래에서 "작다"의 기준은 `faint_area`다(쓰지 않으면 `min_area`와 같다).
        let min_area = faint_area.max(min_area);
        // 대기열 항목: (넓이, 번호). 넓이가 바뀐 항목은 꺼낼 때 버린다.
        let mut heap: BinaryHeap<Reverse<(u64, u32)>> = BinaryHeap::new();
        for l in 1..n as u32 {
            if self.alive(l) && self.stat[l as usize].area < min_area {
                heap.push(Reverse((self.stat[l as usize].area, l)));
            }
        }
        // 쌍정 띠로 판정해 남겨 둔 영역. 그 영역이나 둘레가 바뀌면 지우고 다시 판정한다.
        let mut twin = vec![false; n];
        let mut merged = 0u32;
        while let Some(Reverse((area, r))) = heap.pop() {
            if !self.alive(r) || self.stat[r as usize].area != area || twin[r as usize] {
                continue;
            }
            let twin_allowed = params.keep_twin_bands && area >= tiny;
            let target = match self.plan_small(r, twin_allowed, twin_contrast) {
                SmallPlan::Merge(target) => target,
                SmallPlan::KeepTwin => {
                    twin[r as usize] = true;
                    continue;
                }
                SmallPlan::Isolated => continue,
            };
            if area >= min_only {
                // 최소 넓이는 넘지만 흐린 조각 범위에 든 영역: 이웃과 밝기 차가 뚜렷하면 남긴다.
                let step = self.edges.get(&key(r, target)).map_or(0.0, EdgeStat::step);
                if step >= faint_contrast {
                    continue;
                }
            }
            self.merge(r, target);
            merged += 1;
            twin[target as usize] = false;
            let target_area = self.stat[target as usize].area;
            if target_area < min_area {
                heap.push(Reverse((target_area, target)));
            }
            // 합친 영역과 맞닿은 작은 영역은 경계 통계가 바뀌었으니 다시 살핀다.
            for i in 0..self.adj[target as usize].len() {
                let c = self.adj[target as usize][i];
                let c_area = self.stat[c as usize].area;
                if c_area < min_area {
                    twin[c as usize] = false;
                    heap.push(Reverse((c_area, c)));
                }
            }
        }
        // 쌍정 띠로 남긴 수는 최소 넓이보다 작은 영역만 센다(흐린 조각 범위의 영역은 넓이가 작아서 남긴 것이 아니다).
        let kept = (1..n as u32)
            .filter(|&l| self.alive(l) && twin[l as usize] && self.stat[l as usize].area < min_only)
            .count() as u32;
        (merged, kept)
    }

    /// 처음 번호마다 마지막에 속한 영역의 번호를 돌려준다.
    fn resolve(&mut self) -> Vec<u32> {
        let mut out = vec![0u32; self.rep.len()];
        for (l, slot) in out.iter_mut().enumerate() {
            // 합친 사슬을 끝까지 따라간다. 지나온 번호는 모두 끝 번호로 줄여 둔다.
            let mut r = l as u32;
            while self.rep[r as usize] != r {
                r = self.rep[r as usize];
            }
            let mut x = l as u32;
            while self.rep[x as usize] != r {
                let next = self.rep[x as usize];
                self.rep[x as usize] = r;
                x = next;
            }
            *slot = r;
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testutil::{labels_from, mask_from};

    fn gray_by(labels: &Labels, value: impl Fn(u32) -> u8) -> Gray8 {
        Image {
            w: labels.w,
            h: labels.h,
            data: labels.data.iter().map(|&l| value(l)).collect(),
        }
    }

    #[test]
    fn default_params_are_as_documented() {
        let p = SegmentParams::default();
        assert_eq!(p.edge_dilate, 1);
        assert_eq!(p.seed_h, 1.5);
        assert_eq!(p.min_area_px, 20);
        assert!(p.merge_weak);
        assert_eq!(p.weak_contrast, 8.0);
        assert_eq!(p.weak_support, 0.35);
        assert!(p.keep_twin_bands);
        assert_eq!(p.twin_min_contrast, 12.0);
        assert_eq!(p.tiny_area_px, 6);
        assert!(p.validate().is_ok());
    }

    #[test]
    fn bad_params_and_shapes_are_errors() {
        let g = Gray8::new(4, 4);
        let m = Mask::new(4, 4);
        let r = Mask::filled(4, 4, 1);
        let run = |p: SegmentParams| segment_grains(&g, &m, &r, &p);
        let d = SegmentParams::default();
        assert!(run(d).is_ok());
        assert!(
            run(SegmentParams {
                edge_dilate: 4,
                ..d
            })
            .is_err()
        );
        assert!(run(SegmentParams { seed_h: -0.1, ..d }).is_err());
        assert!(
            run(SegmentParams {
                seed_h: f32::NAN,
                ..d
            })
            .is_err()
        );
        assert!(
            run(SegmentParams {
                weak_contrast: f32::INFINITY,
                ..d
            })
            .is_err()
        );
        assert!(
            run(SegmentParams {
                weak_support: -1.0,
                ..d
            })
            .is_err()
        );
        assert!(
            run(SegmentParams {
                twin_min_contrast: f32::NAN,
                ..d
            })
            .is_err()
        );
        assert!(segment_grains(&g, &Mask::new(4, 5), &r, &d).is_err());
        assert!(segment_grains(&g, &m, &Mask::new(5, 4), &d).is_err());
        assert!(
            segment_grains(
                &Gray8 {
                    w: 0,
                    h: 0,
                    data: vec![]
                },
                &m,
                &r,
                &d
            )
            .is_err()
        );
        assert!(
            segment_grains(
                &Gray8 {
                    w: 4,
                    h: 4,
                    data: vec![0; 3]
                },
                &m,
                &r,
                &d
            )
            .is_err()
        );
    }

    #[test]
    fn empty_region_gives_empty_map() {
        let g = Gray8::filled(5, 4, 100);
        let out = segment_grains(
            &g,
            &Mask::filled(5, 4, 1),
            &Mask::new(5, 4),
            &SegmentParams::default(),
        )
        .unwrap();
        assert_eq!(out.n_regions, 0);
        assert!(out.labels.data.iter().all(|&v| v == 0));
        assert!(out.regions.is_empty());
        assert_eq!(out.stats, SegmentStats::default());
    }

    #[test]
    fn no_edges_gives_one_region_for_a_convex_pad() {
        let g = Gray8::filled(12, 9, 100);
        let region = mask_from(&[
            "............", //
            ".##########.", //
            ".##########.", //
            ".##########.", //
            ".##########.", //
            ".##########.", //
            ".##########.", //
            ".##########.", //
            "............", //
        ]);
        let out =
            segment_grains(&g, &Mask::new(12, 9), &region, &SegmentParams::default()).unwrap();
        assert_eq!(out.n_regions, 1);
        assert_eq!(out.regions[0].area, 70);
        assert_eq!(out.regions[0].mean, 100.0);
        for (l, r) in out.labels.data.iter().zip(&region.data) {
            assert_eq!(*l, u32::from(*r));
        }
    }

    #[test]
    fn straight_edge_splits_two_grains_and_tie_goes_to_smaller_label() {
        // 16x8 영상, x=7 세로선이 경계. 왼쪽은 밝기 50, 오른쪽은 150.
        let (w, h) = (16usize, 8usize);
        let mut edges = Mask::new(w, h);
        let mut g = Gray8::new(w, h);
        for y in 0..h {
            edges.set(7, y, 1);
            for x in 0..w {
                g.set(x, y, if x <= 7 { 50 } else { 150 });
            }
        }
        let region = Mask::filled(w, h, 1);
        let out = segment_grains(&g, &edges, &region, &SegmentParams::default()).unwrap();
        assert_eq!(out.n_regions, 2);
        assert_eq!(out.stats.seeds, 2);
        assert_eq!(out.stats.merged_weak + out.stats.merged_small, 0);
        // 팽창한 경계는 x=6..8. x=6은 왼쪽, x=8은 오른쪽에서 한 걸음, x=7은 양쪽에서 두 걸음이라 작은 번호(왼쪽)가 갖는다.
        for y in 0..h {
            for x in 0..w {
                assert_eq!(
                    out.labels.get(x, y),
                    if x <= 7 { 1 } else { 2 },
                    "({x},{y})"
                );
            }
        }
        assert_eq!((out.regions[0].area, out.regions[0].mean), (64, 50.0));
        assert_eq!((out.regions[1].area, out.regions[1].mean), (64, 150.0));
        // 팽창을 끄면 경계선 화소(x=7)만 채우면 되고 결과는 같다.
        let p0 = SegmentParams {
            edge_dilate: 0,
            ..SegmentParams::default()
        };
        let out0 = segment_grains(&g, &edges, &region, &p0).unwrap();
        assert_eq!(out0.labels, out.labels);
    }

    #[test]
    fn region_covered_by_edges_becomes_orphan_pieces() {
        // 영역 전체가 경계 화소라 속(G)이 없다. 4연결 조각마다 새 번호를 받는다.
        let region = mask_from(&[
            "###..##", //
            "###..##", //
        ]);
        let g = Gray8::filled(7, 2, 10);
        let p = SegmentParams {
            min_area_px: 0,
            edge_margin: 0,
            ..SegmentParams::default()
        };
        let out = segment_grains(&g, &Mask::filled(7, 2, 1), &region, &p).unwrap();
        assert_eq!(out.stats.seeds, 0);
        assert_eq!(out.stats.orphan_pieces, 2);
        assert_eq!(
            out.labels,
            labels_from(&[
                "111..22", //
                "111..22", //
            ])
        );
    }

    #[test]
    fn enclosed_thin_piece_gets_its_own_label_only_when_closed() {
        // 경계선 두 줄(y=2, y=5) 사이에 두 줄짜리 띠(y=3, 4)가 있다. 경계를 1 화소 팽창하면 y=1~6이 모두 덮여
        // 띠의 속이 남지 않는다. grain 속은 y=0과 y=7~9뿐이다.
        let (w, h) = (12usize, 10usize);
        let mut edges = Mask::new(w, h);
        for x in 0..w {
            edges.set(x, 2, 1);
            edges.set(x, 5, 1);
        }
        let g = Gray8::filled(w, h, 100);
        let region = Mask::filled(w, h, 1);
        let p = SegmentParams {
            merge_weak: false,
            min_area_px: 0,
            ..SegmentParams::default()
        };
        let rows = |out: &SegmentOutput| -> Vec<u32> {
            // 이 장면에서는 줄마다 번호가 하나다.
            (0..h)
                .map(|y| {
                    let first = out.labels.get(0, y);
                    assert!((0..w).all(|x| out.labels.get(x, y) == first), "y={y}");
                    first
                })
                .collect()
        };

        // 닫힌 띠: y=3, 4는 덮였지만 경계 화소로 둘러싸여 grain 속과 이어지지 않는다. 새 번호를 받는다.
        // 경계선 줄(y=2, y=5)은 한 걸음 거리인 띠가, 덮인 줄 y=1과 y=6은 한 걸음 거리인 위아래 grain이 갖는다.
        let out = segment_grains(&g, &edges, &region, &p).unwrap();
        assert_eq!(
            (
                out.stats.seeds,
                out.stats.enclosed_pieces,
                out.stats.orphan_pieces
            ),
            (2, 1, 0)
        );
        assert_eq!(rows(&out), vec![1, 1, 2, 2, 2, 2, 3, 3, 3, 3]);

        // 윗 경계선에 한 화소 틈: 띠의 속이 틈과 y=1을 거쳐 위 grain 속(y=0)과 이어지므로 닫힌 조각이 아니다.
        // 팽창이 틈을 메워 위아래는 나뉘고, 띠가 있던 줄은 걸음 수가 적은 쪽이 나눠 갖는다.
        let mut gap = edges.clone();
        gap.set(5, 2, 0);
        let out = segment_grains(&g, &gap, &region, &p).unwrap();
        assert_eq!((out.stats.seeds, out.stats.enclosed_pieces), (2, 0));
        assert_eq!(rows(&out), vec![1, 1, 1, 1, 2, 2, 2, 2, 2, 2]);

        // 팽창하지 않으면 띠에 속이 남으므로 씨앗이 셋이고 닫힌 조각은 없다.
        // 경계선 줄은 양쪽에서 한 걸음이라 번호가 작은 쪽(위쪽 영역)이 갖는다.
        let thin = SegmentParams {
            edge_dilate: 0,
            ..p
        };
        let out = segment_grains(&g, &edges, &region, &thin).unwrap();
        assert_eq!((out.stats.seeds, out.stats.enclosed_pieces), (3, 0));
        assert_eq!(rows(&out), vec![1, 1, 1, 2, 2, 2, 3, 3, 3, 3]);
    }

    #[test]
    fn nonbinary_masks_are_accepted() {
        let (w, h) = (16usize, 8usize);
        let mut edges = Mask::new(w, h);
        for y in 0..h {
            edges.set(7, y, 255);
        }
        // 경계선 양쪽의 밝기가 다르다(같으면 "밝기 차 없음" 규칙으로 합쳐진다).
        let mut g = Gray8::filled(w, h, 80);
        for y in 0..h {
            for x in 8..w {
                g.set(x, y, 140);
            }
        }
        let a = segment_grains(
            &g,
            &edges,
            &Mask::filled(w, h, 255),
            &SegmentParams::default(),
        )
        .unwrap();
        let mut e1 = edges.clone();
        e1.data.iter_mut().for_each(|v| *v = u8::from(*v != 0));
        let b = segment_grains(&g, &e1, &Mask::filled(w, h, 1), &SegmentParams::default()).unwrap();
        assert_eq!(a, b);
        assert_eq!(a.n_regions, 2);
    }

    #[test]
    fn merger_moves_edge_statistics() {
        // 1 | 2 | 3 이 나란히 있다. 2를 1에 합치면 1-3 경계가 2-3 경계의 통계를 물려받는다.
        let l = labels_from(&[
            "112233", //
            "112233", //
        ]);
        let g = gray_by(&l, |v| (v * 40) as u8);
        let rag = build_rag(&l, &g, &Mask::new(6, 2), 0).unwrap();
        let e23 = *rag.edge(2, 3).unwrap();
        let mut m = Merger::new(rag.regions.clone(), &rag.edges);
        m.merge(2, 1);
        assert!(!m.alive(2));
        assert_eq!(m.stat[1].area, 8);
        assert_eq!(m.adj[1], vec![3]);
        assert_eq!(m.adj[3], vec![1]);
        let e13 = m.edges[&(1, 3)];
        assert_eq!(
            (e13.len, e13.near_sum_a, e13.near_n_a),
            (e23.len, e23.near_sum_a, e23.near_n_a)
        );
        assert_eq!(
            (e13.near_sum_b, e13.near_n_b),
            (e23.near_sum_b, e23.near_n_b)
        );
        assert_eq!(m.edges.len(), 1);
        // 3을 1에 합치면 경계가 남지 않는다.
        m.merge(3, 1);
        assert!(m.edges.is_empty());
        assert_eq!(m.resolve(), vec![0, 1, 1, 1]);
    }

    /// 기준 구현용: 경계 목록을 통째로 다시 만들어 `from`을 `into`에 합친다.
    fn naive_merge(regions: &mut [RegionStat], edges: &mut Vec<EdgeStat>, from: u32, into: u32) {
        let mut out: BTreeMap<(u32, u32), EdgeStat> = BTreeMap::new();
        for e in edges.iter() {
            let rename = |l: u32| if l == from { into } else { l };
            let (a, b) = (rename(e.a), rename(e.b));
            if a == b {
                continue;
            }
            let k = key(a, b);
            let t = out.entry(k).or_insert(EdgeStat {
                a: k.0,
                b: k.1,
                ..EdgeStat::default()
            });
            // `e`의 작은 번호 쪽 값이 새 경계의 어느 쪽으로 가는지: 이름을 바꾼 뒤의 번호로 정한다.
            let (va, vb) = (
                (e.near_sum_a, e.near_n_a, e.far_sum_a, e.far_sq_a, e.far_n_a),
                (e.near_sum_b, e.near_n_b, e.far_sum_b, e.far_sq_b, e.far_n_b),
            );
            let (lo, hi) = if a < b { (va, vb) } else { (vb, va) };
            if t.len == 0 {
                (t.box_x0, t.box_y0, t.box_x1, t.box_y1) = (e.box_x0, e.box_y0, e.box_x1, e.box_y1);
            } else {
                t.box_x0 = t.box_x0.min(e.box_x0);
                t.box_y0 = t.box_y0.min(e.box_y0);
                t.box_x1 = t.box_x1.max(e.box_x1);
                t.box_y1 = t.box_y1.max(e.box_y1);
            }
            t.len += e.len;
            t.supported += e.supported;
            t.near_sum_a += lo.0;
            t.near_n_a += lo.1;
            t.far_sum_a += lo.2;
            t.far_sq_a += lo.3;
            t.far_n_a += lo.4;
            t.near_sum_b += hi.0;
            t.near_n_b += hi.1;
            t.far_sum_b += hi.2;
            t.far_sq_b += hi.3;
            t.far_n_b += hi.4;
        }
        *edges = out.into_values().collect();
        let s = regions[from as usize];
        regions[into as usize].absorb(&s);
        regions[from as usize] = RegionStat::default();
    }

    /// 시험용 작은 장면: 무작위 점의 (맨해튼 거리) Voronoi 지도, 값의 가짓수가 적은 밝기, 무작위 받침 마스크.
    fn random_scene(rng: &mut crate::testutil::Rng) -> (Labels, Gray8, Mask) {
        let (w, h) = (16 + rng.below(16) as usize, 12 + rng.below(12) as usize);
        let n_sites = 4 + rng.below(14);
        let sites: Vec<(i64, i64)> = (0..n_sites)
            .map(|_| (rng.below(w as u32) as i64, rng.below(h as u32) as i64))
            .collect();
        let mut labels = Labels::new(w, h);
        for y in 0..h {
            for x in 0..w {
                let best = sites
                    .iter()
                    .enumerate()
                    .min_by_key(|&(i, s)| ((s.0 - x as i64).abs() + (s.1 - y as i64).abs(), i))
                    .map(|(i, _)| i as u32 + 1)
                    .unwrap();
                labels.set(x, y, best);
            }
        }
        // 밝기 값의 가짓수를 줄여 밝기 차가 같은 쌍(동률)이 자주 나오게 한다.
        let shades: Vec<u8> = (0..=n_sites)
            .map(|_| (rng.below(5) * 6 + 100) as u8)
            .collect();
        let g = gray_by(&labels, |v| shades[v as usize]);
        let support: Mask = Image {
            w,
            h,
            data: (0..w * h).map(|_| u8::from(rng.below(10) < 3)).collect(),
        };
        (labels, g, support)
    }

    #[test]
    fn weak_merge_matches_a_rebuild_everything_reference() {
        let mut rng = crate::testutil::Rng::new(0x5EED_0009);
        let mut total_merges = 0;
        for round in 0..200 {
            let (labels, g, support) = random_scene(&mut rng);
            let rag = build_rag(&labels, &g, &support, 1).unwrap();
            let rule = WeakRule {
                weak_support: [0.2, 0.35, 0.6, 2.0][round % 4],
                weak_contrast: [4.0, 8.0, 13.0, 400.0][(round / 4) % 4],
                flat_contrast: [0.0, 0.0, 3.0, 7.0][(round / 16) % 4],
                rough_factor: [1.0, 3.0][(round / 64) % 2],
            };

            // 기준: 매번 모든 경계를 훑어 가장 먼저 합칠 쌍을 고른다.
            let mut regions = rag.regions.clone();
            let mut edges = rag.edges.clone();
            let mut expect: Vec<u32> = (0..regions.len() as u32).collect();
            let mut expect_count = 0;
            loop {
                let best = edges
                    .iter()
                    .filter(|e| rule.merges(e))
                    .min_by_key(|e| (e.step().to_bits(), e.support_ratio().to_bits(), e.a, e.b))
                    .copied();
                let Some(e) = best else { break };
                naive_merge(&mut regions, &mut edges, e.b, e.a);
                for v in expect.iter_mut() {
                    if *v == e.b {
                        *v = e.a;
                    }
                }
                expect_count += 1;
            }

            let mut m = Merger::new(rag.regions.clone(), &rag.edges);
            let count = m.merge_weak(&rule);
            assert_eq!(count, expect_count, "round {round}");
            assert_eq!(m.resolve(), expect, "round {round}");
            // 남은 통계도 같아야 한다.
            assert_eq!(
                m.edges.values().copied().collect::<Vec<_>>(),
                edges,
                "round {round}"
            );
            assert_eq!(m.stat, regions, "round {round}");
            total_merges += count;
        }
        assert!(
            total_merges > 100,
            "합치는 경우가 충분히 나와야 한다: {total_merges}"
        );
    }

    #[test]
    fn small_merge_matches_a_rescan_everything_reference() {
        let mut rng = crate::testutil::Rng::new(0x5EED_000A);
        let (mut total_merges, mut total_twins) = (0, 0);
        for round in 0..200 {
            let (labels, g, support) = random_scene(&mut rng);
            let rag = build_rag(&labels, &g, &support, 1).unwrap();
            let params = SegmentParams {
                min_area_px: [8, 20, 45, 100_000][round % 4],
                keep_twin_bands: round % 3 != 0,
                twin_min_contrast: [0.0, 6.0, 12.0][(round / 4) % 3],
                tiny_area_px: [0, 6, 12][(round / 12) % 3],
                ..SegmentParams::default()
            };
            let min_area = params.min_area_px as u64;

            // 기준: 매번 작은 영역을 (넓이, 번호) 순으로 처음부터 다시 훑어 처음으로 합칠 수 있는 것을 합친다.
            let mut regions = rag.regions.clone();
            let mut edges = rag.edges.clone();
            let mut expect: Vec<u32> = (0..regions.len() as u32).collect();
            let mut expect_count = 0;
            let plan_of = |regions: &[RegionStat], edges: &[EdgeStat], r: u32| {
                let m = Merger::new(regions.to_vec(), edges);
                let big_enough = regions[r as usize].area >= params.tiny_area_px as u64;
                m.plan_small(
                    r,
                    params.keep_twin_bands && big_enough,
                    params.twin_min_contrast as f64,
                )
            };
            let is_small = |regions: &[RegionStat], l: u32| {
                regions[l as usize].area > 0 && regions[l as usize].area < min_area
            };
            loop {
                let mut smalls: Vec<(u64, u32)> = (1..regions.len() as u32)
                    .filter(|&l| is_small(&regions, l))
                    .map(|l| (regions[l as usize].area, l))
                    .collect();
                smalls.sort_unstable();
                let step = smalls
                    .iter()
                    .find_map(|&(_, r)| match plan_of(&regions, &edges, r) {
                        SmallPlan::Merge(t) => Some((r, t)),
                        _ => None,
                    });
                let Some((r, t)) = step else { break };
                naive_merge(&mut regions, &mut edges, r, t);
                for v in expect.iter_mut() {
                    if *v == r {
                        *v = t;
                    }
                }
                expect_count += 1;
            }
            let expect_twins = (1..regions.len() as u32)
                .filter(|&l| is_small(&regions, l))
                .filter(|&l| plan_of(&regions, &edges, l) == SmallPlan::KeepTwin)
                .count() as u32;

            let mut m = Merger::new(rag.regions.clone(), &rag.edges);
            let (count, twins) = m.merge_small(&params);
            assert_eq!(
                (count, twins),
                (expect_count, expect_twins),
                "round {round}"
            );
            assert_eq!(m.resolve(), expect, "round {round}");
            assert_eq!(m.stat, regions, "round {round}");
            total_merges += count;
            total_twins += twins;
        }
        assert!(
            total_merges > 300,
            "합치는 경우가 충분히 나와야 한다: {total_merges}"
        );
        assert!(
            total_twins > 5,
            "쌍정 띠로 남기는 경우가 나와야 한다: {total_twins}"
        );
    }

    #[test]
    fn merger_keeps_orientation_when_the_survivor_has_the_larger_label() {
        // 1을 3에 합친다: 1-2 경계가 2-3 경계로 옮겨 가며 "작은 번호 쪽" 자리가 바뀐다.
        let l = labels_from(&[
            "1122", //
            "3322", //
        ]);
        let g = gray_by(&l, |v| (v * 50) as u8);
        let rag = build_rag(&l, &g, &Mask::new(4, 2), 0).unwrap();
        let e12 = *rag.edge(1, 2).unwrap();
        let e23 = *rag.edge(2, 3).unwrap();
        let mut m = Merger::new(rag.regions.clone(), &rag.edges);
        m.merge(1, 3);
        let e = m.edges[&(2, 3)];
        assert_eq!(e.len, e12.len + e23.len);
        // 2번 쪽 값(a)은 두 경계의 2번 쪽 값의 합, 3번 쪽 값(b)은 1번 쪽 값 + 3번 쪽 값.
        assert_eq!(e.near_sum_a, e12.near_sum_b + e23.near_sum_a);
        assert_eq!(e.near_n_a, e12.near_n_b + e23.near_n_a);
        assert_eq!(e.near_sum_b, e12.near_sum_a + e23.near_sum_b);
        assert_eq!(e.near_n_b, e12.near_n_a + e23.near_n_b);
        assert_eq!(m.adj[2], vec![3]);
        assert_eq!(m.adj[3], vec![2]);
    }
}
