//! 시험 공용 도우미: 합성 이미지 만들기와 답에서 분석 영역 만들기.
#![allow(dead_code)]

use pg_img::{Gray8, Mask};
use pg_pipeline::{AnalysisInput, BondLine, Regions, Settings};
use pg_synth::{Case, Layout, Preset, SynthImage, SynthSpec, generate};

/// 데이터 바 없는 합성 이미지. 사전 설정의 수치에는 기대지 않는다.
pub fn synth(
    preset: Preset,
    layout: Layout,
    case: Case,
    seed: u64,
    w: usize,
    h: usize,
) -> SynthImage {
    let mut spec = SynthSpec::preset(preset, layout, case, seed, w, h);
    spec.databar_px = 0;
    generate(&spec).expect("합성 이미지를 만들지 못했다")
}

/// 답의 Cu 마스크로 만든 분석 영역(접합 쌍이면 답의 위·아래 마스크도 붙인다).
pub fn regions_of(s: &SynthImage) -> Regions {
    let t = &s.truth;
    let r = Regions::new(t.cu_mask.clone());
    match (&t.upper_mask, &t.lower_mask) {
        (Some(u), Some(l)) => r.with_parts(u.clone(), l.clone()),
        _ => r,
    }
}

/// 답의 접합선.
pub fn bond_of(s: &SynthImage) -> Option<BondLine> {
    s.truth.bond_line.map(|l| BondLine {
        y0: l.y0,
        slope: l.slope,
    })
}

/// 분석 입력.
pub fn input_of<'a>(
    s: &'a SynthImage,
    regions: &'a Regions,
    settings: &'a Settings,
) -> AnalysisInput<'a> {
    AnalysisInput {
        image: &s.gray8,
        regions,
        bond_line: bond_of(s),
        px_w_nm: s.truth.px_w_nm,
        px_h_nm: s.truth.px_h_nm,
        settings,
        group_max_px_nm: None,
    }
}

/// 직사각형 마스크.
pub fn rect_mask(w: usize, h: usize, x0: usize, y0: usize, x1: usize, y1: usize) -> Mask {
    let mut m = Mask::new(w, h);
    for y in y0..y1.min(h) {
        for x in x0..x1.min(w) {
            m.set(x, y, 1);
        }
    }
    m
}

/// 마스크의 맨 오른쪽 열 하나를 지운다(영역을 조금 고친 것).
pub fn shave_right(m: &Mask) -> Mask {
    let mut out = m.clone();
    for y in 0..m.h {
        if let Some(x) = (0..m.w).rev().find(|&x| m.get(x, y) != 0) {
            out.set(x, y, 0);
        }
    }
    out
}

/// 영상 바깥 테두리 한 줄을 가진 cut 마스크(영역 밖 화소에 표시).
pub fn cut_left_of(region: &Mask) -> Mask {
    let mut cut = Mask::new(region.w, region.h);
    for y in 0..region.h {
        if let Some(x) = (0..region.w).find(|&x| region.get(x, y) != 0)
            && x > 0
        {
            cut.set(x - 1, y, 1);
        }
    }
    cut
}

/// 작은 8비트 영상.
pub fn flat_image(w: usize, h: usize, v: u8) -> Gray8 {
    Gray8::filled(w, h, v)
}
