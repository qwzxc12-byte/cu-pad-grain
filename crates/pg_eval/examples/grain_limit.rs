//! 사전 설정의 "원리적 한계"를 잰다: 밝기 차가 X DN보다 작은 이웃 grain의 경계를 하나도 찾지 못하고
//! 나머지는 완벽하게 찾는 가상의 분석기가 내는 평균 절편·평균 ECD 오차.
//!
//! 답의 번호 지도에서 밝기 차가 X DN 미만인 이웃을 합친 지도(`Truth::visible_labels`)를 답 지도와 같은
//! 방법으로 잰다. 사전 설정이 넣은 약한 경계·보이지 않는 경계가 합격선에 얼마나 가까운지 보려는 것이다.
//!
//! 실행: `cargo run -p pg_eval --release --example grain_limit -- [씨앗 수(기본 8)] [폭(기본 1536)] [높이(기본 1024)]`

use pg_eval::grain_eval::{GrainCase, RegionSource, layout_name, prepare};
use pg_pipeline::{Settings, measure_labels};
use pg_synth::{Case, Layout, Look, Preset};

fn main() {
    let arg = |i: usize, d: usize| -> usize {
        std::env::args()
            .nth(i)
            .and_then(|s| s.parse().ok())
            .unwrap_or(d)
    };
    let (seeds, w, h) = (arg(1, 8) as u64, arg(2, 1536), arg(3, 1024));
    let limits = [2.0f32, 3.0, 4.0, 5.0, 6.0, 8.0, 10.0, 12.0, 16.0];
    let settings = Settings::default();
    println!(
        "밝기 차가 X DN 미만인 경계를 모두 놓쳤을 때의 오차(%): 평균 절편 / 평균 ECD, 씨앗 1~{seeds}, {w}x{h}"
    );
    print!("{:<18} 약한쌍% 안보임%", "묶음");
    for x in limits {
        print!(" | X={x:<4}     ");
    }
    println!();
    for preset in Preset::all() {
        for layout in [Layout::Single, Layout::Bonded] {
            let mut sum_i = vec![0.0f64; limits.len()];
            let mut sum_e = vec![0.0f64; limits.len()];
            let (mut n, mut weak, mut invisible, mut pairs) = (0usize, 0usize, 0usize, 0usize);
            for seed in 1..=seeds {
                let case = GrainCase {
                    preset,
                    look: Look::Equiaxed,
                    layout,
                    case: Case::Case1,
                    seed,
                    width: w,
                    height: h,
                };
                let Ok(p) = prepare(&case, RegionSource::Truth) else {
                    continue;
                };
                let t = &p.synth.truth;
                pairs += t.neighbor_pairs.len();
                weak += t.neighbor_pairs.iter().filter(|q| q.weak).count();
                invisible += t.neighbor_pairs.iter().filter(|q| q.invisible).count();
                let measure = |labels: &pg_img::Labels| {
                    measure_labels(
                        labels,
                        &p.truth_regions,
                        p.truth_bond.as_ref(),
                        t.px_w_nm,
                        t.px_h_nm,
                        &settings,
                        None,
                    )
                    .ok()
                };
                let Some(base) = measure(&t.labels) else {
                    continue;
                };
                let mean = |m: &pg_pipeline::Measurements| -> (f64, f64) {
                    let k = m.parts.len() as f64;
                    (
                        m.parts
                            .iter()
                            .filter_map(|q| q.mean_intercept_nm.value)
                            .sum::<f64>()
                            / k,
                        m.parts
                            .iter()
                            .filter_map(|q| q.mean_ecd_nm.value)
                            .sum::<f64>()
                            / k,
                    )
                };
                let (bi, be) = mean(&base);
                for (j, &x) in limits.iter().enumerate() {
                    let (vis, _) = t.visible_labels(x);
                    if let Some(m) = measure(&vis) {
                        let (vi, ve) = mean(&m);
                        sum_i[j] += vi / bi - 1.0;
                        sum_e[j] += ve / be - 1.0;
                    }
                }
                n += 1;
            }
            print!(
                "{:<18} {:6.1} {:6.1} ",
                format!("{} {}", preset.name(), layout_name(layout)),
                100.0 * weak as f64 / pairs.max(1) as f64,
                100.0 * invisible as f64 / pairs.max(1) as f64
            );
            for j in 0..limits.len() {
                print!(
                    " | {:+5.1} {:+5.1}",
                    100.0 * sum_i[j] / n.max(1) as f64,
                    100.0 * sum_e[j] / n.max(1) as f64
                );
            }
            println!();
        }
    }
}
