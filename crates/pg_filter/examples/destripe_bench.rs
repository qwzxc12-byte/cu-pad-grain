//! 줄무늬 줄이기 속도 재기.
//!
//! 쓰는 법: `cargo run --release -p pg_filter --example destripe_bench -- [폭] [높이] [반복]`
//! 기본값은 3072 2048 3. 합성 영상(네모 grain + 세로 줄무늬 + 잡음, 고정 시드)을 만들어 두 방식의 걸린 시간을 잰다.

use pg_filter::{DestripeMethod, DestripeParams, reduce_vertical_stripes};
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

/// 한 변 약 90 px의 네모 grain + 줄무늬 + 잡음(-12~12 DN).
fn synthetic(w: usize, h: usize) -> Gray8 {
    let mut rng = Rng(20_261_127);
    let cell = 90;
    let (gw, gh) = (w.div_ceil(cell), h.div_ceil(cell));
    let levels: Vec<i64> = (0..gw * gh).map(|_| 70 + rng.below(120) as i64).collect();
    let mut stripe = vec![0i64; w];
    for _ in 0..w / 40 {
        let width = 2 + rng.below(11) as usize;
        let left = rng.below((w.max(width + 1) - width) as u64) as usize;
        let amplitude = 5 + rng.below(21) as i64;
        let sign = if rng.below(2) == 0 { 1 } else { -1 };
        for s in stripe.iter_mut().skip(left).take(width) {
            *s += sign * amplitude;
        }
    }
    let mut data = Vec::with_capacity(w * h);
    for y in 0..h {
        for (x, s) in stripe.iter().enumerate() {
            let noise = rng.below(25) as i64 - 12;
            data.push((levels[(y / cell) * gw + x / cell] + s + noise).clamp(0, 255) as u8);
        }
    }
    Gray8 { w, h, data }
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let number =
        |i: usize, default: usize| args.get(i).and_then(|s| s.parse().ok()).unwrap_or(default);
    let (w, h, repeat) = (
        number(0, 3072).max(1),
        number(1, 2048).max(1),
        number(2, 3).max(1),
    );
    let src = synthetic(w, h);
    for method in [DestripeMethod::Median, DestripeMethod::BoxMean] {
        let params = DestripeParams {
            method,
            ..DestripeParams::default()
        };
        let mut best = f64::INFINITY;
        let mut changed = 0usize;
        for _ in 0..repeat {
            let start = Instant::now();
            match reduce_vertical_stripes(&src, None, &params) {
                Ok(out) => {
                    best = best.min(start.elapsed().as_secs_f64());
                    changed = out
                        .data
                        .iter()
                        .zip(&src.data)
                        .filter(|(a, b)| a != b)
                        .count();
                }
                Err(e) => {
                    eprintln!("실패: {e}");
                    return;
                }
            }
        }
        println!(
            "{w}x{h} {method:?}: 가장 빠른 값 {best:.3} s ({repeat}번 가운데), 바뀐 화소 {changed}개"
        );
    }
}
