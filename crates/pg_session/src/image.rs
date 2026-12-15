//! 올린 이미지 한 장의 상태와, 그 이미지의 실제 분석 영역(자동 + 사용자 수정).
//!
//! 분석 영역은 늘 Cu 자동 ROI([`ImageEntry::cu_roi`])이고, 사용자가 다각형으로 고치면 그것([`ImageEntry::user_roi`])을 쓴다.
//! 분석 2(joint void + 결정 size)에서는 접합선도 쓴다. 고르는 순서는 [`choose_bond`]에 있다: 사용자가 끈 선,
//! ROI 안에서 찾은 선([`ImageEntry::roi_bond`]), pad 찾기가 절연막에서 찾은 선([`ImageEntry::detection`]).
//! 셋 다 없으면 그 이미지는 ROI 전체로 결정 size만 잰다(BIF·GPD·void 없음). pad 찾기의 윤곽은 쓰지 않는다.

use std::sync::Arc;

use pg_base::{Obj, Value};
use pg_img::Gray8;
use pg_img::geom::{LineY, Polygon};
use pg_input::{Case, Decision, DeviceCorrection, LoadedImage, NeededInput, Overrides};
use pg_pad::{
    BondStatus, BondVoidDetection, CuRoiDetection, OutlineStatus, PadDetection, PadKind,
    RoiBondDetection,
};
use pg_pipeline::StageCache;
use pg_pipeline::{ImageAnalysis, Regions};

use crate::clock::Timestamp;
use crate::folders::CleanPath;
use crate::model::{Analysis, Exclusion, Flag, FlagCode};

/// 분석에 쓴 영역의 출처(보고서에 적는다).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RegionSource {
    /// Cu 자동 ROI.
    CuRoiAuto,
    /// 손으로 고친 ROI.
    CuRoiEdited,
}

impl RegionSource {
    /// 영문 코드(보고서 자료 JSON의 `region_source`와 같다).
    pub fn code(self) -> &'static str {
        match self {
            RegionSource::CuRoiAuto => "cu_roi_auto",
            RegionSource::CuRoiEdited => "cu_roi_edited",
        }
    }
}

/// 분석 2의 접합선이 어디서 왔는지.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BondOrigin {
    /// 사용자가 끈 선.
    Manual,
    /// ROI 안에서 자신 있게 찾은 선.
    RoiAuto,
    /// ROI 안에서 찾은 후보(눈으로 확인 필요).
    RoiCandidate,
    /// pad 찾기가 절연막에서 자신 있게 찾은 선.
    PadAuto,
    /// pad 찾기의 후보·약한 후보(눈으로 확인 필요).
    PadCandidate,
}

/// 고른 접합선과 그 출처.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct BondChoice {
    /// 선.
    pub line: LineY,
    /// 출처.
    pub origin: BondOrigin,
}

impl BondChoice {
    /// 확인 없이 써도 되는 선인지(손으로 끈 선, 자신 있게 찾은 선).
    pub fn sure(&self) -> bool {
        matches!(
            self.origin,
            BondOrigin::Manual | BondOrigin::RoiAuto | BondOrigin::PadAuto
        )
    }
}

/// 접합선을 고른다: (a) 사용자가 끈 선, (b) ROI 안에서 찾은 선(자신 있음·후보), (c) pad 찾기의 접합선
/// (자신 있음·후보·약한 후보). 모두 없으면 `None`(그 이미지는 결정 size만 잰다).
pub(crate) fn choose_bond(
    user: Option<LineY>,
    roi: &RoiBondDetection,
    pad: &pg_pad::BondLine,
) -> Option<BondChoice> {
    if let Some(line) = user {
        return Some(BondChoice {
            line,
            origin: BondOrigin::Manual,
        });
    }
    if let Some(line) = roi.line {
        match roi.status {
            OutlineStatus::Auto => {
                return Some(BondChoice {
                    line,
                    origin: BondOrigin::RoiAuto,
                });
            }
            OutlineStatus::NeedsConfirm => {
                return Some(BondChoice {
                    line,
                    origin: BondOrigin::RoiCandidate,
                });
            }
            OutlineStatus::NotFound => {}
        }
    }
    if pad.status == BondStatus::Auto
        && let Some(line) = pad.line
    {
        return Some(BondChoice {
            line,
            origin: BondOrigin::PadAuto,
        });
    }
    pad.best_line().map(|line| BondChoice {
        line,
        origin: BondOrigin::PadCandidate,
    })
}

/// ROI 안 접합선 찾기를 돌리고 결과를 점검한다. 내부 오류가 나거나 선이 영상 밖·너무 기울었으면 '찾지 못함'으로 둔다.
pub(crate) fn detect_roi_bond_checked(gray: &Gray8, roi: &Polygon) -> RoiBondDetection {
    let not_found = |why: &str| RoiBondDetection {
        line: None,
        status: OutlineStatus::NotFound,
        reasons: vec![why.to_string()],
    };
    let r = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        pg_pad::detect_bond_in_roi(gray, roi)
    }));
    let Ok(mut r) = r else {
        return not_found("접합선을 찾는 중 내부 오류가 났습니다. 그림에서 선을 끌어 놓아 주세요.");
    };
    if let Some(l) = r.line {
        let (w, h) = (gray.w as f64, gray.h as f64);
        let ok = l.y0.is_finite()
            && l.slope.is_finite()
            && l.slope.abs() <= pg_pipeline::BondLine::MAX_ABS_SLOPE
            && (0.0..=h).contains(&l.y_at(0.0))
            && (0.0..=h).contains(&l.y_at(w));
        if !ok {
            return not_found("찾은 접합선이 영상 밖으로 나가 쓰지 않았습니다.");
        }
    } else {
        r.status = OutlineStatus::NotFound;
    }
    if r.status == OutlineStatus::NotFound {
        r.line = None;
    }
    r
}

/// 분석 상태.
#[derive(Debug, Clone)]
pub enum AnalysisSlot {
    /// 분석한 적 없음.
    None,
    /// 분석을 끝냈다.
    Done {
        /// 분석 입력의 열쇠.
        key: String,
        /// 결과.
        result: Arc<ImageAnalysis>,
    },
    /// 분석하지 못했다.
    Failed {
        /// 분석 입력의 열쇠.
        key: String,
        /// 한국어 사유.
        message: String,
    },
}

impl AnalysisSlot {
    /// 열쇠(있으면).
    pub fn key(&self) -> Option<&str> {
        match self {
            AnalysisSlot::None => None,
            AnalysisSlot::Done { key, .. } | AnalysisSlot::Failed { key, .. } => Some(key),
        }
    }
}

/// void 검출 결과와 그 입력의 열쇠.
#[derive(Debug, Clone)]
pub struct VoidSlot {
    /// 입력(영상·ROI·접합선)의 열쇠.
    pub key: String,
    /// 결과(검출 중 내부 오류가 났으면 `None`: void 없이 분석하고 BIF·GPD는 잠정으로 남는다).
    pub det: Option<Arc<BondVoidDetection>>,
}

/// ROI·접합선 수정 기록 하나(보고서 부록에 적는다).
#[derive(Debug, Clone, PartialEq)]
pub struct EditRecord {
    /// 무엇을 했는지(한국어).
    pub what: &'static str,
    /// 시각.
    pub at: Timestamp,
}

/// 이미지 한 장.
#[derive(Debug)]
pub struct ImageEntry {
    /// 고정 id(내용 지문과 경로의 해시). 올린 순서와 상관없다.
    pub id: String,
    /// 다듬은 경로.
    pub path: CleanPath,
    /// 파일 바이트의 SHA-256(16진).
    pub fingerprint: String,
    /// 파일 크기.
    pub file_size: u64,
    /// 읽어 낸 정보(화소는 `gray`로 옮겨 두고 여기 영상은 비운다).
    pub loaded: LoadedImage,
    /// 분석용 영상(데이터 바 잘라 냄).
    pub gray: Arc<Gray8>,
    /// 사용자 입력(CASE, 화소 크기). CASE는 조건의 시편 선택에서 온다.
    pub overrides: Overrides,
    /// 판단(CASE, 세로 보정, 축척).
    pub decision: Decision,
    /// 조건 id.
    pub condition: Option<String>,
    /// 올린 시각(기록용).
    pub uploaded_at: Timestamp,
    /// 접합 쌍으로 보고 찾은 pad 찾기 결과(접합선만 쓴다).
    pub detection: PadDetection,
    /// 사용자가 끈 접합선.
    pub user_bond: Option<LineY>,
    /// Cu 자동 ROI 결과(올릴 때 한 번 계산한다).
    pub cu_roi: CuRoiDetection,
    /// 자동 ROI를 찾을 때 기본값과 다르게 쓴 설정(없으면 비어 있음. 보고서에 적는다).
    pub roi_changes: Vec<String>,
    /// 사용자가 그리거나 고친 ROI.
    pub user_roi: Option<Polygon>,
    /// 'Cu 내부를 자른 변': 지금 쓰는 윤곽([`ImageEntry::outline`])의 변 번호(변 `i`는 꼭짓점 `i`에서 `i+1`로).
    /// 사용자가 고른 것만 들어 있고, 작은 번호부터 겹치지 않게 둔다. 윤곽을 통째로 바꾸면 새로 받은 것으로 바꾼다.
    pub cut_edges: Vec<usize>,
    /// 픽셀 크기를 이 이미지에 따로 넣었는지(모두에 같은 값을 넣어도 바꾸지 않는다).
    pub pixel_own: bool,
    /// 자동 ROI 안에서 찾은 접합선(올릴 때 한 번).
    pub roi_bond_auto: RoiBondDetection,
    /// 고친 ROI 안에서 찾은 접합선(ROI를 고칠 때마다 다시 찾는다).
    pub roi_bond_user: Option<RoiBondDetection>,
    /// 분석 종류(세션이 조건의 선택에 맞춰 둔다).
    pub analysis_kind: Analysis,
    /// [맞음] 기록: 종류 → 그때의 지문.
    pub accepted: std::collections::BTreeMap<FlagCode, String>,
    /// 지금의 표시(다시 계산한 것).
    pub flags: Vec<Flag>,
    /// 뺀 기록.
    pub exclusion: Option<Exclusion>,
    /// void 검출 결과(분석 2만).
    pub voids: Option<VoidSlot>,
    /// 단계 캐시. 분석 작업이 가져가 있는 동안은 `None`.
    pub cache: Option<StageCache>,
    /// 분석 상태.
    pub analysis: AnalysisSlot,
    /// 수정 기록.
    pub edits: Vec<EditRecord>,
}

impl ImageEntry {
    /// 분석 2(joint void + 결정 size)인지.
    pub fn joint(&self) -> bool {
        self.analysis_kind == Analysis::Joint
    }

    /// 유형: 분석 2는 접합 쌍(위아래를 나눠 잰다), 분석 1은 단독.
    pub fn kind(&self) -> PadKind {
        if self.joint() {
            PadKind::Bonded
        } else {
            PadKind::Single
        }
    }

    /// 지금 쓰는 ROI(사용자가 고친 것이 있으면 그것, 없으면 자동 ROI).
    pub fn outline(&self) -> &Polygon {
        self.user_roi.as_ref().unwrap_or(&self.cu_roi.outline)
    }

    /// ROI를 손으로 고쳤는지.
    pub fn roi_edited(&self) -> bool {
        self.user_roi.is_some()
    }

    /// 분석 영역의 출처.
    pub fn region_source(&self) -> RegionSource {
        if self.roi_edited() {
            RegionSource::CuRoiEdited
        } else {
            RegionSource::CuRoiAuto
        }
    }

    /// 지금 ROI 안에서 찾은 접합선 결과.
    pub fn roi_bond(&self) -> &RoiBondDetection {
        match (&self.user_roi, &self.roi_bond_user) {
            (Some(_), Some(r)) => r,
            _ => &self.roi_bond_auto,
        }
    }

    /// 자동으로 고른 접합선(사용자가 끈 선은 빼고). 분석 1이어도 계산한다.
    pub fn auto_bond(&self) -> Option<BondChoice> {
        choose_bond(None, self.roi_bond(), &self.detection.bond)
    }

    /// 지금 쓰는 접합선과 출처(분석 2만). 순서는 [`choose_bond`].
    pub fn bond_choice(&self) -> Option<BondChoice> {
        if !self.joint() {
            return None;
        }
        choose_bond(self.user_bond, self.roi_bond(), &self.detection.bond)
    }

    /// 지금 쓰는 접합선(분석 2만). 없으면 그 이미지는 결정 size만 잰다.
    pub fn bond_line(&self) -> Option<LineY> {
        self.bond_choice().map(|c| c.line)
    }

    /// 분석 2인데 접합선이 없어 결정 size만 재는지.
    pub fn bond_missing(&self) -> bool {
        self.joint() && self.bond_line().is_none()
    }

    /// 실제로 접합선 위아래를 나눠 재는지(분석 2이고 접합선이 있음).
    pub fn measures_joint(&self) -> bool {
        self.joint() && self.bond_line().is_some()
    }

    /// 자동 접합선을 자신 있게 찾았는지.
    pub fn bond_sure(&self) -> bool {
        self.auto_bond().is_some_and(|c| c.sure())
    }

    /// 접합선을 정한 방법(분석 2만). 자동 후보는 지금 후보를 [맞음]으로 받아들였을 때만 '확인'이다.
    pub fn bond_source(&self) -> Option<pg_compare::BondLineSource> {
        if !self.joint() {
            return None;
        }
        if self.user_bond.is_some() {
            return Some(pg_compare::BondLineSource::Manual);
        }
        match self.auto_bond() {
            Some(c) if c.sure() => Some(pg_compare::BondLineSource::Auto),
            Some(_) if self.bond_candidate_accepted() => {
                Some(pg_compare::BondLineSource::Confirmed)
            }
            Some(_) => Some(pg_compare::BondLineSource::Candidate),
            None => None,
        }
    }

    /// 지금의 자동 접합선 후보를 사용자가 [맞음]으로 받아들였는지. 받아들인 뒤 후보가 바뀌었으면 거짓이다.
    pub fn bond_candidate_accepted(&self) -> bool {
        self.accepted.get(&FlagCode::BondCheck) == Some(&crate::flags::bond_sig(self))
    }

    /// 접합선을 손으로 끌었는지.
    pub fn bond_edited(&self) -> bool {
        self.joint() && self.user_bond.is_some()
    }

    /// void 검출 입력의 열쇠(분석 2이고 접합선이 있을 때만).
    pub fn void_key(&self) -> Option<String> {
        let line = self.bond_line()?;
        if !self.joint() {
            return None;
        }
        let pts: Vec<(f64, f64)> = self.outline().pts.iter().map(|p| (p.x, p.y)).collect();
        let text = format!(
            "void-v1|{}|{}x{}|{:?}|{:?}",
            self.fingerprint,
            self.gray.w,
            self.gray.h,
            pts,
            (line.y0, line.slope)
        );
        Some(pg_input::sha256_hex(text.as_bytes()))
    }

    /// 지금 입력과 맞는 void 검출 칸(검출을 마쳤으면 `Some`).
    pub fn void_slot(&self) -> Option<&VoidSlot> {
        let key = self.void_key()?;
        self.voids.as_ref().filter(|v| v.key == key)
    }

    /// 실제로 접합부를 판독한 결과만 반환한다. 판독 불가는 검출 0개와 다르다.
    pub fn current_voids(&self) -> Option<&Arc<BondVoidDetection>> {
        self.void_slot()
            .and_then(|v| v.det.as_ref())
            .filter(|v| v.status != OutlineStatus::NotFound)
    }

    /// void 검출을 다시 해야 하는지(분석할 이미지이고 분석 2이며 접합선이 있는데 결과가 없거나 낡음).
    pub fn needs_voids(&self) -> bool {
        self.analyzable() && self.void_key().is_some() && self.void_slot().is_none()
    }

    /// CASE(정해졌으면).
    pub fn case(&self) -> Option<Case> {
        self.decision.case.case
    }

    /// 스테이지 기울기·단면 관찰각·장비 배율을 구분해 모든 단계에 같은 값을 제공한다.
    pub fn correction_json(&self) -> Value {
        let d = &self.decision;
        let v = &d.vertical;
        Obj::new()
            .put("view_angle_deg", v.view_angle_deg)
            .put("individual", self.case() == Some(Case::Case2) && self.overrides.fib_angle_deg.is_some())
            .put("stage_tilt_deg", d.case.tilt_deg)
            .put("device_angle_deg", v.device_angle_deg)
            .put("device_factor", v.device_factor)
            .put("target", v.target)
            .put("factor", v.factor)
            .put("device", v.device.label())
            .put("device_code", v.device.id())
            .put("unverified", v.unverified)
            .put("provisional", v.provisional)
            .put("px_w_nm", d.scale.px_w_nm)
            .put("px_h_nm", d.scale.px_h_nm)
            .build()
    }

    /// 최종 화소 크기(가로, 세로 nm/px). 세로 보정이 이미 들어 있다.
    pub fn px(&self) -> Option<(f64, f64)> {
        match (self.decision.scale.px_w_nm, self.decision.scale.px_h_nm) {
            (Some(w), Some(h)) if w.is_finite() && h.is_finite() && w > 0.0 && h > 0.0 => {
                Some((w, h))
            }
            _ => None,
        }
    }

    /// 픽셀 크기를 넣어야 하는지(장비 정보에 없고 아직 넣지 않음).
    pub fn needs_pixel(&self) -> bool {
        // CASE를 고르기 전에는 원래 크기를 알아도 보정된 세로 크기를 계산할 수 없다.
        // 이때 세로 값이 없다는 이유로 이미 아는 픽셀 크기를 다시 묻지 않는다.
        self.decision.needs.contains(&NeededInput::PixelSize)
            || (self.case().is_some() && self.px().is_none())
    }

    /// 픽셀 크기를 사용자에게 받는 이미지인지(장비 정보에 없거나 이미 넣은 값을 씀).
    pub fn asks_pixel(&self) -> bool {
        !self.device_excluded()
            && (self.overrides.pixel_size_nm.is_some()
                || self.decision.needs.contains(&NeededInput::PixelSize))
    }

    /// 높이 보정 기록이 없는 CASE 2. 자동 판별한 사진도 사용자가 보정 여부를 알면 정정할 수 있다.
    pub fn asks_device(&self) -> bool {
        !self.device_excluded()
            && self.case() == Some(Case::Case2)
            && (self.device_unanswered() || self.decision.vertical.unverified
                || matches!(
                    self.decision.vertical.device,
                    DeviceCorrection::UserYes
                        | DeviceCorrection::UserNo
                        | DeviceCorrection::UserUnknown
                ))
    }

    /// 장비 보정 여부를 아직 답하지 않았는지.
    pub fn device_unanswered(&self) -> bool {
        self.decision.needs.contains(&NeededInput::DeviceCorrection)
    }

    /// 장비 정보로 '촬영 조건 다름'이 확인돼 자동으로 빠진 이미지인지(이온빔이 아닌 영상 등).
    pub fn device_excluded(&self) -> bool {
        self.decision.excluded()
    }

    /// 분석에 들어가는지(사용자·자동 제외도, 장비 정보 제외도 아님).
    pub fn included(&self) -> bool {
        self.exclusion.is_none() && !self.device_excluded()
    }

    /// 분석할 수 있는 이미지인지(포함되고 CASE·화소 크기가 정해짐).
    pub fn analyzable(&self) -> bool {
        self.included() && self.decision.ready && self.case().is_some() && self.px().is_some()
    }

    /// 표시가 처리되지 않았는지.
    pub fn flag_unresolved(&self, f: &Flag) -> bool {
        self.accepted.get(&f.code) != Some(&f.sig)
    }

    /// 처리되지 않은 표시 수(분석에 들어가는 이미지만).
    pub fn unresolved_count(&self) -> usize {
        if !self.included() {
            return 0;
        }
        self.flags
            .iter()
            .filter(|f| self.flag_unresolved(f))
            .count()
    }

    /// 이 이미지의 완료된 분석(열쇠가 `key`와 같을 때만).
    pub fn done_analysis(&self, key: &str) -> Option<&Arc<ImageAnalysis>> {
        match &self.analysis {
            AnalysisSlot::Done { key: k, result } if k == key => Some(result),
            _ => None,
        }
    }

    /// 화면용 ROI·접합선·void JSON(분석 결과 수치는 넣지 않는다).
    pub fn shape_json(&self) -> Value {
        let roi = pg_pad::outline_to_json(
            self.outline(),
            &vec![pg_pad::VertexRole::Extra; self.outline().pts.len()],
            None,
        );
        let bond = self.bond_line().map(|l| {
            Obj::new()
                .put("y0", l.y0)
                .put("slope", l.slope)
                .put("source", self.bond_source().map(|b| b.code()))
                .put("label", self.bond_source().map(|b| b.label()))
                .put("review", self.bond_source().map(|b| b.review_label()))
                // 확인할 후보의 지문. 자동 선을 자신 있게 찾았거나 직접 고친 선이면 없다.
                .put(
                    "candidate",
                    (self.user_bond.is_none() && !self.bond_sure())
                        .then(|| crate::flags::bond_sig(self)),
                )
                .put(
                    "state",
                    if self.user_bond.is_some() {
                        "manual"
                    } else if self.bond_sure() || self.bond_candidate_accepted() {
                        "auto"
                    } else {
                        "candidate"
                    },
                )
                .build()
        });
        let voids = if !self.joint() {
            Value::Null
        } else {
            match (self.void_key(), self.void_slot().map(|s| s.det.as_ref())) {
                (None, _) => Obj::new().put("state", "no_line").build(),
                (Some(_), None) => Obj::new().put("state", "computing").build(),
                (Some(_), Some(None)) => Obj::new().put("state", "not_found").build(),
                (Some(key), Some(Some(v))) => Obj::new()
                    .put("revision", key)
                    .put(
                        "state",
                        match v.status {
                            OutlineStatus::Auto => "auto",
                            OutlineStatus::NeedsConfirm => "needs_confirm",
                            OutlineStatus::NotFound => "not_found",
                        },
                    )
                    .put("count", (v.status != OutlineStatus::NotFound).then_some(v.void_count))
                    .put("suspected", (v.status != OutlineStatus::NotFound).then_some(v.suspected_count))
                    .put("reason", v.reasons.first().map(String::as_str))
                    .build(),
            }
        };
        Obj::new()
            .put(
                "roi",
                roi.get("outline")
                    .cloned()
                    .unwrap_or(Value::Arr(Vec::new())),
            )
            .put("roi_edited", self.roi_edited())
            .put("cut_edges", self.cut_edges.clone())
            .put("bond", bond)
            .put("voids", voids)
            .build()
    }
}

/// Cu 자동 ROI를 찾는다(올릴 때 한 번, 세션 잠금 밖에서). 결과 윤곽이 분석 영역으로 쓸 수 없는 모양이면
/// (pg_pad가 약속한 일은 아니지만 지키려고) 영상 전체로 바꾸고 '찾지 못함'으로 적는다.
pub(crate) fn detect_cu_roi_checked(gray: &Gray8, params: &pg_pad::CuRoiParams) -> CuRoiDetection {
    let mut r = pg_pad::detect_cu_roi(gray, params);
    let min = pg_pipeline::MIN_REGION_PX as f64;
    if let Err(issue) = pg_pad::check_outline(&r.outline, gray.w, gray.h, min) {
        r.outline = full_image_polygon(gray.w, gray.h);
        r.status = OutlineStatus::NotFound;
        r.reasons.push(format!(
            "자동 ROI 모양을 쓸 수 없어 영상 전체로 두었습니다({issue})."
        ));
        r.coverage = 1.0;
    }
    r
}

/// 영상 전체를 덮는 윤곽: 화소 가장자리 좌표로 `(0,0) → (w,0) → (w,h) → (0,h)`.
pub(crate) fn full_image_polygon(w: usize, h: usize) -> Polygon {
    Polygon::rect(0.0, 0.0, w as f64, h as f64)
}

/// 분석 영역을 만든다(분석 작업이 쓴다). 분석 2면 void 등급을 붙인다.
/// `cut_edges`는 사용자가 고른 'Cu 내부를 자른 변'이다: 그 변에서 끝난 절편은 ½로 세고, 닿은 grain은 ECD에서 뺀다.
pub(crate) fn regions_for(
    outline: &Polygon,
    bond: Option<&LineY>,
    voids: Option<&Gray8>,
    w: usize,
    h: usize,
    cut_edges: &[usize],
) -> Result<Regions, String> {
    let r = pg_pad::regions_with_cuts(outline, bond, w, h, cut_edges)
        .map_err(|e| format!("분석 영역을 만들지 못했습니다: {e}"))?;
    let mut regions = Regions::new(r.all);
    if !cut_edges.is_empty() {
        regions = regions.with_cut(r.cut);
    }
    Ok(match voids {
        Some(v) => regions.with_voids(v.clone()),
        None => regions,
    })
}
