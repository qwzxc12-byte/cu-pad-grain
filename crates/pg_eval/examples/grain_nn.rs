//! Offline comparison of classical and externally supplied grain boundary masks.

use pg_base::{Obj, Value};
use pg_eval::grain_eval::{GrainCase, parse_pgm};
use pg_img::{Gray8, Labels, Mask};
use pg_measure::void_class;
use pg_pipeline::pipeline::analyze_with_edge_mask;
use pg_pipeline::{
    AnalysisInput, BondLine, CachePolicy, EdgeMethod, Measurements, Regions, RunOptions, Settings,
    StageCache, analyze, measure_labels,
};
use pg_segment::boundary_mask;
use pg_synth::{Case, Layout, Look, Preset, generate};
use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};

type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;

fn write_pgm(path: &Path, image: &Gray8, mask: bool) -> Result<()> {
    let mut bytes = format!("P5\n{} {}\n255\n", image.w, image.h).into_bytes();
    if mask {
        bytes.extend(image.data.iter().map(|&p| if p == 0 { 0 } else { 255 }));
    } else {
        bytes.extend_from_slice(&image.data);
    }
    fs::write(path, bytes)?;
    Ok(())
}

fn read_pgm(path: &Path) -> Result<Gray8> {
    Ok(parse_pgm(&fs::read(path)?).map_err(|e| format!("{}: {e}", path.display()))?)
}

fn read_labels(path: &Path, image: &Gray8) -> Result<Labels> {
    let bytes = fs::read(path)?;
    let (pixels, rest) = bytes.as_chunks::<4>();
    if !rest.is_empty() || pixels.len() != image.len() {
        return Err(format!(
            "{} must contain one little-endian u32 per image pixel",
            path.display()
        )
        .into());
    }
    let data = pixels.iter().map(|&p| u32::from_le_bytes(p)).collect();
    Ok(Labels::from_vec(image.w, image.h, data)?)
}

fn write_labels(path: &Path, labels: &Labels) -> Result<()> {
    let bytes: Vec<_> = labels.data.iter().flat_map(|id| id.to_le_bytes()).collect();
    fs::write(path, bytes)?;
    Ok(())
}

fn synthetic(root: &Path, groups: &[(&str, u64, usize)]) -> Result<()> {
    fs::create_dir(root)?;
    let mut manifest = Vec::new();
    let presets = [Preset::Clean, Preset::Normal, Preset::Degraded];
    let looks = [Look::Equiaxed, Look::Nanotwin, Look::Columnar];
    for &(split, first_seed, count) in groups {
        for i in 0..count {
            let seed = first_seed + i as u64;
            let id = format!("synthetic-{seed}");
            // Cover every quality, morphology, and layout combination in each full 18-image block.
            let design = (i * 5) % 18;
            let preset = presets[design % 3];
            let look = looks[design / 6];
            let layout = if design / 3 % 2 == 0 {
                Layout::Single
            } else {
                Layout::Bonded
            };
            let case = if (design + i / 18) % 2 == 0 {
                Case::Case1
            } else {
                Case::Case2
            };
            let grain_case = GrainCase {
                preset,
                look,
                layout,
                case,
                seed,
                width: 384,
                height: 256,
            };
            let image = generate(&grain_case.spec())?;
            let truth = &image.truth;
            let dir = root.join(&id);
            fs::create_dir(&dir)?;
            write_pgm(&dir.join("image.pgm"), &image.gray8, false)?;
            write_pgm(&dir.join("roi.pgm"), &truth.cu_mask, true)?;
            write_labels(&dir.join("labels.u32"), &truth.labels)?;

            let mut uncertain = Gray8::new(truth.width, truth.height);
            let mut weak = Gray8::new(truth.width, truth.height);
            let pairs: HashMap<_, _> = truth
                .neighbor_pairs
                .iter()
                .map(|p| ((p.a, p.b), p))
                .collect();
            for (index, &a) in truth.labels.data.iter().enumerate() {
                if a == 0 {
                    continue;
                }
                let x = index % truth.width;
                let y = index / truth.width;
                for neighbor in [
                    (x + 1 < truth.width).then_some(index + 1),
                    (y + 1 < truth.height).then_some(index + truth.width),
                ]
                .into_iter()
                .flatten()
                {
                    let b = truth.labels.data[neighbor];
                    if let Some(pair) = pairs.get(&(a.min(b), a.max(b))) {
                        if pair.invisible {
                            uncertain.data[index] = 1;
                        } else if pair.weak || pair.diff_dn <= 10.0 {
                            weak.data[index] = 1;
                        }
                    }
                }
            }
            let mut voids = Gray8::new(truth.width, truth.height);
            for (index, (&pore, &interface)) in truth
                .void_mask
                .data
                .iter()
                .zip(&truth.interface_void_mask.data)
                .enumerate()
            {
                if pore != 0 || interface != 0 {
                    uncertain.data[index] = 1;
                    voids.data[index] = void_class::CONFIRMED;
                } else if truth.cu_mask.data[index] != 0 {
                    voids.data[index] = void_class::NONE;
                }
            }
            let uncertain = pg_segment::dilate(&uncertain, 2)?;
            write_pgm(&dir.join("uncertain.pgm"), &uncertain, true)?;
            write_pgm(&dir.join("weak.pgm"), &weak, true)?;
            write_pgm(&dir.join("voids.pgm"), &voids, false)?;
            let bond = truth.bond_line.map(|line| {
                Obj::new()
                    .put("y0", line.y0)
                    .put("slope", line.slope)
                    .build()
            });
            let metadata = Obj::new()
                .put("px_w_nm", truth.px_w_nm)
                .put("px_h_nm", truth.px_h_nm)
                .put_opt("bond", bond)
                .build();
            fs::write(dir.join("sample.json"), metadata.to_json_pretty())?;
            manifest.push(
                Obj::new()
                    .put("id", id.clone())
                    .put("dir", id.clone())
                    .put("die", id)
                    .put("split", split)
                    .put("group", preset.name())
                    .build(),
            );
        }
    }
    let manifest = Obj::new()
        .put("source", "synthetic")
        .put("samples", Value::Arr(manifest))
        .build();
    fs::write(root.join("manifest.json"), manifest.to_json_pretty())?;
    Ok(())
}

fn measure_json(m: &Measurements) -> Value {
    let parts = m
        .parts
        .iter()
        .map(|p| {
            Obj::new()
                .put("part", p.part.key())
                .put_opt("intercept_nm", p.mean_intercept_nm.value)
                .put_opt("ecd_nm", p.mean_ecd_nm.value)
                .build()
        })
        .collect();
    let mut result = Obj::new().put("parts", Value::Arr(parts));
    if let Some(bond) = &m.bond {
        result.set("bif", bond.bif.value.map_or(Value::Null, Value::Num));
        result.set("gpd", bond.gpd.value.map_or(Value::Null, Value::Num));
        result.set("bond_provisional", !bond.provisional_reasons.is_empty());
        let ranges = bond
            .metrics
            .bridges
            .iter()
            .map(|bridge| {
                Value::Arr(vec![
                    Value::Num(bridge.x_start as f64),
                    Value::Num(bridge.x_end as f64),
                ])
            })
            .collect();
        result.set("bridge_ranges", Value::Arr(ranges));
    }
    result.build()
}

fn analyze_sample(
    source: &Path,
    dest: &Path,
    mode: &str,
    value: Option<&Path>,
    settings_file: Option<&Path>,
) -> Result<()> {
    if source.canonicalize()? == dest.canonicalize().unwrap_or_else(|_| dest.to_path_buf()) {
        return Err("comparison output directory must be separate from sample inputs".into());
    }
    let image = read_pgm(&source.join("image.pgm"))?;
    let roi = read_pgm(&source.join("roi.pgm"))?;
    let roi = Mask::from_vec(
        roi.w,
        roi.h,
        roi.data.into_iter().map(|p| u8::from(p != 0)).collect(),
    )?;
    let mut regions = Regions::new(roi);
    let void_path = source.join("voids.pgm");
    if void_path.is_file() {
        regions = regions.with_voids(read_pgm(&void_path)?);
    }
    let meta = Value::parse(&fs::read_to_string(source.join("sample.json"))?)?;
    let number = |obj: &Value, key: &str| {
        obj.get(key)
            .and_then(Value::as_f64)
            .ok_or_else(|| format!("sample.json requires numeric {key}"))
    };
    let px_w_nm = number(&meta, "px_w_nm")?;
    let px_h_nm = number(&meta, "px_h_nm")?;
    let bond = match meta.get("bond") {
        Some(value) if *value != Value::Null => Some(BondLine {
            y0: number(value, "y0")?,
            slope: number(value, "slope")?,
        }),
        _ => None,
    };
    let mut settings = match settings_file {
        Some(path) => Settings::from_json_str(&fs::read_to_string(path)?)?,
        None => Settings::default(),
    };
    if !matches!(mode, "prepare" | "mask" | "truth") {
        settings.edge_method = EdgeMethod::from_id(mode).ok_or("unknown edge method")?;
        settings.edge_sensitivity = value
            .and_then(Path::to_str)
            .ok_or("missing sensitivity")?
            .parse()?;
    }
    fs::create_dir_all(dest)?;
    if mode == "truth" {
        let labels = read_labels(&source.join("labels.u32"), &image)?;
        let reference = measure_labels(
            &labels,
            &regions,
            bond.as_ref(),
            px_w_nm,
            px_h_nm,
            &settings,
            None,
        )?;
        write_pgm(
            &dest.join("final.pgm"),
            &boundary_mask(&labels, false)?,
            true,
        )?;
        fs::write(
            dest.join("metrics.json"),
            measure_json(&reference).to_json_pretty(),
        )?;
        return Ok(());
    }
    let input = AnalysisInput {
        image: &image,
        regions: &regions,
        bond_line: bond,
        px_w_nm,
        px_h_nm,
        settings: &settings,
        group_max_px_nm: None,
    };
    let mut cache = StageCache::new(CachePolicy::keep_all());
    let mut options = RunOptions::with_threads(1);
    let analysis = if mode == "mask" {
        let edge = read_pgm(value.ok_or("missing predicted mask path")?)?;
        let edge = Mask::from_vec(
            edge.w,
            edge.h,
            edge.data.into_iter().map(|p| u8::from(p != 0)).collect(),
        )?;
        analyze_with_edge_mask(&input, &edge, &mut cache, &mut options)?
    } else {
        analyze(&input, &mut cache, &mut options)?
    };
    if mode == "prepare" {
        let contrast = cache
            .contrast_image()
            .ok_or("contrast image was not retained")?;
        write_pgm(&dest.join("contrast.pgm"), contrast, false)?;
    } else {
        let detected = cache
            .detected_edges()
            .ok_or("detector mask was not retained")?;
        write_pgm(&dest.join("detected.pgm"), &detected, true)?;
        write_pgm(&dest.join("final.pgm"), &analysis.boundary_mask(), true)?;
        write_labels(&dest.join("labels.u32"), &analysis.labels())?;
        fs::write(
            dest.join("metrics.json"),
            measure_json(&analysis.measurements).to_json_pretty(),
        )?;
    }
    Ok(())
}

fn run() -> Result<()> {
    let args: Vec<PathBuf> = std::env::args_os().skip(1).map(PathBuf::from).collect();
    match args.as_slice() {
        [cmd, root] if cmd == Path::new("synthetic") => {
            synthetic(root, &[("train", 4100, 48), ("tune", 5100, 12), ("test", 6100, 18)])
        }
        [cmd, root, seed, count] if cmd == Path::new("synthetic-test") => {
            let first = seed.to_str().ok_or("invalid seed")?.parse::<u64>()?;
            let count = count.to_str().ok_or("invalid count")?.parse::<usize>()?;
            if !(1..=500).contains(&count) || first.checked_add(count as u64 - 1).is_none() {
                return Err("expected 1 to 500 samples in a valid seed range".into());
            }
            synthetic(root, &[("test", first, count)])
        }
        [cmd, source, dest] if cmd == Path::new("prepare") => analyze_sample(source, dest, "prepare", None, None),
        [cmd, source, dest, method] if cmd == Path::new("score") && method == Path::new("truth") => {
            analyze_sample(source, dest, "truth", None, None)
        }
        [cmd, source, dest, method, value] if cmd == Path::new("score") => {
            analyze_sample(source, dest, method.to_str().ok_or("invalid method identifier")?, Some(value), None)
        }
        [cmd, source, dest, method, value, settings_file] if cmd == Path::new("score") && method == Path::new("mask") => {
            analyze_sample(source, dest, "mask", Some(value), Some(settings_file))
        }
        _ => Err(
            "grain_nn synthetic OUTPUT | synthetic-test OUTPUT SEED COUNT | prepare SAMPLE OUTPUT | score SAMPLE OUTPUT METHOD [VALUE] | score SAMPLE OUTPUT mask MASK SETTINGS_JSON"
                .into(),
        ),
    }
}

fn main() {
    if let Err(error) = run() {
        eprintln!("{error}");
        std::process::exit(1);
    }
}
