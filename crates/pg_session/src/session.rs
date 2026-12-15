//! 세션의 상태와 사용자 동작(동작 하나 = 메서드 하나).

use std::collections::{BTreeMap, BTreeSet};
use std::sync::atomic::AtomicBool;
use std::sync::{Arc, Mutex};

use pg_img::geom::{LineY, Polygon, Pt};
use pg_input::{
    Case, DeviceAnswer, LoadOptions, LoadedImage, NeededInput, Overrides, Rules, decide,
};
use pg_pad::{CuRoiParams, PadKind, PadParams, check_outline, detect_pad};
use pg_pipeline::MIN_REGION_PX;

use crate::clock::{Clock, Timestamp};
use crate::error::{SessionError, SessionResult};
use crate::folders::{CleanPath, clean_path, condition_for, condition_levels};
use crate::image::{AnalysisSlot, EditRecord, ImageEntry};
use crate::model::{
    Analysis, Condition, ContrastProfile, DEFAULT_CONDITION, Exclusion, ExclusionReason, FlagCode,
    MAX_CONDITION_CHARS, MAX_CONDITIONS, SessionLimits, Setup, Stage,
};

/// 세션을 만들 때 주는 것.
pub struct SessionConfig {
    /// 시계(기록용 시각). 시험에서는 고정 시계를 준다.
    pub clock: Arc<dyn Clock>,
    /// 프로그램 버전(보고서 부록에 적는다).
    pub program_version: String,
    /// 분석 스레드 수(0이면 이 PC의 논리 코어 수). 몇을 주든 결과는 같다.
    pub threads: usize,
    /// 이미지 수·메모리 상한.
    pub limits: SessionLimits,
    /// pad 찾기 설정(분석 2의 접합선 찾기에 쓴다).
    pub pad_params: PadParams,
    /// Cu 자동 ROI 설정.
    pub roi_params: CuRoiParams,
}

impl SessionConfig {
    /// 기본 설정: 시스템 시계, 스레드 자동.
    pub fn new(program_version: impl Into<String>) -> SessionConfig {
        SessionConfig {
            clock: Arc::new(crate::clock::SystemClock),
            program_version: program_version.into(),
            threads: 0,
            limits: SessionLimits::default(),
            pad_params: PadParams::default(),
            roi_params: CuRoiParams::default(),
        }
    }
}

/// 돌고 있는 작업.
pub(crate) struct Running {
    pub(crate) image_id: String,
    pub(crate) key: String,
    pub(crate) cancel: Arc<AtomicBool>,
    pub(crate) stage: Arc<Mutex<&'static str>>,
}

/// 진행 상황 수.
#[derive(Debug, Clone, Copy, Default)]
pub(crate) struct Progress {
    pub(crate) done: usize,
    pub(crate) failed: usize,
}

#[derive(Clone)]
pub struct BoundaryCheckpoint<D = Arc<pg_pipeline::pipeline::DsDetector>> {
    pub name: String,
    pub sha256: String,
    pub detector: D,
}

#[derive(Clone)]
pub enum CheckpointDetector {
    Edges(Arc<pg_pipeline::pipeline::DsDetector>),
    Pair(Arc<pg_pipeline::pipeline::PairSegmenter>),
}

/// 세션.
pub struct Session {
    pub(crate) clock: Arc<dyn Clock>,
    pub(crate) program_version: String,
    pub(crate) threads: usize,
    pub(crate) limits: SessionLimits,
    pub(crate) pad_params: PadParams,
    pub(crate) roi_params: CuRoiParams,

    pub(crate) edge_sensitivity: BTreeMap<Case, u8>,
    pub(crate) edge_methods: BTreeMap<Case, pg_pipeline::EdgeMethod>,
    pub(crate) ds_detector: Option<Arc<pg_pipeline::pipeline::DsDetector>>,
    pub(crate) checkpoints: BTreeMap<Case, BoundaryCheckpoint<CheckpointDetector>>,
    pub(crate) checkpoint_choices: Vec<String>,
    pub(crate) weak_profile: BTreeSet<Case>,
    contrast_profiles: BTreeMap<Case, ContrastProfile>,
    pub(crate) stage: Stage,
    pub(crate) images: BTreeMap<String, ImageEntry>,
    pub(crate) conditions: Vec<Condition>,
    pub(crate) rules: Rules,
    pub(crate) report_title: String,
    pub(crate) result_version: u32,
    pub(crate) references: BTreeMap<String, String>,
    pub(crate) history: crate::plan::History,
    pub(crate) reviews: BTreeMap<(String, pg_compare::Position), crate::review::Review>,
    pub(crate) die_ids: BTreeMap<String, String>,
    manual_conditions: BTreeMap<String, String>,
    pub(crate) progress: Progress,
    pub(crate) running: Option<Running>,
    pub(crate) example_loaded: bool,
}

/// 올리기 준비 결과(무거운 읽기·ROI 찾기를 세션 잠금 밖에서 끝낸 것).
pub struct PreparedUpload {
    pub(crate) path: CleanPath,
    pub(crate) loaded: LoadedImage,
    pub(crate) detection: pg_pad::PadDetection,
    pub(crate) cu_roi: pg_pad::CuRoiDetection,
    pub(crate) roi_changes: Vec<String>,
    pub(crate) roi_bond: pg_pad::RoiBondDetection,
    pub(crate) file_size: u64,
}

/// ROI 설정 찾기의 정답 하나: 사용자가 손으로 맞춘 ROI.
pub struct RoiTruth {
    /// 이미지 id.
    pub id: String,
    /// 파일 이름.
    pub name: String,
    /// 분석용 영상.
    pub gray: Arc<pg_img::Gray8>,
    /// 손으로 맞춘 ROI.
    pub roi: Polygon,
    /// 가로 화소 크기(nm/px).
    pub px_nm: Option<f64>,
}

/// 이미지 하나를 새 설정으로 다시 찾은 결과.
pub struct RoiRedetect {
    id: String,
    cu_roi: pg_pad::CuRoiDetection,
    roi_bond: pg_pad::RoiBondDetection,
}

fn hex12(text: &str) -> String {
    pg_input::sha256_hex(text.as_bytes())
        .chars()
        .take(12)
        .collect()
}

fn condition_name(raw: &str) -> SessionResult<String> {
    let name: String = raw.trim().chars().filter(|c| !c.is_control()).collect();
    if name.is_empty() {
        return Err(SessionError::bad_request(
            "조건 이름이 비어 있습니다. 이름을 넣어 주세요.",
        ));
    }
    if name.chars().count() > MAX_CONDITION_CHARS {
        return Err(SessionError::bad_request(format!(
            "조건 이름이 너무 깁니다({MAX_CONDITION_CHARS}자까지)."
        )));
    }
    Ok(name)
}

impl Session {
    /// 새 세션.
    pub fn new(cfg: SessionConfig) -> Session {
        Session {
            clock: cfg.clock,
            program_version: cfg.program_version,
            threads: cfg.threads,
            limits: cfg.limits,
            pad_params: cfg.pad_params,
            roi_params: cfg.roi_params,
            edge_sensitivity: BTreeMap::new(),
            edge_methods: BTreeMap::new(),
            ds_detector: None,
            checkpoints: BTreeMap::new(),
            checkpoint_choices: Vec::new(),
            weak_profile: BTreeSet::new(),
            contrast_profiles: BTreeMap::new(),
            stage: Stage::Collect,
            images: BTreeMap::new(),
            conditions: Vec::new(),
            rules: Rules::default(),
            report_title: String::new(),
            result_version: 0,
            references: BTreeMap::new(),
            history: crate::plan::History::default(),
            reviews: BTreeMap::new(),
            die_ids: BTreeMap::new(),
            manual_conditions: BTreeMap::new(),
            progress: Progress::default(),
            running: None,
            example_loaded: false,
        }
    }

    /// 앱의 새 분석에만 초기 모델을 지정한다. 사용자가 정한 CASE별 선택은 유지한다.
    pub fn set_initial_pair_model(
        &mut self,
        name: &str,
        sha256: &str,
        detector: Arc<pg_pipeline::pipeline::PairSegmenter>,
    ) {
        for case in [Case::Case1, Case::Case2] {
            if self.edge_methods.contains_key(&case) {
                continue;
            }
            self.edge_methods.insert(case, pg_pipeline::EdgeMethod::R3DsPair);
            self.checkpoints.insert(case, BoundaryCheckpoint {
                name: name.to_owned(),
                sha256: sha256.to_owned(),
                detector: CheckpointDetector::Pair(Arc::clone(&detector)),
            });
        }
    }

    pub fn set_checkpoint_choices(&mut self, names: Vec<String>) {
        self.checkpoint_choices = names;
    }

    pub fn set_ds_detector(&mut self, detector: Arc<pg_pipeline::pipeline::DsDetector>) {
        self.ds_detector = Some(detector);
    }

    /// 지금 단계.
    pub fn stage(&self) -> Stage {
        self.stage
    }

    /// 이미지 수.
    pub fn image_count(&self) -> usize {
        self.images.len()
    }

    /// 프로그램 버전.
    pub fn program_version(&self) -> &str {
        &self.program_version
    }

    /// 이미지 수·메모리 상한(올리기 준비를 잠금 밖에서 할 때 쓴다).
    pub fn limits(&self) -> SessionLimits {
        self.limits
    }

    /// pad 찾기 설정(올리기 준비를 잠금 밖에서 할 때 쓴다).
    pub fn pad_params(&self) -> PadParams {
        self.pad_params.clone()
    }

    /// Cu 자동 ROI 설정(올리기 준비를 잠금 밖에서 할 때 쓴다).
    pub fn roi_params(&self) -> CuRoiParams {
        self.roi_params.clone()
    }

    /// Cu 자동 ROI 설정을 바꾼다. 한 세션의 이미지는 모두 같은 설정으로 찾아야 하므로 이미지가 하나도 없을 때만
    /// 바뀐다(있으면 그대로 두고 `false`).
    pub fn set_roi_params(&mut self, params: CuRoiParams) -> bool {
        if !self.images.is_empty() {
            return false;
        }
        self.roi_params = params;
        true
    }

    /// ROI 설정 찾기의 정답: 분석에 들어가는 이미지 가운데 사용자가 ROI를 손으로 맞춘 것(경로 순).
    pub fn roi_truths(&self) -> Vec<RoiTruth> {
        self.sorted_images()
            .into_iter()
            .filter(|e| e.included())
            .filter_map(|e| {
                let roi = e.user_roi.clone()?;
                Some(RoiTruth {
                    id: e.id.clone(),
                    name: e.path.file.clone(),
                    gray: e.gray.clone(),
                    roi,
                    px_nm: e.px().map(|p| p.0),
                })
            })
            .collect()
    }

    /// 다시 찾을 영상들(id와 영상).
    pub fn roi_images(&self) -> SessionResult<Vec<(String, Arc<pg_img::Gray8>)>> {
        self.require_stage(&[Stage::Roi], "ROI 설정 적용")?;
        Ok(self
            .images
            .values()
            .map(|e| (e.id.clone(), e.gray.clone()))
            .collect())
    }

    /// 새 설정으로 자동 ROI와 그 안의 접합선을 다시 찾는다(세션 잠금 밖에서 부른다. 결과는 이미지 차례대로).
    pub fn redetect_rois(
        images: &[(String, Arc<pg_img::Gray8>)],
        params: &CuRoiParams,
        threads: usize,
    ) -> Vec<RoiRedetect> {
        let threads = if threads > 0 {
            threads
        } else {
            std::thread::available_parallelism().map_or(1, |n| n.get())
        };
        let next = std::sync::atomic::AtomicUsize::new(0);
        let mut out: Vec<RoiRedetect> = std::thread::scope(|sc| {
            let handles: Vec<_> = (0..threads.clamp(1, images.len().max(1)))
                .map(|_| {
                    sc.spawn(|| {
                        let mut got = Vec::new();
                        loop {
                            let i = next.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                            let Some((id, gray)) = images.get(i) else {
                                return got;
                            };
                            let cu_roi = crate::image::detect_cu_roi_checked(gray, params);
                            let roi_bond =
                                crate::image::detect_roi_bond_checked(gray, &cu_roi.outline);
                            got.push(RoiRedetect {
                                id: id.clone(),
                                cu_roi,
                                roi_bond,
                            });
                        }
                    })
                })
                .collect();
            handles
                .into_iter()
                .filter_map(|h| h.join().ok())
                .flatten()
                .collect()
        });
        out.sort_by(|a, b| a.id.cmp(&b.id));
        out
    }

    /// 다시 찾은 결과를 지금 이미지들에 적용할 수 있는지(단계와 이미지가 그대로인지). 아무것도 바꾸지 않는다.
    pub fn check_roi_redetect(&self, found: &[RoiRedetect]) -> SessionResult<()> {
        self.require_stage(&[Stage::Roi], "ROI 설정 적용")?;
        let ids: BTreeSet<&str> = found.iter().map(|f| f.id.as_str()).collect();
        if self.images.len() != found.len()
            || !self.images.keys().all(|id| ids.contains(id.as_str()))
        {
            return Err(SessionError::internal(
                "ROI를 다시 찾는 동안 이미지가 바뀌었거나 찾지 못한 이미지가 있어 적용하지 않았습니다. 다시 해 주세요.",
            ));
        }
        Ok(())
    }

    /// 찾은 설정을 이 세션에 적용한다(2 ROI 확인 단계만). 모든 이미지의 자동 ROI가 같은 설정의 것이 되고, 손으로 맞춘
    /// ROI는 그대로 남는다. 다시 찾지 못한 이미지가 하나라도 있으면 아무것도 바꾸지 않는다.
    /// 돌려주는 값: 쓰는 ROI가 바뀐 이미지 수.
    pub fn apply_roi_params(
        &mut self,
        params: CuRoiParams,
        found: Vec<RoiRedetect>,
    ) -> SessionResult<usize> {
        self.check_roi_redetect(&found)?;
        let changes = params.changes();
        let at = self.now();
        let mut n = 0usize;
        for f in found {
            let Some(e) = self.images.get_mut(&f.id) else {
                continue;
            };
            let moved = e.cu_roi.outline != f.cu_roi.outline;
            if e.user_roi.is_none() {
                if moved {
                    n += 1;
                    // 변 번호는 옛 윤곽의 것이라 더는 맞지 않는다.
                    e.cut_edges = Vec::new();
                }
                let auto_out = e
                    .exclusion
                    .as_ref()
                    .is_some_and(|x| x.reason == ExclusionReason::MultipleStructures);
                if auto_out && f.cu_roi.structure_count < 2 {
                    e.exclusion = None;
                } else if e.exclusion.is_none()
                    && f.cu_roi.structure_count >= 2
                    && e.cu_roi.structure_count < 2
                {
                    e.exclusion = Some(Exclusion {
                        reason: ExclusionReason::MultipleStructures,
                        at,
                    });
                }
            }
            e.cu_roi = f.cu_roi;
            e.roi_bond_auto = f.roi_bond;
            e.roi_changes = changes.clone();
        }
        self.roi_params = params;
        self.cancel_stale();
        self.recompute_flags();
        Ok(n)
    }

    /// 분석 스레드 수 설정(0이면 자동).
    pub fn threads(&self) -> usize {
        self.threads
    }

    pub(crate) fn now(&self) -> Timestamp {
        self.clock.now()
    }

    // ------------------------------------------------------------------
    // 이미지 가리키기
    // ------------------------------------------------------------------

    /// 화면이 준 `ref`(이미지 id)를 확인한다.
    pub fn resolve_ref(&self, r: &str) -> SessionResult<String> {
        let r = r.trim();
        if self.images.contains_key(r) {
            Ok(r.to_string())
        } else {
            Err(SessionError::not_found(
                "그 이미지를 찾을 수 없습니다. 화면을 새로 고친 뒤 다시 골라 주세요.",
            ))
        }
    }

    pub(crate) fn entry(&self, id: &str) -> SessionResult<&ImageEntry> {
        self.images
            .get(id)
            .ok_or_else(|| SessionError::not_found("그 이미지를 찾을 수 없습니다."))
    }

    pub(crate) fn entry_mut(&mut self, id: &str) -> SessionResult<&mut ImageEntry> {
        self.images
            .get_mut(id)
            .ok_or_else(|| SessionError::not_found("그 이미지를 찾을 수 없습니다."))
    }

    fn require_stage(&self, allowed: &[Stage], what: &str) -> SessionResult<()> {
        if allowed.contains(&self.stage) {
            return Ok(());
        }
        let names: Vec<&str> = allowed.iter().map(|s| s.label()).collect();
        Err(SessionError::wrong_stage(format!(
            "{what}은(는) '{}' 단계에서 할 수 있습니다(지금은 '{}').",
            names.join("' 또는 '"),
            self.stage.label()
        )))
    }

    // ------------------------------------------------------------------
    // 1 입력
    // ------------------------------------------------------------------

    /// 올린 파일을 읽고 ROI와 접합선을 찾는다(무거운 일. 세션 잠금 밖에서 부른다).
    ///
    /// `rel_path`는 폴더로 올렸을 때의 상대 경로(파일 이름 포함, 예: `조건A/하위/a.tif`). 없으면 빈 글자.
    pub fn prepare_upload(
        bytes: &[u8],
        file_name: &str,
        rel_path: &str,
        limits: &SessionLimits,
        pad_params: &PadParams,
    ) -> SessionResult<PreparedUpload> {
        let roi = CuRoiParams::default();
        Session::prepare_upload_with(bytes, file_name, rel_path, limits, (pad_params, &roi))
    }

    /// [`Session::prepare_upload`]와 같되 Cu 자동 ROI 설정을 함께 준다.
    pub fn prepare_upload_with(
        bytes: &[u8],
        file_name: &str,
        rel_path: &str,
        limits: &SessionLimits,
        (pad_params, roi_params): (&PadParams, &CuRoiParams),
    ) -> SessionResult<PreparedUpload> {
        let path = clean_path(file_name, rel_path).map_err(SessionError::bad_request)?;
        let opts = LoadOptions {
            max_file_bytes: limits.max_file_bytes,
            max_pixels: limits.max_image_pixels,
            ..LoadOptions::default()
        };
        let mut loaded = pg_input::load(bytes, &path.display(), &opts).map_err(|e| {
            let msg = format!("{}: {}", path.file, e.message());
            if e.is_too_large() {
                SessionError::too_large(msg)
            } else {
                SessionError::unreadable(msg)
            }
        })?;
        if loaded.image.w < 16 || loaded.image.h < 16 {
            return Err(SessionError::unreadable(format!(
                "{}: 영상이 너무 작습니다({}x{}). 가로·세로가 16화소 이상인 원본 영상을 올려 주세요.",
                path.file, loaded.image.w, loaded.image.h
            )));
        }
        // 접합선은 분석 2(접합 pad 단면)에서만 쓴다. 접합 쌍으로 보고 찾아 둔다.
        let detection = detect_pad(&loaded.image, pad_params, Some(PadKind::Bonded));
        let cu_roi = crate::image::detect_cu_roi_checked(&loaded.image, roi_params);
        // 분석 2를 나중에 고를 수 있으니 자동 ROI 안의 접합선도 늘 찾아 둔다.
        let roi_bond = crate::image::detect_roi_bond_checked(&loaded.image, &cu_roi.outline);
        // 화소를 두 번 들고 있지 않도록 데이터 바 띠 영상은 버린다.
        loaded.databar_image = None;
        Ok(PreparedUpload {
            path,
            file_size: bytes.len() as u64,
            loaded,
            detection,
            cu_roi,
            roi_changes: roi_params.changes(),
            roi_bond,
        })
    }

    /// 이미지를 하나 더 받을 자리가 있는지(이미지 수 한도와, 새 이미지 화소 `px`를 더한 화소 합 한도).
    pub fn check_room(&self, px: u64) -> SessionResult<()> {
        if self.images.len() >= self.limits.max_images {
            return Err(SessionError::too_large(format!(
                "이미지는 한 번에 {}장까지 올릴 수 있습니다. 남은 파일은 올리지 않았습니다.",
                self.limits.max_images
            )));
        }
        let total: u64 = self
            .images
            .values()
            .map(|e| (e.gray.w as u64).saturating_mul(e.gray.h as u64))
            .sum();
        if total.saturating_add(px) > self.limits.max_total_pixels {
            return Err(SessionError::too_large(format!(
                "올린 이미지의 화소 수 합이 한도({}백만 화소)를 넘습니다. 이미지 수를 줄여 다시 올려 주세요.",
                self.limits.max_total_pixels / 1_000_000
            )));
        }
        Ok(())
    }

    /// 무거운 읽기 전에 한도에 걸릴 파일을 거른다(1 입력 단계만).
    pub fn precheck_upload(&self, bytes: &[u8]) -> SessionResult<()> {
        self.require_stage(&[Stage::Collect], "이미지 올리기")?;
        self.check_room(0)?;
        if let Some(px) = Session::header_pixels_lower_bound(bytes, &self.limits) {
            self.check_room(px)?;
        }
        Ok(())
    }

    /// 파일 머리(TIFF·PNG·JPEG)의 가로·세로로 본, 분석 영상 화소 수의 하한(가로 × 높이의 절반).
    /// 머리를 읽지 못하면 `None`(무거운 읽기에서 자세한 사유를 낸다).
    pub fn header_pixels_lower_bound(bytes: &[u8], limits: &SessionLimits) -> Option<u64> {
        let opts = LoadOptions {
            max_file_bytes: limits.max_file_bytes,
            max_pixels: limits.max_image_pixels,
            ..LoadOptions::default()
        };
        let meta = pg_input::read_meta(bytes, &opts).ok()?;
        Some((meta.width as u64).saturating_mul(meta.height as u64 / 2))
    }

    /// 준비한 파일을 세션에 넣는다(1 입력 단계만). 돌려주는 값: 새 이미지 id.
    ///
    /// 자동 ROI가 구조물을 둘 이상 찾은 이미지는 '구조물이 여러 개라 제외'로 넣는다.
    pub fn add_prepared(&mut self, p: PreparedUpload) -> SessionResult<String> {
        self.require_stage(&[Stage::Collect], "이미지 올리기")?;
        let px = (p.loaded.image.w as u64).saturating_mul(p.loaded.image.h as u64);
        self.check_room(px)?;
        let display = p.path.display();
        // 같은 폴더 경로에 같은 내용이면 같은 파일을 다시 올린 것이다. 한 번만 받는다.
        if self
            .images
            .values()
            .any(|e| e.fingerprint == p.loaded.fingerprint && e.path.display() == display)
        {
            return Err(SessionError::already_uploaded(format!(
                "이미 올린 파일입니다('{display}'). 한 번만 넣었습니다."
            )));
        }
        let base = format!(
            "i{}",
            hex12(&format!("{}\n{}", p.loaded.fingerprint, display))
        );
        let mut id = base.clone();
        let mut k = 2u32;
        while self.images.contains_key(&id) {
            id = format!("{base}-{k}");
            k += 1;
        }
        let mut loaded = p.loaded;
        let gray = std::mem::replace(
            &mut loaded.image,
            pg_img::Gray8 {
                w: 0,
                h: 0,
                data: Vec::new(),
            },
        );
        let overrides = Overrides::default();
        let decision = decide(&loaded.meta, &overrides, &self.rules);
        let now = self.now();
        let exclusion = (p.cu_roi.structure_count >= 2).then_some(Exclusion {
            reason: ExclusionReason::MultipleStructures,
            at: now,
        });
        let entry = ImageEntry {
            id: id.clone(),
            path: p.path,
            fingerprint: loaded.fingerprint.clone(),
            file_size: p.file_size,
            loaded,
            gray: Arc::new(gray),
            overrides,
            decision,
            condition: None,
            uploaded_at: now,
            detection: p.detection,
            user_bond: None,
            cu_roi: p.cu_roi,
            roi_changes: p.roi_changes,
            user_roi: None,
            cut_edges: Vec::new(),
            pixel_own: false,
            roi_bond_auto: p.roi_bond,
            roi_bond_user: None,
            analysis_kind: Analysis::Grain,
            accepted: BTreeMap::new(),
            flags: Vec::new(),
            exclusion,
            voids: None,
            cache: Some(pg_pipeline::StageCache::for_results_view()),
            analysis: AnalysisSlot::None,
            edits: Vec::new(),
        };
        self.images.insert(id.clone(), entry);
        self.apply_folder_rule();
        self.apply_setups();
        Ok(id)
    }

    /// 파일 하나를 읽어 넣는다(준비와 넣기를 한 번에. 시험과 예시 자료용).
    pub fn upload(
        &mut self,
        bytes: &[u8],
        file_name: &str,
        rel_path: &str,
    ) -> SessionResult<String> {
        self.require_stage(&[Stage::Collect], "이미지 올리기")?;
        let p = Session::prepare_upload_with(
            bytes,
            file_name,
            rel_path,
            &self.limits,
            (&self.pad_params, &self.roi_params),
        )?;
        self.add_prepared(p)
    }

    /// 이미지를 지운다(1 입력 단계만).
    pub fn remove_image(&mut self, r: &str) -> SessionResult<()> {
        self.require_stage(&[Stage::Collect], "이미지 지우기")?;
        let id = self.resolve_ref(r)?;
        self.images.remove(&id);
        if self.images.is_empty() {
            self.rules.fib_angle_deg = pg_input::CASE2_VIEW_DEG;
            self.references.clear();
            self.history = crate::plan::History::default();
        }
        self.reviews.retain(|(r, _), _| *r != id);
        self.die_ids.remove(&id);
        self.manual_conditions.remove(&id);
        self.apply_folder_rule();
        self.apply_setups();
        Ok(())
    }

    /// 이미지를 모두 지운다(1 입력 단계만).
    pub fn clear_images(&mut self) -> SessionResult<()> {
        self.require_stage(&[Stage::Collect], "이미지 지우기")?;
        self.images.clear();
        self.rules.fib_angle_deg = pg_input::CASE2_VIEW_DEG;
        self.reviews.clear();
        self.references.clear();
        self.history = crate::plan::History::default();
        self.die_ids.clear();
        self.manual_conditions.clear();
        self.report_title.clear();
        self.conditions.clear();
        self.edge_sensitivity.clear();
        self.edge_methods.clear();
        self.contrast_profiles.clear();
        self.checkpoints.clear();
        self.weak_profile.clear();
        self.example_loaded = false;
        Ok(())
    }

    fn check_pixel_size(pixel_size_nm: Option<f64>) -> SessionResult<()> {
        if let Some(px) = pixel_size_nm
            && !(px.is_finite()
                && px >= pg_input::decide::PIXEL_NM_RANGE.0
                && px <= pg_input::decide::PIXEL_NM_RANGE.1)
        {
            return Err(SessionError::bad_request(
                "픽셀 크기는 0.001~1000000 nm/px 사이의 수로 넣어 주세요(예: 3.37).",
            ));
        }
        Ok(())
    }

    /// 장비 정보에 픽셀 크기가 없는 이미지에 같은 픽셀 크기(nm/px)를 넣는다. `None`이면 넣은 값을 지운다.
    /// 따로 넣은 이미지([`Session::set_image_pixel_size`])는 그대로 둔다. 돌려주는 값: 바꾼 이미지 수.
    pub fn set_pixel_size(&mut self, pixel_size_nm: Option<f64>) -> SessionResult<usize> {
        self.require_stage(&[Stage::Collect], "픽셀 크기 넣기")?;
        Session::check_pixel_size(pixel_size_nm)?;
        let rules = self.rules.clone();
        let mut n = 0usize;
        for e in self.images.values_mut() {
            let wanted = e.overrides.pixel_size_nm.is_some()
                || e.decision.needs.contains(&NeededInput::PixelSize);
            if !wanted || e.pixel_own {
                continue;
            }
            e.overrides.pixel_size_nm = pixel_size_nm;
            e.decision = decide(&e.loaded.meta, &e.overrides, &rules);
            n += 1;
        }
        self.apply_setups();
        Ok(n)
    }

    /// 장비 정보에 픽셀 크기가 없는 이미지 한 장에 픽셀 크기(nm/px)를 넣는다. `None`이면 넣은 값을 지운다.
    /// 장비 정보에 픽셀 크기가 있는 이미지는 받지 않는다(장비 정보를 그대로 쓴다).
    pub fn set_image_pixel_size(
        &mut self,
        r: &str,
        pixel_size_nm: Option<f64>,
    ) -> SessionResult<()> {
        self.require_stage(&[Stage::Collect], "픽셀 크기 넣기")?;
        Session::check_pixel_size(pixel_size_nm)?;
        let id = self.resolve_ref(r)?;
        let rules = self.rules.clone();
        let e = self.entry_mut(&id)?;
        if !e.asks_pixel() {
            return Err(SessionError::bad_request(
                "장비 정보에 픽셀 크기가 있거나 분석하지 않는 이미지라 픽셀 크기를 넣을 수 없습니다.",
            ));
        }
        e.overrides.pixel_size_nm = pixel_size_nm;
        e.pixel_own = pixel_size_nm.is_some();
        e.decision = decide(&e.loaded.meta, &e.overrides, &rules);
        self.apply_setups();
        Ok(())
    }

    /// '장비가 높이를 보정했는가'의 답을 넣는다(`None`이면 지운다). CASE 2 이미지 가운데 장비 정보에
    /// 읽을 수 있는 보정 기록이 없는 것에만 쓴다. `r`이 `None`이면 그런 이미지 모두에 같은 답을 넣는다.
    /// 돌려주는 값: 바꾼 이미지 수.
    pub fn set_device_answer(
        &mut self,
        r: Option<&str>,
        answer: Option<DeviceAnswer>,
    ) -> SessionResult<usize> {
        self.require_stage(&[Stage::Collect], "장비 보정 여부 고르기")?;
        let ids: Vec<String> = match r {
            Some(r) => {
                let id = self.resolve_ref(r)?;
                if !self.entry(&id)?.asks_device() {
                    return Err(SessionError::bad_request(
                        "이 이미지는 장비 보정 여부를 고르지 않습니다(장비 정보를 쓰거나 CASE 2로 고른 이미지가 아닙니다).",
                    ));
                }
                vec![id]
            }
            None => self
                .images
                .values()
                .filter(|e| e.asks_device())
                .map(|e| e.id.clone())
                .collect(),
        };
        let rules = self.rules.clone();
        for id in &ids {
            let e = self.entry_mut(id)?;
            e.overrides.device_corrected = answer;
            e.decision = decide(&e.loaded.meta, &e.overrides, &rules);
        }
        self.apply_setups();
        Ok(ids.len())
    }

    /// CASE 2 단면 관찰각을 지정한다. 공통값 변경은 이미 따로 지정한 사진을 보존한다.
    /// 사진에 null을 보내면 공통값을, 공통에 null을 보내면 기본값을 사용한다.
    pub fn set_fib_angle(
        &mut self,
        reference: Option<&str>,
        degrees: Option<f64>,
    ) -> SessionResult<usize> {
        self.require_stage(&[Stage::Collect], "FIB 관찰각 설정")?;
        if degrees.is_some_and(|d| pg_input::fib_vertical_factor(d).is_none()) {
            return Err(SessionError::bad_request(
                "FIB 관찰각은 0°보다 크고 90° 이하인 수로 입력하세요.",
            ));
        }
        let id = reference.map(|r| self.resolve_ref(r)).transpose()?;
        if let Some(id) = &id && self.entry(id)?.case() != Some(Case::Case2) {
            return Err(SessionError::bad_request("FIB 관찰각은 CASE 2 사진에만 지정할 수 있습니다."));
        }
        let mut rules = self.rules.clone();
        if id.is_none() {
            rules.fib_angle_deg = degrees.unwrap_or(pg_input::CASE2_VIEW_DEG);
        }
        // 모든 사진에 유효한 설정인지 먼저 확인해 일부만 바뀌는 일을 피한다.
        let mut changes = Vec::new();
        for (key, e) in &self.images {
            if e.case() != Some(Case::Case2) || id.as_ref().is_some_and(|v| v != key) {
                continue;
            }
            let mut overrides = e.overrides.clone();
            if id.is_some() {
                overrides.fib_angle_deg = degrees;
            } else if overrides.fib_angle_deg.is_some() {
                continue;
            }
            let next = decide(&e.loaded.meta, &overrides, &rules);
            if let (Some(w), Some(h)) = (next.scale.px_w_nm, next.scale.px_h_nm)
                && pg_measure::Scale::new(w, h).is_err()
            {
                return Err(SessionError::bad_request(
                    "보정된 화소 크기가 측정 범위를 벗어납니다. 관찰각과 축척을 확인하세요.",
                ));
            }
            if next.vertical != e.decision.vertical || overrides != e.overrides {
                changes.push((key.clone(), overrides, next));
            }
        }
        let count = changes.len();
        self.rules = rules;
        for (key, overrides, decision) in changes {
            let entry = self.entry_mut(&key)?;
            entry.overrides = overrides;
            entry.decision = decision;
        }
        self.cancel_stale();
        self.recompute_flags();
        Ok(count)
    }

    /// 조건의 시편(CASE)·분석을 고른다. `condition`이 `None`이면 모든 조건에 같게 정한다.
    ///
    /// - `case`: `Some(None)`이면 자동 판별 값으로 되돌린다.
    /// - `analysis`: CASE 2에서는 결정 size만 쓴다(골라도 결정 size로 분석한다).
    pub fn set_setup(
        &mut self,
        condition: Option<&str>,
        case: Option<Option<Case>>,
        analysis: Option<Analysis>,
    ) -> SessionResult<()> {
        self.require_stage(&[Stage::Collect], "시편·분석 고르기")?;
        if let Some(id) = condition {
            self.condition_index(id)?;
        }
        for c in &mut self.conditions {
            if condition.is_some_and(|id| id != c.id) {
                continue;
            }
            if let Some(cs) = case {
                c.setup.case = cs;
            }
            if let Some(a) = analysis {
                c.setup.analysis = Some(a);
            }
        }
        self.apply_setups();
        Ok(())
    }

    /// 장비 정보로 CASE를 알 수 없는 이미지에만 쓸 CASE를 고른다(`None`이면 고른 것을 지운다). 장비 정보로 알아낸
    /// 이미지의 CASE는 바꾸지 않는다. 조건의 CASE를 골랐으면([`Session::set_setup`]) 그것이 먼저다.
    pub fn set_missing_case(
        &mut self,
        condition: Option<&str>,
        case: Option<Case>,
    ) -> SessionResult<()> {
        self.require_stage(&[Stage::Collect], "시편·분석 고르기")?;
        if let Some(id) = condition {
            self.condition_index(id)?;
        }
        for c in &mut self.conditions {
            if condition.is_none_or(|id| id == c.id) {
                c.setup.missing_case = case;
            }
        }
        self.apply_setups();
        Ok(())
    }

    fn condition_index(&self, id: &str) -> SessionResult<usize> {
        self.conditions
            .iter()
            .position(|c| c.id == id)
            .ok_or_else(|| {
                SessionError::not_found("그 조건을 찾을 수 없습니다. 화면을 새로 고쳐 주세요.")
            })
    }

    /// 조건 이름을 바꾼다(1 입력 단계만).
    pub fn rename_condition(&mut self, id: &str, name: &str) -> SessionResult<()> {
        self.require_stage(&[Stage::Collect], "조건 이름 바꾸기")?;
        let name = condition_name(name)?;
        let i = self.condition_index(id)?;
        if self.conditions.iter().any(|c| c.name == name && c.id != id) {
            return Err(SessionError::bad_request(format!(
                "'{name}' 조건이 이미 있습니다. 다른 이름을 넣어 주세요."
            )));
        }
        self.conditions[i].name = name;
        Ok(())
    }

    /// 폴더 규칙으로 조건을 다시 정한다. 폴더 없이 올린 이미지는 '기본 조건'에 넣는다.
    /// 파일로 올린 영상도 원본 경로를 바꾸지 않고 조건과 독립 Die를 지정한다.
    pub fn assign_image(&mut self, r: &str, name: Option<&str>, die: Option<&str>) -> SessionResult<()> {
        self.require_stage(&[Stage::Collect], "조건·Die 지정")?;
        let id = self.resolve_ref(r)?;
        if let Some(raw) = die
            && (raw.trim().chars().count() > 80 || raw.chars().any(char::is_control))
        {
            return Err(SessionError::bad_request("Die ID는 줄바꿈 없이 80자까지 넣으세요."));
        }
        if let Some(raw) = name {
            if raw.trim().is_empty() {
                self.manual_conditions.remove(&id);
            } else {
                let name = condition_name(raw)?;
                let cid = if let Some(c) = self.conditions.iter().find(|c| c.name == name) {
                    c.id.clone()
                } else {
                    if self.conditions.len() >= MAX_CONDITIONS {
                        return Err(SessionError::bad_request("조건 수 한도에 도달했습니다."));
                    }
                    let cid = format!("m{}", hex12(&name));
                    if self.conditions.iter().any(|c| c.id == cid) {
                        return Err(SessionError::bad_request("다른 조건 이름을 사용하세요."));
                    }
                    let setup = self.entry(&id)?.condition.as_deref()
                        .and_then(|old| self.conditions.iter().find(|c| c.id == old))
                        .map(|c| c.setup).unwrap_or_default();
                    self.conditions.push(Condition { id: cid.clone(), name, setup });
                    cid
                };
                self.manual_conditions.insert(id.clone(), cid);
            }
            self.apply_folder_rule();
            self.apply_setups();
        }
        if let Some(raw) = die {
            if raw.trim().is_empty() { self.die_ids.remove(&id); }
            else { self.die_ids.insert(id, raw.trim().to_owned()); }
        }
        Ok(())
    }

    /// 완료된 분석이 한 장이라도 있는지 확인한다.
    pub fn has_successful_results(&self) -> bool {
        self.stage == Stage::Results && self.images.values().any(|e| e.analyzable() && self.current_analysis(e).is_some())
    }

    /// 다른 창에서 분석을 교체했을 때 이전 화면의 저장 요청을 거절한다.
    pub fn check_result_version(&self, expected: Option<&str>) -> SessionResult<()> {
        if let Some(tag) = expected
            && (self.stage != Stage::Results || !self.is_idle() || tag != self.result_version.to_string())
        {
            return Err(SessionError::not_ready("분석 결과가 바뀌었습니다. 결과를 다시 확인한 뒤 저장하세요."));
        }
        Ok(())
    }

    /// 조건 id는 폴더 이름에서 정하므로 이름을 바꿔도 같은 폴더의 이미지는 같은 조건에 남는다.
    pub(crate) fn apply_folder_rule(&mut self) {
        // 첫 폴더마다 깊이를 따로 정한다(나눠 올려도 앞의 조건이 바뀌지 않게).
        let levels = {
            let all: Vec<&[String]> = self
                .images
                .values()
                .map(|e| e.path.dirs.as_slice())
                .collect();
            condition_levels(&all)
        };
        let wanted: Vec<(String, String)> = self
            .images
            .values()
            .map(|e| {
                let level = e
                    .path
                    .dirs
                    .first()
                    .and_then(|f| levels.get(f))
                    .copied()
                    .unwrap_or(0);
                let name = condition_for(&e.path.dirs, level)
                    .unwrap_or_else(|| DEFAULT_CONDITION.to_string());
                (
                    e.id.clone(),
                    name.chars().take(MAX_CONDITION_CHARS).collect(),
                )
            })
            .collect();
        for (id, folder) in wanted {
            if let Some(cid) = self.manual_conditions.get(&id) {
                if let Some(e) = self.images.get_mut(&id) { e.condition = Some(cid.clone()); }
                continue;
            }
            let cond_id = format!("f{}", hex12(&folder));
            if !self.conditions.iter().any(|c| c.id == cond_id) {
                if self.conditions.len() >= MAX_CONDITIONS {
                    if let Some(e) = self.images.get_mut(&id) {
                        e.condition = None;
                    }
                    continue;
                }
                // 이름이 이미 쓰인 경우(사용자가 다른 조건 이름을 이 폴더 이름으로 바꿈) 뒤에 번호를 붙인다.
                let mut name = folder.clone();
                let mut k = 2;
                while self.conditions.iter().any(|c| c.name == name) {
                    name = format!("{folder} ({k})");
                    k += 1;
                }
                self.conditions.push(Condition {
                    id: cond_id.clone(),
                    name,
                    setup: Setup::default(),
                });
            }
            if let Some(e) = self.images.get_mut(&id) {
                e.condition = Some(cond_id);
            }
        }
        // 비게 된 조건은 지운다.
        let used: BTreeSet<String> = self
            .images
            .values()
            .filter_map(|e| e.condition.clone())
            .collect();
        self.conditions.retain(|c| used.contains(&c.id));
        // 올린 순서와 상관없게 이름순으로 둔다.
        self.conditions
            .sort_by(|a, b| a.name.cmp(&b.name).then(a.id.cmp(&b.id)));
    }

    /// 자동 판별한 CASE(사용자 선택을 빼고 장비 정보로만).
    pub(crate) fn auto_case(&self, e: &ImageEntry) -> Option<Case> {
        let plain = Overrides {
            case: None,
            ..e.overrides.clone()
        };
        decide(&e.loaded.meta, &plain, &self.rules).case.case
    }

    /// 조건의 선택을 이미지마다 옮긴다: CASE(자동 판별과 같으면 사용자 입력으로 두지 않는다)와 분석 종류.
    pub(crate) fn apply_setups(&mut self) {
        let setups: BTreeMap<String, Setup> = self
            .conditions
            .iter()
            .map(|c| (c.id.clone(), c.setup))
            .collect();
        let ids: Vec<String> = self.images.keys().cloned().collect();
        for id in ids {
            let Some(e) = self.images.get(&id) else {
                continue;
            };
            let setup = e
                .condition
                .as_ref()
                .and_then(|c| setups.get(c))
                .copied()
                .unwrap_or_default();
            let auto = self.auto_case(e);
            let want = match setup.case {
                Some(c) if Some(c) != auto => Some(c),
                None if auto.is_none() => setup.missing_case,
                _ => None,
            };
            let rules = self.rules.clone();
            let Some(e) = self.images.get_mut(&id) else {
                continue;
            };
            if e.overrides.case != want {
                e.overrides.case = want;
                e.decision = decide(&e.loaded.meta, &e.overrides, &rules);
            }
            e.analysis_kind = match e.case() {
                Some(Case::Case1) => setup.analysis.unwrap_or(Analysis::Joint),
                _ => Analysis::Grain,
            };
        }
        self.cancel_stale();
        self.recompute_flags();
    }

    /// 조건 id의 이름.
    pub(crate) fn condition_name_of(&self, id: Option<&str>) -> Option<String> {
        let id = id?;
        self.conditions
            .iter()
            .find(|c| c.id == id)
            .map(|c| c.name.clone())
    }

    // ------------------------------------------------------------------
    // 단계 이동
    // ------------------------------------------------------------------

    fn sample_blockers(&self) -> Vec<String> {
        let mut seen = BTreeSet::new();
        let mut dies = BTreeSet::new();
        let mut out = Vec::new();
        let mut duplicate = false;
        let mut same_die = false;
        for e in self.images.values().filter(|e| e.included()) {
            duplicate |= !seen.insert(e.fingerprint.as_str());
            if let Some(die) = self.die_ids.get(&e.id) {
                same_die |= !dies.insert(die.to_lowercase());
            }
        }
        if duplicate { out.push("내용이 같은 원본은 한 장만 남겨 주세요.".to_string()); }
        if same_die { out.push("같은 Die의 시야가 여러 장입니다. 비교할 대표 사진 한 장만 남겨 주세요.".to_string()); }
        out
    }

    /// 2 ROI 확인으로 가기 전에 채워야 할 것. 비어 있으면 갈 수 있다.
    pub fn roi_blockers(&self) -> Vec<String> {
        let mut out = Vec::new();
        if self.images.is_empty() {
            out.push("이미지를 한 장 이상 올려 주세요.".to_string());
            return out;
        }
        out.extend(self.sample_blockers());
        let included: Vec<&ImageEntry> = self.images.values().filter(|e| e.included()).collect();
        // 자동으로 뺀 이미지(구조물 여럿 등)만 있어도 2단계로 간다. 2단계에서 사유를 보고 [다시 넣기]를 할 수 있다.
        // 다시 넣을 수 없는 이미지(촬영 조건이 다름)만 있으면 갈 곳이 없다.
        let restorable = self
            .images
            .values()
            .any(|e| e.exclusion.is_some() && !e.device_excluded());
        if included.is_empty() && !restorable {
            out.push(
                "분석할 수 있는 이미지가 없습니다(모두 이온빔 영상이 아니라 빠졌습니다)."
                    .to_string(),
            );
        }
        let px = included.iter().filter(|e| e.needs_pixel()).count();
        if px > 0 {
            out.push(format!("픽셀 크기를 넣어 주세요({px}장)."));
        }
        let case = included.iter().filter(|e| e.case().is_none()).count();
        if case > 0 {
            out.push(format!("시편을 골라 주세요({case}장)."));
        }
        if self.images.values().any(|e| {
            e.included() && e.px().is_some_and(|(w, h)| pg_measure::Scale::new(w, h).is_err())
        }) {
            out.push("보정된 화소 크기가 측정 범위를 벗어납니다. 관찰각과 축척을 확인하세요.".into());
        }
        out
    }

    /// 화면에서 2 ROI 확인으로 가기 전에 채워야 할 것: [`Session::roi_blockers`]에 장비 보정 여부 질문을 더한 것.
    /// [`Session::start_roi`]를 바로 부르면 답하지 않은 이미지는 '모름'과 같이 다룬다('장비 보정 여부 미확인').
    pub fn collect_blockers(&self) -> Vec<String> {
        let mut out = self.roi_blockers();
        let n = self
            .images
            .values()
            .filter(|e| e.included() && e.device_unanswered())
            .count();
        if n > 0 {
            out.push(format!("장비가 높이를 보정했는지 골라 주세요({n}장)."));
        }
        out
    }

    /// 2 ROI 확인으로 간다. void 검출(분석 2)이 뒤에서 돌기 시작한다.
    pub fn start_roi(&mut self) -> SessionResult<()> {
        self.require_stage(&[Stage::Collect], "ROI 확인 시작")?;
        let blockers = self.roi_blockers();
        if !blockers.is_empty() {
            return Err(SessionError::not_ready(blockers.join(" ")));
        }
        self.stage = Stage::Roi;
        self.recompute_flags();
        Ok(())
    }

    /// 1 입력으로 돌아간다(ROI 수정·제외는 남는다).
    pub fn back_to_collect(&mut self) -> SessionResult<()> {
        self.require_stage(&[Stage::Roi, Stage::Results], "1 입력으로 돌아가기")?;
        self.stage = Stage::Collect;
        self.cancel_running();
        Ok(())
    }

    /// 분석을 시작하는 데 막히는 것. 비어 있으면 시작할 수 있다.
    pub fn analysis_blockers(&self) -> Vec<String> {
        let mut out = self.sample_blockers();
        if !self.images.values().any(|e| e.analyzable()) {
            out.push("분석할 이미지가 없습니다(모두 빠졌습니다).".to_string());
        }
        out
    }

    /// 3 결과로 가며 분석을 시작한다(이미 분석한 이미지는 다시 돌리지 않는다).
    /// 확인하지 않은 표시가 남아 있어도 시작한다: 자동 값으로 분석하고 보고서에 '확인 안 함'으로 적는다.
    pub fn start_analysis(&mut self) -> SessionResult<()> {
        self.require_stage(&[Stage::Roi], "분석 시작")?;
        let b = self.analysis_blockers();
        if !b.is_empty() {
            return Err(SessionError::not_ready(b.join(" ")));
        }
        // Retry a failed local model invocation when the user explicitly starts analysis again.
        for entry in self.images.values_mut() {
            if matches!(entry.analysis, AnalysisSlot::Failed { .. })
                && matches!(entry.case().and_then(|case| self.edge_methods.get(&case)),
                    Some(pg_pipeline::EdgeMethod::DsUnetInitial | pg_pipeline::EdgeMethod::DsUnetAdapted
                        | pg_pipeline::EdgeMethod::DsCheckpoint | pg_pipeline::EdgeMethod::R3DsPair))
            {
                entry.analysis = AnalysisSlot::None;
            }
        }
        self.result_version = self.result_version.wrapping_add(1);
        self.stage = Stage::Results;
        self.recompute_flags();
        Ok(())
    }

    /// 3 결과에서 2 ROI 확인으로 돌아간다(고치면 그 이미지만 다시 분석한다).
    pub fn back_to_roi(&mut self) -> SessionResult<()> {
        self.require_stage(&[Stage::Results], "ROI 확인으로 돌아가기")?;
        self.stage = Stage::Roi;
        self.cancel_running();
        Ok(())
    }

    // ------------------------------------------------------------------
    // 2 ROI 확인: 고치기·빼기
    // ------------------------------------------------------------------

    /// 같은 CASE에만 민감도를 적용한다. 결과 단계에서는 새 설정 지문의 분석 작업이 자동으로 대기열에 들어간다.
    pub fn set_edge_sensitivity(&mut self, case: Case, value: f64) -> SessionResult<()> {
        self.set_edge_detection(case, value, None)
    }

    pub(crate) fn contrast_profile(&self, case: Case) -> ContrastProfile {
        self.contrast_profiles.get(&case).copied().unwrap_or_default()
    }

    /// 방법과 민감도를 함께 적용해 해당 CASE의 분석을 한 번만 갱신한다.
    pub fn set_edge_detection(
        &mut self, case: Case, value: f64, method: Option<pg_pipeline::EdgeMethod>,
    ) -> SessionResult<()> {
        self.set_boundary_settings(case, value, method, None)
    }

    /// 전처리·검출 방법·민감도를 검증한 뒤 한 번에 적용한다.
    pub fn set_boundary_settings(
        &mut self, case: Case, value: f64, method: Option<pg_pipeline::EdgeMethod>,
        contrast: Option<ContrastProfile>,
    ) -> SessionResult<()> {
        self.set_boundary_plan(case, value, method, contrast, None, None)
    }

    pub fn set_boundary_plan(
        &mut self, case: Case, value: f64, method: Option<pg_pipeline::EdgeMethod>,
        contrast: Option<ContrastProfile>, checkpoint: Option<BoundaryCheckpoint>, weak: Option<bool>,
    ) -> SessionResult<()> {
        let checkpoint = checkpoint.map(|model| BoundaryCheckpoint {
            name: model.name, sha256: model.sha256, detector: CheckpointDetector::Edges(model.detector),
        });
        self.set_model_plan(case, value, method, contrast, checkpoint, weak)
    }

    pub fn set_model_plan(
        &mut self, case: Case, value: f64, method: Option<pg_pipeline::EdgeMethod>,
        contrast: Option<ContrastProfile>, checkpoint: Option<BoundaryCheckpoint<CheckpointDetector>>,
        weak: Option<bool>,
    ) -> SessionResult<()> {
        self.require_stage(&[Stage::Roi, Stage::Results], "경계 검출 설정")?;
        if !(0.0..=100.0).contains(&value) || value.fract() != 0.0 {
            return Err(SessionError::bad_request("경계 민감도는 0~100 사이의 정수로 넣어 주세요."));
        }
        if !self.images.values().any(|e| e.analyzable() && e.case() == Some(case)) {
            return Err(SessionError::not_ready("이 CASE에 분석할 이미지가 없습니다."));
        }
        let current = self.settings(case);
        let method = method.unwrap_or(current.edge_method);
        let previous_contrast = self.contrast_profile(case);
        let pair = method == pg_pipeline::EdgeMethod::R3DsPair;
        let contrast = if pair { previous_contrast } else { contrast.unwrap_or(previous_contrast) };
        let using_file = pair || method == pg_pipeline::EdgeMethod::DsCheckpoint;
        let selected = if using_file {
            Some(checkpoint.or_else(|| self.checkpoints.get(&case).cloned())
                .filter(|model| matches!(&model.detector, CheckpointDetector::Pair(_)) == pair)
                .ok_or_else(|| SessionError::bad_request("학습한 가중치 파일을 선택하세요."))?)
        } else { None };
        let previous_weak = self.weak_profile.contains(&case);
        let weak = if pair { previous_weak } else { method.ds_threshold(value).is_some() && weak.unwrap_or(previous_weak) };
        fn identity(model: &BoundaryCheckpoint<CheckpointDetector>) -> (&str, &str) { (&model.name, &model.sha256) }
        if current.edge_sensitivity != value || current.edge_method != method || contrast != previous_contrast
            || selected.as_ref().map(identity) != self.checkpoints.get(&case).map(identity)
            || weak != self.weak_profile.contains(&case)
        {
            if let Some(model) = selected { self.checkpoints.insert(case, model); }
            else { self.checkpoints.remove(&case); }
            if weak { self.weak_profile.insert(case); } else { self.weak_profile.remove(&case); }
            self.contrast_profiles.insert(case, contrast);
            self.edge_methods.insert(case, method);
            self.edge_sensitivity.insert(case, value as u8);
            if self.stage == Stage::Results { self.result_version = self.result_version.wrapping_add(1); }
            self.cancel_stale();
            self.recompute_flags();
        }
        Ok(())
    }

    fn editable(&self, id: &str) -> SessionResult<()> {
        self.require_stage(&[Stage::Roi], "ROI·접합선 고치기")?;
        if !self.entry(id)?.included() {
            return Err(SessionError::wrong_stage(
                "뺀 이미지입니다. 먼저 [다시 넣기]를 눌러 주세요.",
            ));
        }
        Ok(())
    }

    fn after_edit(&mut self, id: &str, what: &'static str) {
        let at = self.now();
        if let Some(e) = self.images.get_mut(id) {
            e.edits.push(EditRecord { what, at });
        }
        self.cancel_stale();
        self.recompute_flags();
    }

    /// ROI를 다각형으로 바꾼다(다시 그리거나 꼭짓점을 고친 결과 전체). 'Cu 내부를 자른 변'은 없는 것으로 둔다.
    pub fn set_roi(&mut self, r: &str, points: &[(f64, f64)]) -> SessionResult<()> {
        self.set_roi_with_cuts(r, points, &[])
    }

    /// 변 번호를 검사해 작은 번호부터 겹치지 않게 만든다.
    fn clean_cut_edges(edges: &[usize], n: usize) -> SessionResult<Vec<usize>> {
        if edges.iter().any(|&i| i >= n) {
            return Err(SessionError::bad_request(format!(
                "'Cu 내부를 자른 변'의 번호는 0~{}이어야 합니다.",
                n.saturating_sub(1)
            )));
        }
        let set: BTreeSet<usize> = edges.iter().copied().collect();
        Ok(set.into_iter().collect())
    }

    /// 'Cu 내부를 자른 변'만 바꾼다(ROI 모양은 그대로). 번호는 지금 윤곽의 변 번호다.
    pub fn set_cut_edges(&mut self, r: &str, edges: &[usize]) -> SessionResult<()> {
        let id = self.resolve_ref(r)?;
        self.editable(&id)?;
        let e = self.entry(&id)?;
        let edges = Session::clean_cut_edges(edges, e.outline().pts.len())?;
        if edges == e.cut_edges {
            return Ok(());
        }
        self.entry_mut(&id)?.cut_edges = edges;
        self.after_edit(&id, "Cu 내부를 자른 변 수정");
        Ok(())
    }

    /// [`Session::set_roi`]와 같되 'Cu 내부를 자른 변'(새 다각형의 변 번호)을 함께 정한다.
    /// 값이 하나라도 틀리면 아무것도 바꾸지 않는다.
    pub fn set_roi_with_cuts(
        &mut self,
        r: &str,
        points: &[(f64, f64)],
        cut_edges: &[usize],
    ) -> SessionResult<()> {
        let id = self.resolve_ref(r)?;
        self.editable(&id)?;
        if points.len() < 3 || points.len() > 10_000 {
            return Err(SessionError::bad_request(
                "ROI의 꼭짓점은 3개 이상 10000개 이하여야 합니다.",
            ));
        }
        if points
            .iter()
            .any(|&(x, y)| !(x.is_finite() && y.is_finite()))
        {
            return Err(SessionError::bad_request("ROI 좌표가 수가 아닙니다."));
        }
        let cut_edges = Session::clean_cut_edges(cut_edges, points.len())?;
        let poly = Polygon::new(points.iter().map(|&(x, y)| Pt::new(x, y)).collect());
        let e = self.entry(&id)?;
        check_outline(&poly, e.gray.w, e.gray.h, MIN_REGION_PX as f64)
            .map_err(|issue| SessionError::bad_request(issue.to_string()))?;
        // 새 ROI 안에서 접합선을 다시 찾는다(사용자가 끈 선이 있으면 그것이 먼저다).
        let roi_bond = crate::image::detect_roi_bond_checked(&e.gray, &poly);
        let e = self.entry_mut(&id)?;
        e.user_roi = Some(poly);
        e.cut_edges = cut_edges;
        e.roi_bond_user = Some(roi_bond);
        self.after_edit(&id, "ROI 수동 수정");
        Ok(())
    }

    /// ROI를 자동으로 되돌린다.
    pub fn reset_roi(&mut self, r: &str) -> SessionResult<()> {
        let id = self.resolve_ref(r)?;
        self.editable(&id)?;
        let e = self.entry_mut(&id)?;
        e.user_roi = None;
        e.cut_edges = Vec::new();
        e.roi_bond_user = None;
        e.accepted.remove(&FlagCode::RoiCheck);
        self.after_edit(&id, "자동 ROI로 되돌림");
        Ok(())
    }

    /// 접합선을 정한다(분석 2만). `None`이면 자동 접합선으로 되돌린다.
    pub fn set_bond(&mut self, r: &str, line: Option<(f64, f64)>) -> SessionResult<()> {
        let id = self.resolve_ref(r)?;
        self.editable(&id)?;
        let e = self.entry(&id)?;
        if !e.joint() {
            return Err(SessionError::bad_request(
                "결정 size 분석에는 접합선이 없습니다. 1 입력에서 'joint void + 결정 size'를 고른 뒤 정해 주세요.",
            ));
        }
        let line = match line {
            None => None,
            Some((y0, slope)) => {
                if !(y0.is_finite() && slope.is_finite())
                    || slope.abs() > pg_pipeline::BondLine::MAX_ABS_SLOPE
                {
                    return Err(SessionError::bad_request(
                        "접합선 값이 올바르지 않습니다. 기울기는 -1~1 사이여야 합니다.",
                    ));
                }
                let (w, h) = (e.gray.w as f64, e.gray.h as f64);
                let l = LineY::new(y0, slope);
                let (ya, yb) = (l.y_at(0.0), l.y_at(w));
                if !(0.0..=h).contains(&ya) || !(0.0..=h).contains(&yb) {
                    return Err(SessionError::bad_request(
                        "접합선이 영상 밖으로 나갑니다. 선을 영상 안으로 옮겨 주세요.",
                    ));
                }
                Some(l)
            }
        };
        let e = self.entry_mut(&id)?;
        let what = if line.is_some() {
            "접합선 수동 지정"
        } else {
            e.accepted.remove(&FlagCode::BondCheck);
            "자동 접합선으로 되돌림"
        };
        e.user_bond = line;
        self.after_edit(&id, what);
        Ok(())
    }

    /// 방금 손으로 옮긴 접합선을 되돌린다(그림의 되돌리기): 자동 접합선으로 돌아가되, 옮기기 전에 그 후보를
    /// 확인했으면 그 확인도 그대로 둔다(같은 후보일 때만 '확인'으로 남는다).
    pub fn undo_bond(&mut self, r: &str) -> SessionResult<()> {
        let id = self.resolve_ref(r)?;
        self.editable(&id)?;
        let e = self.entry_mut(&id)?;
        if e.user_bond.is_none() {
            return Ok(());
        }
        e.user_bond = None;
        self.after_edit(&id, "자동 접합선으로 되돌림");
        Ok(())
    }

    /// 지금의 자동 접합선 후보를 위치를 바꾸지 않고 그대로 쓰기로 확인한다([이 후보 그대로 사용]).
    /// `candidate`는 화면이 보고 있던 후보의 지문(보기의 `shape.bond.candidate`)이다. 그사이 후보가 바뀌었으면
    /// `candidate_changed` 오류이고 아무것도 바꾸지 않는다. 이미 확인한 같은 후보면 그대로 둔다(`false`).
    pub fn accept_bond(&mut self, r: &str, candidate: &str) -> SessionResult<bool> {
        let id = self.resolve_ref(r)?;
        self.editable(&id)?;
        let e = self.entry_mut(&id)?;
        if !e.joint() || e.auto_bond().is_none() {
            return Err(SessionError::bad_request(
                "확인할 접합선 후보가 없습니다. 접합면이 보이면 선을 끌어 놓아 주세요.",
            ));
        }
        if e.user_bond.is_some() {
            return Err(SessionError::bad_request(
                "직접 고친 접합선을 쓰고 있어 확인할 후보가 없습니다.",
            ));
        }
        let sig = crate::flags::bond_sig(e);
        if candidate != sig {
            return Err(SessionError::candidate_changed());
        }
        if e.bond_sure() || e.accepted.get(&FlagCode::BondCheck) == Some(&sig) {
            return Ok(false);
        }
        e.accepted.insert(FlagCode::BondCheck, sig);
        self.recompute_flags();
        Ok(true)
    }

    /// 화면이 보고 있던 표시들만 [맞음]으로 처리한다([완료]). 표시마다 (종류, 지문)을 받아, 지금 지문이 같은 것만
    /// 처리한다. 돌려주는 것: (처리한 수, 그사이 바뀌어 처리하지 않은 표시의 종류).
    pub fn accept_seen(
        &mut self,
        r: &str,
        seen: &[(String, String)],
    ) -> SessionResult<(usize, Vec<&'static str>)> {
        self.require_stage(&[Stage::Roi], "확인 처리")?;
        let id = self.resolve_ref(r)?;
        let e = self.entry_mut(&id)?;
        let mut n = 0usize;
        let mut changed = Vec::new();
        for f in e.flags.clone() {
            let Some((_, sig)) = seen.iter().find(|(code, _)| code == f.code.code()) else {
                continue;
            };
            if !f.can_accept || e.accepted.get(&f.code) == Some(&f.sig) {
                continue;
            }
            if *sig == f.sig {
                e.accepted.insert(f.code, f.sig);
                n += 1;
            } else {
                changed.push(f.code.code());
            }
        }
        self.recompute_flags();
        Ok((n, changed))
    }

    /// 표시를 [맞음](자동 값을 그대로 쓰기)으로 처리한다.
    pub fn accept_flag(&mut self, r: &str, code: &str) -> SessionResult<()> {
        self.require_stage(&[Stage::Roi], "확인 처리")?;
        let id = self.resolve_ref(r)?;
        let code = FlagCode::from_code(code)
            .ok_or_else(|| SessionError::bad_request(format!("없는 표시 종류입니다({code}).")))?;
        let e = self.entry_mut(&id)?;
        let flag = e
            .flags
            .iter()
            .find(|f| f.code == code)
            .cloned()
            .ok_or_else(|| {
                SessionError::not_found(
                    "이 이미지에는 그 확인 항목이 없습니다(이미 바뀌었을 수 있습니다). 화면을 새로 고쳐 주세요.",
                )
            })?;
        if !flag.can_accept {
            return Err(SessionError::bad_request(format!(
                "'{}'은(는) 그대로 쓸 수 없습니다. {}",
                code.label(),
                flag.message
            )));
        }
        e.accepted.insert(code, flag.sig);
        self.recompute_flags();
        Ok(())
    }

    /// 이미지의 [맞음]을 할 수 있는 표시를 모두 처리한다(편집 보기의 [완료]).
    pub fn accept_all(&mut self, r: &str) -> SessionResult<usize> {
        self.require_stage(&[Stage::Roi], "확인 처리")?;
        let id = self.resolve_ref(r)?;
        let e = self.entry_mut(&id)?;
        let list: Vec<(FlagCode, String)> = e
            .flags
            .iter()
            .filter(|f| f.can_accept && e.accepted.get(&f.code) != Some(&f.sig))
            .map(|f| (f.code, f.sig.clone()))
            .collect();
        let n = list.len();
        for (c, s) in list {
            e.accepted.insert(c, s);
        }
        self.recompute_flags();
        Ok(n)
    }

    /// 이미지를 분석에서 뺀다([이 이미지 빼기]).
    pub fn exclude(&mut self, r: &str) -> SessionResult<()> {
        self.require_stage(&[Stage::Roi], "이미지 빼기")?;
        let id = self.resolve_ref(r)?;
        let at = self.now();
        let e = self.entry_mut(&id)?;
        if e.device_excluded() {
            return Err(SessionError::bad_request(
                "이 이미지는 이미 빠져 있습니다(촬영 조건이 다름).",
            ));
        }
        if e.exclusion.is_some() {
            return Err(SessionError::bad_request("이미 뺀 이미지입니다."));
        }
        e.exclusion = Some(Exclusion {
            reason: ExclusionReason::ByUser,
            at,
        });
        self.cancel_stale();
        self.recompute_flags();
        Ok(())
    }

    /// 뺀 이미지를 다시 넣는다(자동으로 뺀 '구조물이 여러 개'도 ROI를 그려 쓰려면 다시 넣을 수 있다).
    pub fn restore(&mut self, r: &str) -> SessionResult<()> {
        self.require_stage(&[Stage::Roi], "다시 넣기")?;
        let id = self.resolve_ref(r)?;
        let e = self.entry_mut(&id)?;
        if e.exclusion.is_none() {
            return Err(SessionError::bad_request("뺀 이미지가 아닙니다."));
        }
        e.exclusion = None;
        self.cancel_stale();
        self.recompute_flags();
        Ok(())
    }

    // ------------------------------------------------------------------
    // 4 보고서
    // ------------------------------------------------------------------

    /// 보고서 제목을 정한다(200자까지). 빈 글자면 조건 이름으로 자동.
    pub fn set_report_title(&mut self, title: &str) -> SessionResult<()> {
        let t: String = title.trim().chars().filter(|c| !c.is_control()).collect();
        if t.chars().count() > 200 {
            return Err(SessionError::bad_request("제목이 너무 깁니다(200자까지)."));
        }
        self.report_title = t;
        Ok(())
    }

    /// 보고서 제목: 정한 것이 있으면 그것, 없으면 분석한 조건 이름으로 만든다.
    pub fn report_title(&self) -> String {
        if !self.report_title.is_empty() {
            return self.report_title.clone();
        }
        let names: Vec<&str> = self
            .conditions
            .iter()
            .filter(|c| {
                self.images
                    .values()
                    .any(|e| e.analyzable() && e.condition.as_deref() == Some(c.id.as_str()))
            })
            .map(|c| c.name.as_str())
            .collect();
        // 마지막 조건 이름이 'grain'으로 끝나면 'grain grain size'가 되지 않게 'grain size'를 붙이지 않는다.
        let ends_grain = names
            .last()
            .is_some_and(|n| n.trim_end().to_lowercase().ends_with("grain"));
        let tail = if ends_grain { "" } else { " grain size" };
        let t = match names.as_slice() {
            [] => "Cu grain size 분석".to_string(),
            [one] => format!("{one}{tail} 분석"),
            many => format!("{}{tail} 비교", many.join(" · ")),
        };
        t.chars().take(200).collect()
    }

    // ------------------------------------------------------------------
    // 표시 다시 계산
    // ------------------------------------------------------------------

    /// 처리하지 않은 표시가 있는 이미지 수(분석에 들어가는 이미지만).
    pub(crate) fn unresolved_images(&self) -> usize {
        self.images
            .values()
            .filter(|e| e.unresolved_count() > 0)
            .count()
    }

    /// 모든 이미지의 표시를 다시 계산한다.
    pub(crate) fn recompute_flags(&mut self) {
        crate::flags::recompute(self);
    }
}
