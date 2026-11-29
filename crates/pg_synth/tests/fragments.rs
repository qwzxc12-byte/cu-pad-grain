//! 영상과 번호 지도가 화소 단위로 맞는지(검토에서 찾은 오류의 회귀 시험).
//!
//! 예전에는 12화소 이하의 부스러기를 이웃 grain 번호로 넘기면서 영상은 원래 조각의 밝기로 그렸다.
//! 그래서 번호 지도로는 grain 안인데 영상에는 다른 밝기의 작은 조각이 보였고(최대 152 DN),
//! 접합선 바로 아래 부스러기가 넘김 grain에 붙어 넘김의 x 구간이 기록보다 2 px 길었다.

mod common;

use common::{quiet, rows_about_y};
use pg_synth::{Case, Layout, Look, Preset, SynthSpec, Truth, generate};

/// 영상만 바꾸는 효과를 모두 끈 사전 설정.
fn silent(preset: Preset, look: Look, layout: Layout, case: Case, seed: u64) -> SynthSpec {
    let mut s = SynthSpec::preset_with_look(preset, look, layout, case, seed, 768, 512);
    quiet(&mut s);
    s
}

/// 모든 사전 설정 x 모습 x 배치 x CASE를 씨앗 몇 개로 돈다.
fn for_all(mut f: impl FnMut(&str, SynthSpec)) {
    for seed in [7u64, 2026] {
        for preset in Preset::all() {
            for look in Look::all() {
                for layout in [Layout::Single, Layout::Bonded] {
                    for case in [Case::Case1, Case::Case2] {
                        let tag = format!("{preset:?} {look:?} {layout:?} {case:?} 씨앗 {seed}");
                        f(&tag, silent(preset, look, layout, case, seed));
                    }
                }
            }
        }
    }
}

/// 초표본 없이 그리면 Cu 화소의 영상 값은 그 화소 번호의 grain 밝기와 같다.
/// (Cu 밖과 맞닿은 화소는 뺀다. 턱 모서리 틈처럼 Cu 밖에 그리는 것이 화소 일부를 덮을 수 있다.)
#[test]
fn copper_pixels_show_the_tone_of_their_label() {
    for_all(|tag, mut s| {
        s.supersample = 1;
        let out = generate(&s).unwrap();
        let t = &out.truth;
        let (w, h) = (t.width, t.scan_height);
        let mut bad = 0usize;
        let mut worst = 0.0f32;
        for i in 0..w * h {
            let l = t.labels.data[i];
            if l == 0 {
                continue;
            }
            let (x, y) = (i % w, i / w);
            let edge = (y.saturating_sub(1)..=(y + 1).min(h - 1)).any(|yy| {
                (x.saturating_sub(1)..=(x + 1).min(w - 1)).any(|xx| t.labels.data[yy * w + xx] == 0)
            });
            if edge {
                continue;
            }
            let want = t.grains[l as usize - 1].tone;
            let got = out.gray8.data[i] as f32;
            let d = (got - want).abs();
            if d > 0.5 + 1e-3 {
                bad += 1;
                worst = worst.max(d);
            }
        }
        assert_eq!(
            bad, 0,
            "{tag}: 번호와 다른 밝기의 Cu 화소 {bad}개(최대 {worst} DN)"
        );
    });
}

/// 초표본으로 그려도 둘레 3x3이 한 grain인 화소는 그 grain 밝기이고, 둘레가 모두 Cu인 경계 화소는
/// 둘레 grain 밝기의 범위 안에 있다.
#[test]
fn supersampled_copper_stays_within_neighbour_tones() {
    for_all(|tag, s| {
        let out = generate(&s).unwrap();
        let t = &out.truth;
        let (w, h) = (t.width, t.scan_height);
        let (mut bad_inner, mut bad_edge) = (0usize, 0usize);
        for y in 1..h - 1 {
            for x in 1..w - 1 {
                let i = y * w + x;
                let l = t.labels.data[i];
                if l == 0 {
                    continue;
                }
                let (mut lo, mut hi, mut all_cu, mut same) = (f32::MAX, f32::MIN, true, true);
                for yy in y - 1..=y + 1 {
                    for xx in x - 1..=x + 1 {
                        let n = t.labels.data[yy * w + xx];
                        if n == 0 {
                            all_cu = false;
                            continue;
                        }
                        same &= n == l;
                        let tone = t.grains[n as usize - 1].tone;
                        lo = lo.min(tone);
                        hi = hi.max(tone);
                    }
                }
                if !all_cu {
                    continue;
                }
                let v = out.gray8.data[i] as f32;
                if same {
                    if (v - lo).abs() > 0.5 + 1e-3 {
                        bad_inner += 1;
                    }
                } else if v < lo - 1.0 || v > hi + 1.0 {
                    bad_edge += 1;
                }
            }
        }
        assert_eq!(
            bad_inner, 0,
            "{tag}: grain 안 화소 {bad_inner}개가 grain 밝기와 다르다"
        );
        assert_eq!(
            bad_edge, 0,
            "{tag}: 경계 화소 {bad_edge}개가 둘레 grain 밝기 범위 밖이다"
        );
    });
}

/// 열 `x`에서 실제 접합면 바로 위와 바로 아래 화소의 번호.
fn across(t: &Truth, x: usize) -> Option<(u32, u32)> {
    let iface = t.bond_interface_px.as_ref()?;
    let (ru, rl) = rows_about_y(iface[x]);
    if ru < 0 || rl as usize >= t.scan_height {
        return None;
    }
    let w = t.width;
    Some((
        t.labels.data[ru as usize * w + x],
        t.labels.data[rl as usize * w + x],
    ))
}

/// 번호 지도에서 접합면 바로 위·아래가 모두 넘김 grain인 열은 기록한 x 구간 안에 있다.
#[test]
fn bridge_columns_match_the_recorded_range() {
    for_all(|tag, s| {
        if s.layout != Layout::Bonded || s.rotation_deg != 0.0 {
            return;
        }
        let out = generate(&s).unwrap();
        let t = &out.truth;
        for b in &t.bridges {
            let cols: Vec<usize> = (0..t.width)
                .filter(|&x| across(t, x) == Some((b.label, b.label)))
                .collect();
            let (Some(&first), Some(&last)) = (cols.first(), cols.last()) else {
                panic!(
                    "{tag}: 넘김 {}이 번호 지도에서 접합면을 넘지 않는다",
                    b.label
                );
            };
            let (xs, xe) = (b.x_start_px.min(b.x_end_px), b.x_start_px.max(b.x_end_px));
            // 기록보다 넓게 넘으면 안 된다(화소 중심 기준이라 0.75 px까지는 반올림 차이).
            let wider = (xs - first as f64).max(last as f64 + 1.0 - xe);
            // 넘김 끝은 깊이가 0으로 줄고(반타원·다각형) 출발 grain 쪽에 얇은 쌍정 띠가 걸칠 수도 있어
            // 화소 중심에 잡히지 않는 끝 열이 있다. 그래서 조금 짧을 수는 있다.
            let shorter = (first as f64 - xs).max(xe - last as f64 - 1.0);
            assert!(
                wider <= 0.75 && shorter <= 3.0,
                "{tag}: 넘김 {}의 열 {first}..={last}, 기록 {xs:.2}..{xe:.2}",
                b.label
            );
        }
    });
}
