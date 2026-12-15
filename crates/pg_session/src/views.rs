//! 화면에 보낼 JSON 보기. 화면은 [`Session::view`] 한 번으로 지금 화면을 그린다.
//!
//! 보기에는 사용자가 다음 행동에 필요한 것만 넣는다(설정 번호, 판정 근거, 알고리즘 이름, 화소 단위 내부 값은 넣지 않는다).
//! 그런 기록은 보고서 부록에만 적는다.

use pg_base::{Obj, Value};
use pg_input::Case;

use crate::error::{SessionError, SessionResult};
use crate::image::{AnalysisSlot, ImageEntry};
use crate::model::{Analysis, Stage, specimen_label};
use crate::render::{Format, Picture, gray_picture, overlay_picture, preview_picture, void_picture};
use pg_pipeline::PreviewKind;
use crate::session::Session;

/// 화면에 늘 보이는 안내.
pub const MEMORY_NOTICE: &str = "올린 이미지와 결과는 이 PC의 메모리에만 있습니다. 프로그램을 끝내면 사라지니 보고서를 먼저 저장하세요.";

/// 그림 종류.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PictureKind {
    /// 분석용 영상(데이터 바 잘라 냄).
    Base,
    /// 작은 미리보기(긴 변 256).
    Thumb,
    /// grain 경계 겹쳐 그리기용 투명 PNG(한 가지 색). 분석이 끝난 뒤.
    Boundaries,
    /// void 겹쳐 그리기용 투명 PNG(분석 2, void를 찾은 뒤).
    Voids,
    Process(PreviewKind),
}

impl PictureKind {
    /// 이름에서 읽는다.
    pub fn parse(text: &str) -> SessionResult<PictureKind> {
        match text {
            "base" => Ok(PictureKind::Base),
            "thumb" => Ok(PictureKind::Thumb),
            "boundaries" => Ok(PictureKind::Boundaries),
            "voids" => Ok(PictureKind::Voids),
            "contrast" => Ok(Self::Process(PreviewKind::Contrast)),
            "edges" => Ok(Self::Process(PreviewKind::Edges)),
            "seeds" => Ok(Self::Process(PreviewKind::Seeds)),
            "watershed" => Ok(Self::Process(PreviewKind::Watershed)),
            _ => Err(SessionError::bad_request(
                "지원하지 않는 그림 종류(kind)입니다.",
            )),
        }
    }
}

fn case_code(c: Option<Case>) -> Value {
    c.map_or(Value::Null, |c| Value::from(c.id()))
}

fn steps_json(current: Stage) -> Value {
    let steps = [
        (1, "collect", "입력", Some(Stage::Collect)),
        (2, "roi", "ROI 확인", Some(Stage::Roi)),
        (3, "results", "결과", Some(Stage::Results)),
        (4, "report", "보고서", None),
    ];
    Value::Arr(
        steps
            .iter()
            .map(|(n, id, label, st)| {
                Obj::new()
                    .put("step", *n)
                    .put("id", *id)
                    .put("label", *label)
                    .put("current", *st == Some(current))
                    .build()
            })
            .collect(),
    )
}

impl Session {
    fn progress_json(&self) -> Value {
        let (done, total, running) = self.progress_parts();
        let current = running.map(|(id, stage)| {
            Obj::new()
                .put("ref", id.as_str())
                .put(
                    "file_name",
                    self.images.get(&id).map(|e| e.path.file.clone()),
                )
                .put("stage", stage)
                .build()
        });
        let voids = running_is_void(self);
        Obj::new()
            .put("running", total > done)
            .put("done", done)
            .put("total", total)
            .put("current", current)
            .put(
                "message",
                if total > done {
                    if voids {
                        format!("void 찾는 중: {total}장 가운데 {done}장 끝남")
                    } else {
                        format!("분석 중: {total}장 가운데 {done}장 끝남")
                    }
                } else {
                    String::new()
                },
            )
            .build()
    }

    /// 이미지 분석 상태(수치 없음).
    pub(crate) fn analysis_state_json(&self, e: &ImageEntry) -> Value {
        let (state, message) = if !e.included() {
            ("excluded", String::new())
        } else if !e.analyzable() {
            (
                "not_ready",
                "시편이나 픽셀 크기가 정해지지 않았습니다.".to_string(),
            )
        } else {
            match self.job_spec(e) {
                Err(why) if !why.is_empty() => ("waiting", why),
                Err(_) => ("not_ready", String::new()),
                Ok(spec) => {
                    if self.running.as_ref().is_some_and(|r| r.image_id == e.id) {
                        ("running", "분석 중입니다.".to_string())
                    } else {
                        match &e.analysis {
                            AnalysisSlot::Done { key, .. } if *key == spec.key => {
                                ("done", String::new())
                            }
                            AnalysisSlot::Failed { key, message } if *key == spec.key => {
                                ("failed", message.clone())
                            }
                            _ if self.stage != Stage::Results => ("not_started", String::new()),
                            _ => ("queued", "분석을 기다립니다.".to_string()),
                        }
                    }
                }
            }
        };
        Obj::new()
            .put("state", state)
            .put("message", message)
            .build()
    }

    pub(crate) fn flags_json(&self, e: &ImageEntry) -> Value {
        Value::Arr(
            e.flags
                .iter()
                .filter(|_| e.included())
                .map(|f| {
                    Obj::new()
                        .put("code", f.code.code())
                        .put("label", f.code.label())
                        .put("message", f.message.as_str())
                        .put("sig", f.sig.as_str())
                        .put("can_accept", f.can_accept)
                        .put("resolved", !e.flag_unresolved(f))
                        .build()
                })
                .collect(),
        )
    }

    pub(crate) fn excluded_json(&self, e: &ImageEntry) -> Value {
        if let Some(x) = &e.exclusion {
            Obj::new()
                .put("code", x.reason.code())
                .put("reason", x.reason.label())
                .put("can_restore", true)
                .build()
        } else if e.device_excluded() {
            Obj::new()
                .put("code", "device_mismatch")
                .put("reason", "이온빔 영상이 아니라 제외")
                .put("can_restore", false)
                .build()
        } else {
            Value::Null
        }
    }

    /// 조건 순서(조건 목록의 차례).
    pub(crate) fn condition_rank(&self, e: &ImageEntry) -> usize {
        e.condition
            .as_deref()
            .and_then(|c| self.conditions.iter().position(|x| x.id == c))
            .unwrap_or(usize::MAX)
    }

    /// 화면 순서로 정렬한 이미지: 조건 순서, 경로.
    pub(crate) fn sorted_images(&self) -> Vec<&ImageEntry> {
        let mut list: Vec<&ImageEntry> = self.images.values().collect();
        list.sort_by(|a, b| {
            self.condition_rank(a)
                .cmp(&self.condition_rank(b))
                .then(a.path.display().cmp(&b.path.display()))
                .then(a.id.cmp(&b.id))
        });
        list
    }

    fn collect_image_json(&self, e: &ImageEntry) -> Value {
        Obj::new()
            .put("review_count", self.review_count(&e.id))
            .put("source_id", e.fingerprint.as_str())
            .put("die_id", self.die_ids.get(&e.id).map(String::as_str))
            .put("ref", e.id.as_str())
            .put("file_name", e.path.file.as_str())
            .put("path", e.path.display())
            .put("condition", e.condition.as_deref())
            .put(
                "condition_name",
                self.condition_name_of(e.condition.as_deref()),
            )
            .put("case", case_code(e.case()))
            .put("auto_case", case_code(self.auto_case(e)))
            .put("correction", e.correction_json())
            .put("calibration", {
                let d = &e.decision;
                Obj::new()
                    .put("stage_raw", d.case.tilt_source.as_ref().map(|s| s.raw_line.trim())
                        .or(d.case.tilt_raw.as_deref()))
                    .put("pixel_raw", d.scale.source.as_ref().map(|s| s.raw_line.trim()))
                    .put("notes", d.scale.notes.clone())
                    .put("rotation_warning", d.scan_rotation.warning.as_deref())
                    .build()
            })
            .put(
                "case_by_user",
                e.decision.case.status == pg_input::CaseStatus::Manual,
            )
            .put("analysis", e.analysis_kind.code())
            .put("needs_pixel", e.needs_pixel())
            .put("pixel", {
                let sc = &e.decision.scale;
                Obj::new()
                    .put("ask", e.asks_pixel())
                    .put("value", e.overrides.pixel_size_nm)
                    .put("own", e.pixel_own)
                    .put("recorded_nm", sc.recorded_w_nm.or(sc.recorded_h_nm))
                    .put("w_nm", sc.px_w_nm)
                    .put("h_nm", sc.px_h_nm)
                    .build()
            })
            .put("device", {
                let v = &e.decision.vertical;
                Obj::new()
                    .put("ask", e.asks_device())
                    .put("answer", e.overrides.device_corrected.map(|a| a.id()))
                    .put("label", v.device.label())
                    .put("factor", v.factor)
                    .put("unverified", v.unverified)
                    .build()
            })
            .put("width", e.gray.w)
            .put("height", e.gray.h)
            .put("excluded", self.excluded_json(e))
            .build()
    }

    fn conditions_json(&self) -> Value {
        Value::Arr(
            self.conditions
                .iter()
                .map(|c| {
                    let imgs: Vec<&ImageEntry> = self
                        .images
                        .values()
                        .filter(|e| e.condition.as_deref() == Some(c.id.as_str()))
                        .collect();
                    let autos: std::collections::BTreeSet<Option<Case>> =
                        imgs.iter().map(|e| self.auto_case(e)).collect();
                    let auto = match autos.len() {
                        1 => autos.into_iter().next().flatten(),
                        _ => None,
                    };
                    let case = c.setup.case.or(auto);
                    // 지금 쓰는 CASE마다의 장수(한 조건에 CASE 1과 CASE 2가 섞일 수 있다).
                    let counts: Vec<(Option<Case>, usize)> =
                        [Some(Case::Case1), Some(Case::Case2), None]
                            .into_iter()
                            .map(|k| {
                                let n = imgs
                                    .iter()
                                    .filter(|e| !e.device_excluded() && e.case() == k)
                                    .count();
                                (k, n)
                            })
                            .filter(|(_, n)| *n > 0)
                            .collect();
                    let has_case1 = case == Some(Case::Case1)
                        || counts.iter().any(|(k, _)| *k == Some(Case::Case1));
                    let analysis = if has_case1 {
                        c.setup.analysis.unwrap_or(Analysis::Joint)
                    } else {
                        Analysis::Grain
                    };
                    let unknown = imgs
                        .iter()
                        .filter(|e| !e.device_excluded() && self.auto_case(e).is_none())
                        .count();
                    let known: std::collections::BTreeSet<Case> =
                        imgs.iter().filter_map(|e| self.auto_case(e)).collect();
                    Obj::new()
                        .put("id", c.id.as_str())
                        .put("name", c.name.as_str())
                        .put("image_count", imgs.len())
                        .put("auto_case", case_code(auto))
                        .put("case", case_code(case))
                        .put("case_chosen", c.setup.case.is_some())
                        .put("case_mixed", counts.len() > 1)
                        .put("auto_mixed", known.len() + usize::from(unknown > 0) > 1)
                        .put("unknown_case", unknown)
                        .put("missing_case", case_code(c.setup.missing_case))
                        .put(
                            "cases",
                            Value::Arr(
                                counts
                                    .iter()
                                    .map(|(k, n)| {
                                        Obj::new()
                                            .put("case", case_code(*k))
                                            .put("count", *n)
                                            .build()
                                    })
                                    .collect(),
                            ),
                        )
                        .put("case_label", case.map(specimen_label))
                        .put("analysis", analysis.code())
                        .put("analysis_label", analysis.label())
                        .put(
                            "needs_pixel",
                            imgs.iter()
                                .filter(|e| e.included() && e.needs_pixel())
                                .count(),
                        )
                        .build()
                })
                .collect(),
        )
    }

    fn duplicate_warnings(&self) -> Vec<String> {
        let items: Vec<(String, String)> = self
            .sorted_images()
            .iter()
            .map(|e| (e.path.display(), e.fingerprint.clone()))
            .collect();
        let refs: Vec<(&str, &str)> = items
            .iter()
            .map(|(a, b)| (a.as_str(), b.as_str()))
            .collect();
        pg_input::find_duplicates(&refs)
            .into_iter()
            .map(|g| g.message)
            .collect()
    }

    fn roi_image_json(&self, e: &ImageEntry) -> Value {
        Obj::new()
            .put("review_count", self.review_count(&e.id))
            .put("die_id", self.die_ids.get(&e.id).map(String::as_str))
            .put("px_w_nm", e.decision.scale.px_w_nm)
            .put("px_h_nm", e.decision.scale.px_h_nm)
            .put("correction", e.correction_json())
            .put("scale_manual", e.overrides.pixel_size_nm.is_some())
            .put("ref", e.id.as_str())
            .put("file_name", e.path.file.as_str())
            .put("path", e.path.display())
            .put("condition", e.condition.as_deref())
            .put(
                "condition_name",
                self.condition_name_of(e.condition.as_deref()),
            )
            .put("case", case_code(e.case()))
            .put("analysis", e.analysis_kind.code())
            .put("width", e.gray.w)
            .put("height", e.gray.h)
            .put("included", e.included())
            .put("excluded", self.excluded_json(e))
            .put("shape", e.shape_json())
            .put("flags", self.flags_json(e))
            .put("needs_check", e.unresolved_count() > 0)
            .put("analysis_state", self.analysis_state_json(e))
            .build()
    }

    fn base_view(&self) -> Obj {
        Obj::new()
            .put("stage", self.stage.code())
            .put("stage_label", self.stage.label())
            .put("steps", steps_json(self.stage))
            .put("program_version", self.program_version.as_str())
            .put("fib_angle_deg", self.rules.fib_angle_deg)
            .put("memory_notice", MEMORY_NOTICE)
            .put("image_count", self.images.len())
            .put("progress", self.progress_json())
            .put("report_title", self.report_title())
            .put("review_count", self.reviews.len())
            .put("result_version", self.result_version)
    }

    fn next_json(action: &str, label: &str, can: bool, reasons: Vec<String>) -> Value {
        Obj::new()
            .put("action", action)
            .put("label", label)
            .put("can", can)
            .put("reasons", reasons)
            .build()
    }

    pub(crate) fn sensitivity_json(&self) -> Value {
        let mut cases = Obj::new();
        let mut methods = Obj::new();
        let mut contrasts = Obj::new();
        let mut checkpoints = Obj::new();
        let mut profiles = Obj::new();
        for case in [Case::Case1, Case::Case2] {
            if self.images.values().any(|e| e.analyzable() && e.case() == Some(case)) {
                let settings = self.settings(case);
                cases.set(case.id(), settings.edge_sensitivity);
                methods.set(case.id(), settings.edge_method.id());
                contrasts.set(case.id(), self.contrast_profile(case).id());
                if let Some(model) = self.checkpoints.get(&case) {
                    checkpoints.set(case.id(), &model.name);
                }
                profiles.set(case.id(), self.weak_profile.contains(&case));
            }
        }
        Obj::new()
            .put("default", pg_pipeline::Settings::default().edge_sensitivity)
            .put("cases", cases.build())
            .put("methods", methods.build())
            .put("checkpoint_files", Value::Arr(self.checkpoint_choices.iter().map(Value::from).collect()))
            .put("checkpoints", checkpoints.build())
            .put("weak_profiles", profiles.build())
            .put("contrasts", contrasts.build())
            .put("contrast_choices", Value::Arr(crate::ContrastProfile::ALL.iter().map(|p|
                Obj::new().put("value", p.id()).put("label", p.label()).build()
            ).collect()))
            .put("choices", Value::Arr(pg_pipeline::EdgeMethod::ALL.iter().map(|m|
                Obj::new().put("value", m.id()).put("label", m.label()).build()
            ).collect()))
            .build()
    }

    /// 지금 단계의 세션 보기.
    pub fn view(&self) -> Value {
        let mut v = self.base_view();
        match self.stage {
            Stage::Collect => {
                let images: Vec<Value> = self
                    .sorted_images()
                    .iter()
                    .map(|e| self.collect_image_json(e))
                    .collect();
                let needs_pixel = self
                    .images
                    .values()
                    .filter(|e| e.included() && e.needs_pixel())
                    .count();
                let given: std::collections::BTreeSet<String> = self
                    .images
                    .values()
                    .filter(|e| !e.pixel_own)
                    .filter_map(|e| e.overrides.pixel_size_nm.map(|p| format!("{p}")))
                    .collect();
                let bulk = self
                    .images
                    .values()
                    .filter(|e| e.asks_pixel() && !e.pixel_own)
                    .count();
                let blockers = self.collect_blockers();
                let inputs = Value::Arr(images);
                let key = format!("{}|{}", self.rules.fib_angle_deg, inputs.to_json());
                v.set("input_key", pg_input::sha256_hex(key.as_bytes()));
                v.set("images", inputs);
                v.set("conditions", self.conditions_json());
                v.set(
                    "pixel",
                    Obj::new()
                        .put("needed", needs_pixel)
                        .put("bulk", bulk)
                        .put(
                            "value",
                            match given.len() {
                                1 => given.into_iter().next().and_then(|s| s.parse::<f64>().ok()),
                                _ => None,
                            },
                        )
                        .build(),
                );
                let mut warnings = self.duplicate_warnings();
                let changes = self.roi_params.changes();
                if !changes.is_empty() {
                    warnings.push(format!("ROI 설정을 바꿔 씁니다: {}", changes.join(", ")));
                }
                v.set("warnings", warnings);
                v.set("example_loaded", self.example_loaded);
                v.set(
                    "limits",
                    Obj::new()
                        .put("max_images", self.limits.max_images)
                        .put("max_file_bytes", self.limits.max_file_bytes)
                        .build(),
                );
                v.set(
                    "next",
                    Session::next_json("start_roi", "다음", blockers.is_empty(), blockers),
                );
            }
            Stage::Roi | Stage::Results => {
                v.set("edge_sensitivity", self.sensitivity_json());
                // 확인이 필요한 이미지를 맨 앞에, 뺀 이미지를 맨 뒤에.
                let mut list = self.sorted_images();
                list.sort_by_key(|e| {
                    if !e.included() {
                        2
                    } else if e.unresolved_count() > 0 {
                        0
                    } else {
                        1
                    }
                });
                let images: Vec<Value> = list.iter().map(|e| self.roi_image_json(e)).collect();
                let total = self.images.len();
                let excluded = self.images.values().filter(|e| !e.included()).count();
                let analyzable: Vec<&ImageEntry> =
                    self.images.values().filter(|e| e.analyzable()).collect();
                let all_done = !analyzable.is_empty()
                    && analyzable
                        .iter()
                        .all(|e| self.current_analysis(e).is_some() || self.job_spec(e).is_err());
                v.set("images", Value::Arr(images));
                v.set(
                    "summary",
                    Obj::new()
                        .put("total", total)
                        .put("to_check", self.unresolved_images())
                        .put("excluded", excluded)
                        .put("analyzable", analyzable.len())
                        .build(),
                );
                v.set("conditions", self.conditions_json());
                if self.stage == Stage::Roi {
                    v.set("references", self.reference_options());
                    v.set("roi_key", self.roi_key());
                    let b = self.analysis_blockers();
                    let (action, label) = if all_done && self.is_idle() {
                        ("results", "결과 보기")
                    } else {
                        ("start_analysis", "분석 시작")
                    };
                    v.set("next", Session::next_json(action, label, b.is_empty(), b));
                } else {
                    let ready = self.is_idle();
                    let mut reasons = Vec::new();
                    if !ready {
                        reasons.push("분석이 끝나면 보고서를 열 수 있습니다.".to_owned());
                    } else if !self.has_successful_results() {
                        reasons.push("측정에 성공한 사진이 없습니다. 실패 원인을 확인하세요.".to_owned());
                    }
                    v.set("results_ready", ready);
                    v.set("next", Session::next_json("report", "보고서", reasons.is_empty(), reasons));
                }
            }
        }
        v.build()
    }

    /// 결과 보기(3 결과 단계에서만).
    pub fn results(&self) -> SessionResult<Value> {
        crate::results::results_view(self)
    }

    /// 보고서 자료(3 결과 단계, 분석이 끝난 뒤). 그림은 긴 변 `max_side`로 줄여 넣는다. 기록 시각은 UTC로 쓴다.
    pub fn report_input(&self, max_side: usize) -> SessionResult<Value> {
        crate::report::report_input(self, max_side, None)
    }

    /// 보고서 자료. 기록 시각을 지역 시각으로 쓴다: `tz_offset_min`은 UTC보다 앞선 분
    /// (한국 540, -720~840). `None`이거나 범위 밖이면 UTC로 쓴다.
    pub fn report_input_tz(
        &self,
        max_side: usize,
        tz_offset_min: Option<i32>,
    ) -> SessionResult<Value> {
        crate::report::report_input(self, max_side, tz_offset_min)
    }

    /// 이미지 그림.
    pub fn picture(
        &self,
        r: &str,
        kind: PictureKind,
        max_side: usize,
        format: Format,
    ) -> SessionResult<Picture> {
        let id = self.resolve_ref(r)?;
        let e = self.entry(&id)?;
        match kind {
            PictureKind::Base => gray_picture(&e.gray, max_side, format),
            PictureKind::Thumb => gray_picture(&e.gray, max_side.min(256), format),
            PictureKind::Process(kind) => {
                let p = self.current_analysis(e)
                    .and_then(|a| e.cache.as_ref()?.previews_for(a))
                    .ok_or_else(|| SessionError::not_ready("현재 분석의 단계 그림이 없습니다."))?;
                preview_picture(p, kind, max_side)
            }
            PictureKind::Boundaries => match self.current_analysis(e) {
                Some(a) => overlay_picture(&a.boundary_mask(), max_side),
                None => Err(SessionError::not_ready(
                    "경계가 아직 없습니다. 분석이 끝난 뒤 다시 열어 주세요.",
                )),
            },
            PictureKind::Voids => match e.current_voids() {
                Some(v) => void_picture(&v.grades, max_side),
                None => Err(SessionError::not_ready(
                    "void 표시가 아직 없습니다. void를 찾은 뒤 다시 열어 주세요.",
                )),
            },
        }
    }
}

fn running_is_void(s: &Session) -> bool {
    match &s.running {
        Some(r) => s
            .images
            .get(&r.image_id)
            .is_some_and(|e| e.void_key().as_deref() == Some(r.key.as_str())),
        None => s.stage != Stage::Results,
    }
}
