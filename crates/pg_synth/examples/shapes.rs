//! 실제 대상 모양 네 가지(CASE 1 십자 접합, CASE 2 직사각형·사다리꼴·T자)의 견본을 파일로 쓴다.
//!
//! 쓰는 법: `cargo run -p pg_synth --release --example shapes -- <출력 폴더> [폭 높이 [씨앗 [사전 설정 [모습]]]]`
//! (사전 설정: clean|normal|degraded, 모습: equiaxed|nanotwin|columnar. 기본은 normal, equiaxed)
//!
//! 모양마다 파일 세 개를 쓴다. 이름은 `<모양>`이다.
//! - `<모양>.pgm`: 영상(P5, 8비트 회색)
//! - `<모양>_labels.ppm`: 답의 grain 번호 지도에 색을 입힌 것(P6). Cu가 아닌 곳은 검정이다.
//! - `<모양>_overlay.ppm`: 영상 위에 답의 Cu 윤곽(초록)과 접합선·윗면 직선(빨강)을 그린 것(P6)

use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};

use pg_synth::{Look, Preset, Shape, SynthImage, SynthSpec, generate};

fn write_pnm(path: &Path, magic: &str, w: usize, h: usize, data: &[u8]) -> std::io::Result<()> {
    let mut f = fs::File::create(path)?;
    write!(f, "{magic}\n{w} {h}\n255\n")?;
    f.write_all(data)
}

/// 번호마다 다른 색(번호 0은 검정).
fn label_color(label: u32) -> [u8; 3] {
    if label == 0 {
        return [0, 0, 0];
    }
    let mut z = (label as u64).wrapping_mul(0x9E37_79B9_7F4A_7C15);
    z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    z ^= z >> 27;
    [
        70 + (z & 0x7f) as u8,
        70 + ((z >> 8) & 0x7f) as u8,
        70 + ((z >> 16) & 0x7f) as u8,
    ]
}

fn put(rgb: &mut [u8], w: usize, h: usize, x: i64, y: i64, c: [u8; 3]) {
    if x >= 0 && y >= 0 && (x as usize) < w && (y as usize) < h {
        let i = 3 * (y as usize * w + x as usize);
        rgb[i..i + 3].copy_from_slice(&c);
    }
}

fn overlay(out: &SynthImage) -> Vec<u8> {
    let t = &out.truth;
    let (w, h) = (out.gray8.w, out.gray8.h);
    let mut rgb: Vec<u8> = out.gray8.data.iter().flat_map(|&v| [v, v, v]).collect();
    let n = t.cu_outline.len();
    for k in 0..n {
        let a = t.cu_outline[k];
        let b = t.cu_outline[(k + 1) % n];
        let steps = ((b.0 - a.0).abs().max((b.1 - a.1).abs()).ceil() as usize).clamp(1, 100_000);
        for s in 0..=steps {
            let f = s as f64 / steps as f64;
            let x = a.0 + (b.0 - a.0) * f;
            let y = a.1 + (b.1 - a.1) * f;
            put(
                &mut rgb,
                w,
                h,
                x.floor() as i64,
                y.floor() as i64,
                [0, 220, 0],
            );
        }
    }
    if let Some(line) = t.bond_line.or(t.surface_line) {
        for x in 0..w {
            if x % 4 < 2 {
                let y = line.y_at(x as f64 + 0.5);
                put(&mut rgb, w, h, x as i64, y.floor() as i64, [255, 40, 40]);
            }
        }
    }
    rgb
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let Some(dir) = args.first() else {
        eprintln!("쓰는 법: shapes <출력 폴더> [폭 높이 [씨앗 [사전 설정 [모습]]]]");
        std::process::exit(2);
    };
    let width: usize = args.get(1).and_then(|s| s.parse().ok()).unwrap_or(768);
    let height: usize = args.get(2).and_then(|s| s.parse().ok()).unwrap_or(512);
    let seed: u64 = args.get(3).and_then(|s| s.parse().ok()).unwrap_or(2026);
    let preset = match args.get(4).map(String::as_str) {
        Some("clean") => Preset::Clean,
        Some("degraded") => Preset::Degraded,
        _ => Preset::Normal,
    };
    let look = match args.get(5).map(String::as_str) {
        Some("nanotwin") => Look::Nanotwin,
        Some("columnar") => Look::Columnar,
        _ => Look::Equiaxed,
    };
    let dir = PathBuf::from(dir);
    if let Err(e) = fs::create_dir_all(&dir) {
        eprintln!("출력 폴더를 만들 수 없습니다: {e}");
        std::process::exit(1);
    }
    for shape in Shape::all() {
        let spec = SynthSpec::preset_shape(shape, preset, look, seed, width, height);
        let out = match generate(&spec) {
            Ok(out) => out,
            Err(e) => {
                eprintln!("{}: 만들지 못했습니다: {e}", shape.name());
                continue;
            }
        };
        let (w, h) = (out.gray8.w, out.gray8.h);
        let labels: Vec<u8> = out
            .truth
            .labels
            .data
            .iter()
            .flat_map(|&l| label_color(l))
            .collect();
        let name = shape.name();
        let result = write_pnm(
            &dir.join(format!("{name}.pgm")),
            "P5",
            w,
            h,
            &out.gray8.data,
        )
        .and_then(|_| write_pnm(&dir.join(format!("{name}_labels.ppm")), "P6", w, h, &labels))
        .and_then(|_| {
            write_pnm(
                &dir.join(format!("{name}_overlay.ppm")),
                "P6",
                w,
                h,
                &overlay(&out),
            )
        });
        if let Err(e) = result {
            eprintln!("{name}: 파일을 쓰지 못했습니다: {e}");
            continue;
        }
        let t = &out.truth;
        println!(
            "{name}: {:?} {:?}, {w}x{h}, {:.2} nm/px, grain {}개, 윤곽 꼭짓점 {}개",
            t.layout,
            t.case,
            t.px_w_nm,
            t.grains.len(),
            t.cu_outline.len()
        );
    }
}
