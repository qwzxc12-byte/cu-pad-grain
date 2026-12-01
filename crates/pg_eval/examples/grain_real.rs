//! 답이 없는 그림(PGM)에 분석 흐름을 돌려 눈으로 볼 겹침 그림을 만든다.
//!
//! 그림 전체를 분석 영역으로 삼는다(Cu만 들어가게 미리 잘라 둔 그림을 준다). 찾은 경계를 빨간색으로 그린
//! `<출력 앞이름>.ppm`을 쓰고, 영역 수, 평균 절편(화소), 잰 잡음, 실제로 쓴 잡음 제거 세기,
//! Canny 경계 화소 비율을 찍는다. 설정 조정에 쓰는 도구이며 프로그램에는 들어가지 않는다.
//!
//! 실행: `cargo run -p pg_eval --release --example grain_real -- <입력.pgm> <출력 앞이름> [key=value ...]`

use pg_eval::grain_eval::{overlay_rgb, parse_pgm, ppm_bytes};
use pg_img::Mask;
use pg_pipeline::{
    AnalysisInput, CachePolicy, Regions, RunOptions, SettingKind, SettingValue, Settings,
    StageCache, analyze, estimate_noise_dn,
};

fn run(args: &[String]) -> Result<(), String> {
    if args.len() < 2 {
        return Err("쓰는 법: grain_real <입력.pgm> <출력 앞이름> [key=value ...]".to_string());
    }
    let bytes = std::fs::read(&args[0]).map_err(|e| format!("{}: {e}", args[0]))?;
    let image = parse_pgm(&bytes)?;
    let mut settings = Settings::default();
    for kv in &args[2..] {
        let (k, v) = kv
            .split_once('=')
            .ok_or_else(|| format!("key=value 꼴이 아니다: {kv}"))?;
        let info = Settings::describe()
            .into_iter()
            .find(|d| d.key == k)
            .ok_or_else(|| format!("없는 설정: {k}"))?;
        let bad = || format!("값을 읽을 수 없다: {kv}");
        let value = match info.kind {
            SettingKind::Bool => SettingValue::Bool(v == "1" || v == "true"),
            SettingKind::Int => SettingValue::Int(v.parse().map_err(|_| bad())?),
            SettingKind::Num => SettingValue::Num(v.parse().map_err(|_| bad())?),
            SettingKind::EdgeMethod => SettingValue::EdgeMethod(pg_pipeline::EdgeMethod::from_id(v).ok_or_else(bad)?),
            SettingKind::OptNum => SettingValue::OptNum(v.parse().ok()),
        };
        settings.set(k, value).map_err(|e| e.to_string())?;
    }
    let full = Mask::filled(image.w, image.h, 1);
    let regions = Regions::new(full.clone());
    let input = AnalysisInput {
        image: &image,
        regions: &regions,
        bond_line: None,
        px_w_nm: 1.0,
        px_h_nm: 1.0,
        settings: &settings,
        group_max_px_nm: None,
    };
    let mut cache = StageCache::new(CachePolicy::keep_all());
    let analysis = analyze(&input, &mut cache, &mut RunOptions::with_threads(0))
        .map_err(|e| format!("분석 실패: {e}"))?;
    let found = analysis.boundary_mask();
    let rgb = overlay_rgb(&image, &found, None, None);
    let path = format!("{}.ppm", args[1]);
    std::fs::write(&path, ppm_bytes(image.w, image.h, &rgb)).map_err(|e| format!("{path}: {e}"))?;
    let labels = analysis.labels();
    let n_regions = labels.data.iter().copied().max().unwrap_or(0);
    let noise = estimate_noise_dn(&image, &full);
    let edge_px = found.data.iter().filter(|&&v| v != 0).count();
    let part = analysis.measurements.parts.first();
    println!(
        "{}x{} 영역 {} 평균 절편 {} px 평균 ECD {} px 잡음 {} DN 세기 {:.1} 경계 화소 {:.1}% -> {}",
        image.w,
        image.h,
        n_regions,
        part.and_then(|p| p.mean_intercept_nm.value)
            .map_or("-".to_string(), |v| format!("{v:.1}")),
        part.and_then(|p| p.mean_ecd_nm.value)
            .map_or("-".to_string(), |v| format!("{v:.1}")),
        noise.map_or("-".to_string(), |v| format!("{v:.2}")),
        settings.effective_denoise_h(noise),
        100.0 * edge_px as f64 / (image.w * image.h).max(1) as f64,
        path
    );
    Ok(())
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if let Err(e) = run(&args) {
        eprintln!("{e}");
        std::process::exit(1);
    }
}
