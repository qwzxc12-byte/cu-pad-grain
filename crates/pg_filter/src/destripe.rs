//! 커튼 줄무늬 줄이기.
//!
//! FIB 단면의 커튼(curtaining)은 밀링 방향을 따라 세로로 길게 이어지는 가는 밝기 줄무늬다.
//! 여기서는 "폭이 좁고(`max_stripe_width` 이하) 세로로 길게(`min_stripe_length` 이상) 이어지는 밝기 성분"을
//! 추정해 원본에서 뺀다. 추정 방법은 [`DestripeMethod`]로 고른다.
//!
//! # 고치는 범위
//!
//! 열마다 mask 안에서 위아래로 이어진 구간을 찾는다. 길이가 `min_stripe_length`보다 짧은 구간은 줄무늬인지
//! 알 수 없으므로 고치지 않는다. 나머지 화소가 "고칠 화소"다. 아래의 세로 창은 이 세로 구간 안에서만,
//! 가로 창은 고칠 화소가 옆으로 이어진 구간 안에서만 값을 모은다(mask 밖 화소는 추정에 쓰지 않는다).
//!
//! # 중앙값 방식([`DestripeMethod::Median`], 기본)
//!
//! 중앙값은 계단(grain 경계)을 그대로 통과시키고 창의 절반보다 좁은 것만 걸러 낸다. 이 성질을 가로·세로로 쓴다.
//! "긴 세로 창"은 길이 `2 * min_stripe_length - 1`행이고, 구간 끝을 다루는 법이 두 가지다.
//!
//! - **민 창**: 화소를 가운데에 두되 구간 끝에서는 길이를 유지한 채 구간 안쪽으로 밀어 넣는다(구간이 창보다 짧으면
//!   구간 전체). 서로 다른 행 `min_stripe_length`개가 같아야 과반이 되므로 짧은 무늬에 속지 않는다.
//!   대신 구간 끝 가까이에서는 줄무늬가 어디서 시작하는지 가리지 못한다.
//! - **접은 창**: 화소를 늘 가운데에 두고, 구간 밖으로 나간 부분은 구간 끝에서 거울처럼 접어(끝 화소 포함)
//!   구간 안의 값으로 채운다. 줄무늬가 시작하고 끝나는 자리를 그대로 가려낸다. 대신 끝 가까운 행이 두 번 들어가
//!   구간 끝에 붙은 짧은 무늬에 속기 쉽다.
//!
//! 1. **잡음 줄이기**: 원본의 세로 중앙값 두 가지를 구한다. 짧은 세로 창(길이 `min(min_stripe_length / 8 | 1, 17)`행,
//!    화소가 가운데, 구간 밖은 잘라 냄)의 중앙값 `A`와 긴 세로 창(민 창)의 중앙값 `V`. `V`는 잡음이 훨씬 적지만 그 열의
//!    위아래에 밝기가 다른 grain이 있으면 다른 grain의 밝기가 될 수 있다. 그래서 `|V - A| <= 3 DN`이면 `D = V`,
//!    아니면 `D = A`로 둔다. 다음 단계의 가로 중앙값이 잡음에 끌려가 줄무늬를 덜 지우거나 곧은 세로 경계를
//!    깎는 것을 줄이려는 것이다.
//! 2. **가로 바탕 빼기**: 가로 창(`x ± max_stripe_width`, 구간 밖은 잘라 냄)에서 구한 `D`의 중앙값 `L`을 빼
//!    `H = D - L`로 둔다. 넓은 grain과 그 경계는 `L`에 그대로 들어가 `H`에서 사라지고, 폭이 `max_stripe_width`
//!    이하인 것만 남는다.
//! 3. **세로로 모으기**: `H`의 긴 세로 중앙값을 민 창과 접은 창으로 각각 구한다. 둘의 부호가 같으면 절댓값이 작은 쪽을,
//!    부호가 다르거나 한쪽이 0이면 0을 줄무늬 추정값 `S`로 삼는다. 같은 열에서 `min_stripe_length`행 이상 이어지는
//!    것만 `S`에 남고, 줄무늬가 구간 중간에서 시작하거나 끝나면 그 자리까지만 보정한다.
//! 4. **빼기**: `출력 = clamp(원본 - round(strength * S), 0, 255)`.
//!
//! # 박스 평균 방식([`DestripeMethod::BoxMean`])
//!
//! 비교용으로 남겨 둔 단순한 선형 방식이다. 세로 창(길이 `min_stripe_length | 1`행, 구간 끝에서는 안쪽으로 밀어 넣음)의
//! 평균 `V`에서 가로 창(`x ± max_stripe_width`)의 평균을 뺀 것을 줄무늬로 본다. 영상 안쪽에서는
//! "가로 고역 성분을 세로로 평균한 것"과 같다. 줄무늬를 덜 지우고, grain 경계 둘레에 가짜 띠를 만든다(아래 표).
//!
//! # 정수 반올림 규칙
//!
//! - 중앙값은 창의 값을 정렬했을 때 `(개수 - 1) / 2`번째(0부터, 짝수 개면 아래쪽 가운데) 값이다. 중앙값 방식의
//!   중간값은 모두 DN 단위 정수다.
//! - 평균은 1/256 DN 단위 정수로 다루고 `floor((2 * 합 + 개수) / (2 * 개수))`(0.5 이상 올림)로 정한다.
//! - `strength`는 `k = round(strength * 256)`(0~256)으로 바꾸고, 보정량은 `floor((k * S + 128) / 256)` DN이다
//!   (`S`가 DN 단위일 때. 0.5 DN 이상이면 올림).
//! - 부동소수 연산은 `strength`를 `k`로 바꾸는 한 번뿐이고 한 스레드로 돌므로 결과는 어느 PC에서나 같다.
//!
//! # 합성 영상에서 잰 효과와 부작용
//!
//! `tests/destripe_synthetic.rs`가 재서 출력하는 값이다. 영상은 640x400, 잡음 표준편차 6 DN이고, 줄무늬는 폭 2~12 px,
//! 진폭 5~25 DN, 세로로 30%까지 천천히 변하며 서로 13열 넘게 떨어져 있다. 매개변수는 기본값(세기 1, 폭 12, 길이 128)이다.
//!
//! - "잔류": 줄무늬 없는 영상과의 RMS 차이가 제거 전의 몇 %로 남는지.
//! - "세로 경계 대비": 가로로 이웃한 두 grain의 밝기 차가 줄무늬 없는 영상의 몇 %로 남는지.
//!   앞의 값은 경계에 붙은 두 화소, 뒤의 값은 경계에서 양쪽으로 3 px 떨어진 두 화소에서 잰 것이다.
//!
//! | 장면 | 잰 것 | Median | BoxMean |
//! |---|---|---|---|
//! | 다각형 grain(한 변 약 70 px) + 줄무늬 16개 | 잔류 | 22% (8.13 → 1.81 DN) | 66% (→ 5.34 DN) |
//! | | 세로 경계 대비 | 99.4% / 98.2% | 94.0% / 88.1% |
//! | | 가로 경계 대비(붙은 화소) | 100.0% | 100.0% |
//! | 같은 장면, 잡음 2 DN | 잔류 | 14% | 65% |
//! | 다각형 grain, 줄무늬 없음 | 영상이 바뀐 양(RMS) | 0.55 DN | 2.84 DN |
//! | 높이 전체에 걸친 곧은 세로 경계(밝기 차 40~60 DN), 줄무늬 없음 | 세로 경계 대비 | 94.6% / 99.5% | 4.1% / 28.2% |
//! | 같은 경계, 밝기 차 8~14 DN | 세로 경계 대비 | 75.0% / 97.7% | 3.5% / 28.9% |
//! | 같은 경계(8~14 DN), 잡음 2 DN | 세로 경계 대비 | 100.0% / 100.0% | 1.6% / 28.9% |
//! | 곧은 세로 경계(40~60 DN) + 경계에서 떨어진 줄무늬 12개 | 잔류 | 14% | 112% |
//! | 세로에서 3도 기운 긴 경계, 줄무늬 없음 | 세로 경계 대비 | 99.9% / 99.7% | 88.4% / 35.2% |
//! | 3도 기운 긴 경계 + 줄무늬 12개(경계 가까이 놓일 수 있음) | 잔류 | 48% | 107% |
//! | 줄무늬를 아무 데나 16개 / 60개(겹치거나 붙음) | 잔류 | 35% / 60% | 69% / 64% |
//! | pad mask 안(높이 320행) + 줄무늬 16개 | 잔류 | 22% | 64% |
//! | 폭 6 px, +40 DN 세로 띠. 길이 400 / 200 / 100 / 50행 | 띠의 대비가 남는 비율 | 0% / 7% / 94% / 95% | 24% / 36% / 49% / 71% |
//! | 같은 띠. 길이 200 / 100 / 50행 | 띠가 없는 위아래 행의 같은 열이 바뀐 양(평균) | -1.6 / -1.0 / -1.9 DN | -8.3 / -3.1 / -2.5 DN |
//!
//! 중앙값 방식의 부작용은 pad 높이 전체에 걸친 **곧은** 세로 경계에서 가장 크다. 잡음 6 DN일 때 경계에 붙은 두 화소의
//! 밝기 차가 약 3 DN 줄어든다(밝기 차 40~60 DN이면 5%, 8~14 DN이면 25%). 3 px 떨어진 곳에서는 약 0.3 DN이고,
//! 잡음이 2 DN이면 재지지 않을 만큼 작다. 경계가 3도만 기울어도 줄어들지 않는다. 박스 평균 방식은 같은 경계를
//! 경계 옆에서 96% 지우고(가로 창 폭만큼 뭉갠다) 줄무늬가 없는 영상도 2.84 DN 바꾸므로 기본값으로 쓰지 않았다.
//!
//! # 알려진 한계
//!
//! - 폭이 `max_stripe_width` 이하이고 세로 길이가 `min_stripe_length` 이상인 세로 띠(예: 세로로 선 얇은 쌍정)는
//!   줄무늬와 구분할 수 없어 함께 지워진다(표의 세로 띠 줄). 띠를 지키려면 `max_stripe_width`를 줄이거나
//!   `min_stripe_length`를 늘린다. 문턱보다 짧은 띠는 남지만 대비가 5~6% 줄고, 띠의 위아래 같은 열이
//!   1~2 DN 함께 바뀐다(밝은 띠면 어두워진다).
//! - 줄무늬가 `max_stripe_width`보다 넓거나, 여러 줄무늬가 붙어 가로 창의 절반 넘게 차지하면 덜 지워진다
//!   (아무 데나 60개 놓으면 잔류 60%).
//! - 세로에 가까운 긴 grain 경계에 바짝 붙은 줄무늬(경계까지 `max_stripe_width` 이내)는, 밝기가 두 grain 사이에
//!   있으면 가로 중앙값이 줄무늬 값을 바탕으로 잡아 지워지지 않는다(곧은 경계에서 3열 떨어진 폭 8 줄무늬: 잔류 102%,
//!   40열 떨어지면 17%).
//! - 줄무늬가 구간의 위아래 끝에서 `min_stripe_length / 2`행 안쪽에서 시작하면(또는 끝나면) 끝까지 이어진 것으로
//!   보고 끝까지 보정한다. 끝 가까이에서는 세로로 변하는 줄무늬의 추정값도 조금 늦게 따라간다.
//! - 실제 FIB 영상으로는 확인하지 못했다(합성 영상만). 기본 매개변수는 실제 영상에서 다시 맞춰야 한다.

use crate::{FilterError, check_image, check_same_size, try_vec};
use pg_img::{Gray8, Mask};

/// `max_stripe_width`로 줄 수 있는 가장 큰 값(화소).
pub const MAX_STRIPE_WIDTH: u32 = 255;
/// `min_stripe_length`로 줄 수 있는 가장 큰 값(화소).
pub const MAX_STRIPE_LENGTH: u32 = 65_535;
/// 중앙값 방식 1단계(잡음 줄이기)의 짧은 세로 창이 가질 수 있는 가장 긴 길이(행).
const MAX_PRE_WINDOW: usize = 17;
/// 중앙값 방식 1단계에서 긴 세로 중앙값을 믿는 한계: 짧은 세로 중앙값과의 차가 이 값(DN) 이하일 때만 쓴다.
const LEVEL_TOLERANCE: u16 = 3;

/// 줄무늬 성분을 추정하는 방법.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum DestripeMethod {
    /// 세로·가로 중앙값으로 추정한다(모듈 문서의 "중앙값 방식"). grain 경계를 지키며 줄무늬만 고른다(기본).
    #[default]
    Median,
    /// 세로·가로 박스 평균으로 추정한다. 선형이고 단순하지만 줄무늬가 더 남고 grain 경계 둘레에 가짜 띠가 생긴다.
    BoxMean,
}

/// [`reduce_vertical_stripes`]의 설정.
#[derive(Debug, Clone, PartialEq)]
pub struct DestripeParams {
    /// 줄이는 세기. 0이면 그대로 두고 1이면 추정한 줄무늬를 모두 뺀다. 0 이상 1 이하.
    pub strength: f32,
    /// 줄무늬로 볼 가장 넓은 폭(화소). 1~[`MAX_STRIPE_WIDTH`]. 가로 창은 `2 * max_stripe_width + 1`이다.
    pub max_stripe_width: u32,
    /// 줄무늬로 볼 가장 짧은 세로 길이(화소). 1~[`MAX_STRIPE_LENGTH`].
    pub min_stripe_length: u32,
    /// 추정 방법.
    pub method: DestripeMethod,
}

impl Default for DestripeParams {
    /// 세기 1, 폭 12 px 이하, 길이 128 px 이상, 중앙값 방식.
    fn default() -> Self {
        DestripeParams {
            strength: 1.0,
            max_stripe_width: 12,
            min_stripe_length: 128,
            method: DestripeMethod::Median,
        }
    }
}

/// 세로 커튼 줄무늬를 줄인 영상을 돌려준다.
///
/// 받는 것
/// - `src`: 8비트 회색 영상. 줄무늬는 세로(위아래) 방향이어야 한다.
/// - `mask`: 줄무늬를 추정하고 고칠 영역(예: pad 안). `None`이면 영상 전체다. 0이 아닌 화소가 "안"이다.
///   mask 밖 화소는 추정에 쓰지 않고 고치지도 않는다.
/// - `params`: 세기와 줄무늬 크기 범위, 추정 방법([`DestripeParams`]).
///
/// 돌려주는 것
/// - `src`와 크기가 같은 영상. mask 밖 화소와, mask 안에서 세로로 이어진 길이가 `min_stripe_length`보다 짧은
///   구간의 화소는 `src`와 같다. 계산 순서와 반올림 규칙은 모듈 문서에 있다.
/// - 영상이 비었거나, mask 크기가 다르거나, 설정값이 범위를 벗어나면 [`FilterError`].
///
/// 결과는 결정적이다(정수 연산, 한 스레드). 메모리는 영상의 약 4배를 쓴다.
pub fn reduce_vertical_stripes(
    src: &Gray8,
    mask: Option<&Mask>,
    params: &DestripeParams,
) -> Result<Gray8, FilterError> {
    check_image(src)?;
    if let Some(m) = mask {
        check_image(m)?;
        check_same_size(src, m)?;
    }
    if !(params.strength.is_finite() && (0.0..=1.0).contains(&params.strength)) {
        return Err(FilterError::BadParam {
            name: "strength",
            reason: format!("0 이상 1 이하여야 합니다(받은 값 {}).", params.strength),
        });
    }
    if params.max_stripe_width == 0 || params.max_stripe_width > MAX_STRIPE_WIDTH {
        return Err(FilterError::BadParam {
            name: "max_stripe_width",
            reason: format!(
                "1 이상 {MAX_STRIPE_WIDTH} 이하여야 합니다(받은 값 {}).",
                params.max_stripe_width
            ),
        });
    }
    if params.min_stripe_length == 0 || params.min_stripe_length > MAX_STRIPE_LENGTH {
        return Err(FilterError::BadParam {
            name: "min_stripe_length",
            reason: format!(
                "1 이상 {MAX_STRIPE_LENGTH} 이하여야 합니다(받은 값 {}).",
                params.min_stripe_length
            ),
        });
    }
    let strength_q8 = (params.strength * 256.0).round() as i32;
    let half_width = params.max_stripe_width as usize;
    let min_len = params.min_stripe_length as usize;
    let valid = fixable_pixels(src, mask, min_len)?;
    match params.method {
        DestripeMethod::Median => run_median(src, &valid, strength_q8, half_width, min_len),
        DestripeMethod::BoxMean => run_box_mean(src, &valid, strength_q8, half_width, min_len),
    }
}

/// "고칠 화소" 지도(1이면 고친다): mask 안이고, 세로로 이어진 구간의 길이가 `min_len` 이상인 화소.
fn fixable_pixels(
    src: &Gray8,
    mask: Option<&Mask>,
    min_len: usize,
) -> Result<Vec<u8>, FilterError> {
    let (w, h) = (src.w, src.h);
    let mut valid = try_vec(src.data.len(), 1u8)?;
    if let Some(m) = mask {
        for (v, &m) in valid.iter_mut().zip(&m.data) {
            *v = u8::from(m != 0);
        }
    }
    for x in 0..w {
        let mut y = 0;
        while y < h {
            if valid[y * w + x] == 0 {
                y += 1;
                continue;
            }
            let a = y;
            while y < h && valid[y * w + x] != 0 {
                y += 1;
            }
            if y - a < min_len {
                for yy in a..y {
                    valid[yy * w + x] = 0;
                }
            }
        }
    }
    Ok(valid)
}

/// 열 `x`에서 고칠 화소가 위아래로 이어진 구간 `[a, b)`마다 `f(a, b)`를 부른다.
fn for_each_column_run(
    valid: &[u8],
    w: usize,
    h: usize,
    x: usize,
    mut f: impl FnMut(usize, usize),
) {
    let mut y = 0;
    while y < h {
        if valid[y * w + x] == 0 {
            y += 1;
            continue;
        }
        let a = y;
        while y < h && valid[y * w + x] != 0 {
            y += 1;
        }
        f(a, y);
    }
}

/// 행 하나에서 고칠 화소가 옆으로 이어진 구간 `[l, r)`마다 `f(l, r)`를 부른다.
fn for_each_row_run(valid_row: &[u8], mut f: impl FnMut(usize, usize)) {
    let w = valid_row.len();
    let mut x = 0;
    while x < w {
        if valid_row[x] == 0 {
            x += 1;
            continue;
        }
        let l = x;
        while x < w && valid_row[x] != 0 {
            x += 1;
        }
        f(l, x);
    }
}

/// 히스토그램 칸 수. `H + 255`(0~510)까지 담는다.
const BINS: usize = 512;

/// 굴리는 중앙값 창: 값(0~511)의 히스토그램을 들고, 값이 들고 날 때 중앙값 위치를 조금씩 옮긴다(Huang의 방법).
struct MedianWindow {
    hist: [u32; BINS],
    count: u32,
    /// 지금 가리키는 값.
    median: usize,
    /// `median`보다 작은 값의 개수.
    below: u32,
}

impl MedianWindow {
    fn new() -> Self {
        MedianWindow {
            hist: [0; BINS],
            count: 0,
            median: 0,
            below: 0,
        }
    }

    /// 값을 창에 넣는다.
    fn add(&mut self, v: u16) {
        let bin = usize::from(v) & (BINS - 1);
        self.hist[bin] += 1;
        self.count += 1;
        if bin < self.median {
            self.below += 1;
        }
    }

    /// 값을 창에서 뺀다(넣은 적이 없는 값이면 아무 일도 하지 않는다).
    fn remove(&mut self, v: u16) {
        let bin = usize::from(v) & (BINS - 1);
        if self.hist[bin] == 0 {
            return;
        }
        self.hist[bin] -= 1;
        self.count -= 1;
        if bin < self.median {
            self.below -= 1;
        }
    }

    /// 창의 아래쪽 중앙값. 창이 비어 있으면 0.
    fn value(&mut self) -> u16 {
        if self.count == 0 {
            return 0;
        }
        // 정렬했을 때 rank번째(0부터) 값: below <= rank < below + hist[median]이 되게 옮긴다.
        let rank = (self.count - 1) / 2;
        while self.below > rank && self.median > 0 {
            self.median -= 1;
            self.below -= self.hist[self.median];
        }
        while self.below + self.hist[self.median] <= rank && self.median + 1 < BINS {
            self.below += self.hist[self.median];
            self.median += 1;
        }
        self.median as u16
    }
}

/// `line`의 위치 `i`마다 창 `i - half ..= i + half`(줄 밖은 잘라 냄)의 중앙값을 `out[i]`에 쓴다.
/// `out`은 `line`과 길이가 같아야 한다. 끝나면 `win`은 다시 비어 있다.
fn median_clipped(win: &mut MedianWindow, line: &[u16], half: usize, out: &mut [u16]) {
    let n = line.len();
    for &v in &line[..n.min(half + 1)] {
        win.add(v);
    }
    for (i, o) in out.iter_mut().enumerate().take(n) {
        if i > 0 {
            if i + half < n {
                win.add(line[i + half]);
            }
            if i > half {
                win.remove(line[i - half - 1]);
            }
        }
        *o = win.value();
    }
    for &v in &line[n.saturating_sub(half + 1)..] {
        win.remove(v);
    }
}

/// `line`의 위치 `i`마다 창 `i - half ..= i + half`의 중앙값을 `out[i]`에 쓴다. 줄 밖의 위치는 줄 끝에서
/// 거울처럼 접은 위치(끝 화소 포함: -1 → 0, -2 → 1, n → n - 1)의 값으로 채우므로 창의 값은 늘 `2 * half + 1`개다.
/// `half < line.len()`이고 `out`은 `line`과 길이가 같아야 한다. 끝나면 `win`은 다시 비어 있다.
fn median_reflected(win: &mut MedianWindow, line: &[u16], half: usize, out: &mut [u16]) {
    let n = line.len();
    if n == 0 {
        return;
    }
    // 부르는 쪽이 지키는 조건이지만, 어겨도 줄 밖을 읽지 않도록 줄인다.
    let half = half.min(n - 1) as isize;
    let last = n as isize - 1;
    let at = |j: isize| -> usize {
        if j < 0 {
            (-1 - j) as usize
        } else if j > last {
            (2 * last + 1 - j) as usize
        } else {
            j as usize
        }
    };
    for j in -half..=half {
        win.add(line[at(j)]);
    }
    for (i, o) in out.iter_mut().enumerate().take(n) {
        if i > 0 {
            let i = i as isize;
            win.remove(line[at(i - 1 - half)]);
            win.add(line[at(i + half)]);
        }
        *o = win.value();
    }
    for j in last - half..=last + half {
        win.remove(line[at(j)]);
    }
}

/// `line`의 위치 `i`마다 길이 `len`의 창(가운데가 `i`, 줄 끝에서는 길이를 유지한 채 안쪽으로 민다)의 중앙값을
/// `out[i]`에 쓴다. `1 <= len <= line.len()`이고 `out`은 `line`과 길이가 같아야 한다. 끝나면 `win`은 다시 비어 있다.
fn median_shifted(win: &mut MedianWindow, line: &[u16], len: usize, out: &mut [u16]) {
    let n = line.len();
    if len == 0 || len > n {
        return;
    }
    let half = (len - 1) / 2;
    let last_start = n - len;
    for &v in &line[..len] {
        win.add(v);
    }
    let mut start = 0;
    for (i, o) in out.iter_mut().enumerate().take(n) {
        let want = i.saturating_sub(half).min(last_start);
        while start < want {
            win.remove(line[start]);
            win.add(line[start + len]);
            start += 1;
        }
        *o = win.value();
    }
    for &v in &line[start..start + len] {
        win.remove(v);
    }
}

/// 두 추정값을 보수적으로 합친다: 부호가 같으면 절댓값이 작은 쪽, 다르거나 한쪽이 0이면 0.
fn smaller_agreeing(a: i32, b: i32) -> i32 {
    if (a > 0 && b > 0) || (a < 0 && b < 0) {
        if a.abs() <= b.abs() { a } else { b }
    } else {
        0
    }
}

/// 중앙값 방식의 본체. `valid`는 [`fixable_pixels`]가 만든 지도다.
fn run_median(
    src: &Gray8,
    valid: &[u8],
    strength_q8: i32,
    half_width: usize,
    min_len: usize,
) -> Result<Gray8, FilterError> {
    let (w, h) = (src.w, src.h);
    let n = src.data.len();
    let pre_half = (((min_len / 8) | 1).min(MAX_PRE_WINDOW) - 1) / 2;
    // 긴 세로 창의 반 길이와 길이. 고칠 구간은 모두 min_len행 이상이라 반 길이는 구간 길이보다 짧다.
    let long_half = min_len - 1;
    let long_len = 2 * min_len - 1;
    // plane: 1단계 뒤에는 D(0~255), 2단계 뒤에는 H + 255(0~510).
    let mut plane = try_vec(n, 0u16)?;
    let mut line_in = try_vec(w.max(h), 0u16)?;
    let mut line_out = try_vec(w.max(h), 0u16)?;
    let mut line_long = try_vec(h, 0u16)?;
    let mut win = MedianWindow::new();

    // 1단계: 짧은 세로 중앙값 A와 긴 세로 중앙값 V. 둘이 가까우면 V, 아니면 A.
    for x in 0..w {
        for_each_column_run(valid, w, h, x, |a, b| {
            let len = b - a;
            for (i, v) in line_in[..len].iter_mut().enumerate() {
                *v = u16::from(src.data[(a + i) * w + x]);
            }
            median_clipped(&mut win, &line_in[..len], pre_half, &mut line_out[..len]);
            median_shifted(
                &mut win,
                &line_in[..len],
                long_len.min(len),
                &mut line_long[..len],
            );
            for (i, (&short, &long)) in line_out[..len].iter().zip(&line_long[..len]).enumerate() {
                plane[(a + i) * w + x] = if short.abs_diff(long) <= LEVEL_TOLERANCE {
                    long
                } else {
                    short
                };
            }
        });
    }

    // 2단계: 가로 중앙값 바탕을 뺀다. 음수가 없도록 255를 더해 둔다.
    for y in 0..h {
        let row = &mut plane[y * w..(y + 1) * w];
        for_each_row_run(&valid[y * w..(y + 1) * w], |l, r| {
            median_clipped(&mut win, &row[l..r], half_width, &mut line_out[..r - l]);
            for (v, &base) in row[l..r].iter_mut().zip(&line_out[..r - l]) {
                *v = (*v + 255).saturating_sub(base);
            }
        });
    }

    // 3단계: 긴 세로 중앙값이 줄무늬 추정값이다. 원본에서 뺀다.
    let mut out = try_vec(n, 0u8)?;
    out.copy_from_slice(&src.data);
    for x in 0..w {
        for_each_column_run(valid, w, h, x, |a, b| {
            let len = b - a;
            for (i, v) in line_in[..len].iter_mut().enumerate() {
                *v = plane[(a + i) * w + x];
            }
            median_reflected(&mut win, &line_in[..len], long_half, &mut line_out[..len]);
            median_shifted(
                &mut win,
                &line_in[..len],
                long_len.min(len),
                &mut line_long[..len],
            );
            for (i, (&centered, &pushed)) in
                line_out[..len].iter().zip(&line_long[..len]).enumerate()
            {
                let stripe = smaller_agreeing(i32::from(centered) - 255, i32::from(pushed) - 255);
                let correction = (strength_q8 * stripe + 128) >> 8;
                let at = (a + i) * w + x;
                out[at] = (i32::from(src.data[at]) - correction).clamp(0, 255) as u8;
            }
        });
    }
    Ok(Gray8 { w, h, data: out })
}

/// 1/256 DN 단위 값들의 평균: `floor((2 * 합 + 개수) / (2 * 개수))`. 개수가 0이면 0.
fn mean_q8(sum: u64, count: u64) -> i32 {
    if count == 0 {
        return 0;
    }
    ((2 * sum + count) / (2 * count)).min(0xFFFF) as i32
}

/// 박스 평균 방식의 본체. `valid`는 [`fixable_pixels`]가 만든 지도다.
fn run_box_mean(
    src: &Gray8,
    valid: &[u8],
    strength_q8: i32,
    half_width: usize,
    min_len: usize,
) -> Result<Gray8, FilterError> {
    let (w, h) = (src.w, src.h);
    let n = src.data.len();
    let vertical_window = min_len | 1;
    // vert: 세로 창 평균 V(1/256 DN).
    let mut vert = try_vec(n, 0u16)?;

    // 1단계: 세로 창(길이를 지키며 구간 안쪽으로 민다)의 평균.
    for x in 0..w {
        for_each_column_run(valid, w, h, x, |a, b| {
            let len = (b - a).min(vertical_window);
            let half = (len - 1) / 2;
            let last_start = b - len;
            let mut sum: u64 = (a..a + len).map(|yy| u64::from(src.data[yy * w + x])).sum();
            let mut start = a;
            for yy in a..b {
                let want = yy.saturating_sub(half).clamp(a, last_start);
                while start < want {
                    sum += u64::from(src.data[(start + len) * w + x]);
                    sum -= u64::from(src.data[start * w + x]);
                    start += 1;
                }
                vert[yy * w + x] = mean_q8(sum * 256, len as u64) as u16;
            }
        });
    }

    // 2단계: 가로 창(구간 밖은 잘라 냄)의 평균을 빼고 원본을 고친다.
    let mut out = try_vec(n, 0u8)?;
    out.copy_from_slice(&src.data);
    for y in 0..h {
        let vert_row = &vert[y * w..(y + 1) * w];
        let src_row = &src.data[y * w..(y + 1) * w];
        let out_row = &mut out[y * w..(y + 1) * w];
        for_each_row_run(&valid[y * w..(y + 1) * w], |l, r| {
            let first = r.min(l + half_width + 1);
            let mut sum: u64 = vert_row[l..first].iter().map(|&v| u64::from(v)).sum();
            let mut count = (first - l) as u64;
            for xx in l..r {
                if xx > l {
                    if xx + half_width < r {
                        sum += u64::from(vert_row[xx + half_width]);
                        count += 1;
                    }
                    if xx > l + half_width {
                        sum -= u64::from(vert_row[xx - half_width - 1]);
                        count -= 1;
                    }
                }
                let stripe = i32::from(vert_row[xx]) - mean_q8(sum, count);
                let correction = (strength_q8 * stripe + (1 << 15)) >> 16;
                out_row[xx] = (i32::from(src_row[xx]) - correction).clamp(0, 255) as u8;
            }
        });
    }
    Ok(Gray8 { w, h, data: out })
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Rng(u64);

    impl Rng {
        fn next(&mut self) -> u64 {
            self.0 ^= self.0 >> 12;
            self.0 ^= self.0 << 25;
            self.0 ^= self.0 >> 27;
            self.0.wrapping_mul(0x2545_F491_4F6C_DD1D)
        }
        fn below(&mut self, n: u64) -> u64 {
            (self.next() >> 11) % n
        }
    }

    fn params(method: DestripeMethod, width: u32, length: u32) -> DestripeParams {
        DestripeParams {
            strength: 1.0,
            max_stripe_width: width,
            min_stripe_length: length,
            method,
        }
    }

    /// 모듈 문서의 정의를 그대로 옮긴 느린 구현(창을 매번 새로 모아 정렬하거나 더한다).
    fn naive(src: &Gray8, mask: Option<&Mask>, p: &DestripeParams) -> Gray8 {
        let (w, h) = (src.w, src.h);
        let inside = |x: usize, y: usize| mask.is_none_or(|m| m.data[y * w + x] != 0);
        let k = (p.strength * 256.0).round() as i64;
        let m = p.max_stripe_width as usize;
        let min_len = p.min_stripe_length as usize;
        // 고칠 화소마다 그 화소가 든 세로 구간 [a, b](양 끝 포함).
        let mut run: Vec<Option<(usize, usize)>> = vec![None; w * h];
        for x in 0..w {
            for y in 0..h {
                if !inside(x, y) {
                    continue;
                }
                let mut a = y;
                while a > 0 && inside(x, a - 1) {
                    a -= 1;
                }
                let mut b = y;
                while b + 1 < h && inside(x, b + 1) {
                    b += 1;
                }
                if b - a + 1 >= min_len {
                    run[y * w + x] = Some((a, b));
                }
            }
        }
        // 가로 창: x ± m을 고칠 화소가 이어진 구간으로 자른 범위(양 끝 포함).
        let row_window = |x: usize, y: usize| -> (usize, usize) {
            let mut l = x;
            while l > 0 && run[y * w + l - 1].is_some() {
                l -= 1;
            }
            let mut r = x;
            while r + 1 < w && run[y * w + r + 1].is_some() {
                r += 1;
            }
            (x.saturating_sub(m).max(l), (x + m).min(r))
        };
        // 세로 창: 길이 min(full, 구간 길이), 가운데가 y, 구간 안쪽으로 민다. [시작, 끝).
        let shifted = |y: usize, a: usize, b: usize, full: usize| -> (usize, usize) {
            let len = (b - a + 1).min(full);
            let start = y.saturating_sub((len - 1) / 2).clamp(a, b + 1 - len);
            (start, start + len)
        };
        // 긴 세로 창(중앙값 방식): y ± (min_len - 1), 구간 [a, b] 밖은 끝에서 거울처럼 접는다.
        let reflected = |y: usize, a: usize, b: usize| -> Vec<usize> {
            let (y, a, b, half) = (y as i64, a as i64, b as i64, min_len as i64 - 1);
            (y - half..=y + half)
                .map(|j| {
                    if j < a {
                        2 * a - 1 - j
                    } else if j > b {
                        2 * b + 1 - j
                    } else {
                        j
                    }
                })
                .map(|j| j as usize)
                .collect()
        };
        let median = |vals: &mut Vec<i64>| -> i64 {
            vals.sort_unstable();
            vals[(vals.len() - 1) / 2]
        };
        let mean = |vals: &[i64]| -> i64 {
            let s: i64 = vals.iter().sum();
            let c = vals.len() as i64;
            (2 * s + c) / (2 * c)
        };
        let mut out = src.clone();
        match p.method {
            DestripeMethod::Median => {
                let pre_half = (((min_len / 8) | 1).min(17) - 1) / 2;
                let mut d_plane = vec![0i64; w * h];
                for x in 0..w {
                    for y in 0..h {
                        let Some((a, b)) = run[y * w + x] else {
                            continue;
                        };
                        let mut vals: Vec<i64> = (y.saturating_sub(pre_half).max(a)
                            ..=(y + pre_half).min(b))
                            .map(|yy| i64::from(src.data[yy * w + x]))
                            .collect();
                        let short = median(&mut vals);
                        let (s, e) = shifted(y, a, b, 2 * min_len - 1);
                        let mut vals: Vec<i64> =
                            (s..e).map(|yy| i64::from(src.data[yy * w + x])).collect();
                        let long = median(&mut vals);
                        d_plane[y * w + x] = if (short - long).abs() <= 3 {
                            long
                        } else {
                            short
                        };
                    }
                }
                let mut h_plane = vec![0i64; w * h];
                for y in 0..h {
                    for x in 0..w {
                        if run[y * w + x].is_none() {
                            continue;
                        }
                        let (l, r) = row_window(x, y);
                        let mut vals: Vec<i64> = (l..=r).map(|xx| d_plane[y * w + xx]).collect();
                        h_plane[y * w + x] = d_plane[y * w + x] - median(&mut vals);
                    }
                }
                for x in 0..w {
                    for y in 0..h {
                        let Some((a, b)) = run[y * w + x] else {
                            continue;
                        };
                        let mut vals: Vec<i64> = reflected(y, a, b)
                            .into_iter()
                            .map(|yy| h_plane[yy * w + x])
                            .collect();
                        let centered = median(&mut vals);
                        let (s, e) = shifted(y, a, b, 2 * min_len - 1);
                        let mut vals: Vec<i64> = (s..e).map(|yy| h_plane[yy * w + x]).collect();
                        let pushed = median(&mut vals);
                        // 부호가 같으면 절댓값이 작은 쪽, 아니면 0.
                        let stripe = if centered.signum() * pushed.signum() > 0 {
                            if centered.abs() <= pushed.abs() {
                                centered
                            } else {
                                pushed
                            }
                        } else {
                            0
                        };
                        let correction = (k * stripe + 128).div_euclid(256);
                        out.data[y * w + x] =
                            (i64::from(src.data[y * w + x]) - correction).clamp(0, 255) as u8;
                    }
                }
            }
            DestripeMethod::BoxMean => {
                let mut vert = vec![0i64; w * h];
                for x in 0..w {
                    for y in 0..h {
                        let Some((a, b)) = run[y * w + x] else {
                            continue;
                        };
                        let (s, e) = shifted(y, a, b, min_len | 1);
                        let vals: Vec<i64> = (s..e)
                            .map(|yy| i64::from(src.data[yy * w + x]) * 256)
                            .collect();
                        vert[y * w + x] = mean(&vals);
                    }
                }
                for y in 0..h {
                    for x in 0..w {
                        if run[y * w + x].is_none() {
                            continue;
                        }
                        let (l, r) = row_window(x, y);
                        let vals: Vec<i64> = (l..=r).map(|xx| vert[y * w + xx]).collect();
                        let correction =
                            (k * (vert[y * w + x] - mean(&vals)) + (1 << 15)).div_euclid(1 << 16);
                        out.data[y * w + x] =
                            (i64::from(src.data[y * w + x]) - correction).clamp(0, 255) as u8;
                    }
                }
            }
        }
        out
    }

    fn random_image(rng: &mut Rng, w: usize, h: usize) -> Gray8 {
        // 넓은 덩어리 + 세로 줄 + 잡음.
        let mut data = Vec::with_capacity(w * h);
        let stripes: Vec<i64> = (0..w)
            .map(|_| {
                if rng.below(4) == 0 {
                    rng.below(40) as i64 - 20
                } else {
                    0
                }
            })
            .collect();
        for y in 0..h {
            for (x, s) in stripes.iter().enumerate() {
                let base = 100 + 60 * (((x / 9) + (y / 7)) % 3) as i64;
                let noise = rng.below(21) as i64 - 10;
                data.push((base + s + noise).clamp(0, 255) as u8);
            }
        }
        Gray8 { w, h, data }
    }

    fn random_mask(rng: &mut Rng, w: usize, h: usize) -> Mask {
        // 가운데 큰 덩어리에 구멍을 조금 낸 mask.
        let mut data = vec![0u8; w * h];
        for y in 0..h {
            for x in 0..w {
                let inside = x >= w / 6 && x < w - w / 8 && y >= h / 8 && y < h - h / 6;
                data[y * w + x] = u8::from(inside && rng.below(40) != 0);
            }
        }
        Mask { w, h, data }
    }

    #[test]
    fn matches_naive_definition() {
        let mut rng = Rng(2024);
        for method in [DestripeMethod::Median, DestripeMethod::BoxMean] {
            for &(w, h, width, length, strength) in &[
                (40usize, 30usize, 3u32, 8u32, 1.0f32),
                (33, 47, 5, 12, 0.7),
                (20, 20, 2, 30, 1.0),
                (25, 18, 40, 4, 0.35),
                (1, 9, 1, 3, 1.0),
                (9, 1, 2, 1, 1.0),
                (17, 26, 1, 1, 0.5),
                // 1단계 세로 창이 3, 7, 17행이 되는 길이.
                (30, 60, 4, 24, 1.0),
                (16, 150, 3, 60, 1.0),
                (12, 300, 2, 140, 0.9),
            ] {
                let src = random_image(&mut rng, w, h);
                let mask = random_mask(&mut rng, w, h);
                let p = DestripeParams {
                    strength,
                    max_stripe_width: width,
                    min_stripe_length: length,
                    method,
                };
                assert_eq!(
                    reduce_vertical_stripes(&src, None, &p).unwrap(),
                    naive(&src, None, &p),
                    "{method:?} {w}x{h} 폭 {width} 길이 {length} (mask 없음)"
                );
                assert_eq!(
                    reduce_vertical_stripes(&src, Some(&mask), &p).unwrap(),
                    naive(&src, Some(&mask), &p),
                    "{method:?} {w}x{h} 폭 {width} 길이 {length} (mask 있음)"
                );
            }
        }
    }

    #[test]
    fn extreme_values_match_naive_definition() {
        // 0과 255가 뒤섞인 영상: 중앙값이 히스토그램 양 끝을 오가고 H가 -255~255를 모두 지난다.
        let mut rng = Rng(77);
        let (w, h) = (23, 41);
        let data: Vec<u8> = (0..w * h)
            .map(|_| if rng.below(2) == 0 { 0 } else { 255 })
            .collect();
        let src = Gray8 { w, h, data };
        for method in [DestripeMethod::Median, DestripeMethod::BoxMean] {
            for (width, length) in [(1, 1), (2, 9), (30, 41)] {
                let p = params(method, width, length);
                assert_eq!(
                    reduce_vertical_stripes(&src, None, &p).unwrap(),
                    naive(&src, None, &p),
                    "{method:?}"
                );
            }
        }
    }

    #[test]
    fn removes_a_clean_stripe_exactly() {
        // 평평한 바탕 위의 폭 3, 진폭 +20 줄무늬는 잡음이 없으면 완전히 사라진다.
        let (w, h) = (60, 80);
        let mut src = Gray8 {
            w,
            h,
            data: vec![100; w * h],
        };
        for y in 0..h {
            for x in 30..33 {
                src.data[y * w + x] = 120;
            }
        }
        for method in [DestripeMethod::Median, DestripeMethod::BoxMean] {
            let out = reduce_vertical_stripes(&src, None, &params(method, 6, 20)).unwrap();
            let worst = out.data.iter().map(|&v| v.abs_diff(100)).max().unwrap();
            match method {
                DestripeMethod::Median => assert_eq!(worst, 0),
                // 박스 평균은 줄무늬 폭/창 폭만큼 남긴다: 20 * 3/13 = 4.6 DN.
                DestripeMethod::BoxMean => assert!((4..=5).contains(&worst), "남은 값 {worst}"),
            }
        }
    }

    #[test]
    fn median_keeps_edges_wide_bands_and_short_features() {
        let (w, h) = (80, 120);
        let mut src = Gray8 {
            w,
            h,
            data: vec![0; w * h],
        };
        for y in 0..h {
            for x in 0..w {
                // 세로 계단(왼쪽 80, 오른쪽 150) + 가로 계단(아래쪽 +30).
                let mut v = if x < 40 { 80 } else { 150 };
                if y >= 70 {
                    v += 30;
                }
                // 세로 길이 15의 짧고 가는 띠(길이 문턱 20보다 짧다).
                if (10..25).contains(&y) && (20..23).contains(&x) {
                    v += 40;
                }
                // 높이 전체에 걸친 폭 20의 넓은 띠(폭 문턱 6보다 넓다).
                if (50..70).contains(&x) {
                    v += 25;
                }
                src.data[y * w + x] = v;
            }
        }
        let out =
            reduce_vertical_stripes(&src, None, &params(DestripeMethod::Median, 6, 20)).unwrap();
        assert_eq!(out, src);
    }

    #[test]
    fn stripe_that_starts_midway_is_fixed_only_where_it_is() {
        // 폭 3, +20 줄무늬가 위에서 `start`행 아래에서 시작해 바닥까지 간다. 길이 문턱은 20행이다.
        let (w, h) = (40usize, 100usize);
        let build = |start: usize| -> Gray8 {
            let mut src = Gray8 {
                w,
                h,
                data: vec![100; w * h],
            };
            for y in start..h {
                for x in 20..23 {
                    src.data[y * w + x] = 120;
                }
            }
            src
        };
        let flat = Gray8 {
            w,
            h,
            data: vec![100; w * h],
        };
        let p = params(DestripeMethod::Median, 6, 20);
        // 위 끝에서 문턱의 절반(10행) 이상 떨어져 시작하면 줄무늬가 있는 곳만 고친다.
        for start in [10, 12, 37, 60] {
            assert_eq!(
                reduce_vertical_stripes(&build(start), None, &p).unwrap(),
                flat,
                "시작 행 {start}"
            );
        }
        // 그보다 가까이에서 시작하면 끝까지 이어진 줄무늬로 보고 위쪽 행도 함께 고친다(알려진 한계).
        let out = reduce_vertical_stripes(&build(5), None, &p).unwrap();
        assert_eq!(out.data[2 * w + 21], 80);
        assert_eq!(out.data[50 * w + 21], 100);
        assert_eq!(out.data[2 * w + 10], 100);
    }

    #[test]
    fn strength_scales_the_correction() {
        let (w, h) = (50, 60);
        let mut src = Gray8 {
            w,
            h,
            data: vec![90; w * h],
        };
        for y in 0..h {
            src.data[y * w + 25] = 110;
            src.data[y * w + 26] = 110;
        }
        let mut p = params(DestripeMethod::Median, 5, 10);
        p.strength = 0.0;
        assert_eq!(reduce_vertical_stripes(&src, None, &p).unwrap(), src);
        p.strength = 0.5;
        let half = reduce_vertical_stripes(&src, None, &p).unwrap();
        assert_eq!(half.data[30 * w + 25], 100);
        assert_eq!(half.data[30 * w + 10], 90);
        p.strength = 0.25;
        assert_eq!(
            reduce_vertical_stripes(&src, None, &p).unwrap().data[30 * w + 26],
            105
        );
    }

    #[test]
    fn mask_limits_estimate_and_correction() {
        let (w, h) = (64, 90);
        let mut src = Gray8 {
            w,
            h,
            data: vec![0; w * h],
        };
        let mut mask = Mask {
            w,
            h,
            data: vec![0; w * h],
        };
        for y in 0..h {
            for x in 0..w {
                let in_pad = (20..70).contains(&y) && (8..56).contains(&x);
                // pad 안은 120, 밖(절연막)은 40. 줄무늬(+16)는 pad 안팎을 모두 지난다.
                let mut v = if in_pad { 120 } else { 40 };
                if (30..34).contains(&x) {
                    v += 16;
                }
                src.data[y * w + x] = v;
                mask.data[y * w + x] = u8::from(in_pad);
            }
        }
        let out =
            reduce_vertical_stripes(&src, Some(&mask), &params(DestripeMethod::Median, 6, 20))
                .unwrap();
        for y in 0..h {
            for x in 0..w {
                let i = y * w + x;
                if mask.data[i] == 0 {
                    assert_eq!(out.data[i], src.data[i], "mask 밖 ({x},{y})");
                } else {
                    assert_eq!(out.data[i], 120, "mask 안 ({x},{y})");
                }
            }
        }
        // mask 없이 돌리면 절연막을 지나는 줄무늬도 함께 지워진다.
        let unmasked =
            reduce_vertical_stripes(&src, None, &params(DestripeMethod::Median, 6, 20)).unwrap();
        assert_eq!(unmasked.data[5 * w + 31], 40);
        assert_eq!(unmasked.data[45 * w + 31], 120);
    }

    #[test]
    fn short_runs_are_left_alone() {
        // mask의 세로 길이가 문턱보다 짧으면 손대지 않는다.
        let (w, h) = (30, 12);
        let mut rng = Rng(9);
        let src = random_image(&mut rng, w, h);
        let out =
            reduce_vertical_stripes(&src, None, &params(DestripeMethod::Median, 4, 13)).unwrap();
        assert_eq!(out, src);
        let out =
            reduce_vertical_stripes(&src, None, &params(DestripeMethod::BoxMean, 4, 13)).unwrap();
        assert_eq!(out, src);
    }

    #[test]
    fn rejects_bad_input_without_panicking() {
        let ok = Gray8 {
            w: 4,
            h: 4,
            data: vec![7; 16],
        };
        let p = DestripeParams::default();
        let empty = Gray8 {
            w: 4,
            h: 0,
            data: vec![],
        };
        assert_eq!(
            reduce_vertical_stripes(&empty, None, &p),
            Err(FilterError::EmptyImage)
        );
        let short = Gray8 {
            w: 4,
            h: 4,
            data: vec![7; 3],
        };
        assert!(matches!(
            reduce_vertical_stripes(&short, None, &p),
            Err(FilterError::BadImage { .. })
        ));
        let other = Mask {
            w: 5,
            h: 4,
            data: vec![1; 20],
        };
        assert_eq!(
            reduce_vertical_stripes(&ok, Some(&other), &p),
            Err(FilterError::SizeMismatch {
                w: 4,
                h: 4,
                other_w: 5,
                other_h: 4
            })
        );
        let bad_mask = Mask {
            w: 4,
            h: 4,
            data: vec![1; 2],
        };
        assert!(matches!(
            reduce_vertical_stripes(&ok, Some(&bad_mask), &p),
            Err(FilterError::BadImage { .. })
        ));
        for strength in [-0.1, 1.1, f32::NAN, f32::INFINITY] {
            let bad = DestripeParams {
                strength,
                ..p.clone()
            };
            assert!(matches!(
                reduce_vertical_stripes(&ok, None, &bad),
                Err(FilterError::BadParam {
                    name: "strength",
                    ..
                })
            ));
        }
        for width in [0, MAX_STRIPE_WIDTH + 1] {
            let bad = DestripeParams {
                max_stripe_width: width,
                ..p.clone()
            };
            assert!(matches!(
                reduce_vertical_stripes(&ok, None, &bad),
                Err(FilterError::BadParam {
                    name: "max_stripe_width",
                    ..
                })
            ));
        }
        for length in [0, MAX_STRIPE_LENGTH + 1] {
            let bad = DestripeParams {
                min_stripe_length: length,
                ..p.clone()
            };
            assert!(matches!(
                reduce_vertical_stripes(&ok, None, &bad),
                Err(FilterError::BadParam {
                    name: "min_stripe_length",
                    ..
                })
            ));
        }
        // 끝 값은 돌아간다.
        for method in [DestripeMethod::Median, DestripeMethod::BoxMean] {
            let edge = DestripeParams {
                strength: 1.0,
                max_stripe_width: MAX_STRIPE_WIDTH,
                min_stripe_length: MAX_STRIPE_LENGTH,
                method,
            };
            assert_eq!(reduce_vertical_stripes(&ok, None, &edge).unwrap(), ok);
            let tiny = DestripeParams {
                strength: 1.0,
                max_stripe_width: MAX_STRIPE_WIDTH,
                min_stripe_length: 1,
                method,
            };
            assert_eq!(reduce_vertical_stripes(&ok, None, &tiny).unwrap(), ok);
        }
    }
}
