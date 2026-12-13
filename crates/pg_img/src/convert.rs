//! 화소 형식 바꾸기: 16비트 → 8비트(백분위 창), 8비트 ↔ 실수.
//!
//! 16비트 TIFF는 분석을 시작할 때 이 모듈로 한 번만 8비트로 바꾼다. 쓴 창의 값을 함께 돌려주므로
//! 보고서에 그대로 적을 수 있다.

use crate::ops::{OpError, alloc, check, histogram16, percentile_from_histogram};
use crate::{Gray8, Gray16, GrayF32, Mask};

/// 16비트 값을 8비트로 옮길 때 쓰는 창: `lo` 이하는 0, `hi` 이상은 255, 그 사이는 직선.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Window {
    /// 0으로 가는 값(이 값 이하는 모두 0).
    pub lo: f64,
    /// 255로 가는 값(이 값 이상은 모두 255).
    pub hi: f64,
}

impl Window {
    /// 창의 폭이 없는지(`hi > lo`가 아닌지). 명암이 한 값뿐인 영상에서 백분위 창을 잡으면 이렇게 된다.
    pub fn is_degenerate(&self) -> bool {
        self.hi.is_nan() || self.lo.is_nan() || self.hi <= self.lo
    }
}

/// 16비트 값 하나를 창에 따라 8비트로 옮긴다. [`apply_window`]가 화소마다 쓰는 규칙이다.
///
/// - `v <= lo`면 0, `v >= hi`면 255.
/// - 그 사이면 `t = (v - lo) * 255 / (hi - lo)`를 `f64`로 계산해 **가장 가까운 정수**로 옮긴다.
///   딱 절반(`.5`)이면 올린다.
/// - 창의 폭이 없으면(`hi <= lo`) `v <= lo`는 0, `v > lo`는 255.
pub fn window_value(v: u16, win: Window) -> u8 {
    let x = f64::from(v);
    if win.is_degenerate() {
        return if x > win.lo { 255 } else { 0 };
    }
    if x <= win.lo {
        return 0;
    }
    if x >= win.hi {
        return 255;
    }
    let t = (x - win.lo) * 255.0 / (win.hi - win.lo);
    // round()는 절반을 0에서 먼 쪽으로 보낸다. t는 0 이상이므로 "절반은 올림"이 된다.
    // 실수 → 정수 변환은 범위를 벗어나면 끝값으로 잘린다.
    t.round() as u8
}

/// 백분위로 창을 잡는다: `lo`는 백분위 `lo_pct`의 값, `hi`는 백분위 `hi_pct`의 값.
///
/// 백분위의 정의는 [`crate::ops::percentile_from_histogram`](numpy `percentile`의 기본 방식)과 같다.
/// `mask`가 있으면 마스크가 0이 아닌 화소만으로 백분위를 구한다(데이터 바처럼 창을 흐리는 부분을 빼는 데 쓴다).
/// 흔히 `lo_pct = 0.1`, `hi_pct = 99.9`를 쓴다.
///
/// 오류: `0 <= lo_pct < hi_pct <= 100`이 아니면 [`OpError::BadParam`], 영상과 마스크의 크기가 다르면
/// [`OpError::SizeMismatch`], 마스크 안에 화소가 없으면 [`OpError::NoPixels`].
pub fn percentile_window(
    img: &Gray16,
    lo_pct: f64,
    hi_pct: f64,
    mask: Option<&Mask>,
) -> Result<Window, OpError> {
    let in_range = |p: f64| !p.is_nan() && (0.0..=100.0).contains(&p);
    if !in_range(lo_pct) || !in_range(hi_pct) || lo_pct >= hi_pct {
        return Err(OpError::BadParam(
            "백분위 창은 0 <= 아래 < 위 <= 100 이어야 합니다",
        ));
    }
    let hist = histogram16(img, mask)?;
    let lo = percentile_from_histogram(&hist, lo_pct)?;
    let hi = percentile_from_histogram(&hist, hi_pct)?;
    Ok(Window { lo, hi })
}

/// 정해진 창으로 16비트 영상을 8비트로 바꾼다. 화소마다 [`window_value`]의 규칙을 쓴다.
///
/// 오류: 창의 값이 유한하지 않으면 [`OpError::BadParam`]. 폭이 없는 창(`hi <= lo`)은 오류가 아니다
/// (결과는 0과 255뿐인 영상).
pub fn apply_window(img: &Gray16, win: Window) -> Result<Gray8, OpError> {
    check(img)?;
    if !win.lo.is_finite() || !win.hi.is_finite() {
        return Err(OpError::BadParam("창의 값이 유한한 수가 아닙니다"));
    }
    // 값 65536가지의 결과를 표로 만들어 두고 화소마다 찾아 쓴다.
    let lut: Vec<u8> = (0..=u16::MAX).map(|v| window_value(v, win)).collect();
    let mut out = alloc(img.w, img.h, 0u8)?;
    for (o, &v) in out.data.iter_mut().zip(&img.data) {
        *o = lut[usize::from(v)];
    }
    Ok(out)
}

/// 16비트 영상을 백분위 창으로 8비트로 바꾸고, **쓴 창의 값**을 함께 돌려준다.
///
/// [`percentile_window`]로 창을 잡고 [`apply_window`]로 바꾼 것과 같다. 마스크는 창을 잡는 데만 쓰고,
/// 바꾸기는 모든 화소에 한다. 창의 폭이 없으면([`Window::is_degenerate`]) 명암이 한 값뿐인 영상이므로
/// 부르는 쪽에서 경고한다.
pub fn gray16_to_gray8(
    img: &Gray16,
    lo_pct: f64,
    hi_pct: f64,
    mask: Option<&Mask>,
) -> Result<(Gray8, Window), OpError> {
    let win = percentile_window(img, lo_pct, hi_pct, mask)?;
    let out = apply_window(img, win)?;
    Ok((out, win))
}

/// 8비트 영상을 실수 영상으로 바꾼다. 값은 그대로다(0~255, 나누지 않는다).
pub fn gray8_to_f32(img: &Gray8) -> Result<GrayF32, OpError> {
    check(img)?;
    let mut out = alloc(img.w, img.h, 0.0f32)?;
    for (o, &v) in out.data.iter_mut().zip(&img.data) {
        *o = f32::from(v);
    }
    Ok(out)
}

/// 실수 영상을 8비트 영상으로 바꾼다.
///
/// 반올림: **가장 가까운 정수**로, 딱 절반(`.5`)이면 0에서 먼 쪽으로(양수는 올림). 0보다 작으면 0,
/// 255보다 크면 255로 자른다. NaN은 0, `+무한대`는 255, `-무한대`는 0이 된다.
pub fn f32_to_gray8(img: &GrayF32) -> Result<Gray8, OpError> {
    check(img)?;
    let mut out = alloc(img.w, img.h, 0u8)?;
    for (o, &v) in out.data.iter_mut().zip(&img.data) {
        // Windows GNU의 roundf는 0.5 바로 아래의 f32를 1로 올릴 수 있다.
        // 유효 범위에서는 f64로 확장한 뒤 0.5를 더해야 경계 직전 값이 보존된다.
        // u8 변환이 소수부를 버리고, 음수와 범위 초과 값은 끝값으로 자른다.
        *o = (f64::from(v) + 0.5) as u8;
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Image;

    #[test]
    fn window_value_rules() {
        // 폭이 255인 창: 값 차이가 그대로 8비트 값.
        let w = Window {
            lo: 100.0,
            hi: 355.0,
        };
        assert_eq!(window_value(0, w), 0);
        assert_eq!(window_value(100, w), 0);
        assert_eq!(window_value(101, w), 1);
        assert_eq!(window_value(227, w), 127);
        assert_eq!(window_value(354, w), 254);
        assert_eq!(window_value(355, w), 255);
        assert_eq!(window_value(65535, w), 255);
        // 폭이 510인 창: 홀수 값은 딱 절반에 걸려 올라간다.
        let w = Window { lo: 0.0, hi: 510.0 };
        assert_eq!(window_value(0, w), 0);
        assert_eq!(window_value(1, w), 1); // 0.5 → 1
        assert_eq!(window_value(2, w), 1);
        assert_eq!(window_value(3, w), 2); // 1.5 → 2
        assert_eq!(window_value(255, w), 128); // 127.5 → 128
        assert_eq!(window_value(509, w), 255); // 254.5 → 255
        assert_eq!(window_value(510, w), 255);
        // 폭이 없는 창
        let w = Window {
            lo: 300.0,
            hi: 300.0,
        };
        assert!(w.is_degenerate());
        assert_eq!(
            (
                window_value(299, w),
                window_value(300, w),
                window_value(301, w)
            ),
            (0, 0, 255)
        );
        let w = Window {
            lo: 300.0,
            hi: 200.0,
        };
        assert_eq!(
            (
                window_value(250, w),
                window_value(300, w),
                window_value(301, w)
            ),
            (0, 0, 255)
        );
        assert!(
            Window {
                lo: f64::NAN,
                hi: 1.0
            }
            .is_degenerate()
        );
        assert_eq!(
            window_value(
                5,
                Window {
                    lo: f64::NAN,
                    hi: 1.0
                }
            ),
            0
        );
        assert!(!Window { lo: 0.0, hi: 1.0 }.is_degenerate());
    }

    #[test]
    fn window_lut_is_monotone_and_hits_both_ends() {
        for win in [
            Window {
                lo: 0.0,
                hi: 65535.0,
            },
            Window {
                lo: 1234.5,
                hi: 40000.25,
            },
            Window {
                lo: 30000.0,
                hi: 30001.0,
            },
            Window {
                lo: -500.0,
                hi: 70000.0,
            },
        ] {
            let mut prev = 0u8;
            for v in 0..=u16::MAX {
                let q = window_value(v, win);
                assert!(q >= prev, "{win:?} v={v}");
                prev = q;
            }
        }
        assert_eq!(
            window_value(
                0,
                Window {
                    lo: 0.0,
                    hi: 65535.0
                }
            ),
            0
        );
        assert_eq!(
            window_value(
                65535,
                Window {
                    lo: 0.0,
                    hi: 65535.0
                }
            ),
            255
        );
        assert_eq!(
            window_value(
                257,
                Window {
                    lo: 0.0,
                    hi: 65535.0
                }
            ),
            1
        ); // 65535 / 255 = 257
        assert_eq!(
            window_value(
                128,
                Window {
                    lo: 0.0,
                    hi: 65535.0
                }
            ),
            0
        ); // 0.498 → 0
        assert_eq!(
            window_value(
                129,
                Window {
                    lo: 0.0,
                    hi: 65535.0
                }
            ),
            1
        ); // 0.502 → 1
    }

    #[test]
    fn sixteen_to_eight_with_percentile_window() {
        // 값 0, 1000, 2000, ..., 10000 (11개): 백분위 10은 1000, 90은 9000.
        let data: Vec<u16> = (0..11).map(|i| i * 1000).collect();
        let img = Gray16::from_vec(11, 1, data).unwrap();
        let (out, win) = gray16_to_gray8(&img, 10.0, 90.0, None).unwrap();
        assert_eq!(
            win,
            Window {
                lo: 1000.0,
                hi: 9000.0
            }
        );
        // (v - 1000) * 255 / 8000: 2000 → 31.875 → 32, 5000 → 127.5 → 128, 8000 → 223.125 → 223
        assert_eq!(
            out.data,
            vec![0, 0, 32, 64, 96, 128, 159, 191, 223, 255, 255]
        );
        // 0~100이면 최솟값과 최댓값이 창이 된다.
        let (out, win) = gray16_to_gray8(&img, 0.0, 100.0, None).unwrap();
        assert_eq!(
            win,
            Window {
                lo: 0.0,
                hi: 10000.0
            }
        );
        assert_eq!((out.data[0], out.data[5], out.data[10]), (0, 128, 255));
        // 마스크로 창을 잡는 화소를 고른다(바꾸기는 모든 화소에 한다).
        let mask = Mask::from_vec(11, 1, vec![0, 0, 1, 1, 1, 1, 1, 0, 0, 0, 0]).unwrap();
        let (out, win) = gray16_to_gray8(&img, 0.0, 100.0, Some(&mask)).unwrap();
        assert_eq!(
            win,
            Window {
                lo: 2000.0,
                hi: 6000.0
            }
        );
        assert_eq!(
            out.data,
            vec![0, 0, 0, 64, 128, 191, 255, 255, 255, 255, 255]
        );
    }

    #[test]
    fn flat_image_gives_degenerate_window() {
        let img = Gray16::from_vec(3, 2, vec![777; 6]).unwrap();
        let (out, win) = gray16_to_gray8(&img, 0.1, 99.9, None).unwrap();
        assert_eq!(
            win,
            Window {
                lo: 777.0,
                hi: 777.0
            }
        );
        assert!(win.is_degenerate());
        assert_eq!(out.data, vec![0; 6]);
    }

    #[test]
    fn conversion_errors() {
        let img = Gray16::from_vec(2, 2, vec![1, 2, 3, 4]).unwrap();
        for (lo, hi) in [
            (-1.0, 50.0),
            (10.0, 101.0),
            (50.0, 50.0),
            (60.0, 40.0),
            (f64::NAN, 50.0),
            (1.0, f64::NAN),
        ] {
            assert!(
                matches!(
                    gray16_to_gray8(&img, lo, hi, None),
                    Err(OpError::BadParam(_))
                ),
                "{lo} {hi}"
            );
        }
        let none: Mask = Image::new(2, 2);
        assert_eq!(
            gray16_to_gray8(&img, 1.0, 99.0, Some(&none)),
            Err(OpError::NoPixels)
        );
        let small: Mask = Image::new(1, 2);
        assert_eq!(
            gray16_to_gray8(&img, 1.0, 99.0, Some(&small)),
            Err(OpError::SizeMismatch {
                a: (2, 2),
                b: (1, 2)
            })
        );
        let empty: Gray16 = Image::new(0, 0);
        assert_eq!(
            gray16_to_gray8(&empty, 1.0, 99.0, None),
            Err(OpError::Empty)
        );
        assert_eq!(
            apply_window(&empty, Window { lo: 0.0, hi: 1.0 }),
            Err(OpError::Empty)
        );
        assert!(matches!(
            apply_window(
                &img,
                Window {
                    lo: f64::NAN,
                    hi: 1.0
                }
            ),
            Err(OpError::BadParam(_))
        ));
        assert!(matches!(
            apply_window(
                &img,
                Window {
                    lo: 0.0,
                    hi: f64::INFINITY
                }
            ),
            Err(OpError::BadParam(_))
        ));
        assert_eq!(
            apply_window(&img, Window { lo: 2.0, hi: 2.0 })
                .unwrap()
                .data,
            vec![0, 0, 255, 255]
        );
    }

    #[test]
    fn eight_bit_and_float() {
        let img = Gray8::from_vec(3, 1, vec![0, 127, 255]).unwrap();
        let f = gray8_to_f32(&img).unwrap();
        assert_eq!(f.data, vec![0.0, 127.0, 255.0]);
        assert_eq!(f32_to_gray8(&f).unwrap(), img);
        // 반올림과 자르기
        let f = GrayF32::from_vec(
            12,
            1,
            vec![
                -3.0,
                -0.4,
                0.49,
                0.5,
                1.5,
                2.5,
                254.49,
                254.5,
                255.4,
                300.0,
                f32::NAN,
                f32::INFINITY,
            ],
        )
        .unwrap();
        assert_eq!(
            f32_to_gray8(&f).unwrap().data,
            vec![0, 0, 0, 1, 2, 3, 254, 255, 255, 255, 0, 255]
        );
        assert_eq!(
            f32_to_gray8(&GrayF32::from_vec(1, 1, vec![f32::NEG_INFINITY]).unwrap())
                .unwrap()
                .data,
            vec![0]
        );
        // 0.5의 직전 값(0.499_999_97)부터 254.5까지 모든 반올림 경계를 검사한다.
        for low in 0..255u8 {
            let half = f32::from(low) + 0.5;
            let ramp = GrayF32::from_vec(3, 1, vec![half.next_down(), half, half.next_up()]).unwrap();
            assert_eq!(f32_to_gray8(&ramp).unwrap().data, vec![low, low + 1, low + 1]);
        }
        let empty: Gray8 = Image::new(0, 1);
        assert_eq!(gray8_to_f32(&empty), Err(OpError::Empty));
        let empty: GrayF32 = Image::new(1, 0);
        assert_eq!(f32_to_gray8(&empty), Err(OpError::Empty));
    }
}
