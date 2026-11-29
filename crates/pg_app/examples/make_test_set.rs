//! 끝까지 돌려 보기용 합성 TIFF 묶음을 디스크에 만든다(개발용. 실행 파일에는 들어가지 않는다).
//!
//! 쓰는 법: `cargo run -p pg_app --example make_test_set -- <출력 폴더>`
//!
//! 만드는 것(모두 합성 이미지이며 장비 정보의 SystemType에 `(synthetic sample)`이 들어 있다):
//! - `CASE1 접합 쌍/조건 A 큰 grain/` 5장, `CASE1 접합 쌍/조건 B 작은 grain/` 5장(grain 크기가 다른 두 조건)
//! - `CASE2 단독 pad/조건 C/` 3장, `CASE2 단독 pad/조건 D/` 3장
//! - `특수 파일/`: 장비 정보 없음, 기울기 줄 없음(CASE를 물어야 함), 전자빔, 16비트, 여러 쪽, 내용이 같은 파일 한 쌍
//!
//! 실제 대상 모양 네 가지(pg_synth `Shape`, 1024x731, 보통 사전 설정, 등축 grain):
//! - `CASE1 십자 접합/조건 A 큰 grain/` 5장, `CASE1 십자 접합/조건 B 작은 grain/` 5장
//!   (위·아래 pad가 붙은 십자형. 가운데 넓은 띠 위아래로 좁은 stem이 계단으로 이어진다)
//! - `CASE2 직사각형/` 4장, `CASE2 사다리꼴/` 4장(윗변이 넓고 옆벽이 기움), `CASE2 T자/` 4장(넓은 윗부분 + 좁은 stem)
//! - `CASE1 십자 접합 void/조건 A void 적음/` 5장, `CASE1 십자 접합 void/조건 B void 많음/` 5장
//!   (십자 접합의 접합면을 따라 렌즈 모양 계면 void를 A는 2~3개, B는 6~8개 넣었다. grain 크기는 같다. IVL·계면 void 수 비교용)
//!
//! 화면에서 올릴 때는 `CASE1 접합 쌍` 폴더(조건 A·B)와 `CASE2 단독 pad` 폴더(조건 C·D)를 폴더 고르기로 올리고,
//! `특수 파일`의 파일은 파일 고르기로 올린다. 모양 폴더도 폴더 고르기로 올린다(`CASE1 십자 접합`은 조건 A·B,
//! CASE2 모양 폴더는 폴더 하나가 조건 하나). 같은 프로그램이면 늘 같은 바이트가 나온다(씨앗 고정).

use std::path::{Path, PathBuf};

use pg_session::example::{MetaMode, SynthTiffSpec, synthetic_tiff};
use pg_synth::{InterfaceVoidSpec, Layout, Look, Preset, Shape, SynthSpec, generate};
use pg_tiff::sample::{SampleCase, SampleSpec, sample_ini};
use pg_tiff::write::{ExtraTag, PixelData, WriteOptions, write_tiff};

#[path = "../tests/common/tiffs.rs"]
mod tiffs;

type Res<T> = Result<T, String>;

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let Some(out) = args.first() else {
        eprintln!("쓰는 법: cargo run -p pg_app --example make_test_set -- <출력 폴더>");
        std::process::exit(2);
    };
    match run(Path::new(out)) {
        Ok(files) => {
            for f in &files {
                println!("{}", f.display());
            }
            println!("{}개 파일을 만들었습니다.", files.len());
        }
        Err(e) => {
            eprintln!("만들지 못했습니다: {e}");
            std::process::exit(1);
        }
    }
}

fn spec(
    case2: bool,
    bonded: bool,
    seed: u64,
    grain_nm: f64,
    day: u32,
    meta: MetaMode,
) -> SynthTiffSpec {
    SynthTiffSpec {
        case2,
        bonded,
        seed,
        grain_nm,
        date: format!("11/{:02}/2026", day.clamp(1, 28)),
        time: format!("{:02}:{:02}:00 AM", 8 + (seed % 4), (seed * 7) % 60),
        meta,
        ..SynthTiffSpec::default()
    }
}

fn synth(s: &SynthTiffSpec) -> Res<Vec<u8>> {
    synthetic_tiff(s).map(|t| t.bytes).map_err(|e| e.message)
}

/// 모양별 합성 TIFF 폭과 높이(데이터 바 포함).
const SHAPE_W: u32 = 1024;
const SHAPE_H: u32 = 731;

/// 모양(`Shape`)으로 장비 정보가 든 합성 TIFF를 만든다. 장비 정보는 `pg_session::example::synthetic_tiff`와
/// 같은 방식(pg_tiff 합성 예시 INI에 화소 크기·시야·CD·날짜를 바꿔 넣음)으로 쓴다.
/// `voids`를 주면 접합면을 따라 그 개수 범위의 계면 void(폭 6~25화소, 두께 2.5~5화소, 절반은 밝은 테)를 넣는다.
fn shape_tiff(
    shape: Shape,
    seed: u64,
    grain_nm: f64,
    day: u32,
    voids: Option<(u32, u32)>,
) -> Res<Vec<u8>> {
    let sample = SampleSpec {
        case: match shape.case() {
            pg_synth::Case::Case1 => SampleCase::Case1,
            pg_synth::Case::Case2 => SampleCase::Case2,
        },
        width: SHAPE_W,
        height: SHAPE_H,
        with_databar: true,
        bits: 8,
        palette: false,
    }
    .normalized();
    let bar = sample.databar_height() as usize;
    let rows = sample.image_rows() as usize;
    let w = sample.width as usize;
    let mut spec = SynthSpec::preset_shape(shape, Preset::Normal, Look::Equiaxed, seed, w, rows);
    spec.grain.mean_size_nm = grain_nm;
    spec.databar_px = bar;
    if let Some(count) = voids {
        let px = spec.px_nm;
        spec.interface_voids = Some(InterfaceVoidSpec {
            count,
            width_nm: (6.0 * px, 25.0 * px),
            thickness_nm: (2.5 * px, 5.0 * px),
            ..InterfaceVoidSpec::default()
        });
    }
    let img = generate(&spec).map_err(|e| format!("합성 이미지를 만들지 못했습니다: {e}"))?;
    let px_m = spec.px_nm * 1e-9;
    let cd_nm = match spec.layout {
        Layout::Bonded => spec.upper.width_nm.max(spec.lower.width_nm),
        Layout::Single => spec.single.width_nm,
    };
    let date = format!("11/{:02}/2026", day.clamp(1, 28));
    let time = format!("{:02}:{:02}:00 AM", 8 + (seed % 4), (seed * 7) % 60);
    let ini = sample_ini(&sample);
    let mut text = String::with_capacity(ini.len() + 64);
    for line in ini.split("\r\n") {
        if line.is_empty() {
            text.push_str("\r\n");
            continue;
        }
        let (key, _) = line.split_once('=').unwrap_or((line, ""));
        let replaced = match key {
            "PixelWidth" | "PixelHeight" => Some(format!("{px_m:e}")),
            "HFW" | "HorFieldsize" => Some(format!("{:e}", px_m * w as f64)),
            "VFW" | "VerFieldsize" => Some(format!("{:e}", px_m * rows as f64)),
            "UserText" => Some(format!("SAMPLE synthetic CD={cd_nm:.0}nm")),
            "Date" => Some(date.clone()),
            "Time" => Some(time.clone()),
            _ => None,
        };
        match replaced {
            Some(v) => {
                text.push_str(key);
                text.push('=');
                text.push_str(&v);
            }
            None => text.push_str(line),
        }
        text.push_str("\r\n");
    }
    while text.ends_with("\r\n\r\n") {
        text.truncate(text.len() - 2);
    }
    let options = WriteOptions {
        extra_tags: vec![ExtraTag::ascii(pg_tiff::fei::TAG_FEI_HELIOS, &text)],
        ..WriteOptions::default()
    };
    let h = u32::try_from(img.gray8.h).map_err(|_| "합성 이미지가 너무 큽니다.".to_string())?;
    write_tiff(sample.width, h, PixelData::Gray8(&img.gray8.data), &options)
        .map_err(|e| format!("합성 TIFF를 쓰지 못했습니다: {e}"))
}

fn write(path: PathBuf, bytes: &[u8], made: &mut Vec<PathBuf>) -> Res<()> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    }
    std::fs::write(&path, bytes).map_err(|e| format!("{}: {e}", path.display()))?;
    made.push(path);
    Ok(())
}

fn run(out: &Path) -> Res<Vec<PathBuf>> {
    let mut made = Vec::new();
    // 1) CASE 1 접합 쌍, 조건 A(큰 grain)·B(작은 grain) 각 5장.
    for (ci, (name, grain)) in [("조건 A 큰 grain", 340.0), ("조건 B 작은 grain", 220.0)]
        .into_iter()
        .enumerate()
    {
        for i in 0..5u64 {
            let seed = 0xA000 + ci as u64 * 100 + i;
            let b = synth(&spec(
                false,
                true,
                seed,
                grain,
                3 + i as u32,
                MetaMode::Full,
            ))?;
            let p = out
                .join("CASE1 접합 쌍")
                .join(name)
                .join(format!("die {}.tif", i + 1));
            write(p, &b, &mut made)?;
        }
    }
    // 2) CASE 2 단독 pad, 조건 C·D 각 3장.
    for (ci, (name, grain)) in [("조건 C", 320.0), ("조건 D", 240.0)]
        .into_iter()
        .enumerate()
    {
        for i in 0..3u64 {
            let seed = 0xC000 + ci as u64 * 100 + i;
            let b = synth(&spec(
                true,
                false,
                seed,
                grain,
                12 + i as u32,
                MetaMode::Full,
            ))?;
            let p = out
                .join("CASE2 단독 pad")
                .join(name)
                .join(format!("단면 {}.tif", i + 1));
            write(p, &b, &mut made)?;
        }
    }
    // 3) 특수 파일.
    let special = out.join("특수 파일");
    let b = synth(&spec(false, true, 0xE001, 300.0, 20, MetaMode::None))?;
    write(special.join("장비 정보 없음.tif"), &b, &mut made)?;
    let b = synth(&spec(false, true, 0xE002, 300.0, 20, MetaMode::NoTilt))?;
    write(special.join("기울기 줄 없음.tif"), &b, &mut made)?;
    let b = synth(&spec(
        false,
        true,
        0xE003,
        300.0,
        20,
        MetaMode::ElectronBeam,
    ))?;
    write(special.join("전자빔.tif"), &b, &mut made)?;
    let base = synth(&spec(false, true, 0xE004, 300.0, 21, MetaMode::Full))?;
    write(
        special.join("16비트.tif"),
        &tiffs::to_16bit(&base)?,
        &mut made,
    )?;
    let p1 = synth(&spec(false, true, 0xE005, 300.0, 22, MetaMode::Full))?;
    let p2 = synth(&spec(false, true, 0xE006, 200.0, 22, MetaMode::None))?;
    write(
        special.join("여러 쪽.tif"),
        &tiffs::two_pages(&p1, &p2)?,
        &mut made,
    )?;
    let same = synth(&spec(false, true, 0xE007, 300.0, 23, MetaMode::Full))?;
    write(special.join("같은 내용 원본.tif"), &same, &mut made)?;
    write(
        special.join("복사본 폴더").join("같은 내용 사본.tif"),
        &same,
        &mut made,
    )?;
    // 4) 실제 대상 모양: CASE 1 십자 접합(조건 A·B 각 5장), CASE 2 직사각형·사다리꼴·T자(각 4장).
    for (ci, (name, grain)) in [("조건 A 큰 grain", 340.0), ("조건 B 작은 grain", 220.0)]
        .into_iter()
        .enumerate()
    {
        for i in 0..5u64 {
            let seed = 0xF000 + ci as u64 * 100 + i;
            let b = shape_tiff(Shape::CrossJoint, seed, grain, 4 + i as u32, None)?;
            let p = out
                .join("CASE1 십자 접합")
                .join(name)
                .join(format!("die {}.tif", i + 1));
            write(p, &b, &mut made)?;
        }
    }
    for (si, (shape, folder, grain)) in [
        (Shape::RectPad, "CASE2 직사각형", 320.0),
        (Shape::TrapezoidPad, "CASE2 사다리꼴", 280.0),
        (Shape::TPad, "CASE2 T자", 260.0),
    ]
    .into_iter()
    .enumerate()
    {
        for i in 0..4u64 {
            let seed = 0xF200 + si as u64 * 100 + i;
            let b = shape_tiff(shape, seed, grain, 14 + i as u32, None)?;
            let p = out.join(folder).join(format!("단면 {}.tif", i + 1));
            write(p, &b, &mut made)?;
        }
    }
    // 5) CASE 1 십자 접합 + 계면 void: 조건 A(void 적음 2~3개)·B(void 많음 6~8개) 각 5장. grain 크기는 같다.
    for (ci, (name, count)) in [("조건 A void 적음", (2, 3)), ("조건 B void 많음", (6, 8))]
        .into_iter()
        .enumerate()
    {
        for i in 0..5u64 {
            let seed = 0xF400 + ci as u64 * 100 + i;
            let b = shape_tiff(Shape::CrossJoint, seed, 300.0, 6 + i as u32, Some(count))?;
            let p = out
                .join("CASE1 십자 접합 void")
                .join(name)
                .join(format!("die {}.tif", i + 1));
            write(p, &b, &mut made)?;
        }
    }
    Ok(made)
}
