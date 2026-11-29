//! 계단 모양(stem)과 실제 대상 모양 네 가지(십자 접합, 직사각형, 사다리꼴, T자)의 시험.
//!
//! - stem이 없는 설정(기본값)은 stem을 넣기 전과 바이트까지 같은 영상과 답을 낸다.
//! - stem은 답의 Cu 마스크·pad 마스크·윤곽에 들어가고, 넓이와 계단 자리가 설정과 맞는다.
//! - 네 모양은 모두 한 덩어리로 이어진 Cu이고 같은 설정이면 늘 같은 결과다.

mod common;

use common::{fnv1a, mask_vs_polygon, quiet, spec_with};
use pg_synth::{
    Case, Layout, Look, Preset, Shape, StemSpec, SynthError, SynthSpec, generate, material,
};

/// 영상과 답 대부분을 묶은 해시.
fn full_hash(spec: &SynthSpec) -> u64 {
    let out = generate(spec).unwrap();
    let t = &out.truth;
    let mut h = fnv1a(out.gray8.data.iter().copied());
    h ^= fnv1a(t.labels.data.iter().flat_map(|v| v.to_le_bytes())).rotate_left(7);
    h ^= fnv1a(t.cu_mask.data.iter().copied()).rotate_left(13);
    h ^= fnv1a(t.material.data.iter().copied()).rotate_left(19);
    h ^= fnv1a(t.barrier_mask.data.iter().copied()).rotate_left(23);
    h ^= fnv1a(t.void_mask.data.iter().copied()).rotate_left(29);
    h ^= fnv1a(format!("{:?}", t.cu_outline).bytes()).rotate_left(31);
    h ^= fnv1a(format!("{:?}", t.sidewalls).bytes()).rotate_left(37);
    h ^= fnv1a(format!("{:?}", t.grains).bytes()).rotate_left(41);
    h ^= fnv1a(format!("{:?}", t.voids).bytes()).rotate_left(43);
    h
}

#[test]
fn settings_without_stem_give_the_same_bytes_as_before() {
    // stem을 넣기 전의 코드로 적어 둔 해시(사전 설정 x 모습 x 배치 x CASE, 씨앗 77, 384x256, 데이터 바 20).
    let want: [u64; 36] = [
        0xf179d41734000c41,
        0xbaf4d2ed8338d00f,
        0xf03307dc9cf5bdd1,
        0x615f1cf51a77ccf1,
        0x42be39d1da9ce971,
        0x1afbad2391df5a58,
        0x85ba6b17b9d9074d,
        0xc4b698afb66fd441,
        0x1f082549533e1bec,
        0x10fa2ac1dd8f1ec1,
        0x96b1fc9d0b05d0ef,
        0x9d1aea8c38de9ff0,
        0xd9973c259c743af1,
        0x7d40b025ce7841f4,
        0x304b70c4d8949406,
        0xdb4856e8c2a29b99,
        0x1a2be6550cd67147,
        0x5c23f1e3c65c86a0,
        0x0a5294af35c4f7ae,
        0x80a43da1fadef7d4,
        0x69071f3594a8181e,
        0x0537ec200c03c485,
        0xf7db56abf3e631db,
        0xc8ed55ee13881e77,
        0x315387c50509a0bf,
        0xe30999f21884c979,
        0xca978a557b7344e9,
        0x811abbb27ed7cd3f,
        0xd4954de7e563b769,
        0x8e34e602f5de017a,
        0xe73f7119dbb95685,
        0xdb7f3fa8ac8cd942,
        0x695b321da1aeb009,
        0x47e95e2e2cbce77e,
        0xa684e9b032c8a002,
        0x6b28976b4615ebba,
    ];
    let mut got = Vec::new();
    for preset in Preset::all() {
        for look in Look::all() {
            for layout in [Layout::Single, Layout::Bonded] {
                for case in [Case::Case1, Case::Case2] {
                    let mut s =
                        SynthSpec::preset_with_look(preset, look, layout, case, 77, 384, 256);
                    s.databar_px = 20;
                    assert!(s.single.stem.is_none() && s.upper.stem.is_none());
                    got.push(full_hash(&s));
                }
            }
        }
    }
    assert!(got == want, "해시가 기록과 다르다. 새 값: {got:#018x?}");
    for (layout, want) in [
        (Layout::Single, 0x95b8968199b31070u64),
        (Layout::Bonded, 0xd27c5c1a3baf051c),
    ] {
        let s = SynthSpec {
            layout,
            width: 384,
            height: 256,
            px_nm: 16.0,
            ..SynthSpec::default()
        };
        assert_eq!(full_hash(&s), want, "기본 설정 {layout:?}");
    }
}

/// 행마다 Cu 화소의 (왼쪽 끝, 오른쪽 끝 + 1, 개수). Cu가 없는 행은 `None`.
fn row_spans(mask: &[u8], w: usize, h: usize) -> Vec<Option<(usize, usize, usize)>> {
    (0..h)
        .map(|y| {
            let row = &mask[y * w..(y + 1) * w];
            let n = row.iter().filter(|&&v| v != 0).count();
            if n == 0 {
                return None;
            }
            let l = row.iter().position(|&v| v != 0).unwrap_or(0);
            let r = w - row.iter().rev().position(|&v| v != 0).unwrap_or(0);
            Some((l, r, n))
        })
        .collect()
}

/// 4-이웃으로 이어진 덩어리 수.
fn components(mask: &[u8], w: usize, h: usize) -> usize {
    let mut seen = vec![false; w * h];
    let mut count = 0;
    let mut stack = Vec::new();
    for start in 0..w * h {
        if mask[start] == 0 || seen[start] {
            continue;
        }
        count += 1;
        seen[start] = true;
        stack.push(start);
        while let Some(i) = stack.pop() {
            let (x, y) = (i % w, i / w);
            let mut near = Vec::with_capacity(4);
            if x > 0 {
                near.push(i - 1);
            }
            if x + 1 < w {
                near.push(i + 1);
            }
            if y > 0 {
                near.push(i - w);
            }
            if y + 1 < h {
                near.push(i + w);
            }
            for j in near {
                if mask[j] != 0 && !seen[j] {
                    seen[j] = true;
                    stack.push(j);
                }
            }
        }
    }
    count
}

/// 손으로 정한 T자 단독 pad: 10 nm/px, 접합면 3000 nm(300px), 높이 800 nm(80px), 옆벽 수직,
/// stem 폭 1200 nm(120px), 높이 500 nm(50px), 중심이 오른쪽으로 300 nm(30px).
fn manual_t() -> SynthSpec {
    spec_with(|s| {
        quiet(s);
        s.layout = Layout::Single;
        s.width = 400;
        s.height = 300;
        s.px_nm = 10.0;
        s.single.sidewall_deg = 90.0;
        s.single.stem = Some(StemSpec {
            width_frac: 0.4,
            height_nm: 500.0,
            offset_frac: 0.1,
        });
        s.barrier.thickness_nm = 30.0;
    })
}

#[test]
fn stem_is_in_the_truth_masks_with_the_right_area_and_step() {
    let spec = manual_t();
    let out = generate(&spec).unwrap();
    let t = &out.truth;
    let (w, h) = (t.width, t.scan_height);
    let cu = &t.cu_mask.data;
    // 넓이: 300 x 80 + 120 x 50 = 30000 화소.
    let area = cu.iter().filter(|&&v| v != 0).count();
    assert!(
        (area as f64 - 30000.0).abs() < 0.01 * 30000.0,
        "Cu 넓이 {area}"
    );
    // 행 폭: 위 80행은 300px, 그 아래 50행은 120px이고 오른쪽으로 30px 어긋나 있다.
    let spans = row_spans(cu, w, h);
    let rows: Vec<(usize, (usize, usize, usize))> = spans
        .iter()
        .enumerate()
        .filter_map(|(y, s)| s.map(|v| (y, v)))
        .collect();
    assert!(
        (rows.len() as i64 - 130).abs() <= 1,
        "Cu 행 수 {}",
        rows.len()
    );
    let (y_top, body) = rows[0];
    let body_c = 0.5 * (body.0 + body.1) as f64;
    assert!((body.2 as i64 - 300).abs() <= 1, "넓은 부분 폭 {}", body.2);
    let mut step_row = None;
    for &(y, (l, r, n)) in &rows {
        // 행 안에서 Cu가 끊기지 않는다(T자의 각 행은 한 구간이다).
        assert_eq!(r - l, n, "{y}행에서 Cu가 끊겼다");
        if n < 200 && step_row.is_none() {
            step_row = Some(y);
        }
    }
    let step_row = step_row.expect("좁은 stem 행이 있어야 한다");
    assert!(
        (step_row as i64 - (y_top as i64 + 80)).abs() <= 1,
        "계단 자리 {step_row} (윗면 {y_top})"
    );
    for &(y, (l, r, n)) in rows.iter().filter(|&&(y, _)| y >= step_row) {
        assert!((n as i64 - 120).abs() <= 1, "{y}행 stem 폭 {n}");
        let c = 0.5 * (l + r) as f64;
        assert!(
            (c - body_c - 30.0).abs() <= 1.0,
            "{y}행 stem 중심 {c}, pad 중심 {body_c}"
        );
    }
    // 답의 윤곽(꼭짓점 8개)으로 채운 것과 Cu 마스크가 같다.
    assert_eq!(t.cu_outline.len(), 8);
    let (_, real) = mask_vs_polygon(&cu[..w * h], &t.cu_outline, w, h);
    assert_eq!(real, 0, "Cu 마스크와 윤곽이 다르다");
    // Cu 화소는 모두 grain 번호가 있고, Cu가 아니면 번호가 없다.
    for i in 0..w * h {
        assert_eq!(cu[i] != 0, t.labels.data[i] != 0, "{i}번 화소");
    }
    // barrier가 stem 옆벽과 끝 면을 둘러싼다(30 nm = 3px).
    let (_, (sl, sr, _)) = rows[rows.len() - 25];
    let mid = rows[rows.len() - 25].0;
    let at = |x: usize, y: usize| t.material.data[y * w + x];
    assert_eq!(at(sr + 1, mid), material::BARRIER);
    assert_eq!(at(sl - 2, mid), material::BARRIER);
    assert_eq!(at(sr + 8, mid), material::DIELECTRIC);
    let last = rows[rows.len() - 1];
    let sc = (last.1.0 + last.1.1) / 2;
    assert_eq!(at(sc, last.0 + 1), material::BARRIER);
    assert_eq!(at(sc, last.0 + 8), material::DIELECTRIC);
    // 계단 바로 바깥(넓은 부분의 먼 쪽 면 아래, stem 옆)도 barrier다.
    assert_eq!(at(body.0 + 10, step_row), material::BARRIER);
    // grain은 계단을 넘어 이어진다: stem 뿌리 위아래에 같은 번호가 있는 열이 있다.
    let crossing = (sl..sr).any(|x| {
        let a = t.labels.data[(step_row - 3) * w + x];
        let b = t.labels.data[(step_row + 3) * w + x];
        a != 0 && a == b
    });
    assert!(crossing, "stem과 넓은 부분을 잇는 grain이 없다");
}

#[test]
fn bonded_stems_go_into_the_upper_and_lower_masks() {
    let spec = spec_with(|s| {
        quiet(s);
        s.width = 400;
        s.height = 360;
        s.px_nm = 10.0;
        s.bridge.target_bif = 0.0;
        s.upper.stem = Some(StemSpec {
            width_frac: 0.5,
            height_nm: 600.0,
            offset_frac: 0.0,
        });
        s.lower.stem = Some(StemSpec {
            width_frac: 0.3,
            height_nm: 400.0,
            offset_frac: -0.05,
        });
    });
    let out = generate(&spec).unwrap();
    let t = &out.truth;
    let (w, h) = (t.width, t.scan_height);
    let up = &t.upper_mask.as_ref().unwrap().data;
    let low = &t.lower_mask.as_ref().unwrap().data;
    let up_rows: Vec<usize> = (0..h)
        .filter(|&y| up[y * w..(y + 1) * w].iter().any(|&v| v != 0))
        .collect();
    let low_rows: Vec<usize> = (0..h)
        .filter(|&y| low[y * w..(y + 1) * w].iter().any(|&v| v != 0))
        .collect();
    // 위 pad: 넓은 부분 80행 + stem 60행, 아래 pad: 80행 + 40행.
    assert!(
        (up_rows.len() as i64 - 140).abs() <= 1,
        "위 {}",
        up_rows.len()
    );
    assert!(
        (low_rows.len() as i64 - 120).abs() <= 1,
        "아래 {}",
        low_rows.len()
    );
    // 위 pad의 맨 위 행은 stem(폭 1500 nm = 150px), 아래 pad의 맨 아래 행도 stem(90px).
    let count = |m: &[u8], y: usize| m[y * w..(y + 1) * w].iter().filter(|&&v| v != 0).count();
    assert!((count(up, up_rows[0]) as i64 - 150).abs() <= 1);
    assert!((count(low, *low_rows.last().unwrap()) as i64 - 90).abs() <= 1);
    // 윤곽(꼭짓점 8 + 8, 같은 접합면 꼭짓점 둘은 합쳐짐)으로 채운 것과 Cu 마스크가 같다.
    let (_, real) = mask_vs_polygon(&t.cu_mask.data[..w * h], &t.cu_outline, w, h);
    assert_eq!(real, 0);
    for (m, o) in [(up, &t.upper_outline), (low, &t.lower_outline)] {
        let o = o.as_ref().unwrap();
        assert_eq!(o.len(), 8);
        let (_, real) = mask_vs_polygon(&m[..w * h], o, w, h);
        assert_eq!(real, 0);
    }
    assert_eq!(components(&t.cu_mask.data[..w * h], w, h), 1);
}

#[test]
fn stem_that_does_not_fit_is_rejected() {
    let mut s = manual_t();
    if let Some(stem) = s.single.stem.as_mut() {
        stem.width_frac = 0.9;
    }
    assert!(matches!(s.validate(), Err(SynthError::BadGeometry(_))));
    let mut s = manual_t();
    if let Some(stem) = s.single.stem.as_mut() {
        stem.height_nm = f64::NAN;
    }
    assert_eq!(
        s.validate(),
        Err(SynthError::NotFinite("single.stem.height_nm"))
    );
    let mut s = manual_t();
    if let Some(stem) = s.single.stem.as_mut() {
        stem.offset_frac = 0.6;
    }
    assert!(matches!(s.validate(), Err(SynthError::OutOfRange { .. })));
    // 단독 배치에서는 위·아래 pad의 stem을 보지 않는다(쓰지 않는 값).
    let mut s = manual_t();
    s.upper.stem = Some(StemSpec {
        width_frac: 0.9,
        ..StemSpec::default()
    });
    assert_eq!(s.validate(), Ok(()));
}

/// 모양 하나의 Cu 마스크에서 행 폭을 위에서 아래로 늘어놓는다.
fn widths(spec: &SynthSpec) -> (Vec<usize>, pg_synth::SynthImage) {
    let out = generate(spec).unwrap();
    let t = &out.truth;
    let (w, h) = (t.width, t.scan_height);
    let ws = row_spans(&t.cu_mask.data, w, h)
        .into_iter()
        .flatten()
        .map(|s| s.2)
        .collect();
    (ws, out)
}

#[test]
fn four_shapes_are_one_connected_copper_structure_of_the_right_kind() {
    for seed in [1u64, 2, 3] {
        for preset in [Preset::Clean, Preset::Degraded] {
            for shape in Shape::all() {
                let mut spec =
                    SynthSpec::preset_shape(shape, preset, Look::Equiaxed, seed, 640, 440);
                spec.databar_px = 16;
                assert_eq!(spec.validate(), Ok(()), "{shape:?} {preset:?} {seed}");
                assert_eq!((spec.layout, spec.case), (shape.layout(), shape.case()));
                let (ws, out) = widths(&spec);
                let t = &out.truth;
                let (w, h) = (t.width, t.scan_height);
                let what = format!("{shape:?} {preset:?} 씨앗 {seed}");
                assert_eq!(
                    components(&t.cu_mask.data[..w * h], w, h),
                    1,
                    "{what}: Cu가 한 덩어리가 아니다"
                );
                let n = ws.len();
                assert!(n > 40, "{what}: Cu 행 {n}");
                let max = *ws.iter().max().unwrap();
                let first = ws[2];
                let last = ws[n - 3];
                let middle = ws[n / 2];
                match shape {
                    Shape::CrossJoint => {
                        // 가운데 넓은 띠, 위아래 끝은 좁은 stem.
                        assert!(middle as f64 > 0.95 * max as f64, "{what}");
                        assert!(
                            (first as f64) < 0.7 * max as f64,
                            "{what}: 위 stem {first}/{max}"
                        );
                        assert!(
                            (last as f64) < 0.7 * max as f64,
                            "{what}: 아래 stem {last}/{max}"
                        );
                        assert!(t.bond_line.is_some());
                        // 접합면 폭이 같고 어긋남이 없다.
                        assert_eq!(spec.upper.width_nm, spec.lower.width_nm);
                        assert_eq!(spec.misalign_nm, 0.0);
                        assert_eq!(t.cu_outline.len(), 14);
                    }
                    Shape::RectPad => {
                        assert!(ws[1..n - 1].iter().all(|&v| v + 2 >= max), "{what}: {ws:?}");
                        assert_eq!(t.cu_outline.len(), 4);
                    }
                    Shape::TrapezoidPad => {
                        // 윗변이 넓고 아래로 갈수록 좁아진다.
                        assert!(first > last + 10, "{what}: {first} -> {last}");
                        assert!(ws.windows(2).all(|p| p[1] <= p[0] + 1), "{what}");
                        assert_eq!(t.cu_outline.len(), 4);
                    }
                    Shape::TPad => {
                        assert!(first + 2 >= max, "{what}");
                        assert!(
                            (last as f64) < 0.7 * max as f64,
                            "{what}: stem {last}/{max}"
                        );
                        assert_eq!(t.cu_outline.len(), 8);
                    }
                }
                // Cu 화소와 grain 번호가 짝이 맞는다.
                for i in 0..w * h {
                    assert_eq!(t.cu_mask.data[i] != 0, t.labels.data[i] != 0, "{what}");
                }
                let (_, real) = mask_vs_polygon(&t.cu_mask.data[..w * h], &t.cu_outline, w, h);
                assert_eq!(real, 0, "{what}: 윤곽");
            }
        }
    }
}

#[test]
fn shapes_are_deterministic_and_follow_the_seed() {
    for shape in Shape::all() {
        let a = SynthSpec::preset_shape(shape, Preset::Normal, Look::Nanotwin, 9, 480, 320);
        let b = SynthSpec::preset_shape(shape, Preset::Normal, Look::Nanotwin, 9, 480, 320);
        assert_eq!(a, b);
        let (oa, ob) = (generate(&a).unwrap(), generate(&b).unwrap());
        assert_eq!(oa.gray8.data, ob.gray8.data, "{shape:?}");
        assert!(oa.truth == ob.truth, "{shape:?}: 답이 다르다");
        // 다른 스레드에서 만들어도 같다.
        let c = a.clone();
        let oc = std::thread::spawn(move || generate(&c).unwrap())
            .join()
            .expect("스레드");
        assert_eq!(oa.gray8.data, oc.gray8.data);
        // 씨앗이 다르면 다르다.
        let d = SynthSpec::preset_shape(shape, Preset::Normal, Look::Nanotwin, 10, 480, 320);
        assert_ne!(a, d);
        assert_ne!(generate(&d).unwrap().gray8.data, oa.gray8.data);
    }
    // 편의 함수는 preset_shape와 같다.
    let p = (Preset::Clean, Look::Columnar, 4u64, 400usize, 300usize);
    assert_eq!(
        SynthSpec::cross_joint(p.0, p.1, p.2, p.3, p.4),
        SynthSpec::preset_shape(Shape::CrossJoint, p.0, p.1, p.2, p.3, p.4)
    );
    assert_eq!(
        SynthSpec::rect_pad(p.0, p.1, p.2, p.3, p.4),
        SynthSpec::preset_shape(Shape::RectPad, p.0, p.1, p.2, p.3, p.4)
    );
    assert_eq!(
        SynthSpec::trapezoid_pad(p.0, p.1, p.2, p.3, p.4),
        SynthSpec::preset_shape(Shape::TrapezoidPad, p.0, p.1, p.2, p.3, p.4)
    );
    assert_eq!(
        SynthSpec::t_pad(p.0, p.1, p.2, p.3, p.4),
        SynthSpec::preset_shape(Shape::TPad, p.0, p.1, p.2, p.3, p.4)
    );
}

#[test]
fn shape_presets_are_valid_for_all_presets_looks_and_sizes() {
    for seed in 0..10u64 {
        for preset in Preset::all() {
            for look in Look::all() {
                for shape in Shape::all() {
                    for (w, h) in [(1536, 1024), (768, 547), (320, 200)] {
                        let s = SynthSpec::preset_shape(shape, preset, look, seed, w, h);
                        assert_eq!(
                            s.validate(),
                            Ok(()),
                            "{shape:?} {preset:?} {look:?} {w}x{h} 씨앗 {seed}"
                        );
                    }
                }
            }
        }
    }
}
