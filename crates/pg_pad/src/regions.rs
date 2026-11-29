//! 윤곽 다각형과 접합선으로 분석 영역 마스크를 만들고, pad 폭을 재서 CD와 견준다.

use pg_img::Mask;
use pg_img::geom::{LineY, Polygon, Pt, Segment};
use pg_img::ops::split_mask_by_line;

use crate::error::PadError;
use crate::types::PadPart;

/// 분석 영역 마스크 묶음.
#[derive(Debug, Clone, PartialEq)]
pub struct Regions {
    /// 윤곽 안 전체(화소 중심이 다각형 안에 있는 화소).
    pub all: Mask,
    /// 접합선 위쪽(위 pad). 접합선을 주지 않았으면 `None`.
    pub top: Option<Mask>,
    /// 접합선 아래쪽(아래 pad). 접합선을 주지 않았으면 `None`.
    pub bottom: Option<Mask>,
    /// "Cu가 이어지는데 분석 영역 선이 자른 곳" 표시: 호출자가 지정한 변의 바로 바깥 화소.
    /// `pg_measure::intercepts`의 `cut` 인자로 그대로 넘긴다(절편의 1/2 규칙).
    pub cut: Mask,
}

/// 윤곽과 접합선으로 분석 영역 마스크를 만든다. Cu를 자르는 변이 없다고 본다(cut 마스크는 비어 있다).
///
/// 영상 테두리에 닿은 곳은 `pg_measure`가 스스로 "잘린 끝"으로 다루므로 cut 마스크에 넣을 화소가 없다
/// (테두리 바깥에는 화소가 없다).
///
/// 오류: 폭·높이가 0이거나 너무 큰 경우, 다각형이 유효하지 않은 경우(꼭짓점 3개 미만, 자기 교차, NaN),
/// 접합선의 계수가 유한하지 않은 경우.
pub fn regions(
    outline: &Polygon,
    bond: Option<&LineY>,
    w: usize,
    h: usize,
) -> Result<Regions, PadError> {
    regions_with_cuts(outline, bond, w, h, &[])
}

/// [`regions`]와 같되, `cut_edges`에 적은 변(변 `i`는 꼭짓점 `i`에서 `i+1`로 가는 변)을
/// "Cu를 자르는 변"으로 보고 그 변의 바로 바깥 화소를 cut 마스크에 넣는다.
///
/// 바로 바깥 화소란 영역 밖이고, 영역 안 화소와 변을 맞대고(4-이웃), 화소 중심이 그 변에서 1픽셀 안에
/// 있으며 변의 양 끝 사이에 놓인 화소다. 범위를 벗어난 변 번호는 [`PadError::Index`] 오류다.
pub fn regions_with_cuts(
    outline: &Polygon,
    bond: Option<&LineY>,
    w: usize,
    h: usize,
    cut_edges: &[usize],
) -> Result<Regions, PadError> {
    outline.validate().map_err(PadError::Geom)?;
    if !outline.is_simple() {
        return Err(PadError::Outline(
            crate::error::OutlineIssue::SelfIntersecting,
        ));
    }
    let all = outline.rasterize(w, h).map_err(PadError::Geom)?;
    let (top, bottom) = match bond {
        Some(line) => {
            let (t, b) =
                split_mask_by_line(&all, line).map_err(|e| PadError::Other(e.to_string()))?;
            (Some(t), Some(b))
        }
        None => (None, None),
    };
    let mut cut = Mask::try_filled(w, h, 0).ok_or(PadError::TooLarge)?;
    let n = outline.pts.len();
    for &e in cut_edges {
        if e >= n {
            return Err(PadError::Index { index: e, len: n });
        }
        let (a, b) = (outline.pts[e], outline.pts[(e + 1) % n]);
        let (dx, dy) = (b.x - a.x, b.y - a.y);
        let len2 = dx * dx + dy * dy;
        if len2 <= 0.0 {
            continue;
        }
        let len = len2.sqrt();
        // 변 둘레 1픽셀 띠의 감싸는 상자만 본다.
        let x_lo = (a.x.min(b.x) - 1.5).floor().max(0.0) as usize;
        let x_hi = ((a.x.max(b.x) + 1.5).ceil().max(0.0) as usize).min(w);
        let y_lo = (a.y.min(b.y) - 1.5).floor().max(0.0) as usize;
        let y_hi = ((a.y.max(b.y) + 1.5).ceil().max(0.0) as usize).min(h);
        for y in y_lo..y_hi {
            for x in x_lo..x_hi {
                if all.get(x, y) != 0 {
                    continue;
                }
                let (cx, cy) = (x as f64 + 0.5 - a.x, y as f64 + 0.5 - a.y);
                let along = (cx * dx + cy * dy) / len;
                let across = (cx * dy - cy * dx).abs() / len;
                if along < 0.0 || along > len || across > 1.0 + 1e-9 {
                    continue;
                }
                let touches = (x > 0 && all.get(x - 1, y) != 0)
                    || (x + 1 < w && all.get(x + 1, y) != 0)
                    || (y > 0 && all.get(x, y - 1) != 0)
                    || (y + 1 < h && all.get(x, y + 1) != 0);
                if touches {
                    cut.set(x, y, 1);
                }
            }
        }
    }
    Ok(Regions {
        all,
        top,
        bottom,
        cut,
    })
}

/// CD와 견줄 폭을 어느 pad에서 잴지.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CdPad {
    /// 위 pad.
    Upper,
    /// 아래 pad.
    Lower,
    /// 위아래 가운데 잰 폭이 넓은 쪽.
    Wider,
}

/// CD와 견줄 폭을 재는 규칙.
///
/// **잠정값이다.** CD를 잰 높이는 아직 모른다(회사 TIFF와 사용자 확인으로 정한다).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct CdRule {
    /// 접합 쌍에서 어느 pad의 폭을 잴지(단독 pad에서는 쓰지 않는다).
    pub pad: CdPad,
    /// 재는 높이: 접합면(단독 pad는 윗면)에서 pad 안쪽으로 들어간 거리의 pad 높이에 대한 비율(0~1).
    pub depth_ratio: f64,
}

impl Default for CdRule {
    /// 넓은 쪽 pad, 접합면(단독은 윗면)에서 pad 높이의 10% 들어간 곳. 잠정값이다.
    fn default() -> Self {
        CdRule {
            pad: CdPad::Wider,
            depth_ratio: 0.10,
        }
    }
}

/// 잰 pad 폭.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PadWidth {
    /// 폭(화소): 잰 선분의 길이.
    pub width_px: f64,
    /// 잰 선분의 왼쪽 끝.
    pub a: Pt,
    /// 잰 선분의 오른쪽 끝.
    pub b: Pt,
    /// 어느 pad에서 쟀는지.
    pub part: PadPart,
}

/// 윤곽의 윗변이 지나는 직선: 거의 가로인 변 가운데 가장 위에 있는 것. 없으면 감싸는 상자의 윗변.
fn top_edge_line(outline: &Polygon) -> Option<LineY> {
    let n = outline.pts.len();
    let mut best: Option<(f64, LineY)> = None;
    for i in 0..n {
        let (a, b) = (outline.pts[i], outline.pts[(i + 1) % n]);
        let (dx, dy) = (b.x - a.x, b.y - a.y);
        if dx == 0.0 || dy.abs() > 0.3 * dx.abs() {
            continue;
        }
        let Some(line) = LineY::through(a, b) else {
            continue;
        };
        let ym = 0.5 * (a.y + b.y);
        if best.is_none_or(|(y, _)| ym < y) {
            best = Some((ym, line));
        }
    }
    match best {
        Some((_, l)) => Some(l),
        None => outline.bbox().map(|bb| LineY::horizontal(bb.y0)),
    }
}

/// 윤곽에서 pad 폭을 잰다.
///
/// - `which`: 단독 pad / 위 pad / 아래 pad. 위·아래는 `bond`(접합선)가 있어야 한다.
/// - `rule.depth_ratio`: 접합면(단독은 윗변)에서 그 pad의 가장 먼 꼭짓점까지 거리의 이 비율만큼 들어간 곳에서,
///   접합면(윗변)과 나란한 선이 윤곽과 만나는 가장 왼쪽 점과 가장 오른쪽 점 사이를 잰다.
///
/// 돌려주는 것: 폭(화소)과 잰 선분의 양 끝. 잴 수 없으면(꼭짓점 3개 미만, 접합선이 없는데 위·아래를 요청,
/// 그 pad 쪽에 윤곽이 없음) `None`.
pub fn pad_width_at(
    outline: &Polygon,
    bond: Option<&LineY>,
    which: PadPart,
    rule: &CdRule,
) -> Option<PadWidth> {
    if outline.pts.len() < 3 || !outline.is_finite() || !rule.depth_ratio.is_finite() {
        return None;
    }
    let f = rule.depth_ratio.clamp(0.001, 0.999);
    let (reference, sign) = match which {
        PadPart::Single => (top_edge_line(outline)?, 1.0),
        PadPart::Upper => (*bond?, -1.0),
        PadPart::Lower => (*bond?, 1.0),
    };
    if !reference.is_finite() {
        return None;
    }
    let depth = outline
        .pts
        .iter()
        .map(|p| sign * reference.offset(*p))
        .fold(0.0f64, f64::max);
    if depth <= 0.0 {
        return None;
    }
    let line = LineY::new(reference.y0 + sign * f * depth, reference.slope);
    let n = outline.pts.len();
    let (mut left, mut right): (Option<Pt>, Option<Pt>) = (None, None);
    for i in 0..n {
        let seg = Segment::new(outline.pts[i], outline.pts[(i + 1) % n]);
        if let Some(pt) = seg.cross_line_y(&line) {
            if left.is_none_or(|l| pt.x < l.x) {
                left = Some(pt);
            }
            if right.is_none_or(|r| pt.x > r.x) {
                right = Some(pt);
            }
        }
    }
    let (a, b) = (left?, right?);
    let width_px = a.dist(b);
    if width_px <= 0.0 {
        return None;
    }
    Some(PadWidth {
        width_px,
        a,
        b,
        part: which,
    })
}

/// 규칙에 따라 CD와 견줄 폭을 잰다. 접합선이 없으면 단독 pad로 보고, 있으면 `rule.pad`의 pad에서 잰다.
pub fn cd_width(outline: &Polygon, bond: Option<&LineY>, rule: &CdRule) -> Option<PadWidth> {
    if bond.is_none() {
        return pad_width_at(outline, None, PadPart::Single, rule);
    }
    match rule.pad {
        CdPad::Upper => pad_width_at(outline, bond, PadPart::Upper, rule),
        CdPad::Lower => pad_width_at(outline, bond, PadPart::Lower, rule),
        CdPad::Wider => {
            let u = pad_width_at(outline, bond, PadPart::Upper, rule);
            let l = pad_width_at(outline, bond, PadPart::Lower, rule);
            match (u, l) {
                (Some(u), Some(l)) => Some(if l.width_px > u.width_px { l } else { u }),
                (u, l) => u.or(l),
            }
        }
    }
}

/// CD와 잰 폭이 다를 때 표시하는 기본 허용 비율(5%). 잠정값이다.
pub const CD_TOLERANCE_DEFAULT: f64 = 0.05;

/// CD 검사 결과.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct CdCheck {
    /// 잰 폭(nm).
    pub measured_nm: f64,
    /// TIFF의 CD(nm).
    pub cd_nm: f64,
    /// 잰 폭 / CD.
    pub ratio: f64,
    /// 허용 비율보다 많이 다른지(참이면 분석 영역을 확인하라고 표시한다).
    pub mismatch: bool,
}

/// 잰 폭을 CD와 견준다. 가로 길이는 CASE와 상관없이 그대로 쓴다.
///
/// 받는 것: 폭(화소), 화소의 가로 크기(nm), CD(nm), 허용 비율(예: 0.05).
/// 값이 유한하지 않거나 0 이하이면(허용 비율은 음수이면) `None`.
pub fn cd_check(width_px: f64, px_w_nm: f64, cd_nm: f64, tolerance_ratio: f64) -> Option<CdCheck> {
    let ok = |v: f64| v.is_finite() && v > 0.0;
    if !ok(width_px)
        || !ok(px_w_nm)
        || !ok(cd_nm)
        || !tolerance_ratio.is_finite()
        || tolerance_ratio < 0.0
    {
        return None;
    }
    let measured_nm = width_px * px_w_nm;
    let ratio = measured_nm / cd_nm;
    if !ratio.is_finite() {
        return None;
    }
    Some(CdCheck {
        measured_nm,
        cd_nm,
        ratio,
        mismatch: (ratio - 1.0).abs() > tolerance_ratio,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn bonded_outline() -> (Polygon, LineY) {
        // 위 pad: 윗변 40~160(y=20), 접합면 30~170(y=60). 아래 pad: 접합면 50~190, 아랫변 60~180(y=100).
        let poly = Polygon::from_xy(&[
            (40.0, 20.0),
            (160.0, 20.0),
            (170.0, 60.0),
            (190.0, 60.0),
            (180.0, 100.0),
            (60.0, 100.0),
            (50.0, 60.0),
            (30.0, 60.0),
        ]);
        (poly, LineY::horizontal(60.0))
    }

    #[test]
    fn masks_split_at_bond_line() {
        let (poly, bond) = bonded_outline();
        let r = regions(&poly, Some(&bond), 220, 120).unwrap();
        let count = |m: &Mask| m.data.iter().filter(|&&v| v != 0).count();
        let (top, bottom) = (r.top.unwrap(), r.bottom.unwrap());
        assert_eq!(count(&top) + count(&bottom), count(&r.all));
        assert!(count(&r.cut) == 0);
        assert_eq!(top.get(100, 59), 1);
        assert_eq!(top.get(100, 60), 0);
        assert_eq!(bottom.get(100, 60), 1);
        // 어긋난 부분: 위 pad만 있는 곳과 아래 pad만 있는 곳.
        assert_eq!(r.all.get(35, 58), 1);
        assert_eq!(r.all.get(35, 61), 0);
        assert_eq!(r.all.get(185, 61), 1);
        assert_eq!(r.all.get(185, 58), 0);
        let none = regions(&poly, None, 220, 120).unwrap();
        assert!(none.top.is_none() && none.bottom.is_none());
    }

    #[test]
    fn cut_mask_marks_pixels_just_outside_the_flagged_edge() {
        let poly = Polygon::rect(10.0, 10.0, 30.0, 25.0);
        // 변 1: 오른쪽 변(x = 30).
        let r = regions_with_cuts(&poly, None, 50, 40, &[1]).unwrap();
        for y in 10..25 {
            assert_eq!(r.cut.get(30, y), 1, "y={y}");
            assert_eq!(r.cut.get(31, y), 0);
            assert_eq!(r.cut.get(29, y), 0);
        }
        // 윗변·아랫변 바깥과 모서리 대각선 화소는 표시하지 않는다.
        assert_eq!(r.cut.get(29, 9), 0);
        assert_eq!(r.cut.get(30, 9), 0);
        assert_eq!(r.cut.get(30, 25), 0);
        assert_eq!(r.cut.data.iter().filter(|&&v| v != 0).count(), 15);
        assert!(matches!(
            regions_with_cuts(&poly, None, 50, 40, &[4]),
            Err(PadError::Index { .. })
        ));
    }

    #[test]
    fn invalid_inputs_are_errors() {
        let poly = Polygon::rect(1.0, 1.0, 5.0, 5.0);
        assert!(regions(&poly, None, 0, 10).is_err());
        let bow = Polygon::from_xy(&[(0.0, 0.0), (10.0, 10.0), (10.0, 0.0), (0.0, 10.0)]);
        assert!(regions(&bow, None, 20, 20).is_err());
        let nan = LineY::new(f64::NAN, 0.0);
        assert!(regions(&poly, Some(&nan), 10, 10).is_err());
    }

    #[test]
    fn widths_follow_the_trapezoids() {
        let (poly, bond) = bonded_outline();
        let rule = CdRule::default();
        // 위 pad: 접합면 폭 140, 윗변 폭 120, 높이 40 → 10% 들어간 곳은 140 - 2 = 138.
        let u = pad_width_at(&poly, Some(&bond), PadPart::Upper, &rule).unwrap();
        assert!((u.width_px - 138.0).abs() < 1e-9, "{u:?}");
        assert!((u.a.y - 56.0).abs() < 1e-9);
        let l = pad_width_at(&poly, Some(&bond), PadPart::Lower, &rule).unwrap();
        assert!((l.width_px - 138.0).abs() < 1e-9, "{l:?}");
        assert!((l.a.y - 64.0).abs() < 1e-9);
        let wide = cd_width(&poly, Some(&bond), &rule).unwrap();
        assert_eq!(wide.part, PadPart::Upper);
        assert!(pad_width_at(&poly, None, PadPart::Upper, &rule).is_none());

        let single = Polygon::from_xy(&[(10.0, 10.0), (110.0, 10.0), (100.0, 60.0), (20.0, 60.0)]);
        let s = cd_width(&single, None, &rule).unwrap();
        assert_eq!(s.part, PadPart::Single);
        assert!((s.width_px - 98.0).abs() < 1e-9, "{s:?}");
        let half = pad_width_at(
            &single,
            None,
            PadPart::Single,
            &CdRule {
                pad: CdPad::Wider,
                depth_ratio: 0.5,
            },
        )
        .unwrap();
        assert!((half.width_px - 90.0).abs() < 1e-9);
    }

    #[test]
    fn cd_check_flags_mismatch() {
        let ok = cd_check(750.0, 4.0, 3000.0, CD_TOLERANCE_DEFAULT).unwrap();
        assert!(!ok.mismatch);
        assert_eq!(ok.measured_nm, 3000.0);
        let bad = cd_check(700.0, 4.0, 3000.0, CD_TOLERANCE_DEFAULT).unwrap();
        assert!(bad.mismatch);
        assert!((bad.ratio - 2800.0 / 3000.0).abs() < 1e-12);
        assert!(cd_check(700.0, 4.0, 0.0, 0.05).is_none());
        assert!(cd_check(f64::NAN, 4.0, 3000.0, 0.05).is_none());
        assert!(cd_check(700.0, 4.0, 3000.0, -1.0).is_none());
    }
}
