//! 측정: ASTM E112·E1382 절편법(가로·세로 시험선), grain별 ECD, 접합면 지표 BIF·GPD.
//!
//! 번호 지도(`Labels`)와 영역 마스크(`Mask`)만 받아 계획서(`docs/SPEC.md`)의 "절편 세는 방법"과
//! "접합면 지표"를 화소 격자 위의 계산으로 옮긴다. 외부 crate 없이 표준 라이브러리만 쓴다.
//!
//! # 공통 약속
//!
//! - 좌표는 `pg_img`와 같다. 화소 `(x, y)`는 정사각형 `[x, x+1) x [y, y+1)`이고 `y`는 아래로 커진다.
//!   "화소 가장자리 좌표"는 이 좌표계의 값이다(예: `x = 5`는 4번 열과 5번 열 사이의 선).
//! - `Labels`에서 0은 영역 밖이고 grain 번호는 1부터다. 영역 안에 0이 있으면 오류를 돌려준다.
//! - `Mask`는 0이 아니면 "안"으로 본다(약속은 0 또는 1).
//! - 길이는 [`Scale`]로 nm로 바꾼다. 가로 길이 = 화소 수 x `px_w_nm`, 세로 길이 = 화소 수 x `px_h_nm`,
//!   넓이 = 화소 수 x `px_w_nm` x `px_h_nm`. CASE 2의 관찰각과 장비에 따른 세로 보정은 호출자가 `px_h_nm`에
//!   미리 곱해 넘긴다. 이 crate는 보정을 더 곱하지 않는다.
//! - 결과는 결정적이다. 스레드를 쓰지 않고, 개수는 정수로 더하며, 실수 합은 번호 오름차순으로 더한다.
//! - 잘못된 입력(크기 0, 크기 불일치, 범위 밖 매개변수)에는 panic하지 않고 [`MeasureError`]를 돌려준다.
//!
//! # 쓰는 순서
//!
//! 1. [`test_lines`]로 영역에 그을 가로선·세로선을 고정된 순서로 얻는다.
//! 2. [`intercepts`]로 절편을 세어 방향별·합친 평균 절편 길이와 시험선별 기록을 얻는다.
//! 3. [`ecd`]로 grain별 넓이·ECD와 평균 ECD를 얻는다.
//! 4. 접합 쌍이면 [`split_mask_at_line`]으로 위·아래 마스크를 만들어 pad마다 1~3을 하고,
//!    [`bond_metrics`]로 BIF·GPD를 얻는다(자르기 전의 번호 지도를 준다). 번호 지도는 자르지 않아도
//!    영역을 pad 마스크로 주면 접합면에서 나눈 값이 나온다. 화면에 그릴 때처럼 위·아래 조각의 번호가
//!    달라야 하면 [`cut_labels_at_line`]을 쓴다. void 표시 지도가 있으면 [`bond_metrics_with_voids`]로
//!    IVL도 얻고, [`void_blobs`]로 void마다 위치·폭·두께·넓이를 잰다.
//! 5. 수동 비교는 사람이 센 경계 수를 [`compare_manual`]에 넣는다.
//!
//! # cut 마스크
//!
//! 절편과 ECD의 가장자리 규칙은 "Cu가 이어지는데 잘린 곳"에만 쓴다. 영상 테두리는 자동으로 그렇게 보고,
//! 분석 영역 선이 Cu를 자른 곳은 호출자가 영역 **밖** 화소에 표시한 cut 마스크로 알려 준다
//! (예: 사용자가 pad 윤곽을 안쪽으로 끌어 Cu를 잘랐다면 잘린 쪽의 바로 바깥 화소들).
//! 옆벽, pad 윗면·아랫면, 접합면처럼 Cu가 실제로 끝나는 곳은 표시하지 않는다.
//!
//! ```
//! use pg_img::{Labels, Mask};
//! use pg_measure::{DEFAULT_MIN_RUN_PX, Dir, Scale, ecd, intercepts, test_lines};
//!
//! // 폭 12, 높이 8인 pad가 16 x 12 영상 가운데에 있고, 폭 3화소인 세로 줄무늬 grain 4개가 있다.
//! let (w, h) = (16, 12);
//! let mut labels = Labels::new(w, h);
//! let mut region = Mask::new(w, h);
//! for y in 2..10 {
//!     for x in 2..14 {
//!         region.set(x, y, 1);
//!         labels.set(x, y, 1 + ((x - 2) / 3) as u32);
//!     }
//! }
//! let scale = Scale { px_w_nm: 2.5, px_h_nm: 4.0 };
//! let mut lines = test_lines(&region, Dir::Horizontal, 64);
//! lines.extend(test_lines(&region, Dir::Vertical, 64));
//! let r = intercepts(&labels, &region, None, &scale, &lines, DEFAULT_MIN_RUN_PX).unwrap();
//! // 가로선: 길이 12화소에 경계 3개 -> 절편 4개 -> 평균 3화소 = 7.5 nm
//! assert_eq!(r.horizontal.mean_nm, Some(7.5));
//! // 세로선: 길이 8화소에 경계 0개 -> 절편 1개 -> 평균 8화소 = 32 nm
//! assert_eq!(r.vertical.mean_nm, Some(32.0));
//! assert_eq!(r.mean_nm, Some(19.75));
//!
//! let e = ecd(&labels, &region, None, &scale).unwrap();
//! assert_eq!(e.uncut_count, 4);
//! assert_eq!(e.grains[0].area_px, 24);
//! ```

mod bond;
mod check;
mod ecd;
mod error;
mod index;
mod intercept;
mod lines;
mod manual;
mod scale;
mod voids;

pub use voids::{VoidBlob, VoidGrade, VoidSummary, summarize_voids, void_blobs};

pub use bond::{
    BondLine, BondMetrics, Bridge, CutLabels, CutPiece, DEFAULT_MIN_BRIDGE_NM, MIN_BRIDGE_PX, Side,
    StraddleGrain, bond_metrics, bond_metrics_with_voids, cut_labels_at_line, min_bridge_width_nm,
    split_mask_at_line, void_class,
};
pub use ecd::{EcdResult, GrainRecord, ecd};
pub use error::MeasureError;
pub use intercept::{
    DEFAULT_MIN_RUN_PX, DirIntercepts, EndKind, InterceptResult, LineRecord, Piece, RunRecord,
    intercepts,
};
pub use lines::{DEFAULT_LINES_PER_DIR, Dir, LINE_MARGIN_PX, TestLine, test_lines};
pub use manual::{ManualComparison, ManualCount, ManualDir, compare_manual};
pub use scale::Scale;
