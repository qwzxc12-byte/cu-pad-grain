//! 읽기 속도를 재고, 다른 구현(Pillow)이 다시 압축한 파일까지 화소가 같은지 보는 개발용 도구.
//! 실행 파일에는 들어가지 않는다.
//!
//! 쓰는 법:
//!
//! ```text
//! cargo run -p pg_tiff --example write_samples -- <폴더>
//! python tools/check_sample_tiff.py <폴더> --recompress
//! cargo run --release -p pg_tiff --example bench_decode -- <폴더> [반복 횟수]
//! ```
//!
//! `<폴더>/samples.txt`에 적힌 예시 TIFF와, `<폴더>/recompressed`에 있는 같은 영상의 LZW·Deflate·PackBits
//! 판을 읽는다. 파일마다 구조 읽기·화소 디코드·회색 변환·8비트 변환·데이터 바 추정·장비 정보 읽기 시간을
//! 여러 번 재어 가운데 값(ms)을 보이고, 디코드한 화소가 기대값(.bin)과 같은지 본다.
//! 하나라도 다르면 실패로 끝난다.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::time::Instant;

use pg_tiff::fei::read_fei;
use pg_tiff::{DEFAULT_HI_PERCENT, DEFAULT_LO_PERCENT, decode_page, estimate_databar, parse};

/// 다시 압축한 파일 이름에 붙는 꼬리표(`tools/check_sample_tiff.py`와 맞춘다).
const VARIANTS: [&str; 5] = ["lzw", "lzw_pred", "deflate", "deflate_pred", "packbits"];

fn main() -> ExitCode {
    let mut args = std::env::args_os().skip(1);
    let Some(dir) = args.next().map(PathBuf::from) else {
        eprintln!(
            "쓰는 법: cargo run --release -p pg_tiff --example bench_decode -- <폴더> [반복 횟수]"
        );
        return ExitCode::from(2);
    };
    let repeat = args
        .next()
        .and_then(|s| s.to_string_lossy().parse::<usize>().ok())
        .filter(|&n| n >= 1)
        .unwrap_or(7);
    match run(&dir, repeat) {
        Ok(true) => ExitCode::SUCCESS,
        Ok(false) => {
            eprintln!("화소가 기대값과 다른 파일이 있습니다.");
            ExitCode::FAILURE
        }
        Err(message) => {
            eprintln!("실패: {message}");
            ExitCode::FAILURE
        }
    }
}

/// `f`를 `repeat`번 돌려 마지막 결과와 걸린 시간의 가운데 값(ms)을 돌려준다.
fn timed<T>(repeat: usize, mut f: impl FnMut() -> T) -> (T, f64) {
    let mut once = || {
        let start = Instant::now();
        let value = f();
        (value, start.elapsed().as_secs_f64() * 1000.0)
    };
    let (mut last, first_ms) = once();
    let mut times = vec![first_ms];
    for _ in 1..repeat {
        let (value, ms) = once();
        last = value;
        times.push(ms);
    }
    times.sort_by(f64::total_cmp);
    (last, times[times.len() / 2])
}

fn read_listing(dir: &Path) -> Result<Vec<BTreeMap<String, String>>, String> {
    let path = dir.join("samples.txt");
    let text = std::fs::read_to_string(&path).map_err(|e| {
        format!(
            "{} 를 읽을 수 없습니다(먼저 write_samples를 돌려 주세요): {e}",
            path.display()
        )
    })?;
    let mut rows = Vec::new();
    for line in text.lines() {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let mut fields = BTreeMap::new();
        for part in line.split('|') {
            if let Some((key, value)) = part.split_once('=') {
                fields.insert(key.to_string(), value.to_string());
            }
        }
        rows.push(fields);
    }
    Ok(rows)
}

fn read_expected(path: &Path) -> Result<Vec<u16>, String> {
    let bytes =
        std::fs::read(path).map_err(|e| format!("{} 를 읽을 수 없습니다: {e}", path.display()))?;
    Ok(bytes
        .as_chunks::<2>()
        .0
        .iter()
        .map(|&pair| u16::from_le_bytes(pair))
        .collect())
}

fn run(dir: &Path, repeat: usize) -> Result<bool, String> {
    let rows = read_listing(dir)?;
    println!("반복 {repeat}회의 가운데 값(ms). MP/s는 화소 디코드 속도(백만 화소/초).");
    println!(
        "{:<52} {:>8} {:>8} {:>9} {:>7} {:>8} {:>8} {:>9} {:>9}  화소",
        "파일", "MB", "구조", "디코드", "MP/s", "회색", "8비트", "데이터바", "장비정보"
    );
    let mut all_match = true;
    let mut files = 0;
    for row in &rows {
        let (Some(file), Some(bin)) = (row.get("file"), row.get("bin")) else {
            continue;
        };
        let expected = read_expected(&dir.join(bin))?;
        let stem = file.trim_end_matches(".tif");
        let mut candidates = vec![dir.join(file)];
        for variant in VARIANTS {
            let path = dir
                .join("recompressed")
                .join(format!("{stem}_{variant}.tif"));
            if path.is_file() {
                candidates.push(path);
            }
        }
        for path in candidates {
            files += 1;
            all_match &= measure(&path, &expected, repeat)?;
        }
    }
    println!("파일 {files}개를 읽었습니다.");
    Ok(all_match)
}

fn measure(path: &Path, expected: &[u16], repeat: usize) -> Result<bool, String> {
    let name = path
        .file_name()
        .map(|n| n.to_string_lossy().to_string())
        .unwrap_or_default();
    let bytes =
        std::fs::read(path).map_err(|e| format!("{} 를 읽을 수 없습니다: {e}", path.display()))?;
    let (parsed, parse_ms) = timed(repeat, || parse(&bytes));
    let file = parsed.map_err(|e| format!("{name}: 구조를 읽지 못했습니다: {e}"))?;
    let main = file.main_page_index();
    let (decoded, decode_ms) = timed(repeat, || decode_page(&bytes, &file, main));
    let raster = decoded.map_err(|e| format!("{name}: 화소를 읽지 못했습니다: {e}"))?;
    let (gray, gray_ms) = timed(repeat, || raster.to_gray());
    let (windowed, window_ms) = timed(repeat, || {
        raster.to_u8_percentile(DEFAULT_LO_PERCENT, DEFAULT_HI_PERCENT)
    });
    let (bar, bar_ms) = timed(repeat, || estimate_databar(&windowed.image));
    let (info, fei_ms) = timed(repeat, || read_fei(&file));

    let same = gray.data == expected;
    let megapixels = raster.pixel_count() as f64 / 1.0e6;
    let rate = if decode_ms > 0.0 {
        megapixels / (decode_ms / 1000.0)
    } else {
        f64::INFINITY
    };
    println!(
        "{:<52} {:>8.2} {:>8.3} {:>9.2} {:>7.0} {:>8.2} {:>8.2} {:>9.2} {:>9.3}  {}",
        name,
        bytes.len() as f64 / 1.0e6,
        parse_ms,
        decode_ms,
        rate,
        gray_ms,
        window_ms,
        bar_ms,
        fei_ms,
        if same { "일치" } else { "다름" }
    );
    println!(
        "    {} · CASE 추정: {} · 데이터 바: {}",
        file.structure_line(),
        info.case.guess.label(),
        match &bar {
            Some(b) => format!("{}행부터 {}행", b.top_row, b.height),
            None => "없음".to_string(),
        }
    );
    Ok(same)
}
