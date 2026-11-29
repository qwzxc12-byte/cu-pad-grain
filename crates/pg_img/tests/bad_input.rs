//! 잘못된 입력을 넣었을 때 멈추지(panic) 않고 정해진 오류를 돌려주는지, 공개 함수를 하나씩 훑는다.
//! 크기가 0인 영상, 자료 길이가 맞지 않는 영상, 크기 계산이 넘치는 영상, 서로 크기가 다른 영상, 범위를 벗어난 설정값.

use pg_img::convert::{
    Window, apply_window, f32_to_gray8, gray8_to_f32, gray16_to_gray8, percentile_window,
};
use pg_img::geom::{GeomError, LineY, Polygon, Pt};
use pg_img::ops::{
    OpError, Outside, Rect, col_sums, col_sums_f32, crop, flip_horizontal, flip_vertical,
    histogram, histogram16, integral, integral_sq, largest_component, mask_and, mask_bbox,
    mask_count, mask_dilate, mask_erode, mask_not, mask_or, paste, percentile,
    percentile_from_histogram, percentile16, rect_sum, resize_box, row_sums, row_sums_f32,
    simplify_polygon, simplify_polyline, split_mask_by_line, stats, stats_f32,
    stats_from_histogram, stats16, trace_outline,
};
use pg_img::{Gray8, Gray16, GrayF32, Image, Mask};

/// 영상 하나를 받는 함수에 이름을 붙여 모은 것. 결과에서 오류만 꺼내 돌려준다.
type Probe<T> = (&'static str, Box<dyn Fn(&Image<T>) -> Option<OpError>>);

/// 잘못된 영상 네 가지와 멀쩡한 영상 하나를 넣어 본다.
fn sweep<T: Copy + Default + std::fmt::Debug>(probes: &[Probe<T>], one: T) {
    let empty_w: Image<T> = Image {
        w: 0,
        h: 4,
        data: Vec::new(),
    };
    let empty_h: Image<T> = Image {
        w: 4,
        h: 0,
        data: Vec::new(),
    };
    let short: Image<T> = Image {
        w: 4,
        h: 3,
        data: vec![one; 11],
    };
    let long: Image<T> = Image {
        w: 4,
        h: 3,
        data: vec![one; 13],
    };
    let overflow: Image<T> = Image {
        w: usize::MAX,
        h: 2,
        data: Vec::new(),
    };
    let good: Image<T> = Image {
        w: 4,
        h: 3,
        data: vec![one; 12],
    };
    for (name, probe) in probes {
        assert_eq!(probe(&empty_w), Some(OpError::Empty), "{name}: 폭 0");
        assert_eq!(probe(&empty_h), Some(OpError::Empty), "{name}: 높이 0");
        assert_eq!(
            probe(&short),
            Some(OpError::Malformed {
                w: 4,
                h: 3,
                len: 11
            }),
            "{name}: 자료가 짧음"
        );
        assert_eq!(
            probe(&long),
            Some(OpError::Malformed {
                w: 4,
                h: 3,
                len: 13
            }),
            "{name}: 자료가 김"
        );
        assert_eq!(
            probe(&overflow),
            Some(OpError::TooLarge),
            "{name}: 크기 넘침"
        );
        assert_eq!(probe(&good), None, "{name}: 멀쩡한 영상");
    }
}

#[test]
fn single_image_functions_reject_broken_images() {
    let line = LineY::new(1.5, 0.1);
    let win = Window { lo: 0.0, hi: 10.0 };
    let probes8: Vec<Probe<u8>> = vec![
        ("crop", Box::new(|i| crop(i, Rect::new(0, 0, 1, 1)).err())),
        ("flip_horizontal", Box::new(|i| flip_horizontal(i).err())),
        ("flip_vertical", Box::new(|i| flip_vertical(i).err())),
        ("resize_box", Box::new(|i| resize_box(i, 2).err())),
        ("row_sums", Box::new(|i| row_sums(i).err())),
        ("col_sums", Box::new(|i| col_sums(i).err())),
        ("integral", Box::new(|i| integral(i).err())),
        ("integral_sq", Box::new(|i| integral_sq(i).err())),
        ("histogram", Box::new(|i| histogram(i, None).err())),
        ("stats", Box::new(|i| stats(i, None).err())),
        ("percentile", Box::new(|i| percentile(i, None, 50.0).err())),
        ("mask_not", Box::new(|i| mask_not(i).err())),
        ("mask_count", Box::new(|i| mask_count(i).err())),
        ("mask_bbox", Box::new(|i| mask_bbox(i).err())),
        (
            "mask_erode(밖 0)",
            Box::new(|i| mask_erode(i, 1, Outside::Zero).err()),
        ),
        (
            "mask_erode(밖 1)",
            Box::new(|i| mask_erode(i, 1, Outside::One).err()),
        ),
        (
            "mask_erode(r 0)",
            Box::new(|i| mask_erode(i, 0, Outside::Zero).err()),
        ),
        ("mask_dilate", Box::new(|i| mask_dilate(i, 1).err())),
        (
            "split_mask_by_line",
            Box::new(move |i| split_mask_by_line(i, &line).err()),
        ),
        (
            "largest_component",
            Box::new(|i| largest_component(i).err()),
        ),
        ("trace_outline", Box::new(|i| trace_outline(i).err())),
        ("gray8_to_f32", Box::new(|i| gray8_to_f32(i).err())),
        // 같은 영상을 두 번 넣는 꼴(둘 다 깨진 경우).
        ("mask_and", Box::new(|i| mask_and(i, i).err())),
        ("mask_or", Box::new(|i| mask_or(i, i).err())),
        (
            "histogram(마스크)",
            Box::new(|i| histogram(i, Some(i)).err()),
        ),
        ("stats(마스크)", Box::new(|i| stats(i, Some(i)).err())),
        (
            "percentile(마스크)",
            Box::new(|i| percentile(i, Some(i), 10.0).err()),
        ),
        (
            "paste(바탕)",
            Box::new(|i| {
                let mut dst = i.clone();
                let piece: Gray8 = Image::filled(1, 1, 9);
                paste(&mut dst, &piece, 0, 0).err()
            }),
        ),
        (
            "paste(조각)",
            Box::new(|i| {
                let mut dst: Gray8 = Image::filled(8, 8, 0);
                paste(&mut dst, i, 1, 1).err()
            }),
        ),
    ];
    sweep(&probes8, 1u8);

    let probes16: Vec<Probe<u16>> = vec![
        ("crop16", Box::new(|i| crop(i, Rect::new(1, 1, 2, 2)).err())),
        ("flip_horizontal16", Box::new(|i| flip_horizontal(i).err())),
        ("resize_box16", Box::new(|i| resize_box(i, 3).err())),
        ("row_sums16", Box::new(|i| row_sums(i).err())),
        ("col_sums16", Box::new(|i| col_sums(i).err())),
        ("integral16", Box::new(|i| integral(i).err())),
        ("integral_sq16", Box::new(|i| integral_sq(i).err())),
        ("histogram16", Box::new(|i| histogram16(i, None).err())),
        ("stats16", Box::new(|i| stats16(i, None).err())),
        (
            "percentile16",
            Box::new(|i| percentile16(i, None, 99.9).err()),
        ),
        (
            "percentile_window",
            Box::new(|i| percentile_window(i, 0.1, 99.9, None).err()),
        ),
        (
            "apply_window",
            Box::new(move |i| apply_window(i, win).err()),
        ),
        (
            "gray16_to_gray8",
            Box::new(|i| gray16_to_gray8(i, 0.1, 99.9, None).err()),
        ),
    ];
    sweep(&probes16, 7u16);

    let probes_f: Vec<Probe<f32>> = vec![
        ("row_sums_f32", Box::new(|i| row_sums_f32(i).err())),
        ("col_sums_f32", Box::new(|i| col_sums_f32(i).err())),
        ("stats_f32", Box::new(|i| stats_f32(i, None).err())),
        ("f32_to_gray8", Box::new(|i| f32_to_gray8(i).err())),
        ("flip_vertical(f32)", Box::new(|i| flip_vertical(i).err())),
        (
            "crop(f32)",
            Box::new(|i| crop(i, Rect::new(0, 0, 4, 3)).err()),
        ),
    ];
    sweep(&probes_f, 1.5f32);

    let probes64: Vec<Probe<u64>> = vec![
        (
            "rect_sum",
            Box::new(|i| rect_sum(i, Rect::new(0, 0, 1, 1)).err()),
        ),
        ("integral(u64)", Box::new(|i| integral(i).err())),
    ];
    sweep(&probes64, 3u64);
}

#[test]
fn mismatched_sizes_are_errors() {
    let a: Gray8 = Image::filled(4, 3, 1);
    let b: Mask = Image::filled(3, 4, 1);
    let mismatch = Some(OpError::SizeMismatch {
        a: (4, 3),
        b: (3, 4),
    });
    assert_eq!(mask_and(&a, &b).err(), mismatch);
    assert_eq!(mask_or(&a, &b).err(), mismatch);
    assert_eq!(histogram(&a, Some(&b)).err(), mismatch);
    assert_eq!(stats(&a, Some(&b)).err(), mismatch);
    assert_eq!(percentile(&a, Some(&b), 50.0).err(), mismatch);
    let a16: Gray16 = Image::filled(4, 3, 1);
    assert_eq!(histogram16(&a16, Some(&b)).err(), mismatch);
    assert_eq!(stats16(&a16, Some(&b)).err(), mismatch);
    assert_eq!(percentile16(&a16, Some(&b), 50.0).err(), mismatch);
    assert_eq!(percentile_window(&a16, 1.0, 99.0, Some(&b)).err(), mismatch);
    assert_eq!(gray16_to_gray8(&a16, 1.0, 99.0, Some(&b)).err(), mismatch);
    let af: GrayF32 = Image::filled(4, 3, 1.0);
    assert_eq!(stats_f32(&af, Some(&b)).err(), mismatch);
    // 영상은 멀쩡한데 마스크가 깨진 경우.
    let broken = Mask {
        w: 4,
        h: 3,
        data: vec![1; 5],
    };
    assert_eq!(
        stats(&a, Some(&broken)).err(),
        Some(OpError::Malformed { w: 4, h: 3, len: 5 })
    );
    let empty: Mask = Image::filled(0, 0, 0);
    assert_eq!(mask_and(&a, &empty).err(), Some(OpError::Empty));
    // 마스크가 모두 0이면 값을 정할 수 없다.
    let none: Mask = Image::filled(4, 3, 0);
    assert_eq!(stats(&a, Some(&none)).err(), Some(OpError::NoPixels));
    assert_eq!(
        percentile(&a, Some(&none), 50.0).err(),
        Some(OpError::NoPixels)
    );
    assert_eq!(stats16(&a16, Some(&none)).err(), Some(OpError::NoPixels));
    assert_eq!(stats_f32(&af, Some(&none)).err(), Some(OpError::NoPixels));
    assert_eq!(
        histogram(&a, Some(&none)).map(|h| h.iter().sum::<u64>()),
        Ok(0)
    );
    assert_eq!(largest_component(&none), Ok(None));
    assert_eq!(trace_outline(&none), Ok(None));
    assert_eq!(mask_bbox(&none), Ok(None));
    assert_eq!(mask_count(&none), Ok(0));
}

#[test]
fn out_of_range_parameters_are_errors() {
    let img: Gray8 = Image::filled(4, 3, 5);
    let img16: Gray16 = Image::filled(4, 3, 5);
    let bad_param = |e: Option<OpError>| matches!(e, Some(OpError::BadParam(_)));
    // 백분위
    for p in [-0.001, 100.001, f64::NAN, f64::INFINITY, f64::NEG_INFINITY] {
        assert!(bad_param(percentile(&img, None, p).err()), "percentile {p}");
        assert!(
            bad_param(percentile16(&img16, None, p).err()),
            "percentile16 {p}"
        );
        assert!(
            bad_param(percentile_from_histogram(&[1, 2, 3], p).err()),
            "percentile_from_histogram {p}"
        );
        assert!(
            bad_param(percentile_window(&img16, p, 99.0, None).err()),
            "percentile_window 아래 {p}"
        );
        assert!(
            bad_param(percentile_window(&img16, 1.0, p, None).err()),
            "percentile_window 위 {p}"
        );
    }
    assert_eq!(percentile(&img, None, 0.0), Ok(5.0));
    assert_eq!(percentile(&img, None, 100.0), Ok(5.0));
    assert_eq!(percentile_from_histogram(&[], 50.0), Err(OpError::NoPixels));
    assert_eq!(
        percentile_from_histogram(&[0, 0], 50.0),
        Err(OpError::NoPixels)
    );
    assert_eq!(
        percentile_from_histogram(&[u64::MAX, 1], 50.0),
        Err(OpError::TooLarge)
    );
    assert_eq!(stats_from_histogram(&[]), None);
    assert_eq!(stats_from_histogram(&[0, 0, 0]), None);
    // 히스토그램의 개수가 아주 커도 멈추지 않는다.
    let st = stats_from_histogram(&[u64::MAX, u64::MAX, u64::MAX]).unwrap();
    assert!(
        st.mean.is_finite() && st.std.is_finite() && (st.mean - 1.0).abs() < 1e-9,
        "{st:?}"
    );
    assert_eq!((st.min, st.max), (0.0, 2.0));
    // 자르기·붙이기·적분 영상의 범위
    assert_eq!(
        crop(&img, Rect::new(4, 0, 1, 1)).err(),
        Some(OpError::OutOfBounds)
    );
    assert_eq!(
        crop(&img, Rect::new(0, 0, 5, 1)).err(),
        Some(OpError::OutOfBounds)
    );
    assert_eq!(
        crop(&img, Rect::new(1, 1, usize::MAX, 1)).err(),
        Some(OpError::OutOfBounds)
    );
    assert_eq!(
        crop(&img, Rect::new(0, 0, 0, 0)).err(),
        Some(OpError::Empty)
    );
    let mut canvas = img.clone();
    assert_eq!(paste(&mut canvas, &img, 1, 0), Err(OpError::OutOfBounds));
    assert_eq!(
        paste(&mut canvas, &img, 0, usize::MAX),
        Err(OpError::OutOfBounds)
    );
    assert_eq!(canvas, img);
    let ii = integral(&img).unwrap();
    assert_eq!(
        rect_sum(&ii, Rect::new(0, 0, 5, 1)),
        Err(OpError::OutOfBounds)
    );
    assert_eq!(
        rect_sum(&ii, Rect::new(0, usize::MAX, 1, 1)),
        Err(OpError::OutOfBounds)
    );
    assert_eq!(rect_sum(&ii, Rect::new(0, 0, 4, 3)), Ok(60));
    // 직접 만든 엉터리 표를 넣어도 멈추지 않는다.
    let junk = Image::<u64>::from_vec(2, 2, vec![9, 0, 0, 1]).unwrap();
    assert!(rect_sum(&junk, Rect::new(0, 0, 1, 1)).is_ok());
    // 축소 배율
    assert!(bad_param(resize_box(&img, 0).err()));
    assert_eq!(
        resize_box(&img, usize::MAX).map(|o| (o.w, o.h, o.data)),
        Ok((1, 1, vec![5]))
    );
    // 선과 창
    let m: Mask = Image::filled(4, 3, 1);
    for line in [
        LineY::new(f64::NAN, 0.0),
        LineY::new(0.0, f64::INFINITY),
        LineY::new(f64::NEG_INFINITY, f64::NAN),
    ] {
        assert!(bad_param(split_mask_by_line(&m, &line).err()), "{line:?}");
    }
    // 아주 가파르거나 먼 선도 멈추지 않는다: 모든 화소가 한쪽으로 간다.
    for line in [
        LineY::new(1.0e300, 0.0),
        LineY::new(-1.0e300, 1.0e300),
        LineY::new(0.0, -1.0e308),
    ] {
        let (up, down) = split_mask_by_line(&m, &line).unwrap();
        let (n_up, n_down) = (mask_count(&up).unwrap(), mask_count(&down).unwrap());
        assert_eq!(n_up + n_down, 12, "{line:?}");
    }
    for win in [
        Window {
            lo: f64::NAN,
            hi: 1.0,
        },
        Window {
            lo: 1.0,
            hi: f64::NAN,
        },
        Window {
            lo: 0.0,
            hi: f64::INFINITY,
        },
    ] {
        assert!(bad_param(apply_window(&img16, win).err()), "{win:?}");
    }
    // 단순화의 허용 오차와 좌표
    let tri = Polygon::from_xy(&[(0.0, 0.0), (4.0, 0.0), (4.0, 3.0), (0.0, 3.0)]);
    for eps in [-1.0, f64::NAN, f64::INFINITY] {
        assert!(bad_param(simplify_polygon(&tri, eps).err()), "eps {eps}");
        assert!(
            bad_param(simplify_polyline(&tri.pts, eps).err()),
            "eps {eps}"
        );
    }
    let nan_poly = Polygon::from_xy(&[(0.0, 0.0), (f64::NAN, 0.0), (4.0, 3.0), (0.0, 3.0)]);
    assert_eq!(
        simplify_polygon(&nan_poly, 1.0).err(),
        Some(OpError::Geom(GeomError::NonFinite))
    );
    assert_eq!(
        simplify_polyline(&nan_poly.pts, 1.0).err(),
        Some(OpError::Geom(GeomError::NonFinite))
    );
    // 점이 없거나 적은 꺾은선·다각형은 그대로 돌려준다.
    assert_eq!(simplify_polyline(&[], 1.0), Ok(vec![]));
    assert_eq!(
        simplify_polyline(&[Pt::new(1.0, 2.0)], 1.0),
        Ok(vec![Pt::new(1.0, 2.0)])
    );
    assert_eq!(
        simplify_polygon(&Polygon::default(), 1.0),
        Ok(Polygon::default())
    );
    let two = Polygon::from_xy(&[(0.0, 0.0), (1.0, 1.0)]);
    assert_eq!(simplify_polygon(&two, 5.0), Ok(two.clone()));
    // 모든 꼭짓점이 같은 점인 다각형, 한 줄로 늘어선 다각형도 멈추지 않는다.
    let same = Polygon::from_xy(&[(2.0, 2.0); 6]);
    assert!(simplify_polygon(&same, 0.5).is_ok());
    let flat = Polygon::from_xy(&[(0.0, 0.0), (1.0, 0.0), (2.0, 0.0), (3.0, 0.0), (4.0, 0.0)]);
    let out = simplify_polygon(&flat, 0.5).unwrap();
    assert!(out.len() >= 2 && out.len() <= 5, "{out:?}");
    // 실수 영상에 NaN이 있으면 통계를 낼 수 없다(마스크 밖의 NaN은 괜찮다).
    let mut f: GrayF32 = Image::filled(4, 3, 2.0);
    f.set(1, 1, f32::NAN);
    assert_eq!(stats_f32(&f, None).err(), Some(OpError::NonFinite));
    let mut skip: Mask = Image::filled(4, 3, 1);
    skip.set(1, 1, 0);
    let st = stats_f32(&f, Some(&skip)).unwrap();
    assert_eq!(
        (st.count, st.mean, st.std, st.min, st.max),
        (11, 2.0, 0.0, 2.0, 2.0)
    );
    f.set(1, 1, f32::INFINITY);
    assert_eq!(stats_f32(&f, None).err(), Some(OpError::NonFinite));
    // 값이 0/1이 아닌 마스크도 0이 아니면 켜진 것으로 읽고, 결과는 0과 1만 쓴다.
    let odd = Mask::from_vec(3, 1, vec![0, 7, 255]).unwrap();
    assert_eq!(mask_not(&odd).unwrap().data, vec![1, 0, 0]);
    assert_eq!(mask_and(&odd, &odd).unwrap().data, vec![0, 1, 1]);
    assert_eq!(mask_or(&odd, &odd).unwrap().data, vec![0, 1, 1]);
    assert_eq!(
        mask_erode(&odd, 0, Outside::One).unwrap().data,
        vec![0, 1, 1]
    );
    assert_eq!(mask_dilate(&odd, 1).unwrap().data, vec![1, 1, 1]);
    assert_eq!(mask_count(&odd), Ok(2));
    assert_eq!(
        largest_component(&odd).unwrap().unwrap().data,
        vec![0, 1, 1]
    );
    assert_eq!(
        histogram(&odd, Some(&odd)).map(|h| (h[7], h[255], h[0])),
        Ok((1, 1, 0))
    );
}
