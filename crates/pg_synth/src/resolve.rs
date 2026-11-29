//! 설정 풀기: barrier 모습과 영상마다 다른 노출(gain, offset)을 실제 밝기 값으로 바꾼 설정을 만든다.
//!
//! 뒤 단계(모형, 밝기 배정, 그리기)는 이렇게 푼 설정만 본다. 그래서 노출을 바꿔도 grain 지도와
//! 이웃 관계는 그대로이고, grain 밝기 범위와 재료 밝기만 같은 1차식으로 바뀐다.

use crate::error::SynthError;
use crate::model::stream;
use crate::rng::Rng;
use crate::spec::{BarrierLook, SynthSpec};

/// 푼 설정과 그 영상의 노출.
#[derive(Debug, Clone)]
pub(crate) struct Resolved {
    /// 밝기를 실제 값으로 바꾼 설정.
    pub spec: SynthSpec,
    /// gain.
    pub gain: f64,
    /// offset(DN).
    pub offset: f64,
}

/// 씨앗으로 이 영상의 `(gain, offset)`을 뽑는다. 흔들기가 모두 0이면 `(1, 0)`이다.
pub(crate) fn exposure(spec: &SynthSpec) -> (f64, f64) {
    let e = &spec.exposure;
    if e.gain_jitter == 0.0 && e.offset_jitter_dn == 0.0 {
        return (1.0, 0.0);
    }
    let mut rng = Rng::fork(spec.effects_seed(), stream::EXPOSURE);
    let gain = 1.0 + e.gain_jitter * (2.0 * rng.f64() - 1.0);
    let offset = e.offset_jitter_dn * (2.0 * rng.f64() - 1.0);
    (gain, offset)
}

/// barrier 모습을 밝기 값으로 바꾼다(노출을 넣기 전의 값).
fn barrier_brightness(spec: &SynthSpec) -> f64 {
    let diel = spec.dielectric.brightness;
    let mid_cu = 0.5 * (spec.tone.range.0 + spec.tone.range.1);
    match spec.barrier.look {
        BarrierLook::Custom => spec.barrier.brightness,
        BarrierLook::Bright => 225.0,
        BarrierLook::Dark => 8.0,
        BarrierLook::Unresolved => diel,
        BarrierLook::MidStep => 0.5 * (diel + mid_cu),
    }
}

/// 검사를 통과한 설정을 푼다.
/// 오류: 노출을 넣은 뒤 grain 밝기 범위가 이웃 최소 밝기 차의 5배보다 좁아진 경우.
pub(crate) fn resolve(spec: &SynthSpec) -> Result<Resolved, SynthError> {
    let mut s = spec.clone();
    s.barrier.brightness = barrier_brightness(spec);
    let (gain, offset) = exposure(spec);
    if gain != 1.0 || offset != 0.0 {
        let map = |v: f64| (gain * v + offset).clamp(0.0, 255.0);
        let d = &mut s.dielectric;
        d.brightness = map(d.brightness);
        for layer in d.layers.iter_mut() {
            layer.brightness = map(layer.brightness);
        }
        for line in d.extra_lines.iter_mut() {
            line.delta_dn *= gain;
        }
        d.bond_line.delta_dn *= gain;
        s.barrier.brightness = map(s.barrier.brightness);
        let p = &mut s.protective;
        p.brightness = map(p.brightness);
        p.above_brightness = map(p.above_brightness);
        p.texture_dn *= gain;
        p.bottom_dark_dn *= gain;
        let t = &mut s.tone;
        t.range = (map(t.range.0), map(t.range.1));
        t.mottle_dn *= gain;
        t.blotch_dn *= gain;
        t.tilt_dn *= gain;
        s.edges.face_line_brightness = map(s.edges.face_line_brightness);
        s.pores.core_dn = map(s.pores.core_dn);
        s.pores.rim_dn = map(s.pores.rim_dn);
        if let Some(v) = s.interface_voids.as_mut() {
            v.core_dn = map(v.core_dn);
            v.rim_dn = map(v.rim_dn);
        }
        for st in s.strata.iter_mut() {
            st.brightness = map(st.brightness);
            st.edge_dn *= gain;
        }
        s.bond.step_void_dn = map(s.bond.step_void_dn);
        s.bond.cu_line_dn *= gain;
        let t = &s.tone;
        if t.min_neighbor_diff_dn > 0.0 && t.range.1 - t.range.0 < 5.0 * t.min_neighbor_diff_dn {
            return Err(SynthError::BadGeometry(
                "노출(gain, offset)을 넣은 뒤 grain 밝기 범위가 이웃 최소 밝기 차의 5배보다 좁습니다. 노출 흔들기를 줄이세요.",
            ));
        }
    }
    Ok(Resolved {
        spec: s,
        gain,
        offset,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn no_jitter_keeps_values_exactly() {
        let spec = SynthSpec::default();
        let r = resolve(&spec).unwrap();
        assert_eq!((r.gain, r.offset), (1.0, 0.0));
        assert_eq!(r.spec, spec);
    }

    #[test]
    fn jitter_maps_every_brightness_with_one_line() {
        let mut spec = SynthSpec::default();
        spec.exposure.gain_jitter = 0.1;
        spec.exposure.offset_jitter_dn = 8.0;
        spec.seed = 9;
        let r = resolve(&spec).unwrap();
        assert!((r.gain - 1.0).abs() <= 0.1 && r.offset.abs() <= 8.0);
        assert!(r.gain != 1.0 && r.offset != 0.0);
        let map = |v: f64| (r.gain * v + r.offset).clamp(0.0, 255.0);
        assert_eq!(r.spec.dielectric.brightness, map(72.0));
        assert_eq!(r.spec.tone.range, (map(55.0), map(205.0)));
        assert_eq!(r.spec.barrier.brightness, map(225.0));
        // 같은 씨앗이면 같은 노출.
        assert_eq!(exposure(&spec), exposure(&spec.clone()));
        spec.seed = 10;
        assert_ne!(exposure(&spec), (r.gain, r.offset));
    }

    #[test]
    fn barrier_looks_turn_into_brightness() {
        let mut spec = SynthSpec::default();
        for (look, want) in [
            (BarrierLook::Custom, 225.0),
            (BarrierLook::Bright, 225.0),
            (BarrierLook::Dark, 8.0),
            (BarrierLook::Unresolved, 72.0),
            (BarrierLook::MidStep, 0.5 * (72.0 + 130.0)),
        ] {
            spec.barrier.look = look;
            assert_eq!(resolve(&spec).unwrap().spec.barrier.brightness, want);
        }
    }
}
