//! pad 안을 Voronoi 조각으로 나누기: 씨앗 놓기와 가장 가까운 씨앗 찾기.
//!
//! 세로로 긴 grain은 거리 척도를 바꿔 만든다: 물리 좌표 `(x, y)`를 `(x * sx, y * sy)`
//! (`sx = sqrt(aspect)`, `sy = 1 / sqrt(aspect)`)로 옮긴 "척도 공간"에서 보통의 Voronoi를
//! 만들면, 물리 좌표에서는 조각이 세로로 `aspect`배 길어진다. 넓이는 바뀌지 않는다.
//! 가장 가까운 씨앗은 격자 버킷으로 찾는다.

use crate::dmath::PI;
use crate::error::SynthError;
use crate::frame::Pad;
use crate::rng::Rng;
use crate::spec::{GrainSpec, MAX_GRAINS_PER_PAD};

/// 버킷 격자의 모양(척도 공간).
#[derive(Debug, Clone, Copy)]
struct GridGeom {
    x0: f64,
    y0: f64,
    cell: f64,
    nx: usize,
    ny: usize,
}

impl GridGeom {
    /// 점이 속한 칸(격자 밖이면 가장 가까운 칸).
    #[inline]
    fn cell_of(&self, qx: f64, qy: f64) -> (usize, usize) {
        let fx = ((qx - self.x0) / self.cell).floor();
        let fy = ((qy - self.y0) / self.cell).floor();
        let i = if fx > 0.0 {
            (fx as usize).min(self.nx - 1)
        } else {
            0
        };
        let j = if fy > 0.0 {
            (fy as usize).min(self.ny - 1)
        } else {
            0
        };
        (i, j)
    }

    /// 가장 가까운 점을 찾는다. `(거리 제곱, 번호)`를 돌려주고 점이 없으면 번호가 `u32::MAX`다.
    /// 거리가 같으면 번호가 작은 쪽을 고른다.
    #[inline]
    fn nearest<'a, F>(&self, pts: &[(f64, f64)], qx: f64, qy: f64, items: F) -> (f64, u32)
    where
        F: Fn(usize) -> &'a [u32],
    {
        let (ci, cj) = self.cell_of(qx, qy);
        let (ci, cj) = (ci as isize, cj as isize);
        let (nx, ny) = (self.nx as isize, self.ny as isize);
        // (거리 제곱, 번호)
        let mut best = (f64::INFINITY, u32::MAX);
        let scan = |i: isize, j: isize, best: &mut (f64, u32)| {
            for &k in items((j * nx + i) as usize) {
                let (px, py) = pts[k as usize];
                let dx = px - qx;
                let dy = py - qy;
                let d2 = dx * dx + dy * dy;
                if d2 < best.0 || (d2 == best.0 && k < best.1) {
                    *best = (d2, k);
                }
            }
        };
        let max_r = nx.max(ny);
        let mut r: isize = 0;
        while r <= max_r {
            let (i0, i1, j0, j1) = (ci - r, ci + r, cj - r, cj + r);
            let ia = i0.max(0);
            let ib = i1.min(nx - 1);
            if j0 >= 0 {
                for i in ia..=ib {
                    scan(i, j0, &mut best);
                }
            }
            if r > 0 {
                if j1 < ny {
                    for i in ia..=ib {
                        scan(i, j1, &mut best);
                    }
                }
                let ja = (j0 + 1).max(0);
                let jb = (j1 - 1).min(ny - 1);
                if i0 >= 0 {
                    for j in ja..=jb {
                        scan(i0, j, &mut best);
                    }
                }
                if i1 < nx {
                    for j in ja..=jb {
                        scan(i1, j, &mut best);
                    }
                }
            }
            // 아직 보지 않은 칸의 점은 모두 r칸 넘게 떨어져 있다.
            if best.1 != u32::MAX {
                let reach = r as f64 * self.cell;
                if best.0 <= reach * reach {
                    break;
                }
            }
            r += 1;
        }
        best
    }
}

/// pad 하나의 씨앗 묶음.
#[derive(Debug, Clone)]
pub(crate) struct SeedSet {
    /// 씨앗의 물리 좌표(nm).
    pub xy: Vec<(f64, f64)>,
    /// 씨앗의 척도 공간 좌표.
    q: Vec<(f64, f64)>,
    sx: f64,
    sy: f64,
    geom: GridGeom,
    /// 칸별 시작 위치(`items`의 색인). 길이는 칸 수 + 1.
    start: Vec<u32>,
    /// 칸 순서로 늘어놓은 씨앗 번호.
    items: Vec<u32>,
}

impl SeedSet {
    /// 씨앗 수.
    pub fn len(&self) -> usize {
        self.xy.len()
    }

    /// 물리 좌표 `(x, y)`에서 가장 가까운 씨앗의 번호(척도 공간의 거리 기준).
    #[inline]
    pub fn nearest(&self, x: f64, y: f64) -> u32 {
        let (_, k) = self.geom.nearest(&self.q, x * self.sx, y * self.sy, |c| {
            &self.items[self.start[c] as usize..self.start[c + 1] as usize]
        });
        k
    }
}

/// pad 안에 씨앗을 놓는다.
///
/// 조각 수는 `pad 넓이 / (pi/4 * mean_size^2)`를 반올림한 값(최소 1)이고 씨앗은 모두 Cu 안에
/// 놓으므로, 조각의 평균 넓이는 `pad 넓이 / 조각 수`로 정확히 정해진다.
/// 씨앗마다 후보 여러 개 가운데 다른 씨앗과 pad 가장자리에서 가장 먼 것을 고른다
/// (후보가 많을수록 크기가 고르다).
pub(crate) fn place_seeds(
    pad: &Pad,
    grain: &GrainSpec,
    rng: &mut Rng,
) -> Result<SeedSet, SynthError> {
    let area = pad.cu_area();
    let grain_area = 0.25 * PI * grain.mean_size_nm * grain.mean_size_nm;
    let want = (area / grain_area).round();
    if want > MAX_GRAINS_PER_PAD as f64 {
        return Err(SynthError::TooManyGrains {
            count: if want < 1.0e18 { want as u64 } else { u64::MAX },
            max: MAX_GRAINS_PER_PAD,
        });
    }
    let n = if want >= 1.0 { want as usize } else { 1 };

    let sx = grain.aspect.sqrt();
    let sy = 1.0 / sx;
    let pitch = (area / n as f64).sqrt();
    // 척도 공간에서 pad를 둘러싼 상자.
    let bx0 = (pad.cx - pad.half_w) * sx;
    let bw = 2.0 * pad.half_w * sx;
    let by0 = pad.tip_y().min(0.0) * sy;
    let depth = pad.depth();
    let bh = depth * sy;
    let mut cell = pitch;
    let (nx, ny) = loop {
        let nx = (bw / cell).floor() + 1.0;
        let ny = (bh / cell).floor() + 1.0;
        if nx * ny <= 4.0 * n as f64 + 4096.0 {
            break (nx as usize, ny as usize);
        }
        cell *= 1.5;
    };
    let geom = GridGeom {
        x0: bx0,
        y0: by0,
        cell,
        nx,
        ny,
    };

    // 옆벽까지의 가로 여유를 척도 공간의 수직 거리로 바꾸는 배율.
    let wall_scale = {
        let a = pad.cot * sx;
        sx * sy / (a * a + sy * sy).sqrt()
    };
    let candidates = 1 + ((1.0 - grain.size_spread) * 11.0).round() as usize;
    let min_sep = 0.3 * pitch;

    let mut buckets: Vec<Vec<u32>> = vec![Vec::new(); nx * ny];
    let mut xy: Vec<(f64, f64)> = Vec::with_capacity(n);
    let mut q: Vec<(f64, f64)> = Vec::with_capacity(n);
    for _ in 0..n {
        // (점수, 가장 가까운 씨앗까지 거리, 물리 x, 물리 y)
        let mut best: Option<(f64, f64, f64, f64)> = None;
        let mut tries = 0usize;
        loop {
            // Cu 안의 고른 점 하나(거부 표본).
            let (x, d) = loop {
                let d = rng.f64() * depth;
                let x = pad.cx + (2.0 * rng.f64() - 1.0) * pad.half_w;
                if pad.in_cu_at(x, d) {
                    break (x, d);
                }
            };
            let y = d * pad.dir;
            let (d2, _) = geom.nearest(&q, x * sx, y * sy, |c| buckets[c].as_slice());
            let near = d2.sqrt();
            let edge = match &pad.stem {
                None => (d * sy)
                    .min((pad.h - d) * sy)
                    .min(pad.wall_clearance(x, d) * wall_scale),
                Some(s) => {
                    let in_stem_cols = (x - s.cx).abs() < s.half_w;
                    let tip = pad.h + s.h;
                    if d >= pad.h {
                        // stem 안: 끝 면과 수직 옆벽까지.
                        ((tip - d) * sy).min((s.half_w - (x - s.cx).abs()) * sx)
                    } else {
                        // 넓은 부분: stem 바로 위면 먼 쪽 면 대신 stem 끝까지 잰다.
                        let far = if in_stem_cols { tip - d } else { pad.h - d };
                        (d * sy)
                            .min(far * sy)
                            .min(pad.wall_clearance(x, d) * wall_scale)
                    }
                }
            };
            let score = near.min(2.0 * edge);
            tries += 1;
            if tries <= candidates {
                if best.is_none_or(|b| score > b.0) {
                    best = Some((score, near, x, y));
                }
                if tries < candidates {
                    continue;
                }
                // 후보를 다 봤다. 고른 것이 다른 씨앗에 너무 붙어 있으면 조금 더 찾는다.
                if best.is_some_and(|b| b.1 >= min_sep) {
                    break;
                }
            } else {
                if near >= min_sep && edge >= 0.1 * pitch {
                    best = Some((score, near, x, y));
                    break;
                }
                if tries >= candidates + 16 {
                    break;
                }
            }
        }
        let (_, _, x, y) = best.unwrap_or((0.0, 0.0, pad.cx, 0.5 * pad.far_y()));
        let k = xy.len() as u32;
        let (ci, cj) = geom.cell_of(x * sx, y * sy);
        buckets[cj * nx + ci].push(k);
        xy.push((x, y));
        q.push((x * sx, y * sy));
    }

    // 버킷을 한 줄로 편다.
    let mut start = Vec::with_capacity(nx * ny + 1);
    let mut items = Vec::with_capacity(n);
    start.push(0u32);
    for b in &buckets {
        items.extend_from_slice(b);
        start.push(items.len() as u32);
    }
    Ok(SeedSet {
        xy,
        q,
        sx,
        sy,
        geom,
        start,
        items,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::frame::Structure;
    use crate::spec::SynthSpec;

    fn brute(set: &SeedSet, x: f64, y: f64) -> u32 {
        let (qx, qy) = (x * set.sx, y * set.sy);
        let mut best = (f64::INFINITY, u32::MAX);
        for (k, &(px, py)) in set.q.iter().enumerate() {
            let d2 = (px - qx) * (px - qx) + (py - qy) * (py - qy);
            if d2 < best.0 {
                best = (d2, k as u32);
            }
        }
        best.1
    }

    #[test]
    fn nearest_matches_brute_force() {
        for (aspect, spread) in [(1.0, 0.5), (2.5, 1.0), (0.5, 0.0)] {
            let mut spec = SynthSpec::default();
            spec.grain.aspect = aspect;
            spec.grain.size_spread = spread;
            spec.grain.mean_size_nm = 120.0;
            let st = Structure::new(&spec);
            let pad = &st.pads[0];
            let mut rng = Rng::new(11);
            let set = place_seeds(pad, &spec.grain, &mut rng).unwrap();
            assert!(set.len() > 100);
            let mut probe = Rng::new(99);
            for _ in 0..5000 {
                // pad 상자보다 조금 넓게 찔러 본다(격자 밖 점 포함).
                let x = pad.cx + (2.0 * probe.f64() - 1.0) * (pad.half_w + 300.0);
                let y = -probe.f64() * (pad.h + 300.0) + 150.0;
                assert_eq!(set.nearest(x, y), brute(&set, x, y));
            }
        }
    }

    #[test]
    fn seed_count_follows_area_and_seeds_are_inside() {
        let spec = SynthSpec::default();
        let st = Structure::new(&spec);
        let pad = &st.pads[1];
        let mut rng = Rng::new(5);
        let set = place_seeds(pad, &spec.grain, &mut rng).unwrap();
        let expect = (pad.area() / (0.25 * PI * 300.0 * 300.0)).round() as usize;
        assert_eq!(set.len(), expect);
        for &(x, y) in &set.xy {
            assert!(pad.in_cu_at(x, y * pad.dir));
        }
        // 씨앗끼리 너무 붙지 않는다.
        let pitch = (pad.area() / set.len() as f64).sqrt();
        for (i, a) in set.xy.iter().enumerate() {
            for b in &set.xy[..i] {
                let d = ((a.0 - b.0).powi(2) + (a.1 - b.1).powi(2)).sqrt();
                assert!(d > 0.2 * pitch, "씨앗 간격 {d}");
            }
        }
    }

    #[test]
    fn huge_grain_gives_one_seed_and_tiny_grain_is_rejected() {
        let mut spec = SynthSpec::default();
        spec.grain.mean_size_nm = 50_000.0;
        let st = Structure::new(&spec);
        let set = place_seeds(&st.pads[0], &spec.grain, &mut Rng::new(1)).unwrap();
        assert_eq!(set.len(), 1);
        assert_eq!(set.nearest(123.0, -45.0), 0);

        spec.grain.mean_size_nm = 1.0;
        let err = place_seeds(&st.pads[0], &spec.grain, &mut Rng::new(1)).unwrap_err();
        assert!(matches!(err, SynthError::TooManyGrains { .. }));
    }
}
