//! 사전 설정 x 모습 x 배치 x CASE 조합의 합성 이미지를 파일로 쓴다.
//! 보통 사전 설정에는 절연막이 중간 회색인 변형(`_midgray`)도 더한다.
//!
//! 쓰는 법: `cargo run -p pg_synth --release --example gallery -- <출력 폴더> [폭 높이 [씨앗]]`
//!
//! 조합마다 파일 세 개를 쓴다. 이름은 `<사전 설정>_<모습>_<배치>_<CASE>`다.
//! - `<이름>.pgm`: 영상(P5, 8비트 회색)
//! - `<이름>_labels.ppm`: 답의 grain 번호 지도에 색을 입힌 것(P6). 구멍은 흰색이다.
//! - `<이름>_overlay.ppm`: 영상 위에 pad 윤곽(초록), 접합선·윗면 직선(빨강), 실제 접합면(주황),
//!   옆벽(노랑), 접합면을 넘은 구간(하늘색), 구멍(자홍)을 그린 것(P6)

use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::time::Instant;

use pg_synth::{Case, Layout, Look, Preset, SynthImage, SynthSpec, generate};

fn write_pgm(path: &Path, w: usize, h: usize, data: &[u8]) -> std::io::Result<()> {
    let mut f = fs::File::create(path)?;
    write!(f, "P5\n{w} {h}\n255\n")?;
    f.write_all(data)
}

fn write_ppm(path: &Path, w: usize, h: usize, rgb: &[u8]) -> std::io::Result<()> {
    let mut f = fs::File::create(path)?;
    write!(f, "P6\n{w} {h}\n255\n")?;
    f.write_all(rgb)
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

struct Canvas {
    w: usize,
    h: usize,
    rgb: Vec<u8>,
}

impl Canvas {
    fn put(&mut self, x: i64, y: i64, color: [u8; 3]) {
        if x >= 0 && y >= 0 && (x as usize) < self.w && (y as usize) < self.h {
            let i = 3 * (y as usize * self.w + x as usize);
            self.rgb[i..i + 3].copy_from_slice(&color);
        }
    }

    /// 화소 가장자리 좌표계의 선분을 그린다.
    fn line(&mut self, a: (f64, f64), b: (f64, f64), color: [u8; 3]) {
        let steps = ((b.0 - a.0).abs().max((b.1 - a.1).abs()).ceil() as usize).clamp(1, 100_000);
        for k in 0..=steps {
            let t = k as f64 / steps as f64;
            let x = a.0 + (b.0 - a.0) * t;
            let y = a.1 + (b.1 - a.1) * t;
            self.put(x.floor() as i64, y.floor() as i64, color);
        }
    }

    fn polygon(&mut self, pts: &[(f64, f64)], color: [u8; 3]) {
        for k in 0..pts.len() {
            self.line(pts[k], pts[(k + 1) % pts.len()], color);
        }
    }
}

fn overlay(out: &SynthImage) -> Vec<u8> {
    let t = &out.truth;
    let (w, h) = (out.gray8.w, out.gray8.h);
    let mut canvas = Canvas {
        w,
        h,
        rgb: out.gray8.data.iter().flat_map(|&v| [v, v, v]).collect(),
    };
    for (i, &v) in t.void_mask.data.iter().enumerate() {
        if v != 0 {
            canvas.rgb[3 * i..3 * i + 3].copy_from_slice(&[255, 0, 255]);
        }
    }
    canvas.polygon(&t.cu_outline, [0, 220, 0]);
    for s in &t.sidewalls {
        canvas.line(s.near, s.far, [255, 220, 0]);
    }
    if let Some(iface) = &t.bond_interface_px {
        for (x, &y) in iface.iter().enumerate() {
            if x % 4 >= 2 {
                canvas.put(x as i64, y.floor() as i64, [255, 140, 0]);
            }
        }
    }
    if let Some(line) = t.bond_line.or(t.surface_line) {
        // 선은 띄엄띄엄 그려서 아래 영상이 보이게 한다.
        for x in 0..w {
            if x % 4 < 2 {
                let y = line.y_at(x as f64 + 0.5);
                canvas.put(x as i64, y.floor() as i64, [255, 40, 40]);
            }
        }
        for b in &t.bridges {
            let (x0, x1) = (b.x_start_px.min(b.x_end_px), b.x_start_px.max(b.x_end_px));
            let mut x = x0;
            while x <= x1 {
                let y = line.y_at(x).floor() as i64;
                canvas.put(x.floor() as i64, y - 1, [0, 220, 255]);
                canvas.put(x.floor() as i64, y, [0, 220, 255]);
                x += 1.0;
            }
        }
    }
    canvas.rgb
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let Some(dir) = args.first() else {
        eprintln!("쓰는 법: gallery <출력 폴더> [폭 높이 [씨앗]]");
        std::process::exit(2);
    };
    let width: usize = args.get(1).and_then(|s| s.parse().ok()).unwrap_or(1536);
    let height: usize = args.get(2).and_then(|s| s.parse().ok()).unwrap_or(1024);
    let seed: u64 = args.get(3).and_then(|s| s.parse().ok()).unwrap_or(2026);
    let dir = PathBuf::from(dir);
    if let Err(e) = fs::create_dir_all(&dir) {
        eprintln!("출력 폴더를 만들 수 없습니다: {e}");
        std::process::exit(1);
    }

    let mut jobs: Vec<(String, SynthSpec)> = Vec::new();
    for preset in Preset::all() {
        for look in Look::all() {
            for (layout, layout_name) in [(Layout::Single, "single"), (Layout::Bonded, "bonded")] {
                for (case, case_name) in [(Case::Case1, "case1"), (Case::Case2, "case2")] {
                    let mut spec = SynthSpec::preset_with_look(
                        preset, look, layout, case, seed, width, height,
                    );
                    spec.databar_px = height * 79 / 1024;
                    let name = format!(
                        "{}_{}_{}_{}",
                        preset.name(),
                        look.name(),
                        layout_name,
                        case_name
                    );
                    if preset == Preset::Normal && look == Look::Equiaxed && case == Case::Case1 {
                        let mut gray = spec.clone();
                        gray.use_mid_gray_dielectric();
                        jobs.push((format!("{name}_midgray"), gray));
                    }
                    jobs.push((name, spec));
                }
            }
        }
    }

    for (name, spec) in jobs {
        let started = Instant::now();
        let out = match generate(&spec) {
            Ok(out) => out,
            Err(e) => {
                eprintln!("{name}: 만들지 못했습니다: {e}");
                continue;
            }
        };
        let secs = started.elapsed().as_secs_f64();
        let (w, h) = (out.gray8.w, out.gray8.h);
        let labels: Vec<u8> = out
            .truth
            .labels
            .data
            .iter()
            .zip(out.truth.void_mask.data.iter())
            .flat_map(|(&l, &v)| {
                if v != 0 {
                    [255, 255, 255]
                } else {
                    label_color(l)
                }
            })
            .collect();
        let result = write_pgm(&dir.join(format!("{name}.pgm")), w, h, &out.gray8.data)
            .and_then(|_| write_ppm(&dir.join(format!("{name}_labels.ppm")), w, h, &labels))
            .and_then(|_| {
                write_ppm(
                    &dir.join(format!("{name}_overlay.ppm")),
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
            "{name}: {w}x{h}, {:.2} nm/px, grain {}개, 이웃 쌍 {}개, 최소 밝기 차 {:.1} DN, BIF 설계 {:.3}, 넘김 {}개, 구멍 {}개, 커튼 {}개, 노출 x{:.3}{:+.1}, {:.2}초",
            t.px_w_nm,
            t.grains.len(),
            t.neighbor_pairs.len(),
            t.min_visible_diff_dn,
            t.bif_designed,
            t.bridges.len(),
            t.voids.len(),
            t.curtains.len(),
            t.exposure_gain,
            t.exposure_offset_dn,
            secs
        );
    }
}
