//! 처리 속도 재기. 평소 테스트에서는 돌지 않는다(`#[ignore]`). 합격·불합격을 가리지 않고 숫자만 찍는다.
//!
//! 돌리는 법:
//!     cargo test -p pg_codec --release --test speed -- --ignored --nocapture
//!
//! 속도는 풀려 나온 바이트 기준이고 1MB = 1,000,000바이트다.

mod common;

use common::build::{LzwOptions, lzw_encode};
use common::{Kind, Rng, decode, load_fixtures};
use std::hint::black_box;
use std::time::{Duration, Instant};

/// 0.4초 이상 되풀이해 풀고 MB/s를 돌려준다.
fn measure(run: &dyn Fn() -> usize) -> f64 {
    // 한 번은 그냥 돌려 캐시와 메모리를 데운다.
    black_box(run());
    let start = Instant::now();
    let mut bytes = 0usize;
    let mut rounds = 0;
    while rounds < 3 || start.elapsed() < Duration::from_millis(400) {
        bytes += black_box(run());
        rounds += 1;
    }
    bytes as f64 / 1e6 / start.elapsed().as_secs_f64()
}

fn report(name: &str, what: &str, in_len: usize, out_len: usize, speed: f64) {
    println!("{name:<24} {what:<16} {in_len:>9} -> {out_len:>9} 바이트  {speed:>8.1} MB/s");
}

#[test]
#[ignore = "속도 측정용: --ignored --nocapture 로 돌린다"]
fn speed_on_fixtures() {
    println!();
    for fixture in load_fixtures() {
        // 너무 작은 자료는 호출마다 드는 준비 비용이 대부분이라 뺀다.
        if fixture.out_len < 10_000 {
            continue;
        }
        let n = fixture.out_len;
        let speed = measure(&|| {
            decode(fixture.kind, black_box(&fixture.input), n)
                .unwrap()
                .len()
        });
        let what = match fixture.kind {
            Kind::Zlib => "zlib_decompress",
            Kind::Deflate => "inflate_raw",
            Kind::Lzw => "decode_tiff_lzw",
            Kind::PackBits => "decode_packbits",
        };
        report(&fixture.name, what, fixture.input.len(), n, speed);
        if fixture.kind == Kind::Zlib {
            // 같은 내용을 Adler-32 확인 없이(포장을 벗겨) 풀었을 때.
            let body = &fixture.input[2..];
            let speed = measure(&|| decode(Kind::Deflate, black_box(body), n).unwrap().len());
            report(&fixture.name, "  (inflate_raw)", body.len(), n, speed);
        }
    }
}

/// grain처럼 조각난 8비트 합성 영상(가로 `width`, 세로 `height`).
fn synthetic_image(width: usize, height: usize, noise: usize) -> Vec<u8> {
    let mut rng = Rng::new(0x5EED_1A6E);
    let seeds: Vec<(f64, f64, u8)> = (0..400)
        .map(|_| {
            (
                rng.below(width) as f64,
                rng.below(height) as f64,
                40 + rng.below(170) as u8,
            )
        })
        .collect();
    let mut image = Vec::with_capacity(width * height);
    for y in 0..height {
        // 줄마다 가까운 씨앗 몇 개만 추려 두고 쓴다(속도를 위해).
        let mut near: Vec<&(f64, f64, u8)> = seeds.iter().collect();
        near.sort_by(|a, b| (a.1 - y as f64).abs().total_cmp(&(b.1 - y as f64).abs()));
        near.truncate(60);
        for x in 0..width {
            let level = near
                .iter()
                .min_by(|a, b| {
                    let da = (a.0 - x as f64).powi(2) + (a.1 - y as f64).powi(2);
                    let db = (b.0 - x as f64).powi(2) + (b.1 - y as f64).powi(2);
                    da.total_cmp(&db)
                })
                .map(|seed| seed.2)
                .unwrap_or(128);
            let jitter = if noise == 0 {
                0
            } else {
                rng.below(noise) as u8
            };
            image.push(level.wrapping_add(jitter));
        }
    }
    image
}

#[test]
#[ignore = "속도 측정용: --ignored --nocapture 로 돌린다"]
fn speed_of_lzw_on_large_synthetic_images() {
    // 기준 자료의 LZW 스트립은 작아서(65KB 이하), 큰 영상 하나를 통째로 누른 경우도 재 본다.
    println!();
    for (name, noise) in [
        ("영상 2048x1536 잡음 없음", 0usize),
        ("영상 2048x1536 약한 잡음", 4),
        ("영상 2048x1536 강한 잡음", 64),
    ] {
        let image = synthetic_image(2048, 1536, noise);
        let stream = lzw_encode(&image, LzwOptions::STANDARD);
        assert!(decode(Kind::Lzw, &stream, image.len()).unwrap() == image);
        let n = image.len();
        let speed = measure(&|| decode(Kind::Lzw, black_box(&stream), n).unwrap().len());
        report(name, "decode_tiff_lzw", stream.len(), n, speed);
    }
}
