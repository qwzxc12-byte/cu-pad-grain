//! 경계 민감도 하나로 Canny의 두 문턱을 정한다.
//!
//! 화면에는 "경계 민감도" 하나만 보이고, Canny의 두 문턱은 정한 비율로 함께 움직인다.
//! 식에 들어가는 상수는 모두 이 파일에 있다.
//!
//! 높은 문턱은 민감도에 따라 등비로 바뀐다(민감도가 10 오를 때마다 같은 비율로 내려간다). 문턱이 낮은 쪽에서는
//! 문턱 몇 DN의 차이가 결과를 크게 바꾸므로, 민감도 한 칸의 효과가 어느 자리에서나 비슷하게 하려는 것이다.
//! 상수는 합성 이미지(`pg_eval`의 grain 표)와 공개 이온 채널링 그림으로 맞췄다: 잡음 제거를 거친 영상에서
//! 밝기 차가 수 DN인 약한 grain 경계까지 후보로 잡으려면 높은 문턱이 20~40 안팎이어야 했고, 공개 그림에서
//! 그럴듯했던 높은 문턱은 43~112였다. 이 범위가 민감도 20~70에 오게 했다.

use crate::EdgeError;

/// 경계 민감도의 가장 작은 값(경계를 가장 적게 찾는다).
pub const SENSITIVITY_MIN: f64 = 0.0;
/// 경계 민감도의 가장 큰 값(경계를 가장 많이 찾는다).
pub const SENSITIVITY_MAX: f64 = 100.0;
/// 민감도 0일 때의 높은 문턱.
pub const SENSITIVITY_HIGH_AT_ZERO: f64 = 250.0;
/// 민감도 100일 때의 높은 문턱(높은 문턱의 하한).
pub const SENSITIVITY_HIGH_MIN: f64 = 8.0;
/// 낮은 문턱 / 높은 문턱. 민감도와 상관없이 고정이다.
pub const SENSITIVITY_LOW_RATIO: f64 = 0.4;

/// 경계 민감도(0 ~ 100)를 Canny의 두 문턱 `(low, high)`로 바꾼다.
///
/// ```text
/// high = SENSITIVITY_HIGH_AT_ZERO * (SENSITIVITY_HIGH_MIN / SENSITIVITY_HIGH_AT_ZERO) ^ (sensitivity / 100)
///      = 250 * (8 / 250) ^ (sensitivity / 100)
/// low  = SENSITIVITY_LOW_RATIO * high = 0.4 * high
/// ```
///
/// 민감도가 높을수록 두 문턱이 낮아져 경계를 더 많이 찾는다. 민감도가 10 오르면 문턱은 약 0.71배가 된다.
/// 민감도 0이면 `(100, 250)`, 50이면 약 `(17.9, 44.7)`, 100이면 `(3.2, 8)`이다.
/// 문턱은 L1 기울기 크기(`|dx| + |dy|`, [`crate::canny::canny`]의 `l2_gradient = false`)에 맞춘 값이다.
///
/// 받는 것: `sensitivity`, 0 이상 100 이하의 수.
/// 돌려주는 것: `(low, high)`. 항상 `0 < low < high`이고 `low / high`는 [`SENSITIVITY_LOW_RATIO`]다.
///
/// 오류: `sensitivity`가 NaN이거나 0 ~ 100 범위를 벗어나면 [`EdgeError::BadSensitivity`].
pub fn thresholds_from_sensitivity(sensitivity: f64) -> Result<(f64, f64), EdgeError> {
    // NaN은 어떤 범위에도 들지 않으므로 여기서 함께 걸러진다.
    if !(SENSITIVITY_MIN..=SENSITIVITY_MAX).contains(&sensitivity) {
        return Err(EdgeError::BadSensitivity);
    }
    let t = sensitivity / SENSITIVITY_MAX;
    let high = (SENSITIVITY_HIGH_AT_ZERO
        * (SENSITIVITY_HIGH_MIN / SENSITIVITY_HIGH_AT_ZERO).powf(t))
    .clamp(SENSITIVITY_HIGH_MIN, SENSITIVITY_HIGH_AT_ZERO);
    Ok((SENSITIVITY_LOW_RATIO * high, high))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn close(a: f64, b: f64) -> bool {
        (a - b).abs() < 1e-9
    }

    #[test]
    fn end_points_and_middle() {
        let (low, high) = thresholds_from_sensitivity(0.0).unwrap();
        assert!(close(low, 100.0) && close(high, 250.0), "{low} {high}");
        let (low, high) = thresholds_from_sensitivity(50.0).unwrap();
        let mid = (250.0f64 * 8.0).sqrt();
        assert!(close(low, 0.4 * mid) && close(high, mid), "{low} {high}");
        let (low, high) = thresholds_from_sensitivity(100.0).unwrap();
        assert!(close(low, 3.2) && close(high, 8.0), "{low} {high}");
        // 민감도 10마다 같은 비율로 내려간다.
        let (_, h40) = thresholds_from_sensitivity(40.0).unwrap();
        let (_, h60) = thresholds_from_sensitivity(60.0).unwrap();
        assert!(close(h40 / mid, mid / h60), "{h40} {h60}");
    }

    #[test]
    fn higher_sensitivity_means_lower_thresholds_with_fixed_ratio() {
        let mut previous = thresholds_from_sensitivity(0.0).unwrap();
        for step in 1..=1000 {
            let s = f64::from(step) * 0.1;
            let (low, high) = thresholds_from_sensitivity(s.min(SENSITIVITY_MAX)).unwrap();
            assert!(low > 0.0 && low < high, "s={s}");
            assert!(close(low / high, SENSITIVITY_LOW_RATIO), "s={s}");
            assert!(high >= SENSITIVITY_HIGH_MIN, "s={s}");
            assert!(
                high < previous.1 && low < previous.0,
                "s={s}: 문턱이 내려가야 한다"
            );
            previous = (low, high);
        }
    }

    #[test]
    fn rejects_out_of_range() {
        for bad in [
            -0.001,
            100.001,
            -50.0,
            1e9,
            f64::NAN,
            f64::INFINITY,
            f64::NEG_INFINITY,
        ] {
            assert_eq!(
                thresholds_from_sensitivity(bad),
                Err(EdgeError::BadSensitivity),
                "{bad}"
            );
        }
    }
}
