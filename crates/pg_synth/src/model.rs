//! 구조·grain·넘김을 합친 모형: 물리 좌표의 한 점이 어느 재료의 어느 조각인지 답한다.
//!
//! 답은 "구역 코드"(u32) 하나다. 위 4비트는 재료 종류, 아래 28비트는 종류별 번호다.
//! 서로 다른 것으로 그려야 하는 두 점은 코드가 다르다(얇은 선의 양쪽도 코드가 다르다).

use crate::bridge::{BridgePlan, find_bulge, plan_bridges};
use crate::dmath;
use crate::error::SynthError;
use crate::frame::{Pad, Structure};
use crate::grains::{PadGrains, RawInfo, build_pad_grains};
use crate::rng::Rng;
use crate::spec::{Layout, SynthSpec};
use crate::voronoi::place_seeds;

/// 구역 코드에서 재료 종류가 들어 있는 자리.
pub(crate) const KIND_SHIFT: u32 = 28;
/// Cu. 번호는 조각의 raw 번호다.
pub(crate) const KIND_CU: u32 = 0;
/// barrier. 번호는 pad 색인이다.
pub(crate) const KIND_BARRIER: u32 = 1;
/// 절연막. 번호는 절연막 구역 번호다.
pub(crate) const KIND_DIEL: u32 = 2;
/// 보호층.
pub(crate) const KIND_PROT: u32 = 3;
/// 보호층 위의 빈 배경.
pub(crate) const KIND_ABOVE: u32 = 4;
/// 영상 폭 전체에 걸친 층. 번호는 `SynthSpec::strata`의 색인이다.
pub(crate) const KIND_LAYER: u32 = 5;
/// Cu 면 바로 바깥의 선. 번호는 그 자리의 원래 재료 종류(`KIND_BARRIER` 등)다.
pub(crate) const KIND_FACE: u32 = 6;

/// 면 선 구역 코드(원래 재료 종류를 번호로 담는다).
#[inline]
fn face_code(under_kind: u32) -> u32 {
    (KIND_FACE << KIND_SHIFT) | under_kind
}

/// 재료 지도·barrier 마스크에 쓸 재료 종류. 면 선은 그 자리의 원래 재료로 친다.
#[inline]
pub(crate) fn material_kind(zone: u32) -> u32 {
    let kind = zone_kind(zone);
    if kind == KIND_FACE {
        zone_index(zone)
    } else {
        kind
    }
}

/// 구역 코드의 재료 종류.
#[inline]
pub(crate) fn zone_kind(zone: u32) -> u32 {
    zone >> KIND_SHIFT
}

/// 구역 코드의 종류별 번호.
#[inline]
pub(crate) fn zone_index(zone: u32) -> u32 {
    zone & ((1 << KIND_SHIFT) - 1)
}

/// 단계별 난수 흐름 번호. 한 단계의 설정을 바꿔도 다른 단계의 난수는 그대로다.
pub(crate) mod stream {
    pub const SEEDS: u64 = 0x100;
    pub const TWINS: u64 = 0x200;
    pub const BRIDGE: u64 = 0x300;
    pub const TONE: u64 = 0x400;
    pub const TEXTURE: u64 = 0x500;
    pub const CURTAIN: u64 = 0x600;
    pub const NOISE: u64 = 0x700;
    pub const EXPOSURE: u64 = 0x800;
    pub const PORES: u64 = 0x900;
    pub const THIN_CURTAIN: u64 = 0xA00;
    pub const NOISE_CORR: u64 = 0xB00;
    pub const LINE_NOISE: u64 = 0xC00;
    pub const WAVE: u64 = 0xD00;
    pub const WARP: u64 = 0xE00;
    pub const BLOTCH: u64 = 0xF00;
    pub const BLUR_VARY: u64 = 0x1000;
    pub const PRESET_JITTER: u64 = 0x1100;
    pub const SHAPE_JITTER: u64 = 0x1200;
    pub const INTERFACE_VOIDS: u64 = 0x1300;
}

/// Cu-Cu 접합면의 물결(물리 좌표).
///
/// 재료(어디가 Cu인지)는 곧은 구조 그대로 두고, grain을 찾을 때만 접합면 둘레의 점을 세로로
/// 옮긴다: `y' = y - at(x) * max(0, 1 - |y| / reach)`. 옮김은 `|y| < reach`에서만 있고 세로로
/// 단조롭다(`|at| <= amp`, `reach = 4 * amp`). 그래서 grain 구조 전체(쌍정 칸, 넘김 조각)가
/// 찢어지지 않고 함께 휘며, 이어짐과 접합면을 넘었는지가 물결이 없을 때와 같다.
/// 실제 접합면은 `y' = 0`인 곳, 곧 `interface(x)`다.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Wave {
    /// 진폭(nm).
    amp: f64,
    /// 옮김이 미치는 거리(nm).
    reach: f64,
    k1: f64,
    k2: f64,
    p1: f64,
    p2: f64,
    /// Cu끼리 맞닿은 구간(이 밖에서는 0).
    xa: f64,
    xb: f64,
    /// 구간 양 끝에서 0으로 줄어드는 길이(nm).
    ramp: f64,
}

impl Wave {
    /// 씨앗과 설정으로 물결을 만든다. 진폭이 0이거나 맞닿은 구간이 없으면 `None`.
    fn new(spec: &SynthSpec, st: &Structure) -> Option<Wave> {
        let b = &spec.bond;
        if spec.layout != Layout::Bonded || b.wave_amplitude_px <= 0.0 {
            return None;
        }
        let (xa, xb) = st.overlap();
        if xb <= xa {
            return None;
        }
        let mut rng = Rng::fork(spec.seed, stream::WAVE);
        let two_pi = 2.0 * dmath::PI;
        let amp = b.wave_amplitude_px * st.frame.py_nm;
        Some(Wave {
            amp,
            reach: 4.0 * amp,
            k1: two_pi / b.wave_wavelength_nm,
            k2: two_pi / (0.43 * b.wave_wavelength_nm),
            p1: rng.range(0.0, two_pi),
            p2: rng.range(0.0, two_pi),
            xa,
            xb,
            ramp: (0.25 * b.wave_wavelength_nm).min(0.25 * (xb - xa)),
        })
    }

    /// grain을 찾을 때 쓰는 옮긴 `y`.
    #[inline]
    fn grain_y(&self, x: f64, y: f64) -> f64 {
        let g = 1.0 - y.abs() / self.reach;
        if g <= 0.0 { y } else { y - self.at(x) * g }
    }

    /// `x`에서 실제 접합면(`grain_y = 0`)의 `y`(nm). 절댓값은 진폭 이하다.
    #[inline]
    pub fn interface(&self, x: f64) -> f64 {
        let a = self.at(x);
        a / (1.0 + a.abs() / self.reach)
    }

    /// `x`에서 물결의 높이(nm). 절댓값은 진폭 이하다.
    #[inline]
    fn at(&self, x: f64) -> f64 {
        if x <= self.xa || x >= self.xb {
            return 0.0;
        }
        let e = ((x - self.xa).min(self.xb - x) / self.ramp).min(1.0);
        let taper = e * e * (3.0 - 2.0 * e);
        let s1 = dmath::sin_cos(self.k1 * x + self.p1).0;
        let s2 = dmath::sin_cos(self.k2 * x + self.p2).0;
        self.amp * taper * (0.7 * s1 + 0.3 * s2)
    }
}

/// 합성 이미지의 모형 전체.
#[derive(Debug, Clone)]
pub(crate) struct Model {
    /// 구조(pad, 좌표 변환, 절연막).
    pub st: Structure,
    /// pad별 grain 모형(`st.pads`와 같은 순서).
    pub grains: Vec<PadGrains>,
    /// 조각 정보(raw 번호로 찾는다).
    pub raws: Vec<RawInfo>,
    /// 밝기 묶음 수.
    pub class_count: u32,
    /// 넘김 계획.
    pub plan: BridgePlan,
    /// Voronoi 조각 수.
    pub parents_total: u32,
    /// 쌍정을 넣은 Voronoi 조각 수.
    pub parents_twinned: u32,
    /// 밝기 묶음별 기준점(부모 Voronoi 씨앗의 물리 좌표). grain 안 기울기의 원점이다.
    pub class_ref: Vec<(f64, f64)>,
    /// Cu-Cu 접합면의 물결.
    pub wave: Option<Wave>,
    /// Cu 면 선의 두께(nm). 0이면 없다.
    face_t: f64,
    /// 영상 폭 전체 층의 `[위, 아래)` 범위(nm).
    strata: Vec<(f64, f64)>,
}

impl Model {
    /// 검사를 통과한 설정으로 모형을 만든다. grain이 너무 많으면 오류를 돌려준다.
    pub fn build(spec: &SynthSpec) -> Result<Model, SynthError> {
        let st = Structure::new(spec);
        let mut raws: Vec<RawInfo> = Vec::new();
        let mut class_count = 0u32;
        let mut grains = Vec::with_capacity(st.pads.len());
        let mut parents_total = 0u32;
        let mut parents_twinned = 0u32;
        for (i, pad) in st.pads.iter().enumerate() {
            let mut seed_rng = Rng::fork(spec.seed, stream::SEEDS + i as u64);
            let seeds = place_seeds(pad, &spec.grain, &mut seed_rng)?;
            let n = seeds.len() as u32;
            let mut twin_rng = Rng::fork(spec.seed, stream::TWINS + i as u64);
            let (pg, twinned) = build_pad_grains(
                i,
                spec,
                seeds,
                parents_total,
                &mut twin_rng,
                &mut raws,
                &mut class_count,
            );
            parents_total += n;
            parents_twinned += twinned;
            grains.push(pg);
        }
        let mut bridge_rng = Rng::fork(spec.seed, stream::BRIDGE);
        let plan = plan_bridges(&st, spec, &grains, &mut raws, &mut bridge_rng);
        // 묶음별 기준점: 그 묶음에 처음 나오는 조각의 부모 씨앗.
        let parent_xy: Vec<(f64, f64)> = grains
            .iter()
            .flat_map(|g| g.seeds.xy.iter().copied())
            .collect();
        let mut class_ref = vec![(f64::NAN, f64::NAN); class_count as usize];
        for r in &raws {
            let slot = &mut class_ref[r.class as usize];
            if slot.0.is_nan() {
                *slot = parent_xy
                    .get(r.parent as usize)
                    .copied()
                    .unwrap_or((0.0, 0.0));
            }
        }
        for slot in class_ref.iter_mut() {
            if slot.0.is_nan() {
                *slot = (0.0, 0.0);
            }
        }
        let wave = Wave::new(spec, &st);
        let face_t = if spec.edges.face_line {
            spec.edges.face_line_thickness_nm
        } else {
            0.0
        };
        let strata = spec
            .strata
            .iter()
            .map(|s| (s.top_nm, s.top_nm + s.thickness_nm))
            .collect();
        Ok(Model {
            st,
            grains,
            raws,
            class_count,
            plan,
            parents_total,
            parents_twinned,
            class_ref,
            wave,
            face_t,
            strata,
        })
    }

    /// `x`에서 실제 Cu-Cu 접합면의 `y`(nm). 물결이 없으면 0이다.
    #[inline]
    pub fn interface_y(&self, x: f64) -> f64 {
        match &self.wave {
            Some(w) => w.interface(x),
            None => 0.0,
        }
    }

    /// Cu가 아닌 점의 구역 코드(면 선을 넣기 전): barrier, 층, 절연막 순서로 본다.
    #[inline]
    fn outside_zone(&self, pi: usize, pad: &Pad, x: f64, y: f64, d: f64) -> u32 {
        if pad.in_barrier_outline_at(x, d) {
            return (KIND_BARRIER << KIND_SHIFT) | pi as u32;
        }
        for (k, &(top, bottom)) in self.strata.iter().enumerate().rev() {
            if y >= top && y < bottom {
                return (KIND_LAYER << KIND_SHIFT) | k as u32;
            }
        }
        (KIND_DIEL << KIND_SHIFT) | self.st.diel.zone(x, y)
    }

    /// 물리 좌표 `(x, y)`의 구역 코드.
    #[inline]
    pub fn zone_at(&self, x: f64, y: f64) -> u32 {
        self.zone_side_at(x, y).0
    }

    /// 물리 좌표 `(x, y)`의 구역 코드와, 그 점이 실제 접합면(물결선)보다 위쪽 pad 편인지.
    /// 단독 pad에서는 늘 `false`다.
    #[inline]
    pub fn zone_side_at(&self, x: f64, y: f64) -> (u32, bool) {
        let st = &self.st;
        let (pi, d, upper) = match st.layout {
            Layout::Single => {
                if y < 0.0 {
                    let under = if -y <= st.prot_thickness {
                        KIND_PROT
                    } else {
                        KIND_ABOVE
                    };
                    if self.face_t > 0.0 && -y < self.face_t {
                        let p = &st.pads[0];
                        if (x - p.cx).abs() < p.half_w + p.bar_h {
                            return (face_code(under), false);
                        }
                    }
                    return (under << KIND_SHIFT, false);
                }
                (0usize, y, false)
            }
            Layout::Bonded => {
                if y < 0.0 {
                    (0usize, -y, true)
                } else {
                    (1usize, y, false)
                }
            }
        };
        let pad = &st.pads[pi];
        if pad.in_cu_at(x, d) {
            // grain은 물결만큼 옮긴 좌표에서 찾는다(재료는 곧은 구조 그대로).
            let (gi, gd, gy, upper) = match &self.wave {
                Some(wv) if st.layout == Layout::Bonded => {
                    let gy = wv.grain_y(x, y);
                    if gy < 0.0 {
                        (0usize, -gy, gy, true)
                    } else {
                        (1usize, gy, gy, false)
                    }
                }
                _ => (pi, d, y, upper),
            };
            if gd < self.plan.max_depth[gi] {
                let list = if gi == 0 {
                    &self.plan.into_upper
                } else {
                    &self.plan.into_lower
                };
                if let Some(b) = find_bulge(list, x)
                    && b.contains(x, gd)
                {
                    return (b.src_raw, upper);
                }
            }
            return (self.grains[gi].raw_at(x, gy), upper);
        }
        let base = self.outside_zone(pi, pad, x, y, d);
        if self.face_t > 0.0 && pad.in_far_face_band(x, d, self.face_t) {
            return (face_code(zone_kind(base)), upper);
        }
        (base, upper)
    }

    /// 화소 좌표 `(u, v)`의 구역 코드와, 그 점이 접합선(윗면) 직선보다 위인지.
    #[inline]
    pub fn zone_at_px(&self, u: f64, v: f64) -> (u32, bool) {
        let (x, y) = self.st.frame.to_nm(u, v);
        (self.zone_at(x, y), y < 0.0)
    }

    /// 구역 코드를 "같은 밝기로 칠하는 것끼리 같은 값"인 칠 코드로 바꾼다.
    /// Cu는 밝기 묶음 번호, 나머지는 구역 코드 그대로다.
    #[inline]
    pub fn paint_code(&self, zone: u32) -> u32 {
        if zone_kind(zone) == KIND_CU {
            self.raws[zone as usize].class
        } else {
            zone
        }
    }
}

/// 화소 중심마다 구한 구역 지도.
#[derive(Debug, Clone)]
pub(crate) struct CenterZones {
    /// 구역 코드.
    pub zones: Vec<u32>,
    /// 접합선(윗면) 직선보다 위인지(0/1).
    pub above: Vec<u8>,
    /// 실제 접합면(물결선)보다 위쪽 pad 편인지(0/1). 물결이 없으면 `above`와 같다.
    pub upper: Vec<u8>,
}

/// 화소 중심마다 구역 코드를 구한다. 배열은 모두 길이가 `w * h`인 행 우선 배열이다.
pub(crate) fn center_zones(model: &Model, w: usize, h: usize) -> CenterZones {
    let mut zones = vec![0u32; w * h];
    let mut above = vec![0u8; w * h];
    let mut upper = vec![0u8; w * h];
    let bonded = model.st.layout == Layout::Bonded;
    for y in 0..h {
        let v = y as f64 + 0.5;
        let row = y * w;
        for x in 0..w {
            let (xn, yn) = model.st.frame.to_nm(x as f64 + 0.5, v);
            let (z, up) = model.zone_side_at(xn, yn);
            zones[row + x] = z;
            above[row + x] = (yn < 0.0) as u8;
            // 단독 pad는 "위쪽 pad"가 없으므로 직선 기준과 같게 둔다(Cu는 모두 윗면 아래다).
            upper[row + x] = if bonded { up as u8 } else { (yn < 0.0) as u8 };
        }
    }
    CenterZones {
        zones,
        above,
        upper,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn materials_of_default_bonded_pair() {
        let spec = SynthSpec::default();
        let m = Model::build(&spec).unwrap();
        // 위 pad 한가운데는 Cu.
        assert_eq!(zone_kind(m.zone_at(0.0, -400.0)), KIND_CU);
        assert_eq!(zone_kind(m.zone_at(0.0, 400.0)), KIND_CU);
        // 옆벽 바로 밖은 barrier, 더 밖은 절연막.
        assert_eq!(zone_kind(m.zone_at(1505.0, -10.0)), KIND_BARRIER);
        assert_eq!(zone_kind(m.zone_at(1600.0, -10.0)), KIND_DIEL);
        // 먼 쪽 면 밖에도 barrier가 있다.
        assert_eq!(zone_kind(m.zone_at(0.0, -808.0)), KIND_BARRIER);
        assert_eq!(zone_kind(m.zone_at(0.0, 808.0)), KIND_BARRIER);
        assert_eq!(zone_kind(m.zone_at(0.0, 830.0)), KIND_DIEL);
        // 위아래 조각은 다른 pad의 것이다.
        let up = m.zone_at(0.0, -1.0);
        let lo = m.zone_at(0.0, 1.0);
        assert_eq!(m.raws[up as usize].pad, 0);
        assert_eq!(m.raws[lo as usize].pad, 1);
    }

    #[test]
    fn single_pad_has_protective_layer_above() {
        let spec = SynthSpec {
            layout: Layout::Single,
            ..SynthSpec::default()
        };
        let m = Model::build(&spec).unwrap();
        assert_eq!(zone_kind(m.zone_at(0.0, -10.0)), KIND_PROT);
        assert_eq!(zone_kind(m.zone_at(5000.0, -10.0)), KIND_PROT);
        assert_eq!(zone_kind(m.zone_at(0.0, -2000.0)), KIND_ABOVE);
        assert_eq!(zone_kind(m.zone_at(0.0, 10.0)), KIND_CU);
        assert_eq!(zone_kind(m.zone_at(1505.0, 10.0)), KIND_BARRIER);
        assert_eq!(zone_kind(m.zone_at(0.0, 808.0)), KIND_BARRIER);
        assert_eq!(zone_kind(m.zone_at(3000.0, 10.0)), KIND_DIEL);
    }

    #[test]
    fn bulge_points_take_the_source_piece() {
        let mut spec = SynthSpec::default();
        spec.bridge.target_bif = 0.5;
        spec.bridge.merged_fraction = 0.0;
        let m = Model::build(&spec).unwrap();
        assert!(!m.plan.events.is_empty());
        for b in &m.plan.into_lower {
            let xc = 0.5 * (b.x0 + b.x1);
            // 접합선 바로 위(출발 조각)와 반타원 안은 같은 조각이다.
            let above = m.zone_at(xc, -0.01);
            let inside = m.zone_at(xc, 0.5 * b.depth);
            assert_eq!(above, b.src_raw);
            assert_eq!(inside, b.src_raw);
        }
        for b in &m.plan.into_upper {
            let xc = 0.5 * (b.x0 + b.x1);
            assert_eq!(m.zone_at(xc, 0.01), b.src_raw);
            assert_eq!(m.zone_at(xc, -0.5 * b.depth), b.src_raw);
        }
    }

    #[test]
    fn merged_pieces_share_a_class() {
        let mut spec = SynthSpec::default();
        spec.bridge.target_bif = 0.5;
        spec.bridge.merged_fraction = 1.0;
        spec.grain.twin_fraction = 0.0;
        let m = Model::build(&spec).unwrap();
        let merged: Vec<_> = m
            .plan
            .events
            .iter()
            .filter(|e| e.kind == crate::truth::BridgeKind::Merged)
            .collect();
        assert!(!merged.is_empty());
        for e in merged {
            let xc = 0.5 * (e.x0 + e.x1);
            let up = m.zone_at(xc, -0.01);
            let lo = m.zone_at(xc, 0.01);
            assert_ne!(up, lo);
            assert_eq!(m.paint_code(up), m.paint_code(lo));
        }
    }
}
