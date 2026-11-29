//! pg_enc 개발용 도구. `tools/check_enc.py`가 불러 쓰며, 사용자에게 전달하는 실행 파일에는 들어가지 않는다.
//!
//! 사용법(인자는 모두 순서대로 적는다):
//!
//! ```text
//! enc_tool deflate <store|fast|default|best> <입력> <출력>
//! enc_tool zlib    <store|fast|default|best> <입력> <출력>
//! enc_tool png <gray8|ga8|rgb8|rgba8|gray16> <가로> <세로> <입력.raw> <출력.png> <수준> <필터>
//!          gray16의 입력은 little-endian u16이다. 필터: none|sub|up|average|paeth|adaptive
//! enc_tool png-indexed <가로> <세로> <색인.raw> <팔레트.raw(색마다 RGB 3바이트)> <투명도.raw 또는 -> <출력.png> <수준>
//! enc_tool jpeg-gray <가로> <세로> <입력.raw> <품질> <출력.jpg>
//! enc_tool jpeg-rgb  <가로> <세로> <입력.raw> <품질> <444|420> <출력.jpg>
//! enc_tool zip <목록.txt> <출력.zip>
//!          목록의 한 줄: <stored|deflate><탭><ZIP 안 이름><탭><내용 파일 경로>  (UTF-8)
//! enc_tool zip-many <개수> <출력.zip>      이름과 내용을 스스로 만든 항목을 개수만큼 넣는다
//! enc_tool synth <photo|mask|mask-sparse|overlay|text|xml|random> <가로 또는 바이트 수> <세로(글·난수는 0)> <시드> <출력>
//!          mask는 grain 크기가 약 96화소, mask-sparse는 약 256화소인 경계 마스크(값 0·1)다
//! enc_tool time <수준> <입력> <횟수>        zlib 압축을 여러 번 해서 "가장 빠른 밀리초 크기"를 출력한다
//! enc_tool bench [quick]                   속도와 크기를 재서 출력한다
//! ```

#[path = "../tests/common/synth.rs"]
mod synth;

use std::process::ExitCode;
use std::time::Instant;

use pg_enc::deflate::{Level, deflate_raw, zlib_compress};
use pg_enc::jpeg::{Subsampling, encode_gray_jpeg, encode_rgb_jpeg};
use pg_enc::png::{self, PngFilter, PngOptions};
use pg_enc::zip::{ZipMethod, ZipWriter};

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match run(&args) {
        Ok(()) => ExitCode::SUCCESS,
        Err(message) => {
            eprintln!("오류: {message}");
            ExitCode::FAILURE
        }
    }
}

fn run(args: &[String]) -> Result<(), String> {
    let command = args.first().map(String::as_str).unwrap_or("");
    let rest = args.get(1..).unwrap_or(&[]);
    match command {
        "deflate" | "zlib" => {
            let [level, input, output] = take::<3>(rest)?;
            let level = parse_level(level)?;
            let data = read(input)?;
            let packed = if command == "zlib" {
                zlib_compress(&data, level)
            } else {
                deflate_raw(&data, level)
            };
            write(output, &packed)
        }
        "png" => {
            let [kind, w, h, input, output, level, filter] = take::<7>(rest)?;
            let (w, h) = (parse_u32(w)?, parse_u32(h)?);
            let opt = PngOptions {
                level: parse_level(level)?,
                filter: parse_filter(filter)?,
            };
            let data = read(input)?;
            let encoded = match kind {
                "gray8" => png::encode_gray8(w, h, &data, &opt),
                "ga8" => png::encode_gray_alpha8(w, h, &data, &opt),
                "rgb8" => png::encode_rgb8(w, h, &data, &opt),
                "rgba8" => png::encode_rgba8(w, h, &data, &opt),
                "gray16" => {
                    if !data.len().is_multiple_of(2) {
                        return Err("gray16 입력의 바이트 수가 홀수입니다.".to_string());
                    }
                    let samples: Vec<u16> = data
                        .as_chunks::<2>()
                        .0
                        .iter()
                        .map(|p| u16::from_le_bytes(*p))
                        .collect();
                    png::encode_gray16(w, h, &samples, &opt)
                }
                other => return Err(format!("모르는 PNG 종류입니다: {other}")),
            };
            write(output, &encoded.map_err(|e| e.to_string())?)
        }
        "png-indexed" => {
            let [w, h, input, palette, alpha, output, level] = take::<7>(rest)?;
            let (w, h) = (parse_u32(w)?, parse_u32(h)?);
            let opt = PngOptions {
                level: parse_level(level)?,
                filter: PngFilter::None,
            };
            let indices = read(input)?;
            let palette_bytes = read(palette)?;
            if !palette_bytes.len().is_multiple_of(3) {
                return Err("팔레트 파일의 바이트 수가 3의 배수가 아닙니다.".to_string());
            }
            let colors: Vec<[u8; 3]> = palette_bytes.as_chunks::<3>().0.to_vec();
            let alpha = if alpha == "-" {
                Vec::new()
            } else {
                read(alpha)?
            };
            let encoded = png::encode_indexed(w, h, &indices, &colors, &alpha, &opt);
            write(output, &encoded.map_err(|e| e.to_string())?)
        }
        "jpeg-gray" => {
            let [w, h, input, quality, output] = take::<5>(rest)?;
            let data = read(input)?;
            let encoded =
                encode_gray_jpeg(parse_u32(w)?, parse_u32(h)?, &data, parse_quality(quality)?);
            write(output, &encoded.map_err(|e| e.to_string())?)
        }
        "jpeg-rgb" => {
            let [w, h, input, quality, sampling, output] = take::<6>(rest)?;
            let sampling = match sampling {
                "444" => Subsampling::S444,
                "420" => Subsampling::S420,
                other => return Err(format!("모르는 색차 표본 방식입니다: {other}")),
            };
            let data = read(input)?;
            let encoded = encode_rgb_jpeg(
                parse_u32(w)?,
                parse_u32(h)?,
                &data,
                parse_quality(quality)?,
                sampling,
            );
            write(output, &encoded.map_err(|e| e.to_string())?)
        }
        "zip" => {
            let [list, output] = take::<2>(rest)?;
            let text = String::from_utf8(read(list)?)
                .map_err(|_| "목록 파일이 UTF-8이 아닙니다.".to_string())?;
            let mut zip = ZipWriter::new();
            for line in text.lines().filter(|l| !l.is_empty()) {
                let mut parts = line.splitn(3, '\t');
                let (Some(method), Some(name), Some(path)) =
                    (parts.next(), parts.next(), parts.next())
                else {
                    return Err(format!("목록의 줄을 읽을 수 없습니다: {line}"));
                };
                let method = match method {
                    "stored" => ZipMethod::Stored,
                    "deflate" => ZipMethod::Deflate,
                    other => return Err(format!("모르는 ZIP 방식입니다: {other}")),
                };
                zip.add(name, &read(path)?, method)
                    .map_err(|e| e.to_string())?;
            }
            write(output, &zip.finish().map_err(|e| e.to_string())?)
        }
        "zip-many" => {
            let [count, output] = take::<2>(rest)?;
            let count = parse_u32(count)?;
            let mut zip = ZipWriter::new();
            for i in 0..count {
                let name = format!("항목/{:05}/{i:05}.txt", i / 1000);
                let body = format!("항목 {i}의 내용\n");
                let method = if i.is_multiple_of(2) {
                    ZipMethod::Deflate
                } else {
                    ZipMethod::Stored
                };
                zip.add(&name, body.as_bytes(), method)
                    .map_err(|e| e.to_string())?;
            }
            write(output, &zip.finish().map_err(|e| e.to_string())?)
        }
        "synth" => {
            let [kind, a, b, seed, output] = take::<5>(rest)?;
            let a = parse_u32(a)? as usize;
            let b = parse_u32(b)? as usize;
            let seed = seed
                .parse::<u64>()
                .map_err(|_| format!("시드를 읽을 수 없습니다: {seed}"))?;
            let data = match kind {
                "photo" => synth::photo(a, b, seed),
                "mask" => synth::boundary_mask(a, b, 96, seed),
                "mask-sparse" => synth::boundary_mask(a, b, 256, seed),
                "overlay" => synth::overlay_rgb(a, b, seed),
                "text" => synth::report_text(a, seed),
                "xml" => synth::sheet_xml(a, seed),
                "random" => synth::Rng::new(seed).bytes(a),
                other => return Err(format!("모르는 합성 자료 종류입니다: {other}")),
            };
            write(output, &data)
        }
        "time" => {
            let [level, input, runs] = take::<3>(rest)?;
            let level = parse_level(level)?;
            let data = read(input)?;
            let (ms, packed) = best_of(parse_u32(runs)? as usize, || zlib_compress(&data, level));
            println!("{ms:.2} {}", packed.len());
            Ok(())
        }
        "bench" => {
            bench(rest.first().map(String::as_str) == Some("quick"));
            Ok(())
        }
        _ => Err(
            "명령을 알 수 없습니다. 쓸 수 있는 명령: deflate, zlib, png, png-indexed, jpeg-gray, \
             jpeg-rgb, zip, zip-many, synth, bench"
                .to_string(),
        ),
    }
}

/// 인자를 꼭 N개 받는다.
fn take<const N: usize>(args: &[String]) -> Result<[&str; N], String> {
    if args.len() != N {
        return Err(format!(
            "인자가 {N}개 있어야 하는데 {}개를 받았습니다.",
            args.len()
        ));
    }
    let mut out = [""; N];
    for (slot, arg) in out.iter_mut().zip(args) {
        *slot = arg.as_str();
    }
    Ok(out)
}

fn read(path: &str) -> Result<Vec<u8>, String> {
    std::fs::read(path).map_err(|e| format!("파일을 읽을 수 없습니다: {path} ({e})"))
}

fn write(path: &str, data: &[u8]) -> Result<(), String> {
    std::fs::write(path, data).map_err(|e| format!("파일을 쓸 수 없습니다: {path} ({e})"))
}

fn parse_u32(text: &str) -> Result<u32, String> {
    text.parse::<u32>()
        .map_err(|_| format!("숫자를 읽을 수 없습니다: {text}"))
}

fn parse_quality(text: &str) -> Result<u8, String> {
    text.parse::<u8>()
        .map_err(|_| format!("품질을 읽을 수 없습니다: {text}"))
}

fn parse_level(text: &str) -> Result<Level, String> {
    match text {
        "store" => Ok(Level::Store),
        "fast" => Ok(Level::Fast),
        "default" => Ok(Level::Default),
        "best" => Ok(Level::Best),
        other => Err(format!("모르는 압축 수준입니다: {other}")),
    }
}

fn parse_filter(text: &str) -> Result<PngFilter, String> {
    match text {
        "none" => Ok(PngFilter::None),
        "sub" => Ok(PngFilter::Sub),
        "up" => Ok(PngFilter::Up),
        "average" => Ok(PngFilter::Average),
        "paeth" => Ok(PngFilter::Paeth),
        "adaptive" => Ok(PngFilter::Adaptive),
        other => Err(format!("모르는 PNG 필터입니다: {other}")),
    }
}

// ---------------------------------------------------------------------------
// 속도·크기 재기
// ---------------------------------------------------------------------------

/// 여러 번 돌려 가장 빠른 시간(밀리초)과 마지막 결과를 돌려준다.
fn best_of<T>(runs: usize, mut f: impl FnMut() -> T) -> (f64, T) {
    let mut best = f64::INFINITY;
    let mut last = None;
    for _ in 0..runs.max(1) {
        let start = Instant::now();
        let value = f();
        best = best.min(start.elapsed().as_secs_f64() * 1000.0);
        last = Some(value);
    }
    match last {
        Some(value) => (best, value),
        None => unreachable!("한 번 이상 돈다"),
    }
}

/// 무압축(Store)으로 만든 PNG에서 필터를 거친 자료를 꺼낸다(무압축 블록의 머리 5바이트만 건너뛰면 된다).
fn filtered_bytes_of_stored_png(png_bytes: &[u8]) -> Vec<u8> {
    // IDAT 청크들을 이어 zlib 스트림을 만든다.
    let mut z = Vec::new();
    let mut at = 8;
    while at + 12 <= png_bytes.len() {
        let len = u32::from_be_bytes([
            png_bytes[at],
            png_bytes[at + 1],
            png_bytes[at + 2],
            png_bytes[at + 3],
        ]) as usize;
        let kind = &png_bytes[at + 4..at + 8];
        if at + 12 + len > png_bytes.len() {
            break;
        }
        if kind == b"IDAT" {
            z.extend_from_slice(&png_bytes[at + 8..at + 8 + len]);
        }
        at += 12 + len;
    }
    let mut out = Vec::new();
    let mut at = 2;
    while at + 5 <= z.len() {
        let last = z[at] & 1 != 0;
        let len = usize::from(u16::from_le_bytes([z[at + 1], z[at + 2]]));
        at += 5;
        if at + len > z.len() {
            break;
        }
        out.extend_from_slice(&z[at..at + len]);
        at += len;
        if last {
            break;
        }
    }
    out
}

fn bench(quick: bool) {
    let runs = if quick { 2 } else { 7 };
    let (w, h) = if quick {
        (1536usize, 1024usize)
    } else {
        (3072usize, 2048usize)
    };
    let text_len = if quick { 1_500_000 } else { 6_000_000 };
    println!("측정 조건: 가장 빠른 값(각 {runs}번 가운데), 영상 {w}x{h}, 글 {text_len}바이트");

    let photo = synth::photo(w, h, 20_261_127);
    let mask = synth::boundary_mask(w, h, 96, 20_261_127);
    let sparse_mask = synth::boundary_mask(w, h, 256, 20_261_127);
    let overlay = synth::overlay_rgb(w, h, 20_261_127);
    let (w32, h32) = (w as u32, h as u32);

    println!("\n[PNG 8비트 회색 사진류, 원본 {} 바이트]", photo.len());
    for (name, level) in [
        ("store", Level::Store),
        ("fast", Level::Fast),
        ("default", Level::Default),
        ("best", Level::Best),
    ] {
        if quick && level == Level::Best {
            continue;
        }
        let opt = PngOptions {
            level,
            filter: PngFilter::Adaptive,
        };
        let (ms, out) = best_of(runs, || png::encode_gray8(w32, h32, &photo, &opt));
        let size = out.map(|o| o.len()).unwrap_or(0);
        println!("  수준 {name:8} 필터 adaptive: {ms:9.1} ms, {size:9} 바이트");
    }
    for (name, filter) in [
        ("none", PngFilter::None),
        ("sub", PngFilter::Sub),
        ("up", PngFilter::Up),
        ("average", PngFilter::Average),
        ("paeth", PngFilter::Paeth),
    ] {
        let opt = PngOptions {
            level: Level::Fast,
            filter,
        };
        let (ms, out) = best_of(runs, || png::encode_gray8(w32, h32, &photo, &opt));
        let size = out.map(|o| o.len()).unwrap_or(0);
        println!("  수준 fast     필터 {name:8}: {ms:9.1} ms, {size:9} 바이트");
    }

    let stored = png::encode_gray8(
        w32,
        h32,
        &photo,
        &PngOptions {
            level: Level::Store,
            filter: PngFilter::Adaptive,
        },
    )
    .unwrap_or_default();
    let filtered = filtered_bytes_of_stored_png(&stored);
    println!(
        "\n[deflate: 회색 사진의 PNG 필터 출력 {} 바이트]",
        filtered.len()
    );
    for (name, level) in [
        ("fast", Level::Fast),
        ("default", Level::Default),
        ("best", Level::Best),
    ] {
        if quick && level == Level::Best {
            continue;
        }
        let (ms, out) = best_of(runs, || zlib_compress(&filtered, level));
        println!("  수준 {name:8}: {ms:9.1} ms, {:9} 바이트", out.len());
    }

    println!("\n[JPEG 8비트 회색 사진류]");
    for quality in [30u8, 75, 90, 100] {
        let (ms, out) = best_of(runs, || encode_gray_jpeg(w32, h32, &photo, quality));
        let size = out.map(|o| o.len()).unwrap_or(0);
        println!("  품질 {quality:3}: {ms:9.1} ms, {size:9} 바이트");
    }
    println!("[JPEG RGB 겹침 그림]");
    for (name, sampling) in [("4:4:4", Subsampling::S444), ("4:2:0", Subsampling::S420)] {
        let (ms, out) = best_of(runs, || encode_rgb_jpeg(w32, h32, &overlay, 85, sampling));
        let size = out.map(|o| o.len()).unwrap_or(0);
        println!("  품질  85 {name}: {ms:9.1} ms, {size:9} 바이트");
    }

    let palette = [[0u8, 0, 0], [255, 0, 0]];
    for (title, pixels) in [
        ("grain 약 96화소", &mask),
        ("grain 약 256화소", &sparse_mask),
    ] {
        let boundary = pixels.iter().filter(|&&m| m != 0).count();
        println!("\n[PNG 색인 1비트 경계 마스크 {w}x{h}, {title}, 경계 화소 {boundary}개]");
        for (name, level) in [
            ("fast", Level::Fast),
            ("default", Level::Default),
            ("best", Level::Best),
        ] {
            let opt = PngOptions {
                level,
                filter: PngFilter::None,
            };
            let (ms, out) = best_of(runs, || {
                png::encode_indexed(w32, h32, pixels, &palette, &[0], &opt)
            });
            let size = out.map(|o| o.len()).unwrap_or(0);
            println!("  수준 {name:8}: {ms:9.1} ms, {size:9} 바이트");
        }
    }

    for (title, data) in [
        ("보고서 글", synth::report_text(text_len, 7)),
        ("시트 XML", synth::sheet_xml(text_len, 7)),
        ("난수", synth::Rng::new(7).bytes(text_len)),
        ("같은 바이트", vec![0x41u8; text_len]),
    ] {
        println!("\n[deflate: {title} {} 바이트]", data.len());
        for (name, level) in [
            ("store", Level::Store),
            ("fast", Level::Fast),
            ("default", Level::Default),
            ("best", Level::Best),
        ] {
            let (ms, out) = best_of(runs, || deflate_raw(&data, level));
            println!(
                "  수준 {name:8}: {ms:9.1} ms, {:9} 바이트 ({:.2}%)",
                out.len(),
                out.len() as f64 * 100.0 / data.len().max(1) as f64
            );
        }
    }
}
