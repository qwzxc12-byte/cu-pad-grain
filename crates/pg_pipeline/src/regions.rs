//! 분석 영역: 전체 마스크, 접합 쌍의 위·아래 마스크, cut 마스크를 받아 검사하고 부위별 마스크로 정리한다.

use pg_img::Mask;
use pg_measure::{BondLine, split_mask_at_line};

use crate::error::PipelineError;
use crate::fingerprint::Fingerprinter;

/// 분석 영역이 가져야 하는 최소 화소 수. 이보다 작으면 시험선과 grain을 셀 수 없다고 보고 오류로 돌려준다.
pub const MIN_REGION_PX: u64 = 64;
/// 분석 영역(감싸는 상자)의 가로·세로 최소 폭(화소). 시험선은 상자 양 끝 2화소를 비우므로 5화소 이상이어야 한다.
pub const MIN_REGION_SIDE_PX: usize = 5;

/// pad 부위.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum PadPart {
    /// 단독 pad(접합 전).
    Single,
    /// 접합 쌍의 위 pad(영상에서 위쪽).
    Upper,
    /// 접합 쌍의 아래 pad.
    Lower,
}

impl PadPart {
    /// 화면·보고서에 쓰는 한국어 이름.
    pub fn name(self) -> &'static str {
        match self {
            PadPart::Single => "단독 pad",
            PadPart::Upper => "위 pad",
            PadPart::Lower => "아래 pad",
        }
    }

    /// 영문 식별자.
    pub fn key(self) -> &'static str {
        match self {
            PadPart::Single => "single",
            PadPart::Upper => "upper",
            PadPart::Lower => "lower",
        }
    }
}

/// 이미지 한 장의 분석 영역.
///
/// - `full`: 전체 분석 영역(Cu pad). 영역 나누기는 이 안을 접합선으로 자르지 않고 한 번에 한다.
/// - `upper`, `lower`: 접합 쌍의 위·아래 pad 마스크(선택). 접합선이 있을 때만 쓴다. 없으면 `full`을 접합선에서
///   갈라 만든다. 주면 `full` 안에 있어야 하고, 접합선 반대쪽으로 넘어간 화소는 버린다(화소 중심이 접합선보다
///   위면 위쪽. `pg_measure::BondLine::split_row`). 버린 화소 수는 결과의 `clipped_part_px`에 남는다.
/// - `cut`: "Cu가 이어지는데 분석 영역 선이 자른 곳"을 영역 **밖** 화소에 표시한 마스크(선택). 절편의 1/2 규칙과
///   잘린 grain 판정은 영상 테두리와 이 마스크에만 적용된다. 옆벽·윗면·접합면은 표시하지 않는다.
///
/// 마스크는 0이 아닌 값을 모두 "안"으로 본다. 크기는 모두 영상과 같아야 한다.
#[derive(Debug, Clone, PartialEq)]
pub struct Regions {
    /// 전체 분석 영역.
    pub full: Mask,
    /// 위 pad 마스크(접합 쌍, 선택).
    pub upper: Option<Mask>,
    /// 아래 pad 마스크(접합 쌍, 선택).
    pub lower: Option<Mask>,
    /// cut 마스크(선택).
    pub cut: Option<Mask>,
    /// 접합면 void 등급(선택, 화소마다 `pg_measure::void_class` 값). 접합 쌍에서만 쓴다:
    /// 접합면 지표를 `pg_measure::bond_metrics_with_voids`로 계산한다. 없으면 모든 열이 '검토 안 함'이다.
    pub voids: Option<Mask>,
}

impl Regions {
    /// 전체 영역만 있는 분석 영역(단독 pad, 또는 위·아래를 접합선으로 가를 접합 쌍).
    pub fn new(full: Mask) -> Regions {
        Regions {
            full,
            upper: None,
            lower: None,
            cut: None,
            voids: None,
        }
    }

    /// 접합면 void 등급 지도를 붙인다.
    pub fn with_voids(mut self, voids: Mask) -> Regions {
        self.voids = Some(voids);
        self
    }

    /// cut 마스크를 붙인다.
    pub fn with_cut(mut self, cut: Mask) -> Regions {
        self.cut = Some(cut);
        self
    }

    /// 위·아래 pad 마스크를 붙인다.
    pub fn with_parts(mut self, upper: Mask, lower: Mask) -> Regions {
        self.upper = Some(upper);
        self.lower = Some(lower);
        self
    }

    /// 영역과 접합선의 지문. 수동 비교에서 분석 때와 같은 영역인지 확인할 때 쓴다.
    pub fn fingerprint(&self, bond_line: Option<&BondLine>) -> String {
        let mut f = Fingerprinter::new();
        f.str("pg_pipeline.regions")
            .mask(&self.full)
            .opt_mask(self.upper.as_ref())
            .opt_mask(self.lower.as_ref())
            .opt_mask(self.cut.as_ref());
        // void 지도가 없을 때의 지문은 예전과 같게 둔다(있을 때만 더한다).
        if let Some(v) = &self.voids {
            // 등급 값(0~3)이 지문에 들어가야 하므로 마스크가 아니라 8비트 영상으로 넣는다.
            f.str("voids").gray8(v);
        }
        match bond_line {
            None => {
                f.bool(false);
            }
            Some(l) => {
                f.bool(true).f64(l.y0).f64(l.slope);
            }
        }
        f.finish()
    }
}

/// 검사를 마친 부위별 마스크.
#[derive(Debug, Clone)]
pub(crate) struct ResolvedParts {
    /// 부위와 그 마스크(0/1). 단독이면 `[Single]`, 접합 쌍이면 `[Upper, Lower]`.
    pub(crate) parts: Vec<(PadPart, Mask)>,
    /// 위·아래 마스크에서 접합선 반대쪽이라 버린 화소 수.
    pub(crate) clipped_px: u64,
}

fn check_size(m: &Mask, what: &'static str, w: usize, h: usize) -> Result<(), PipelineError> {
    if m.w != w || m.h != h {
        return Err(PipelineError::SizeMismatch {
            what,
            expected: (w, h),
            actual: (m.w, m.h),
        });
    }
    if m.w.checked_mul(m.h) != Some(m.data.len()) {
        return Err(PipelineError::SizeMismatch {
            what,
            expected: (w, h),
            actual: (m.w, m.data.len().checked_div(m.w).unwrap_or(0)),
        });
    }
    Ok(())
}

/// 마스크의 화소 수와 감싸는 상자 크기가 최소 기준을 넘는지 본다.
fn check_extent(m: &Mask, what: &'static str) -> Result<u64, PipelineError> {
    let w = m.w;
    let mut area = 0u64;
    let (mut x0, mut x1, mut y0, mut y1) = (usize::MAX, 0usize, usize::MAX, 0usize);
    if w > 0 {
        for (y, row) in m.data.chunks_exact(w).enumerate() {
            let Some(first) = row.iter().position(|&v| v != 0) else {
                continue;
            };
            let last = row.iter().rposition(|&v| v != 0).unwrap_or(first);
            area += row.iter().filter(|&&v| v != 0).count() as u64;
            x0 = x0.min(first);
            x1 = x1.max(last);
            y0 = y0.min(y);
            y1 = y1.max(y);
        }
    }
    if area == 0 {
        return Err(PipelineError::EmptyRegion { what });
    }
    let bw = x1 - x0 + 1;
    let bh = y1 - y0 + 1;
    if area < MIN_REGION_PX || bw < MIN_REGION_SIDE_PX || bh < MIN_REGION_SIDE_PX {
        return Err(PipelineError::RegionTooSmall {
            what,
            area_px: area,
            width_px: bw,
            height_px: bh,
        });
    }
    Ok(area)
}

fn count(m: &Mask) -> u64 {
    m.data.iter().filter(|&&v| v != 0).count() as u64
}

/// `part`가 `full` 안에 있는지 본다.
fn check_inside(part: &Mask, full: &Mask, what: &'static str) -> Result<(), PipelineError> {
    let w = full.w.max(1);
    for (i, (&p, &f)) in part.data.iter().zip(&full.data).enumerate() {
        if p != 0 && f == 0 {
            return Err(PipelineError::PartOutsideFull {
                what,
                x: i % w,
                y: i / w,
            });
        }
    }
    Ok(())
}

/// 0/1로 바꾼 사본.
fn normalized(m: &Mask) -> Mask {
    Mask {
        w: m.w,
        h: m.h,
        data: m.data.iter().map(|&v| u8::from(v != 0)).collect(),
    }
}

/// 분석 영역을 검사하고 부위별 마스크로 정리한다.
pub(crate) fn resolve(
    regions: &Regions,
    bond_line: Option<&BondLine>,
    w: usize,
    h: usize,
) -> Result<ResolvedParts, PipelineError> {
    check_size(&regions.full, "전체 분석 영역", w, h)?;
    if let Some(m) = &regions.upper {
        check_size(m, "위 pad 영역", w, h)?;
    }
    if let Some(m) = &regions.lower {
        check_size(m, "아래 pad 영역", w, h)?;
    }
    if let Some(m) = &regions.cut {
        check_size(m, "cut 마스크", w, h)?;
    }
    if let Some(m) = &regions.voids {
        check_size(m, "void 지도", w, h)?;
    }
    check_extent(&regions.full, "전체 분석 영역")?;

    let Some(line) = bond_line else {
        if regions.upper.is_some() || regions.lower.is_some() {
            return Err(PipelineError::PartMasksWithoutBondLine);
        }
        return Ok(ResolvedParts {
            parts: vec![(PadPart::Single, normalized(&regions.full))],
            clipped_px: 0,
        });
    };
    line.validate()?;

    let (full_up, full_lo) = split_mask_at_line(&regions.full, line)?;
    let mut clipped = 0u64;
    let upper = match &regions.upper {
        None => full_up,
        Some(m) => {
            check_inside(m, &regions.full, "위 pad 영역")?;
            let (up, _) = split_mask_at_line(m, line)?;
            clipped += count(m) - count(&up);
            up
        }
    };
    let lower = match &regions.lower {
        None => full_lo,
        Some(m) => {
            check_inside(m, &regions.full, "아래 pad 영역")?;
            let (_, lo) = split_mask_at_line(m, line)?;
            clipped += count(m) - count(&lo);
            lo
        }
    };
    check_extent(&upper, "위 pad 영역")?;
    check_extent(&lower, "아래 pad 영역")?;
    Ok(ResolvedParts {
        parts: vec![(PadPart::Upper, upper), (PadPart::Lower, lower)],
        clipped_px: clipped,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rect(w: usize, h: usize, x0: usize, y0: usize, x1: usize, y1: usize) -> Mask {
        let mut m = Mask::new(w, h);
        for y in y0..y1 {
            for x in x0..x1 {
                m.set(x, y, 1);
            }
        }
        m
    }

    #[test]
    fn single_and_bonded_resolution() {
        let full = rect(40, 30, 5, 5, 35, 25);
        let r = resolve(&Regions::new(full.clone()), None, 40, 30).unwrap();
        assert_eq!(r.parts.len(), 1);
        assert_eq!(r.parts[0].0, PadPart::Single);

        let line = BondLine::horizontal(15.0);
        let r = resolve(&Regions::new(full.clone()), Some(&line), 40, 30).unwrap();
        assert_eq!(r.parts[0].0, PadPart::Upper);
        assert_eq!(count(&r.parts[0].1), 30 * 10);
        assert_eq!(count(&r.parts[1].1), 30 * 10);
        assert_eq!(r.clipped_px, 0);

        // 위 마스크가 접합선 아래로 한 줄 넘어가면 그 줄은 버린다.
        let up = rect(40, 30, 5, 5, 35, 16);
        let lo = rect(40, 30, 5, 15, 35, 25);
        let reg = Regions::new(full.clone()).with_parts(up, lo);
        let r = resolve(&reg, Some(&line), 40, 30).unwrap();
        assert_eq!(r.clipped_px, 30);
    }

    #[test]
    fn rejects_bad_regions() {
        let full = rect(40, 30, 5, 5, 35, 25);
        assert!(matches!(
            resolve(&Regions::new(Mask::new(40, 30)), None, 40, 30),
            Err(PipelineError::EmptyRegion { .. })
        ));
        assert!(matches!(
            resolve(&Regions::new(rect(40, 30, 5, 5, 9, 9)), None, 40, 30),
            Err(PipelineError::RegionTooSmall { .. })
        ));
        assert!(matches!(
            resolve(&Regions::new(rect(40, 30, 0, 5, 40, 8)), None, 40, 30),
            Err(PipelineError::RegionTooSmall { .. })
        ));
        assert!(matches!(
            resolve(&Regions::new(full.clone()), None, 41, 30),
            Err(PipelineError::SizeMismatch { .. })
        ));
        let reg = Regions::new(full.clone()).with_parts(full.clone(), full.clone());
        assert_eq!(
            resolve(&reg, None, 40, 30).unwrap_err(),
            PipelineError::PartMasksWithoutBondLine
        );
        let outside = rect(40, 30, 0, 0, 40, 15);
        let reg = Regions::new(full.clone()).with_parts(outside, full.clone());
        assert!(matches!(
            resolve(&reg, Some(&BondLine::horizontal(15.0)), 40, 30),
            Err(PipelineError::PartOutsideFull { .. })
        ));
        // 접합선이 영역 맨 위에 있으면 위 pad가 비어 오류.
        assert!(matches!(
            resolve(
                &Regions::new(full),
                Some(&BondLine::horizontal(2.0)),
                40,
                30
            ),
            Err(PipelineError::EmptyRegion { .. })
        ));
    }
}
