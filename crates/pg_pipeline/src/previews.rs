//! 화면에 보일 중간 결과만 줄여서 보관한다. 이 자료는 측정에 쓰지 않는다.

use pg_img::{Gray8, Image, Labels, Mask};
use pg_segment::BasinObserver;

const MAX_SIDE: usize = 640;
// 768화소 예시에서 한 화소짜리 Watershed 영역도 최종 경계와 대조할 수 있게 한다.
const MAX_WATERSHED_SIDE: usize = 768;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PreviewKind {
    Contrast,
    Edges,
    Seeds,
    Watershed,
}

#[derive(Debug, Clone)]
pub struct ProcessPreviews {
    pub scale: usize,
    watershed_scale: usize,
    contrast: Gray8,
    edges: Gray8,
    seeds: Gray8,
    watershed: Gray8,
}

impl ProcessPreviews {
    pub(crate) fn capture(contrast: &Gray8, edges: &Mask) -> Self {
        let scale = contrast.w.max(contrast.h).div_ceil(MAX_SIDE).max(1);
        let w = contrast.w.div_ceil(scale);
        let h = contrast.h.div_ceil(scale);
        let blank = || Image { w, h, data: vec![0; w * h] };
        let watershed_scale = contrast.w.max(contrast.h).div_ceil(MAX_WATERSHED_SIDE).max(1);
        let mut views = Self {
            scale,
            watershed_scale,
            contrast: blank(),
            edges: blank(),
            seeds: blank(),
            watershed: Gray8::new(
                contrast.w.div_ceil(watershed_scale),
                contrast.h.div_ceil(watershed_scale),
            ),
        };
        for oy in 0..h {
            for ox in 0..w {
                let (x, y) = (ox * scale, oy * scale);
                let end_x = (x + scale).min(contrast.w);
                let end_y = (y + scale).min(contrast.h);
                let mut sum = 0u64;
                let mut edge = 0;
                for row in y..end_y {
                    let range = row * contrast.w + x..row * contrast.w + end_x;
                    sum += contrast.data[range.clone()].iter().map(|&v| u64::from(v)).sum::<u64>();
                    if edges.data[range].iter().any(|&v| v != 0) {
                        edge = 255;
                    }
                }
                let n = ((end_x - x) * (end_y - y)) as u64;
                views.contrast.data[oy * w + ox] = ((sum + n / 2) / n) as u8;
                views.edges.data[oy * w + ox] = edge;
            }
        }
        views
    }

    pub fn image(&self, kind: PreviewKind) -> &Gray8 {
        match kind {
            PreviewKind::Contrast => &self.contrast,
            PreviewKind::Edges => &self.edges,
            PreviewKind::Seeds => &self.seeds,
            PreviewKind::Watershed => &self.watershed,
        }
    }

    pub fn image_scale(&self, kind: PreviewKind) -> usize {
        match kind {
            PreviewKind::Watershed => self.watershed_scale,
            _ => self.scale,
        }
    }

    pub(crate) fn bytes(&self) -> usize {
        self.contrast.data.len() * 3 + self.watershed.data.len()
    }
}

// 번호 지도는 평균을 내면 다른 영역 번호가 되므로 각 상자의 중심 화소를 쓴다.
fn sample<T: Copy>(src: &Image<T>, dest: &mut Gray8, scale: usize, color: impl Fn(T) -> u8) {
    for y in 0..dest.h {
        let sy = (y * scale + scale / 2).min(src.h - 1);
        for x in 0..dest.w {
            let sx = (x * scale + scale / 2).min(src.w - 1);
            dest.data[y * dest.w + x] = color(src.data[sy * src.w + sx]);
        }
    }
}

impl BasinObserver for ProcessPreviews {
    fn distance(&mut self, squared: &Image<u32>, max_squared: u32) {
        let gain = 254.0 / f64::from(max_squared.max(1)).sqrt();
        sample(squared, &mut self.seeds, self.scale, |d| {
            (f64::from(d).sqrt() * gain).round().min(254.0) as u8
        });
    }

    fn mark_seed(&mut self, x: usize, y: usize) {
        let (cx, cy) = (x / self.scale, y / self.scale);
        for row in cy.saturating_sub(1)..=(cy + 1).min(self.seeds.h - 1) {
            for col in cx.saturating_sub(1)..=(cx + 1).min(self.seeds.w - 1) {
                self.seeds.data[row * self.seeds.w + col] = 255;
            }
        }
    }

    fn watershed(&mut self, labels: &Labels) {
        sample(labels, &mut self.watershed, self.watershed_scale, |id| {
            if id == 0 { 0 } else { (1 + (id - 1) % 255) as u8 }
        });
    }
}
