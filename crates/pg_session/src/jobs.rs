//! 작업 큐: void 검출(2 ROI 확인 단계부터)과 grain 분석(3 결과 단계)을 골라 작업으로 내주고, 세션 잠금 밖에서 돌린
//! 결과를 받는다.
//!
//! 이미지마다 "분석 입력의 열쇠"(설정 지문, ROI, 접합선, void 결과, 화소 크기, 비교 묶음의 최대 화소 크기)를 계산해
//! 마지막 분석의 열쇠와 다르면 다시 분석한다. ROI를 또 고쳐 돌고 있는 작업의 열쇠가 낡으면 그 작업을 취소한다.
//! 단계 캐시는 이미지마다 하나씩 들고 있다가 작업에 넘기므로, 바뀐 단계부터만 다시 계산한다.

use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard};
use std::thread::JoinHandle;
use std::time::Duration;

use pg_img::Gray8;
use pg_img::geom::{LineY, Polygon};
use pg_input::Case;
use pg_pad::{BondVoidDetection, BondVoidParams};
use pg_pipeline::{
    AnalysisInput, BondLine, ImageAnalysis, RunOptions, Settings, Stage as PStage,
    StageCache, StageReport,
};

use crate::image::{AnalysisSlot, ImageEntry, VoidSlot, regions_for};
use crate::model::Stage;
use crate::session::{CheckpointDetector, Running, Session};

/// 이미지 한 장의 분석 입력.
pub(crate) struct JobSpec {
    detector: Option<CheckpointDetector>,
    pub(crate) key: String,
    pub(crate) settings: Settings,
    pub(crate) outline: Polygon,
    pub(crate) cut_edges: Vec<usize>,
    pub(crate) bond: Option<LineY>,
    pub(crate) voids: Option<Arc<BondVoidDetection>>,
    pub(crate) px_w: f64,
    pub(crate) px_h: f64,
    pub(crate) group_max: Option<f64>,
}

enum Work {
    Analyze {
        spec: Box<JobSpec>,
        cache: Box<StageCache>,
    },
    Voids {
        outline: Polygon,
        bond: LineY,
    },
}

/// 작업 하나. [`Job::run`]은 세션 잠금 밖에서 부른다.
pub struct Job {
    image_id: String,
    key: String,
    gray: Arc<Gray8>,
    work: Work,
    cancel: Arc<AtomicBool>,
    stage: Arc<Mutex<&'static str>>,
    threads: usize,
}

enum Outcome {
    Analyzed {
        cache: Box<StageCache>,
        result: Result<Box<ImageAnalysis>, String>,
        cancelled: bool,
    },
    Voids(Option<BondVoidDetection>),
}

/// 작업 결과. [`Session::finish_job`]에 돌려준다.
pub struct JobOutcome {
    image_id: String,
    key: String,
    outcome: Outcome,
}

fn lock_slot<'a>(m: &'a Mutex<&'static str>) -> MutexGuard<'a, &'static str> {
    m.lock().unwrap_or_else(|p| p.into_inner())
}

/// 화면 진행 줄에 보일 단계 이름(알고리즘 이름은 쓰지 않는다).
fn next_stage_name(done: PStage) -> &'static str {
    match done {
        PStage::Measure => "마무리",
        _ => "분석",
    }
}

fn run_analysis(
    gray: &Gray8,
    spec: &JobSpec,
    cache: &mut StageCache,
    cancel: &AtomicBool,
    stage: &Mutex<&'static str>,
    threads: usize,
) -> Result<Result<ImageAnalysis, ()>, String> {
    let regions = regions_for(
        &spec.outline,
        spec.bond.as_ref(),
        spec.voids.as_ref().map(|v| &v.grades),
        gray.w,
        gray.h,
        &spec.cut_edges,
    )?;
    let input = AnalysisInput {
        image: gray,
        regions: &regions,
        bond_line: spec.bond.map(|l| BondLine {
            y0: l.y0,
            slope: l.slope,
        }),
        px_w_nm: spec.px_w,
        px_h_nm: spec.px_h,
        settings: &spec.settings,
        group_max_px_nm: spec.group_max,
    };
    let mut on_stage = |r: &StageReport| {
        *lock_slot(stage) = next_stage_name(r.stage);
    };
    let mut opts = RunOptions {
        threads,
        cancel: Some(cancel),
        progress: Some(&mut on_stage),
    };
    let analysis = match &spec.detector {
        Some(CheckpointDetector::Edges(detect)) => pg_pipeline::pipeline::analyze_with_ds_detector(&input, cache, &mut opts, detect.as_ref()),
        Some(CheckpointDetector::Pair(segment)) => pg_pipeline::pipeline::analyze_with_pair_segmenter(&input, cache, &mut opts, segment.as_ref()),
        None => pg_pipeline::analyze(&input, cache, &mut opts),
    };
    match analysis {
        Ok(a) => Ok(Ok(a)),
        Err(pg_pipeline::PipelineError::Cancelled) => Ok(Err(())),
        Err(e) => Err(e.to_string()),
    }
}

impl Job {
    /// 작업을 돌린다(무거운 일).
    pub fn run(self) -> JobOutcome {
        let Job {
            image_id,
            key,
            gray,
            work,
            cancel,
            stage,
            threads,
        } = self;
        let outcome = match work {
            Work::Voids { outline, bond } => {
                *lock_slot(&stage) = "void 찾기";
                let det = catch_unwind(AssertUnwindSafe(|| {
                    pg_pad::detect_bond_voids(&gray, &outline, &bond, &BondVoidParams::default())
                }));
                // 크기가 맞지 않거나 내부 오류면 결과 없이 둔다(void 없이 분석하고 BIF·GPD는 잠정으로 남는다).
                let det = match det {
                    Ok(d) if d.grades.w == gray.w && d.grades.h == gray.h => Some(d),
                    _ => None,
                };
                Outcome::Voids(det)
            }
            Work::Analyze { spec, mut cache } => {
                *lock_slot(&stage) = "분석";
                let r = catch_unwind(AssertUnwindSafe(|| {
                    run_analysis(&gray, &spec, &mut cache, &cancel, &stage, threads)
                }));
                match r {
                    Ok(Ok(Ok(a))) => Outcome::Analyzed {
                        cache,
                        result: Ok(Box::new(a)),
                        cancelled: false,
                    },
                    Ok(Ok(Err(()))) => Outcome::Analyzed {
                        cache,
                        result: Err("취소".to_string()),
                        cancelled: true,
                    },
                    Ok(Err(msg)) => Outcome::Analyzed {
                        cache,
                        result: Err(msg),
                        cancelled: false,
                    },
                    Err(_) => Outcome::Analyzed {
                        cache: Box::new(StageCache::for_results_view()),
                        result: Err("분석 중 프로그램 내부 오류가 났습니다. ROI를 다시 그리거나 이 이미지를 빼 주세요.".to_string()),
                        cancelled: false,
                    },
                }
            }
        };
        JobOutcome {
            image_id,
            key,
            outcome,
        }
    }
}

fn key_of(
    e: &ImageEntry,
    s: &Settings,
    outline: &Polygon,
    bond: Option<LineY>,
    void_key: Option<&str>,
    px: (f64, f64),
    gm: Option<f64>,
) -> String {
    let pts: Vec<(f64, f64)> = outline.pts.iter().map(|p| (p.x, p.y)).collect();
    let mut text = format!(
        "v2|{}|{}x{}|{}|{:?}|{:?}|{:?}|{:?}|{:?}",
        e.fingerprint,
        e.gray.w,
        e.gray.h,
        s.fingerprint(),
        pts,
        bond.map(|l| (l.y0, l.slope)),
        void_key,
        px,
        gm
    );
    // 'Cu 내부를 자른 변'만 바뀌어도 다시 잰다.
    if !e.cut_edges.is_empty() {
        text.push_str(&format!("|cut{:?}", e.cut_edges));
    }
    pg_input::sha256_hex(text.as_bytes())
}

impl Session {
    /// 모든 CASE에서 Watershed 영역을 유지한 라벨로 경계를 그리고 측정한다.
    pub fn settings(&self, case: Case) -> Settings {
        let defaults = Settings::default();
        let mut settings = Settings {
            edge_method: self.edge_methods.get(&case).copied().unwrap_or_default(),
            edge_sensitivity: self.edge_sensitivity.get(&case)
                .map_or(defaults.edge_sensitivity, |&v| f64::from(v)),
            checkpoint_sha256: self.checkpoints.get(&case).map(|m| m.sha256.clone()),
            ..defaults
        };
        // The R3 field runner prepared its CNN input with the stock S1–S3 settings.
        if settings.edge_method == pg_pipeline::EdgeMethod::R3DsPair {
            return settings;
        }
        if self.weak_profile.contains(&case) {
            // The experiment used the evaluation runner defaults with these two overrides.
            settings.seed_depth = 0.5;
            settings.edge_dilate = 0;
        } else {
            settings.restore_enclosed_pieces = false;
            settings.merge_weak = false;
            settings.min_grain_area_px = 0;
            settings.min_grain_area_pct = 0.0;
        }
        self.contrast_profile(case).apply(&mut settings);
        settings
    }

    /// CASE의 분석 2 이미지들 가운데 가장 큰 가로 화소 크기(최소 다리 폭을 정하는 데 쓴다).
    pub(crate) fn group_max_px(&self, case: Case) -> Option<f64> {
        self.images
            .values()
            .filter(|e| e.analyzable() && e.case() == Some(case) && e.joint())
            .filter_map(|e| e.px().map(|p| p.0))
            .fold(None, |m: Option<f64>, v| Some(m.map_or(v, |m| m.max(v))))
    }

    /// 이 이미지의 분석 입력. 분석할 수 없으면 `Err(사유)`(분석 대상이 아니면 `Err("")`).
    pub(crate) fn job_spec(&self, e: &ImageEntry) -> Result<JobSpec, String> {
        if !e.analyzable() {
            return Err(String::new());
        }
        let (Some(case), Some(px)) = (e.case(), e.px()) else {
            return Err(String::new());
        };
        // 분석 2인데 접합선이 없으면 분석 1처럼 ROI 전체로 결정 size만 잰다(BIF·GPD·void 없음).
        let bond = e.bond_line();
        let mut voids = None;
        if e.measures_joint() {
            match e.void_slot() {
                Some(v) => voids = v.det.clone(),
                None => return Err("void를 찾는 중입니다.".to_string()),
            }
        }
        let settings = self.settings(case);
        let outline = e.outline();
        let gm = if e.measures_joint() {
            self.group_max_px(case)
        } else {
            None
        };
        let vk = e.void_key();
        Ok(JobSpec {
            detector: self.checkpoints.get(&case).map(|m| m.detector.clone())
                .or_else(|| self.ds_detector.clone().map(CheckpointDetector::Edges)),
            key: key_of(e, &settings, outline, bond, vk.as_deref(), px, gm),
            settings,
            outline: outline.clone(),
            cut_edges: e.cut_edges.clone(),
            bond,
            voids,
            px_w: px.0,
            px_h: px.1,
            group_max: gm,
        })
    }

    /// 지금 입력으로 바라는 분석의 열쇠.
    pub(crate) fn desired_key(&self, e: &ImageEntry) -> Option<String> {
        self.job_spec(e).ok().map(|s| s.key)
    }

    /// 지금 입력과 맞는 분석 결과(없거나 낡았으면 `None`).
    pub(crate) fn current_analysis<'a>(&self, e: &'a ImageEntry) -> Option<&'a Arc<ImageAnalysis>> {
        let key = self.desired_key(e)?;
        e.done_analysis(&key)
    }

    fn running_on(&self, id: &str) -> bool {
        self.running.as_ref().is_some_and(|r| r.image_id == id)
    }

    fn needs_void_run(&self, e: &ImageEntry) -> bool {
        self.stage != Stage::Collect && e.needs_voids() && !self.running_on(&e.id)
    }

    fn needs_run(&self, e: &ImageEntry) -> bool {
        if self.stage != Stage::Results {
            return false;
        }
        match self.desired_key(e) {
            None => false,
            Some(k) => {
                !self.running_on(&e.id) && e.analysis.key() != Some(k.as_str()) && e.cache.is_some()
            }
        }
    }

    /// 기다리는 작업 수(void 검출 + 분석).
    pub fn pending_count(&self) -> usize {
        self.images
            .values()
            .filter(|e| self.needs_void_run(e) || self.needs_run(e))
            .count()
    }

    /// 분석이 모두 끝났는지(대기·실행 중인 작업이 없음).
    pub fn is_idle(&self) -> bool {
        self.running.is_none() && self.pending_count() == 0
    }

    /// 다음 작업을 꺼낸다(없으면 `None`). 한 번에 하나씩만 돈다. void 검출을 먼저 한다.
    pub fn take_job(&mut self) -> Option<Job> {
        if self.running.is_some() || self.stage == Stage::Collect {
            return None;
        }
        // 경로 순서로 돌린다(결과는 순서와 상관없다).
        let mut voids: Vec<(String, String)> = self
            .images
            .values()
            .filter(|e| self.needs_void_run(e))
            .map(|e| (e.path.display(), e.id.clone()))
            .collect();
        voids.sort();
        let threads = self.threads;
        if let Some((_, id)) = voids.first() {
            let e = self.images.get(id)?;
            let key = e.void_key()?;
            let bond = e.bond_line()?;
            let job = Job {
                image_id: id.clone(),
                key: key.clone(),
                gray: e.gray.clone(),
                work: Work::Voids {
                    outline: e.outline().clone(),
                    bond,
                },
                cancel: Arc::new(AtomicBool::new(false)),
                stage: Arc::new(Mutex::new("void 찾기")),
                threads,
            };
            self.running = Some(Running {
                image_id: id.clone(),
                key,
                cancel: job.cancel.clone(),
                stage: job.stage.clone(),
            });
            return Some(job);
        }
        let mut order: Vec<(String, String)> = self
            .images
            .values()
            .filter(|e| self.needs_run(e))
            .map(|e| (e.path.display(), e.id.clone()))
            .collect();
        order.sort();
        let id = order.first()?.1.clone();
        let spec = {
            let e = self.images.get(&id)?;
            self.job_spec(e).ok()?
        };
        let e = self.images.get_mut(&id)?;
        let cache = e.cache.take()?;
        let cancel = Arc::new(AtomicBool::new(false));
        let stage = Arc::new(Mutex::new("준비"));
        self.running = Some(Running {
            image_id: id.clone(),
            key: spec.key.clone(),
            cancel: cancel.clone(),
            stage: stage.clone(),
        });
        Some(Job {
            image_id: id,
            key: spec.key.clone(),
            gray: e.gray.clone(),
            work: Work::Analyze {
                spec: Box::new(spec),
                cache: Box::new(cache),
            },
            cancel,
            stage,
            threads,
        })
    }

    /// 작업 결과를 받는다.
    pub fn finish_job(&mut self, out: JobOutcome) {
        if self.running_on(&out.image_id) {
            self.running = None;
        }
        match out.outcome {
            Outcome::Voids(det) => {
                if let Some(e) = self.images.get_mut(&out.image_id)
                    && e.void_key().as_deref() == Some(out.key.as_str())
                {
                    e.voids = Some(VoidSlot {
                        key: out.key,
                        det: det.map(Arc::new),
                    });
                    self.progress.done += 1;
                }
            }
            Outcome::Analyzed {
                cache,
                result,
                cancelled,
            } => {
                let desired = self
                    .images
                    .get(&out.image_id)
                    .and_then(|e| self.desired_key(e));
                if let Some(e) = self.images.get_mut(&out.image_id) {
                    e.cache = Some(*cache);
                    if !cancelled && desired.as_deref() == Some(out.key.as_str()) {
                        self.progress.done += 1;
                        e.analysis = match result {
                            Ok(a) => AnalysisSlot::Done {
                                key: out.key,
                                result: Arc::new(*a),
                            },
                            Err(message) => {
                                self.progress.failed += 1;
                                AnalysisSlot::Failed {
                                    key: out.key,
                                    message,
                                }
                            }
                        };
                    }
                }
            }
        }
        if self.pending_count() == 0 && self.running.is_none() {
            self.progress = crate::session::Progress::default();
        }
        self.recompute_flags();
    }

    /// 돌고 있는 작업의 입력이 낡았으면 취소한다(곧 새 입력으로 다시 돈다). void 검출은 끝까지 두고 결과만 버린다.
    pub(crate) fn cancel_stale(&mut self) {
        let stale = match &self.running {
            None => false,
            Some(r) => match self.images.get(&r.image_id) {
                None => true,
                Some(e) => {
                    let desired = self.desired_key(e);
                    desired.as_deref() != Some(r.key.as_str())
                        && e.void_key().as_deref() != Some(r.key.as_str())
                }
            },
        };
        if stale && let Some(r) = &self.running {
            r.cancel.store(true, Ordering::Relaxed);
        }
    }

    /// 돌고 있는 작업을 취소한다.
    pub(crate) fn cancel_running(&mut self) {
        if let Some(r) = &self.running {
            r.cancel.store(true, Ordering::Relaxed);
        }
    }

    /// 진행 상황: (끝낸 수, 전체 수, 돌고 있는 이미지 id와 단계 이름).
    pub(crate) fn progress_parts(&self) -> (usize, usize, Option<(String, &'static str)>) {
        let pending = self.pending_count();
        let running = self.running.as_ref().map(|r| {
            let name = *lock_slot(&r.stage);
            (r.image_id.clone(), name)
        });
        let total = self.progress.done + pending + usize::from(running.is_some());
        (self.progress.done, total, running)
    }

    /// 남은 작업을 이 스레드에서 모두 돌린다(시험용·작업 스레드 없이 쓸 때).
    pub fn run_pending_jobs(&mut self) {
        while let Some(job) = self.take_job() {
            let out = job.run();
            self.finish_job(out);
        }
    }
}

struct Shared {
    session: Mutex<Session>,
    wake: Condvar,
    stop: AtomicBool,
}

/// 여러 스레드가 함께 쓰는 세션 손잡이와 작업 스레드.
#[derive(Clone)]
pub struct SessionHandle {
    inner: Arc<Shared>,
}

impl SessionHandle {
    /// 세션을 감싼다.
    pub fn new(session: Session) -> SessionHandle {
        SessionHandle {
            inner: Arc::new(Shared {
                session: Mutex::new(session),
                wake: Condvar::new(),
                stop: AtomicBool::new(false),
            }),
        }
    }

    /// 세션을 잠근다(앞에서 panic이 났어도 잠근다).
    pub fn lock(&self) -> MutexGuard<'_, Session> {
        self.inner.session.lock().unwrap_or_else(|p| p.into_inner())
    }

    /// 작업 스레드를 깨운다(세션을 바꾼 뒤 부른다).
    pub fn notify(&self) {
        self.inner.wake.notify_all();
    }

    /// 작업 스레드를 띄운다. [`SessionHandle::stop`]을 부르면 끝난다.
    pub fn spawn_worker(&self) -> std::io::Result<JoinHandle<()>> {
        let me = self.clone();
        std::thread::Builder::new()
            .name("cu-pad-grain 분석".to_string())
            .spawn(move || me.worker_loop())
    }

    fn worker_loop(&self) {
        loop {
            let job = {
                let mut s = self.lock();
                loop {
                    if self.inner.stop.load(Ordering::Relaxed) {
                        return;
                    }
                    if let Some(j) = s.take_job() {
                        break j;
                    }
                    s = match self.inner.wake.wait_timeout(s, Duration::from_millis(500)) {
                        Ok((g, _)) => g,
                        Err(p) => p.into_inner().0,
                    };
                }
            };
            let out = job.run();
            self.lock().finish_job(out);
            self.inner.wake.notify_all();
        }
    }

    /// 작업 스레드를 멈추고 돌고 있는 작업을 취소한다.
    pub fn stop(&self) {
        self.inner.stop.store(true, Ordering::Relaxed);
        self.lock().cancel_running();
        self.notify();
    }

    /// 작업이 다 끝날 때까지 기다린다(작업 스레드가 돌고 있어야 한다). 시간 안에 끝나면 참.
    pub fn wait_idle(&self, timeout: Duration) -> bool {
        let deadline = std::time::Instant::now() + timeout;
        let mut s = self.lock();
        loop {
            if s.is_idle() {
                return true;
            }
            let now = std::time::Instant::now();
            if now >= deadline {
                return false;
            }
            let left = (deadline - now).min(Duration::from_millis(200));
            s = match self.inner.wake.wait_timeout(s, left) {
                Ok((g, _)) => g,
                Err(p) => p.into_inner().0,
            };
        }
    }
}
