//! 화소로 그리기와 화질 열화: 초표본 그리기, 무늬, 흐림, 커튼 줄무늬, 밝기 기울기, 잡음, 양자화.
//!
//! 모든 단계는 화소를 정해진 순서로 한 번씩 계산하므로 결과가 실행마다 같다.

use crate::dmath;
use crate::model::{
    KIND_ABOVE, KIND_BARRIER, KIND_CU, KIND_DIEL, KIND_FACE, KIND_LAYER, KIND_PROT, Model, stream,
    zone_index, zone_kind,
};
use crate::noise::{lattice, value_noise};
use crate::rng::{Rng, mix64};
use crate::spec::SynthSpec;
use crate::truth::CurtainRecord;

/// 구역 코드의 밝기를 찾는 표.
pub(crate) struct Palette<'a> {
    model: &'a Model,
    class_tone: &'a [f32],
    barrier: f32,
    protective: f32,
    above: f32,
    face: f32,
    strata: Vec<f32>,
}

impl<'a> Palette<'a> {
    /// 푼 설정과 묶음별 밝기로 표를 만든다.
    pub fn new(model: &'a Model, spec: &SynthSpec, class_tone: &'a [f32]) -> Palette<'a> {
        Palette {
            model,
            class_tone,
            barrier: spec.barrier.brightness as f32,
            protective: spec.protective.brightness as f32,
            above: spec.protective.above_brightness as f32,
            face: spec.edges.face_line_brightness as f32,
            strata: spec.strata.iter().map(|s| s.brightness as f32).collect(),
        }
    }

    /// 구역 코드의 밝기(DN).
    #[inline]
    pub fn tone(&self, zone: u32) -> f32 {
        match zone_kind(zone) {
            KIND_CU => self.class_tone[self.model.raws[zone as usize].class as usize],
            KIND_BARRIER => self.barrier,
            KIND_DIEL => self.model.st.diel.tone(zone_index(zone)),
            KIND_PROT => self.protective,
            KIND_LAYER => self
                .strata
                .get(zone_index(zone) as usize)
                .copied()
                .unwrap_or(self.above),
            KIND_FACE => self.face,
            _ => self.above,
        }
    }
}

/// Cu 밖 구역 가운데 grain 밝기를 정할 때 피하면 좋은 재료의 밝기(barrier·빈 배경은 뺀다).
/// grain 밝기를 정하기 전에 부르므로 Cu 밝기 표가 필요 없다.
pub(crate) fn surround_tone(model: &Model, spec: &SynthSpec, zone: u32) -> Option<f32> {
    match zone_kind(zone) {
        KIND_DIEL => Some(model.st.diel.tone(zone_index(zone))),
        KIND_PROT => Some(spec.protective.brightness as f32),
        KIND_LAYER => spec
            .strata
            .get(zone_index(zone) as usize)
            .map(|s| s.brightness as f32),
        KIND_FACE => Some(spec.edges.face_line_brightness as f32),
        KIND_ABOVE | KIND_BARRIER | KIND_CU => None,
        _ => None,
    }
}

/// grain 안 얼룩·기울기를 묶음마다 정해 둔 표.
struct Shading {
    blotch: f64,
    blotch_scale: f64,
    tilt: f64,
    /// 묶음별 `(얼룩 씨앗, 기울기 x, 기울기 y)`. 기울기는 nm당 DN.
    per_class: Vec<(u64, f64, f64)>,
}

impl Shading {
    fn new(model: &Model, spec: &SynthSpec) -> Option<Shading> {
        let t = &spec.tone;
        if t.blotch_dn <= 0.0 && t.tilt_dn <= 0.0 {
            return None;
        }
        let base = mix64(spec.effects_seed() ^ stream::BLOTCH);
        let size = spec.grain.mean_size_nm;
        let per_class = (0..model.class_count as u64)
            .map(|c| {
                let s = mix64(base ^ c.wrapping_mul(0x9E37_79B9_7F4A_7C15));
                let u = (s >> 11) as f64 * (1.0 / 9_007_199_254_740_992.0);
                let mag = 0.4 + 0.6 * ((mix64(s ^ 0x77) >> 11) as f64 / 9_007_199_254_740_992.0);
                let (sn, cs) = dmath::sin_cos(2.0 * dmath::PI * u);
                (s, t.tilt_dn * mag * cs / size, t.tilt_dn * mag * sn / size)
            })
            .collect();
        Some(Shading {
            blotch: t.blotch_dn,
            blotch_scale: (t.blotch_scale * size).max(1e-6),
            tilt: t.tilt_dn,
            per_class,
        })
    }

    /// 묶음 `class`의 물리 좌표 `(xn, yn)`에서 더할 밝기.
    #[inline]
    fn at(&self, model: &Model, class: usize, xn: f64, yn: f64) -> f64 {
        let Some(&(seed, gx, gy)) = self.per_class.get(class) else {
            return 0.0;
        };
        let mut v = 0.0;
        if self.blotch > 0.0 {
            let u = xn / self.blotch_scale;
            let w = yn / self.blotch_scale;
            let coarse = value_noise(seed, u, w);
            let fine = value_noise(seed ^ 0x3C, 2.3 * u, 2.3 * w);
            v += self.blotch * (0.75 * coarse + 0.25 * fine);
        }
        if self.tilt > 0.0 {
            let (rx, ry) = model.class_ref.get(class).copied().unwrap_or((0.0, 0.0));
            v += gx * (xn - rx) + gy * (yn - ry);
        }
        v
    }
}

/// Cu 화소마다 번호 지도의 최종 밝기 묶음을 적은 배열(Cu 밖은 `u32::MAX`)을 만든다.
/// 부스러기를 이웃 grain에 넣은 화소는 모형이 말하는 묶음과 다르고, 영상은 이 값으로 그린다.
pub(crate) fn pixel_classes(labels: &[u32], class_of_label: &[u32]) -> Vec<u32> {
    labels
        .iter()
        .map(|&l| {
            if l == 0 {
                u32::MAX
            } else {
                class_of_label
                    .get(l as usize - 1)
                    .copied()
                    .unwrap_or(u32::MAX)
            }
        })
        .collect()
}

/// 초표본 점 하나의 Cu 밝기 묶음을 번호 지도에 맞춘다.
///
/// 점의 모형 묶음 `c`가 둘레 3x3 화소의 최종 묶음 가운데 있으면 그대로 쓴다. 없고, 둘레에
/// 모형 묶음이 `c`였다가 다른 grain에 넣어진 부스러기 화소가 있으면 그 화소의 최종 묶음을 쓴다.
/// 둘 다 아니면(화소 중심에 하나도 잡히지 않은 얇은 조각) `own`(그 화소의 최종 묶음)을 쓴다.
/// 그래서 Cu 화소의 밝기는 늘 둘레 번호 지도에 있는 grain 밝기의 섞음이다.
#[inline]
fn remap_class(
    c: u32,
    own: u32,
    model: &Model,
    zones: &[u32],
    final_class: &[u32],
    w: usize,
    (x0, x1, y0, y1): (usize, usize, usize, usize),
) -> u32 {
    let mut moved = None;
    for yy in y0..=y1 {
        for xx in x0..=x1 {
            let j = yy * w + xx;
            let f = final_class[j];
            if f == c {
                return c;
            }
            if moved.is_none() && f != u32::MAX && model.paint_code(zones[j]) == c {
                moved = Some(f);
            }
        }
    }
    match moved {
        Some(f) => f,
        None if own != u32::MAX => own,
        None => c,
    }
}

/// 잡음·흐림을 넣기 전의 영상을 그린다.
///
/// 받는 것: 모형, 설정, 화소 중심의 구역 코드(`w * h`), 묶음별 밝기, 화소별 최종 묶음
/// (`pixel_classes`, 번호 지도에서 만든 것).
/// 돌려주는 것: 스캔 영역의 밝기(DN, 행 우선). 둘레 8화소가 모두 같은 것으로 칠해지는
/// 화소는 그 밝기를 그대로 쓰고, 경계에 걸친 화소는 `supersample`x`supersample`개 점의
/// 평균으로 덮임 비율을 반영한다. Cu에는 얼룩, 보호층에는 거친 무늬를 얹는다.
/// Cu 화소의 밝기는 번호 지도의 grain 밝기다(부스러기를 넣은 화소도 받은 grain의 밝기).
pub(crate) fn render_base(
    model: &Model,
    spec: &SynthSpec,
    zones: &[u32],
    class_tone: &[f32],
    final_class: &[u32],
) -> Vec<f32> {
    let (w, h) = (spec.width, spec.height);
    let palette = Palette::new(model, spec, class_tone);
    let shading = Shading::new(model, spec);
    let paint: Vec<u32> = zones
        .iter()
        .zip(final_class.iter())
        .map(|(&z, &c)| {
            if zone_kind(z) == KIND_CU && c != u32::MAX {
                c
            } else {
                model.paint_code(z)
            }
        })
        .collect();
    let class_tone_of = |c: u32| class_tone.get(c as usize).copied().unwrap_or(0.0);
    let ss = spec.supersample.max(1) as usize;
    let inv = 1.0 / ss as f64;
    let norm = 1.0 / (ss * ss) as f32;
    let mottle = spec.tone.mottle_dn;
    let mottle_scale = spec.tone.mottle_scale_nm;
    let texture = spec.protective.texture_dn;
    let texture_scale = spec.protective.texture_scale_nm;
    let seed_a = mix64(spec.effects_seed() ^ stream::TEXTURE);
    let seed_b = mix64(seed_a ^ 0x51);
    let seed_c = mix64(seed_a ^ 0x52);
    let frame = &model.st.frame;
    let dark = spec.protective.bottom_dark_dn;
    let dark_nm = spec.protective.bottom_dark_nm.max(1e-6);
    let any_edge = spec.strata.iter().any(|s| s.edge_dn != 0.0);

    let mut img = vec![0.0f32; w * h];
    for y in 0..h {
        let y0 = y.saturating_sub(1);
        let y1 = (y + 1).min(h - 1);
        for x in 0..w {
            let i = y * w + x;
            let p = paint[i];
            let x0 = x.saturating_sub(1);
            let x1 = (x + 1).min(w - 1);
            let mut flat = true;
            'scan: for yy in y0..=y1 {
                let row = &paint[yy * w + x0..=yy * w + x1];
                for &q in row {
                    if q != p {
                        flat = false;
                        break 'scan;
                    }
                }
            }
            let zone = zones[i];
            let is_cu = zone_kind(zone) == KIND_CU && final_class[i] != u32::MAX;
            let mut value = if flat || ss == 1 {
                if is_cu {
                    class_tone_of(final_class[i])
                } else {
                    palette.tone(zone)
                }
            } else {
                let mut sum = 0.0f32;
                for sy in 0..ss {
                    let v = y as f64 + (sy as f64 + 0.5) * inv;
                    for sx in 0..ss {
                        let u = x as f64 + (sx as f64 + 0.5) * inv;
                        let z = model.zone_at_px(u, v).0;
                        sum += if zone_kind(z) == KIND_CU {
                            let c = model.raws[z as usize].class;
                            let c = remap_class(
                                c,
                                final_class[i],
                                model,
                                zones,
                                final_class,
                                w,
                                (x0, x1, y0, y1),
                            );
                            class_tone_of(c)
                        } else {
                            palette.tone(z)
                        };
                    }
                }
                sum * norm
            };
            match zone_kind(zone) {
                KIND_CU if mottle > 0.0 || shading.is_some() => {
                    let (xn, yn) = frame.to_nm(x as f64 + 0.5, y as f64 + 0.5);
                    if mottle > 0.0 {
                        let coarse = value_noise(seed_a, xn / mottle_scale, yn / mottle_scale);
                        let fine =
                            value_noise(seed_b, 2.7 * xn / mottle_scale, 2.7 * yn / mottle_scale);
                        value += (mottle * (0.7 * coarse + 0.3 * fine)) as f32;
                    }
                    if let Some(sh) = &shading {
                        let class = if is_cu {
                            final_class[i]
                        } else {
                            model.raws[zone as usize].class
                        };
                        value += sh.at(model, class as usize, xn, yn) as f32;
                    }
                }
                KIND_PROT if texture > 0.0 || dark != 0.0 => {
                    let (xn, yn) = frame.to_nm(x as f64 + 0.5, y as f64 + 0.5);
                    if texture > 0.0 {
                        let grainy = value_noise(seed_b, xn / texture_scale, yn / texture_scale);
                        let white = lattice(seed_c, x as i64, y as i64);
                        value += (texture * (0.55 * grainy + 0.45 * white)) as f32;
                    }
                    if dark != 0.0 {
                        // 윗면(y = 0)에서 위로 dark_nm까지 곧게 줄어드는 어두운 띠.
                        let f = (1.0 - (-yn).max(0.0) / dark_nm).max(0.0);
                        value -= (dark * f) as f32;
                    }
                }
                KIND_LAYER if any_edge => {
                    if let Some(s) = spec.strata.get(zone_index(zone) as usize)
                        && s.edge_dn != 0.0
                    {
                        let (_, yn) = frame.to_nm(x as f64 + 0.5, y as f64 + 0.5);
                        // 구조 쪽 가장자리: 층이 아래에 있으면 위 끝, 위에 있으면 아래 끝.
                        let bottom = s.top_nm + s.thickness_nm;
                        let dd = if s.top_nm.abs() <= bottom.abs() {
                            yn - s.top_nm
                        } else {
                            bottom - yn
                        };
                        let r = dd.max(0.0) / s.edge_nm.max(1e-6);
                        if r < 40.0 {
                            value += (s.edge_dn * dmath::exp(-r)) as f32;
                        }
                    }
                }
                _ => {}
            }
            img[i] = value;
        }
    }
    img
}

/// 가우시안 흐림(가로·세로로 나눠 한 번씩). 가장자리는 끝 화소를 이어 붙인 것으로 본다.
/// `sigma`가 0.05보다 작으면 아무것도 하지 않는다.
pub(crate) fn gaussian_blur(img: &mut [f32], w: usize, h: usize, sigma: f64) {
    if sigma < 0.05 {
        return;
    }
    gaussian_blur_xy(img, w, h, sigma, sigma);
}

/// 가로 시그마 `sx`, 세로 시그마 `sy`의 가우시안 흐림. 0.05보다 작은 쪽은 거르지 않는다.
/// 두 시그마가 같으면 `gaussian_blur`와 바이트까지 같다.
pub(crate) fn gaussian_blur_xy(img: &mut [f32], w: usize, h: usize, sx: f64, sy: f64) {
    if w == 0 || h == 0 {
        return;
    }
    if sx >= 0.05 {
        let kernel = gauss_kernel(sx);
        let mut line = vec![0.0f32; w];
        for y in 0..h {
            let row = &mut img[y * w..(y + 1) * w];
            for (x, out) in line.iter_mut().enumerate() {
                let mut acc = kernel[0] * row[x];
                for (k, &kv) in kernel.iter().enumerate().skip(1) {
                    let left = row[x.saturating_sub(k)];
                    let right = row[(x + k).min(w - 1)];
                    acc += kv * (left + right);
                }
                *out = acc;
            }
            row.copy_from_slice(&line);
        }
    }
    if sy < 0.05 {
        return;
    }
    let kernel = gauss_kernel(sy);
    // 세로: 출력 행 하나를 위아래 행의 가중 합으로 만든다.
    let src = img.to_vec();
    for y in 0..h {
        let out = &mut img[y * w..(y + 1) * w];
        let centre = &src[y * w..(y + 1) * w];
        for (o, &c) in out.iter_mut().zip(centre.iter()) {
            *o = kernel[0] * c;
        }
        for (k, &kv) in kernel.iter().enumerate().skip(1) {
            let ya = y.saturating_sub(k);
            let yb = (y + k).min(h - 1);
            let up = &src[ya * w..(ya + 1) * w];
            let down = &src[yb * w..(yb + 1) * w];
            for ((o, &a), &b) in out.iter_mut().zip(up.iter()).zip(down.iter()) {
                *o += kv * (a + b);
            }
        }
    }
}

/// 가우시안 흐림의 한쪽 절반 가중치(가운데부터, 합이 1이 되게 맞춘 것). `sigma`는 0.05 이상이어야 한다.
pub(crate) fn gauss_kernel(sigma: f64) -> Vec<f32> {
    let radius = ((3.0 * sigma).ceil() as usize).clamp(1, 64);
    let mut kernel: Vec<f64> = (0..=radius)
        .map(|k| dmath::exp(-0.5 * (k as f64 / sigma) * (k as f64 / sigma)))
        .collect();
    let total: f64 = kernel[0] + 2.0 * kernel[1..].iter().sum::<f64>();
    for k in kernel.iter_mut() {
        *k /= total;
    }
    kernel.iter().map(|&k| k as f32).collect()
}

/// 커튼 줄무늬 하나(답에 적는 값 + 그릴 때만 쓰는 값).
#[derive(Debug, Clone, Copy)]
pub(crate) struct Curtain {
    pub record: CurtainRecord,
    /// 시작점에서 세기가 다 올라올 때까지의 길이(화소).
    onset_px: f64,
    /// 세로 세기 변화의 씨앗.
    seed: u64,
}

/// 설정에 따라 커튼 줄무늬를 뽑는다. 줄무늬 수가 0이거나 세기가 0이면 빈 목록이다.
pub(crate) fn make_curtains(spec: &SynthSpec, rng: &mut Rng) -> Vec<Curtain> {
    let q = &spec.degrade;
    let mut out = Vec::new();
    if q.curtain_count == 0 || q.curtain_strength_dn <= 0.0 {
        return out;
    }
    let (w, h) = (spec.width as f64, spec.height as f64);
    for _ in 0..q.curtain_count {
        let x_center_px = rng.range(0.0, w);
        let width_px = rng.range(q.curtain_width_px.0, q.curtain_width_px.1);
        let sign = if rng.chance(0.5) { 1.0 } else { -1.0 };
        let amplitude_dn = sign * q.curtain_strength_dn * rng.range(0.5, 1.0);
        let y_start_px = rng.range(-0.3 * h, 0.5 * h);
        let onset_px = rng.range(8.0, 40.0);
        let seed = rng.next_u64();
        out.push(Curtain {
            record: CurtainRecord {
                x_center_px,
                width_px,
                amplitude_dn,
                y_start_px,
                y_end_px: h,
                thin: false,
            },
            onset_px,
            seed,
        });
    }
    out
}

/// 커튼 줄무늬를 영상에 더한다. 줄무늬는 시작점 아래로 이어지고 세기가 세로로 천천히 변한다.
pub(crate) fn apply_curtains(img: &mut [f32], w: usize, h: usize, curtains: &[Curtain]) {
    if w == 0 || h == 0 {
        return;
    }
    let slow = (h as f64 / 3.0).max(8.0);
    for c in curtains {
        let r = c.record;
        let sigma = (r.width_px / 2.355).max(0.2);
        let reach = (3.0 * sigma).ceil();
        let xa = (r.x_center_px - reach).floor().max(0.0);
        let xb = (r.x_center_px + reach).ceil().min(w as f64 - 1.0);
        if xb < xa {
            continue;
        }
        let (xa, xb) = (xa as usize, xb as usize);
        let profile: Vec<f32> = (xa..=xb)
            .map(|x| {
                let off = (x as f64 + 0.5 - r.x_center_px) / sigma;
                (r.amplitude_dn * dmath::exp(-0.5 * off * off)) as f32
            })
            .collect();
        for y in 0..h {
            let yc = y as f64 + 0.5;
            let t = (yc - r.y_start_px) / c.onset_px;
            if t <= 0.0 {
                continue;
            }
            let t = t.min(1.0);
            let ramp = t * t * (3.0 - 2.0 * t);
            let envelope = (ramp * (0.75 + 0.25 * value_noise(c.seed, yc / slow, 0.5))) as f32;
            let row = &mut img[y * w + xa..=y * w + xb];
            for (v, &p) in row.iter_mut().zip(profile.iter()) {
                *v += envelope * p;
            }
        }
    }
}

/// 전체 밝기 기울기를 더한다(영상 가운데에서 0, 끝에서 끝까지 `gx`·`gy` DN).
pub(crate) fn apply_gradient(img: &mut [f32], w: usize, h: usize, gx: f64, gy: f64) {
    if (gx == 0.0 && gy == 0.0) || w == 0 || h == 0 {
        return;
    }
    for y in 0..h {
        let fy = gy * ((y as f64 + 0.5) / h as f64 - 0.5);
        let row = &mut img[y * w..(y + 1) * w];
        for (x, v) in row.iter_mut().enumerate() {
            let fx = gx * ((x as f64 + 0.5) / w as f64 - 0.5);
            *v += (fx + fy) as f32;
        }
    }
}

/// 잡음을 더한다: 표준편차 `sigma`의 고른 잡음과, 밝기에 비례하는(`ratio * 밝기`) 잡음.
/// 행마다 따로 씨앗을 주므로 행을 어떤 순서로 계산해도 결과가 같다.
pub(crate) fn apply_noise(img: &mut [f32], w: usize, h: usize, seed: u64, sigma: f64, ratio: f64) {
    if (sigma <= 0.0 && ratio <= 0.0) || w == 0 {
        return;
    }
    for y in 0..h {
        let mut rng = Rng::fork(seed, stream::NOISE + ((y as u64) << 12));
        let row = &mut img[y * w..(y + 1) * w];
        for v in row.iter_mut() {
            let signal = (*v as f64).max(0.0) * ratio;
            let sd = (sigma * sigma + signal * signal).sqrt();
            *v = (*v as f64 + sd * rng.normal()) as f32;
        }
    }
}

/// 0~255로 자르고 8비트로 반올림한다.
pub(crate) fn quantize8(img: &[f32]) -> Vec<u8> {
    img.iter()
        .map(|&v| {
            let q = if v.is_nan() { 0.0 } else { v.clamp(0.0, 255.0) };
            (q + 0.5) as u8
        })
        .collect()
}

/// 0~255로 자른 값을 0~65535로 펴서(255 -> 65535) 16비트로 반올림한다.
pub(crate) fn quantize16(img: &[f32]) -> Vec<u16> {
    img.iter()
        .map(|&v| {
            let q = if v.is_nan() { 0.0 } else { v.clamp(0.0, 255.0) };
            (q as f64 * 257.0 + 0.5) as u16
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn blur_keeps_flat_images_and_total_brightness() {
        let (w, h) = (40, 30);
        let mut flat = vec![100.0f32; w * h];
        gaussian_blur(&mut flat, w, h, 1.6);
        for &v in &flat {
            assert!((v - 100.0).abs() < 1e-3);
        }
        // 한 점은 가우시안으로 퍼지고 합은 그대로다.
        let mut dot = vec![0.0f32; w * h];
        dot[15 * w + 20] = 1000.0;
        gaussian_blur(&mut dot, w, h, 1.5);
        let sum: f32 = dot.iter().sum();
        assert!((sum - 1000.0).abs() < 0.5, "합 {sum}");
        let peak = dot[15 * w + 20];
        let expect = 1000.0 / (2.0 * std::f32::consts::PI * 1.5 * 1.5);
        assert!((peak - expect).abs() / expect < 0.03, "{peak} vs {expect}");
        assert!((dot[15 * w + 21] - dot[15 * w + 19]).abs() < 1e-4);
        assert!((dot[14 * w + 20] - dot[16 * w + 20]).abs() < 1e-4);
        assert!((dot[14 * w + 20] - dot[15 * w + 19]).abs() < 1e-3);
        // 시그마 0은 그대로 둔다.
        let mut same = dot.clone();
        gaussian_blur(&mut same, w, h, 0.0);
        assert_eq!(same, dot);
    }

    #[test]
    fn blur_handles_tiny_images() {
        let mut one = vec![7.0f32];
        gaussian_blur(&mut one, 1, 1, 2.0);
        assert!((one[0] - 7.0).abs() < 1e-4);
        let mut row = vec![1.0f32, 2.0, 3.0];
        gaussian_blur(&mut row, 3, 1, 1.0);
        assert!(row[0] < row[1] && row[1] < row[2]);
    }

    #[test]
    fn noise_has_requested_sigma_and_is_row_independent() {
        let (w, h) = (300, 200);
        let mut img = vec![100.0f32; w * h];
        apply_noise(&mut img, w, h, 5, 8.0, 0.0);
        let n = (w * h) as f64;
        let mean: f64 = img.iter().map(|&v| v as f64).sum::<f64>() / n;
        let var: f64 = img
            .iter()
            .map(|&v| (v as f64 - mean) * (v as f64 - mean))
            .sum::<f64>()
            / n;
        assert!((mean - 100.0).abs() < 0.2);
        assert!((var.sqrt() - 8.0).abs() < 0.2, "sd {}", var.sqrt());
        // 같은 씨앗이면 같은 잡음, 아래 행만 따로 계산해도 같은 값.
        let mut tail = vec![100.0f32; w];
        let mut rng = Rng::fork(5, stream::NOISE + (199u64 << 12));
        for v in tail.iter_mut() {
            *v = (*v as f64 + 8.0 * rng.normal()) as f32;
        }
        assert_eq!(&img[199 * w..], &tail[..]);
        // 신호 비례 잡음: 밝기 200에서 비율 0.05면 표준편차 10.
        let mut bright = vec![200.0f32; w * h];
        apply_noise(&mut bright, w, h, 6, 0.0, 0.05);
        let mean: f64 = bright.iter().map(|&v| v as f64).sum::<f64>() / n;
        let var: f64 = bright
            .iter()
            .map(|&v| (v as f64 - mean) * (v as f64 - mean))
            .sum::<f64>()
            / n;
        assert!((var.sqrt() - 10.0).abs() < 0.3, "sd {}", var.sqrt());
    }

    #[test]
    fn quantisers_clip_and_round() {
        let v = [
            -5.0f32,
            0.0,
            0.49,
            0.5,
            127.6,
            254.5,
            255.0,
            300.0,
            f32::NAN,
        ];
        assert_eq!(quantize8(&v), vec![0, 0, 0, 1, 128, 255, 255, 255, 0]);
        let q16 = quantize16(&v);
        assert_eq!(q16[0], 0);
        assert_eq!(q16[6], 65535);
        assert_eq!(q16[7], 65535);
        assert_eq!(q16[4], (127.6f32 as f64 * 257.0 + 0.5) as u16);
    }

    #[test]
    fn gradient_is_zero_mean_ramp() {
        let (w, h) = (10, 4);
        let mut img = vec![0.0f32; w * h];
        apply_gradient(&mut img, w, h, 20.0, -8.0);
        let sum: f32 = img.iter().sum();
        assert!(sum.abs() < 1e-3);
        assert!((img[9] - img[0] - 18.0).abs() < 1e-4);
        assert!((img[3 * w] - img[0] + 6.0).abs() < 1e-4);
    }

    #[test]
    fn curtains_start_below_their_start_row() {
        let mut spec = SynthSpec {
            width: 200,
            height: 300,
            ..SynthSpec::default()
        };
        spec.degrade.curtain_count = 5;
        spec.degrade.curtain_strength_dn = 10.0;
        let curtains = make_curtains(&spec, &mut Rng::new(3));
        assert_eq!(curtains.len(), 5);
        let (w, h) = (200, 300);
        let mut img = vec![0.0f32; w * h];
        apply_curtains(&mut img, w, h, &curtains[..1]);
        let r = curtains[0].record;
        assert!(r.amplitude_dn.abs() >= 5.0 && r.amplitude_dn.abs() <= 10.0);
        let xc = (r.x_center_px.floor() as usize).min(w - 1);
        for y in 0..h {
            let v = img[y * w + xc];
            if (y as f64 + 0.5) <= r.y_start_px {
                assert_eq!(v, 0.0);
            } else if (y as f64) > r.y_start_px + 45.0 {
                // 다 올라온 뒤에는 진폭의 절반 이상이고 부호가 같다.
                assert!(v * r.amplitude_dn as f32 > 0.0);
                assert!(v.abs() >= 0.35 * r.amplitude_dn.abs() as f32, "y={y}: {v}");
            }
        }
        // 줄무늬에서 먼 열은 그대로다.
        let far = if xc > w / 2 { 0 } else { w - 1 };
        if (far as f64 - r.x_center_px).abs() > 3.0 * r.width_px {
            assert!((0..h).all(|y| img[y * w + far].abs() < 1e-3));
        }
        // 세기 0이면 줄무늬가 없다.
        spec.degrade.curtain_strength_dn = 0.0;
        assert!(make_curtains(&spec, &mut Rng::new(3)).is_empty());
    }
}
