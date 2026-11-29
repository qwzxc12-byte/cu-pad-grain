//! 구조 기하: 물리 좌표(nm)와 화소 좌표 사이의 변환, pad 사다리꼴과 barrier, 절연막 구역.
//!
//! 구조 좌표계는 접합선(단독 pad는 윗면)이 `y = 0`, 아래가 `+y`다. 화소 좌표는
//! 화소 `(i, j)`가 `[i, i+1) x [j, j+1)`를 차지하는 실수 좌표계(화소 가장자리 좌표계)다.

use crate::dmath;
use crate::spec::{Layout, PadDims, SynthSpec};
use crate::truth::PadSide;

/// 물리 좌표(nm) <-> 화소 좌표 변환.
/// 순서: 세로 눌림(CASE 2) -> nm를 화소로 -> 화소 공간에서 회전 -> 평행 이동.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Frame {
    /// 가로 화소 크기(nm).
    pub px_nm: f64,
    /// 세로 화소 크기(nm) = `px_nm / 세로 눌림 배율`.
    pub py_nm: f64,
    /// 회전각의 코사인.
    pub cos: f64,
    /// 회전각의 사인.
    pub sin: f64,
    /// 구조 원점(물리 `(0, 0)`)의 화소 x.
    pub ox: f64,
    /// 구조 원점의 화소 y.
    pub oy: f64,
}

impl Frame {
    /// 물리 좌표를 화소 좌표로 바꾼다.
    #[inline]
    pub fn to_px(self, x: f64, y: f64) -> (f64, f64) {
        let sx = x / self.px_nm;
        let sy = y / self.py_nm;
        (
            self.ox + sx * self.cos - sy * self.sin,
            self.oy + sx * self.sin + sy * self.cos,
        )
    }

    /// 화소 좌표를 물리 좌표로 바꾼다.
    #[inline]
    pub fn to_nm(self, u: f64, v: f64) -> (f64, f64) {
        let dx = u - self.ox;
        let dy = v - self.oy;
        let sx = dx * self.cos + dy * self.sin;
        let sy = dy * self.cos - dx * self.sin;
        (sx * self.px_nm, sy * self.py_nm)
    }

    /// 물리 좌표의 직선 `y = 0`(접합선 또는 윗면)을 화소 좌표의 `y = y0 + slope * x`로 돌려준다.
    pub fn interface_line(self) -> (f64, f64) {
        let slope = self.sin / self.cos;
        (self.oy - self.ox * slope, slope)
    }
}

/// pad 먼 쪽 면에 붙는 좁은 Cu(stem). 옆벽이 수직인 직사각형이다.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Stem {
    /// 중심의 `x`(nm).
    pub cx: f64,
    /// 폭의 절반(nm).
    pub half_w: f64,
    /// 높이(nm). 깊이 `[pad.h, pad.h + h)`를 차지한다.
    pub h: f64,
}

/// pad 하나(사다리꼴 Cu와 그 둘레의 barrier, 고르면 먼 쪽 면의 stem).
#[derive(Debug, Clone, Copy)]
pub(crate) struct Pad {
    /// 어느 pad인지.
    pub side: PadSide,
    /// 접합면에서 pad 안쪽으로 가는 `y` 방향(아래 +1, 위 -1).
    pub dir: f64,
    /// 접합면 중심의 `x`(nm).
    pub cx: f64,
    /// 접합면 폭의 절반(nm).
    pub half_w: f64,
    /// 높이(nm).
    pub h: f64,
    /// 옆벽의 여접선. 깊이 `d`에서 한쪽 벽이 `d * cot`만큼 안으로 들어온다.
    pub cot: f64,
    /// barrier의 가로 두께(nm). 0이면 barrier가 없다.
    pub bar_h: f64,
    /// barrier의 먼 쪽 면 두께(nm). stem 옆벽(수직)의 가로 두께도 이 값이다.
    pub bar_t: f64,
    /// 먼 쪽 면의 stem.
    pub stem: Option<Stem>,
}

impl Pad {
    fn new(side: PadSide, dims: &PadDims, cx: f64, spec: &SynthSpec) -> Pad {
        let (bar_h, bar_t) = if spec.barrier.enabled && spec.barrier.thickness_nm > 0.0 {
            // 벽에 수직인 두께 t의 가로 두께는 t / sin(옆벽 각)이다.
            let (_, sin_wall) = dmath::sin_cos(dmath::deg_to_rad(90.0 - dims.sidewall_deg));
            (
                spec.barrier.thickness_nm / sin_wall,
                spec.barrier.thickness_nm,
            )
        } else {
            (0.0, 0.0)
        };
        Pad {
            side,
            dir: if side == PadSide::Upper { -1.0 } else { 1.0 },
            cx,
            half_w: 0.5 * dims.width_nm,
            h: dims.height_nm,
            cot: dims.cot(),
            bar_h,
            bar_t,
            stem: dims.stem.map(|s| Stem {
                cx: cx + s.offset_frac * dims.width_nm,
                half_w: 0.5 * s.width_frac * dims.width_nm,
                h: s.height_nm,
            }),
        }
    }

    /// 깊이 `d`(접합면에서 pad 안쪽으로 잰 거리, 0 이상)에서 `x`가 Cu 안인지(stem 포함).
    #[inline]
    pub fn in_cu_at(&self, x: f64, d: f64) -> bool {
        if d >= self.h {
            return match &self.stem {
                Some(s) if d < self.h + s.h => {
                    let dx = x - s.cx;
                    dx >= -s.half_w && dx < s.half_w
                }
                _ => false,
            };
        }
        let hw = self.half_w - d * self.cot;
        let dx = x - self.cx;
        dx >= -hw && dx < hw
    }

    /// 깊이 `d`에서 `x`가 barrier 바깥 윤곽 안인지(Cu인지는 따로 본다).
    #[inline]
    pub fn in_barrier_outline_at(&self, x: f64, d: f64) -> bool {
        if self.bar_t <= 0.0 {
            return false;
        }
        if d < self.h + self.bar_t {
            let hw = self.half_w - d * self.cot + self.bar_h;
            let dx = x - self.cx;
            if dx >= -hw && dx < hw {
                return true;
            }
        }
        match &self.stem {
            Some(s) if d >= self.h && d < self.h + s.h + self.bar_t => {
                let hw = s.half_w + self.bar_t;
                let dx = x - s.cx;
                dx >= -hw && dx < hw
            }
            _ => false,
        }
    }

    /// 넓은 부분(사다리꼴)의 Cu 넓이(nm^2). stem은 들어가지 않는다.
    pub fn area(&self) -> f64 {
        (2.0 * self.half_w - self.h * self.cot) * self.h
    }

    /// stem까지 넣은 Cu 넓이(nm^2).
    pub fn cu_area(&self) -> f64 {
        self.area() + self.stem.map_or(0.0, |s| 2.0 * s.half_w * s.h)
    }

    /// 접합면에서 잰 Cu의 가장 깊은 곳(stem 끝, stem이 없으면 먼 쪽 면).
    pub fn depth(&self) -> f64 {
        self.h + self.stem.map_or(0.0, |s| s.h)
    }

    /// Cu 끝(stem 끝, 없으면 먼 쪽 면)의 `y`.
    pub fn tip_y(&self) -> f64 {
        self.dir * self.depth()
    }

    /// 깊이 `[h, h + t)`의 먼 쪽 면 바로 바깥 선 자리인지(stem이 있으면 stem 둘레는 빼고 stem 끝 바깥을 더한다).
    #[inline]
    pub fn in_far_face_band(&self, x: f64, d: f64, t: f64) -> bool {
        let bar_side = self.bar_t;
        if d >= self.h && d < self.h + t {
            let hw = self.half_w - self.h * self.cot + self.bar_h;
            if (x - self.cx).abs() < hw {
                match &self.stem {
                    Some(s) if (x - s.cx).abs() < s.half_w + bar_side => {}
                    _ => return true,
                }
            }
        }
        match &self.stem {
            Some(s) => {
                let tip = self.h + s.h;
                d >= tip && d < tip + t && (x - s.cx).abs() < s.half_w + bar_side
            }
            None => false,
        }
    }

    /// 윤곽 꼭짓점(물리 좌표). 순서: 접합면 왼쪽, 접합면 오른쪽, 먼 쪽 오른쪽,
    /// (stem이 있으면 stem 오른쪽 뿌리, stem 오른쪽 끝, stem 왼쪽 끝, stem 왼쪽 뿌리,) 먼 쪽 왼쪽.
    pub fn outline_nm(&self) -> Vec<(f64, f64)> {
        let c = self.corners();
        let mut out = vec![c[0], c[1], c[2]];
        if let Some(s) = &self.stem {
            let far = self.far_y();
            let tip = self.tip_y();
            out.push((s.cx + s.half_w, far));
            out.push((s.cx + s.half_w, tip));
            out.push((s.cx - s.half_w, tip));
            out.push((s.cx - s.half_w, far));
        }
        out.push(c[3]);
        out
    }

    /// 접합면의 `x` 범위(왼쪽 끝, 오른쪽 끝).
    pub fn face(&self) -> (f64, f64) {
        (self.cx - self.half_w, self.cx + self.half_w)
    }

    /// 먼 쪽 면(접합면 반대쪽)의 `y`.
    pub fn far_y(&self) -> f64 {
        self.dir * self.h
    }

    /// 사다리꼴의 네 꼭짓점(물리 좌표). 순서: 접합면 왼쪽, 접합면 오른쪽, 먼 쪽 오른쪽, 먼 쪽 왼쪽.
    pub fn corners(&self) -> [(f64, f64); 4] {
        let inset = self.h * self.cot;
        let far = self.far_y();
        [
            (self.cx - self.half_w, 0.0),
            (self.cx + self.half_w, 0.0),
            (self.cx + self.half_w - inset, far),
            (self.cx - self.half_w + inset, far),
        ]
    }

    /// 깊이 `d`에서 점 `x`가 가까운 옆벽까지 남긴 가로 거리(nm). 음수면 Cu 밖이다.
    pub fn wall_clearance(&self, x: f64, d: f64) -> f64 {
        self.half_w - d * self.cot - (x - self.cx).abs()
    }
}

/// 절연막의 가로 구역. 층·가로 선·접합선의 가장자리마다 구역이 바뀐다.
#[derive(Debug, Clone)]
pub(crate) struct Dielectric {
    /// 구역 경계의 `y`(nm), 오름차순.
    ys: Vec<f64>,
    /// 구역별 밝기(접합선을 그리지 않는 `x` 구간).
    tone_plain: Vec<f32>,
    /// 구역별 밝기(접합선이 보이는 `x` 구간).
    tone_seam: Vec<f32>,
    /// 접합선을 그리지 않는 `x` 범위(pad 접합면과 barrier가 있는 구간).
    excl: (f64, f64),
}

impl Dielectric {
    fn new(spec: &SynthSpec, pads: &[Pad]) -> Dielectric {
        let d = &spec.dielectric;
        let bonded = spec.layout == Layout::Bonded;
        let seam_half = if bonded && d.bond_line.visible && d.bond_line.delta_dn != 0.0 {
            0.5 * d.bond_line.thickness_nm
        } else {
            0.0
        };
        let mut ys: Vec<f64> = Vec::new();
        for layer in &d.layers {
            if layer.thickness_nm > 0.0 {
                ys.push(layer.top_nm);
                ys.push(layer.top_nm + layer.thickness_nm);
            }
        }
        for line in &d.extra_lines {
            if line.thickness_nm > 0.0 {
                ys.push(line.y_nm - 0.5 * line.thickness_nm);
                ys.push(line.y_nm + 0.5 * line.thickness_nm);
            }
        }
        if seam_half > 0.0 {
            ys.push(-seam_half);
            ys.push(seam_half);
        }
        // 입력은 모두 유한한 값으로 검사했으므로 total_cmp로 줄 세워도 순서가 분명하다.
        ys.sort_by(f64::total_cmp);
        ys.dedup();

        let tone_at = |y: f64, with_seam: bool| -> f32 {
            let mut b = d.brightness;
            for layer in &d.layers {
                if layer.thickness_nm > 0.0
                    && y >= layer.top_nm
                    && y < layer.top_nm + layer.thickness_nm
                {
                    b = layer.brightness;
                }
            }
            for line in &d.extra_lines {
                if line.thickness_nm > 0.0 && (y - line.y_nm).abs() < 0.5 * line.thickness_nm {
                    b += line.delta_dn;
                }
            }
            if with_seam && seam_half > 0.0 && y.abs() < seam_half {
                b += d.bond_line.delta_dn;
            }
            b.clamp(0.0, 255.0) as f32
        };
        let n = ys.len();
        let mut tone_plain = Vec::with_capacity(n + 1);
        let mut tone_seam = Vec::with_capacity(n + 1);
        for k in 0..=n {
            // 구역을 대표하는 y: 양 끝 구역은 경계에서 1 nm 떨어진 점, 나머지는 가운데.
            let y = if n == 0 {
                0.0
            } else if k == 0 {
                ys[0] - 1.0
            } else if k == n {
                ys[n - 1] + 1.0
            } else {
                0.5 * (ys[k - 1] + ys[k])
            };
            tone_plain.push(tone_at(y, false));
            tone_seam.push(tone_at(y, true));
        }

        let mut lo = f64::INFINITY;
        let mut hi = f64::NEG_INFINITY;
        for p in pads {
            lo = lo.min(p.cx - p.half_w - p.bar_h);
            hi = hi.max(p.cx + p.half_w + p.bar_h);
        }
        Dielectric {
            ys,
            tone_plain,
            tone_seam,
            excl: (lo, hi),
        }
    }

    /// 점이 속한 구역 번호. 가로 경계를 하나 넘을 때마다, 접합선을 그리는 구간과 아닌 구간
    /// 사이를 넘을 때마다 번호가 달라진다.
    #[inline]
    pub fn zone(&self, x: f64, y: f64) -> u32 {
        let mut k = 0u32;
        for &b in &self.ys {
            if y >= b {
                k += 1;
            } else {
                break;
            }
        }
        let plain = x >= self.excl.0 && x < self.excl.1;
        k * 2 + plain as u32
    }

    /// 구역 번호의 밝기(DN).
    #[inline]
    pub fn tone(&self, zone: u32) -> f32 {
        let k = (zone / 2) as usize;
        let table = if zone & 1 == 1 {
            &self.tone_plain
        } else {
            &self.tone_seam
        };
        table.get(k).copied().unwrap_or(0.0)
    }
}

/// 구조 전체: pad들, 좌표 변환, 절연막 구역.
#[derive(Debug, Clone)]
pub(crate) struct Structure {
    /// pad 배치.
    pub layout: Layout,
    /// 단독이면 pad 하나, 접합 쌍이면 `[위, 아래]`.
    pub pads: Vec<Pad>,
    /// 좌표 변환.
    pub frame: Frame,
    /// 절연막 구역.
    pub diel: Dielectric,
    /// 보호층 두께(nm). 단독 pad에서만 쓴다.
    pub prot_thickness: f64,
}

impl Structure {
    /// 검사를 통과한 설정으로 구조를 만든다.
    pub fn new(spec: &SynthSpec) -> Structure {
        let pads = match spec.layout {
            Layout::Single => vec![Pad::new(PadSide::Single, &spec.single, 0.0, spec)],
            Layout::Bonded => vec![
                Pad::new(PadSide::Upper, &spec.upper, 0.5 * spec.misalign_nm, spec),
                Pad::new(PadSide::Lower, &spec.lower, -0.5 * spec.misalign_nm, spec),
            ],
        };
        // Cu를 둘러싼 상자의 중심(물리 좌표)을 영상의 지정한 자리에 놓는다.
        let mut x_lo = f64::INFINITY;
        let mut x_hi = f64::NEG_INFINITY;
        let mut y_lo: f64 = 0.0;
        let mut y_hi: f64 = 0.0;
        for p in &pads {
            x_lo = x_lo.min(p.cx - p.half_w);
            x_hi = x_hi.max(p.cx + p.half_w);
            y_lo = y_lo.min(p.tip_y());
            y_hi = y_hi.max(p.tip_y());
        }
        let xc = 0.5 * (x_lo + x_hi);
        let yc = 0.5 * (y_lo + y_hi);
        let (sin, cos) = dmath::sin_cos(dmath::deg_to_rad(spec.rotation_deg));
        let px_nm = spec.px_nm;
        let py_nm = spec.px_nm / spec.case.height_factor();
        let ax = spec.center_frac.0 * spec.width as f64;
        let ay = spec.center_frac.1 * spec.height as f64;
        let sx = xc / px_nm;
        let sy = yc / py_nm;
        let frame = Frame {
            px_nm,
            py_nm,
            cos,
            sin,
            ox: ax - (sx * cos - sy * sin),
            oy: ay - (sx * sin + sy * cos),
        };
        let diel = Dielectric::new(spec, &pads);
        Structure {
            layout: spec.layout,
            pads,
            frame,
            diel,
            prot_thickness: spec.protective.thickness_nm,
        }
    }

    /// Cu끼리 맞닿은 접합선 구간의 `x` 범위(접합 쌍). 단독 pad는 윗면 전체다.
    pub fn overlap(&self) -> (f64, f64) {
        let mut lo = f64::NEG_INFINITY;
        let mut hi = f64::INFINITY;
        for p in &self.pads {
            let (a, b) = p.face();
            lo = lo.max(a);
            hi = hi.min(b);
        }
        (lo, hi)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::spec::Case;

    #[test]
    fn frame_round_trip() {
        let mut spec = SynthSpec {
            rotation_deg: 1.5,
            case: Case::Case2,
            ..SynthSpec::default()
        };
        spec.center_frac = (0.4, 0.6);
        let st = Structure::new(&spec);
        for &(x, y) in &[(0.0, 0.0), (1234.5, -321.0), (-900.0, 777.0)] {
            let (u, v) = st.frame.to_px(x, y);
            let (x2, y2) = st.frame.to_nm(u, v);
            assert!((x - x2).abs() < 1e-9 && (y - y2).abs() < 1e-9);
        }
        // Cu 상자의 중심이 지정한 자리에 온다(대칭 구조라 중심은 물리 원점이다).
        let (u, v) = st.frame.to_px(0.0, 0.0);
        assert!((u - 0.4 * 1536.0).abs() < 1e-9);
        assert!((v - 0.6 * 1024.0).abs() < 1e-9);
        // 접합선이 구조 원점을 지난다.
        let (y0, slope) = st.frame.interface_line();
        assert!((y0 + slope * u - v).abs() < 1e-9);
        assert!((slope - (1.5f64).to_radians().tan()).abs() < 1e-12);
    }

    #[test]
    fn case2_squashes_height_only() {
        let spec = SynthSpec {
            case: Case::Case2,
            ..SynthSpec::default()
        };
        let st = Structure::new(&spec);
        let (u0, v0) = st.frame.to_px(0.0, 0.0);
        let (u1, v1) = st.frame.to_px(400.0, 800.0);
        assert!((u1 - u0 - 100.0).abs() < 1e-9);
        assert!((v1 - v0 - 200.0 * 0.788_010_753_606_722).abs() < 1e-9);
    }

    #[test]
    fn pad_membership() {
        let spec = SynthSpec::default();
        let st = Structure::new(&spec);
        let up = &st.pads[0];
        assert_eq!(up.side, PadSide::Upper);
        assert_eq!(up.dir, -1.0);
        assert!(up.in_cu_at(0.0, 10.0));
        assert!(up.in_cu_at(-1499.0, 0.5));
        assert!(!up.in_cu_at(-1501.0, 0.5));
        assert!(!up.in_cu_at(0.0, 800.0));
        // 깊이 700 nm에서는 벽이 700*cot(85도) = 61.2 nm 들어온다.
        assert!(!up.in_cu_at(1450.0, 700.0));
        assert!(up.in_cu_at(1430.0, 700.0));
        // barrier는 Cu 바로 밖에 있고 먼 쪽 면을 덮는다.
        assert!(up.in_barrier_outline_at(1505.0, 1.0));
        assert!(!up.in_barrier_outline_at(1530.0, 1.0));
        assert!(up.in_barrier_outline_at(0.0, 808.0));
        assert!(!up.in_barrier_outline_at(0.0, 820.0));
        let area = up.area();
        assert!((area - (3000.0 + 3000.0 - 2.0 * 800.0 * up.cot) * 0.5 * 800.0).abs() < 1e-6);
        assert_eq!(st.overlap(), (-1500.0, 1500.0));
    }

    #[test]
    fn dielectric_zones_change_at_every_boundary() {
        let mut spec = SynthSpec::default();
        spec.dielectric.layers.push(crate::spec::DielectricLayer {
            top_nm: 0.0,
            thickness_nm: 60.0,
            brightness: 90.0,
        });
        spec.dielectric
            .extra_lines
            .push(crate::spec::DielectricLine {
                y_nm: 400.0,
                thickness_nm: 8.0,
                delta_dn: -9.0,
            });
        let st = Structure::new(&spec);
        let d = &st.diel;
        let x_out = 3000.0; // pad 밖: 접합선이 보인다
        let z_far = d.zone(x_out, -500.0);
        let z_seam_top = d.zone(x_out, -2.0);
        let z_seam_bot = d.zone(x_out, 2.0);
        let z_layer = d.zone(x_out, 30.0);
        let z_below = d.zone(x_out, 200.0);
        let z_line = d.zone(x_out, 400.0);
        assert_eq!(d.tone(z_far), 72.0);
        assert_eq!(d.tone(z_seam_top), 72.0 - 14.0);
        assert_eq!(d.tone(z_seam_bot), 90.0 - 14.0);
        assert_eq!(d.tone(z_layer), 90.0);
        assert_eq!(d.tone(z_below), 72.0);
        assert_eq!(d.tone(z_line), 72.0 - 9.0);
        let zones = [z_far, z_seam_top, z_seam_bot, z_layer, z_below, z_line];
        for i in 0..zones.len() {
            for j in 0..i {
                assert_ne!(zones[i], zones[j]);
            }
        }
        // pad 접합면 구간에서는 접합선을 그리지 않는다.
        let z_in = d.zone(0.0, 2.0);
        assert_ne!(z_in, z_seam_bot);
        assert_eq!(d.tone(z_in), 90.0);
    }
}
