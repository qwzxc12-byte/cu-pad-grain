//! 합성 Cu pad 단면 이미지 생성기: 답(grain 번호 지도, pad 윤곽, 접합선)을 정확히 아는 시험 이미지를 만든다.
//!
//! 외부 crate 없이 표준 라이브러리와 `pg_img`만 쓴다.
//!
//! # 쓰는 법
//!
//! ```
//! use pg_synth::{generate, Case, Layout, Look, Preset, SynthSpec};
//!
//! // 사전 설정으로 작은 접합 쌍 이미지를 만든다.
//! let spec = SynthSpec::preset(Preset::Normal, Layout::Bonded, Case::Case1, 7, 320, 200);
//! let out = generate(&spec).unwrap();
//! assert_eq!((out.gray8.w, out.gray8.h), (320, 200));
//! // 답: grain 번호 지도, Cu 마스크, 접합선, 화소의 실제 크기 등.
//! let truth = &out.truth;
//! assert_eq!(truth.grains.len() as u32, *truth.labels.data.iter().max().unwrap());
//! assert!(truth.bond_line.is_some());
//!
//! // 모습을 바꾼 것(나노쌍정: grain 안에 촘촘한 가로 줄).
//! let spec = SynthSpec::preset_with_look(
//!     Preset::Clean, Look::Nanotwin, Layout::Single, Case::Case2, 7, 320, 200,
//! );
//! assert!(generate(&spec).is_ok());
//! ```
//!
//! 실제 이온 채널링 이미지처럼 보이게 하는 사전 설정은 [`Preset`](열화 정도)과 [`Look`](grain 모습)을
//! 따로 고른다(`SynthSpec::preset_with_look`). 값의 표는 사전 설정 모듈 문서에 있다. 사전 설정은
//! pad 치수·자리·옆벽 각, 층 간격, 흐림 세기, 접합면 선 같은 구조와 생김새도 씨앗마다 흔든다.
//! 실제 대상의 단면 모양(CASE 1 십자 접합, CASE 2 직사각형·사다리꼴·T자)은 [`Shape`]로 고른다
//! (`SynthSpec::preset_shape`, `cross_joint`, `rect_pad`, `trapezoid_pad`, `t_pad`).
//!
//! # 만드는 순서
//!
//! 1. 설정을 푼다: barrier 모습을 밝기로 바꾸고, 씨앗으로 뽑은 노출(gain, offset)을 모든 재료 밝기와
//!    grain 밝기 범위에 넣는다.
//! 2. 물리 좌표(nm)에서 구조를 정한다: pad 사다리꼴(고르면 먼 쪽 면에 계단으로 붙는 좁은 stem,
//!    [`StemSpec`]), barrier, 절연막 층과 접합선, 보호층, 영상 폭 전체의 층, Cu 면 바로 바깥의 선.
//! 3. pad마다 따로 Voronoi 조각으로 나눈다(stem도 같은 조각 지도라 grain이 계단을 넘어 이어질 수 있다.
//!    경계 휘기를 켜면 공간을 매끄럽게 비틀어 경계가 휜다).
//! 4. 쌍정 띠를 넣는다(방향은 무작위 또는 거의 가로, 일부는 grain 안에서 뾰족하게 끝난다).
//!    띠로 갈라진 부모 조각은 서로 다른 grain이 되고, 띠가 끝난 자리에서 이어진 조각은 한 grain이다.
//! 5. 접합면 넘김을 목표 BIF에 맞춰 넣는다(반타원 또는 다각형으로 파고들기, 위아래 조각 합치기).
//! 6. 화소 중심마다 어느 조각인지 정해 grain 번호 지도를 만들고(본체와 떨어진 몇 화소의 부스러기는
//!    맞닿은 grain에 넣는다), 이웃 관계에 맞춰 밝기를 준다(보장 차, 약한 경계, 보이지 않는 경계).
//! 7. 번호 지도의 grain 밝기로 그린다. 경계 화소는 초표본으로 덮임 비율을 반영하되 점마다 번호 지도에
//!    있는 grain 밝기를 쓴다. grain마다 얼룩·기울기를, 보호층·층 가장자리에 밝기 변화를 얹는다.
//!    Cu-Cu 접합면 선, pore와 턱 모서리 틈, 재질 경계 흐림 -> 흐림(자리마다 시그마가 조금 다를 수 있다)
//!    -> (흐림 뒤에 그리게 한 pore) -> 가는 커튼(일부는 맨 위 재질 경계나 pore 아래에서 시작)
//!    -> 넓은 줄무늬·밝기 기울기 -> 가로 줄 잡음 -> 잡음(흰 잡음 + 세로 결이 있을 수 있는 상관 잡음,
//!    세기는 밝기에 따라 바뀔 수 있다) -> 0~255 자르기 순서로 열화한 뒤 데이터 바를 붙인다.
//!
//! 7단계의 효과는 모두 영상만 바꾸고 답의 지도(번호 지도·Cu 마스크·재료 지도)는 바꾸지 않는다.
//! pore 자리도 둘레 grain의 번호이고, 구멍은 `Truth::void_mask`에 따로 적는다. 효과를 모두 끄면
//! Cu 화소의 영상 밝기는 그 화소 번호의 grain 밝기(`GrainRecord::tone`)와 같다.
//!
//! # 접합면 물결과 넘김의 뜻
//!
//! Cu-Cu 접합면에 물결을 넣으면(`BondSpec::wave_amplitude_px`) grain 구조 전체가 접합면 둘레에서
//! 세로로 함께 휜다(찢어지지 않는다). 답의 접합선 `Truth::bond_line`은 물결의 평균인 직선 그대로이고,
//! 실제 접합면은 `Truth::bond_interface_px`다. `GrainRecord::spans_bond`와 `Truth::bridges`는
//! 실제 접합면을 넘었는지로 정하므로, 물결 때문에 직선 너머로 나온 얇은 조각만 가진 grain은
//! "넘은 grain"이 아니다. 위·아래 pad 마스크는 직선으로 나눈 것이다.
//!
//! CASE 2는 물리 좌표에서 만든 구조를 세로만 `sin(52도)`배로 눌러 그린다. 회전·흐림·잡음·커튼은
//! 화소 공간에서 넣는다. 같은 설정이면 언제 어디서 돌려도 영상과 답이 바이트까지 같다.
//! 새 효과의 설정이 모두 기본값(꺼짐)이면 이전 판과 같은 영상과 답이 나온다.

mod bridge;
mod databar;
mod dmath;
mod effects;
mod error;
mod frame;
mod grains;
mod label;
mod model;
mod noise;
mod preset;
mod render;
mod resolve;
pub mod rng;
mod spec;
mod tone;
mod truth;
mod voronoi;

use pg_img::{Image, Labels, Mask};

pub use error::SynthError;
pub use preset::{
    LOOK_COLUMNAR, LOOK_EQUIAXED, LOOK_NANOTWIN, Look, LookValues, PRESET_CLEAN, PRESET_DEGRADED,
    PRESET_FOV_NM, PRESET_LAYER_NM, PRESET_NOISE_EXPONENT, PRESET_NOISE_REF_DN, PRESET_NORMAL,
    PRESET_TARGET_BIF, Preset, PresetValues, Shape,
};
pub use spec::{
    BarrierLook, BarrierSpec, BondLineLook, BondLineSpec, BondSpec, BridgeSpec, CASE2_TILT_DEG,
    Case, DegradeSpec, DielectricLayer, DielectricLine, DielectricSpec, EdgeSpec, ExposureSpec,
    GrainSpec, InterfaceVoidSpec, Layout, MAX_GRAINS_PER_PAD, MAX_PIXELS, MIN_GRAIN_PX, PadDims,
    PoreSpec, ProtectiveSpec, StemSpec, Stratum, SynthSpec, ToneSpec, TwinOrientation,
    case2_height_factor,
};
pub use truth::{
    BridgeKind, BridgeRecord, CdTruth, CurtainRecord, GrainRecord, LinePx, NeighborPair, PadSide,
    Sidewall, SynthImage, Truth, TwinBandInfo, VoidKind, VoidRecord, WallSide, material,
};

use crate::frame::Pad;
use crate::label::Labeled;
use crate::model::{
    KIND_BARRIER, KIND_CU, KIND_LAYER, KIND_PROT, Model, center_zones, material_kind, stream,
};
use crate::rng::Rng;

/// 설정대로 합성 이미지와 답을 만든다.
///
/// 받는 것: 설정(`SynthSpec`). 길이는 nm, 각도는 도, 밝기는 DN이다.
/// 돌려주는 것: 8비트 영상(요청하면 16비트 영상도)과 답(`Truth`). 영상과 답의 지도는
/// 폭이 `spec.width`, 높이가 `spec.height + spec.databar_px`다.
/// 오류: 숫자가 아닌 값·범위를 벗어난 값·서로 맞지 않는 치수(`validate` 참고),
/// 너무 큰 영상, 너무 많은 grain, 영상 안에 Cu가 하나도 없는 경우,
/// 노출을 넣은 뒤 grain 밝기 범위가 너무 좁아진 경우.
pub fn generate(spec: &SynthSpec) -> Result<SynthImage, SynthError> {
    spec.validate()?;
    let resolved = resolve::resolve(spec)?;
    let spec = &resolved.spec;
    let model = Model::build(spec)?;
    let (w, h) = (spec.width, spec.height);

    let cz = center_zones(&model, w, h);
    let surround = |z: u32| render::surround_tone(&model, spec, z);
    let lab = label::label_grains(&model, &cz.zones, &cz.upper, w, h, &surround);
    if lab.count == 0 {
        return Err(SynthError::NoCopperInImage);
    }
    let mut tone_rng = Rng::fork(spec.seed, stream::TONE);
    let tones = tone::assign_tones(spec, &model, &lab, &mut tone_rng);

    // 구조를 그리고 물리적인 흠(접합면 선, 구멍, 재질 경계 흐림)을 넣은 뒤 흐린다.
    let zones = &cz.zones;
    // Cu 화소는 번호 지도의 최종 묶음으로 칠한다(부스러기를 넣은 화소도 영상과 답이 맞는다).
    let final_class = render::pixel_classes(&lab.labels, &lab.class_of_label);
    let mut img = render::render_base(&model, spec, zones, &tones.class_tone, &final_class);
    drop(final_class);
    effects::cu_bond_line(&mut img, zones, w, h, &model, spec);
    let fx_seed = spec.effects_seed();
    let voids = effects::make_voids(spec, &model);
    // pore는 흐림 전에(이전 동작) 또는 흐림 뒤에 또렷하게 그린다.
    let mut void_mask = if spec.pores.after_blur {
        Vec::new()
    } else {
        effects::paint_voids(&mut img, w, h, &model, &voids)
    };
    effects::material_transition(&mut img, zones, w, h, spec.edges.transition_sigma_px);
    effects::blur_with_variation(
        &mut img,
        w,
        h,
        spec.degrade.blur_sigma_px,
        spec.degrade.blur_vary,
        fx_seed,
    );
    if spec.pores.after_blur {
        void_mask = effects::paint_voids(&mut img, w, h, &model, &voids);
    }
    // 접합면 void는 흐림 뒤에 그린다(설정이 없으면 아무것도 하지 않는다).
    let lenses = effects::make_interface_voids(spec, &model);
    let interface_void_mask = effects::paint_interface_voids(&mut img, w, h, &model, spec, &lenses);
    // 가는 커튼은 흐린 뒤에 넣는다(실제 이미지에서 1~2화소로 또렷하다).
    let anchors =
        if spec.degrade.thin_curtain_anchor_fraction > 0.0 && spec.degrade.thin_curtain_count > 0 {
            effects::CurtainAnchors::new(zones, w, h, &model, &voids)
        } else {
            effects::CurtainAnchors::default()
        };
    let mut thin_rng = Rng::fork(fx_seed, stream::THIN_CURTAIN);
    let thin = effects::make_thin_curtains(spec, &mut thin_rng, &anchors);
    effects::apply_thin_curtains(&mut img, w, h, &thin, spec.degrade.thin_curtain_ref_dn);
    // 영상 장치의 흠: 넓은 줄무늬, 밝기 기울기, 줄 잡음, 잡음.
    let mut curtain_rng = Rng::fork(fx_seed, stream::CURTAIN);
    let curtains = render::make_curtains(spec, &mut curtain_rng);
    render::apply_curtains(&mut img, w, h, &curtains);
    render::apply_gradient(
        &mut img,
        w,
        h,
        spec.degrade.gradient_x_dn,
        spec.degrade.gradient_y_dn,
    );
    effects::apply_line_noise(&mut img, w, h, fx_seed, spec.degrade.line_noise_dn);
    effects::apply_noise_model(
        &mut img,
        w,
        h,
        fx_seed,
        &effects::NoiseModel::from_spec(&spec.degrade),
    );

    // 양자화하고 데이터 바를 붙인다.
    let bar_h = spec.databar_px;
    let total_h = h + bar_h;
    let bar = if bar_h > 0 {
        databar::render_databar(&databar::DatabarInfo {
            width: w,
            height: bar_h,
            px_nm: spec.px_nm,
            tilt_deg: match spec.case {
                Case::Case1 => CASE2_TILT_DEG,
                Case::Case2 => 0.0,
            },
        })
    } else {
        Vec::new()
    };
    let mut data8 = render::quantize8(&img);
    data8.extend_from_slice(&bar);
    let gray8 = image_from(w, total_h, data8)?;
    let gray16 = if spec.bits16 {
        let mut data16 = render::quantize16(&img);
        data16.extend(bar.iter().map(|&v| v as u16 * 257));
        Some(image_from(w, total_h, data16)?)
    } else {
        None
    };
    drop(img);

    let mut records: Vec<CurtainRecord> = curtains.iter().map(|c| c.record).collect();
    records.extend(thin.iter().map(|c| c.record));
    let extras = Extras {
        curtains: records,
        voids: voids.iter().map(|v| v.record(&model)).collect(),
        void_mask,
        interface_void_mask,
        interface_void_count: lenses.len(),
        gain: resolved.gain,
        offset: resolved.offset,
    };
    let truth = build_truth(spec, &model, &cz, lab, &tones, extras)?;
    Ok(SynthImage {
        gray8,
        gray16,
        truth,
    })
}

/// 길이가 맞는 자료로 영상을 만든다(크기는 이미 검사했으므로 실패하지 않는다).
fn image_from<T: Copy>(w: usize, h: usize, data: Vec<T>) -> Result<Image<T>, SynthError> {
    let len = data.len() as u64;
    Image::from_vec(w, h, data).map_err(|_| SynthError::TooLarge {
        pixels: len,
        max: MAX_PIXELS,
    })
}

/// pad 윤곽(사다리꼴, stem이 있으면 stem까지)을 화소 좌표의 다각형(화면에서 시계 방향)으로 바꾼다.
/// 아래 pad·단독 pad는 접합면 왼쪽에서, 위 pad는 먼 쪽(stem 끝 쪽) 왼쪽에서 시작해 접합면 왼쪽에서 끝난다.
fn pad_outline(model: &Model, pad: &Pad) -> Vec<(f64, f64)> {
    let f = &model.st.frame;
    // outline_nm: 접합면 왼쪽, 접합면 오른쪽, 먼 쪽 오른쪽, (stem), 먼 쪽 왼쪽.
    let mut pts: Vec<(f64, f64)> = pad
        .outline_nm()
        .iter()
        .map(|&(x, y)| f.to_px(x, y))
        .collect();
    if pad.dir < 0.0 {
        pts.reverse();
    }
    pts
}

/// 답에 넣을, 그리기 단계에서 나온 것들.
struct Extras {
    curtains: Vec<CurtainRecord>,
    voids: Vec<VoidRecord>,
    void_mask: Vec<u8>,
    interface_void_mask: Vec<u8>,
    interface_void_count: usize,
    gain: f64,
    offset: f64,
}

/// 답을 조립한다.
fn build_truth(
    spec: &SynthSpec,
    model: &Model,
    cz: &model::CenterZones,
    lab: Labeled,
    tones: &tone::ToneOut,
    extras: Extras,
) -> Result<Truth, SynthError> {
    let (w, h) = (spec.width, spec.height);
    let total_h = h + spec.databar_px;
    let n_scan = w * h;
    let n_total = w * total_h;
    let st = &model.st;
    let frame = &st.frame;
    let bonded = spec.layout == Layout::Bonded;
    let zones = &cz.zones;
    let above = &cz.above;

    // 지도들. 데이터 바 줄은 번호 0, 마스크 0, 재료는 DATABAR다.
    let mut cu = vec![0u8; n_total];
    let mut upper = vec![0u8; if bonded { n_total } else { 0 }];
    let mut lower = vec![0u8; if bonded { n_total } else { 0 }];
    let mut barrier = vec![0u8; n_total];
    let mut mat = vec![material::DATABAR; n_total];
    for i in 0..n_scan {
        let kind = material_kind(zones[i]);
        mat[i] = match kind {
            KIND_CU => material::CU,
            KIND_BARRIER => material::BARRIER,
            KIND_PROT => material::PROTECTIVE,
            model::KIND_ABOVE => material::ABOVE,
            KIND_LAYER => material::LAYER,
            _ => material::DIELECTRIC,
        };
        if kind == KIND_CU {
            cu[i] = 1;
            if bonded {
                if above[i] != 0 {
                    upper[i] = 1;
                } else {
                    lower[i] = 1;
                }
            }
        } else if kind == KIND_BARRIER {
            barrier[i] = 1;
        }
    }

    // grain별 기록.
    let count = lab.count as usize;
    let mut grains = Vec::with_capacity(count);
    for k in 0..count {
        let class = lab.class_of_label[k] as usize;
        let raw = lab.primary_raw[k] as usize;
        let info = model.raws.get(raw).copied();
        let (twin_band, parent, pad, band) = match info {
            Some(r) => {
                let band = r.band.map(|(width_nm, nx, ny)| {
                    // 물리 법선 n의 화소 공간 법선은 R * (px_nm * nx, py_nm * ny)에 비례한다.
                    let mx = nx * frame.px_nm;
                    let my = ny * frame.py_nm;
                    let len = (mx * mx + my * my).sqrt();
                    let rx = (mx * frame.cos - my * frame.sin) / len;
                    let ry = (mx * frame.sin + my * frame.cos) / len;
                    TwinBandInfo {
                        width_nm,
                        width_px: width_nm / len,
                        normal_px: (rx, ry),
                    }
                });
                let side = st
                    .pads
                    .get(r.pad as usize)
                    .map_or(PadSide::Single, |p| p.side);
                (r.band.is_some(), r.parent + 1, side, band)
            }
            None => (false, 0, PadSide::Single, None),
        };
        let up = lab.upper_px[k];
        grains.push(GrainRecord {
            label: k as u32 + 1,
            pixels: lab.pixels[k],
            tone: tones.class_tone[class],
            twin_band,
            parent,
            pad,
            spans_bond: bonded && up > 0 && up < lab.pixels[k],
            band,
        });
    }

    // 이웃 쌍.
    let mut neighbor_pairs = Vec::with_capacity(lab.pairs.len());
    let mut min_all = f32::INFINITY;
    let mut min_visible = f32::INFINITY;
    for ((p, &invisible), &weak) in lab
        .pairs
        .iter()
        .zip(tones.pair_invisible.iter())
        .zip(tones.pair_weak.iter())
    {
        let diff_dn = (grains[p.a as usize - 1].tone - grains[p.b as usize - 1].tone).abs();
        min_all = min_all.min(diff_dn);
        if !invisible && !weak {
            min_visible = min_visible.min(diff_dn);
        }
        neighbor_pairs.push(NeighborPair {
            a: p.a,
            b: p.b,
            diff_dn,
            edge_px: p.edge_px,
            invisible,
            weak,
            across_bond: p.across,
        });
    }

    // 넘김 목록. 통째로 합친 grain의 깊이는 넓이가 작은 쪽 조각을 번호 지도에서 잰다.
    let mut merged_slot = vec![u32::MAX; count];
    let mut merged_labels = Vec::new();
    for e in &model.plan.events {
        let label = lab
            .label_of_raw
            .get(e.owner_raw as usize)
            .copied()
            .unwrap_or(0);
        if e.kind == BridgeKind::Merged && label != 0 && merged_slot[label as usize - 1] == u32::MAX
        {
            merged_slot[label as usize - 1] = merged_labels.len() as u32;
            merged_labels.push(label);
        }
    }
    // (위쪽 최대 깊이, 아래쪽 최대 깊이): 화소 중심의 접합선까지 물리 거리.
    let mut reach = vec![(0.0f64, 0.0f64); merged_labels.len()];
    if !merged_labels.is_empty() {
        for y in 0..h {
            for x in 0..w {
                let l = lab.labels[y * w + x];
                if l == 0 {
                    continue;
                }
                let slot = merged_slot[l as usize - 1];
                if slot == u32::MAX {
                    continue;
                }
                let (_, yn) = frame.to_nm(x as f64 + 0.5, y as f64 + 0.5);
                let r = &mut reach[slot as usize];
                if yn < 0.0 {
                    r.0 = r.0.max(-yn);
                } else {
                    r.1 = r.1.max(yn);
                }
            }
        }
    }
    let mut bridges = Vec::with_capacity(model.plan.events.len());
    for e in &model.plan.events {
        let label = lab
            .label_of_raw
            .get(e.owner_raw as usize)
            .copied()
            .unwrap_or(0);
        if label == 0 {
            continue;
        }
        let depth_nm = if e.kind == BridgeKind::Merged {
            let k = label as usize - 1;
            let up = lab.upper_px[k];
            let low = lab.pixels[k] - up;
            let r = reach[merged_slot[k] as usize];
            // 화소 중심까지의 거리에 반 화소를 더해 화소 끝까지의 깊이로 만든다.
            (if up <= low { r.0 } else { r.1 }) + 0.5 * frame.py_nm
        } else {
            e.depth
        };
        bridges.push(BridgeRecord {
            label,
            kind: e.kind,
            x_start_px: frame.to_px(e.x0, 0.0).0,
            x_end_px: frame.to_px(e.x1, 0.0).0,
            width_nm: e.x1 - e.x0,
            depth_nm,
        });
    }

    // 윤곽과 선.
    let (y0, slope) = frame.interface_line();
    let line = LinePx { y0, slope };
    let mut sidewalls = Vec::with_capacity(2 * st.pads.len());
    for pad in &st.pads {
        let c = pad.corners();
        sidewalls.push(Sidewall {
            pad: pad.side,
            side: WallSide::Left,
            near: frame.to_px(c[0].0, c[0].1),
            far: frame.to_px(c[3].0, c[3].1),
        });
        sidewalls.push(Sidewall {
            pad: pad.side,
            side: WallSide::Right,
            near: frame.to_px(c[1].0, c[1].1),
            far: frame.to_px(c[2].0, c[2].1),
        });
    }
    // 실제 Cu-Cu 접합면: 열 중심에서 직선 위의 점을 물리 좌표로 바꿔 물결만큼 옮긴다.
    let bond_interface_px = if bonded {
        Some(
            (0..w)
                .map(|x| {
                    let u = x as f64 + 0.5;
                    let y_line = line.y_at(u);
                    let (xn, _) = frame.to_nm(u, y_line);
                    y_line + model.interface_y(xn) / frame.py_nm * frame.cos
                })
                .collect(),
        )
    } else {
        None
    };
    let (cu_outline, upper_outline, lower_outline, overlap_px, cd) = if bonded {
        let up = pad_outline(model, &st.pads[0]);
        let low = pad_outline(model, &st.pads[1]);
        // 위: 먼 쪽 왼쪽, (stem), 먼 쪽 오른쪽, 접합면 오른쪽, 접합면 왼쪽.
        // 아래: 접합면 왼쪽, 접합면 오른쪽, 먼 쪽 오른쪽, (stem), 먼 쪽 왼쪽.
        // 위 pad를 접합면 오른쪽까지 돌고, 아래 pad를 접합면 오른쪽부터 한 바퀴 돈 뒤 위 접합면 왼쪽으로 닫는다.
        let nu = up.len();
        let mut all = Vec::with_capacity(nu + low.len());
        all.extend_from_slice(&up[..nu - 1]);
        all.extend_from_slice(&low[1..]);
        all.push(low[0]);
        all.push(up[nu - 1]);
        all.dedup();
        if all.len() > 1 && all.first() == all.last() {
            all.pop();
        }
        let (xa, xb) = st.overlap();
        let ov = (frame.to_px(xa, 0.0).0, frame.to_px(xb, 0.0).0);
        let cd = CdTruth::Bonded {
            upper_nm: spec.upper.width_nm,
            lower_nm: spec.lower.width_nm,
        };
        (all, Some(up), Some(low), Some(ov), cd)
    } else {
        let cd = CdTruth::Single {
            top_width_nm: spec.single.width_nm,
        };
        (pad_outline(model, &st.pads[0]), None, None, None, cd)
    };

    let mut labels = lab.labels;
    labels.resize(n_total, 0);
    let labels: Labels = image_from(w, total_h, labels)?;
    let cu_mask: Mask = image_from(w, total_h, cu)?;
    let barrier_mask: Mask = image_from(w, total_h, barrier)?;
    let material_map: Image<u8> = image_from(w, total_h, mat)?;
    let mut voids = extras.void_mask;
    voids.resize(n_total, 0);
    let void_mask: Mask = image_from(w, total_h, voids)?;
    let mut iv = extras.interface_void_mask;
    iv.resize(n_total, 0);
    let interface_void_mask: Mask = image_from(w, total_h, iv)?;
    let (upper_mask, lower_mask) = if bonded {
        (
            Some(image_from(w, total_h, upper)?),
            Some(image_from(w, total_h, lower)?),
        )
    } else {
        (None, None)
    };

    Ok(Truth {
        width: w,
        height: total_h,
        scan_height: h,
        databar_px: spec.databar_px,
        px_w_nm: frame.px_nm,
        px_h_nm: frame.py_nm,
        case: spec.case,
        layout: spec.layout,
        labels,
        cu_mask,
        upper_mask,
        lower_mask,
        void_mask,
        interface_void_mask,
        interface_void_count: extras.interface_void_count,
        barrier_mask,
        material: material_map,
        cu_outline,
        upper_outline,
        lower_outline,
        sidewalls,
        bond_line: if bonded { Some(line) } else { None },
        bond_interface_px,
        surface_line: if bonded { None } else { Some(line) },
        overlap_px,
        cd,
        grains,
        neighbor_pairs,
        min_neighbor_diff_dn: min_all,
        min_visible_diff_dn: min_visible,
        tone_guarantee_met: tones.guarantee_met,
        bridges,
        bif_target: if bonded { spec.bridge.target_bif } else { 0.0 },
        bif_designed: model.plan.designed_bif,
        parents_total: model.parents_total,
        parents_twinned: model.parents_twinned,
        curtains: extras.curtains,
        voids: extras.voids,
        exposure_gain: extras.gain,
        exposure_offset_dn: extras.offset,
        tone_range: spec.tone.range,
    })
}
