//! 영상 잡음 크기 어림: 분석 영역 안에서 세로로 몇 화소 떨어진 두 화소의 밝기 차를 모아 가운데값으로 잰다.
//!
//! - 세로 방향을 쓰는 까닭: 커튼 줄무늬는 세로로 길어서 세로로 이웃한 화소의 차에는 거의 들지 않는다.
//! - 몇 화소 떨어진 쌍을 쓰는 까닭: FIB 영상의 잡음은 이웃 화소끼리 닮아 있어(빔 크기·주사 속도) 바로 옆 화소의
//!   차로는 작게 나온다.
//! - 아래쪽 사분위수(작은 쪽에서 25 % 자리)를 쓰는 까닭: grain 경계·쌍정 띠·구멍에 걸친 쌍은 차가 크므로
//!   큰 쪽에 몰린다. grain이 화소로 작게 찍힌 이미지에서는 그런 쌍이 절반 가까이 되어 가운데값도 끌려 올라가지만,
//!   아래쪽 사분위수는 grain 속에 놓인 쌍만으로 정해진다. grain 안의 느린 밝기 변화도 몇 화소 거리에서는
//!   차에 들지 않는다.
//! - grain이 화소로 아주 작게 찍힌 이미지(평균 절편 10화소 안팎)에서는 아래쪽 사분위수마저 경계에 걸친 쌍에 끌려
//!   올라간다. 그래서 4x4 칸 평균이 위아래로 거의 같은 "고른 칸 쌍"에 든 화소 쌍만으로 한 번 더 재고 작은 쪽을
//!   쓴다([`estimate_noise`]). grain이 화소로 큰 이미지에서는 모든 쌍으로 잰 값과 같다.
//! - 1화소 떨어진 쌍으로 잰 값과 견준 비(이웃 닮음 비)로 키우거나 흐려진 그림을 알아본다
//!   ([`NoiseEstimate::near_ratio`]).
//!
//! 결과는 화소 값만으로 정해지므로 스레드 수와 상관없이 같다.

use pg_img::{Gray8, Mask};

/// 잡음을 잴 때 두 화소 사이의 세로 거리(화소).
pub const NOISE_LAG_PX: usize = 4;

/// 잡음을 재는 분위(두 화소 차의 절댓값을 작은 것부터 늘어놓았을 때의 자리).
pub const NOISE_QUANTILE: f64 = 0.25;

/// 표준 정규 분포에서 절댓값의 [`NOISE_QUANTILE`] 분위수(`P(|z| < 0.31864) = 0.25`).
const NOISE_QUANTILE_Z: f64 = 0.318_639_36;

/// 잡음 어림에 필요한 최소 화소 쌍 수. 이보다 적으면 어림하지 않는다.
pub const NOISE_MIN_PAIRS: u64 = 1000;

/// 분석 영역 안의 잡음 표준편차(DN) 어림. 영역이 너무 작거나 크기가 맞지 않으면 `None`.
///
/// 정규 잡음이면 두 화소 차의 절댓값의 아래쪽 사분위수는 `0.3186 * sqrt(2) * sigma`다. 사분위수는 정수 칸 안에서
/// 고르게 퍼져 있다고 보고 보간해 1 DN보다 잘게 구한다.
///
/// grain이 화소로 작게 찍힌 영상에서는 4화소 떨어진 쌍의 많은 수가 grain 경계에 걸쳐서 아래쪽 사분위수도
/// 끌려 올라간다(평균 절편 7화소쯤이면 두 배 넘게). 그래서 경계에 걸치지 않은 곳(고른 칸 쌍)만으로 잰 값을 함께 보고
/// 작은 쪽을 쓴다([`estimate_noise`]). grain이 화소로 큰 영상에서는 고치기 전과 같은 값이다.
pub fn estimate_noise_dn(image: &Gray8, region: &Mask) -> Option<f64> {
    estimate_noise(image, region).map(|e| e.sigma_dn)
}

/// 잡음 어림의 자세한 결과.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct NoiseEstimate {
    /// 잡음 σ(DN): grain 경계에 걸친 쌍을 덜어 낸 값. [`estimate_noise_dn`]이 돌려주는 값이다.
    pub sigma_dn: f64,
    /// 모든 쌍의 아래쪽 사분위수로 잰 값(DN, 고치기 전의 어림). `sigma_dn`은 이 값을 넘지 않는다.
    pub plain_dn: f64,
    /// 위아래로 맞닿은 4x4 칸 쌍 가운데 "고른 칸 쌍"(두 칸의 평균 밝기 차가 잡음으로 설명되는 쌍)의 몫(0~1).
    /// grain이 화소로 크게 찍힌 영상에서는 0.8 안팎이고, grain이 작을수록 줄어든다. 고른 칸 쌍으로 잴 수 없었으면 1.
    pub within_fraction: f64,
    /// 이웃 닮음 비: 고른 칸 쌍 안에서 1화소 거리로 잰 잡음 / 4화소 거리로 잰 잡음. 흰 잡음이면 1,
    /// 이웃 화소끼리 닮을수록(주사 속도, 흐림, 키운 그림) 작아진다. 잴 수 없었으면 `None`.
    pub near_ratio: Option<f64>,
}

impl NoiseEstimate {
    /// 굵은 잡음 배수(1 이상): 이웃 닮음 비가 [`NOISE_NEAR_RATIO_REF`]보다 작으면 `기준 / 비`, 아니면 1.
    /// [`NOISE_SMOOTH_FACTOR_MAX`]를 넘지 않는다.
    pub fn smooth_factor(&self) -> f64 {
        match self.near_ratio {
            Some(r) if r.is_finite() && r > 0.0 => {
                (NOISE_NEAR_RATIO_REF / r).clamp(1.0, NOISE_SMOOTH_FACTOR_MAX)
            }
            _ => 1.0,
        }
    }

    /// 대비를 늘릴 때의 하한에 쓰는 잡음(DN): `sigma_dn x smooth_factor()`.
    ///
    /// 키우거나 흐려진 그림은 화소 잡음이 작게 재지지만, 그 잡음은 화소보다 굵은 얼룩이라 대비를 늘리면 화소 잡음보다
    /// 쉽게 가짜 경계가 된다. 그래서 대비 맞춤이 대비를 늘리는 한도([`crate::contrast_factor`]의 잡음 항)는
    /// "화소 잡음"이 아니라 닮은 만큼 올린 이 값을 따른다. 잡음 제거 세기와 문턱 단위는 화소 잡음 그대로 쓴다
    /// (합성 이미지에서 굵게 압축된 그림은 화소 잡음으로 정한 세기가 맞았다).
    pub fn effective_dn(&self) -> f64 {
        self.sigma_dn * self.smooth_factor()
    }

    /// 키우거나 흐려진 그림으로 보는 정도(0~1): 이웃 닮음 비가 [`NOISE_NEAR_RATIO_ENLARGED.0`] 이상이면 0,
    /// [`NOISE_NEAR_RATIO_ENLARGED.1`] 이하면 1, 그 사이는 직선으로 잇는다. 닮음 비를 잴 수 없었으면 0.
    ///
    /// 이런 그림에서는 화소 잡음이 "가려낼 수 있는 밝기 차"를 말해 주지 못한다(얼룩이 화소보다 굵다). 그래서
    /// 분석 흐름은 이 값만큼 대비 늘리기를 줄인다(1이면 늘리지 않는다).
    pub fn enlarged_weight(&self) -> f64 {
        let (none, full) = NOISE_NEAR_RATIO_ENLARGED;
        match self.near_ratio {
            Some(r) if r.is_finite() => ((none - r) / (none - full)).clamp(0.0, 1.0),
            _ => 0.0,
        }
    }
}

/// 고른 칸 쌍으로 보는 한계: 위아래로 맞닿은 두 4x4 칸의 평균 밝기 차가 `NOISE_FLAT_K x sigma` 이하.
///
/// 잡음만 있을 때 두 칸 평균의 차는 표준편차가 `sigma x sqrt(2) / 4`(흰 잡음)에서 그 두 배쯤(화소끼리 닮은 잡음)
/// 이므로 1.5 sigma는 그 2~4배다: grain 속 칸 쌍은 거의 모두 남는다. grain 경계가 칸 쌍을 가로지르면 평균 차가
/// `밝기 차 x 걸친 비율`만큼 벌어져 빠진다.
pub const NOISE_FLAT_K: f64 = 1.5;

/// 고른 칸 쌍에서 읽는 분위.
///
/// 모든 쌍의 아래쪽 사분위수([`NOISE_QUANTILE`])는 grain이 수십 화소로 찍힌 영상에서도 경계에 걸친 쌍이 조금 섞여
/// 있어서, 고른 쌍만 놓고 보면 0.25보다 조금 높은 자리에 해당한다. 설정 기본값(잡음 제거 세기, 문턱 단위의 기준
/// 잡음 4 DN)은 그렇게 잰 값에 맞춰져 있으므로, 고른 칸 쌍에서는 그 자리를 읽어 두 방법이 grain이 큰 영상에서
/// 같은 값을 내게 한다(합성 이미지 1536x1024·3072x2048, grain 평균 절편 약 40·80화소에서 두 값이 같았다).
pub const NOISE_FLAT_QUANTILE: f64 = 0.31;

/// 고른 칸 쌍으로 잰 값의 아래쪽 한계: 모든 쌍으로 잰 값의 `1 / NOISE_FLAT_MAX_DROP`.
///
/// 고른 칸 쌍으로 재는 방법은 작은 값에서 시작해 올라가므로, 영상의 일부만 유난히 조용한 경우(8x8 덩어리로 압축된
/// 그림의 덩어리 안쪽 등)에는 그 조용한 부분의 값에 멈춘다. 경계에 걸친 쌍 때문에 부푸는 정도는 grain 평균 절편이
/// [`NOISE_LAG_PX`]의 1.5배쯤(6~7화소)일 때 약 3배이고, 그보다 작은 grain은 어차피 잴 수 없으므로 3배까지만 낮춘다.
pub const NOISE_FLAT_MAX_DROP: f64 = 3.0;

/// 이웃 닮음 비의 기준. 이보다 작으면 "화소보다 굵은 잡음"으로 보고 대비를 늘릴 때의 하한에 쓰는 잡음을
/// `기준 / 비`배로 올린다.
///
/// 흰 잡음의 영상을 2배로 키우면(선형 보간) 이 비가 약 0.45가 된다. 이온 영상 본래의 닮은 잡음(합성 이미지에서
/// 0.55~0.8)은 건드리지 않고, 그보다 더 닮은 영상(키운 그림, 굵게 압축된 그림)만 고친다.
pub const NOISE_NEAR_RATIO_REF: f64 = 0.5;

/// 키우거나 흐려진 그림으로 보기 시작하는 이웃 닮음 비와, 온전히 그렇게 보는 이웃 닮음 비.
///
/// 흰 잡음의 영상을 2배로 키우면 약 0.45다. 장비에서 저장한 그대로인 합성 이미지는 grain이 화소로 넉넉할 때
/// 0.6~0.85이고, grain이 화소로 아주 작으면(평균 절편 10화소 안팎) 0.45~0.57까지 내려간다.
pub const NOISE_NEAR_RATIO_ENLARGED: (f64, f64) = (0.55, 0.45);

/// 굵은 잡음 배수의 상한.
pub const NOISE_SMOOTH_FACTOR_MAX: f64 = 4.0;

/// 칸의 한 변(화소). [`NOISE_LAG_PX`]와 같아야 위 칸의 화소와 아래 칸의 같은 자리 화소가 정확히 한 쌍이 된다.
const NOISE_BLOCK_PX: usize = NOISE_LAG_PX;

/// [`estimate_noise_dn`]의 자세한 결과.
///
/// 1. 모든 쌍의 아래쪽 사분위수로 잰 값(고치기 전의 어림)을 구한다.
/// 2. 고른 칸 쌍만으로 잰 값: 영상을 4x4 칸으로 나누고, 위아래로 맞닿은 두 칸의 평균 밝기 차가
///    [`NOISE_FLAT_K`] x sigma 이하인 칸 쌍의 화소 쌍만 모아 [`NOISE_FLAT_QUANTILE`] 분위수를 읽는다.
///    한계가 sigma에 달려 있으므로 `1의 값 / NOISE_FLAT_MAX_DROP`에서 시작해 값이 스스로 맞을 때까지 키운다
///    (아래에서 올라가므로 경계가 섞여 부풀어 오른 쪽의 해에 걸리지 않는다).
/// 3. 1과 2 가운데 작은 값이 잡음 σ다. grain이 화소로 큰 영상에서는 두 값이 같아 고치기 전과 같은 값이다.
/// 4. 2에서 고른 칸 쌍 안의 1화소 거리 쌍으로도 같은 분위수를 읽어 이웃 닮음 비를 낸다.
pub fn estimate_noise(image: &Gray8, region: &Mask) -> Option<NoiseEstimate> {
    let hist = diff_histogram(image, region, NOISE_LAG_PX)?;
    let plain = plain_quantile_sigma(&hist);
    let mut out = NoiseEstimate {
        sigma_dn: plain,
        plain_dn: plain,
        within_fraction: 1.0,
        near_ratio: None,
    };
    if !(plain.is_finite() && plain > 0.0) {
        return Some(out);
    }
    if let Some(flat) = BlockPairs::collect(image, region).and_then(|p| p.flat_sigma(plain)) {
        out.sigma_dn = flat.sigma.min(plain);
        out.within_fraction = flat.share;
        out.near_ratio = flat.near_ratio;
    }
    Some(out)
}

/// 위아래로 맞닿은 4x4 칸 쌍을 "두 칸 평균의 차"로 나눠 담은 표.
struct BlockPairs {
    /// `far[b * 256 + d]`: 두 칸 합의 차가 `b`(= 평균 차 x 16, [`BLOCK_DIFF_BINS`]에서 자름)인 칸 쌍에 든
    /// 4화소 거리 화소 쌍 가운데 밝기 차가 `d`인 것의 수.
    far: Vec<u32>,
    /// 같은 표를 칸 쌍 안의 1화소 거리(세로) 화소 쌍으로 만든 것.
    near: Vec<u32>,
    /// 칸 합의 차마다 칸 쌍 수.
    count: Vec<u32>,
    /// 칸 쌍 수.
    total: u64,
}

/// 칸 합의 차를 담는 칸 수(평균 차 0~약 64 DN을 1/16 DN 단위로. 그 위는 마지막 칸).
const BLOCK_DIFF_BINS: usize = 1024;

/// 고른 칸 쌍으로 잰 결과.
struct FlatNoise {
    sigma: f64,
    share: f64,
    near_ratio: Option<f64>,
}

impl BlockPairs {
    fn collect(image: &Gray8, region: &Mask) -> Option<BlockPairs> {
        let (w, h) = (image.w, image.h);
        let b = NOISE_BLOCK_PX;
        let (bw, bh) = (w / b, h / b);
        if bw == 0 || bh < 2 {
            return None;
        }
        let mut far = vec![0u32; BLOCK_DIFF_BINS * 256];
        let mut near = vec![0u32; BLOCK_DIFF_BINS * 256];
        let mut count = vec![0u32; BLOCK_DIFF_BINS];
        let mut total = 0u64;
        // 칸의 밝기 합. 한 화소라도 영역 밖이면 `None`.
        let block = |bx: usize, by: usize| -> Option<u32> {
            let mut sum = 0u32;
            for y in by * b..by * b + b {
                let row = y * w;
                for x in bx * b..bx * b + b {
                    if region.data[row + x] == 0 {
                        return None;
                    }
                    sum += u32::from(image.data[row + x]);
                }
            }
            Some(sum)
        };
        for bx in 0..bw {
            let mut above = block(bx, 0);
            for by in 1..bh {
                let here = block(bx, by);
                if let (Some(a), Some(c)) = (above, here) {
                    let bin = (a.abs_diff(c) as usize).min(BLOCK_DIFF_BINS - 1);
                    count[bin] = count[bin].saturating_add(1);
                    total += 1;
                    let base = bin * 256;
                    // 위 칸의 첫 행부터 아래 칸의 끝에서 둘째 행까지: 바로 아래 화소와의 쌍(1화소 거리).
                    // 위 칸의 행에서는 4화소 아래 화소와의 쌍도 센다.
                    for y in (by - 1) * b..(by + 1) * b - 1 {
                        let row = y * w;
                        for x in bx * b..bx * b + b {
                            let v = image.data[row + x];
                            let d1 = usize::from(v.abs_diff(image.data[row + w + x]));
                            near[base + d1] = near[base + d1].saturating_add(1);
                            if y < by * b {
                                let d4 = usize::from(v.abs_diff(image.data[row + b * w + x]));
                                far[base + d4] = far[base + d4].saturating_add(1);
                            }
                        }
                    }
                }
                above = here;
            }
        }
        (total.saturating_mul((b * b) as u64) >= NOISE_MIN_PAIRS).then_some(BlockPairs {
            far,
            near,
            count,
            total,
        })
    }

    /// 평균 차가 `limit_dn` 이하인 칸 쌍만의 화소 쌍 히스토그램(`table`에서)과 그 칸 쌍의 몫.
    fn within(&self, table: &[u32], limit_dn: f64) -> ([u64; 256], f64) {
        let per_dn = (NOISE_BLOCK_PX * NOISE_BLOCK_PX) as f64;
        let last = ((limit_dn * per_dn).floor().max(0.0) as usize).min(BLOCK_DIFF_BINS - 1);
        let mut hist = [0u64; 256];
        let mut kept = 0u64;
        for bin in 0..=last {
            kept += u64::from(self.count[bin]);
            for (slot, &c) in hist.iter_mut().zip(&table[bin * 256..bin * 256 + 256]) {
                *slot += u64::from(c);
            }
        }
        (hist, kept as f64 / self.total.max(1) as f64)
    }

    /// 고른 칸 쌍만으로 잰 잡음. `plain`은 모든 쌍으로 잰 값(위쪽 한계)이다.
    /// 고른 칸 쌍이 끝내 모자라면 `None`.
    fn flat_sigma(&self, plain: f64) -> Option<FlatNoise> {
        let to_sigma = 1.0 / (NOISE_QUANTILE_Z * std::f64::consts::SQRT_2);
        let read = |hist: &[u64; 256]| -> Option<f64> {
            let n: u64 = hist.iter().sum();
            (n >= NOISE_MIN_PAIRS)
                .then(|| quantile_at(hist, n as f64, NOISE_FLAT_QUANTILE) * to_sigma)
        };
        let mut sigma = plain / NOISE_FLAT_MAX_DROP;
        for _ in 0..60 {
            let (hist, _) = self.within(&self.far, NOISE_FLAT_K * sigma);
            let Some(next) = read(&hist) else {
                // 고른 칸 쌍이 모자라면 한계를 넓힌다.
                sigma *= 1.25;
                if sigma >= plain {
                    return None;
                }
                continue;
            };
            if next <= sigma * 1.005 {
                break;
            }
            sigma = next.min(plain);
            if sigma >= plain {
                break;
            }
        }
        let limit = NOISE_FLAT_K * sigma;
        let (far, share) = self.within(&self.far, limit);
        let (near, _) = self.within(&self.near, limit);
        let near_ratio = match (read(&near), read(&far)) {
            (Some(n), Some(f)) if f > 0.0 => Some(n / f),
            _ => None,
        };
        Some(FlatNoise {
            sigma,
            share,
            near_ratio,
        })
    }
}

/// [`estimate_noise_dn`]의 고치기 전 방법: 세로로 `lag`화소 떨어진 모든 쌍의 아래쪽 사분위수로 잰 잡음 σ(DN).
/// `lag`는 1 이상.
pub fn noise_at_lag(image: &Gray8, region: &Mask, lag: usize) -> Option<f64> {
    diff_histogram(image, region, lag).map(|h| plain_quantile_sigma(&h))
}

/// 분석 영역 안에서 세로로 `lag`화소 떨어진 두 화소의 밝기 차 절댓값의 히스토그램.
/// 크기가 맞지 않거나 쌍이 [`NOISE_MIN_PAIRS`]보다 적으면 `None`.
fn diff_histogram(image: &Gray8, region: &Mask, lag: usize) -> Option<[u64; 256]> {
    let (w, h) = (image.w, image.h);
    if lag == 0 || region.w != w || region.h != h || w == 0 || h <= lag {
        return None;
    }
    let n = w.checked_mul(h)?;
    if image.data.len() != n || region.data.len() != n {
        return None;
    }
    let mut hist = [0u64; 256];
    let step = lag.checked_mul(w)?;
    for i in 0..n.checked_sub(step)? {
        let j = i + step;
        if region.data[i] != 0 && region.data[j] != 0 {
            hist[usize::from(image.data[i].abs_diff(image.data[j]))] += 1;
        }
    }
    let total: u64 = hist.iter().sum();
    (total >= NOISE_MIN_PAIRS).then_some(hist)
}

/// 누적 분포가 `q`(0~1)에 닿는 자리. 칸 k는 `[k - 0.5, k + 0.5)`를 덮고(0번 칸은 `[0, 0.5)`) 칸 안에서는 고르다고 본다.
fn quantile_at(hist: &[u64; 256], total: f64, q: f64) -> f64 {
    let want = total * q;
    let mut below = 0u64;
    for (k, &c) in hist.iter().enumerate() {
        if c > 0 && (below + c) as f64 >= want {
            let frac = ((want - below as f64) / c as f64).clamp(0.0, 1.0);
            return if k == 0 {
                0.5 * frac
            } else {
                k as f64 - 0.5 + frac
            };
        }
        below += c;
    }
    255.0
}

/// 모든 쌍의 아래쪽 사분위수로 잰 잡음 σ.
fn plain_quantile_sigma(hist: &[u64; 256]) -> f64 {
    let total: u64 = hist.iter().sum();
    if total == 0 || hist[0] == total {
        // 모든 쌍의 밝기가 같다: 잡음이 없다.
        return 0.0;
    }
    quantile_at(hist, total as f64, NOISE_QUANTILE) / (NOISE_QUANTILE_Z * std::f64::consts::SQRT_2)
}

#[cfg(test)]
mod tests {
    use super::*;
    use pg_img::Image;

    /// 시드가 정해진 간단한 난수(xorshift)로 합이 정규에 가까운 잡음을 만든다.
    fn noisy(w: usize, h: usize, sigma: f64, seed: u64) -> Gray8 {
        let mut s = seed | 1;
        let mut next = || {
            s ^= s << 13;
            s ^= s >> 7;
            s ^= s << 17;
            (s >> 11) as f64 / (1u64 << 53) as f64
        };
        let data = (0..w * h)
            .map(|_| {
                let g: f64 = (0..12).map(|_| next()).sum::<f64>() - 6.0;
                (128.0 + sigma * g).round().clamp(0.0, 255.0) as u8
            })
            .collect();
        Image { w, h, data }
    }

    fn full(w: usize, h: usize) -> Mask {
        Image {
            w,
            h,
            data: vec![1; w * h],
        }
    }

    #[test]
    fn white_noise_sigma_is_recovered() {
        for sigma in [2.0, 5.0, 12.0] {
            let g = noisy(200, 160, sigma, 7);
            let est = estimate_noise_dn(&g, &full(200, 160)).unwrap();
            assert!(
                (est - sigma).abs() < 0.15 * sigma + 0.2,
                "sigma {sigma}: 어림 {est}"
            );
        }
    }

    #[test]
    fn steps_and_vertical_stripes_do_not_inflate_the_estimate() {
        let (w, h) = (240, 200);
        let mut g = noisy(w, h, 4.0, 3);
        for y in 0..h {
            for x in 0..w {
                let i = y * w + x;
                // 큰 grain 계단(가로 100화소마다)과 세로 줄무늬.
                let step = if (y / 100) % 2 == 0 { 0i32 } else { 60 };
                let stripe = if x % 17 == 0 { 30i32 } else { 0 };
                g.data[i] = (i32::from(g.data[i]) - 40 + step + stripe).clamp(0, 255) as u8;
            }
        }
        let est = estimate_noise_dn(&g, &full(w, h)).unwrap();
        assert!((est - 4.0).abs() < 0.8, "어림 {est}");
    }

    #[test]
    fn flat_image_is_zero_and_small_or_mismatched_input_is_none() {
        let g: Gray8 = Image {
            w: 100,
            h: 100,
            data: vec![77; 10000],
        };
        assert_eq!(estimate_noise_dn(&g, &full(100, 100)), Some(0.0));
        assert_eq!(estimate_noise_dn(&g, &full(99, 100)), None);
        let empty: Mask = Image {
            w: 100,
            h: 100,
            data: vec![0; 10000],
        };
        assert_eq!(estimate_noise_dn(&g, &empty), None);
        let tiny: Gray8 = Image {
            w: 5,
            h: 3,
            data: vec![1; 15],
        };
        assert_eq!(estimate_noise_dn(&tiny, &full(5, 3)), None);
        assert_eq!(noise_at_lag(&g, &full(100, 100), 0), None);
    }

    /// 한 변 `cell` 화소의 네모 grain 모자이크(밝기는 칸마다 다름)에 잡음을 얹는다.
    fn mosaic(w: usize, h: usize, cell: usize, sigma: f64, seed: u64) -> Gray8 {
        let mut g = noisy(w, h, sigma, seed);
        for y in 0..h {
            for x in 0..w {
                let (cx, cy) = (x / cell, y / cell);
                // 칸 번호로 정한 밝기(-60..60 DN): 이웃 칸과 밝기가 뚜렷이 다르다.
                let level = ((cx * 37 + cy * 91) % 7) as i32 * 20 - 60;
                let i = y * w + x;
                g.data[i] = (i32::from(g.data[i]) + level).clamp(0, 255) as u8;
            }
        }
        g
    }

    #[test]
    fn small_grains_do_not_inflate_the_estimate() {
        // 세로 20화소마다 높이 8화소 띠 하나와 높이 3화소 띠 넷: 4화소 떨어진 쌍의 20 %만 같은 띠 안에 놓여서
        // 모든 쌍의 아래쪽 사분위수는 경계에 걸친 쌍으로 정해져 크게 부푼다. 고른 칸 쌍으로 잰 값은 참값 가까이에 남는다.
        let (w, h) = (360, 300);
        let mut g = noisy(w, h, 4.0, 11);
        for y in 0..h {
            // 띠의 밝기: 높이 8화소 띠 -30, 그 아래 높이 3화소 띠 넷은 +30, -10, +25, -20 DN.
            let level = match y % 20 {
                0..=7 => -30,
                r => [30, -10, 25, -20][(r - 8) / 3],
            };
            for x in 0..w {
                let i = y * w + x;
                g.data[i] = (i32::from(g.data[i]) + level).clamp(0, 255) as u8;
            }
        }
        let e = estimate_noise(&g, &full(w, h)).unwrap();
        assert!(e.plain_dn > 6.0, "모든 쌍 {}", e.plain_dn);
        assert!(
            e.sigma_dn < e.plain_dn && (e.sigma_dn - 4.0).abs() < 1.6,
            "어림 {} (모든 쌍 {})",
            e.sigma_dn,
            e.plain_dn
        );
        assert_eq!(estimate_noise_dn(&g, &full(w, h)), Some(e.sigma_dn));
    }

    #[test]
    fn large_grains_keep_the_all_pairs_value() {
        // grain이 화소로 크면 고치기 전 방법(모든 쌍의 사분위수)과 한 치도 다르지 않아야 한다.
        let (w, h) = (360, 300);
        for (cell, sigma) in [(60, 2.0), (60, 4.0), (90, 8.0)] {
            let g = mosaic(w, h, cell, sigma, 5);
            let e = estimate_noise(&g, &full(w, h)).unwrap();
            let plain = noise_at_lag(&g, &full(w, h), NOISE_LAG_PX).unwrap();
            assert_eq!(e.plain_dn, plain);
            assert_eq!(e.sigma_dn, plain, "칸 {cell}, sigma {sigma}");
            assert_eq!(e.smooth_factor(), 1.0);
            assert_eq!(e.effective_dn(), e.sigma_dn);
        }
    }

    #[test]
    fn enlarged_image_has_a_low_near_ratio() {
        // 흰 잡음은 1화소 거리와 4화소 거리에서 같은 크기다(비 1 근처).
        let (w, h) = (200, 160);
        let g = noisy(w, h, 6.0, 9);
        let e = estimate_noise(&g, &full(w, h)).unwrap();
        let r = e.near_ratio.unwrap();
        assert!((r - 1.0).abs() < 0.15, "흰 잡음의 닮음 비 {r}");
        assert_eq!(e.smooth_factor(), 1.0);
        // 가로·세로 4배로 부드럽게 키우면(이웃 화소 사이를 직선으로 메움) 1화소 거리의 차가 훨씬 작아진다.
        let (bw, bh) = (w * 4, h * 4);
        let mut big: Gray8 = Image {
            w: bw,
            h: bh,
            data: vec![0; bw * bh],
        };
        for y in 0..bh {
            for x in 0..bw {
                let (x0, y0) = ((x / 4).min(w - 2), (y / 4).min(h - 2));
                let (fx, fy) = ((x - x0 * 4) as f64 / 4.0, (y - y0 * 4) as f64 / 4.0);
                let at = |xx: usize, yy: usize| f64::from(g.data[yy * w + xx]);
                let top = at(x0, y0) * (1.0 - fx) + at(x0 + 1, y0) * fx;
                let bot = at(x0, y0 + 1) * (1.0 - fx) + at(x0 + 1, y0 + 1) * fx;
                big.data[y * bw + x] =
                    (top * (1.0 - fy) + bot * fy).round().clamp(0.0, 255.0) as u8;
            }
        }
        let e = estimate_noise(&big, &full(bw, bh)).unwrap();
        let r = e.near_ratio.unwrap();
        assert!(r < NOISE_NEAR_RATIO_REF, "키운 그림의 닮음 비 {r}");
        assert!(e.smooth_factor() > 1.0 && e.smooth_factor() <= NOISE_SMOOTH_FACTOR_MAX);
        assert!(e.effective_dn() > e.sigma_dn);
        assert!(
            e.enlarged_weight() > 0.5,
            "키운 정도 {}",
            e.enlarged_weight()
        );
        // 닮음 비가 높으면 0, 잴 수 없었으면 0, 범위 사이는 직선.
        let mut m = e;
        m.near_ratio = Some(0.7);
        assert_eq!(m.enlarged_weight(), 0.0);
        m.near_ratio = None;
        assert_eq!(m.enlarged_weight(), 0.0);
        m.near_ratio = Some(0.5);
        assert!((m.enlarged_weight() - 0.5).abs() < 1e-9);
        m.near_ratio = Some(0.1);
        assert_eq!(m.enlarged_weight(), 1.0);
    }
}
