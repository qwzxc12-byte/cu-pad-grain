//! 영상 대비 어림과 대비 맞춤.
//!
//! 이온 채널링 영상에서 grain 밝기가 퍼진 폭은 장비 설정(밝기·대비 손잡이, 검출기)에 따라 영상마다 다르다.
//! 경계 판정의 문턱(Canny 문턱, "밝기 차 없음" 문턱 등)을 절대 DN으로 두면, 대비가 낮게 찍힌 영상에서는
//! 같은 grain 경계가 문턱 아래로 내려가 덜 나뉜다. 그래서 분석 영역의 밝기 퍼짐을 재고, 문턱을 그 퍼짐에
//! 비례하게 쓴다. 설정 화면의 값은 "퍼짐이 [`CONTRAST_REF_DN`]인 영상에서의 DN"으로 읽는다.
//!
//! - 퍼짐([`estimate_contrast_dn`]): 분석 영역 안을 4x4 화소 칸으로 나눠 칸 평균을 모으고, 그 5 % 자리와 95 % 자리의
//!   차를 쓴다. 칸 평균을 쓰는 까닭은 화소 잡음이 퍼짐을 부풀리지 않게 하려는 것이고(잡음 σ가 1/4쯤으로 준다),
//!   양 끝 5 %를 버리는 까닭은 구멍·밝은 테·윤곽 근처의 화소에 흔들리지 않게 하려는 것이다.
//! - 배수([`contrast_factor`]): `max(min(퍼짐, 기준), 14 x 잡음) / 기준`을 [`CONTRAST_FACTOR_RANGE`] 안으로 자르고
//!   [`CONTRAST_FACTOR_STEP`] 단위로 맞춘 값. 1보다 작으면 대비가 낮은 영상이다. 대비가 기준보다 높은 영상에서는
//!   문턱을 올리지 않고(1), 잡음이 퍼짐에 견주어 큰 영상에서는 잡음에 맞춰 덜 낮추거나 올린다.
//! - 쓰는 곳: (1) CLAHE 앞에서 잡음 제거 결과를 `1 / 배수`배로 늘린다([`stretch_about`]). CLAHE와 Canny는 기준 대비로
//!   맞춘 영상을 보므로 경계 민감도가 같은 값이면 같은 뜻이 된다. (2) 영역 나누기의 DN 문턱(약한 경계 밝기 차,
//!   밝기 차 없음 문턱, 쌍정 띠 밝기 차)에는 잡음과 퍼짐으로 정한 문턱 단위([`threshold_unit`])를 곱한다.
//!   영역 나누기는 늘리지 않은 잡음 제거 결과를 본다.
//!
//! 결과는 화소 값만으로 정해지므로 스레드 수와 상관없이 같다.

use pg_img::{Gray8, Image, Mask};

/// 원본 ROI에서 구한 밝기 분포와 잡음으로 CLAHE 앞의 중심·배수를 정한다.
pub fn stretch_parameters(
    contrast: Option<(f64, f64)>, noise: Option<f64>, enlarged_weight: f64,
) -> (f64, Option<(f64, f64)>) {
    let mut factor = contrast_factor(contrast.map(|(spread, _)| spread), noise);
    if factor < 1.0 && enlarged_weight > 0.0 {
        factor = ((factor + enlarged_weight * (1.0 - factor)) * 20.0).round() / 20.0;
    }
    let stretch = contrast.filter(|_| factor != 1.0)
        .map(|(_, mid)| ((mid / 4.0).round() * 4.0, 1.0 / factor));
    (factor, stretch)
}

/// 경계 검출과 중간 영상 표시에 함께 쓰는 대비 보정 결과.
pub fn prepare_image(
    denoised: &Gray8, roi: &Mask, settings: &crate::Settings, stretch: Option<(f64, f64)>,
) -> Result<Gray8, crate::PipelineError> {
    if !denoised.same_size(roi) {
        return Err(crate::PipelineError::SizeMismatch {
            what: "대비 보정 ROI", expected: (denoised.w, denoised.h), actual: (roi.w, roi.h),
        });
    }
    if roi.w.checked_mul(roi.h) != Some(roi.data.len()) {
        return Err(crate::PipelineError::BadImage { w: roi.w, h: roi.h, len: roi.data.len() });
    }
    let (nx, ny) = settings.clahe_tiles(denoised.w, denoised.h);
    let stretched = stretch.map(|(center, gain)| stretch_about(denoised, center, gain));
    let mut output = pg_edge::clahe(stretched.as_ref().unwrap_or(denoised), settings.clahe_clip_limit, nx, ny)?;
    if settings.enhance_weak_steps {
        crate::weak_steps::enhance(&mut output, roi);
    }
    Ok(output)
}

/// 대비 맞춤의 기준 퍼짐(DN). 설정의 DN 문턱은 분석 영역의 밝기 퍼짐이 이 값인 영상을 기준으로 적는다.
///
/// 단위를 정하는 값이다: 이 값을 바꾸면 같은 뜻의 설정값이 같은 비율로 바뀔 뿐이다. 0~255의 절반인 128로 두었다.
pub const CONTRAST_REF_DN: f64 = 128.0;

/// 대비 배수의 범위. 퍼짐을 잘못 잰 영상(grain이 몇 개뿐인 영역 등)에서 문턱이 지나치게 움직이지 않게 한다.
pub const CONTRAST_FACTOR_RANGE: (f64, f64) = (0.25, 2.0);

/// 대비 배수를 맞추는 단위. 분석 영역을 조금 고쳐 퍼짐이 살짝 달라져도 배수가 그대로면 뒤 단계를 다시 하지 않는다.
pub const CONTRAST_FACTOR_STEP: f64 = 0.05;

/// 퍼짐을 재는 칸의 한 변(화소).
pub const CONTRAST_BLOCK_PX: usize = 4;

/// 퍼짐 어림에 필요한 최소 칸 수. 이보다 적으면 어림하지 않는다.
pub const CONTRAST_MIN_BLOCKS: u64 = 200;

/// 분석 영역 안의 밝기 퍼짐(DN): 4x4 칸 평균의 5 % 자리와 95 % 자리의 차, 그리고 두 자리의 가운데 밝기.
///
/// 돌려주는 것: `(퍼짐, 가운데 밝기)`. 칸은 16화소가 모두 영역 안일 때만 센다. 영역이 너무 작거나 크기가 맞지 않으면
/// `None`.
pub fn estimate_contrast(image: &Gray8, region: &Mask) -> Option<(f64, f64)> {
    let (w, h) = (image.w, image.h);
    let n = w.checked_mul(h)?;
    if region.w != w || region.h != h || image.data.len() != n || region.data.len() != n {
        return None;
    }
    let b = CONTRAST_BLOCK_PX;
    // 칸 합(0~255x16)을 4로 나눈 값(0~1020)의 히스토그램: 1/4 DN 단위.
    let mut hist = vec![0u64; 255 * 4 + 1];
    let mut total = 0u64;
    for by in 0..h / b {
        for bx in 0..w / b {
            let mut sum = 0u32;
            let mut inside = true;
            'cell: for y in by * b..by * b + b {
                let row = y * w;
                for x in bx * b..bx * b + b {
                    if region.data[row + x] == 0 {
                        inside = false;
                        break 'cell;
                    }
                    sum += u32::from(image.data[row + x]);
                }
            }
            if inside {
                hist[(sum / 4) as usize] += 1;
                total += 1;
            }
        }
    }
    if total < CONTRAST_MIN_BLOCKS {
        return None;
    }
    let at = |q: f64| -> f64 {
        let want = total as f64 * q;
        let mut below = 0u64;
        for (k, &c) in hist.iter().enumerate() {
            if c > 0 && (below + c) as f64 >= want {
                let frac = ((want - below as f64) / c as f64).clamp(0.0, 1.0);
                return (k as f64 + frac) / 4.0;
            }
            below += c;
        }
        255.0
    };
    let (lo, hi) = (at(0.05), at(0.95));
    Some(((hi - lo).max(0.0), (hi + lo) / 2.0))
}

/// [`estimate_contrast`]의 퍼짐만 돌려준다.
pub fn estimate_contrast_dn(image: &Gray8, region: &Mask) -> Option<f64> {
    estimate_contrast(image, region).map(|(spread, _)| spread)
}

/// 대비 맞춤이 지키는 최소 신호 대 잡음비: 퍼짐이 `CONTRAST_MIN_SNR x 잡음 σ`보다 작은 영상은 퍼짐이 그 값인
/// 것으로 본다. 대비가 낮은 영상을 늘리면 잡음도 함께 커지는데, 잡음이 퍼짐의 1/14(약 7 %)를 넘게 되면
/// 잡음이 만든 가짜 경계가 문턱을 넘기 시작한다. 그보다 더는 늘리지 않고, 덜 나뉘는 쪽으로 둔다.
pub const CONTRAST_MIN_SNR: f64 = 14.0;

/// 퍼짐과 잡음에서 대비 배수를 정한다.
///
/// `배수 = max(min(퍼짐, CONTRAST_REF_DN), CONTRAST_MIN_SNR x 잡음) / CONTRAST_REF_DN`을 범위 안으로 자르고
/// [`CONTRAST_FACTOR_STEP`] 단위로 맞춘다.
/// - 퍼짐이 기준보다 작으면(대비가 낮은 영상) 그만큼 문턱을 낮춘다.
/// - 퍼짐이 기준보다 커도 문턱을 올리지 않는다: 문턱의 바닥은 잡음이 정하는데 잡음은 대비와 함께 커지지 않는다.
/// - 잡음이 퍼짐에 견주어 크면([`CONTRAST_MIN_SNR`]) 그 잡음에 맞춰 배수를 올린다.
///
/// 퍼짐을 잴 수 없었거나(`None`) 유한한 양수가 아니면 1(맞추지 않음). 잡음을 잴 수 없었으면 잡음 항을 쓰지 않는다.
pub fn contrast_factor(spread_dn: Option<f64>, noise_dn: Option<f64>) -> f64 {
    let Some(s) = spread_dn.filter(|v| v.is_finite() && *v > 0.0) else {
        return 1.0;
    };
    let noise = noise_dn
        .filter(|v| v.is_finite() && *v > 0.0)
        .unwrap_or(0.0);
    let f = (s.min(CONTRAST_REF_DN).max(CONTRAST_MIN_SNR * noise) / CONTRAST_REF_DN)
        .clamp(CONTRAST_FACTOR_RANGE.0, CONTRAST_FACTOR_RANGE.1);
    ((f / CONTRAST_FACTOR_STEP).round() * CONTRAST_FACTOR_STEP)
        .clamp(CONTRAST_FACTOR_RANGE.0, CONTRAST_FACTOR_RANGE.1)
}

/// 문턱 단위의 기준 잡음(DN). 설정의 DN 문턱은 잡음 σ가 이 값이고 밝기 퍼짐이 [`CONTRAST_REF_DN`]인 영상을
/// 기준으로 적는다. 단위를 정하는 값이다([`crate::settings::NOISE_REF_DN`]과 같은 값).
pub const UNIT_REF_NOISE_DN: f64 = 4.0;

/// 문턱 단위의 범위.
pub const UNIT_RANGE: (f64, f64) = (0.25, 4.0);

/// 영역 나누기의 DN 문턱(약한 경계 밝기 차, 밝기 차 없음 문턱, 쌍정 띠 밝기 차)에 곱하는 "문턱 단위".
///
/// `단위 = sqrt((잡음 / UNIT_REF_NOISE_DN) x (퍼짐 / CONTRAST_REF_DN))`을 [`UNIT_RANGE`] 안으로 자르고
/// [`CONTRAST_FACTOR_STEP`] 단위로 맞춘 값이다.
///
/// 까닭: "두 영역의 밝기 차가 이보다 작으면 같은 grain"이라는 문턱은 두 가지에 달려 있다.
/// (1) 잡음이 만든 가짜 경계의 밝기 차는 잡음 σ에 비례하므로, 잡음이 크면 문턱도 커야 가짜 경계가 지워진다.
/// (2) 진짜 grain 경계의 밝기 차는 grain 밝기 퍼짐에 비례하므로, 퍼짐이 작으면(대비가 낮으면) 문턱도 작아야
///     진짜 경계가 남는다. 둘 사이에서 잘못 합치는 것과 잘못 남기는 것이 균형을 이루는 문턱은 잡음과 퍼짐
///     모두에 대해 늘되 어느 한쪽에 비례하는 것보다 느리게 는다. 기하 평균은 그 성질을 가진 가장 단순한 꼴이다
///     (경험식이고, 합성 이미지에서 잡음 2~9 DN, 퍼짐 60~170 DN 범위로 확인했다).
///
/// 잡음이나 퍼짐 가운데 잴 수 없었던 것은 기준값으로 본다(둘 다 없으면 1).
pub fn threshold_unit(spread_dn: Option<f64>, noise_dn: Option<f64>) -> f64 {
    let ok = |v: Option<f64>| v.filter(|x| x.is_finite() && *x > 0.0);
    let s = ok(spread_dn).map_or(1.0, |v| v / CONTRAST_REF_DN);
    let n = ok(noise_dn).map_or(1.0, |v| v / UNIT_REF_NOISE_DN);
    let u = (s * n).sqrt().clamp(UNIT_RANGE.0, UNIT_RANGE.1);
    ((u / CONTRAST_FACTOR_STEP).round() * CONTRAST_FACTOR_STEP).clamp(UNIT_RANGE.0, UNIT_RANGE.1)
}

/// 밝기를 `center`를 중심으로 `gain`배 늘린 영상: `v' = (v - center) x gain + 128`(반올림, 0~255로 자름).
///
/// `gain`이 유한한 양수가 아니면 영상을 그대로 복사한다.
pub fn stretch_about(image: &Gray8, center: f64, gain: f64) -> Gray8 {
    if !(gain.is_finite() && gain > 0.0 && center.is_finite()) {
        return image.clone();
    }
    let mut lut = [0u8; 256];
    for (v, slot) in lut.iter_mut().enumerate() {
        *slot = ((v as f64 - center) * gain + 128.0)
            .round()
            .clamp(0.0, 255.0) as u8;
    }
    Image {
        w: image.w,
        h: image.h,
        data: image.data.iter().map(|&v| lut[usize::from(v)]).collect(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn full(w: usize, h: usize) -> Mask {
        Image {
            w,
            h,
            data: vec![1; w * h],
        }
    }

    /// 밝기가 `lo`부터 `hi`까지 고르게 놓인 세로 띠 영상.
    fn ramp(w: usize, h: usize, lo: f64, hi: f64) -> Gray8 {
        let data = (0..w * h)
            .map(|i| {
                let x = (i % w) as f64 / (w - 1) as f64;
                (lo + (hi - lo) * x).round() as u8
            })
            .collect();
        Image { w, h, data }
    }

    #[test]
    fn spread_of_a_uniform_ramp_is_ninety_percent_of_its_range() {
        let g = ramp(400, 80, 40.0, 200.0);
        let (spread, mid) = estimate_contrast(&g, &full(400, 80)).unwrap();
        assert!((spread - 0.9 * 160.0).abs() < 3.0, "{spread}");
        assert!((mid - 120.0).abs() < 2.0, "{mid}");
        // 밝기 범위를 절반으로 줄이면 퍼짐도 절반이다.
        let half = ramp(400, 80, 80.0, 160.0);
        let s2 = estimate_contrast_dn(&half, &full(400, 80)).unwrap();
        assert!((s2 - 0.9 * 80.0).abs() < 3.0, "{s2}");
    }

    #[test]
    fn pixel_noise_and_a_few_outliers_do_not_inflate_the_spread() {
        let (w, h) = (400, 80);
        let mut g = ramp(w, h, 100.0, 140.0);
        // 화소마다 +-6 DN 바둑판 무늬(칸 평균에서는 사라진다)와 밝은 점 몇 개.
        for y in 0..h {
            for x in 0..w {
                let i = y * w + x;
                let d: i32 = if (x + y) % 2 == 0 { 6 } else { -6 };
                g.data[i] = (i32::from(g.data[i]) + d).clamp(0, 255) as u8;
            }
        }
        for k in 0..20 {
            g.data[k * 997 % (w * h)] = 255;
        }
        let s = estimate_contrast_dn(&g, &full(w, h)).unwrap();
        assert!((s - 36.0).abs() < 3.0, "{s}");
    }

    #[test]
    fn small_or_mismatched_input_is_none() {
        let g = ramp(40, 40, 0.0, 255.0);
        assert_eq!(estimate_contrast(&g, &full(40, 40)), None); // 칸 100개뿐
        assert_eq!(estimate_contrast(&g, &full(41, 40)), None);
        let empty: Mask = Image {
            w: 40,
            h: 40,
            data: vec![0; 1600],
        };
        assert_eq!(estimate_contrast(&g, &empty), None);
    }

    #[test]
    fn factor_is_clamped_and_rounded() {
        assert_eq!(contrast_factor(None, Some(3.0)), 1.0);
        assert_eq!(contrast_factor(Some(f64::NAN), None), 1.0);
        assert_eq!(contrast_factor(Some(0.0), None), 1.0);
        assert!((contrast_factor(Some(CONTRAST_REF_DN), None) - 1.0).abs() < 1e-12);
        assert!((contrast_factor(Some(CONTRAST_REF_DN * 0.52), None) - 0.5).abs() < 1e-12);
        assert_eq!(contrast_factor(Some(1.0), None), CONTRAST_FACTOR_RANGE.0);
        // 대비가 기준보다 높아도 문턱을 올리지 않는다.
        assert_eq!(contrast_factor(Some(1e9), None), 1.0);
        assert_eq!(contrast_factor(Some(200.0), Some(2.0)), 1.0);
        // 잡음이 퍼짐의 1/14보다 크면 잡음이 배수를 정한다.
        let low = CONTRAST_REF_DN * 0.5;
        assert!((contrast_factor(Some(low), Some(1.0)) - 0.5).abs() < 1e-12);
        let noisy = contrast_factor(Some(low), Some(0.8 * CONTRAST_REF_DN / CONTRAST_MIN_SNR));
        assert!((noisy - 0.8).abs() < 1e-12, "{noisy}");
        assert_eq!(
            contrast_factor(Some(low), Some(1e9)),
            CONTRAST_FACTOR_RANGE.1
        );
        assert_eq!(contrast_factor(Some(low), Some(f64::NAN)), 0.5);
        // 퍼짐이나 잡음이 클수록 배수가 줄지 않는다.
        let mut last = 0.0;
        for k in 1..600 {
            let f = contrast_factor(Some(k as f64 * 0.5), Some(2.0));
            assert!(f >= last);
            last = f;
        }
        let mut last = 0.0;
        for k in 0..200 {
            let f = contrast_factor(Some(60.0), Some(k as f64 * 0.2));
            assert!(f >= last);
            last = f;
        }
    }

    #[test]
    fn threshold_unit_is_geometric_mean_of_noise_and_spread() {
        assert_eq!(threshold_unit(None, None), 1.0);
        let (s0, n0) = (CONTRAST_REF_DN, UNIT_REF_NOISE_DN);
        assert!((threshold_unit(Some(s0), Some(n0)) - 1.0).abs() < 1e-12);
        // 잡음이 4배면 2배, 퍼짐이 1/4이면 1/2배, 둘 다면 1배.
        assert!((threshold_unit(Some(s0), Some(4.0 * n0)) - 2.0).abs() < 1e-12);
        assert!((threshold_unit(Some(s0 / 4.0), Some(n0)) - 0.5).abs() < 1e-12);
        assert!((threshold_unit(Some(s0 / 4.0), Some(4.0 * n0)) - 1.0).abs() < 1e-12);
        // 영상 전체의 밝기를 g배 하면(잡음과 퍼짐이 함께 g배) 단위도 g배다.
        assert!((threshold_unit(Some(0.5 * s0), Some(0.5 * n0)) - 0.5).abs() < 1e-12);
        // 한쪽만 잴 수 있으면 다른 쪽은 기준값으로 본다. 범위 안으로 자른다.
        assert!((threshold_unit(None, Some(4.0 * n0)) - 2.0).abs() < 1e-12);
        assert!((threshold_unit(Some(s0 / 4.0), Some(f64::NAN)) - 0.5).abs() < 1e-12);
        assert_eq!(threshold_unit(Some(1e-6), Some(1e-6)), UNIT_RANGE.0);
        assert_eq!(threshold_unit(Some(1e9), Some(1e9)), UNIT_RANGE.1);
    }

    #[test]
    fn stretch_maps_center_to_mid_gray_and_scales_differences() {
        let g: Gray8 = Image {
            w: 4,
            h: 1,
            data: vec![90, 100, 110, 250],
        };
        let s = stretch_about(&g, 100.0, 2.0);
        assert_eq!(s.data, vec![108, 128, 148, 255]);
        assert_eq!(stretch_about(&g, 100.0, f64::NAN).data, g.data);
        assert_eq!(stretch_about(&g, 100.0, 0.0).data, g.data);
    }
}
