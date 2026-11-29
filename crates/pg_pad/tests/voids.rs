//! 접합면 void 자동 검출 시험.
//!
//! 합성 접합 쌍(CASE 1, 1536x1024)의 답과 견준다. 합성 생성기의 pore는 Cu 안쪽에만 놓여 접합선에 닿지 않으므로,
//! 접합면 void는 이 시험이 접합선 위에 렌즈 모양으로 그려 넣는다(`pg_eval`의 `void_eval` 예제와 같은 방법).
//! 손으로 만든 작은 영상으로 어두운 grain·가는 선·넓은 검정 영역을 어떻게 다루는지도 본다.

use pg_img::geom::{LineY, Polygon};
use pg_img::{Gray8, Mask};
use pg_pad::{
    BondVoidDetection, BondVoidParams, OutlineStatus, PadParams, detect_bond_voids, detect_pad,
    void_grade,
};
use pg_synth::{Case, Layout, Look, Preset, SynthImage, SynthSpec, generate};

/// 결정적 난수(splitmix64).
struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }

    fn range(&mut self, lo: f64, hi: f64) -> f64 {
        lo + (hi - lo) * ((self.next() >> 11) as f64 / (1u64 << 53) as f64)
    }
}

/// 렌즈 모양 void 하나를 그리고 답 마스크(화소 중심이 타원 안)에 적는다.
/// 가장자리는 `edge_px`화소에 걸쳐 매끄럽게 바뀌고, `rim_dn`이 0보다 크면 아래쪽 가장자리 밖에 밝은 테를 둔다.
fn paint_lens(
    img: &mut Gray8,
    truth: &mut Mask,
    (cx, cy): (f64, f64),
    (rx, ry): (f64, f64),
    core_dn: f64,
    edge_px: f64,
    rim_dn: f64,
) {
    let (w, h) = (img.w, img.h);
    let reach = edge_px + 3.0;
    let xa = (cx - rx - reach).floor().max(0.0) as usize;
    let xb = ((cx + rx + reach).ceil().max(0.0) as usize).min(w.saturating_sub(1));
    let ya = (cy - ry - reach).floor().max(0.0) as usize;
    let yb = ((cy + ry + reach).ceil().max(0.0) as usize).min(h.saturating_sub(1));
    for y in ya..=yb {
        for x in xa..=xb {
            let (dx, dy) = (x as f64 + 0.5 - cx, y as f64 + 0.5 - cy);
            let e = ((dx / rx) * (dx / rx) + (dy / ry) * (dy / ry)).sqrt();
            // 타원 가장자리까지의 거리(안쪽이 +)의 근사.
            let d = if e < 1e-9 {
                rx.min(ry)
            } else {
                let g = ((dx / (rx * rx)) * (dx / (rx * rx)) + (dy / (ry * ry)) * (dy / (ry * ry)))
                    .sqrt()
                    / e;
                (1.0 - e) / g
            };
            let i = y * w + x;
            if e < 1.0 {
                truth.data[i] = 1;
            }
            let t = ((d + edge_px) / (2.0 * edge_px)).clamp(0.0, 1.0);
            let a = t * t * (3.0 - 2.0 * t);
            let mut v = f64::from(img.data[i]) * (1.0 - a) + core_dn * a;
            if rim_dn > 0.0 && dy > 0.0 {
                let u = (d + 1.5) / 0.9;
                v += rim_dn * (-0.5 * u * u).exp() * (1.0 - a);
            }
            img.data[i] = v.round().clamp(0.0, 255.0) as u8;
        }
    }
}

/// 접합선 위에 렌즈 void `count`개를 그린다(폭 12~48화소, 두께 5~10화소, 절반은 밝은 테). 돌려주는 것: 답 마스크.
fn add_lens_voids(s: &mut SynthImage, seed: u64, count: usize) -> Mask {
    let t = &s.truth;
    let mut truth = Mask::filled(t.width, t.height, 0);
    let (Some(line), Some((xa, xb))) = (t.bond_line, t.overlap_px) else {
        return truth;
    };
    let mut rng = Rng(seed ^ 0x51ED_2701);
    // 검정 수준: 생성기의 pore 안 밝기(12 DN)에 이 영상의 노출을 넣은 값.
    let core = (12.0 * t.exposure_gain + t.exposure_offset_dn).clamp(0.0, 255.0);
    let span = (xb - xa) / count as f64;
    for k in 0..count {
        let rx = rng.range(6.0, 24.0);
        let ry = rng.range(2.5, 5.0);
        let cx = xa + span * (k as f64 + rng.range(0.3, 0.7));
        let cy = line.y_at(cx) + rng.range(-1.0, 1.0);
        let rim = if k % 2 == 0 { 60.0 } else { 0.0 };
        let edge = rng.range(0.8, 1.6);
        paint_lens(
            &mut s.gray8,
            &mut truth,
            (cx, cy),
            (rx, ry),
            core,
            edge,
            rim,
        );
    }
    truth
}

/// 참인 화소의 덩어리(8-이웃)에 1부터 번호를 준다. 돌려주는 것: (번호 지도, 덩어리 수).
fn components(mask: &[bool], w: usize, h: usize) -> (Vec<u32>, usize) {
    let mut lab = vec![0u32; mask.len()];
    let mut n = 0usize;
    let mut stack = Vec::new();
    for start in 0..mask.len() {
        if !mask[start] || lab[start] != 0 {
            continue;
        }
        n += 1;
        lab[start] = n as u32;
        stack.push(start);
        while let Some(i) = stack.pop() {
            let (x, y) = (i % w, i / w);
            for ny in y.saturating_sub(1)..=(y + 1).min(h - 1) {
                for nx in x.saturating_sub(1)..=(x + 1).min(w - 1) {
                    let j = ny * w + nx;
                    if mask[j] && lab[j] == 0 {
                        lab[j] = n as u32;
                        stack.push(j);
                    }
                }
            }
        }
    }
    (lab, n)
}

/// 답과 견준 결과. 화소 지표는 검출기가 본 곳(등급이 0이 아닌 화소)에서만 센다.
#[derive(Debug, Clone, Copy, Default)]
struct Score {
    tp: usize,
    fp: usize,
    fn_px: usize,
    /// 본 곳 안의 답 void 덩어리 수.
    truth_objs: usize,
    /// 그 가운데 확정 화소가 하나라도 겹친 덩어리 수.
    hit_objs: usize,
    /// 답 void와 겹치지 않는 확정 덩어리 수.
    false_objs: usize,
}

impl Score {
    fn add(&mut self, o: &Score) {
        self.tp += o.tp;
        self.fp += o.fp;
        self.fn_px += o.fn_px;
        self.truth_objs += o.truth_objs;
        self.hit_objs += o.hit_objs;
        self.false_objs += o.false_objs;
    }

    fn precision(&self) -> f64 {
        self.tp as f64 / (self.tp + self.fp).max(1) as f64
    }

    fn recall(&self) -> f64 {
        self.tp as f64 / (self.tp + self.fn_px).max(1) as f64
    }
}

fn score(det: &BondVoidDetection, truth: &Mask) -> Score {
    let (w, h) = (det.grades.w, det.grades.h);
    let g = &det.grades.data;
    let t_in: Vec<bool> = (0..g.len())
        .map(|i| g[i] != void_grade::UNREVIEWED && truth.data[i] != 0)
        .collect();
    let d_in: Vec<bool> = g.iter().map(|&v| v == void_grade::CONFIRMED).collect();
    let mut s = Score::default();
    for i in 0..g.len() {
        match (t_in[i], d_in[i]) {
            (true, true) => s.tp += 1,
            (false, true) => s.fp += 1,
            (true, false) => s.fn_px += 1,
            _ => {}
        }
    }
    let (tl, tn) = components(&t_in, w, h);
    let (dl, dn) = components(&d_in, w, h);
    let mut t_hit = vec![false; tn + 1];
    let mut d_hit = vec![false; dn + 1];
    for i in 0..g.len() {
        if tl[i] != 0 && dl[i] != 0 {
            t_hit[tl[i] as usize] = true;
            d_hit[dl[i] as usize] = true;
        }
    }
    s.truth_objs = tn;
    s.hit_objs = t_hit.iter().filter(|&&v| v).count();
    s.false_objs = dn - d_hit.iter().filter(|&&v| v).count();
    s
}

fn bonded(preset: Preset, look: Look, seed: u64) -> SynthSpec {
    SynthSpec::preset_with_look(preset, look, Layout::Bonded, Case::Case1, seed, 1536, 1024)
}

/// pore와 턱 모서리 틈을 끈 설정.
fn without_voids(mut spec: SynthSpec) -> SynthSpec {
    spec.pores.density_per_um2 = 0.0;
    spec.bond.step_void = false;
    spec
}

/// 답의 Cu 윤곽과 접합선.
fn truth_roi(s: &SynthImage) -> (Polygon, LineY) {
    let l = s.truth.bond_line.expect("접합 쌍");
    (
        Polygon::from_xy(&s.truth.cu_outline),
        LineY::new(l.y0, l.slope),
    )
}

fn run(s: &SynthImage) -> BondVoidDetection {
    let (roi, line) = truth_roi(s);
    detect_bond_voids(&s.gray8, &roi, &line, &BondVoidParams::default())
}

#[test]
fn lens_voids_on_the_bond_line_are_found() {
    let mut total = Score::default();
    for preset in Preset::all() {
        for seed in [14u64, 23] {
            let mut s = generate(&without_voids(bonded(preset, Look::Equiaxed, seed))).unwrap();
            let truth = add_lens_voids(&mut s, seed, 4);
            let det = run(&s);
            let sc = score(&det, &truth);
            println!(
                "렌즈 {} s{seed}: 정밀도 {:.3} 재현율 {:.3} 덩어리 {}/{} 헛것 {} 확정 {} 의심 {} {:?}",
                preset.name(),
                sc.precision(),
                sc.recall(),
                sc.hit_objs,
                sc.truth_objs,
                sc.false_objs,
                det.void_count,
                det.suspected_count,
                det.status
            );
            assert_eq!(
                sc.truth_objs, 4,
                "그려 넣은 void가 모두 띠 안에 있어야 한다"
            );
            assert_eq!(sc.hit_objs, 4, "{} s{seed}", preset.name());
            assert_eq!(det.void_count, 4, "{} s{seed}", preset.name());
            assert_eq!(det.status, OutlineStatus::Auto, "{:?}", det.reasons);
            assert!(det.reasons.is_empty());
            total.add(&sc);
        }
    }
    println!(
        "렌즈 합계: 정밀도 {:.3} 재현율 {:.3} 헛것 덩어리 {}",
        total.precision(),
        total.recall(),
        total.false_objs
    );
    assert!(total.precision() >= 0.98, "정밀도 {}", total.precision());
    // 가장자리를 "검정과 Cu의 어두운 끝의 가운데"에서 끊으므로 한 화소쯤 작게 잡힌다.
    assert!(total.recall() >= 0.70, "재현율 {}", total.recall());
    assert_eq!(total.false_objs, 0);
}

#[test]
fn synth_pores_in_the_band_match_truth() {
    let mut total = Score::default();
    for preset in [Preset::Normal, Preset::Degraded] {
        for seed in [15u64, 22] {
            let s = generate(&bonded(preset, Look::Equiaxed, seed)).unwrap();
            let det = run(&s);
            let sc = score(&det, &s.truth.void_mask);
            println!(
                "pore {} s{seed}: 정밀도 {:.3} 재현율 {:.3} 덩어리 {}/{} 헛것 {} 확정 {} {:?}",
                preset.name(),
                sc.precision(),
                sc.recall(),
                sc.hit_objs,
                sc.truth_objs,
                sc.false_objs,
                det.void_count,
                det.status
            );
            assert_ne!(det.status, OutlineStatus::NotFound, "{:?}", det.reasons);
            total.add(&sc);
        }
    }
    println!(
        "pore 합계: 정밀도 {:.3} 재현율 {:.3} 덩어리 {}/{} 헛것 {}",
        total.precision(),
        total.recall(),
        total.hit_objs,
        total.truth_objs,
        total.false_objs
    );
    assert!(total.truth_objs >= 10, "띠 안에 pore가 충분히 있어야 한다");
    assert!(total.precision() >= 0.97, "정밀도 {}", total.precision());
    // 반지름 2~6화소의 작은 구멍이라 가장자리 화소의 몫이 크다.
    assert!(total.recall() >= 0.65, "재현율 {}", total.recall());
    assert!(
        total.hit_objs * 10 >= total.truth_objs * 9,
        "덩어리 {}/{}",
        total.hit_objs,
        total.truth_objs
    );
    assert_eq!(total.false_objs, 0);
}

#[test]
fn images_without_voids_give_no_voids() {
    for preset in Preset::all() {
        for look in Look::all() {
            let seed = 16u64;
            let s = generate(&without_voids(bonded(preset, look, seed))).unwrap();
            let det = run(&s);
            let name = format!("{} {} s{seed}", preset.name(), look.name());
            assert_eq!(det.void_count, 0, "{name}");
            assert_eq!(det.suspected_count, 0, "{name}");
            assert_eq!(det.status, OutlineStatus::Auto, "{name}: {:?}", det.reasons);
            assert!(
                det.grades
                    .data
                    .iter()
                    .all(|&g| g == void_grade::UNREVIEWED || g == void_grade::NONE),
                "{name}"
            );
        }
    }
}

#[test]
fn band_covers_every_column_on_the_bond_line() {
    let s = generate(&bonded(Preset::Normal, Look::Equiaxed, 18)).unwrap();
    let det = run(&s);
    let (roi, line) = truth_roi(&s);
    let (w, h) = (s.gray8.w, s.gray8.h);
    let mask = roi.rasterize(w, h).unwrap();
    assert_eq!((det.grades.w, det.grades.h), (w, h));
    assert!(det.band_half_px >= 4);
    let mut cols = 0usize;
    for x in 0..w {
        // `pg_measure::BondLine::split_row`와 같은 식: 접합선 바로 아래 행.
        let below = (line.y_at(x as f64 + 0.5) - 0.5).ceil() as usize;
        let above = below - 1;
        if mask.get(x, above) != 0 && mask.get(x, below) != 0 {
            cols += 1;
            assert_ne!(det.grades.get(x, above), void_grade::UNREVIEWED, "x={x}");
            assert_ne!(det.grades.get(x, below), void_grade::UNREVIEWED, "x={x}");
        }
    }
    assert!(cols > 300, "겹침 구간 {cols}열");
    for (i, &g) in det.grades.data.iter().enumerate() {
        assert!(g <= void_grade::CONFIRMED);
        if mask.data[i] == 0 {
            assert_eq!(g, void_grade::UNREVIEWED, "ROI 밖은 보지 않는다");
        }
    }
    // 띠 반폭을 직접 주면 그 값을 쓴다.
    let narrow = detect_bond_voids(&s.gray8, &roi, &line, &BondVoidParams { band_half_px: 12 });
    assert_eq!(narrow.band_half_px, 12);
    let seen = |d: &BondVoidDetection| d.grades.data.iter().filter(|&&g| g != 0).count();
    assert!(seen(&narrow) < seen(&det));
}

#[test]
fn same_input_gives_same_result() {
    let mut s = generate(&bonded(Preset::Degraded, Look::Nanotwin, 19)).unwrap();
    add_lens_voids(&mut s, 19, 4);
    let a = run(&s);
    let b = run(&s);
    assert_eq!(a, b);
    let copy = s.clone();
    let c = std::thread::spawn(move || run(&copy)).join().unwrap();
    assert_eq!(a, c);
}

#[test]
fn works_with_the_outline_found_by_detect_pad() {
    // 실제 흐름처럼 자동으로 찾은 윤곽과 접합선을 준다.
    let seed = 21u64;
    let mut s = generate(&without_voids(bonded(Preset::Normal, Look::Equiaxed, seed))).unwrap();
    let pad = detect_pad(&s.gray8, &PadParams::default(), None);
    let line = pad.bond.best_line().expect("접합선");
    let params = BondVoidParams::default();
    let clean = detect_bond_voids(&s.gray8, &pad.outline, &line, &params);
    println!(
        "detect_pad 윤곽, void 없음: 확정 {} 의심 {} {:?} {:?}",
        clean.void_count, clean.suspected_count, clean.status, clean.reasons
    );
    assert_eq!(clean.void_count, 0);
    assert_eq!(clean.status, OutlineStatus::Auto, "{:?}", clean.reasons);

    let truth = add_lens_voids(&mut s, seed, 4);
    let det = detect_bond_voids(&s.gray8, &pad.outline, &line, &params);
    let sc = score(&det, &truth);
    println!(
        "detect_pad 윤곽, 렌즈: 정밀도 {:.3} 재현율 {:.3} 덩어리 {}/{} 헛것 {} {:?}",
        sc.precision(),
        sc.recall(),
        sc.hit_objs,
        sc.truth_objs,
        sc.false_objs,
        det.status
    );
    assert_eq!(sc.hit_objs, 4);
    assert_eq!(sc.false_objs, 0);
}

/// 손으로 만든 영상: 검정(10 DN) 절연막 위에, 25화소 칸마다 밝기가 다른(70~200 DN) Cu 사각형.
/// Cu는 x 40~360, y 40~260이고 접합선은 y = 150이다. 화소마다 ±2 DN의 결정적 잡음이 있다.
fn mosaic() -> (Gray8, Polygon, LineY) {
    let (w, h) = (400usize, 300usize);
    let mut img = Gray8::filled(w, h, 10);
    let mut rng = Rng(7);
    for y in 40..260 {
        for x in 40..360 {
            let tile = ((x / 25) * 7 + (y / 25) * 13) % 14;
            let tone = 70 + tile as i32 * 10;
            let noise = (rng.next() % 5) as i32 - 2;
            img.set(x, y, (tone + noise) as u8);
        }
    }
    (
        img,
        Polygon::rect(40.0, 40.0, 360.0, 260.0),
        LineY::horizontal(150.0),
    )
}

fn fill(img: &mut Gray8, x: std::ops::Range<usize>, y: std::ops::Range<usize>, v: u8) {
    for yy in y {
        for xx in x.clone() {
            img.set(xx, yy, v);
        }
    }
}

#[test]
fn small_black_blob_is_a_void_but_dark_grain_and_thin_lines_are_not() {
    let (mut img, roi, line) = mosaic();
    let params = BondVoidParams::default();
    let base = detect_bond_voids(&img, &roi, &line, &params);
    assert_eq!(base.status, OutlineStatus::Auto, "{:?}", base.reasons);
    assert_eq!((base.void_count, base.suspected_count), (0, 0));

    // 어두운 grain(45 DN: 다른 grain보다 어둡지만 검정 10 DN과는 멀다), 접합선에 걸침.
    fill(&mut img, 200..240, 135..170, 45);
    // 검정 가는 가로선(두께 2화소)과 세로 줄(폭 2화소): 분해되지 않은 선.
    fill(&mut img, 260..330, 149..151, 10);
    fill(&mut img, 340..342, 130..170, 10);
    // 검정 세로 줄(폭 4화소, 길이 20화소): 커튼처럼 세로로 길다.
    fill(&mut img, 60..64, 140..160, 10);
    let det = detect_bond_voids(&img, &roi, &line, &params);
    assert_eq!(det.status, OutlineStatus::Auto, "{:?}", det.reasons);
    assert_eq!((det.void_count, det.suspected_count), (0, 0));

    // 접합선 위의 작은 검정 렌즈(폭 24, 두께 8화소).
    let mut truth = Mask::filled(img.w, img.h, 0);
    paint_lens(
        &mut img,
        &mut truth,
        (100.0, 150.0),
        (12.0, 4.0),
        10.0,
        1.0,
        0.0,
    );
    let det = detect_bond_voids(&img, &roi, &line, &params);
    assert_eq!(det.status, OutlineStatus::Auto, "{:?}", det.reasons);
    assert_eq!((det.void_count, det.suspected_count), (1, 0));
    let sc = score(&det, &truth);
    assert_eq!((sc.hit_objs, sc.false_objs), (1, 0));
    assert!(sc.precision() > 0.95 && sc.recall() > 0.6, "{sc:?}");
    assert_eq!(det.grades.get(100, 150), void_grade::CONFIRMED);
    assert_eq!(det.grades.get(220, 150), void_grade::NONE);
    assert_eq!(det.grades.get(280, 149), void_grade::NONE);
}

#[test]
fn large_black_region_asks_for_confirmation() {
    let (mut img, roi, line) = mosaic();
    // 접합선에 걸친 넓은 검정 영역(60 x 72화소): 큰 void인지 검정에 가까운 grain인지 알 수 없다.
    fill(&mut img, 150..210, 114..186, 11);
    let det = detect_bond_voids(&img, &roi, &line, &BondVoidParams::default());
    assert_eq!(det.status, OutlineStatus::NeedsConfirm);
    assert_eq!((det.void_count, det.suspected_count), (0, 1));
    assert_eq!(det.reasons.len(), 1);
    assert!(det.reasons[0].contains("확인"), "{:?}", det.reasons);
    assert_eq!(det.grades.get(180, 150), void_grade::SUSPECTED);
    // 띠(반폭 33화소) 밖으로 이어진 부분도 같은 덩어리로 표시한다.
    assert_eq!(det.band_half_px, 33);
    assert_eq!(det.grades.get(180, 115), void_grade::SUSPECTED);
    assert_eq!(det.grades.get(100, 115), void_grade::UNREVIEWED);
}

#[test]
fn mostly_void_bond_line_asks_for_confirmation() {
    let (mut img, roi, line) = mosaic();
    // 접합선의 절반을 덮는 납작한 검정 띠(두께 6화소).
    fill(&mut img, 80..240, 147..153, 10);
    let det = detect_bond_voids(&img, &roi, &line, &BondVoidParams::default());
    assert_eq!(det.void_count, 1);
    assert_eq!(det.status, OutlineStatus::NeedsConfirm);
    assert!(det.reasons[0].contains("많은 부분"), "{:?}", det.reasons);
}

#[test]
fn black_grains_make_the_image_unjudgeable() {
    let (mut img, roi, line) = mosaic();
    // 띠 밖에 검정만큼 어두운 grain이 여럿: 밝기로는 void를 가릴 수 없다.
    fill(&mut img, 50..110, 50..90, 11);
    fill(&mut img, 250..330, 210..250, 12);
    let det = detect_bond_voids(&img, &roi, &line, &BondVoidParams::default());
    assert_eq!(det.status, OutlineStatus::NotFound);
    assert_eq!(det.reasons.len(), 1);
    assert!(det.grades.data.iter().all(|&g| g == void_grade::UNREVIEWED));
    assert_eq!(det.band_half_px, 0);
}

#[test]
fn bad_inputs_do_not_panic() {
    let p = BondVoidParams::default();
    let line = LineY::horizontal(5.0);
    let roi = Polygon::rect(1.0, 1.0, 9.0, 9.0);
    let check = |img: &Gray8, roi: &Polygon, line: &LineY, p: &BondVoidParams| {
        let det = detect_bond_voids(img, roi, line, p);
        assert_eq!(det.grades.data.len(), det.grades.w * det.grades.h);
        assert!(det.grades.data.iter().all(|&g| g <= void_grade::CONFIRMED));
        if det.status == OutlineStatus::NotFound {
            assert!(det.grades.data.iter().all(|&g| g == 0));
            assert_eq!(det.void_count, 0);
            assert!(!det.reasons.is_empty());
        }
        det
    };

    // 빈 영상, 한 화소, 아주 작은 영상.
    for (w, h) in [(0, 0), (0, 5), (5, 0), (1, 1), (2, 3), (10, 10), (40, 3)] {
        let img = Gray8::filled(w, h, 100);
        let det = check(&img, &roi, &line, &p);
        assert_eq!((det.grades.w, det.grades.h), (w, h));
        assert_eq!(det.status, OutlineStatus::NotFound, "{w}x{h}");
    }
    // 자료 길이가 맞지 않는 영상.
    let broken = Gray8 {
        w: 10,
        h: 10,
        data: vec![0; 7],
    };
    let det = check(&broken, &roi, &line, &p);
    assert_eq!((det.grades.w, det.grades.h), (0, 0));
    let huge = Gray8 {
        w: usize::MAX,
        h: 3,
        data: vec![0; 4],
    };
    assert_eq!(
        check(&huge, &roi, &line, &p).status,
        OutlineStatus::NotFound
    );

    let img = {
        let (img, _, _) = mosaic();
        img
    };
    let good_roi = Polygon::rect(40.0, 40.0, 360.0, 260.0);
    // 올바르지 않은 접합선.
    for bad in [
        LineY::new(f64::NAN, 0.0),
        LineY::new(150.0, f64::INFINITY),
        LineY::new(f64::NEG_INFINITY, 0.0),
    ] {
        assert_eq!(
            check(&img, &good_roi, &bad, &p).status,
            OutlineStatus::NotFound
        );
    }
    // 영상 밖을 지나는 접합선, 아주 가파른 접합선, 아주 큰 값.
    for odd in [
        LineY::horizontal(-50.0),
        LineY::horizontal(1.0e9),
        LineY::new(150.0, 1.0e6),
        LineY::new(1.0e300, -1.0e300),
        LineY::new(0.0, 0.75),
    ] {
        check(&img, &good_roi, &odd, &p);
    }
    // 올바르지 않은 다각형: 비었음, 점 둘, NaN, 영상 밖, 넓이 0, 자기 자신과 만남.
    for poly in [
        Polygon::new(Vec::new()),
        Polygon::from_xy(&[(1.0, 1.0), (5.0, 5.0)]),
        Polygon::from_xy(&[(1.0, 1.0), (f64::NAN, 5.0), (9.0, 2.0)]),
        Polygon::rect(1000.0, 1000.0, 2000.0, 2000.0),
        Polygon::rect(-500.0, -500.0, -100.0, -100.0),
        Polygon::from_xy(&[(10.0, 10.0), (50.0, 10.0), (90.0, 10.0)]),
        Polygon::from_xy(&[(50.0, 50.0), (300.0, 250.0), (300.0, 50.0), (50.0, 250.0)]),
        Polygon::rect(-1.0e12, -1.0e12, 1.0e12, 1.0e12),
        Polygon::rect(100.0, 148.0, 104.0, 152.0),
    ] {
        check(&img, &poly, &LineY::horizontal(150.0), &p);
    }
    // 아주 큰 띠 반폭, 아주 작은 띠 반폭.
    for half in [1u32, 3, 100_000, u32::MAX] {
        let det = check(
            &img,
            &good_roi,
            &LineY::horizontal(150.0),
            &BondVoidParams { band_half_px: half },
        );
        if det.status != OutlineStatus::NotFound {
            assert!(det.band_half_px >= 4 && det.band_half_px as usize <= img.h);
        }
    }
    // 밝기가 모두 같은 영상, 모두 검정인 영상.
    for v in [0u8, 128, 255] {
        let flat = Gray8::filled(200, 120, v);
        let det = check(
            &flat,
            &Polygon::rect(10.0, 10.0, 190.0, 110.0),
            &LineY::horizontal(60.0),
            &p,
        );
        assert_eq!(det.void_count, 0);
    }
}
