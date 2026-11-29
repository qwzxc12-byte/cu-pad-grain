//! `nl_means` 속도를 재는 개발용 예제.
//!
//! 사용법(PowerShell, 작업 폴더에서):
//!     cargo run --release -p pg_filter --example nlm_bench -- [폭] [높이] [스레드 수] [반복] [template] [search] [h] [조각 폭] [조각 높이] [--dump 폴더]
//! 값을 주지 않으면 3072 x 2048, 8스레드, 3번, template 7, search 21, h 10, 기본 조각 크기로 잰다.
//! 합성 grain 무늬(밝기가 다른 조각 + 잡음)에서 재고, 반복 가운데 가장 좋은 값과 출력의 CRC-32를 함께 출력한다.
//! `--dump 폴더`를 주면 입력과 출력을 그 폴더에 남겨 cv2 출력과 맞춰 볼 수 있다.

use pg_filter::{nl_means, nl_means_tiled};
use pg_img::Gray8;
use std::time::Instant;

/// 고정 시드 난수(xorshift64*).
struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 >> 12;
        self.0 ^= self.0 << 25;
        self.0 ^= self.0 >> 27;
        self.0.wrapping_mul(0x2545_F491_4F6C_DD1D)
    }
    fn below(&mut self, n: u64) -> u64 {
        (self.next() >> 11) % n
    }
}

/// 밝기가 다른 조각(가장 가까운 씨앗으로 나눈 다각형) + 잡음.
fn grain_image(w: usize, h: usize, seed: u64) -> Gray8 {
    let mut rng = Rng(seed);
    // 씨앗을 격자 칸마다 하나씩 흩어 놓으면 가까운 씨앗을 3x3 칸에서만 찾으면 된다.
    let cell = 96usize;
    let (gw, gh) = (w.div_ceil(cell), h.div_ceil(cell));
    let seeds: Vec<(i64, i64, i64)> = (0..gw * gh)
        .map(|i| {
            let (cx, cy) = (i % gw, i / gw);
            let x = (cx * cell) as i64 + rng.below(cell as u64) as i64;
            let y = (cy * cell) as i64 + rng.below(cell as u64) as i64;
            (x, y, 40 + rng.below(181) as i64)
        })
        .collect();
    let mut data = Vec::with_capacity(w * h);
    for y in 0..h {
        for x in 0..w {
            let (cx, cy) = (x / cell, y / cell);
            let mut best = (i64::MAX, 0i64);
            for ny in cy.saturating_sub(1)..=(cy + 1).min(gh - 1) {
                for nx in cx.saturating_sub(1)..=(cx + 1).min(gw - 1) {
                    let (sx, sy, level) = seeds[ny * gw + nx];
                    let d = (sx - x as i64).pow(2) + (sy - y as i64).pow(2);
                    if d < best.0 {
                        best = (d, level);
                    }
                }
            }
            // 고른 난수 12개의 합으로 정규 잡음(표준편차 12)을 흉내 낸다.
            let noise: i64 = (0..12).map(|_| rng.below(1025) as i64).sum::<i64>() - 6 * 1024;
            let v = best.1 + noise * 12 / 1024;
            data.push(v.clamp(0, 255) as u8);
        }
    }
    Gray8 { w, h, data }
}

fn crc32(data: &[u8]) -> u32 {
    let mut crc = !0u32;
    for &b in data {
        crc ^= u32::from(b);
        for _ in 0..8 {
            crc = if crc & 1 != 0 {
                (crc >> 1) ^ 0xEDB8_8320
            } else {
                crc >> 1
            };
        }
    }
    !crc
}

fn main() {
    let mut args: Vec<String> = std::env::args().skip(1).collect();
    // --dump <폴더>: 입력과 출력을 input.raw, output.raw(8비트, 행 우선)로 남긴다. cv2와 맞춰 볼 때 쓴다.
    let mut dump_dir = None;
    if let Some(i) = args.iter().position(|a| a == "--dump") {
        if i + 1 < args.len() {
            dump_dir = Some(std::path::PathBuf::from(args.remove(i + 1)));
        }
        args.remove(i);
    }
    let num =
        |i: usize, default: usize| args.get(i).and_then(|s| s.parse().ok()).unwrap_or(default);
    let (w, h, threads, repeat) = (num(0, 3072), num(1, 2048), num(2, 8), num(3, 3).max(1));
    let (template, search) = (num(4, 7) as u32, num(5, 21) as u32);
    let strength: f32 = args.get(6).and_then(|s| s.parse().ok()).unwrap_or(10.0);
    // 조각 크기를 주면 nl_means_tiled로 잰다(0이면 기본값).
    let (tile_w, tile_h) = (num(7, 0), num(8, 0));
    if w == 0 || h == 0 {
        eprintln!("폭과 높이는 1 이상이어야 합니다.");
        return;
    }
    let image = grain_image(w, h, 0x00C0_FFEE);
    let mut best = f64::INFINITY;
    let mut crc = 0;
    let mut last = None;
    for i in 0..repeat {
        let start = Instant::now();
        let result = if tile_w > 0 && tile_h > 0 {
            nl_means_tiled(&image, strength, template, search, threads, tile_w, tile_h)
        } else {
            nl_means(&image, strength, template, search, threads)
        };
        match result {
            Ok(out) => {
                let secs = start.elapsed().as_secs_f64();
                best = best.min(secs);
                crc = crc32(&out.data);
                println!("{}번째: {secs:.3}초", i + 1);
                last = Some(out);
            }
            Err(e) => {
                eprintln!("nl_means 실패: {e}");
                return;
            }
        }
    }
    let tile = if tile_w > 0 && tile_h > 0 {
        format!(" 조각 {tile_w}x{tile_h}")
    } else {
        String::new()
    };
    println!(
        "nl_means {w}x{h} h={strength} template={template} search={search} 스레드 {threads}{tile}: 가장 좋은 값 {best:.3}초 ({repeat}번), 출력 CRC-32 {crc:08x}"
    );
    if let (Some(dir), Some(out)) = (dump_dir, last) {
        let written = std::fs::create_dir_all(&dir)
            .and_then(|_| std::fs::write(dir.join("input.raw"), &image.data))
            .and_then(|_| std::fs::write(dir.join("output.raw"), &out.data));
        match written {
            Ok(()) => println!("입력과 출력을 {} 아래에 남겼습니다.", dir.display()),
            Err(e) => eprintln!("파일을 쓰지 못했습니다: {e}"),
        }
    }
}
