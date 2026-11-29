//! 분석 영역 찾기: Cu pad 바깥 윤곽과 접합선을 자동으로 찾고, 사용자 수정(꼭짓점·접합선)을 검사한다.
//!
//! 외부 crate 없이 표준 라이브러리와 이 작업 공간의 crate(`pg_base`, `pg_img`)만 쓴다.
//!
//! # 쓰는 법
//!
//! ```
//! use pg_img::Gray8;
//! use pg_pad::{detect_pad, regions, cd_width, cd_check, CdRule, PadParams, CD_TOLERANCE_DEFAULT};
//!
//! // 어두운 절연막 위에 grain마다 밝기가 다른 사각형 pad 하나.
//! let (w, h) = (240usize, 160usize);
//! let mut img = Gray8::filled(w, h, 40);
//! for y in 50..120 {
//!     for x in 60..180 {
//!         img.set(x, y, 90 + (((x / 17) * 61 + (y / 13) * 37) % 130) as u8);
//!     }
//! }
//! let det = detect_pad(&img, &PadParams::default(), None);
//! // 윤곽(시계 방향 다각형)과 상태. 자동으로 찾은 것이 틀릴 수 있으므로 상태와 사유를 함께 본다.
//! assert!(det.outline.pts.len() >= 4);
//! let bond = det.bond.best_line();
//! let masks = regions(&det.outline, bond.as_ref(), w, h).unwrap();
//! assert_eq!(masks.all.get(120, 85), 1);
//! // CD 검사: 잰 폭(화소) x 화소 크기(nm)를 CD(nm)와 견준다.
//! if let Some(width) = cd_width(&det.outline, bond.as_ref(), &CdRule::default()) {
//!     let check = cd_check(width.width_px, 4.0, 480.0, CD_TOLERANCE_DEFAULT).unwrap();
//!     assert!(!check.mismatch);
//! }
//! ```
//!
//! # 찾는 순서
//!
//! 1. **거친 옆벽**: 세로로 평균한 가로 밝기 차를 행마다 영상 바깥에서 안으로 훑어 처음 만나는 "계단"을
//!    후보점으로 삼는다(양쪽 밝기가 같은 좁은 줄 = 커튼 줄무늬는 건너뛴다). 후보점들에서 가장 많은 점이
//!    지지하는 직선을 한쪽에 최대 두 개(위 pad, 아래 pad) 뽑는다. 옆벽에 어두운 grain이 붙어 벽이 안 보이는
//!    행은 직선 밖의 점이 되어 버려진다.
//! 2. **윗면·아랫면**: 옆벽 사이의 열을 띠로 나눠 세로 밝기 윤곽을 만들고, 띠 사이의 밝기 흩어짐이 시작되는
//!    높이를 찾는다(Cu 안은 grain마다 밝기가 다르고 그 바깥은 가로로 고르다는 성질만 쓴다. 그래서 보호층의
//!    평균 밝기가 Cu와 같아도, 위아래에 영상 폭 전체에 걸친 다른 층이 있어도 된다). 찾은 높이가 옆벽이
//!    끝나는 높이와 맞지 않으면 옆벽이 끝나는 높이 둘레의 좁은 창에서 다시 찾는다. 끝으로 면에 경계 모형
//!    (6번)을 맞춰 Cu 면을 고친다. 고친 자리는 다음 둘 가운데 하나일 때만 받는다: Cu 면이 처음 찾은 면에서
//!    1.5화소 안이거나, 띠(barrier나 면 바깥의 가는 선)의 바깥 면이 처음 찾은 면과 1화소 안에서 겹친다.
//! 3. **옆벽 모형**: 원본 해상도에서 벽을 따라 띠마다 벽 위치(점)를 재고, 이상점에 강한 맞춤으로 벽이
//!    직선 하나인지, 한 높이에서 꺾이거나 어긋나는 두 직선(위 pad와 아래 pad)인지 정한다.
//! 4. **접합선**: pad 왼쪽·오른쪽 절연막 창에서 가는 가로 선을 따로 찾아 직선 하나로 잇는다.
//!    옆벽이 꺾이거나 어긋나는 높이와 맞는 선만 자동으로 확정한다. 옆벽에 꺾이는 곳이 없거나 선이 여럿이면
//!    후보만 주고 상태를 낮춘다([`BondStatus`]). 밝기가 계단처럼 바뀌는 층 경계는 접합선으로 보지 않는다.
//! 5. **유형**: 옆벽의 꺾임, 절연막의 가는 선, 윗면 높이에서 양옆 밝기가 계단처럼 바뀌는지(보호층),
//!    사다리꼴의 방향으로 단독/접합 쌍을 정하고 근거와 신뢰도를 낸다.
//! 6. **옆벽 다듬기(경계 모형 맞춤)**: pad 부분(위·아래·단독)마다 3번의 점으로 직선을 맞춰 기준선으로 삼고,
//!    벽을 따라 나눈 띠마다 벽을 가로지르는 밝기 윤곽을 만들어 경계 모형을 맞춘다. 모형은 "고른 바깥(절연막)
//!    → 모든 띠에 같은 밝기의 얇은 띠(barrier, 두께 0이면 없음) → 띠마다 밝기가 다른 Cu"를 하나의 흐림으로
//!    번지게 한 것이고, 찾는 값은 Cu 면의 자리·기울기, 띠의 두께, 흐림이다. Cu 면은 barrier의 안쪽 면이다.
//!    - 띠로 인정하는 조건: 띠를 넣어 남은 차이의 제곱합이 15% 넘게 줄고, 띠의 밝기가 쓴 구간의 절반 이상에서
//!      그 안쪽 Cu와 구별되며(남은 차이 RMS의 3배 이상), 두께가 찾는 한계에 붙지 않는다.
//!    - Cu 면이 정해졌는지: Cu 면을 1화소 옮기고 두께·흐림·띠 밝기를 다시 맞췄을 때 남은 제곱합이 잡음 분산의
//!      60배 넘게 느는지로 본다. 벽을 따라 grain이 하나뿐이고 barrier가 흐림에 묻히면 정해지지 않는다.
//!    - 정해지지 않은 벽은 다른 벽(같은 pad 먼저)에서 정해진 띠의 두께·흐림·밝기를 받아 자리만 다시 맞춘다.
//!      받을 벽이 없거나 받아도 정해지지 않으면 "확인 필요"다.
//!    - 정해진 벽이라도, 다른 벽 둘 이상이 서로 같은 띠를 쟀는데 이 벽만 두께나 밝기가 크게 다르면 받은 값으로
//!      다시 맞춘다. 한 벽만 뚜렷한 띠를 쟀고 같은 부호의 띠를 잰 다른 벽·barrier 쪽 면이 없으면(벽과 나란한
//!      grain 경계를 띠로 본 경우) 자리는 두고 "확인 필요"로 낮춘다.
//!
//!    윤곽은 barrier가 섞인 화소가 들어오지 않게 [`PadParams::outline_inset_px`]만큼 안으로 들인다.
//! 7. **자기 점검**: 맞춤 잔차, 벽 위치의 흔들림, 벽이 보이지 않는 높이(띠를 잰 벽은 띠의 바깥 면과 Cu 면
//!    사이에 잡힌 점도 벽을 받치는 것으로 친다), 좌우 범위, 크기, 영상 테두리, 옆벽 바깥의 고름, 아랫면 아래
//!    (접합 쌍은 윗면 위도)가 Cu처럼 고르지 않은지, 접합선·유형의 확정 여부를 보고 "확인 필요"와 사유를 낸다.
//!    윤곽이 영상 테두리에 닿았거나 벽을 한쪽만 찾았거나 면 너머로 Cu가 이어지거나 윤곽을 만들지 못했으면
//!    유형도 "확인 필요"다. 접합선은 찾은 선의 세기가 그 자리의 위아래 밝기 계단보다 클 때만 자동으로 확정한다.
//!
//! 합성 이미지로만 검증했다. 설정([`PadParams`])의 기본값과 판정 규칙은 회사 이미지로 확인해야 하는 잠정값이다.

mod bond;
mod bond_roi;
mod ctx;
mod roi;
mod detect;
mod edgefit;
mod edit;
mod error;
mod json;
mod profile;
mod regions;
mod robust;
mod types;
mod voids;
mod wallfit;
mod walls;

pub use bond_roi::{RoiBondDetection, detect_bond_in_roi};
pub use roi::{
    CuRoiDetection, CuRoiParams, RoiItem, TuneReport, TuneSample, TuneStep, detect_cu_roi,
    mean_overlap, overlap, tune,
};
pub use detect::detect_pad;
pub use voids::{BondVoidDetection, BondVoidParams, detect_bond_voids, void_grade};
pub use edit::{check_outline, insert_vertex, move_bond_line, move_vertex, remove_vertex};
pub use error::{OutlineIssue, PadError};
pub use json::{detection_to_json, outline_from_json, outline_to_json};
pub use regions::{
    CD_TOLERANCE_DEFAULT, CdCheck, CdPad, CdRule, PadWidth, Regions, cd_check, cd_width,
    pad_width_at, regions, regions_with_cuts,
};
pub use types::{
    BondLine, BondStatus, Confidence, Corner, DebugInfo, EdgeMethod, FaceFit, OutlineStatus,
    PadDetection, PadKind, PadParams, PadPart, Side, VertexRole, WallFit,
};
