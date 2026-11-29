//! 합성 예시 TIFF를 폴더에 쓴다(개발용 확인 도구. 실행 파일에는 들어가지 않는다).
//!
//! 쓰는 법:
//!
//! ```text
//! cargo run -p pg_tiff --example write_samples -- <폴더>
//! python tools/check_sample_tiff.py <폴더> --recompress
//! cargo run --release -p pg_tiff --example bench_decode -- <폴더>
//! ```
//!
//! 폴더에 만드는 것
//! - `sample_*.tif`  합성 예시 TIFF([`pg_tiff::sample::sample_fei_tiff`])
//! - `sample_*.bin`  기대 화소: 리틀 엔디안 u16, 행 우선(팔레트를 적용하기 전의 밝기 값)
//! - `sample_*.ini`  태그 34682에 넣은 장비 정보 원문
//! - `samples.txt`   파일마다 한 줄. `키=값`을 `|`로 구분한다.
//!
//! 같은 실행 파일로 다시 돌리면 바이트까지 같은 파일이 나온다.

use std::path::{Path, PathBuf};
use std::process::ExitCode;

use pg_tiff::sample::{SampleCase, SampleSpec, sample_fei_tiff, sample_ini, sample_pixels};

fn main() -> ExitCode {
    let Some(dir) = std::env::args_os().nth(1).map(PathBuf::from) else {
        eprintln!("쓰는 법: cargo run -p pg_tiff --example write_samples -- <폴더>");
        return ExitCode::from(2);
    };
    match run(&dir) {
        Ok(count) => {
            println!("{}: 합성 예시 TIFF {count}개를 썼습니다.", dir.display());
            ExitCode::SUCCESS
        }
        Err(message) => {
            eprintln!("실패: {message}");
            ExitCode::FAILURE
        }
    }
}

/// 쓰는 예시들: 기본 예시(3072x2188)의 여러 화소 형식과, 작은 크기 몇 가지.
fn specs() -> Vec<SampleSpec> {
    let base = SampleSpec::default();
    vec![
        base,
        SampleSpec {
            case: SampleCase::Case2,
            ..base
        },
        SampleSpec {
            palette: false,
            ..base
        },
        SampleSpec {
            bits: 16,
            palette: false,
            ..base
        },
        SampleSpec {
            case: SampleCase::Case2,
            width: 1536,
            height: 1094,
            with_databar: false,
            bits: 16,
            palette: false,
        },
        SampleSpec {
            width: 768,
            height: 547,
            with_databar: false,
            ..base
        },
        SampleSpec {
            case: SampleCase::Case2,
            width: 256,
            height: 192,
            ..base
        },
    ]
}

fn stem(spec: &SampleSpec) -> String {
    let case = match spec.case {
        SampleCase::Case1 => 1,
        SampleCase::Case2 => 2,
    };
    let kind = match (spec.bits, spec.palette) {
        (16, _) => "gray16",
        (_, true) => "pal8",
        (_, false) => "gray8",
    };
    let bar = if spec.with_databar { "bar" } else { "nobar" };
    format!(
        "sample_case{case}_{}x{}_{kind}_{bar}",
        spec.width, spec.height
    )
}

fn write(path: &Path, data: &[u8]) -> Result<(), String> {
    std::fs::write(path, data).map_err(|e| format!("{} 를 쓸 수 없습니다: {e}", path.display()))
}

fn run(dir: &Path) -> Result<usize, String> {
    std::fs::create_dir_all(dir)
        .map_err(|e| format!("{} 폴더를 만들 수 없습니다: {e}", dir.display()))?;
    let mut lines = vec![
        "# cargo run -p pg_tiff --example write_samples 가 만든 목록이다.".to_string(),
        "# 한 줄에 파일 하나. 키=값을 | 로 구분한다. bin은 리틀 엔디안 u16 기대 화소다."
            .to_string(),
    ];
    let specs = specs();
    for spec in &specs {
        let spec = spec.normalized();
        let name = stem(&spec);
        let tiff = sample_fei_tiff(&spec);
        if tiff.is_empty() {
            return Err(format!("{name}: 예시 TIFF를 만들지 못했습니다."));
        }
        let image = sample_pixels(&spec);
        let ini = sample_ini(&spec);
        let pixels: Vec<u8> = image.data.iter().flat_map(|v| v.to_le_bytes()).collect();
        write(&dir.join(format!("{name}.tif")), &tiff)?;
        write(&dir.join(format!("{name}.bin")), &pixels)?;
        write(&dir.join(format!("{name}.ini")), ini.as_bytes())?;
        let (case, tilt) = match spec.case {
            SampleCase::Case1 => (1, "0.907571211037051"),
            SampleCase::Case2 => (2, "0"),
        };
        lines.push(format!(
            "file={name}.tif|bin={name}.bin|ini={name}.ini|case={case}|tilt={tilt}|w={}|h={}|bits={}|palette={}|bar={}|rows={}|bytes={}",
            spec.width,
            spec.height,
            spec.bits,
            u8::from(spec.palette),
            spec.databar_height(),
            spec.image_rows(),
            tiff.len()
        ));
        println!("{name}.tif  {}바이트", tiff.len());
    }
    let mut listing = lines.join("\n");
    listing.push('\n');
    write(&dir.join("samples.txt"), listing.as_bytes())?;
    Ok(specs.len())
}
