//! 표시(flag) 계산. 사람이 꼭 봐야 하는 것만 낸다.
//!
//! - ROI 확인: 손으로 고치지 않았고 자동 ROI가 자기 점검을 통과하지 못했다(확인 필요·찾지 못함).
//! - 접합선 확인(분석 2): 손으로 끌지 않았고 자동 접합선을 자신 있게 찾지 못했다. 후보가 있으면 [맞음]을 누를 수 있다.
//! - void 확인(분석 2): void 자동 검출이 '확인 필요'를 냈다.
//! - 분석 실패: 지금 입력으로 돌린 분석이 실패했다.
//!
//! 표시마다 지문(sig)을 둔다. [맞음]을 누를 때의 지문과 지금 지문이 다르면(자동 값이 바뀜) 다시 확인할 목록에 든다.

use pg_pad::OutlineStatus;

use crate::image::{AnalysisSlot, ImageEntry};
use crate::model::{Flag, FlagCode};
use crate::session::Session;

fn sig(parts: &str) -> String {
    pg_input::sha256_hex(parts.as_bytes())
        .chars()
        .take(16)
        .collect()
}

/// 접합선 확인 표시의 지문: 지금 자동으로 고른 선(없으면 없음). 표시와 '확인' 판정이 함께 쓴다.
pub(crate) fn bond_sig(e: &ImageEntry) -> String {
    let cand = e.auto_bond().map(|c| (c.line.y0, c.line.slope));
    sig(&format!("bond|{cand:?}"))
}

fn pts_text(poly: &pg_img::geom::Polygon) -> String {
    let v: Vec<(f64, f64)> = poly.pts.iter().map(|p| (p.x, p.y)).collect();
    format!("{v:?}")
}

fn image_flags(e: &ImageEntry, desired: Option<&str>) -> Vec<Flag> {
    let mut out = Vec::new();
    if !e.analyzable() {
        return out;
    }
    let r = &e.cu_roi;
    if !e.roi_edited() && r.status != OutlineStatus::Auto {
        out.push(Flag {
            code: FlagCode::RoiCheck,
            message: if r.status == OutlineStatus::NotFound {
                "Cu 영역을 찾지 못해 영상 전체를 잡았습니다. ROI를 다시 그려 주세요.".to_string()
            } else {
                "ROI가 Cu 영역과 맞는지 봐 주세요.".to_string()
            },
            sig: sig(&format!("roi|{:?}|{}", r.status, pts_text(&r.outline))),
            can_accept: true,
        });
    }
    if e.joint() && e.user_bond.is_none() && !e.bond_sure() {
        // 후보가 없으면 결정 size만 잰다. [맞음]은 '접합선 없이 결정 size만'을 받아들이는 뜻이다.
        let cand = e.auto_bond();
        out.push(Flag {
            code: FlagCode::BondCheck,
            message: if cand.is_some() {
                "접합선이 맞는지 봐 주세요. 틀리면 선을 끌어 옮기세요.".to_string()
            } else {
                "접합선을 찾지 못해 결정 size만 잽니다. 접합면이 보이면 가운데 선을 끌어 접합면에 맞춰 주세요."
                    .to_string()
            },
            sig: bond_sig(e),
            can_accept: true,
        });
    }
    if let (Some(key), Some(v)) = (e.void_key(), e.current_voids())
        && v.status == OutlineStatus::NeedsConfirm
    {
        out.push(Flag {
            code: FlagCode::VoidCheck,
            message: "void 표시가 맞는지 봐 주세요.".to_string(),
            sig: sig(&format!("void|{key}|{}", v.void_count)),
            can_accept: true,
        });
    }
    if let AnalysisSlot::Failed { key, message } = &e.analysis
        && Some(key.as_str()) == desired
    {
        out.push(Flag {
            code: FlagCode::AnalysisFailed,
            message: message.clone(),
            sig: sig(&format!("failed|{key}")),
            can_accept: false,
        });
    }
    out
}

/// 모든 이미지의 표시를 다시 계산한다.
pub(crate) fn recompute(s: &mut Session) {
    let desired: Vec<(String, Option<String>)> = s
        .images
        .values()
        .map(|e| (e.id.clone(), s.desired_key(e)))
        .collect();
    for (id, d) in desired {
        if let Some(e) = s.images.get_mut(&id) {
            e.flags = image_flags(e, d.as_deref());
        }
    }
}
