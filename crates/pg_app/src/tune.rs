//! ROI 설정 찾기: 2 ROI 확인에서 손으로 맞춘 ROI를 정답으로 두고 좋은 설정을 찾는 작업의 상태와 JSON.
//!
//! 계산은 `pg_pad::tune`이 하고 여기서는 뒤에서 돌리며 진행만 알린다. 이미지는 이 PC 안에서만 다룬다.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};

use pg_base::{Obj, Value};
use pg_pad::{CuRoiParams, TuneReport, TuneSample};
use pg_session::{RoiTruth, SessionError, SessionResult};

/// 작업 상태.
enum State {
    /// 아직 돌리지 않았다.
    Idle,
    /// 도는 중.
    Running { done: usize, total: usize },
    /// 끝났다.
    Done(Box<Outcome>),
    /// 끝내지 못했다(사유).
    Failed(String),
}

struct Outcome {
    names: Vec<String>,
    report: TuneReport,
    /// 정답이 된 이미지들의 화소 크기가 서로 다른지.
    mixed_scale: bool,
    /// 한도를 넘어 쓰지 않은 정답 수.
    left_out: usize,
}

struct Inner {
    state: Mutex<State>,
    cancel: Mutex<Arc<AtomicBool>>,
}

/// ROI 설정 찾기 작업 하나.
#[derive(Clone)]
pub struct Tuner {
    inner: Arc<Inner>,
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|p| p.into_inner())
}

fn num(v: f64) -> Value {
    Value::from(v)
}

impl Default for Tuner {
    fn default() -> Self {
        Tuner {
            inner: Arc::new(Inner {
                state: Mutex::new(State::Idle),
                cancel: Mutex::new(Arc::new(AtomicBool::new(false))),
            }),
        }
    }
}

impl Tuner {
    /// 뒤에서 찾기 시작한다. 이미 돌고 있으면 오류.
    pub fn start(
        &self,
        truths: Vec<RoiTruth>,
        start: CuRoiParams,
        threads: usize,
    ) -> SessionResult<()> {
        if truths.is_empty() {
            return Err(SessionError::bad_request(
                "손으로 맞춘 ROI가 없습니다. 정답으로 쓸 이미지의 ROI를 먼저 맞춰 주세요.",
            ));
        }
        let cancel = Arc::new(AtomicBool::new(false));
        {
            let mut st = lock(&self.inner.state);
            if matches!(*st, State::Running { .. }) {
                return Err(SessionError::bad_request("이미 찾는 중입니다."));
            }
            *st = State::Running { done: 0, total: 0 };
            *lock(&self.inner.cancel) = cancel.clone();
        }
        let inner = self.inner.clone();
        let threads = if threads > 0 {
            threads
        } else {
            std::thread::available_parallelism().map_or(1, |n| n.get())
        };
        let spawned = std::thread::Builder::new()
            .name("roi-tune".to_string())
            .spawn(move || {
                let next = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                    run(&inner, &truths, &start, threads, &cancel)
                }))
                .unwrap_or_else(|_| {
                    State::Failed("설정을 찾는 중 내부 오류가 났습니다.".to_string())
                });
                *lock(&inner.state) = next;
            });
        if let Err(e) = spawned {
            *lock(&self.inner.state) = State::Idle;
            return Err(SessionError::internal(format!(
                "설정 찾기를 시작하지 못했습니다: {e}"
            )));
        }
        Ok(())
    }

    /// 그만두게 한다(도는 중일 때만).
    pub fn cancel(&self) {
        lock(&self.inner.cancel).store(true, Ordering::Relaxed);
    }

    /// 찾은 설정(끝났을 때만).
    pub fn found(&self) -> Option<CuRoiParams> {
        match &*lock(&self.inner.state) {
            State::Done(o) => Some(o.report.params.clone()),
            _ => None,
        }
    }

    /// 화면에 보낼 상태.
    pub fn to_json(&self) -> Value {
        match &*lock(&self.inner.state) {
            State::Idle => Obj::new().put("state", "idle").build(),
            State::Running { done, total } => Obj::new()
                .put("state", "running")
                .put("done", *done)
                .put("total", *total)
                .build(),
            State::Failed(why) => Obj::new()
                .put("state", "failed")
                .put("message", why.as_str())
                .build(),
            State::Done(o) => o.to_json(),
        }
    }
}

fn run(
    inner: &Inner,
    truths: &[RoiTruth],
    start: &CuRoiParams,
    threads: usize,
    cancel: &AtomicBool,
) -> State {
    let samples: Vec<TuneSample<'_>> = truths
        .iter()
        .map(|t| TuneSample {
            gray: &t.gray,
            truth: &t.roi,
        })
        .collect();
    let mut progress = |done: usize, total: usize| {
        *lock(&inner.state) = State::Running { done, total };
    };
    let Some(report) = pg_pad::tune(&samples, start, threads, cancel, &mut progress) else {
        return if cancel.load(Ordering::Relaxed) {
            State::Idle
        } else {
            State::Failed("정답으로 쓸 ROI가 없습니다.".to_string())
        };
    };
    let used = report.before.len();
    let px: Vec<f64> = truths[..used].iter().filter_map(|t| t.px_nm).collect();
    let (lo, hi) = px
        .iter()
        .fold((f64::INFINITY, 0.0f64), |a, &v| (a.0.min(v), a.1.max(v)));
    State::Done(Box::new(Outcome {
        names: truths[..used].iter().map(|t| t.name.clone()).collect(),
        mixed_scale: !px.is_empty() && hi > lo * 1.05,
        left_out: truths.len() - used,
        report,
    }))
}

impl Outcome {
    fn to_json(&self) -> Value {
        let r = &self.report;
        let images: Vec<Value> = self
            .names
            .iter()
            .zip(r.before.iter().zip(&r.after))
            .map(|(n, (b, a))| {
                Obj::new()
                    .put("file_name", n.as_str())
                    .put("before", num(*b))
                    .put("after", num(*a))
                    .build()
            })
            .collect();
        let steps: Vec<Value> = r
            .steps
            .iter()
            .map(|s| {
                Obj::new()
                    .put("key", s.key)
                    .put("name", s.name)
                    .put("from", num(s.from))
                    .put("to", num(s.to))
                    .build()
            })
            .collect();
        Obj::new()
            .put("state", "done")
            .put("images", Value::Arr(images))
            .put("steps", Value::Arr(steps))
            .put("mean_before", num(pg_pad::mean_overlap(&r.before)))
            .put("mean_after", num(pg_pad::mean_overlap(&r.after)))
            .put("held_out", r.held_out)
            .put("tried", r.tried)
            .put("mixed_scale", self.mixed_scale)
            .put("left_out", self.left_out)
            .build()
    }
}
