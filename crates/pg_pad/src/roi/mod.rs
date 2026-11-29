//! (조절하는 법: `docs/ROI-조절-안내.md`. 값은 [`settings`], 순서는 이 파일의 `find`에 있다.)
//!
//! Cu 영역 자동 ROI: pad 윤곽·접합선을 가정하지 않고, grain 무늬가 있는 Cu 부분만 분석 영역으로 잡는다.
//!
//! 한 영상에 Cu 구조물(범프·pad·TSV. 접합 쌍은 위아래 pad가 붙은 한 덩어리)이 **하나**만 있다고 본다.
//! 구조물이 여럿 보이면 [`CuRoiDetection::structure_count`]로 알리고, 호출자는 그 영상을 분석에서 뺀다.
//! 결과 윤곽은 늘 [`crate::check_outline`]을 통과하는 단순 다각형이다(못 찾으면 영상 전체를 돌려주고 상태로 알린다).
//!
//! # 원리
//!
//! 이온 채널링 콘트라스트에서 Cu는 grain마다 밝기가 다른 조각 무늬이고, Cu가 아닌 재질(보호층·절연막·기판)은
//! 가로로 멀리 가도 밝기가 그대로다. 이 차이 하나만 쓴다: **가로로 길게 고른 곳이 배경이고, 배경이 아닌 곳이 Cu다.**
//!
//! 1. **작업 영상**: 가로 중앙값(폭 5)으로 커튼 같은 1~2화소 세로 줄을 지우고(계단은 그대로 남는다),
//!    폭이 1024화소를 넘지 않게 정수 배율로 줄인 뒤 살짝 고르게 한다. 잡음이 줄어 약한 grain 대비도 보인다.
//! 2. **배경 씨앗**: 행마다 긴 구간(영상 폭의 1/4)을 훑어, 구간 안에서 밝기가 퍼진 정도가 그 자리에서 잰
//!    잡음 수준이면 "가로로 고른 곳"으로 본다. Cu는 grain 하나만 넘어가도 밝기가 바뀌므로 걸리지 않는다.
//!    기준을 그 자리의 잡음에서 얻으므로 밝기·대비·잡음이 달라도 따로 맞출 값이 없다. 천천히 변하는 밝기
//!    기울기는 구간마다 직선으로 빼고 본다. 구조물이 영상을 거의 채워 양옆 배경이 그 구간보다 좁을 때를 위해,
//!    행의 왼쪽 끝과 오른쪽 끝의 짧은 구간이 둘 다 고르고 밝기가 같을 때도 씨앗으로 삼는다(층은 가로로 영상
//!    끝까지 이어지므로 같은 층이 양 끝에 보인다).
//! 3. **배경 번지기**: 씨앗에서 출발해, 씨앗의 밝기 띠(잡음의 3배) 안에 드는 이웃 화소로 번진다.
//!    띠는 씨앗의 것을 그대로 물려주므로 비슷한 밝기를 따라 Cu 안으로 계속 번져 들어가지 않는다.
//!    씨앗 구간보다 좁은 배경은 이렇게 채워진다.
//! 4. **행마다 배경 가리기**: 고른 곳 가운데 그 행의 영상 끝에서 이어지거나 그것과 밝기가 같은 것만 배경이다.
//!    그 밖의 고른 곳은 Cu 안에서 밝기가 비슷한 grain이 길게 이어진 것이므로 Cu로 되돌린다.
//! 5. **경계 맞추기**: 배경을 밝기 기울기가 커지는 동안만 더 넓힌다. 흐려진 경계의 가장 가파른 곳
//!    (경계의 가운데)에서 멈춘다.
//! 6. **Cu 고르기**: 배경이 아닌 화소를 닫고 열어 가는 선을 지운 뒤, grain 무늬가 있는 화소가 가장 많은
//!    덩어리를 고르고, 구멍을 메우고, 윤곽을 따서 안으로 조금 들인 다각형으로 만든다. 무늬 넓이가 그 덩어리의
//!    1/4 이상인 떨어진 덩어리가 더 있으면 구조물이 여럿이다.
//!    윤곽은 **곧은 변 다각형**으로 맞춘다. 대상은 식각한 홈에 도금해 만든 pad·via라서 옆벽이 곧고(수직이거나
//!    한쪽으로 기울고) 윗면·아랫면·턱(pad와 via 사이의 계단)이 평평하기 때문이다. 윤곽을 같은 직선에 놓이는
//!    구간으로 나누고, 구간마다 윤곽의 들쭉날쭉한 가운데를 지나는 직선을 맞추고, 이웃한 직선이 만나는 점을
//!    꼭짓점으로 삼는다. 직선은 안으로 들인 윤곽에 맞추므로 들인 거리는 평균으로 그대로다.
//!    꼭짓점 수는 정하지 않는다. 직사각형·사다리꼴은 4개, T자는 8개, 십자형은 12개쯤이 구간 수대로 나온다.
//!    맞춘 다각형이 찾은 Cu 영역 밖으로 나가거나 영역과 많이 다르면(변이 곧지 않은 범프 등) 맞추지 않고
//!    윤곽을 그대로 쓴다.
//!    그 전에 **배경만큼 어두운 grain이 빠진 자리를 잇는다**([`bridge_dents`]). 대상 구조(사각·사다리꼴·T자·십자)는
//!    어느 가로줄·세로줄로 잘라도 Cu가 한 토막이므로, 양쪽에 Cu가 있는데 사이가 끊긴 줄은 빠진 자리다. 끊긴 길이가
//!    그 줄에서 보이는 Cu의 절반 이하일 때만 잇는다(변의 3분의 1까지). 이은 자리의 밝기가 같은 행의 배경과
//!    구별되면(배경은 가로로 고르다) 그대로 쓰고, 구별되지 않으면 "확인 필요"로 낸다.
//! 7. **무늬 있는 배경 떼어 내기**: 구조물 하나가 영상 안에 다 들어와 있다는 전제에서, 영역이 영상 테두리에
//!    닿았다면 Cu 둘레의 재질이 가로로 고르지 않아(커튼 줄무늬가 진 기판 등) Cu에 붙어 남은 것이다. 그때만
//!    Cu의 두 번째 특징을 쓴다: **grain 조각의 경계는 모든 방향으로 나 있고, 밀링 줄무늬는 한 방향으로만 이어진다.**
//!    창 안의 밝기 기울기를 모아(structure tensor) 가장 약한 방향의 변화가 잡음보다 크고 가장 강한 방향에
//!    견줄 만한 곳만 grain 무늬로 보고, 그 가운데 가장 큰 덩어리로 영역을 줄인다. 줄인 영역이 테두리에서
//!    떨어졌을 때만 쓰고 늘 "확인 필요"로 낸다. 줄여도 테두리에 닿으면 Cu가 정말 영상 끝까지 이어진 것이므로
//!    줄이지 않는다. 테두리에 닿지 않은 영역(배경이 고른 보통 영상)은 이 단계를 거치지 않는다.
//! 8. **자기 점검**: 구조물이 여럿이거나, 배경을 찾지 못했거나, 영역이 영상 테두리에 닿았거나, 줄였거나, 영역 안에
//!    고른 곳이 넓거나, 영역이 깊게 파였으면 "확인 필요"와 사유를 낸다. 파였는지는 "어느 가로줄·세로줄로
//!    잘라도 한 토막이 되게 메운 모양"에 견준다. pad와 via를 쌓은 구조(T자·십자형)는 계단이 져도 가로줄·세로줄마다
//!    Cu가 한 토막이므로 파인 것이 아니고, Cu의 일부를 놓쳐 생긴 홈은 어느 줄에선가 두 토막이 된다.
//!
//! # 한계
//!
//! - 배경이 가로로 고르지 않을 때 7번으로 떼어 낼 수 있는 것은 한 방향 무늬(커튼 줄무늬, 결이 진 층)와
//!   무늬 없는 곳뿐이다. 방향이 고루 퍼진 잔무늬(구멍이 촘촘한 언더필, 알갱이가 보이는 보호층)는 grain 무늬와
//!   구별하지 못해 영역이 테두리까지 퍼진 채 "확인 필요"가 된다.
//! - 7번으로 줄인 영역의 경계는 창 반지름(작업 화소 16부터)까지 Cu 밖으로 나갈 수 있다. 창이 Cu에 걸치기만
//!   해도 무늬로 보이기 때문이다. 줄무늬와 나란한 변(TSV 옆벽)에서는 조금, 줄무늬를 가로지르는 변(pad의 위·아래)과
//!   무늬 없는 좁은 재질(TSV 둘레의 liner)을 낀 변에서는 많이 나간다. 그래서 줄인 결과는 늘 "확인 필요"다.
//! - grain이 창보다 훨씬 크면 무늬 화소가 grain 모서리를 따라 그물처럼만 남아, 줄인 영역이 Cu의 일부에 그친다.
//!   Cu가 영상 끝까지 이어진 영상에서 그 그물이 테두리에서 떨어지면 줄인 쪽을 쓰게 되어 Cu를 많이 놓친다
//!   (정밀도는 유지되고 "확인 필요"다).
//! - 줄무늬가 층 경계를 가로지르는 자리도 창 안에 두 방향의 변화가 있어 무늬로 보인다. 그 띠가 Cu에 붙어 영상
//!   끝까지 이어지면 줄인 영역도 테두리에 닿으므로 줄이지 않는다(7번이 없을 때와 같은 결과).
//! - Cu 구조물에 다른 Cu(배선층 등)가 붙어 영상 끝까지 이어지면 같은 Cu라 가르지 못한다. 영역이 테두리에 닿은 채
//!   "확인 필요"가 된다.
//! - grain 하나가 영상 폭의 1/5보다 넓거나 밝기가 거의 같은 grain이 그만큼 이어지면 고른 곳으로 걸린다.
//!   그 행의 배경과 밝기가 다르면 Cu로 되돌아오지만, 같으면(Cu와 밝기가 겹치는 절연막에 잡음까지 클 때)
//!   그만큼 빠지거나 조각나서 구조물이 여럿으로 보일 수 있다.
//! - Cu 가장자리의 grain이 바로 옆 배경과 밝기가 같으면 그 grain은 빠진다(경계가 보이지 않으므로). 변의
//!   가운데에서 빠진 자리는 6번에서 잇지만, 모서리를 낀 grain은 한쪽에만 Cu가 있어 잇지 못한다(T자·십자의 계단과
//!   구별되지 않는다). 그래서 비스듬한 긴 변이 남으면 "확인 필요"로 낸다(대상 구조에는 그런 변이 없다).
//! - 실제로 Cu가 빠진 홈(옆에서 벌어진 접합면 등)도 이어질 수 있다. 밝기가 배경과 같으면 "확인 필요"다.
//! - Cu가 영상 왼쪽·오른쪽 끝까지 이어진 영상에서는 양 끝의 grain 밝기가 우연히 같은 행에서 그 grain이 빠진다.
//! - barrier가 [`CuRoiParams::inset_px`]보다 두껍게 찍힌 고배율 영상에서는 barrier 안쪽 일부가 영역에 남는다.
//! - 접합면이 처음부터 끝까지 벌어져 위아래 pad가 떨어져 보이면 구조물 둘로 센다.
//!
//! 합성 이미지로 검증했고, 공개된 실제 단면 그림 몇 장으로 눈으로만 확인했다(시험 기준으로 쓰지 않는다).
//! 설정([`CuRoiParams`])의 기본값은 회사 이미지로 확인해야 하는 잠정값이다.

use pg_img::geom::{Polygon, Pt, Segment};
use pg_img::ops::{
    OpError, Outside, largest_component, mask_dilate, mask_erode, simplify_polygon, trace_outline,
};
use pg_img::{Gray8, Mask};

use crate::edit::check_outline;
use crate::types::OutlineStatus;

mod background;
mod blobs;
mod bridge;
mod consts;
mod outline;
mod settings;
#[cfg(test)]
mod tests;
mod texture;
mod tune;

use background::*;
use blobs::*;
use bridge::*;
use consts::*;
use outline::*;
pub use settings::{CuRoiParams, RoiItem};
use texture::*;
pub use tune::{
    TuneReport, TuneSample, TuneStep, mean as mean_overlap, overlap, tune,
};

// 사유 문구. 화면에 그대로 보이므로 처리 결과와 사용자가 할 일만 적는다.
/// 메모리가 모자랄 때.
const NO_MEMORY: &str = "메모리가 모자라 Cu 영역을 찾지 못했습니다. 분석 영역을 직접 정해 주세요.";
/// 영상 자료를 쓸 수 없을 때.
const BAD_IMAGE: &str = "영상이 비어 있거나 너무 커서 Cu 영역을 찾지 못했습니다.";
/// 영상이 너무 작을 때.
const TOO_SMALL: &str = "영상이 너무 작아 Cu 영역을 찾지 못했습니다. 분석 영역을 직접 정해 주세요.";
/// 영상 전체가 고를 때.
const NO_TEXTURE: &str =
    "영상에 grain 무늬가 보이지 않아 Cu 영역을 찾지 못했습니다. 분석 영역을 직접 정해 주세요.";
/// 그 밖에 찾지 못했을 때.
const NOT_FOUND: &str = "Cu 영역을 찾지 못했습니다. 분석 영역을 직접 정해 주세요.";
/// 구조물이 여럿일 때.
const MANY_STRUCTURES: &str =
    "Cu 구조물이 여러 개 보입니다. 구조물이 하나만 보이는 영상을 넣어 주세요.";
/// 배경이 없을 때.
const NO_BACKGROUND: &str =
    "Cu 바깥(배경)을 찾지 못해 영상 전체를 분석 영역으로 잡았습니다. 맞는지 확인해 주세요.";
/// 영역이 영상 테두리에 닿았을 때.
const TOUCHES_BORDER: &str =
    "분석 영역이 영상 가장자리에 닿아 있습니다. Cu 구조물이 영상 안에 다 들어왔는지 확인해 주세요.";
/// 영역 안에 고른 곳이 넓을 때.
const FLAT_INSIDE: &str = "분석 영역 안에 grain 무늬가 뚜렷하지 않은 곳이 넓습니다. Cu가 아닌 곳이 들어갔는지 확인해 주세요.";
/// 영역이 영상 테두리까지 퍼져서 grain 무늬가 있는 부분만 남겼을 때.
const SHRUNK: &str = "분석 영역이 영상 가장자리까지 퍼져서 grain 무늬가 뚜렷한 부분만 남겼습니다. Cu 영역과 맞는지 확인해 주세요.";
/// 이은 자리가 배경과 구별되지 않을 때.
const BRIDGED: &str =
    "배경만큼 어두운 자리를 양옆의 Cu를 이어 채웠습니다. Cu가 맞는지 확인해 주세요.";
/// 비스듬한 변이 남았을 때의 사유.
const SLANTED: &str =
    "윤곽에 비스듬한 변이 있습니다. 모서리의 어두운 grain이 빠지지 않았는지 확인해 주세요.";
/// 영역이 깊게 파였을 때.
const DENTED: &str = "분석 영역이 움푹 파여 있습니다. Cu인데 빠진 곳이 없는지 확인해 주세요.";

/// Cu 자동 ROI 결과.
#[derive(Debug, Clone, PartialEq)]
pub struct CuRoiDetection {
    /// 분석 영역 윤곽(화소 가장자리 좌표, `0..=w`, `0..=h`). 늘 유효한 단순 다각형이다.
    pub outline: Polygon,
    /// `Auto`: 자기 점검 통과. `NeedsConfirm`: 사용자가 눈으로 확인해야 함. `NotFound`: 찾지 못해 영상 전체를 돌려줌.
    pub status: OutlineStatus,
    /// 상태의 사유(한국어 한 줄씩). `Auto`면 비어 있다.
    pub reasons: Vec<String>,
    /// ROI 넓이 / 영상 넓이(0..=1).
    pub coverage: f64,
    /// 영상에 보이는 Cu 구조물(범프·pad·TSV) 수의 추정. 0 = 찾지 못함, 1 = 하나(분석 대상),
    /// 2 이상 = 여럿(이 프로그램은 구조물 하나짜리 영상만 분석하므로 호출자가 '제외'로 다룬다).
    pub structure_count: usize,
}

/// 회색 영상에서 Cu 영역 ROI를 찾는다. 같은 입력이면 늘 같은 결과다.
pub fn detect_cu_roi(gray: &Gray8, params: &CuRoiParams) -> CuRoiDetection {
    match find(gray, params) {
        Ok(found) => found,
        Err(reason) => whole_image(gray.w, gray.h, reason),
    }
}

/// 찾지 못했을 때의 결과: 영상 전체 사각형과 사유.
fn whole_image(w: usize, h: usize, reason: &str) -> CuRoiDetection {
    // 크기가 0인 영상에서도 윤곽이 유효하도록 1x1로 본다.
    CuRoiDetection {
        outline: Polygon::rect(0.0, 0.0, w.max(1) as f64, h.max(1) as f64),
        status: OutlineStatus::NotFound,
        reasons: vec![reason.to_string()],
        coverage: 1.0,
        structure_count: 0,
    }
}

/// ROI를 찾는다. 찾지 못하면 사유를 돌려준다.
fn find(gray: &Gray8, params: &CuRoiParams) -> Result<CuRoiDetection, &'static str> {
    let (w, h) = (gray.w, gray.h);
    let n = w.checked_mul(h).unwrap_or(0);
    if n == 0 || n != gray.data.len() || n > MAX_PIXELS {
        return Err(BAD_IMAGE);
    }
    let p = params.sanitized();

    // 작업 영상.
    let s = work_scale(w, h);
    let (ww, wh) = (w.div_ceil(s), h.div_ceil(s));
    let len = ((p.seed_len_frac * ww as f64).round() as usize).min(ww);
    if len < MIN_WINDOW || wh < 2 * ROW_LAG {
        return Err(TOO_SMALL);
    }
    let mut f = prepare(gray, s).ok_or(NO_MEMORY)?;

    // 배경: 씨앗 → 밝기 띠 안으로 번지기 → 행마다 배경 가리기 → 경계의 가장 가파른 곳까지.
    seed_rows(&mut f, len, &p).ok_or(NO_MEMORY)?;
    let mut queue: Vec<u32> = Vec::new();
    queue.try_reserve_exact(ww * wh).map_err(|_| NO_MEMORY)?;
    grow(&mut f, &mut queue, |f, p, q| {
        f.lo[p] <= f.t[q] && f.t[q] <= f.hi[p]
    });
    f.bg.iter_mut().filter(|v| **v == 4).for_each(|v| *v = 1);
    if !f.bg.contains(&0) {
        return Err(NO_TEXTURE);
    }
    keep_row_background(&mut f);
    let no_background = !f.bg.contains(&1);
    grow(&mut f, &mut queue, |f, p, q| slope2(f, q) > slope2(f, p));
    drop(queue);

    // Cu 후보: 배경이 아닌 화소. 테두리 여백은 뺀다.
    let mut cand = Mask {
        w: ww,
        h: wh,
        data: f.bg.iter().map(|&v| u8::from(v != 1)).collect(),
    };
    let margin = (p.margin_px as usize).div_ceil(s);
    if margin > 0 {
        for y in 0..wh {
            for x in 0..ww {
                let inside = x >= margin
                    && y >= margin
                    && x.saturating_add(margin) < ww
                    && y.saturating_add(margin) < wh;
                if !inside {
                    cand.data[y * ww + x] = 0;
                }
            }
        }
    }
    let (close_r, open_r) = (p.close_px as usize, p.open_px as usize);
    let closed = op(mask_erode(
        &op(mask_dilate(&cand, close_r))?,
        close_r,
        Outside::One,
    ))?;
    let opened = op(mask_dilate(
        &op(mask_erode(&closed, open_r, Outside::One))?,
        open_r,
    ))?;
    drop((cand, closed));
    // Cu 구조물: grain 무늬가 있는 화소가 가장 많은 덩어리. 고르기만 한 덩어리(층의 토막 등)는 Cu가 아니다.
    // 그 덩어리와 무늬 넓이가 비슷한(`count_ratio` 이상) 덩어리가 더 있으면 구조물이 여럿이다.
    let (labels, blobs) = label_blobs(&opened, &f.bg).ok_or(NO_MEMORY)?;
    drop(opened);
    let mut best: Option<usize> = None;
    for (i, b) in blobs.iter().enumerate() {
        if best.is_none_or(|k| (b.textured, b.area) > (blobs[k].textured, blobs[k].area)) {
            best = Some(i);
        }
    }
    let best = best.ok_or(NOT_FOUND)?;
    let need = p.count_ratio * blobs[best].textured as f64;
    let structure_count = blobs
        .iter()
        .filter(|b| b.textured > 0 && b.textured as f64 >= need)
        .count()
        .max(1);
    let main = Mask {
        w: ww,
        h: wh,
        data: labels
            .iter()
            .map(|&l| u8::from(l as usize == best + 1))
            .collect(),
    };
    drop(labels);
    let inset_r = (p.inset_px / s as f64).ceil() as usize;
    let mut shape = shape_of(&main, &f, s, inset_r, (w, h), &p)?;

    // 무늬 있는 배경 떼어 내기. 구조물 하나가 영상 안에 다 들어와 있다는 전제에서, 영역이 영상 테두리에 닿았다면
    // Cu 둘레의 재질이 가로로 고르지 않아(커튼 줄무늬가 진 기판, 결이 진 층) Cu에 붙어 남은 것이다(배경을 하나도
    // 찾지 못해 영상 전체가 남았을 때도 같다). 그때는
    // grain 무늬(경계가 여러 방향으로 고루 난 곳)가 있는 화소만 남기고 그 가운데 가장 큰 덩어리로 줄인다.
    // 구조물은 하나이고 Cu만 grain 무늬를 띠기 때문이다. 넓게 잡느니 줄이고 확인을 청한다.
    let mut shrunk = false;
    if touches_border(&shape.outline, w, h) {
        // 창이 grain보다 작으면 창에 경계가 하나만 들어 무늬가 grain 모서리마다 조각난다. 구조물은 한 덩어리이므로,
        // 창을 두 배씩 키워 가며 무늬 화소의 절반 이상이 한 덩어리로 모이는 가장 작은 창을 쓴다.
        let mut r = TEXTURE_R;
        let piece = loop {
            let texture = grain_texture(&f, p.flat_factor, r).ok_or(NO_MEMORY)?;
            let core = Mask {
                w: ww,
                h: wh,
                data: main
                    .data
                    .iter()
                    .zip(&texture.data)
                    .map(|(&m, &t)| u8::from(m != 0 && t != 0))
                    .collect(),
            };
            drop(texture);
            let piece = op(largest_component(&core))?;
            let gathered = piece.as_ref().is_some_and(|p| 2 * count(p) >= count(&core));
            if gathered || 8 * r > ww.min(wh) {
                break piece;
            }
            r *= 2;
        };
        // 줄인 영역이 테두리에서 떨어졌을 때만 쓴다. 줄여도 테두리에 닿으면 Cu가 정말 영상 끝까지 이어진 것이므로
        // (구조물이 영상에 다 들어오지 않았거나 Cu 배선이 붙어 있다) 줄이지 않고 그대로 확인을 청한다.
        if let Some(piece) = piece
            && let Ok(smaller) = shape_of(&piece, &f, s, inset_r, (w, h), &p)
            && !touches_border(&smaller.outline, w, h)
        {
            shape = smaller;
            shrunk = true;
        }
    }
    // 배경만큼 어두운 grain이 빠진 자리 잇기. 구조물 하나가 영상 안에 다 들어온 보통 영상에서만 한다.
    let dented = (shape.roi_px as f64) < p.solidity_min * shape.ortho_px as f64;
    let mut unsure = false;
    if p.bridge_dark
        && structure_count == 1
        && !shrunk
        && !touches_border(&shape.outline, w, h)
        && let Some((filled, ask)) = bridge_dents(&main, &f, p.bridge_max_gap)?
        && let Ok(whole) = shape_of(&filled, &f, s, inset_r, (w, h), &p)
        && !touches_border(&whole.outline, w, h)
    {
        shape = whole;
        unsure = ask;
    }
    drop((main, f));
    let Shape {
        outline,
        roi_px,
        flat_px,
        ortho_px,
    } = shape;
    let (wf, hf) = (w as f64, h as f64);
    let coverage = (outline.area() / (wf * hf)).clamp(0.0, 1.0);

    // 자기 점검. 하나라도 걸리면 사용자가 눈으로 확인하게 한다.
    let touches_border = touches_border(&outline, w, h);
    let checks = [
        (structure_count >= 2, MANY_STRUCTURES),
        (no_background && !shrunk, NO_BACKGROUND),
        (touches_border && !no_background, TOUCHES_BORDER),
        (shrunk, SHRUNK),
        (
            flat_px as f64 >= p.flat_inside_ratio * roi_px as f64,
            FLAT_INSIDE,
        ),
        (
            dented || (roi_px as f64) < p.solidity_min * ortho_px as f64,
            DENTED,
        ),
        (unsure, BRIDGED),
        (
            has_slanted_side(
                &outline,
                p.fit_min_side * (inset_r as f64).max(FIT_TOL_MIN) * s as f64,
            ),
            SLANTED,
        ),
    ];
    let reasons: Vec<String> = checks
        .iter()
        .filter(|c| c.0)
        .map(|c| c.1.to_string())
        .collect();
    let status = if reasons.is_empty() {
        OutlineStatus::Auto
    } else {
        OutlineStatus::NeedsConfirm
    };
    Ok(CuRoiDetection {
        outline,
        status,
        reasons,
        coverage,
        structure_count,
    })
}
