//! 잡음 어림(`pg_pipeline::estimate_noise_dn`)이 사전 설정을 얼마나 잘 가르는지 본다.
//!
//! 사전 설정·크기·씨앗마다 세로 거리 1·2·4·8화소에서 모든 쌍으로 잰 잡음(DN), 실제로 쓰는 잡음 어림(고른 칸 쌍만)과 그 몫,
//! 밝기 퍼짐 어림(DN), 대비 배수를 찍는다.
//!
//! 실행: `cargo run -p pg_eval --release --example grain_noise -- [씨앗 수(기본 4, 999 이하)] [변형(기본: 기본)]`

use pg_eval::grain_eval::{GrainCase, RegionSource, prepare_variant};
use pg_pipeline::{contrast_factor, estimate_contrast, noise_at_lag};
use pg_synth::{Case, Layout, Look, Preset};

fn main() {
    let seeds: u64 = std::env::args()
        .nth(1)
        .and_then(|s| s.parse().ok())
        .unwrap_or(4)
        .min(999);
    let variant = std::env::args()
        .nth(2)
        .unwrap_or_else(|| "기본".to_string());
    println!(
        "사전 설정, 크기, 씨앗: 세로 거리 1 / 2 / 4 / 8 화소에서 모든 쌍으로 잰 잡음(DN) | 잡음 어림(DN) 고른 칸 쌍의 몫 이웃 닮음 비 | 밝기 퍼짐(DN) 가운데 대비 배수"
    );
    for preset in Preset::all() {
        for (w, h) in [(1536usize, 1024usize), (3072, 2048)] {
            for seed in 1..=seeds {
                let case = GrainCase {
                    preset,
                    look: Look::Equiaxed,
                    layout: if seed % 2 == 0 {
                        Layout::Bonded
                    } else {
                        Layout::Single
                    },
                    case: Case::Case1,
                    seed,
                    width: w,
                    height: h,
                };
                let Ok(p) = prepare_variant(&case, RegionSource::Truth, &variant) else {
                    continue;
                };
                print!("{:<10} {w}x{h} {seed:>2}:", preset.name());
                for lag in [1usize, 2, 4, 8] {
                    match noise_at_lag(&p.synth.gray8, &p.regions.full, lag) {
                        Some(v) => print!(" {v:6.2}"),
                        None => print!("    -  "),
                    }
                }
                match pg_pipeline::estimate_noise(&p.synth.gray8, &p.regions.full) {
                    Some(e) => print!(
                        " | {:6.2} {:4.2} {:4.2}",
                        e.sigma_dn,
                        e.within_fraction,
                        e.near_ratio.unwrap_or(f64::NAN)
                    ),
                    None => print!(" |    -     -    - "),
                }
                match estimate_contrast(&p.synth.gray8, &p.regions.full) {
                    Some((spread, mid)) => println!(
                        " | {spread:6.1} {mid:6.1} {:5.2}",
                        contrast_factor(
                            Some(spread),
                            pg_pipeline::estimate_noise_dn(&p.synth.gray8, &p.regions.full)
                        )
                    ),
                    None => println!(" |     -"),
                }
            }
        }
    }
}
