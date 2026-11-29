//! 16비트 → 8비트 변환을 기준 자료(numpy)와 견준다. 자료는 `tools/gen_img_fixtures.py`가 만든다.

mod common;

use common::{Lines, Rng, bits, fixture, int};
use pg_img::convert::{
    Window, apply_window, f32_to_gray8, gray8_to_f32, gray16_to_gray8, percentile_window,
    window_value,
};
use pg_img::ops::{OpError, histogram16, percentile16, stats16};
use pg_img::{Gray8, Gray16, GrayF32, Image, Mask};

#[test]
fn gray16_to_gray8_matches_numpy_reference() {
    let text = fixture("convert16.txt");
    let mut lines = Lines::new(&text);
    let (mut cases, mut degenerate, mut pct_checked, mut pixels) = (0usize, 0usize, 0usize, 0usize);
    while let Some(head) = lines.next_line() {
        let toks: Vec<&str> = head.split_whitespace().collect();
        assert_eq!(toks[0], "case", "{}번째 줄", lines.line_no);
        let name = toks[1];
        let (w, h) = (int(toks[2]), int(toks[3]));
        let (lo_pct, hi_pct) = (bits(toks[5]), bits(toks[6]));
        let data: Vec<u16> = lines
            .hex_pixels(w, h, 4)
            .into_iter()
            .map(|v| v as u16)
            .collect();
        let img = Gray16::from_vec(w, h, data).unwrap();
        let mask = if toks[4] == "1" {
            Some(lines.mask(w, h))
        } else {
            None
        };
        let mask = mask.as_ref();
        let win_toks = lines.keyed("window");
        let want_win = Window {
            lo: bits(win_toks[0]),
            hi: bits(win_toks[1]),
        };
        let want_out: Vec<u8> = lines
            .hex_pixels(w, h, 2)
            .into_iter()
            .map(|v| v as u8)
            .collect();

        let (out, win) = gray16_to_gray8(&img, lo_pct, hi_pct, mask).unwrap();
        // 창의 값은 numpy.percentile과 비트까지 같다.
        assert_eq!(
            (win.lo.to_bits(), win.hi.to_bits()),
            (want_win.lo.to_bits(), want_win.hi.to_bits()),
            "{name}: 창 {win:?} (기준 {want_win:?})"
        );
        assert_eq!((out.w, out.h), (w, h), "{name}");
        if out.data != want_out {
            let at = out
                .data
                .iter()
                .zip(&want_out)
                .position(|(a, b)| a != b)
                .unwrap();
            panic!(
                "{name}: 화소 {at}(값 {})의 결과 {} (기준 {}), 창 {win:?}",
                img.data[at], out.data[at], want_out[at]
            );
        }
        // 나눠서 불러도 같다.
        assert_eq!(
            percentile_window(&img, lo_pct, hi_pct, mask).unwrap(),
            win,
            "{name}"
        );
        assert_eq!(apply_window(&img, win).unwrap(), out, "{name}");
        for (&v, &o) in img.data.iter().zip(&out.data) {
            assert_eq!(window_value(v, win), o, "{name}: 값 {v}");
        }
        // 값이 클수록 결과도 크거나 같다(순서 보존).
        let mut pairs: Vec<(u16, u8)> = img
            .data
            .iter()
            .copied()
            .zip(out.data.iter().copied())
            .collect();
        pairs.sort_unstable();
        assert!(
            pairs.windows(2).all(|p| p[0].1 <= p[1].1),
            "{name}: 순서가 뒤집혔습니다"
        );
        // 창 밖은 0과 255로 잘린다.
        for (&v, &o) in img.data.iter().zip(&out.data) {
            if f64::from(v) <= win.lo {
                assert_eq!(o, 0, "{name}: 값 {v}");
            } else if f64::from(v) >= win.hi && !win.is_degenerate() {
                assert_eq!(o, 255, "{name}: 값 {v}");
            }
        }
        degenerate += usize::from(win.is_degenerate());

        // 16비트 백분위와 통계.
        let hist = histogram16(&img, mask).unwrap();
        assert_eq!(hist.len(), 65536, "{name}");
        let n_inside = match mask {
            Some(m) => m.data.iter().filter(|&&v| v != 0).count(),
            None => w * h,
        };
        assert_eq!(hist.iter().sum::<u64>(), n_inside as u64, "{name}");
        let st = stats16(&img, mask).unwrap();
        assert_eq!(st.count, n_inside as u64, "{name}");
        let mut min_max: Option<(f64, f64)> = None;
        for _ in 0..int(lines.keyed("pct")[0]) {
            let t: Vec<&str> = lines.line().split_whitespace().collect();
            let (p, want) = (bits(t[0]), bits(t[1]));
            let got = percentile16(&img, mask, p).unwrap();
            assert_eq!(
                got.to_bits(),
                want.to_bits(),
                "{name}: 백분위 {p} = {got} (기준 {want})"
            );
            if p == 0.0 {
                min_max = Some((got, min_max.map_or(got, |m| m.1)));
            }
            if p == 100.0 {
                min_max = Some((min_max.map_or(got, |m| m.0), got));
            }
            pct_checked += 1;
        }
        assert_eq!(
            min_max,
            Some((st.min, st.max)),
            "{name}: 백분위 0과 100은 최소·최대"
        );
        pixels += w * h;
        cases += 1;
    }
    assert_eq!((cases, pct_checked), (13, 13 * 12));
    assert_eq!(degenerate, 2, "명암이 한 값뿐인 경우(constant, one_pixel)");
    assert!(pixels > 15_000, "{pixels}");
}

#[test]
fn window_rounding_is_half_up_everywhere() {
    // 폭이 510인 창에서는 값이 1 오를 때마다 결과가 0.5씩 오른다: 홀수 값은 딱 절반이라 올림이 된다.
    let win = Window {
        lo: 1000.0,
        hi: 1510.0,
    };
    for k in 0..=510u16 {
        let want = k.div_ceil(2) as u8; // 0.5는 올림
        assert_eq!(window_value(1000 + k, win), want, "k={k}");
    }
    // 창 끝이 정수이면 "절반은 올림"을 정수 계산으로 정확히 구할 수 있다. 모든 16비트 값에서 그 값과 견준다.
    // (실수 계산에서도 딱 절반인 경우는 정확히 .5로 나오고, 그 밖의 경우는 .5에서 1/(2*폭) 이상 떨어져 있어
    // 반올림 오차로 결과가 바뀌지 않는다.)
    let mut rng = Rng::new(0xC0_2025);
    let all_values = Gray16::from_vec(256, 256, (0..=u16::MAX).collect()).unwrap();
    let mut exact_halves = 0usize;
    for _ in 0..40 {
        let lo = rng.below(60000) as u64;
        let hi = lo + 1 + rng.below(5000) as u64; // 65535보다 작다
        let win = Window {
            lo: lo as f64,
            hi: hi as f64,
        };
        let out = apply_window(&all_values, win).unwrap();
        for v in 0..=u16::MAX {
            let x = u64::from(v);
            let want = if x <= lo {
                0
            } else if x >= hi {
                255
            } else {
                // 절반 올림: floor((x - lo) * 255 / (hi - lo) + 1/2) = (2 * (x - lo) * 255 + (hi - lo)) / (2 * (hi - lo))
                exact_halves += usize::from((2 * (x - lo) * 255) % (2 * (hi - lo)) == hi - lo);
                ((2 * (x - lo) * 255 + (hi - lo)) / (2 * (hi - lo))) as u8
            };
            assert_eq!(out.data[usize::from(v)], want, "창 [{lo}, {hi}] 값 {v}");
        }
    }
    assert!(
        exact_halves > 0,
        "딱 절반인 경우가 하나도 시험되지 않았습니다"
    );
}

#[test]
fn window_errors_and_edge_cases() {
    let img = Gray16::from_vec(2, 2, vec![10, 20, 30, 40]).unwrap();
    let bad = |r: Result<Window, OpError>| matches!(r, Err(OpError::BadParam(_)));
    assert!(bad(percentile_window(&img, 50.0, 50.0, None)));
    assert!(bad(percentile_window(&img, 60.0, 40.0, None)));
    assert!(bad(percentile_window(&img, -0.1, 99.0, None)));
    assert!(bad(percentile_window(&img, 1.0, 100.1, None)));
    assert!(bad(percentile_window(&img, f64::NAN, 99.0, None)));
    assert!(bad(percentile_window(&img, 1.0, f64::NAN, None)));
    // 마스크 크기가 다르면 오류, 마스크가 모두 0이면 화소 없음.
    let small: Mask = Image::filled(1, 2, 1);
    assert!(matches!(
        percentile_window(&img, 1.0, 99.0, Some(&small)),
        Err(OpError::SizeMismatch { .. })
    ));
    let none: Mask = Image::filled(2, 2, 0);
    assert_eq!(
        percentile_window(&img, 1.0, 99.0, Some(&none)),
        Err(OpError::NoPixels)
    );
    assert_eq!(
        gray16_to_gray8(&img, 1.0, 99.0, Some(&none)).map(|r| r.1),
        Err(OpError::NoPixels)
    );
    // 빈 영상.
    let empty: Gray16 = Image::filled(0, 3, 0);
    assert_eq!(
        gray16_to_gray8(&empty, 1.0, 99.0, None).map(|r| r.1),
        Err(OpError::Empty)
    );
    assert_eq!(
        apply_window(&empty, Window { lo: 0.0, hi: 1.0 }),
        Err(OpError::Empty)
    );
    // 창의 값이 유한하지 않으면 오류.
    for win in [
        Window {
            lo: f64::NAN,
            hi: 1.0,
        },
        Window {
            lo: 0.0,
            hi: f64::INFINITY,
        },
        Window {
            lo: f64::NEG_INFINITY,
            hi: 9.0,
        },
    ] {
        assert!(
            matches!(apply_window(&img, win), Err(OpError::BadParam(_))),
            "{win:?}"
        );
    }
    // 전체 범위 창: 0 → 0, 65535 → 255, 가운데는 직선.
    let full = Window {
        lo: 0.0,
        hi: 65535.0,
    };
    assert_eq!(
        (
            window_value(0, full),
            window_value(65535, full),
            window_value(32768, full)
        ),
        (0, 255, 128)
    );
    assert_eq!(window_value(128, full), 0); // 128 * 255 / 65535 = 0.498...
    assert_eq!(window_value(129, full), 1); // 0.5019...
    // 폭이 없는 창: lo 이하는 0, 초과는 255.
    let flat = Window { lo: 20.0, hi: 20.0 };
    assert!(flat.is_degenerate());
    assert_eq!(apply_window(&img, flat).unwrap().data, vec![0, 0, 255, 255]);
    // 거꾸로 된 창도 폭이 없는 것으로 다룬다.
    let reversed = Window { lo: 30.0, hi: 10.0 };
    assert!(reversed.is_degenerate());
    assert_eq!(
        apply_window(&img, reversed).unwrap().data,
        vec![0, 0, 0, 255]
    );
}

#[test]
fn gray8_and_f32_round_trip() {
    let mut rng = Rng::new(0xF32);
    let data: Vec<u8> = (0..37 * 23).map(|_| rng.below(256) as u8).collect();
    let img = Gray8::from_vec(37, 23, data).unwrap();
    let f = gray8_to_f32(&img).unwrap();
    assert_eq!((f.w, f.h), (37, 23));
    assert!(
        f.data
            .iter()
            .zip(&img.data)
            .all(|(&a, &b)| a == f32::from(b))
    );
    assert_eq!(f32_to_gray8(&f).unwrap(), img);
    // 반올림과 자르기.
    let vals: Vec<f32> = vec![
        -1.0e9,
        -0.51,
        -0.5,
        -0.49,
        0.0,
        0.49,
        0.5,
        1.5,
        2.5,
        254.49,
        254.5,
        255.0,
        255.49,
        255.5,
        1.0e9,
        f32::NAN,
        f32::INFINITY,
        f32::NEG_INFINITY,
    ];
    let want: Vec<u8> = vec![
        0, 0, 0, 0, 0, 0, 1, 2, 3, 254, 255, 255, 255, 255, 255, 0, 255, 0,
    ];
    let g = GrayF32::from_vec(vals.len(), 1, vals).unwrap();
    assert_eq!(f32_to_gray8(&g).unwrap().data, want);
    // 빈 영상은 오류.
    let empty8: Gray8 = Image::filled(4, 0, 0);
    assert_eq!(gray8_to_f32(&empty8), Err(OpError::Empty));
    let empty_f: GrayF32 = Image::filled(0, 0, 0.0);
    assert_eq!(f32_to_gray8(&empty_f), Err(OpError::Empty));
    // 길이가 맞지 않는 영상(필드를 직접 고친 경우)도 멈추지 않고 오류를 돌려준다.
    let mut broken = img.clone();
    broken.data.truncate(10);
    assert!(matches!(
        gray8_to_f32(&broken),
        Err(OpError::Malformed { .. })
    ));
}
