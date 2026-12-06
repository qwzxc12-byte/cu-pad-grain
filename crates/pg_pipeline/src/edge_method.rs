//! 경계 검출기는 같은 대비 보정 영상을 입력받고 원본 좌표의 0/1 마스크를 반환한다.

use pg_edge::canny::{GradientOperator, gradient_edges};
use pg_img::{Gray8, Mask};

use crate::PipelineError;

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub enum EdgeMethod {
    #[default]
    Canny,
    Scharr,
    Farid,
    Morphological,
    MarrHildreth,
    TwoScale,
    DsUnetInitial,
    DsUnetAdapted,
    DsCheckpoint,
    R3DsPair,
}

impl EdgeMethod {
    pub const ALL: [Self; 10] = [
        Self::Canny,
        Self::DsUnetInitial,
        Self::DsUnetAdapted,
        Self::DsCheckpoint,
        Self::R3DsPair,
        Self::Scharr,
        Self::Farid,
        Self::Morphological,
        Self::MarrHildreth,
        Self::TwoScale,
    ];

    fn names(self) -> (&'static str, &'static str) {
        match self {
            Self::Canny => ("canny", "Canny"),
            Self::DsCheckpoint => ("ds_checkpoint", "DS U-Net / ConvNeXt · 학습한 가중치 파일"),
            Self::R3DsPair => ("r3_ds_pair", "R3 DS + 영역 쌍 병합 (0.4)"),
            Self::Scharr => ("scharr", "Scharr"),
            Self::Farid => ("farid", "Farid–Simoncelli"),
            Self::Morphological => ("morphological", "형태학적 기울기"),
            Self::MarrHildreth => ("marr_hildreth", "Marr–Hildreth"),
            Self::TwoScale => ("two_scale", "두 스케일 Canny"),
            Self::DsUnetInitial => ("ds_unet_initial", "DS U-Net · 미학습 초기 가중치"),
            Self::DsUnetAdapted => ("ds_unet_adapted", "DS U-Net · 합성 데이터 학습 가중치"),
        }
    }

    pub fn id(self) -> &'static str {
        self.names().0
    }
    pub fn label(self) -> &'static str {
        self.names().1
    }
    pub fn from_id(id: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|m| m.id() == id)
    }

    /// Map the existing sensitivity scale to a score cutoff, anchored at sensitivity 40.
    pub fn ds_threshold(self, sensitivity: f64) -> Option<f64> {
        let reference = match self {
            Self::DsUnetInitial => 0.5,
            Self::DsUnetAdapted | Self::DsCheckpoint => 0.65,
            _ => return None,
        };
        Some(if sensitivity <= 40.0 {
            reference + (1.0 - reference) * (40.0 - sensitivity) / 40.0
        } else {
            reference * (100.0 - sensitivity) / 60.0
        })
    }

    pub fn detect(self, src: &Gray8, low: f64, high: f64, l2: bool) -> Result<Mask, PipelineError> {
        use GradientOperator::{Farid, Morphological, Scharr};
        let edges = match self {
            Self::DsUnetInitial | Self::DsUnetAdapted | Self::DsCheckpoint | Self::R3DsPair => {
                return Err(PipelineError::DsInference("DS U-Net 실행 환경이 연결되지 않았습니다.".into()));
            }
            Self::Canny => pg_edge::canny(src, low, high, l2)?,
            Self::Scharr => gradient_edges(src, low, high, l2, Scharr)?,
            Self::Farid => gradient_edges(src, low, high, l2, Farid)?,
            Self::Morphological => gradient_edges(src, low, high, l2, Morphological)?,
            Self::MarrHildreth => {
                if !low.is_finite() || !high.is_finite() || low < 0.0 || high < 0.0 {
                    return Err(pg_edge::EdgeError::BadThreshold.into());
                }
                let smooth = pg_filter::gaussian_blur(src, 1.2)?;
                zero_crossings(&smooth, high.max(low))
            }
            Self::TwoScale => {
                let smooth = pg_filter::gaussian_blur(src, 1.4)?;
                let coarse = pg_edge::canny(&smooth, low, high, l2)?;
                let support = pg_segment::dilate(&coarse, 2)?;
                let mut fine = pg_edge::canny(src, low, high, l2)?;
                for (edge, supported) in fine.data.iter_mut().zip(support.data) {
                    *edge &= supported;
                }
                fine
            }
        };
        Ok(edges)
    }
}

// 평활 영상의 4이웃 Laplacian이 부호를 바꾸는 곳에서 0에 가까운 화소에 선을 놓는다.
// 인접 응답 차에 8을 곱해 민감도 눈금의 높은 문턱과 비교한다.
fn zero_crossings(src: &Gray8, threshold: f64) -> Mask {
    let (w, h) = (src.w, src.h);
    let mut lap = vec![0i16; src.data.len()];
    for y in 0..h {
        let up = src.row(y.saturating_sub(1));
        let row = src.row(y);
        let down = src.row((y + 1).min(h - 1));
        for x in 0..w {
            lap[y * w + x] = i16::from(up[x])
                + i16::from(down[x])
                + i16::from(row[x.saturating_sub(1)])
                + i16::from(row[(x + 1).min(w - 1)])
                - 4 * i16::from(row[x]);
        }
    }
    let mut edges = Mask::new(w, h);
    let mut cross = |i: usize, j: usize| {
        let (a, b) = (lap[i], lap[j]);
        if (a > 0) != (b > 0) && 8.0 * f64::from((a - b).abs()) > threshold {
            edges.data[if a.abs() <= b.abs() { i } else { j }] = 1;
        }
    };
    for y in 0..h {
        for x in 0..w {
            let i = y * w + x;
            if x + 1 < w {
                cross(i, i + 1);
            }
            if y + 1 < h {
                cross(i, i + w);
            }
        }
    }
    edges
}
