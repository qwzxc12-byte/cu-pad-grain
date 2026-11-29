//! 결정성: 같은 설정이면 영상과 답이 바이트까지 같고, 씨앗이 다르면 다르다.

mod common;

use common::{fnv1a, spec_with};
use pg_synth::{Case, Layout, Preset, SynthSpec, generate};

fn small(preset: Preset, layout: Layout, case: Case, seed: u64) -> SynthSpec {
    let mut s = SynthSpec::preset(preset, layout, case, seed, 480, 320);
    s.databar_px = 24;
    s
}

#[test]
fn same_spec_gives_identical_image_and_truth() {
    for preset in Preset::all() {
        for layout in [Layout::Single, Layout::Bonded] {
            for case in [Case::Case1, Case::Case2] {
                let spec = small(preset, layout, case, 11);
                let a = generate(&spec).unwrap();
                let b = generate(&spec.clone()).unwrap();
                assert_eq!(a.gray8.data, b.gray8.data, "{preset:?} {layout:?} {case:?}");
                // 답 전체(지도, 윤곽, 기록, 넘김 목록)가 같다.
                assert!(a == b, "{preset:?} {layout:?} {case:?}: 답이 다르다");
            }
        }
    }
}

#[test]
fn different_seed_gives_different_image_and_truth() {
    let a = generate(&small(Preset::Normal, Layout::Bonded, Case::Case1, 1)).unwrap();
    let b = generate(&small(Preset::Normal, Layout::Bonded, Case::Case1, 2)).unwrap();
    assert_ne!(a.gray8.data, b.gray8.data);
    assert_ne!(a.truth.labels.data, b.truth.labels.data);
    // 사전 설정은 구조(pad 치수·자리·옆벽 각)도 씨앗마다 흔든다. 분석기가 한 가지 구조에 맞춰지면
    // 시험에서 드러나게 하려는 것이다.
    assert_ne!(a.truth.cu_outline, b.truth.cu_outline);
    assert_ne!(a.truth.cu_mask.data, b.truth.cu_mask.data);
    assert_ne!(a.truth.sidewalls, b.truth.sidewalls);
    // 직접 만든 설정에서는 구조가 씨앗과 상관없다.
    let c = generate(&spec_with(|s| {
        s.seed = 1;
        s.width = 384;
        s.height = 256;
        s.px_nm = 16.0;
    }))
    .unwrap();
    let d = generate(&spec_with(|s| {
        s.seed = 2;
        s.width = 384;
        s.height = 256;
        s.px_nm = 16.0;
    }))
    .unwrap();
    assert_eq!(c.truth.cu_outline, d.truth.cu_outline);
    assert_eq!(c.truth.bond_line, d.truth.bond_line);
    assert_eq!(c.truth.cu_mask.data, d.truth.cu_mask.data);
    assert_ne!(c.truth.labels.data, d.truth.labels.data);
}

#[test]
fn degradation_settings_do_not_change_the_grain_map() {
    // 단계마다 난수 흐름이 따로라서 잡음·흐림·커튼을 바꿔도 grain 지도와 밝기는 그대로다.
    let base = small(Preset::Clean, Layout::Bonded, Case::Case1, 5);
    let mut noisy = base.clone();
    noisy.degrade.noise_sigma_dn = 20.0;
    noisy.degrade.blur_sigma_px = 2.0;
    noisy.degrade.curtain_count = 8;
    noisy.degrade.curtain_strength_dn = 12.0;
    noisy.degrade.gradient_x_dn = 10.0;
    let a = generate(&base).unwrap();
    let b = generate(&noisy).unwrap();
    assert_ne!(a.gray8.data, b.gray8.data);
    assert_eq!(a.truth.labels.data, b.truth.labels.data);
    assert_eq!(a.truth.grains, b.truth.grains);
    assert_eq!(a.truth.neighbor_pairs, b.truth.neighbor_pairs);
    assert_eq!(a.truth.bridges, b.truth.bridges);
    assert!(a.truth.curtains.is_empty());
    assert_eq!(b.truth.curtains.len(), 8);
}

#[test]
fn sixteen_bit_image_matches_eight_bit_image() {
    let mut spec = small(Preset::Normal, Layout::Bonded, Case::Case1, 3);
    spec.bits16 = true;
    let out = generate(&spec).unwrap();
    let g16 = out.gray16.as_ref().expect("16비트 영상이 있어야 한다");
    assert_eq!((g16.w, g16.h), (out.gray8.w, out.gray8.h));
    let mut fine_levels = 0usize;
    for (&a, &b) in out.gray8.data.iter().zip(g16.data.iter()) {
        // 같은 밝기를 255 -> 65535로 편 값이므로 8비트로 되돌리면 반올림 차이만 난다.
        let back = b as f64 / 257.0;
        assert!(
            (back - a as f64).abs() <= 0.5 + 0.003,
            "8비트 {a}, 16비트 {b}"
        );
        if b % 257 != 0 {
            fine_levels += 1;
        }
    }
    // 8비트보다 잘게 양자화되어 있다.
    assert!(fine_levels * 2 > g16.data.len());
    // 8비트 영상은 16비트를 요청하지 않았을 때와 같다.
    spec.bits16 = false;
    let plain = generate(&spec).unwrap();
    assert!(plain.gray16.is_none());
    assert_eq!(plain.gray8.data, out.gray8.data);
    // 데이터 바는 0 아니면 65535다.
    let w = g16.w;
    let bar = &g16.data[out.truth.scan_height * w..];
    assert!(bar.iter().all(|&v| v == 0 || v == 65535));
}

#[test]
fn databar_does_not_change_the_scan_area() {
    let with_bar = small(Preset::Normal, Layout::Single, Case::Case2, 9);
    let mut without = with_bar.clone();
    without.databar_px = 0;
    let a = generate(&with_bar).unwrap();
    let b = generate(&without).unwrap();
    assert_eq!(a.gray8.h, b.gray8.h + 24);
    let n = b.gray8.data.len();
    assert_eq!(&a.gray8.data[..n], &b.gray8.data[..]);
    assert_eq!(&a.truth.labels.data[..n], &b.truth.labels.data[..]);
    assert!(a.gray8.data[n..].iter().all(|&v| v == 0 || v == 255));
    assert!(a.truth.labels.data[n..].iter().all(|&v| v == 0));
    assert!(a.truth.cu_mask.data[n..].iter().all(|&v| v == 0));
    assert!(
        a.truth.material.data[n..]
            .iter()
            .all(|&v| v == pg_synth::material::DATABAR)
    );
    assert_eq!(a.truth.databar_px, 24);
    assert_eq!(a.truth.scan_height, 320);
    assert_eq!(a.truth.height, 344);
}

#[test]
fn default_spec_is_reproducible_across_calls() {
    let spec = spec_with(|s| {
        s.width = 384;
        s.height = 256;
        s.px_nm = 16.0;
    });
    let hashes: Vec<u64> = (0..3)
        .map(|_| {
            let out = generate(&spec).unwrap();
            let image = fnv1a(out.gray8.data.iter().copied());
            let labels = fnv1a(out.truth.labels.data.iter().flat_map(|v| v.to_le_bytes()));
            image ^ labels.rotate_left(17)
        })
        .collect();
    assert_eq!(hashes[0], hashes[1]);
    assert_eq!(hashes[1], hashes[2]);
}

/// 영상과 번호 지도의 해시.
fn checksums(spec: &SynthSpec) -> (u64, u64) {
    let out = generate(spec).unwrap();
    let image = fnv1a(out.gray8.data.iter().copied());
    let labels = fnv1a(out.truth.labels.data.iter().flat_map(|v| v.to_le_bytes()));
    (image, labels)
}

#[test]
fn threads_and_call_order_do_not_change_the_result() {
    let specs: Vec<SynthSpec> = vec![
        small(Preset::Degraded, Layout::Bonded, Case::Case2, 21),
        small(Preset::Normal, Layout::Single, Case::Case1, 22),
        small(Preset::Clean, Layout::Bonded, Case::Case1, 23),
    ];
    let alone: Vec<(u64, u64)> = specs.iter().map(checksums).collect();
    // 여러 스레드에서 한꺼번에, 순서를 뒤집어서 만들어도 같다.
    let handles: Vec<_> = (0..6)
        .map(|k| {
            let specs = specs.clone();
            std::thread::spawn(move || {
                let mut got = vec![(0u64, 0u64); specs.len()];
                let order: Vec<usize> = if k % 2 == 0 {
                    (0..specs.len()).collect()
                } else {
                    (0..specs.len()).rev().collect()
                };
                for i in order {
                    got[i] = checksums(&specs[i]);
                }
                got
            })
        })
        .collect();
    for h in handles {
        assert_eq!(h.join().expect("스레드"), alone);
    }
}

#[test]
fn output_matches_recorded_checksums() {
    // 기록해 둔 해시와 견준다. 개발 빌드와 배포 빌드, 다른 PC에서 같은 값이 나와야 한다.
    // 생성 방법을 일부러 바꿨을 때만 아래 값을 새로 적는다(실패 메시지에 새 값이 나온다).
    // 사전 설정 세 개는 씨앗마다 구조를 흔들고 생김새를 보강하며 새로 적었다. 네 번째(기본 설정을
    // 고친 것)는 새 효과가 모두 꺼진 기본값이지만, 부스러기 화소를 영상에서도 받은 grain 밝기로
    // 그리고 넘김 grain에 부스러기를 넣지 않게 고친 것 때문에 새로 적었다(두 고침을 끄면 예전 값
    // 0xd0a5_6e76_7386_64bf / 0xe472_92c1_1b77_be9b가 그대로 나오는 것을 확인했다).
    let cases: [(SynthSpec, (u64, u64)); 4] = [
        (
            small(Preset::Clean, Layout::Bonded, Case::Case1, 101),
            (0x00ef_82d4_8063_1377, 0x9299_03d2_2b3b_708e),
        ),
        (
            small(Preset::Normal, Layout::Single, Case::Case2, 102),
            (0x9416_8a3d_3147_b25b, 0x3de7_b3b4_8744_afa6),
        ),
        (
            small(Preset::Degraded, Layout::Bonded, Case::Case2, 103),
            (0x545d_406d_0506_8e1d, 0x7103_7e5e_f47f_0d60),
        ),
        (
            spec_with(|s| {
                s.seed = 104;
                s.width = 384;
                s.height = 256;
                s.px_nm = 16.0;
                s.rotation_deg = 2.5;
                s.misalign_nm = 300.0;
                s.bridge.target_bif = 0.6;
                s.grain.twin_fraction = 0.5;
                s.tone.invisible_fraction = 0.2;
                s.degrade.curtain_count = 5;
                s.degrade.curtain_strength_dn = 9.0;
                s.degrade.noise_signal_ratio = 0.02;
            }),
            (0x7dda_446f_5a06_4cd0, 0x6a6e_10f6_536a_c940),
        ),
    ];
    let got: Vec<(u64, u64)> = cases.iter().map(|(s, _)| checksums(s)).collect();
    let want: Vec<(u64, u64)> = cases.iter().map(|&(_, w)| w).collect();
    assert!(got == want, "해시가 기록과 다르다. 새 값: {got:#018x?}");
}
