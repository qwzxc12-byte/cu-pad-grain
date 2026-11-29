//! 합성 이미지로 `detect_pad`의 정확도·상태 판정·견고성을 확인한다.
//!
//! 합성 이미지의 답(`Truth`)과 견주며, 사전 설정의 구체적인 숫자에는 기대지 않는다.
//! "자동"으로 통과시킨 결과는 정확해야 하고, 자신 없는 결과는 "확인 필요"로 낮춰야 한다는 것을 본다.

mod common;

use common::{Metrics, evaluate};
use pg_img::Gray8;
use pg_pad::{
    BondStatus, Confidence, OutlineStatus, PadDetection, PadKind, PadParams, detect_pad,
    detection_to_json,
};
use pg_synth::{Case, Layout, Preset, SynthSpec, generate};

/// 여러 이미지를 스레드로 나눠 돌린다. 결과는 입력 순서대로 돌려준다.
fn run_all(jobs: &[(String, SynthSpec)]) -> Vec<(String, PadDetection, Metrics)> {
    let threads = std::thread::available_parallelism()
        .map_or(4, |n| n.get())
        .min(8);
    let mut all: Vec<(usize, (String, PadDetection, Metrics))> = std::thread::scope(|sc| {
        let handles: Vec<_> = (0..threads)
            .map(|t| {
                sc.spawn(move || {
                    let mut out = Vec::new();
                    for (i, (name, spec)) in jobs.iter().enumerate() {
                        if i % threads != t {
                            continue;
                        }
                        let img = generate(spec).expect("합성 이미지를 만들 수 있어야 한다");
                        let det = detect_pad(&img.gray8, &PadParams::default(), None);
                        let m = evaluate(&det, &img.truth);
                        out.push((i, (name.clone(), det, m)));
                    }
                    out
                })
            })
            .collect();
        handles
            .into_iter()
            .flat_map(|h| h.join().expect("스레드가 panic하면 안 된다"))
            .collect()
    });
    all.sort_by_key(|(i, _)| *i);
    all.into_iter().map(|(_, r)| r).collect()
}

/// "자동"으로 통과시킨 결과가 지켜야 하는 것을 확인한다. 어긴 것의 설명을 돌려준다.
fn check_auto(name: &str, det: &PadDetection, m: &Metrics, wall_tol: f64) -> Vec<String> {
    let mut bad = Vec::new();
    if det.kind_status == Confidence::Sure && !m.kind_ok {
        bad.push(format!("{name}: 유형을 확신했지만 틀렸다"));
    }
    if det.outline_status == OutlineStatus::Auto {
        if m.raw_wall_max > wall_tol {
            bad.push(format!(
                "{name}: 자동 윤곽의 옆벽 오차 {:.2}픽셀",
                m.raw_wall_max
            ));
        }
        if m.top_max > 1.5 || m.bottom_max > 1.5 {
            bad.push(format!(
                "{name}: 자동 윤곽의 윗면·아랫면 오차 {:.2}, {:.2}픽셀",
                m.top_max, m.bottom_max
            ));
        }
        if m.barrier_in > 0 {
            bad.push(format!(
                "{name}: 자동 윤곽 안에 barrier 화소 {}개",
                m.barrier_in
            ));
        }
    }
    if det.bond.status == BondStatus::Auto {
        match m.bond_max {
            Some(e) if e <= 2.0 => {}
            other => bad.push(format!("{name}: 자동 접합선의 오차 {other:?}")),
        }
    }
    bad
}

#[test]
fn clean_and_normal_grid_is_accurate_when_auto() {
    let jobs: Vec<(String, SynthSpec)> = common::base_grid(&[1, 2, 3], 1536, 1024)
        .into_iter()
        .filter(|(n, _)| n.contains("clean") || n.contains("normal"))
        .collect();
    assert!(jobs.len() >= 24);
    let results = run_all(&jobs);
    let mut bad = Vec::new();
    let (mut clean_n, mut clean_auto, mut clean_bonded, mut clean_bond_auto) = (0, 0, 0, 0);
    for (name, det, m) in &results {
        let clean = name.contains("clean");
        bad.extend(check_auto(name, det, m, if clean { 1.0 } else { 1.5 }));
        if !m.kind_ok {
            bad.push(format!("{name}: 유형이 틀렸다"));
        }
        if clean {
            clean_n += 1;
            if det.outline_status == OutlineStatus::Auto {
                clean_auto += 1;
            }
            if det.kind == PadKind::Bonded {
                clean_bonded += 1;
                if det.bond.status == BondStatus::Auto {
                    clean_bond_auto += 1;
                }
            }
        }
    }
    assert!(bad.is_empty(), "{}", bad.join("\n"));
    // 깨끗한 이미지는 대부분 사람 손 없이 지나가야 한다.
    assert!(
        clean_auto * 5 >= clean_n * 4,
        "깨끗한 이미지 {clean_n}장 중 자동 {clean_auto}장"
    );
    assert!(
        clean_bond_auto * 5 >= clean_bonded * 4,
        "깨끗한 접합 이미지 {clean_bonded}장 중 접합선 자동 {clean_bond_auto}장"
    );
}

#[test]
fn degraded_grid_never_claims_a_wrong_kind_and_lowers_bond_status() {
    let jobs: Vec<(String, SynthSpec)> = common::base_grid(&[1, 2, 3], 1536, 1024)
        .into_iter()
        .filter(|(n, _)| n.contains("degraded"))
        .collect();
    assert!(!jobs.is_empty());
    let mut bad = Vec::new();
    for (name, det, m) in run_all(&jobs) {
        if det.kind_status == Confidence::Sure && !m.kind_ok {
            bad.push(format!("{name}: 유형을 확신했지만 틀렸다"));
        }
        if det.bond.status == BondStatus::Auto && m.bond_max.is_none_or(|e| e > 3.0) {
            bad.push(format!("{name}: 자동 접합선의 오차 {:?}", m.bond_max));
        }
        if det.outline_status != OutlineStatus::Auto && det.reasons.is_empty() {
            bad.push(format!("{name}: 상태를 낮췄는데 이유가 없다"));
        }
    }
    assert!(bad.is_empty(), "{}", bad.join("\n"));
}

#[test]
fn variants_keep_the_promises_of_auto() {
    let mut jobs: Vec<(String, SynthSpec)> = Vec::new();
    let mut hidden: Vec<String> = Vec::new();
    for (preset, seed) in [(Preset::Clean, 4), (Preset::Normal, 5)] {
        for (name, spec, visible) in common::variants(preset, seed) {
            if spec.layout == Layout::Bonded && !visible {
                hidden.push(name.clone());
            }
            jobs.push((name, spec));
        }
    }
    assert!(!hidden.is_empty(), "접합선이 안 보이는 변형이 있어야 한다");
    let mut bad = Vec::new();
    for (name, det, m) in run_all(&jobs) {
        if det.kind_status == Confidence::Sure && !m.kind_ok {
            bad.push(format!("{name}: 유형을 확신했지만 틀렸다"));
        }
        if hidden.contains(&name) {
            // 접합선이 보이지 않으면 자동으로 확정하면 안 된다.
            if det.bond.status == BondStatus::Auto {
                bad.push(format!("{name}: 보이지 않는 접합선을 자동으로 확정했다"));
            }
        } else if det.bond.status == BondStatus::Auto && m.bond_max.is_none_or(|e| e > 2.0) {
            bad.push(format!("{name}: 자동 접합선의 오차 {:?}", m.bond_max));
        }
        if name.starts_with("clean") && det.outline_status == OutlineStatus::Auto {
            if m.raw_wall_max > 1.5 {
                bad.push(format!(
                    "{name}: 자동 윤곽의 옆벽 오차 {:.2}픽셀",
                    m.raw_wall_max
                ));
            }
            if m.barrier_in > 0 {
                bad.push(format!(
                    "{name}: 자동 윤곽 안에 barrier 화소 {}개",
                    m.barrier_in
                ));
            }
        }
    }
    assert!(bad.is_empty(), "{}", bad.join("\n"));
}

#[test]
fn kind_hint_is_respected() {
    let spec = SynthSpec::preset(Preset::Clean, Layout::Bonded, Case::Case1, 2, 768, 512);
    let img = generate(&spec).unwrap();
    let p = PadParams::default();
    let as_single = detect_pad(&img.gray8, &p, Some(PadKind::Single));
    assert_eq!(as_single.kind, PadKind::Single);
    assert_eq!(as_single.bond.status, BondStatus::NotApplicable);
    let as_bonded = detect_pad(&img.gray8, &p, Some(PadKind::Bonded));
    assert_eq!(as_bonded.kind, PadKind::Bonded);
}

#[test]
fn result_is_deterministic() {
    for layout in [Layout::Bonded, Layout::Single] {
        let spec = SynthSpec::preset(Preset::Normal, layout, Case::Case2, 3, 768, 512);
        let img = generate(&spec).unwrap();
        let p = PadParams::default();
        let a = detection_to_json(&detect_pad(&img.gray8, &p, None)).to_string();
        let b = std::thread::scope(|sc| {
            sc.spawn(|| detection_to_json(&detect_pad(&img.gray8, &p, None)).to_string())
                .join()
                .unwrap()
        });
        assert_eq!(a, b);
    }
}

/// 시드가 정해진 작은 난수(시험 전용).
fn lcg(state: &mut u64) -> u8 {
    *state = state
        .wrapping_mul(6364136223846793005)
        .wrapping_add(1442695040888963407);
    (*state >> 56) as u8
}

fn assert_sane(name: &str, g: &Gray8, det: &PadDetection) {
    // 크기가 0인 영상에서는 1x1로 보고 기본 사각형을 돌려준다.
    let (w, h) = (g.w.max(1) as f64, g.h.max(1) as f64);
    for p in &det.outline.pts {
        assert!(
            p.x.is_finite() && p.y.is_finite(),
            "{name}: 꼭짓점이 유한해야 한다"
        );
        assert!(
            p.x >= 0.0 && p.y >= 0.0 && p.x <= w && p.y <= h,
            "{name}: 꼭짓점 {p:?}이 영상 안에 있어야 한다"
        );
    }
    assert_eq!(det.outline.pts.len(), det.vertex_roles.len(), "{name}");
    if det.outline_status != OutlineStatus::Auto {
        assert!(
            !det.reasons.is_empty(),
            "{name}: 상태를 낮춘 이유가 있어야 한다"
        );
    }
}

#[test]
fn images_without_a_pad_do_not_panic_and_are_not_auto() {
    let p = PadParams::default();
    let mut cases: Vec<(String, Gray8)> = Vec::new();
    for v in [0u8, 25, 128, 255] {
        cases.push((format!("고른 영상 {v}"), Gray8::filled(640, 400, v)));
    }
    let mut noise = Gray8::filled(640, 400, 0);
    let mut st = 12345u64;
    for px in noise.data.iter_mut() {
        *px = lcg(&mut st);
    }
    cases.push(("잡음뿐인 영상".to_string(), noise));
    let mut weak = Gray8::filled(640, 400, 0);
    for px in weak.data.iter_mut() {
        *px = 100 + lcg(&mut st) % 12;
    }
    cases.push(("약한 잡음".to_string(), weak));
    // 가로 층만 있는 영상(pad 없음).
    let mut layers = Gray8::filled(640, 400, 30);
    for y in 150..250 {
        for x in 0..640 {
            layers.data[y * 640 + x] = 140;
        }
    }
    cases.push(("가로 층뿐인 영상".to_string(), layers));
    for (name, g) in &cases {
        let det = detect_pad(g, &p, None);
        assert_sane(name, g, &det);
        assert_ne!(
            det.outline_status,
            OutlineStatus::Auto,
            "{name}: pad가 없는데 자동이면 안 된다"
        );
        assert_ne!(det.bond.status, BondStatus::Auto, "{name}");
    }
}

#[test]
fn tiny_and_odd_sized_images_do_not_panic() {
    let p = PadParams::default();
    let mut st = 777u64;
    for (w, h) in [
        (0usize, 0usize),
        (1, 1),
        (8, 8),
        (640, 1),
        (1, 300),
        (3, 2000),
        (2000, 3),
        (17, 13),
        (64, 48),
    ] {
        for fill in [None, Some(0u8), Some(200u8)] {
            let mut g = Gray8::filled(w, h, fill.unwrap_or(0));
            if fill.is_none() {
                for px in g.data.iter_mut() {
                    *px = lcg(&mut st);
                }
            }
            let det = detect_pad(&g, &p, None);
            assert_sane(&format!("{w}x{h}"), &g, &det);
            assert_ne!(det.outline_status, OutlineStatus::Auto, "{w}x{h}");
            for hint in [PadKind::Single, PadKind::Bonded] {
                let det = detect_pad(&g, &p, Some(hint));
                assert_sane(&format!("{w}x{h} {hint:?}"), &g, &det);
            }
        }
    }
}

/// 영상 가득 Cu(무늬만 있고 벽이 없음)와, pad가 테두리에 닿은 영상.
#[test]
fn all_copper_and_border_touching_pads_do_not_panic() {
    let p = PadParams::default();
    // Cu만: 블록마다 밝기가 다른 무늬.
    let (w, h) = (640usize, 400usize);
    let mut cu = Gray8::filled(w, h, 0);
    let mut st = 99u64;
    let mut levels = [0u8; 64];
    for l in levels.iter_mut() {
        *l = 80 + lcg(&mut st) % 120;
    }
    for y in 0..h {
        for x in 0..w {
            cu.data[y * w + x] = levels[(y / 50) * 8 + (x / 80) % 8];
        }
    }
    let det = detect_pad(&cu, &p, None);
    assert_sane("Cu뿐인 영상", &cu, &det);
    assert_ne!(
        det.outline_status,
        OutlineStatus::Auto,
        "벽이 없는데 자동이면 안 된다"
    );

    // pad가 왼쪽·오른쪽·위·아래 테두리에 닿게 합성 이미지를 잘라 낸다.
    let spec = SynthSpec::preset(Preset::Clean, Layout::Single, Case::Case1, 5, 768, 512);
    let img = generate(&spec).unwrap();
    let xs: Vec<f64> = img.truth.cu_outline.iter().map(|q| q.0).collect();
    let ys: Vec<f64> = img.truth.cu_outline.iter().map(|q| q.1).collect();
    let (x_lo, x_hi) = (
        xs.iter().copied().fold(f64::INFINITY, f64::min) as usize,
        xs.iter().copied().fold(0.0, f64::max) as usize,
    );
    let (y_lo, y_hi) = (
        ys.iter().copied().fold(f64::INFINITY, f64::min) as usize,
        ys.iter().copied().fold(0.0, f64::max) as usize,
    );
    let (xm, ym) = ((x_lo + x_hi) / 2, (y_lo + y_hi) / 2);
    let crops = [
        ("왼쪽이 잘림", xm, 0, 768, 512),
        ("오른쪽이 잘림", 0, 0, xm, 512),
        ("위가 잘림", 0, ym, 768, 512),
        ("아래가 잘림", 0, 0, 768, ym),
        ("pad 안쪽만", x_lo + 20, y_lo + 10, x_hi - 20, y_hi - 10),
    ];
    for (name, x0, y0, x1, y1) in crops {
        let (cw, ch) = (x1 - x0, y1 - y0);
        let mut g = Gray8::filled(cw, ch, 0);
        for y in 0..ch {
            let src = (y0 + y) * 768 + x0;
            g.data[y * cw..(y + 1) * cw].copy_from_slice(&img.gray8.data[src..src + cw]);
        }
        let det = detect_pad(&g, &p, None);
        assert_sane(name, &g, &det);
        assert_ne!(
            det.outline_status,
            OutlineStatus::Auto,
            "{name}: 잘린 pad는 사람이 확인해야 한다"
        );
    }
}

/// 배포 빌드에서 3072x2048 한 장이 0.5초 안에 끝나는지 본다(디버그 빌드에서는 재지 않는다).
#[test]
fn large_image_is_fast_in_release() {
    let spec = SynthSpec::preset(Preset::Normal, Layout::Bonded, Case::Case1, 7, 3072, 2048);
    let img = generate(&spec).unwrap();
    let p = PadParams::default();
    let t0 = std::time::Instant::now();
    let det = detect_pad(&img.gray8, &p, None);
    let dt = t0.elapsed().as_secs_f64();
    assert_eq!(det.kind, PadKind::Bonded);
    if !cfg!(debug_assertions) {
        // 다른 시험과 함께 돌 때의 여유를 두어 기준(0.5초)의 3배까지 허용한다.
        assert!(dt < 1.5, "3072x2048에 {dt:.2}초 걸렸다");
    }
}
