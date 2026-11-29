//! 잘못된 입력에는 panic하지 않고 오류를 돌려주는지 본다.

mod common;

use common::{h_line, map_from, v_line};
use pg_img::{Labels, Mask};
use pg_measure::{Dir, MeasureError, Scale, ecd, intercepts, test_lines};

const UNIT: Scale = Scale {
    px_w_nm: 1.0,
    px_h_nm: 1.0,
};

const MAP: [&str; 6] = [
    "........", ".aaabbb.", ".aaabbb.", ".cccddd.", ".cccddd.", "........",
];

#[test]
fn zero_label_inside_the_region_is_an_error() {
    let (mut labels, region) = map_from(&MAP);
    labels.set(4, 2, 0);
    let lines = [h_line(1, 0)];
    // 시험선이 지나지 않는 화소여도 영역 안에 번호 0이 있으면 오류다.
    assert_eq!(
        intercepts(&labels, &region, None, &UNIT, &lines, 1).map(|_| ()),
        Err(MeasureError::ZeroLabelInRegion { x: 4, y: 2 })
    );
    assert_eq!(
        ecd(&labels, &region, None, &UNIT).map(|_| ()),
        Err(MeasureError::ZeroLabelInRegion { x: 4, y: 2 })
    );
    // 영역 밖의 번호는 무엇이든 상관없다(0이 아니어도 된다).
    let (mut labels, region) = map_from(&MAP);
    labels.set(0, 0, 77);
    labels.set(7, 5, 3);
    assert!(intercepts(&labels, &region, None, &UNIT, &lines, 1).is_ok());
    let e = ecd(&labels, &region, None, &UNIT).unwrap();
    assert_eq!(e.grains.len(), 4);
    assert!(e.grains.iter().all(|g| g.area_px == 6 && !g.cut));
}

#[test]
fn size_mismatch_and_empty_images_are_errors() {
    let (labels, region) = map_from(&MAP);
    let lines = [h_line(1, 0)];

    // 크기가 다른 영역 마스크.
    let other = Mask::new(8, 5);
    let want = MeasureError::SizeMismatch {
        name: "영역 마스크",
        expected: (8, 6),
        actual: (8, 5),
    };
    assert_eq!(
        intercepts(&labels, &other, None, &UNIT, &lines, 1).map(|_| ()),
        Err(want.clone())
    );
    assert_eq!(ecd(&labels, &other, None, &UNIT).map(|_| ()), Err(want));

    // 화소 수는 같아도 폭과 높이가 다르면 오류(6 x 8).
    let rotated = Mask::new(6, 8);
    assert!(matches!(
        ecd(&labels, &rotated, None, &UNIT),
        Err(MeasureError::SizeMismatch {
            name: "영역 마스크",
            ..
        })
    ));

    // 크기가 다른 cut 마스크.
    let cut = Mask::new(7, 6);
    let want = MeasureError::SizeMismatch {
        name: "cut 마스크",
        expected: (8, 6),
        actual: (7, 6),
    };
    assert_eq!(
        intercepts(&labels, &region, Some(&cut), &UNIT, &lines, 1).map(|_| ()),
        Err(want.clone())
    );
    assert_eq!(
        ecd(&labels, &region, Some(&cut), &UNIT).map(|_| ()),
        Err(want)
    );

    // 크기 0.
    let empty_labels = Labels {
        w: 0,
        h: 0,
        data: vec![],
    };
    let empty_mask = Mask {
        w: 0,
        h: 0,
        data: vec![],
    };
    assert_eq!(
        intercepts(&empty_labels, &empty_mask, None, &UNIT, &[], 1).map(|_| ()),
        Err(MeasureError::EmptyImage {
            name: "번호 지도"
        })
    );
    assert_eq!(
        ecd(&empty_labels, &empty_mask, None, &UNIT).map(|_| ()),
        Err(MeasureError::EmptyImage {
            name: "번호 지도"
        })
    );
    let zero_height = Mask {
        w: 8,
        h: 0,
        data: vec![],
    };
    assert_eq!(
        ecd(&labels, &zero_height, None, &UNIT).map(|_| ()),
        Err(MeasureError::EmptyImage {
            name: "영역 마스크"
        })
    );

    // 자료 길이가 w x h와 다른 영상(필드를 직접 채워 만든 잘못된 영상).
    let broken = Labels {
        w: 8,
        h: 6,
        data: vec![1; 47],
    };
    assert_eq!(
        ecd(&broken, &region, None, &UNIT).map(|_| ()),
        Err(MeasureError::BadBuffer {
            name: "번호 지도",
            w: 8,
            h: 6,
            len: 47
        })
    );
    let broken_mask = Mask {
        w: 8,
        h: 6,
        data: vec![1; 49],
    };
    assert!(matches!(
        intercepts(&labels, &broken_mask, None, &UNIT, &lines, 1),
        Err(MeasureError::BadBuffer {
            name: "영역 마스크",
            ..
        })
    ));
    // w x h가 넘치는 크기도 panic하지 않는다.
    let absurd = Mask {
        w: usize::MAX,
        h: 2,
        data: vec![],
    };
    assert!(matches!(
        ecd(&labels, &absurd, None, &UNIT),
        Err(MeasureError::BadBuffer {
            name: "영역 마스크",
            ..
        })
    ));
    assert!(test_lines(&absurd, Dir::Horizontal, 4).is_empty());
}

#[test]
fn bad_scale_is_an_error() {
    let (labels, region) = map_from(&MAP);
    let lines = [h_line(1, 0)];
    for (w, h) in [
        (0.0, 1.0),
        (1.0, 0.0),
        (-2.0, 1.0),
        (1.0, f64::NAN),
        (f64::INFINITY, 1.0),
        (1e-9, 1.0),
        (1.0, 1e12),
    ] {
        let scale = Scale {
            px_w_nm: w,
            px_h_nm: h,
        };
        assert!(scale.validate().is_err());
        assert!(Scale::new(w, h).is_err());
        assert!(matches!(
            intercepts(&labels, &region, None, &scale, &lines, 1),
            Err(MeasureError::BadScale { .. })
        ));
        assert!(matches!(
            ecd(&labels, &region, None, &scale),
            Err(MeasureError::BadScale { .. })
        ));
    }
    assert_eq!(
        Scale::new(2.5, 4.0),
        Ok(Scale {
            px_w_nm: 2.5,
            px_h_nm: 4.0
        })
    );
    assert_eq!(Scale::new(2.5, 4.0).unwrap().px_area_nm2(), 10.0);
    assert_eq!(Scale::new(2.5, 4.0).unwrap().px_nm(Dir::Horizontal), 2.5);
    assert_eq!(Scale::new(2.5, 4.0).unwrap().px_nm(Dir::Vertical), 4.0);
}

#[test]
fn test_lines_outside_the_image_or_duplicated_are_errors() {
    let (labels, region) = map_from(&MAP);
    // 영상은 8 x 6이다: 가로선은 0..6, 세로선은 0..8만 된다.
    assert_eq!(
        intercepts(&labels, &region, None, &UNIT, &[h_line(6, 0)], 1).map(|_| ()),
        Err(MeasureError::LineOutOfRange {
            dir: Dir::Horizontal,
            pos: 6,
            limit: 6
        })
    );
    assert_eq!(
        intercepts(
            &labels,
            &region,
            None,
            &UNIT,
            &[v_line(7, 0), v_line(8, 1)],
            1
        )
        .map(|_| ()),
        Err(MeasureError::LineOutOfRange {
            dir: Dir::Vertical,
            pos: 8,
            limit: 8
        })
    );
    assert!(
        intercepts(
            &labels,
            &region,
            None,
            &UNIT,
            &[h_line(5, 0), v_line(7, 0)],
            1
        )
        .is_ok()
    );
    assert_eq!(
        intercepts(&labels, &region, None, &UNIT, &[h_line(usize::MAX, 0)], 1).map(|_| ()),
        Err(MeasureError::LineOutOfRange {
            dir: Dir::Horizontal,
            pos: usize::MAX,
            limit: 6
        })
    );
    // 같은 방향·같은 위치의 선이 두 번 있으면 오류. 방향이 다르면 같은 위치여도 된다.
    assert_eq!(
        intercepts(
            &labels,
            &region,
            None,
            &UNIT,
            &[h_line(2, 0), v_line(2, 0), h_line(2, 5)],
            1
        )
        .map(|_| ()),
        Err(MeasureError::DuplicateLine {
            dir: Dir::Horizontal,
            pos: 2
        })
    );
    assert!(
        intercepts(
            &labels,
            &region,
            None,
            &UNIT,
            &[h_line(2, 0), v_line(2, 0)],
            1
        )
        .is_ok()
    );
    // 시험선이 하나도 없으면 오류가 아니라 "미산출"이다.
    let r = intercepts(&labels, &region, None, &UNIT, &[], 1).unwrap();
    assert_eq!(
        (r.mean_nm, r.horizontal.mean_nm, r.vertical.mean_nm),
        (None, None, None)
    );
    assert!(r.lines.is_empty());
}

#[test]
fn error_messages_are_korean_and_specific() {
    let msg = MeasureError::ZeroLabelInRegion { x: 4, y: 2 }.to_string();
    assert!(
        msg.contains("번호") && msg.contains("x=4") && msg.contains("y=2"),
        "{msg}"
    );
    let msg = MeasureError::SizeMismatch {
        name: "영역 마스크",
        expected: (8, 6),
        actual: (8, 5),
    }
    .to_string();
    assert!(
        msg.contains("영역 마스크") && msg.contains("8 x 5") && msg.contains("8 x 6"),
        "{msg}"
    );
    let msg = MeasureError::LineOutOfRange {
        dir: Dir::Vertical,
        pos: 9,
        limit: 8,
    }
    .to_string();
    assert!(msg.contains("세로선") && msg.contains('9'), "{msg}");
    let msg = MeasureError::BadScale {
        px_w_nm: 0.0,
        px_h_nm: 1.0,
    }
    .to_string();
    // 받아들이는 범위를 함께 알려 준다.
    assert!(
        msg.contains("화소 크기") && msg.contains("0.000001 nm") && msg.contains("1000000000 nm"),
        "{msg}"
    );
    // std::error::Error로도 쓸 수 있다.
    let boxed: Box<dyn std::error::Error> = Box::new(MeasureError::CountOverflow);
    assert!(!boxed.to_string().is_empty());
}

#[test]
fn mask_values_other_than_one_count_as_inside() {
    // 약속은 0 또는 1이지만 0이 아닌 값은 모두 "안"으로 본다.
    let (labels, mut region) = map_from(&MAP);
    for v in region.data.iter_mut() {
        if *v != 0 {
            *v = 255;
        }
    }
    let (_, plain) = map_from(&MAP);
    let lines = [h_line(2, 0), v_line(3, 0)];
    let a = intercepts(&labels, &region, None, &UNIT, &lines, 1).unwrap();
    let b = intercepts(&labels, &plain, None, &UNIT, &lines, 1).unwrap();
    assert_eq!(a, b);
    assert_eq!(
        ecd(&labels, &region, None, &UNIT).unwrap(),
        ecd(&labels, &plain, None, &UNIT).unwrap()
    );
    assert_eq!(
        test_lines(&region, Dir::Vertical, 9),
        test_lines(&plain, Dir::Vertical, 9)
    );
}
