//! 고정된 예시 보고서 자료(합성). 시험, `examples/make_sample.rs`, `tools/check_report.py`가 쓴다.
//!
//! - [`example`]: CASE 1 접합 pad의 분석 1(조건 A, B, C)과 분석 2(조건 J1, J2), CASE 2 FIB 구조물의 분석 1
//!   (조건 S1, S2). 사용자가 뺀 이미지, 구조물이 여러 개라 뺀 이미지, 이온빔 영상이 아니라 뺀 이미지, ROI 수동 수정,
//!   접합선 확인·수동 지정·후보, void 수(찾지 않은 이미지 포함), 미산출 값, CASE 사용자 지정, 장비 보정 여부 미확인,
//!   픽셀 크기 수동 입력, 16비트 변환, 여러 쪽 TIFF가 모두 든다. 기준 조건은 주지 않는다(묶음마다 첫 조건).
//! - [`minimal`]: 조건 1개·이미지 1장.
//! - [`large`]: 큰 그림이 든 단독 pad 이미지 n장(크기·시간 시험용).
//!
//! 모든 값은 시드를 고정한 난수로 만들므로 늘 같다. 회사 이미지는 쓰지 않는다.

use pg_base::rng::Xoshiro256StarStar;
use pg_compare::{BondLineSource, Case, DieResult, Position};
use pg_pipeline::{SettingValue, Settings};

use crate::model::*;

/// 예시 자료의 그림 크기와 장수.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SampleOptions {
    /// 그림 가로(화소). 0이면 그림을 넣지 않는다.
    pub figure_w: u32,
    /// 그림 세로(화소).
    pub figure_h: u32,
    /// 부위마다 grain 기록 수.
    pub grains_per_part: usize,
    /// 그림 잡음의 진폭(DN, ±).
    pub noise_amp: u32,
}

impl Default for SampleOptions {
    fn default() -> Self {
        SampleOptions {
            figure_w: 320,
            figure_h: 240,
            grains_per_part: 40,
            noise_amp: 6,
        }
    }
}

fn mix(mut z: u64) -> u64 {
    z = z.wrapping_add(0x9E37_79B9_7F4A_7C15);
    z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    z ^ (z >> 31)
}

/// 합성 grain 지도 그림과 pad 윤곽(사각형)을 만든다. 같은 시드면 같은 그림이다.
pub fn synth_figure(
    seed: u64,
    w: u32,
    h: u32,
    pair: bool,
    noise_amp: u32,
) -> (Figure, Vec<[f64; 2]>) {
    let amp = u64::from(noise_amp.min(100));
    let (wu, hu) = (w.max(8) as usize, h.max(8) as usize);
    let cell = (wu.min(hu) / 10).max(6);
    let gx = wu / cell + 2;
    let gy = hu / cell + 2;
    let mut seeds: Vec<(f64, f64, u8)> = Vec::with_capacity(gx * gy);
    for cy in 0..gy {
        for cx in 0..gx {
            let r = mix(seed ^ ((cy * gx + cx) as u64).wrapping_mul(0x1000_0000_01B3));
            let jx = (r & 0xFFFF) as f64 / 65536.0;
            let jy = ((r >> 16) & 0xFFFF) as f64 / 65536.0;
            let v = 60 + ((r >> 32) % 150) as u8;
            seeds.push((
                ((cx as f64) + jx) * cell as f64,
                ((cy as f64) + jy) * cell as f64,
                v,
            ));
        }
    }
    let (x0, x1) = (wu * 12 / 100, wu * 88 / 100);
    let (y0, y1) = (hu * 12 / 100, hu * 88 / 100);
    let bond_y = (y0 + y1) / 2;
    let mut labels = vec![0u32; wu * hu];
    let mut gray = vec![0u8; wu * hu];
    for y in 0..hu {
        let cy = y / cell;
        for x in 0..wu {
            let i = y * wu + x;
            let noise =
                (mix(seed ^ (i as u64).wrapping_mul(31)) % (2 * amp + 1)) as i32 - amp as i32;
            let inside = x >= x0 && x < x1 && y >= y0 && y < y1;
            if !inside {
                gray[i] = (28 + noise).clamp(0, 255) as u8;
                continue;
            }
            let cx = x / cell;
            let mut best = (f64::INFINITY, 0usize);
            for dy in 0..3usize {
                for dx in 0..3usize {
                    let (sx, sy) = (cx + dx, cy + dy);
                    if sx == 0 || sy == 0 {
                        continue;
                    }
                    let k = (sy - 1) * gx + (sx - 1);
                    if let Some(&(px, py, _)) = seeds.get(k) {
                        let d = (px - x as f64).powi(2) + (py - y as f64).powi(2);
                        if d < best.0 {
                            best = (d, k);
                        }
                    }
                }
            }
            labels[i] = best.1 as u32 + 1;
            let v = i32::from(seeds.get(best.1).map_or(128, |s| s.2));
            gray[i] = (v + noise).clamp(0, 255) as u8;
            if pair && y == bond_y {
                gray[i] = 20;
            }
        }
    }
    let mut boundary = vec![0u8; wu * hu];
    for y in 0..hu {
        for x in 0..wu {
            let i = y * wu + x;
            let l = labels[i];
            if l == 0 {
                continue;
            }
            let right = if x + 1 < wu { labels[i + 1] } else { l };
            let down = if y + 1 < hu { labels[i + wu] } else { l };
            if (right != l && right != 0) || (down != l && down != 0) {
                boundary[i] = 1;
            }
        }
    }
    let outline = vec![
        [x0 as f64, y0 as f64],
        [x1 as f64, y0 as f64],
        [x1 as f64, y1 as f64],
        [x0 as f64, y1 as f64],
    ];
    (
        Figure {
            width: wu as u32,
            height: hu as u32,
            gray,
            boundary,
        },
        outline,
    )
}

struct Gen {
    rng: Xoshiro256StarStar,
    opt: SampleOptions,
}

impl Gen {
    fn noise(&mut self, sd: f64) -> f64 {
        self.rng.normal() * sd
    }

    fn part(&mut self, position: Position, base: f64, px: f64) -> PartRecord {
        let h = base * (1.0 + self.noise(0.04));
        let v = base * (0.92 + self.noise(0.04));
        let mut p = PartRecord::new(position);
        p.horizontal_nm = Some(h);
        p.vertical_nm = Some(v);
        p.combined_nm = Some((h + v) / 2.0);
        p.h_length_nm = 64.0 * 1800.0 * (1.0 + self.noise(0.01));
        p.v_length_nm = 64.0 * 1100.0 * (1.0 + self.noise(0.01));
        p.h_intercepts = (p.h_length_nm / h * 2.0).round() / 2.0;
        p.v_intercepts = (p.v_length_nm / v * 2.0).round() / 2.0;
        let n = self.opt.grains_per_part;
        let mut sum = 0.0;
        let mut uncut = 0u64;
        for k in 0..n {
            let ecd = (base * 1.45 * (1.0 + self.noise(0.25))).max(px * 4.0);
            let cut = k % 7 == 0;
            if !cut {
                sum += ecd;
                uncut += 1;
            }
            p.grains.push(GrainRecord {
                label: k as u32 + 1,
                area_nm2: std::f64::consts::PI * ecd * ecd / 4.0,
                ecd_nm: ecd,
                cut,
            });
        }
        p.grain_count = uncut;
        p.mean_ecd_nm = (uncut > 0).then(|| sum / uncut as f64);
        let mut area = 0.0;
        let mut moment = 0.0;
        for g in p.grains.iter().filter(|g| !g.cut) {
            area += g.area_nm2;
            moment += g.area_nm2 * g.ecd_nm;
        }
        p.area_weighted_ecd_nm = (area > 0.0).then(|| moment / area);
        for line in 0..4u32 {
            for (dir, len) in [(Direction::Horizontal, h), (Direction::Vertical, v)] {
                for j in 0..5 {
                    p.intercepts.push(InterceptRecord {
                        direction: dir,
                        line,
                        length_nm: (len * (1.0 + self.noise(0.3))).max(px),
                        weight: if j == 4 { 0.5 } else { 1.0 },
                    });
                }
            }
        }
        p
    }

    #[allow(clippy::too_many_arguments)]
    fn image(
        &mut self,
        id: &str,
        condition: &str,
        case: Case,
        pair: bool,
        base: f64,
        seed: u64,
        minute: u32,
    ) -> ImageRecord {
        let mut im = ImageRecord::new(id, format!("{id}.tif"), condition);
        im.folder = format!("lot7/{condition}");
        im.case = Some(case);
        im.pixel_w_nm = 2.5;
        im.vertical_scale = if case == Case::Two {
            1.0 / 52f64.to_radians().sin()
        } else {
            1.0
        };
        im.pixel_h_nm = 2.5 * im.vertical_scale;
        im.view_angle_deg = Some(if case == Case::Two { 52.0 } else { 90.0 });
        im.view_angle_source = if case == Case::Two { "공통" } else { "정면" }.into();
        im.vertical_target = Some(im.vertical_scale);
        im.vertical_device = Some(1.0);
        im.capture = CaptureInfo {
            acquired_at: Some(format!("2026-11-20 09:{:02}:00", minute % 60)),
            instrument: Some("Helios 5 (합성)".into()),
            beam: Some("이온빔".into()),
            voltage_v: Some(30_000.0),
            current_a: Some(7.7e-11),
            stage_tilt_deg: Some(if case == Case::One { 52.0 } else { 0.0 }),
            stage_tilt_raw: None,
            scan_rotation_deg: Some(0.0),
        };
        im.source = SourceInfo {
            format: "TIFF".into(),
            width: 3072,
            height: 2188,
            bits: 8,
            converted_window: None,
            pages: 1,
            databar_px: 140,
            duplicate_of: None,
        };
        im.analysis_width = 3072;
        im.analysis_height = 2048;
        im.pad_kind = if pair { PadKind::Pair } else { PadKind::Single };
        im.analysis = if pair {
            AnalysisKind::Joint
        } else {
            AnalysisKind::Grain
        };
        im.region_source = RegionSource::CuRoiAuto;
        im.review_note = if pair {
            "ROI 확인: 맞음으로 확인 · 접합선 확인: 맞음으로 확인".into()
        } else {
            "ROI 확인: 맞음으로 확인".into()
        };
        let px = im.pixel_w_nm;
        if pair {
            let up = self.part(Position::Upper, base, px);
            let lo = self.part(Position::Lower, base * 0.95, px);
            let ue: f64 = up.grains.iter().filter(|g| !g.cut).map(|g| g.ecd_nm).sum();
            let le: f64 = lo.grains.iter().filter(|g| !g.cut).map(|g| g.ecd_nm).sum();
            let overlap = 4500.0 * (1.0 + self.noise(0.02));
            let frac = (0.3 + self.noise(0.06)).clamp(0.05, 0.9);
            // void: 확정 seed % 4개(폭 60, 70, 80 nm)와, 셋에 하나꼴로 의심 하나.
            let mut voids: Vec<VoidRecord> = (0..seed % 4)
                .map(|k| {
                    let w = 60.0 + 10.0 * k as f64;
                    VoidRecord {
                        grade: VoidKind::Confirmed,
                        x_center_nm: 500.0 + 1200.0 * k as f64,
                        width_nm: w,
                        thickness_nm: 25.0,
                        area_nm2: w * 25.0 * 0.8,
                        interface: Some(true),
                    }
                })
                .collect();
            if seed.is_multiple_of(3) {
                voids.push(VoidRecord {
                    grade: VoidKind::Suspected,
                    x_center_nm: 4000.0,
                    width_nm: 120.0,
                    thickness_nm: 60.0,
                    area_nm2: 120.0 * 60.0 * 0.8,
                    interface: Some(true),
                });
            }
            im.bond = Some(BondRecord {
                bridge_length_nm: overlap * frac,
                overlap_length_nm: overlap,
                depth_sum_nm: 6.0 * base * 0.4 * (1.0 + self.noise(0.1)).abs(),
                depth_count: 6,
                upper_ecd_sum_nm: ue,
                upper_ecd_count: up.grain_count,
                lower_ecd_sum_nm: le,
                lower_ecd_count: lo.grain_count,
                min_bridge_nm: 40.0,
                void_count: Some(seed % 4),
                pore_count: Some(seed % 2),
                void_coverage: Some(if seed.is_multiple_of(5) { 0.9 } else { 1.0 }),
                void_length_nm: Some(
                    voids
                        .iter()
                        .filter(|v| v.grade == VoidKind::Confirmed)
                        .map(|v| v.width_nm)
                        .sum(),
                ),
                void_length_with_suspected_nm: Some(voids.iter().map(|v| v.width_nm).sum()),
                voids,
            });
            im.bond_line = Some(BondLineSource::Auto);
            im.bond_line_auto = Some([[368.0, 1024.0], [2703.0, 1026.0]]);
            im.bond_line_used = im.bond_line_auto;
            im.parts = vec![up, lo];
        } else {
            im.parts = vec![self.part(Position::Single, base, px)];
        }
        if self.opt.figure_w > 0 {
            let (fig, outline) = synth_figure(
                seed,
                self.opt.figure_w,
                self.opt.figure_h,
                pair,
                self.opt.noise_amp,
            );
            let sx = f64::from(im.analysis_width) / f64::from(fig.width);
            let sy = f64::from(im.analysis_height) / f64::from(fig.height);
            im.outline_auto = outline.iter().map(|p| [p[0] * sx, p[1] * sy]).collect();
            if pair {
                let y = 0.5 * f64::from(im.analysis_height);
                im.bond_line_auto =
                    Some([[im.outline_auto[0][0], y], [im.outline_auto[1][0], y + 2.0]]);
                im.bond_line_used = im.bond_line_auto;
            }
            im.figure = Some(fig);
        } else {
            im.outline_auto = vec![
                [368.0, 246.0],
                [2703.0, 246.0],
                [2703.0, 1802.0],
                [368.0, 1802.0],
            ];
        }
        im
    }
}

/// 예시 자료(그림 320×240).
pub fn example() -> ReportInput {
    example_with(&SampleOptions::default())
}

/// 예시 자료(그림 크기와 grain 수를 고른다).
pub fn example_with(opt: &SampleOptions) -> ReportInput {
    let mut g = Gen {
        rng: Xoshiro256StarStar::new(20_261_127),
        opt: *opt,
    };
    let mut images = Vec::new();
    let mut minute = 0;
    let mut seed = 100u64;
    let mut next = |g: &mut Gen, id: &str, cond: &str, case: Case, pair: bool, base: f64| {
        minute += 3;
        seed += 1;
        g.image(id, cond, case, pair, base, seed, minute)
    };
    // CASE 1 접합 pad · 분석 1 결정 size.
    for (cond, base, n) in [("A", 420.0, 4), ("B", 470.0, 4), ("C", 520.0, 3)] {
        for i in 0..n {
            images.push(next(
                &mut g,
                &format!("c1s_{cond}{}", i + 1),
                cond,
                Case::One,
                false,
                base,
            ));
        }
    }
    // CASE 1 접합 pad · 분석 2 joint void + 결정 size.
    for (cond, base, n) in [("J1", 430.0, 3), ("J2", 480.0, 3)] {
        for i in 0..n {
            images.push(next(
                &mut g,
                &format!("c1p_{cond}_{}", i + 1),
                cond,
                Case::One,
                true,
                base,
            ));
        }
    }
    // CASE 2 FIB 구조물 · 분석 1 결정 size.
    for (cond, base, n) in [("S1", 380.0, 3), ("S2", 400.0, 2)] {
        for i in 0..n {
            images.push(next(
                &mut g,
                &format!("c2s_{cond}_{}", i + 1),
                cond,
                Case::Two,
                false,
                base,
            ));
        }
    }
    // 특이한 경우들.
    for im in images.iter_mut() {
        match im.id.as_str() {
            "c1s_C1" => {
                im.region_source = RegionSource::CuRoiEdited;
                im.pad_edited = true;
                im.review_note = "ROI 확인: 맞음으로 확인 · ROI 수동 수정".into();
                im.outline_used = im
                    .outline_auto
                    .iter()
                    .map(|p| [p[0] + 12.0, p[1] - 6.0])
                    .collect();
            }
            "c1s_C3" | "c1s_B4" => {
                im.exclusion = Some(Exclusion {
                    kind: ExclusionKind::User,
                    reason_code: "by_user".into(),
                    reason: "사용자가 뺌".into(),
                    note: if im.id == "c1s_C3" {
                        "아래쪽이 흐림".into()
                    } else {
                        String::new()
                    },
                    at: "2026-11-27 13:40".into(),
                });
            }
            "c1p_J2_2" => {
                im.bond_line = Some(BondLineSource::Manual);
                im.review_note = "ROI 확인: 맞음으로 확인 · 접합선 수동 지정".into();
                if let Some(l) = im.bond_line_auto {
                    im.bond_line_used =
                        Some([[l[0][0], l[0][1] + 20.0], [l[1][0], l[1][1] + 14.0]]);
                }
            }
            "c1p_J1_3" => {
                im.bond_line = Some(BondLineSource::Confirmed);
                im.review_note = "ROI 확인: 맞음으로 확인 · 접합선 확인: 확인 안 함".into();
            }
            "c1p_J2_3" => {
                if let Some(b) = &mut im.bond {
                    b.void_count = None;
                    b.pore_count = None;
                    b.void_coverage = None;
                    b.void_length_nm = None;
                    b.void_length_with_suspected_nm = None;
                    b.voids.clear();
                }
            }
            "c1s_A2" => {
                im.source.bits = 16;
                im.source.converted_window = Some((0.1, 99.9));
                im.source.pages = 2;
            }
            "c1s_A4" => {
                im.pixel_w_nm = 2.7;
                im.pixel_h_nm = 2.7;
            }
            "c2s_S1_1" => {
                im.case_source = CaseSource::User;
                im.tilt_correction = TiltCorrection::Unknown;
                im.pixel_source = PixelSource::User {
                    note: "스케일 바를 보고 계산".into(),
                };
                im.capture = CaptureInfo::default();
            }
            "c2s_S2_2" => {
                if let Some(p) = im.parts.first_mut() {
                    p.combined_nm = None;
                    p.vertical_nm = None;
                }
                im.source.duplicate_of = Some("lot7/S2/c2s_S2_1.tif".into());
            }
            _ => {}
        }
    }
    // 이온빔 영상이 아니라 뺀 이미지(전자빔).
    let mut eb = ImageRecord::new("eb_1", "eb_1.tif", "C");
    eb.folder = "lot7/C".into();
    eb.capture = CaptureInfo {
        acquired_at: Some("2026-11-20 10:30:00".into()),
        instrument: Some("Helios 5 (합성)".into()),
        beam: Some("전자빔".into()),
        voltage_v: Some(5000.0),
        current_a: Some(1.0e-10),
        stage_tilt_deg: Some(52.0),
        stage_tilt_raw: None,
        scan_rotation_deg: None,
    };
    eb.source = SourceInfo {
        format: "TIFF".into(),
        width: 3072,
        height: 2188,
        bits: 8,
        converted_window: None,
        pages: 1,
        databar_px: 0,
        duplicate_of: None,
    };
    eb.exclusion = Some(Exclusion {
        kind: ExclusionKind::Unsupported,
        reason_code: "device_mismatch".into(),
        reason: "이온빔 영상이 아니라 제외".into(),
        note: "전자빔 이미지".into(),
        at: "2026-11-27 10:02".into(),
    });
    images.push(eb);
    // 구조물이 여러 개라 뺀 이미지.
    let mut multi = ImageRecord::new("multi_1", "multi_1.tif", "S1");
    multi.folder = "lot7/S1".into();
    multi.case = Some(Case::Two);
    multi.source = SourceInfo {
        format: "TIFF".into(),
        width: 3072,
        height: 2188,
        bits: 8,
        pages: 1,
        databar_px: 140,
        ..SourceInfo::default()
    };
    multi.exclusion = Some(Exclusion {
        kind: ExclusionKind::Unsupported,
        reason_code: "multiple_structures".into(),
        reason: "구조물이 여러 개라 제외".into(),
        note: String::new(),
        at: "2026-11-27 10:05".into(),
    });
    images.push(multi);
    // 올린 순서를 섞는다(보고서 순서가 올린 순서와 상관없는지 보려는 것).
    let mut order_rng = Xoshiro256StarStar::new(7);
    order_rng.shuffle(&mut images);

    let mut c1 = Settings::default();
    let _ = c1.set("edge_sensitivity", SettingValue::Num(60.0));
    let case_settings = vec![
        CaseSettings {
            case: Case::One,
            settings: c1,
            version_label: "기본 설정".into(),
        },
        CaseSettings {
            case: Case::Two,
            settings: Settings::default(),
            version_label: "기본 설정".into(),
        },
    ];

    ReportInput {
        header: ReportHeader {
            title: "조건 A · 조건 B · 조건 C grain size 비교".into(),
            author: String::new(),
            memo: String::new(),
            created_at: "2026-11-27 14:05".into(),
            program_version: "cu-pad-grain 0.3.0".into(),
        },
        confirmed_at: "2026-11-27 14:05".into(),
        compare: CompareSetup {
            condition_order: ["A", "B", "C", "J1", "J2", "S1", "S2"]
                .iter()
                .map(|s| s.to_string())
                .collect(),
            reference: None,
            group_references: Vec::new(),
            bond_references: Vec::new(),
            pixel_tolerance: 0.05,
        },
        case_settings,
        images,
    }
}

/// 조건 1개·이미지 1장(분석 1).
pub fn minimal() -> ReportInput {
    let mut g = Gen {
        rng: Xoshiro256StarStar::new(1),
        opt: SampleOptions::default(),
    };
    let im = g.image("one", "기준", Case::One, false, 400.0, 5, 1);
    ReportInput {
        header: ReportHeader {
            title: String::new(),
            author: String::new(),
            memo: String::new(),
            created_at: "2026-11-27 15:00".into(),
            program_version: "cu-pad-grain 0.3.0".into(),
        },
        confirmed_at: "2026-11-27 15:00".into(),
        compare: CompareSetup::default(),
        case_settings: vec![CaseSettings {
            case: Case::One,
            settings: Settings::default(),
            version_label: "기본 설정".into(),
        }],
        images: vec![im],
    }
}

/// 큰 그림(`w`×`h`)이 든 분석 1 이미지 `n`장(조건 2개, CASE 1).
pub fn large(n: usize, w: u32, h: u32) -> ReportInput {
    let mut input = minimal();
    let mut g = Gen {
        rng: Xoshiro256StarStar::new(2),
        opt: SampleOptions {
            figure_w: w,
            figure_h: h,
            grains_per_part: 1500,
            noise_amp: 28,
        },
    };
    input.images = (0..n)
        .map(|i| {
            let cond = if i % 2 == 0 { "A" } else { "B" };
            let base = if i % 2 == 0 { 420.0 } else { 460.0 };
            g.image(
                &format!("big{i:02}"),
                cond,
                Case::One,
                false,
                base,
                1000 + i as u64,
                i as u32,
            )
        })
        .collect();
    input
}

/// 예시 자료에서 쓰는 pg_compare 입력(시험에서 HTML·Excel 값과 직접 견줄 때 쓴다).
pub fn compare_inputs(input: &ReportInput) -> (Vec<DieResult>, Vec<pg_compare::PairResult>) {
    let list: Vec<&ImageRecord> = input.images.iter().collect();
    crate::prepare::compare_inputs(&list)
}
