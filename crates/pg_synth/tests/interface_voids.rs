//! 접합면 void(`SynthSpec::interface_voids`) 시험: 결정성, 답 마스크가 접합면 위에 놓임, 기본값 불변.

use pg_synth::{InterfaceVoidSpec, Look, Preset, SynthSpec, generate};

fn cross(seed: u64) -> SynthSpec {
    SynthSpec::cross_joint(Preset::Normal, Look::Equiaxed, seed, 768, 512)
}

fn with_voids(seed: u64) -> SynthSpec {
    let mut s = cross(seed);
    s.interface_voids = Some(InterfaceVoidSpec {
        count: (4, 4),
        width_nm: (12.0 * s.px_nm, 24.0 * s.px_nm),
        thickness_nm: (3.0 * s.px_nm, 5.0 * s.px_nm),
        ..InterfaceVoidSpec::default()
    });
    s
}

#[test]
fn interface_voids_are_deterministic() {
    let a = generate(&with_voids(3)).unwrap();
    let b = generate(&with_voids(3)).unwrap();
    assert_eq!(a.gray8.data, b.gray8.data);
    assert_eq!(a.truth, b.truth);
    assert_eq!(a.truth.interface_void_count, 4);
}

#[test]
fn interface_void_mask_lies_on_interface() {
    for seed in 1..=3 {
        let s = with_voids(seed);
        let out = generate(&s).unwrap();
        let t = &out.truth;
        let iface = t.bond_interface_px.as_ref().unwrap();
        let (xa, xb) = t.overlap_px.unwrap();
        // 가운데 두께 최대 5화소, 비켜남 최대 0.2 x 두께 -> 접합면에서 3.5화소 안.
        let reach = 0.5 * 5.0 + 0.2 * 5.0 + 0.5;
        let mut n = 0usize;
        let mut dark = 0.0f64;
        for y in 0..t.scan_height {
            for (x, &yi) in iface.iter().enumerate().take(t.width) {
                let i = y * t.width + x;
                if t.interface_void_mask.data[i] == 0 {
                    continue;
                }
                n += 1;
                let yc = y as f64 + 0.5;
                assert!(
                    (yc - yi).abs() <= reach,
                    "s{seed} ({x}, {y}) 접합면 {yi:.1}"
                );
                assert!(x as f64 >= xa && x as f64 <= xb, "s{seed} x {x} 겹침 밖");
                dark += f64::from(out.gray8.data[i]);
            }
        }
        assert!(n > 0, "s{seed} 마스크가 비었다");
        // 구멍 안은 둘레 Cu(100 DN 안팎)보다 훨씬 어둡다.
        assert!(dark / (n as f64) < 70.0, "s{seed} 평균 {}", dark / n as f64);
    }
}

#[test]
fn default_has_no_interface_voids_and_same_image() {
    let base = cross(5);
    assert!(base.interface_voids.is_none());
    let a = generate(&base).unwrap();
    assert_eq!(a.truth.interface_void_count, 0);
    assert!(a.truth.interface_void_mask.data.iter().all(|&v| v == 0));
    // 접합면 void를 넣어도 pore 답과 번호 지도는 그대로다(영상만 바뀐다).
    let b = generate(&with_voids(5)).unwrap();
    assert_eq!(a.truth.void_mask, b.truth.void_mask);
    assert_eq!(a.truth.labels, b.truth.labels);
    assert_ne!(a.gray8.data, b.gray8.data);
}

#[test]
fn bad_interface_void_spec_is_rejected() {
    let mut s = cross(1);
    s.interface_voids = Some(InterfaceVoidSpec {
        count: (5, 2),
        ..InterfaceVoidSpec::default()
    });
    assert!(generate(&s).is_err());
    s.interface_voids = Some(InterfaceVoidSpec {
        thickness_nm: (f64::NAN, 3.0),
        ..InterfaceVoidSpec::default()
    });
    assert!(generate(&s).is_err());
}
