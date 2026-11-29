//! 실제 그림 한 장에 분석 흐름을 돌려 단계별 중간 결과를 그림 파일로 쓴다(논문 Kumar 외 2026 "Grain IQ" 그림처럼
//! 단계를 한 장에 늘어놓아 보기 위한 개발용 도구. 실행 파일에는 들어가지 않는다).
//!
//! 프로그램의 실제 코드와 기본 설정(`Settings::default()`)으로 돌린다.
//! - S1~S4(커튼 줄무늬 줄이기, NLM, CLAHE, Canny)는 `pg_pipeline::analyze`와 같은 순서·같은 값(잡음·대비 맞춤 포함)으로
//!   공개 함수를 불러 다시 만든다.
//! - 영역 나누기 안쪽(경계 반전 -> 거리 변환 -> 씨앗 -> watershed -> 닫힌 조각 -> 경계 화소 채우기)은
//!   `pg_segment::segment_grains`와 같은 순서·같은 설정값으로 공개 함수(`erode`, `dilate`, `edt`, `find_seeds`,
//!   `watershed`, `fill_unlabeled_by_intensity`, `label_components`)를 불러 다시 만든다.
//! - 정리 단계(약한 경계 합치기·작은 조각 정리·쌍정 띠)는 공개 함수가 없어 다시 만들지 않고 `segment_grains` 결과를 쓴다.
//!
//! 다시 만든 것이 실제와 같은지 세 가지로 확인해 `summary.txt`에 적는다.
//! 1. 다시 만든 S1~S4로 `segment_grains`를 부른 결과 = `analyze`가 낸 번호 지도
//! 2. 다시 만든 정리 전 지도(래스터 순 번호) = 정리를 끈 `segment_grains`(`merge_weak = false`, `min_area_px = 0`,
//!    `min_area_rel = 0`)의 번호 지도
//! 3. 정리 전 영역 하나하나가 최종 grain 하나에만 들어가는지(최종 지도가 정리 전 지도를 합친 것인지)
//!
//! 실행: `cargo run -p pg_eval --release --example grain_steps -- <입력.pgm> <출력 폴더> <nm/px, 모르면 0> [영역]`
//! - 영역: 생략하면 그림 전체, `auto`면 `pg_pad::detect_cu_roi`, 그 밖에는 영역 마스크 PGM 경로(0이 아니면 안).

use pg_edge::{canny, clahe};
use pg_eval::grain_eval::{parse_pgm, ppm_bytes};
use pg_filter::{nl_means, reduce_vertical_stripes};
use pg_img::{Gray8, GrayF32, Image, Labels, Mask};
use pg_pad::{CuRoiParams, detect_cu_roi};
use pg_pipeline::{
    AnalysisInput, CachePolicy, PadPart, Regions, RunOptions, Settings, StageCache, analyze,
    contrast_factor, estimate_contrast, estimate_noise, stretch_about, threshold_unit,
};
use pg_segment::{
    Connectivity, SegmentParams, dilate, edt, erode, fill_unlabeled_by_intensity, find_seeds,
    label_components, segment_grains, watershed,
};
use std::fmt::Write as _;
use std::path::{Path, PathBuf};

/// 8비트 회색 영상을 PGM(P5) 바이트로.
fn pgm_bytes(img: &Gray8) -> Vec<u8> {
    let mut out = format!("P5\n{} {}\n255\n", img.w, img.h).into_bytes();
    out.extend_from_slice(&img.data);
    out
}

fn write_file(dir: &Path, name: &str, bytes: &[u8]) -> Result<(), String> {
    let p: PathBuf = dir.join(name);
    std::fs::write(&p, bytes).map_err(|e| format!("{}: {e}", p.display()))
}

fn write_gray(dir: &Path, name: &str, img: &Gray8) -> Result<(), String> {
    write_file(dir, name, &pgm_bytes(img))
}

fn write_rgb(dir: &Path, name: &str, w: usize, h: usize, rgb: &[u8]) -> Result<(), String> {
    write_file(dir, name, &ppm_bytes(w, h, rgb))
}

/// 마스크를 흰색(1)/검정(0) 영상으로.
fn mask_gray(m: &Mask) -> Gray8 {
    Image {
        w: m.w,
        h: m.h,
        data: m
            .data
            .iter()
            .map(|&v| if v != 0 { 255 } else { 0 })
            .collect(),
    }
}

/// 번호마다 정해진 색(같은 번호면 언제나 같은 색).
fn label_color(l: u32) -> [u8; 3] {
    // 정수 섞기로 번호를 흩뜨린 뒤 밝은 색 범위(60~255)로 줄인다.
    let mut x = l.wrapping_mul(0x9E37_79B9) ^ 0x5bd1_e995;
    x ^= x >> 15;
    x = x.wrapping_mul(0x2c1b_3c6d);
    x ^= x >> 12;
    let c = |s: u32| 60 + ((x >> s) & 0xff) as u16 * 195 / 255;
    [c(0) as u8, c(8) as u8, c(16) as u8]
}

/// 번호 지도를 색 그림으로. 번호 0인 화소는 영역 안이면 `zero_in`, 밖이면 원본을 어둡게.
fn labels_rgb(labels: &Labels, region: &Mask, base: &Gray8, zero_in: [u8; 3]) -> Vec<u8> {
    let mut out = Vec::with_capacity(labels.data.len() * 3);
    for i in 0..labels.data.len() {
        let l = labels.data[i];
        let px = if l != 0 {
            label_color(l)
        } else if region.data[i] != 0 {
            zero_in
        } else {
            let g = base.data[i] / 3;
            [g, g, g]
        };
        out.extend_from_slice(&px);
    }
    out
}

/// 번호가 다른 4이웃이 있는 화소(경계). 영역 밖(0)과의 경계는 넣지 않는다.
fn boundary_of(labels: &Labels) -> Mask {
    let (w, h) = (labels.w, labels.h);
    let mut data = vec![0u8; w * h];
    for y in 0..h {
        for x in 0..w {
            let i = y * w + x;
            let l = labels.data[i];
            if l == 0 {
                continue;
            }
            let diff = |j: usize| {
                let m = labels.data[j];
                m != 0 && m != l
            };
            if (x + 1 < w && diff(i + 1)) || (y + 1 < h && diff(i + w)) {
                data[i] = 1;
            }
            if (x > 0 && diff(i - 1)) || (y > 0 && diff(i - w)) {
                data[i] = 1;
            }
        }
    }
    Image { w, h, data }
}

/// 래스터 순서로 처음 나오는 번호부터 1, 2, …로 다시 매긴다.
fn relabel_raster(labels: &Labels) -> (Labels, u32) {
    let max = labels.data.iter().copied().max().unwrap_or(0) as usize;
    let mut map = vec![0u32; max + 1];
    let mut next = 0u32;
    let data = labels
        .data
        .iter()
        .map(|&l| {
            if l == 0 {
                return 0;
            }
            let slot = &mut map[l as usize];
            if *slot == 0 {
                next += 1;
                *slot = next;
            }
            *slot
        })
        .collect();
    (
        Image {
            w: labels.w,
            h: labels.h,
            data,
        },
        next,
    )
}

/// `pg_segment` 3-1단계(닫힌 얇은 조각 살리기)를 그대로 옮긴 것. 그 함수는 공개되어 있지 않다.
fn label_enclosed_pieces(
    basins: &mut Labels,
    edge_in: &Mask,
    interior: &Mask,
    region: &Mask,
    first: u32,
) -> Result<u32, String> {
    let (w, h) = (basins.w, basins.h);
    let mut covered: Vec<u8> = region
        .data
        .iter()
        .zip(&edge_in.data)
        .zip(&interior.data)
        .map(|((&r, &e), &g)| u8::from(r != 0 && e == 0 && g == 0))
        .collect();
    let mut stack: Vec<usize> = Vec::new();
    for y in 0..h {
        for x in 0..w {
            let i = y * w + x;
            if covered[i] == 0 {
                continue;
            }
            let inside = |j: usize| interior.data[j] != 0;
            let touches = (x > 0 && inside(i - 1))
                || (x + 1 < w && inside(i + 1))
                || (y > 0 && inside(i - w))
                || (y + 1 < h && inside(i + w));
            if !touches {
                continue;
            }
            covered[i] = 0;
            stack.push(i);
            while let Some(p) = stack.pop() {
                let px = p % w;
                let mut visit = |q: usize| {
                    if covered[q] != 0 {
                        covered[q] = 0;
                        stack.push(q);
                    }
                };
                if p >= w {
                    visit(p - w);
                }
                if px > 0 {
                    visit(p - 1);
                }
                if px + 1 < w {
                    visit(p + 1);
                }
                if p + w < w * h {
                    visit(p + w);
                }
            }
        }
    }
    if !covered.contains(&1) {
        return Ok(0);
    }
    let left: Mask = Image {
        w,
        h,
        data: covered,
    };
    let (pieces, count) =
        label_components(&left, Connectivity::Four).map_err(|e| format!("성분: {e}"))?;
    for (b, &p) in basins.data.iter_mut().zip(&pieces.data) {
        if p != 0 {
            *b = first + p;
        }
    }
    Ok(count)
}

/// 거리 지도를 밝기로(영역 안 최댓값이 255).
fn dist_gray(dist: &GrayF32, mask: &Mask) -> Gray8 {
    let max = dist
        .data
        .iter()
        .zip(&mask.data)
        .filter(|&(&d, &m)| m != 0 && d.is_finite())
        .map(|(&d, _)| d)
        .fold(0.0f32, f32::max);
    let s = if max > 0.0 { 255.0 / max } else { 0.0 };
    Image {
        w: dist.w,
        h: dist.h,
        data: dist
            .data
            .iter()
            .zip(&mask.data)
            .map(|(&d, &m)| {
                if m == 0 || !d.is_finite() {
                    0
                } else {
                    (d * s).round().clamp(0.0, 255.0) as u8
                }
            })
            .collect(),
    }
}

/// 영역 마스크를 정한다.
fn region_mask(spec: Option<&str>, image: &Gray8, log: &mut String) -> Result<Mask, String> {
    match spec {
        None => Ok(Mask::filled(image.w, image.h, 1)),
        Some("auto") => {
            let det = detect_cu_roi(image, &CuRoiParams::default());
            let _ = writeln!(
                log,
                "roi=auto status={:?} coverage={:.3} structures={} reasons={}",
                det.status,
                det.coverage,
                det.structure_count,
                det.reasons.join(" / ")
            );
            det.outline
                .rasterize(image.w, image.h)
                .map_err(|e| format!("ROI 칠하기: {e:?}"))
        }
        Some(path) => {
            let bytes = std::fs::read(path).map_err(|e| format!("{path}: {e}"))?;
            let m = parse_pgm(&bytes)?;
            if m.w != image.w || m.h != image.h {
                return Err("영역 마스크 크기가 입력과 다르다".to_string());
            }
            Ok(Image {
                w: m.w,
                h: m.h,
                data: m.data.iter().map(|&v| u8::from(v != 0)).collect(),
            })
        }
    }
}

fn run(args: &[String]) -> Result<(), String> {
    if args.len() < 3 {
        return Err(
            "쓰는 법: grain_steps <입력.pgm> <출력 폴더> <nm/px, 모르면 0> [auto|영역.pgm]"
                .to_string(),
        );
    }
    let bytes = std::fs::read(&args[0]).map_err(|e| format!("{}: {e}", args[0]))?;
    let image = parse_pgm(&bytes)?;
    let out = PathBuf::from(&args[1]);
    std::fs::create_dir_all(&out).map_err(|e| format!("{}: {e}", out.display()))?;
    let nm: f64 = args[2]
        .parse()
        .map_err(|_| format!("화소 크기를 읽을 수 없다: {}", args[2]))?;
    let (px_nm, unit) = if nm.is_finite() && nm > 0.0 {
        (nm, "nm")
    } else {
        (1.0, "px")
    };
    let mut log = String::new();
    let region = region_mask(args.get(3).map(String::as_str), &image, &mut log)?;
    let (w, h) = (image.w, image.h);
    let settings = Settings::default();

    // ---- 실제 프로그램 흐름(기준) ----
    let regions = Regions::new(region.clone());
    let input = AnalysisInput {
        image: &image,
        regions: &regions,
        bond_line: None,
        px_w_nm: px_nm,
        px_h_nm: px_nm,
        settings: &settings,
        group_max_px_nm: None,
    };
    let mut cache = StageCache::new(CachePolicy::keep_all());
    let analysis = analyze(&input, &mut cache, &mut RunOptions::with_threads(0))
        .map_err(|e| format!("분석 실패: {e}"))?;

    // ---- S1~S4 다시 만들기(analyze와 같은 순서·같은 값) ----
    let full = &regions.full;
    let noise_est = if settings.denoise_adapt > 0.0
        || settings.contrast_adapt
        || settings.faint_area_factor > 1.0
    {
        estimate_noise(&image, full)
    } else {
        None
    };
    let noise = noise_est.map(|e| e.sigma_dn);
    let stretch_noise = noise_est.map(|e| e.effective_dn());
    let denoise_h = settings.effective_denoise_h(noise);
    let contrast = if settings.contrast_adapt {
        estimate_contrast(&image, full)
    } else {
        None
    };
    let mut contrast_f = contrast_factor(contrast.map(|(s, _)| s), stretch_noise);
    let enlarged_w = noise_est.map_or(0.0, |e| e.enlarged_weight());
    if contrast_f < 1.0 && enlarged_w > 0.0 {
        contrast_f = ((contrast_f + enlarged_w * (1.0 - contrast_f)) * 20.0).round() / 20.0;
    }
    let stretch = match contrast {
        Some((_, mid)) if contrast_f != 1.0 => Some(((mid / 4.0).round() * 4.0, 1.0 / contrast_f)),
        _ => None,
    };
    let faint_noise = if settings.faint_area_factor > 1.0 {
        noise.map(|v| (v * 2.0).round() / 2.0)
    } else {
        None
    };
    let mut thr_unit = if settings.contrast_adapt {
        threshold_unit(contrast.map(|(s, _)| s), noise)
    } else {
        1.0
    };
    if thr_unit < 1.0 && enlarged_w > 0.0 {
        thr_unit = ((thr_unit + enlarged_w * (1.0 - thr_unit)) * 20.0).round() / 20.0;
    }
    let params: SegmentParams = settings.segment_params_scaled(thr_unit, faint_noise);
    let tiles = settings.clahe_tiles(w, h);
    let thresholds = settings
        .canny_thresholds()
        .map_err(|e| format!("Canny 문턱: {e}"))?;

    let destriped = match settings.destripe_params() {
        Some(p) => reduce_vertical_stripes(&image, Some(full), &p)
            .map_err(|e| format!("줄무늬 줄이기: {e}"))?,
        None => image.clone(),
    };
    let denoised = nl_means(
        &destriped,
        denoise_h as f32,
        settings.nlm_template_window,
        settings.nlm_search_window,
        0,
    )
    .map_err(|e| format!("NLM: {e}"))?;
    let contrasted = match stretch {
        None => clahe(&denoised, settings.clahe_clip_limit, tiles.0, tiles.1),
        Some((center, gain)) => clahe(
            &stretch_about(&denoised, center, gain),
            settings.clahe_clip_limit,
            tiles.0,
            tiles.1,
        ),
    }
    .map_err(|e| format!("CLAHE: {e}"))?;
    let edges = canny(&contrasted, thresholds.0, thresholds.1, settings.canny_l2)
        .map_err(|e| format!("Canny: {e}"))?;

    // 확인 1: 다시 만든 S1~S4로 부른 segment_grains = analyze 결과.
    let seg = segment_grains(&denoised, &edges, full, &params).map_err(|e| format!("{e}"))?;
    let actual = analysis.labels();
    let check1 = seg.labels == actual;

    // ---- segment_grains 안쪽 다시 만들기 ----
    // 0. 쓸 경계(영역 가장자리 여백 안의 경계는 버림).
    let core = if params.edge_margin == 0 {
        region.clone()
    } else {
        erode(&region, params.edge_margin).map_err(|e| format!("{e}"))?
    };
    let edge_in: Mask = Image {
        w,
        h,
        data: edges
            .data
            .iter()
            .zip(&core.data)
            .map(|(&e, &c)| u8::from(e != 0 && c != 0))
            .collect(),
    };
    // 1. 경계 틈 메우기 + 반전 = grain 마스크.
    let thick = if params.edge_dilate == 0 {
        edge_in.clone()
    } else {
        dilate(&edge_in, params.edge_dilate).map_err(|e| format!("{e}"))?
    };
    let interior: Mask = Image {
        w,
        h,
        data: region
            .data
            .iter()
            .zip(&thick.data)
            .map(|(&r, &e)| u8::from(r != 0 && e == 0))
            .collect(),
    };
    // 2. 거리 변환.
    let dist = edt(&interior, true).map_err(|e| format!("{e}"))?;
    // 3. 씨앗과 watershed.
    let conn = if params.edge_dilate == 0 {
        Connectivity::Four
    } else {
        Connectivity::Eight
    };
    let seeds = find_seeds(&dist, &interior, params.seed_h, conn).map_err(|e| format!("{e}"))?;
    let n_seeds = seeds.seeds.len() as u32;
    let basins_raw =
        watershed(&dist, &seeds.markers, &interior, conn).map_err(|e| format!("{e}"))?;
    // 3-1. 닫힌 얇은 조각.
    let mut basins = basins_raw.clone();
    let enclosed = if params.edge_dilate == 0 {
        0
    } else {
        label_enclosed_pieces(&mut basins, &edge_in, &interior, &region, n_seeds)?
    };
    let mut n_labels = n_seeds + enclosed;
    // 4. 경계 화소 채우기 + 외딴 조각.
    let filled =
        fill_unlabeled_by_intensity(&basins, &region, &denoised).map_err(|e| format!("{e}"))?;
    let mut pre = filled.labels;
    let mut orphans = 0u32;
    if filled.unreached > 0 {
        let orphan: Mask = Image {
            w,
            h,
            data: pre
                .data
                .iter()
                .zip(&region.data)
                .map(|(&l, &r)| u8::from(l == 0 && r != 0))
                .collect(),
        };
        let (pieces, count) =
            label_components(&orphan, Connectivity::Four).map_err(|e| format!("{e}"))?;
        for (l, &p) in pre.data.iter_mut().zip(&pieces.data) {
            if p != 0 {
                *l = n_labels + p;
            }
        }
        n_labels += count;
        orphans = count;
    }
    let (pre_raster, n_pre) = relabel_raster(&pre);

    // 확인 2: 정리를 끈 segment_grains와 같은지.
    let no_clean = SegmentParams {
        merge_weak: false,
        min_area_px: 0,
        min_area_rel: 0.0,
        ..params
    };
    let seg_raw = segment_grains(&denoised, &edges, full, &no_clean).map_err(|e| format!("{e}"))?;
    let check2 = seg_raw.labels == pre_raster;
    let diff2 = seg_raw
        .labels
        .data
        .iter()
        .zip(&pre_raster.data)
        .filter(|(a, b)| a != b)
        .count();

    // 확인 3: 정리 전 영역마다 최종 grain이 하나뿐인지.
    let mut owner = vec![0u32; n_pre as usize + 1];
    let mut split = 0u32;
    for (&p, &f) in pre_raster.data.iter().zip(&seg.labels.data) {
        if p == 0 {
            continue;
        }
        let o = &mut owner[p as usize];
        if *o == 0 {
            *o = f;
        } else if *o != f {
            split += 1;
        }
    }
    let check3 = split == 0;

    // ---- 그림 쓰기 ----
    let dark = |m: &Mask, g: &Gray8| -> Gray8 {
        Image {
            w,
            h,
            data: g
                .data
                .iter()
                .zip(&m.data)
                .map(|(&v, &r)| if r != 0 { v } else { v / 3 })
                .collect(),
        }
    };
    write_gray(&out, "00_input.pgm", &image)?;
    write_gray(&out, "00_region.pgm", &mask_gray(&region))?;
    write_gray(&out, "01_destripe.pgm", &destriped)?;
    write_gray(&out, "02_nlm.pgm", &denoised)?;
    write_gray(&out, "03_clahe.pgm", &contrasted)?;
    // Canny: 영상 전체의 경계(흰 선/검정 바탕). 영역 밖은 회색으로 표시.
    let canny_img: Gray8 = Image {
        w,
        h,
        data: edges
            .data
            .iter()
            .zip(&region.data)
            .zip(&edge_in.data)
            .map(|((&e, &r), &u)| match (u != 0, e != 0, r != 0) {
                (true, _, _) => 255,
                (false, true, _) => 90,
                (false, false, true) => 0,
                (false, false, false) => 25,
            })
            .collect(),
    };
    write_gray(&out, "04_canny.pgm", &canny_img)?;
    write_gray(&out, "05_mask.pgm", &mask_gray(&interior))?;
    let dg = dist_gray(&dist, &interior);
    write_gray(&out, "06_dist.pgm", &dg)?;
    // 씨앗: 거리 지도 위에 씨앗 번호 색의 점(반지름 2).
    let mut seed_rgb: Vec<u8> = dg.data.iter().flat_map(|&g| [g, g, g]).collect();
    let mut seed_csv = String::from("id,x,y,height,depth\n");
    for (k, s) in seeds.seeds.iter().enumerate() {
        let (sx, sy) = (s.x as i64, s.y as i64);
        for dy in -2i64..=2 {
            for dx in -2i64..=2 {
                if dx * dx + dy * dy > 5 {
                    continue;
                }
                let (x, y) = (sx + dx, sy + dy);
                if x < 0 || y < 0 || x >= w as i64 || y >= h as i64 {
                    continue;
                }
                let i = (y as usize * w + x as usize) * 3;
                seed_rgb[i..i + 3].copy_from_slice(&[255, 40, 40]);
            }
        }
        let _ = writeln!(
            seed_csv,
            "{},{},{},{:.3},{}",
            k + 1,
            s.x,
            s.y,
            s.height,
            if s.depth.is_finite() {
                format!("{:.3}", s.depth)
            } else {
                "inf".to_string()
            }
        );
    }
    write_rgb(&out, "07_seeds.ppm", w, h, &seed_rgb)?;
    write_file(&out, "07_seeds.csv", seed_csv.as_bytes())?;
    // watershed 직후(경계 화소는 검정).
    write_rgb(
        &out,
        "08_watershed.ppm",
        w,
        h,
        &labels_rgb(&basins_raw, &region, &image, [0, 0, 0]),
    )?;
    // 경계 화소까지 채운 정리 전 지도(경계는 검은 선으로).
    let mut pre_rgb = labels_rgb(&pre_raster, &region, &image, [0, 0, 0]);
    for (i, &b) in boundary_of(&pre_raster).data.iter().enumerate() {
        if b != 0 {
            pre_rgb[i * 3..i * 3 + 3].copy_from_slice(&[0, 0, 0]);
        }
    }
    write_rgb(&out, "08b_filled.ppm", w, h, &pre_rgb)?;
    // 정리 뒤 최종(색, 경계 검은 선) + 원본에 경계 겹침.
    let fb = boundary_of(&seg.labels);
    let mut fin_rgb = labels_rgb(&seg.labels, &region, &image, [0, 0, 0]);
    for (i, &b) in fb.data.iter().enumerate() {
        if b != 0 {
            fin_rgb[i * 3..i * 3 + 3].copy_from_slice(&[0, 0, 0]);
        }
    }
    write_rgb(&out, "09_final.ppm", w, h, &fin_rgb)?;
    let base = dark(&region, &image);
    let mut ov: Vec<u8> = base.data.iter().flat_map(|&g| [g, g, g]).collect();
    for (i, &b) in fb.data.iter().enumerate() {
        if b != 0 {
            ov[i * 3..i * 3 + 3].copy_from_slice(&[255, 40, 40]);
        }
    }
    write_rgb(&out, "09_overlay.ppm", w, h, &ov)?;

    // ---- 측정 ----
    let part = analysis
        .part(PadPart::Single)
        .ok_or("단독 pad 결과가 없다")?;
    let mut ecd_csv = String::from("label,area_px,ecd,cut\n");
    for g in &part.grains {
        let _ = writeln!(
            ecd_csv,
            "{},{},{:.4},{}",
            g.label,
            g.area_px,
            g.ecd_nm,
            u8::from(g.cut)
        );
    }
    write_file(&out, "ecd.csv", ecd_csv.as_bytes())?;

    let fmt = |v: Option<f64>| v.map_or("-".to_string(), |x| format!("{x:.3}"));
    let st = seg.stats;
    let region_px = region.data.iter().filter(|&&v| v != 0).count();
    let edge_px = edge_in.data.iter().filter(|&&v| v != 0).count();
    let canny_all = edges
        .data
        .iter()
        .zip(&region.data)
        .filter(|&(&e, &r)| e != 0 && r != 0)
        .count();
    let interior_px = interior.data.iter().filter(|&&v| v != 0).count();
    let (_, n_mask_comp) = label_components(&interior, conn).map_err(|e| format!("{e}"))?;
    let mut s = log;
    let _ = writeln!(s, "size={w}x{h}");
    let _ = writeln!(s, "unit={unit}");
    let _ = writeln!(s, "px_nm={px_nm}");
    let _ = writeln!(s, "region_px={region_px}");
    let _ = writeln!(
        s,
        "noise_dn={} denoise_h={denoise_h:.2} contrast_spread_dn={} contrast_factor={contrast_f:.3} threshold_unit={thr_unit:.3} stretch={:?} faint_noise={}",
        fmt(noise),
        fmt(contrast.map(|c| c.0)),
        stretch,
        fmt(faint_noise)
    );
    let _ = writeln!(
        s,
        "diag_denoise_h={:.2} diag_contrast_factor={:.3} diag_threshold_unit={:.3}",
        analysis.diagnostics.denoise_h,
        analysis.diagnostics.contrast_factor,
        analysis.diagnostics.threshold_unit
    );
    let _ = writeln!(
        s,
        "destripe={:?}",
        settings
            .destripe_params()
            .map(|p| (p.strength, p.max_stripe_width, p.min_stripe_length))
    );
    let _ = writeln!(
        s,
        "nlm_template={} nlm_search={} clahe_clip={} clahe_tiles={:?} canny_low={:.2} canny_high={:.2} canny_l2={}",
        settings.nlm_template_window,
        settings.nlm_search_window,
        settings.clahe_clip_limit,
        tiles,
        thresholds.0,
        thresholds.1,
        settings.canny_l2
    );
    let _ = writeln!(s, "segment_params={params:?}");
    let _ = writeln!(
        s,
        "canny_px_in_region={canny_all} edge_used_px={edge_px} edge_used_frac={:.4}",
        edge_px as f64 / region_px.max(1) as f64
    );
    let _ = writeln!(
        s,
        "mask_px={interior_px} mask_frac={:.4} mask_components={n_mask_comp}",
        interior_px as f64 / region_px.max(1) as f64
    );
    let _ = writeln!(s, "seeds={n_seeds} enclosed={enclosed} orphans={orphans}");
    let _ = writeln!(s, "pre_cleanup_regions={n_pre} (n_labels={n_labels})");
    let _ = writeln!(
        s,
        "stats_seeds={} stats_enclosed={} stats_orphans={} merged_weak={} merged_small={} kept_twin_bands={}",
        st.seeds,
        st.enclosed_pieces,
        st.orphan_pieces,
        st.merged_weak,
        st.merged_small,
        st.kept_twin_bands
    );
    let _ = writeln!(s, "final_regions={}", seg.n_regions);
    let _ = writeln!(
        s,
        "check1_segment_eq_analyze={check1} check2_rebuilt_eq_nocleanup={check2} (diff_px={diff2}, nocleanup_regions={}) check3_final_is_merge_of_pre={check3} (split_px={split})",
        seg_raw.n_regions
    );
    let _ = writeln!(
        s,
        "grain_count={} uncut={} mean_ecd={} mean_intercept={} mean_h={} mean_v={}",
        part.grain_count,
        part.uncut_grain_count,
        fmt(part.mean_ecd_nm.value),
        fmt(part.mean_intercept_nm.value),
        fmt(part.mean_horizontal_nm.value),
        fmt(part.mean_vertical_nm.value)
    );
    write_file(&out, "summary.txt", s.as_bytes())?;
    print!("{s}");
    Ok(())
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if let Err(e) = run(&args) {
        eprintln!("{e}");
        std::process::exit(1);
    }
}
