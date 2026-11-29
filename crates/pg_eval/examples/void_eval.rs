//! 접합면 void 자동 검출(`pg_pad::detect_bond_voids`) 평가 표.
//!
//! 실행: `cargo run -p pg_eval --release --example void_eval -- [--seeds 1-8] [--rows] [--only "degraded columnar"]`
//!
//! 합성 접합 쌍(CASE 1, 1536x1024, 4 nm/px)에서 세 가지를 잰다. ROI와 접합선은 답의 것을 준다.
//! - `pore`: 합성 생성기가 넣은 pore(밝은 테를 두른 어두운 구멍)를 답(`Truth::void_mask`)과 견준다.
//!   생성기의 pore는 Cu 안쪽에만 놓여 접합선에 닿지 않으므로 BIF는 바뀌지 않는다.
//! - `없음`: pore와 턱 모서리 틈을 끈 영상. 잘못 잡은 void가 있는지 본다.
//! - `렌즈`: `없음` 영상의 접합선 위에 이 예제가 렌즈 모양 void를 그려 넣은 영상. 생성기에 접합면 void가
//!   없어서 여기서 그린다(검정 수준의 납작한 타원, 가장자리는 1화소쯤 번지고 절반은 아래쪽에 밝은 테).
//!   BIF·GPD를 답 void로 낸 값과 검출 void로 낸 값(둘 다 답 번호 지도 사용)의 차이도 낸다.
//!
//! 화소 지표는 검출기가 본 띠 안에서만 센다. 덩어리 지표의 '맞음'은 답 void 덩어리 가운데 확정 화소가
//! 하나라도 겹친 것, '헛것'은 답 void와 겹치지 않는 확정 덩어리다.

use pg_img::geom::{LineY, Polygon};
use pg_img::{Gray8, Mask};
use pg_measure::{
    BondLine, DEFAULT_MIN_BRIDGE_NM, Scale, bond_metrics_with_voids, min_bridge_width_nm,
};
use pg_pad::{BondVoidDetection, BondVoidParams, OutlineStatus, detect_bond_voids, void_grade};
use pg_synth::{Case, Layout, Look, Preset, SynthImage, SynthSpec, Truth, generate};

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
///
/// 가장자리는 `edge_px`화소에 걸쳐 매끄럽게 바뀐다. `rim_dn`이 0보다 크면 아래쪽 가장자리 바로 밖에 밝은 테를 둔다.
#[allow(clippy::too_many_arguments)]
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

/// 접합선 위에 렌즈 void 여러 개를 그린다. 돌려주는 것: 답 마스크.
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

/// 0이 아닌 화소의 덩어리(8-이웃)에 1부터 번호를 준다. 돌려주는 것: (번호 지도, 덩어리 수).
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

#[derive(Debug, Clone, Copy, Default)]
struct Score {
    tp: usize,
    fp: usize,
    fn_px: usize,
    suspected_px: usize,
    truth_objs: usize,
    hit_objs: usize,
    det_objs: usize,
    false_objs: usize,
    suspected_objs: usize,
    needs_confirm: usize,
    not_found: usize,
    images: usize,
}

impl Score {
    fn add(&mut self, o: &Score) {
        self.tp += o.tp;
        self.fp += o.fp;
        self.fn_px += o.fn_px;
        self.suspected_px += o.suspected_px;
        self.truth_objs += o.truth_objs;
        self.hit_objs += o.hit_objs;
        self.det_objs += o.det_objs;
        self.false_objs += o.false_objs;
        self.suspected_objs += o.suspected_objs;
        self.needs_confirm += o.needs_confirm;
        self.not_found += o.not_found;
        self.images += o.images;
    }
}

fn score(det: &BondVoidDetection, truth: &Mask) -> Score {
    let (w, h) = (det.grades.w, det.grades.h);
    let g = &det.grades.data;
    let mut s = Score {
        images: 1,
        suspected_objs: det.suspected_count,
        needs_confirm: usize::from(det.status == OutlineStatus::NeedsConfirm),
        not_found: usize::from(det.status == OutlineStatus::NotFound),
        ..Score::default()
    };
    let seen: Vec<bool> = g.iter().map(|&v| v != void_grade::UNREVIEWED).collect();
    let t_in: Vec<bool> = (0..g.len())
        .map(|i| seen[i] && truth.data[i] != 0)
        .collect();
    let d_in: Vec<bool> = g.iter().map(|&v| v == void_grade::CONFIRMED).collect();
    for i in 0..g.len() {
        match (t_in[i], d_in[i]) {
            (true, true) => s.tp += 1,
            (false, true) => s.fp += 1,
            (true, false) => s.fn_px += 1,
            _ => {}
        }
        s.suspected_px += usize::from(g[i] == void_grade::SUSPECTED);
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
    s.det_objs = dn;
    s.false_objs = dn - d_hit.iter().filter(|&&v| v).count();
    s
}

fn roi_and_line(t: &Truth) -> Option<(Polygon, LineY)> {
    let l = t.bond_line?;
    Some((Polygon::from_xy(&t.cu_outline), LineY::new(l.y0, l.slope)))
}

/// 답 번호 지도와 void 등급으로 (BIF, GPD)를 낸다.
fn bif_gpd(t: &Truth, grades: &Gray8) -> Option<(f64, Option<f64>)> {
    let l = t.bond_line?;
    let line = BondLine {
        y0: l.y0,
        slope: l.slope,
    };
    let scale = Scale::new(t.px_w_nm, t.px_h_nm).ok()?;
    let min_bridge = min_bridge_width_nm(DEFAULT_MIN_BRIDGE_NM, t.px_w_nm);
    let m = bond_metrics_with_voids(
        &t.labels,
        t.upper_mask.as_ref()?,
        t.lower_mask.as_ref()?,
        None,
        Some(grades),
        &line,
        &scale,
        min_bridge,
    )
    .ok()?;
    Some((m.bif?, m.gpd))
}

fn base_spec(preset: Preset, look: Look, seed: u64) -> SynthSpec {
    SynthSpec::preset_with_look(preset, look, Layout::Bonded, Case::Case1, seed, 1536, 1024)
}

fn without_voids(mut spec: SynthSpec) -> SynthSpec {
    spec.pores.density_per_um2 = 0.0;
    spec.bond.step_void = false;
    spec
}

fn pct(a: usize, b: usize) -> String {
    if b == 0 {
        "-".to_string()
    } else {
        format!("{:.1}", 100.0 * a as f64 / b as f64)
    }
}

fn print_score(name: &str, s: &Score) {
    println!(
        "| {name} | {} | {} | {} | {}/{} | {} | {} | {} | {} | {} |",
        s.images,
        pct(s.tp, s.tp + s.fp),
        pct(s.tp, s.tp + s.fn_px),
        s.hit_objs,
        s.truth_objs,
        s.det_objs,
        s.false_objs,
        s.fp,
        s.suspected_objs,
        format_args!("{} / {}", s.needs_confirm, s.not_found),
    );
}

fn parse_args() -> (Vec<u64>, bool, Option<String>) {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let mut seeds: Vec<u64> = (1..=8).collect();
    let mut rows = false;
    let mut only = None;
    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--rows" => rows = true,
            "--only" => {
                only = args.get(i + 1).cloned();
                i += 1;
            }
            "--seeds" => {
                if let Some(v) = args.get(i + 1) {
                    let (a, b) = v.split_once('-').unwrap_or((v, v));
                    if let (Ok(a), Ok(b)) = (a.parse::<u64>(), b.parse::<u64>()) {
                        seeds = (a..=b.max(a)).collect();
                    }
                    i += 1;
                }
            }
            other => eprintln!("모르는 옵션: {other}"),
        }
        i += 1;
    }
    (seeds, rows, only)
}

fn main() {
    let (seeds, rows, only) = parse_args();
    let params = BondVoidParams::default();
    println!("씨앗 {seeds:?}, 접합 쌍 CASE 1, 1536x1024");
    println!(
        "\n| 조건 | 장수 | 화소 정밀도 % | 화소 재현율 % | 맞음/답 덩어리 | 확정 덩어리 | 헛것 덩어리 | 헛것 화소 | 의심 덩어리 | 확인 필요 / 못 봄 (장) |"
    );
    println!("|---|---|---|---|---|---|---|---|---|---|");

    let looks = [Look::Equiaxed, Look::Nanotwin, Look::Columnar];
    // (평균 |검출 - 답| BIF %p, 평균 (void 무시 - 답) BIF %p, GPD |차|, 장수)
    let mut bif_rows: Vec<(String, f64, f64, f64, usize)> = Vec::new();
    for preset in Preset::all() {
        for look in looks {
            let tag = format!("{} {}", preset.name(), look.name());
            if only.as_ref().is_some_and(|o| &tag != o) {
                continue;
            }
            let (mut pore, mut none, mut lens) =
                (Score::default(), Score::default(), Score::default());
            let (mut d_bif, mut d_ignore, mut d_gpd, mut n_bif) = (0.0, 0.0, 0.0, 0usize);
            for &seed in &seeds {
                // pore: 생성기의 답과 견준다(Clean에는 pore가 없다).
                let spec = base_spec(preset, look, seed);
                if spec.pores.density_per_um2 > 0.0
                    && let Ok(s) = generate(&spec)
                    && let Some((roi, line)) = roi_and_line(&s.truth)
                {
                    let det = detect_bond_voids(&s.gray8, &roi, &line, &params);
                    let sc = score(&det, &s.truth.void_mask);
                    if rows {
                        print_score(&format!("  pore {tag} s{seed}"), &sc);
                    }
                    pore.add(&sc);
                }
                // 없음 / 렌즈.
                let Ok(mut s) = generate(&without_voids(base_spec(preset, look, seed))) else {
                    eprintln!("합성 실패: {tag} s{seed}");
                    continue;
                };
                let Some((roi, line)) = roi_and_line(&s.truth) else {
                    continue;
                };
                let det = detect_bond_voids(&s.gray8, &roi, &line, &params);
                let empty = Mask::filled(s.gray8.w, s.gray8.h, 0);
                let sc = score(&det, &empty);
                if rows {
                    print_score(&format!("  없음 {tag} s{seed}"), &sc);
                }
                none.add(&sc);

                let truth = add_lens_voids(&mut s, seed, 4);
                let det = detect_bond_voids(&s.gray8, &roi, &line, &params);
                let sc = score(&det, &truth);
                if rows {
                    print_score(&format!("  렌즈 {tag} s{seed}"), &sc);
                }
                lens.add(&sc);

                // BIF: 같은 '본 곳'에 답 void를 넣은 등급, 검출 등급, void를 무시한 등급.
                let mut g_truth = det.grades.clone();
                let mut g_ignore = det.grades.clone();
                for i in 0..g_truth.data.len() {
                    if g_truth.data[i] != void_grade::UNREVIEWED {
                        g_truth.data[i] = void_grade::NONE;
                        g_ignore.data[i] = void_grade::NONE;
                    }
                    if truth.data[i] != 0 {
                        g_truth.data[i] = void_grade::CONFIRMED;
                    }
                }
                if let (Some(bt), Some(bd), Some(bi)) = (
                    bif_gpd(&s.truth, &g_truth),
                    bif_gpd(&s.truth, &det.grades),
                    bif_gpd(&s.truth, &g_ignore),
                ) {
                    d_bif += 100.0 * (bd.0 - bt.0).abs();
                    d_ignore += 100.0 * (bi.0 - bt.0);
                    if let (Some(a), Some(b)) = (bd.1, bt.1) {
                        d_gpd += (a - b).abs();
                    }
                    n_bif += 1;
                    if rows {
                        println!(
                            "    BIF 답 {:.2} / 검출 {:.2} / void 무시 {:.2} %",
                            100.0 * bt.0,
                            100.0 * bd.0,
                            100.0 * bi.0
                        );
                    }
                }
            }
            if pore.images > 0 {
                print_score(&format!("pore {tag}"), &pore);
            }
            print_score(&format!("없음 {tag}"), &none);
            print_score(&format!("렌즈 {tag}"), &lens);
            if n_bif > 0 {
                let n = n_bif as f64;
                bif_rows.push((tag, d_bif / n, d_ignore / n, d_gpd / n, n_bif));
            }
        }
    }

    println!("\n[렌즈 void] BIF·GPD: 답 void로 낸 값과의 차이(답 번호 지도 사용)");
    println!(
        "| 조건 | 장수 | 평균 |검출 - 답| BIF %p | 평균 (void 무시 - 답) BIF %p | 평균 |검출 - 답| GPD |"
    );
    println!("|---|---|---|---|---|");
    for (tag, a, b, c, n) in &bif_rows {
        println!("| {tag} | {n} | {a:.2} | {b:.2} | {c:.4} |");
    }
}
