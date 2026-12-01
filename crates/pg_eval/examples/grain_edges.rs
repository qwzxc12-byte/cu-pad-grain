//! 병합 판정을 고르기 위한 자료 뽑기: 합치기 전(약한 경계 합치기 끔, 최소 넓이 0)의 영역 지도에서
//! 맞닿은 영역 쌍마다 경계 통계와 "참 경계인지"를 CSV로 찍는다.
//!
//! 참 경계 비율 = 그 쌍의 경계 화소 쌍 가운데 답의 grain 경계에서 2화소 안에 있는 것의 비율.
//!
//! 실행: `cargo run -p pg_eval --release --example grain_edges -- <preset> <layout> <seed> <폭> <높이> [key=value ...] > edges.csv`
//!
//! `key=value`에 `variant=밝기좁음`(합성 변형)과 `case=2`(측정 CASE)도 줄 수 있다. 씨앗은 1~999만 받는다.

use pg_eval::grain_eval::{
    GrainCase, RegionSource, analyze_prepared, prepare_variant, stage_images,
};
use pg_img::{Image, Mask};
use pg_pipeline::{SettingKind, SettingValue, Settings};
use pg_segment::{boundary_mask, build_rag, edt_squared};
use pg_synth::{Case, Layout, Look, Preset};
use std::collections::BTreeMap;

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.len() < 5 {
        eprintln!(
            "쓰는 법: grain_edges <preset> <single|bonded> <seed> <폭> <높이> [key=value ...]"
        );
        std::process::exit(2);
    }
    let preset = Preset::all()
        .into_iter()
        .find(|p| p.name() == args[0])
        .unwrap_or(Preset::Normal);
    let layout = if args[1] == "single" {
        Layout::Single
    } else {
        Layout::Bonded
    };
    let num = |i: usize| args[i].parse::<usize>().unwrap_or(0);
    let mut variant = "기본".to_string();
    let mut which_case = Case::Case1;
    for kv in &args[5..] {
        match kv.split_once('=') {
            Some(("variant", v)) => variant = v.to_string(),
            Some(("case", "2")) => which_case = Case::Case2,
            _ => {}
        }
    }
    if num(2) >= 1000 {
        eprintln!("씨앗 1000 이상은 판정용이라 이 도구에서 쓰지 않는다");
        std::process::exit(2);
    }
    let case = GrainCase {
        preset,
        look: Look::Equiaxed,
        layout,
        case: which_case,
        seed: num(2) as u64,
        width: num(3),
        height: num(4),
    };
    let mut s = Settings {
        merge_weak: false,
        min_grain_area_px: 0,
        ..Settings::default()
    };
    for kv in &args[5..] {
        let Some((k, v)) = kv.split_once('=') else {
            continue;
        };
        if k == "variant" || k == "case" {
            continue;
        }
        let Some(info) = Settings::describe().into_iter().find(|d| d.key == k) else {
            eprintln!("없는 설정: {k}");
            std::process::exit(2);
        };
        let value = match info.kind {
            SettingKind::Bool => SettingValue::Bool(v == "1" || v == "true"),
            SettingKind::Int => SettingValue::Int(v.parse().unwrap_or(0)),
            SettingKind::Num => SettingValue::Num(v.parse().unwrap_or(0.0)),
            SettingKind::EdgeMethod => SettingValue::EdgeMethod(pg_pipeline::EdgeMethod::from_id(v).unwrap_or_else(|| { eprintln!("모르는 경계 검출 방법: {v}"); std::process::exit(2) })),
            SettingKind::OptNum => SettingValue::OptNum(v.parse().ok()),
        };
        if let Err(e) = s.set(k, value) {
            eprintln!("{e}");
            std::process::exit(2);
        }
    }
    let run = || -> Result<(), String> {
        let mut p = prepare_variant(&case, RegionSource::Truth, &variant)?;
        let (analysis, _) = analyze_prepared(&mut p, &s, 0)?;
        let labels = analysis.labels();
        let den = p.denoised().ok_or("잡음 제거 결과가 없다")?.clone();
        let (_, canny) = stage_images(&p, &s)?.ok_or("단계 영상이 없다")?;
        // 분석 흐름과 같이 영역 안의 경계만 받침으로 쓴다.
        let support: Mask = Image {
            w: canny.w,
            h: canny.h,
            data: canny
                .data
                .iter()
                .zip(&p.regions.full.data)
                .map(|(&e, &r)| u8::from(e != 0 && r != 0))
                .collect(),
        };
        let rag = build_rag(&labels, &den, &support, s.edge_dilate).map_err(|e| e.to_string())?;
        let truth_b = boundary_mask(&p.synth.truth.labels, false).map_err(|e| e.to_string())?;
        let inv: Mask = Image {
            w: truth_b.w,
            h: truth_b.h,
            data: truth_b.data.iter().map(|&v| u8::from(v == 0)).collect(),
        };
        let dist = edt_squared(&inv, false).map_err(|e| e.to_string())?;
        // 쌍마다 (경계 화소 쌍 수, 참 경계 근처인 수).
        let mut hits: BTreeMap<(u32, u32), (u32, u32)> = BTreeMap::new();
        let (w, h) = (labels.w, labels.h);
        for y in 0..h {
            for x in 0..w {
                let i = y * w + x;
                let la = labels.data[i];
                if la == 0 {
                    continue;
                }
                for j in [(x + 1 < w).then_some(i + 1), (y + 1 < h).then_some(i + w)]
                    .into_iter()
                    .flatten()
                {
                    let lb = labels.data[j];
                    if lb == 0 || lb == la {
                        continue;
                    }
                    let e = hits.entry((la.min(lb), la.max(lb))).or_insert((0, 0));
                    e.0 += 1;
                    if dist.data[i].min(dist.data[j]) <= 4 {
                        e.1 += 1;
                    }
                }
            }
        }
        let noise = pg_pipeline::estimate_noise_dn(&p.synth.gray8, &p.regions.full).unwrap_or(0.0);
        println!(
            "preset,seed,a,b,len,support,contrast,step,scatter,far_n_a,far_n_b,area_a,area_b,true_frac,tort,level,noise"
        );
        for e in &rag.edges {
            let (n, t) = hits.get(&(e.a, e.b)).copied().unwrap_or((0, 0));
            println!(
                "{},{},{},{},{},{:.4},{:.3},{:.3},{:.3},{},{},{},{},{:.3},{:.3},{:.1},{:.2}",
                preset.name(),
                case.seed,
                e.a,
                e.b,
                e.len,
                e.support_ratio(),
                e.contrast(),
                e.step(),
                e.scatter(),
                e.far_n_a,
                e.far_n_b,
                rag.regions[e.a as usize].area,
                rag.regions[e.b as usize].area,
                if n == 0 {
                    0.0
                } else {
                    f64::from(t) / f64::from(n)
                },
                e.tortuosity(),
                e.level(),
                noise,
            );
        }
        Ok(())
    };
    if let Err(e) = run() {
        eprintln!("{e}");
        std::process::exit(1);
    }
}
