//! pad 하나의 grain 모형: Voronoi 조각과 그 안의 쌍정 띠.
//!
//! 쌍정 띠는 부모 조각을 가로지르는 곧고 폭이 일정한 띠다. 한 부모 안의 띠는 서로
//! 평행하고 겹치지 않는다. 띠의 법선 방향 좌표 `t = n . (p - 씨앗)`으로 보면 부모는
//! "조각 0, 띠 0, 조각 1, 띠 1, ..., 조각 k" 순서의 칸(slot)으로 나뉘고, 칸마다
//! 서로 다른 조각 번호(raw 번호)를 갖는다. Voronoi 조각이 볼록하므로 칸 하나는 한 덩어리다.

use crate::dmath;
use crate::model::stream;
use crate::noise::value_noise;
use crate::rng::{Rng, mix64};
use crate::spec::{SynthSpec, TwinOrientation};
use crate::voronoi::SeedSet;

/// grain 경계 휘기: 가장 가까운 씨앗을 찾기 전에 점을 매끄럽게 옮긴다.
/// 옮김의 기울기가 1보다 작아 공간이 찢어지지 않으므로 Voronoi 조각은 휘어도 한 덩어리다.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Warp {
    /// 최대 옮김(nm).
    amp: f64,
    /// 무늬 크기(nm).
    scale: f64,
    seed_x: u64,
    seed_y: u64,
}

impl Warp {
    /// 설정의 휘기 정도로 만든다. 0이면 `None`.
    fn new(spec: &SynthSpec, pad_index: usize) -> Option<Warp> {
        let g = &spec.grain;
        if g.boundary_warp <= 0.0 {
            return None;
        }
        let seed = mix64(spec.seed ^ mix64(stream::WARP + pad_index as u64));
        // 옮김의 기울기 상한: amp * 3 / scale = 0.15 * 3 / 0.6 = 0.75 < 1.
        Some(Warp {
            amp: g.boundary_warp * g.mean_size_nm,
            scale: 0.6 * g.mean_size_nm,
            seed_x: seed,
            seed_y: mix64(seed ^ 0x5A5A),
        })
    }

    #[inline]
    fn apply(&self, x: f64, y: f64) -> (f64, f64) {
        let u = x / self.scale;
        let v = y / self.scale;
        (
            x + self.amp * value_noise(self.seed_x, u, v),
            y + self.amp * value_noise(self.seed_y, u, v),
        )
    }
}

/// 쌍정 띠 하나: 법선 방향 좌표 `t`가 `[a, b)`인 곳.
///
/// 띠 방향 좌표 `s`(씨앗 기준)가 `[s_lo, s_hi]` 밖이면 띠가 없다(부모 grain 안에서 끝나는 띠).
/// 끝에서 `taper`만큼 안쪽까지는 폭이 곧게 좁아져 끝이 뾰족하다. 끝이 없으면 `s_lo = -inf`,
/// `s_hi = +inf`다.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Band {
    pub a: f64,
    pub b: f64,
    pub s_lo: f64,
    pub s_hi: f64,
    pub taper: f64,
}

impl Band {
    /// 부모를 끝까지 가로지르는 띠.
    fn through(a: f64, b: f64) -> Band {
        Band {
            a,
            b,
            s_lo: f64::NEG_INFINITY,
            s_hi: f64::INFINITY,
            taper: 1.0,
        }
    }

    /// 끝이 있는 띠인지.
    #[inline]
    fn has_ends(&self) -> bool {
        self.s_lo > f64::NEG_INFINITY || self.s_hi < f64::INFINITY
    }

    /// `t`가 `[a, b)` 안인 점이 띠 방향 좌표 `s`에서 실제로 띠 안인지(좁아진 끝 포함).
    #[inline]
    fn covers(&self, t: f64, s: f64) -> bool {
        let de = (s - self.s_lo).min(self.s_hi - s);
        if de <= 0.0 {
            return false;
        }
        let half = 0.5 * (self.b - self.a);
        let f = (de / self.taper).min(1.0);
        (t - (self.a + half)).abs() < half * f
    }
}

/// 부모 조각 하나의 쌍정 정보.
#[derive(Debug, Clone, Copy)]
pub(crate) struct ParentTwins {
    /// 띠에 수직인 단위 벡터(물리 좌표).
    pub nx: f64,
    pub ny: f64,
    /// `PadGrains::bands`에서 이 부모의 띠가 시작하는 자리.
    pub first: u32,
    /// 띠 수(0이면 쌍정이 없다).
    pub count: u32,
}

/// 조각(raw) 하나의 정보. 번호는 위·아래 pad를 통틀어 매긴다.
#[derive(Debug, Clone, Copy)]
pub(crate) struct RawInfo {
    /// 어느 pad의 조각인지(`Structure::pads`의 색인).
    pub pad: u8,
    /// 부모 Voronoi 조각의 번호(0부터, 전체에서 고유).
    pub parent: u32,
    /// 같은 밝기를 갖는 묶음의 번호. 부모 조각들은 한 묶음, 그 부모의 띠들은 다른 한 묶음이다.
    pub class: u32,
    /// 쌍정 띠이면 `(물리 폭 nm, 법선 x, 법선 y)`.
    pub band: Option<(f64, f64, f64)>,
}

/// pad 하나의 grain 모형.
#[derive(Debug, Clone)]
pub(crate) struct PadGrains {
    /// Voronoi 씨앗.
    pub seeds: SeedSet,
    /// 씨앗별 쌍정 정보.
    pub twins: Vec<ParentTwins>,
    /// 모든 띠(부모별로 `a` 오름차순).
    pub bands: Vec<Band>,
    /// 씨앗별 첫 raw 번호.
    pub raw_base: Vec<u32>,
    /// grain 경계 휘기.
    pub warp: Option<Warp>,
}

impl PadGrains {
    /// 물리 좌표 `(x, y)`가 속한 조각의 raw 번호. 점이 Cu 안인지는 따지지 않는다.
    /// 경계 휘기는 부모 조각을 찾을 때만 쓰고, 쌍정 띠는 옮기지 않은 좌표로 정해 곧게 둔다.
    #[inline]
    pub fn raw_at(&self, x: f64, y: f64) -> u32 {
        let k = match &self.warp {
            Some(wp) => {
                let (qx, qy) = wp.apply(x, y);
                self.seeds.nearest(qx, qy) as usize
            }
            None => self.seeds.nearest(x, y) as usize,
        };
        let tw = &self.twins[k];
        let base = self.raw_base[k];
        if tw.count == 0 {
            return base;
        }
        let (sx, sy) = self.seeds.xy[k];
        let t = (x - sx) * tw.nx + (y - sy) * tw.ny;
        let mut slot = 0u32;
        let first = tw.first as usize;
        for band in &self.bands[first..first + tw.count as usize] {
            if t < band.a {
                break;
            }
            if t < band.b {
                if !band.has_ends() {
                    slot += 1;
                } else {
                    // 띠 방향(법선에 수직) 좌표.
                    let s = -(x - sx) * tw.ny + (y - sy) * tw.nx;
                    if band.covers(t, s) {
                        slot += 1;
                    } else if t >= 0.5 * (band.a + band.b) {
                        // 띠가 끝난 자리: 가까운 쪽 부모 조각(같은 밝기 묶음)에 넣는다.
                        slot += 2;
                    }
                }
                break;
            }
            slot += 2;
        }
        base + slot
    }
}

/// 씨앗에 쌍정 띠를 얹어 pad 하나의 grain 모형을 만든다.
///
/// 쌍정을 가진 부모의 수는 `twin_fraction * 씨앗 수`를 반올림한 값으로 정확히 맞춘다.
/// 첫 띠는 씨앗을 품게 놓으므로 부모 조각 안에 반드시 나타난다. 띠 폭과 띠 사이 간격은
/// 화소로 `twin_min_width_px` 이상이 되게 키운다(CASE 2의 세로 눌림을 반영한다).
/// 만든 조각 정보는 `raws`에, 묶음 수는 `class_count`에 이어 붙인다.
/// 돌려주는 값은 `(grain 모형, 쌍정을 넣은 부모 수)`다.
pub(crate) fn build_pad_grains(
    pad_index: usize,
    spec: &SynthSpec,
    seeds: SeedSet,
    parent_base: u32,
    rng: &mut Rng,
    raws: &mut Vec<RawInfo>,
    class_count: &mut u32,
) -> (PadGrains, u32) {
    let n = seeds.len();
    let g = &spec.grain;
    let twinned_n = ((g.twin_fraction * n as f64).round() as usize).min(n);
    let mut order: Vec<u32> = (0..n as u32).collect();
    rng.shuffle(&mut order);
    let mut is_twinned = vec![false; n];
    for &k in &order[..twinned_n] {
        is_twinned[k as usize] = true;
    }

    let ky = spec.case.height_factor();
    let (w_lo, w_hi) = g.twin_width_nm;
    let (c_lo, c_hi) = g.twin_bands;
    let mut twins = Vec::with_capacity(n);
    let mut bands: Vec<Band> = Vec::new();
    let mut raw_base = Vec::with_capacity(n);
    for (k, &twinned) in is_twinned.iter().enumerate() {
        raw_base.push(raws.len() as u32);
        let parent = parent_base + k as u32;
        let piece_class = *class_count;
        *class_count += 1;
        if !twinned {
            twins.push(ParentTwins {
                nx: 1.0,
                ny: 0.0,
                first: bands.len() as u32,
                count: 0,
            });
            raws.push(RawInfo {
                pad: pad_index as u8,
                parent,
                class: piece_class,
                band: None,
            });
            continue;
        }
        let band_class = *class_count;
        *class_count += 1;
        let (nx, ny) = match g.twin_orientation {
            TwinOrientation::Random => rng.unit_vector(),
            TwinOrientation::NearHorizontal { spread_deg } => {
                // 가로 띠의 법선은 세로다. 법선을 ±spread만큼 기울인다.
                let a = dmath::deg_to_rad(spread_deg * (2.0 * rng.f64() - 1.0));
                dmath::sin_cos(a)
            }
        };
        let count = c_lo + rng.below((c_hi - c_lo) as u64 + 1) as u32;
        // 물리 폭 w인 띠의 화소 폭은 w / (px_nm * m_len)이다.
        let m_len = (nx * nx + (ny / ky) * (ny / ky)).sqrt();
        let w_floor = g.twin_min_width_px * spec.px_nm * m_len;
        let w_mean = (0.5 * (w_lo + w_hi)).max(w_floor);
        let first = bands.len();
        let w0 = rng.range(w_lo, w_hi).max(w_floor);
        let a0 = -rng.range(0.2, 0.8) * w0;
        bands.push(Band::through(a0, a0 + w0));
        let (mut neg, mut pos) = (a0, a0 + w0);
        for j in 1..count {
            let w = rng.range(w_lo, w_hi).max(w_floor);
            let gap = if g.twin_gap_spread > 0.0 {
                // 지수분포처럼: 짧은 간격이 잦고 가끔 길다.
                let e = -dmath::ln(1.0 - rng.f64());
                (w_mean * (0.25 + g.twin_gap_spread * e))
                    .min(6.0 * w_mean)
                    .max(w_floor)
            } else {
                (rng.range(0.6, 2.0) * w_mean).max(w_floor)
            };
            if j % 2 == 1 {
                let a = pos + gap;
                bands.push(Band::through(a, a + w));
                pos = a + w;
            } else {
                let b = neg - gap;
                bands.push(Band::through(b - w, b));
                neg = b - w;
            }
        }
        if g.twin_end_fraction > 0.0 {
            // 일부 띠를 부모 grain 안에서 끝낸다. 첫 띠(씨앗을 품은 띠)는 씨앗 자리에서 폭이 다 있게 둔다.
            let size = g.mean_size_nm;
            for (j, band) in bands[first..].iter_mut().enumerate() {
                if !rng.chance(g.twin_end_fraction) {
                    continue;
                }
                let taper = rng.range(0.2, 0.5) * size;
                let both = rng.chance(0.4);
                let low_side = rng.chance(0.5);
                if j == 0 {
                    let e1 = taper + rng.range(0.0, 0.5) * size;
                    let e2 = taper + rng.range(0.0, 0.5) * size;
                    if both {
                        band.s_lo = -e2;
                        band.s_hi = e1;
                    } else if low_side {
                        band.s_lo = -e1;
                    } else {
                        band.s_hi = e1;
                    }
                } else {
                    let c = rng.range(-0.45, 0.45) * size;
                    let len = rng.range(0.5, 1.1) * size;
                    if both {
                        band.s_lo = c - 0.5 * len;
                        band.s_hi = c + 0.5 * len;
                    } else if low_side {
                        band.s_lo = c;
                    } else {
                        band.s_hi = c;
                    }
                }
                band.taper = taper;
            }
        }
        bands[first..].sort_by(|p, q| p.a.total_cmp(&q.a));
        twins.push(ParentTwins {
            nx,
            ny,
            first: first as u32,
            count,
        });
        // 칸 순서: 조각 0, 띠 0, 조각 1, ..., 띠 count-1, 조각 count.
        for band in &bands[first..] {
            raws.push(RawInfo {
                pad: pad_index as u8,
                parent,
                class: piece_class,
                band: None,
            });
            raws.push(RawInfo {
                pad: pad_index as u8,
                parent,
                class: band_class,
                band: Some((band.b - band.a, nx, ny)),
            });
        }
        raws.push(RawInfo {
            pad: pad_index as u8,
            parent,
            class: piece_class,
            band: None,
        });
    }
    (
        PadGrains {
            seeds,
            twins,
            bands,
            raw_base,
            warp: Warp::new(spec, pad_index),
        },
        twinned_n as u32,
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::frame::Structure;
    use crate::voronoi::place_seeds;

    fn build(spec: &SynthSpec) -> (PadGrains, Vec<RawInfo>, u32, u32) {
        let st = Structure::new(spec);
        let pad = &st.pads[0];
        let seeds = place_seeds(pad, &spec.grain, &mut Rng::new(3)).unwrap();
        let mut raws = Vec::new();
        let mut classes = 0;
        let (pg, twinned) =
            build_pad_grains(0, spec, seeds, 0, &mut Rng::new(4), &mut raws, &mut classes);
        (pg, raws, classes, twinned)
    }

    #[test]
    fn no_twins_means_one_raw_per_seed() {
        let mut spec = SynthSpec::default();
        spec.grain.twin_fraction = 0.0;
        let (pg, raws, classes, twinned) = build(&spec);
        assert_eq!(twinned, 0);
        assert_eq!(raws.len(), pg.seeds.len());
        assert_eq!(classes as usize, pg.seeds.len());
        let (x, y) = pg.seeds.xy[5];
        assert_eq!(pg.raw_at(x, y), pg.raw_base[5]);
    }

    #[test]
    fn twin_slots_follow_band_order() {
        let mut spec = SynthSpec::default();
        spec.grain.twin_fraction = 1.0;
        spec.grain.twin_bands = (3, 3);
        let (pg, raws, classes, twinned) = build(&spec);
        let n = pg.seeds.len();
        assert_eq!(twinned as usize, n);
        assert_eq!(raws.len(), n * 7);
        assert_eq!(classes as usize, n * 2);
        for k in 0..n {
            let tw = pg.twins[k];
            assert_eq!(tw.count, 3);
            let bands = &pg.bands[tw.first as usize..(tw.first + 3) as usize];
            // 띠는 겹치지 않고 오름차순이다.
            assert!(bands[0].b < bands[1].a && bands[1].b < bands[2].a);
            // 씨앗은 띠 하나 안에 있다.
            assert!(bands.iter().any(|b| b.a < 0.0 && 0.0 < b.b));
            let base = pg.raw_base[k] as usize;
            for slot in 0..7 {
                let info = raws[base + slot];
                assert_eq!(info.band.is_some(), slot % 2 == 1);
                assert_eq!(info.parent, k as u32);
            }
            assert_eq!(raws[base].class, raws[base + 2].class);
            assert_eq!(raws[base + 1].class, raws[base + 3].class);
            assert_ne!(raws[base].class, raws[base + 1].class);
        }
        // 씨앗 자리는 그 부모의 띠(홀수 칸)에 속한다.
        for k in 0..n {
            let (x, y) = pg.seeds.xy[k];
            let raw = pg.raw_at(x, y);
            let slot = raw - pg.raw_base[k];
            assert!(slot < 7 && slot % 2 == 1, "slot {slot}");
        }
    }

    #[test]
    fn band_width_respects_pixel_floor() {
        let mut spec = SynthSpec::default();
        spec.grain.twin_fraction = 1.0;
        spec.grain.twin_width_nm = (2.0, 3.0); // 4 nm/px에서 1픽셀도 안 되는 폭
        spec.grain.twin_min_width_px = 3.0;
        spec.case = crate::spec::Case::Case2;
        let (_, raws, _, _) = build(&spec);
        let ky = spec.case.height_factor();
        for info in &raws {
            if let Some((w, nx, ny)) = info.band {
                let m_len = (nx * nx + (ny / ky) * (ny / ky)).sqrt();
                let w_px = w / (spec.px_nm * m_len);
                assert!(w_px >= 3.0 - 1e-9, "띠 폭 {w_px}px");
            }
        }
    }
}
