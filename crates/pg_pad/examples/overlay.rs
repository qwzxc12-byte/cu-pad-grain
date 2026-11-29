//! 합성 이미지에 찾은 윤곽·접합선·후보점을 겹쳐 그린 PNG를 쓰고, 답과 견준 표를 출력한다.
//!
//! ```text
//! cargo run -p pg_pad --release --example overlay -- <출력 폴더> [묶음] [이름에 들어갈 글자]
//! ```
//! 묶음: `grid`(배치 x CASE x 사전 설정 x 시드), `var`(변형), `size`(다른 영상 크기), `all`(기본).
//! 출력 폴더에 `-`를 주면 그림은 쓰지 않고 표만 출력한다.
//!
//! 그림의 색: 답의 Cu 윤곽 = 파랑, 찾은 윤곽 = 초록(자동)·주황(확인 필요)·빨강(찾지 못함),
//! 접합선 = 자홍(자동)·분홍(확인 필요), 약한 후보 = 보라, 옆벽 후보점 = 노랑(왼쪽)·하늘(오른쪽),
//! 절연막의 가는 선 후보 = 흰 점.

#[path = "../tests/common/mod.rs"]
mod common;

use pg_img::Gray8;
use pg_img::geom::{LineY, Pt};
use pg_pad::{BondStatus, OutlineStatus, PadDetection, PadParams, detect_pad};
use pg_synth::{Case, Layout, Preset, SynthSpec, Truth, generate};

struct Canvas {
    w: usize,
    h: usize,
    rgb: Vec<u8>,
}

impl Canvas {
    fn from_gray(g: &Gray8) -> Canvas {
        let mut rgb = Vec::with_capacity(g.data.len() * 3);
        for &v in &g.data {
            rgb.extend_from_slice(&[v, v, v]);
        }
        Canvas {
            w: g.w,
            h: g.h,
            rgb,
        }
    }

    fn put(&mut self, x: i64, y: i64, c: [u8; 3]) {
        if x >= 0 && y >= 0 && (x as usize) < self.w && (y as usize) < self.h {
            let i = (y as usize * self.w + x as usize) * 3;
            self.rgb[i..i + 3].copy_from_slice(&c);
        }
    }

    fn dot(&mut self, p: Pt, r: i64, c: [u8; 3]) {
        let (cx, cy) = (p.x.floor() as i64, p.y.floor() as i64);
        for dy in -r..=r {
            for dx in -r..=r {
                self.put(cx + dx, cy + dy, c);
            }
        }
    }

    fn line(&mut self, a: Pt, b: Pt, c: [u8; 3]) {
        let n = (a.dist(b).ceil() as usize).clamp(1, 100_000);
        for i in 0..=n {
            let t = i as f64 / n as f64;
            let x = a.x + t * (b.x - a.x);
            let y = a.y + t * (b.y - a.y);
            self.put(x.floor() as i64, y.floor() as i64, c);
        }
    }

    fn polygon(&mut self, pts: &[Pt], c: [u8; 3]) {
        for i in 0..pts.len() {
            self.line(pts[i], pts[(i + 1) % pts.len()], c);
        }
    }

    fn line_y(&mut self, l: &LineY, x0: f64, x1: f64, c: [u8; 3]) {
        self.line(Pt::new(x0, l.y_at(x0)), Pt::new(x1, l.y_at(x1)), c);
    }
}

fn draw(gray: &Gray8, truth: &Truth, det: &PadDetection) -> Vec<u8> {
    let mut cv = Canvas::from_gray(gray);
    let tpts: Vec<Pt> = truth.cu_outline.iter().map(|p| Pt::new(p.0, p.1)).collect();
    cv.polygon(&tpts, [40, 90, 255]);
    for p in &det.debug.left_candidates {
        cv.dot(*p, 1, [255, 230, 0]);
    }
    for p in &det.debug.right_candidates {
        cv.dot(*p, 1, [0, 220, 255]);
    }
    for p in &det.debug.wall_points {
        cv.dot(*p, 1, [255, 40, 40]);
    }
    for (p, _) in det.debug.left_lines.iter().chain(&det.debug.right_lines) {
        cv.dot(*p, 2, [255, 255, 255]);
    }
    let w = gray.w as f64;
    if let Some(l) = &det.bond.weak_candidate {
        cv.line_y(l, 0.0, w, [150, 60, 255]);
    }
    if let Some(l) = &det.bond.line {
        let c = if det.bond.status == BondStatus::Auto {
            [255, 0, 255]
        } else {
            [255, 150, 200]
        };
        cv.line_y(l, 0.0, w, c);
    }
    for p in det.bond.left_points.iter().chain(&det.bond.right_points) {
        cv.dot(*p, 3, [255, 0, 255]);
    }
    let c = match det.outline_status {
        OutlineStatus::Auto => [0, 255, 0],
        OutlineStatus::NeedsConfirm => [255, 160, 0],
        OutlineStatus::NotFound => [255, 0, 0],
    };
    cv.polygon(&det.outline.pts, c);
    for p in &det.outline.pts {
        cv.dot(*p, 3, c);
    }
    pg_enc::png::encode_rgb8(gray.w as u32, gray.h as u32, &cv.rgb, &Default::default())
        .unwrap_or_default()
}

fn file_name(name: &str) -> String {
    name.chars()
        .map(|c| {
            if c.is_alphanumeric() || c == '-' {
                c
            } else {
                '_'
            }
        })
        .collect()
}

fn run_one(name: &str, spec: &SynthSpec, out: Option<&str>) -> String {
    let img = match generate(spec) {
        Ok(i) => i,
        Err(e) => return format!("| {name} | 만들지 못함: {e} |"),
    };
    let t0 = std::time::Instant::now();
    let det = detect_pad(&img.gray8, &PadParams::default(), None);
    let ms = t0.elapsed().as_secs_f64() * 1000.0;
    let m = common::evaluate(&det, &img.truth);
    if let Some(dir) = out {
        let png = draw(&img.gray8, &img.truth, &det);
        let path = format!("{dir}/{}.png", file_name(name));
        if let Err(e) = std::fs::write(&path, png) {
            eprintln!("{path}: {e}");
        }
    }
    let mut line = common::row(name, &det, &m);
    line.push_str(&format!(" {ms:.0}ms |"));
    let all: Vec<&String> = det
        .reasons
        .iter()
        .chain(&det.bond.reasons)
        .chain(&det.kind_reasons)
        .collect();
    if std::env::var("PAD_REASONS").is_ok() {
        for r in all {
            line.push_str(&format!("\n    - {r}"));
        }
        for wl in &det.walls {
            line.push_str(&format!(
                "\n    - 벽 {:?} {:?}: y {:.1}..{:.1} x {:.2}..{:.2} 기울기 {:.4} {:?} 대비 {:.1} barrier {:?} 점 {}/{} rms {:.2}",
                wl.side,
                wl.part,
                wl.y_start,
                wl.y_end,
                wl.x_at(wl.y_start),
                wl.x_at(wl.y_end),
                wl.slope,
                wl.method,
                wl.contrast_dn,
                wl.barrier_px,
                wl.n_inliers,
                wl.n_points,
                wl.rms
            ));
        }
        for sw in &img.truth.sidewalls {
            let slope = (sw.far.0 - sw.near.0) / (sw.far.1 - sw.near.1);
            line.push_str(&format!(
                "\n    - 답 {:?} {:?}: near ({:.2}, {:.2}) far ({:.2}, {:.2}) 기울기 {:.4}",
                sw.side, sw.pad, sw.near.0, sw.near.1, sw.far.0, sw.far.1, slope
            ));
        }
        for f in [&det.top, &det.bottom].into_iter().flatten() {
            line.push_str(&format!(
                "\n    - 면: y0 {:.2} 기울기 {:.5} x {:.0}..{:.0} {:?} 대비 {:.1} barrier {:?}",
                f.line.y0, f.line.slope, f.x_start, f.x_end, f.method, f.contrast_dn, f.barrier_px
            ));
        }
        if std::env::var("PAD_POINTS").is_ok() {
            for q in &det.debug.wall_points {
                line.push_str(&format!("\n      점 y {:.1} x {:.2}", q.y, q.x));
            }
        }
        line.push_str(&format!(
            "\n    - 접합선 {:?} 약한 후보 {:?} 꺾임 {:?} 답 {:?}",
            det.bond.line, det.bond.weak_candidate, det.bond.kink_y, img.truth.bond_line
        ));
        line.push_str(&format!(
            "\n    - 점수 {:?}, 문턱 {:.1}, barrier {:?}",
            det.debug.kind_scores, det.debug.edge_threshold_dn, det.barrier_px
        ));
    }
    line
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let Some(out_arg) = args.get(1) else {
        eprintln!("쓰는 법: overlay <출력 폴더 또는 -> [grid|var|size|all] [이름에 들어갈 글자]");
        return;
    };
    let set = args.get(2).map_or("all", String::as_str);
    let filter = args.get(3).cloned().unwrap_or_default();
    let out = if out_arg == "-" {
        None
    } else {
        if let Err(e) = std::fs::create_dir_all(out_arg) {
            eprintln!("{out_arg}: {e}");
            return;
        }
        Some(out_arg.as_str())
    };

    let mut jobs: Vec<(String, SynthSpec)> = Vec::new();
    if set == "grid" || set == "all" {
        jobs.extend(common::base_grid(&[1, 2, 3], 1536, 1024));
    }
    if set == "var" || set == "all" {
        for (preset, seed) in [
            (Preset::Clean, 4),
            (Preset::Normal, 5),
            (Preset::Degraded, 6),
        ] {
            jobs.extend(
                common::variants(preset, seed)
                    .into_iter()
                    .map(|(n, s, _)| (n, s)),
            );
        }
    }
    if set == "size" || set == "all" {
        jobs.extend(common::base_grid(&[7], 3072, 2048));
        jobs.extend(common::base_grid(&[8, 9], 320, 200));
        for (w, h) in [(640, 480), (1024, 768), (2048, 1536)] {
            for layout in [Layout::Bonded, Layout::Single] {
                let s = SynthSpec::preset(Preset::Normal, layout, Case::Case1, 10, w, h);
                jobs.push((format!("{layout:?} normal s10 {w}x{h}"), s));
            }
        }
    }
    jobs.retain(|(n, _)| n.contains(&filter));

    println!(
        "{} 시간 |",
        common::header().replace("|\n|---", "| 시간 |\n|---|---")
    );
    let threads = std::thread::available_parallelism()
        .map_or(4, |n| n.get())
        .min(8);
    let results: Vec<String> = std::thread::scope(|sc| {
        let chunks: Vec<Vec<(usize, &(String, SynthSpec))>> = (0..threads)
            .map(|t| {
                jobs.iter()
                    .enumerate()
                    .filter(|(i, _)| i % threads == t)
                    .collect()
            })
            .collect();
        let handles: Vec<_> = chunks
            .into_iter()
            .map(|chunk| {
                sc.spawn(move || {
                    chunk
                        .into_iter()
                        .map(|(i, (name, spec))| (i, run_one(name, spec, out)))
                        .collect::<Vec<_>>()
                })
            })
            .collect();
        let mut all: Vec<(usize, String)> = handles
            .into_iter()
            .flat_map(|h| h.join().unwrap_or_default())
            .collect();
        all.sort_by_key(|(i, _)| *i);
        all.into_iter().map(|(_, s)| s).collect()
    });
    for line in results {
        println!("{line}");
    }
}
