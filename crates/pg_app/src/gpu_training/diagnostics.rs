//! Per-process cached checks. No images, labels or user checkpoints are passed to the worker.
use super::*;
use std::time::Instant;

pub(super) const CHECKER: &str = include_str!("../../../../tools/grain_diagnostics.py");

fn state(name: &str) -> Value {
    Obj::new().put("state", name).build()
}

fn failed(message: &str) -> Value {
    Obj::new().put("state", "error").put("message", message).build()
}

fn run(full: bool) -> SessionResult<Value> {
    let dir = app_dir()?;
    let python = python_path(&dir)?;
    let work = Scratch::new()?;
    write_modules(&work.dir)?;
    write_pair_modules(&work.dir)?;
    let script = work.dir.join("grain_diagnostics.py");
    let output = work.dir.join("diagnostics.json");
    fs::write(&script, CHECKER).map_err(io_error)?;
    let mut cmd = Command::new(python);
    cmd.args(["-E", "-P", "-B", "-X", "utf8"]).arg(script)
        .arg("--runner").arg(preprocess_path(&dir))
        .arg("--model-dir").arg(checkpoint_dir()?.parent().unwrap_or(&dir))
        .arg("--final-sha256").arg(FINAL_SHA.trim())
        .arg("--output").arg(&output)
        .current_dir(&work.dir).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null());
    if full {
        cmd.arg("--full");
    }
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x08000000);
    }
    let mut child = cmd.spawn().map_err(|e| SessionError::not_ready(format!(
        "Python 실행 실패 · CU_GRAIN_PYTHON과 전용 환경 경로를 확인하세요. ({e})"
    )))?;
    let start = Instant::now();
    loop {
        if let Some(status) = child.try_wait().map_err(io_error)? {
            if !status.success() {
                return Err(SessionError::not_ready(format!(
                    "진단 프로그램 종료({status}) · Python 3.12와 전용 환경을 확인하세요."
                )));
            }
            break;
        }
        if start.elapsed() > Duration::from_secs(180) {
            let _ = child.kill();
            let _ = child.wait();
            return Err(SessionError::not_ready("진단 시간 3분 초과 · GPU 작업과 Python 환경을 확인한 뒤 다시 검사하세요."));
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    let text = fs::read_to_string(output).map_err(io_error)?;
    Value::parse(&text).map_err(|_| SessionError::not_ready("환경 진단 결과를 읽을 수 없습니다."))
}

pub(super) fn check_cli() -> SessionResult<()> {
    let report = run(true)?;
    if let Some(checks) = report.get("checks").and_then(Value::as_array) {
        for check in checks {
            let mark = if check.get("ok").and_then(Value::as_bool) == Some(true) { "통과" } else { "실패" };
            let name = check.get("name").and_then(Value::as_str).unwrap_or("");
            let detail = check.get("detail").and_then(Value::as_str).unwrap_or("");
            println!("[{mark}] {name} · {detail}");
        }
    }
    if let Some(missing) = report.get("optional_missing").and_then(Value::as_array) {
        for name in missing.iter().filter_map(Value::as_str) {
            println!("[선택 모델 없음] {name}");
        }
    }
    if report.get("state").and_then(Value::as_str) == Some("ready") {
        println!("준비 완료 · R3 GPU 분석을 확인했습니다. 선택 모델은 위의 검사 내역을 확인하세요.");
        Ok(())
    } else {
        Err(SessionError::not_ready("위의 실패 항목을 해결한 뒤 다시 진단하세요."))
    }
}

impl GpuTraining {
    pub fn diagnostic_status(&self) -> Value {
        self.diagnostic.lock().unwrap_or_else(|e| e.into_inner())
            .clone().unwrap_or_else(|| state("idle"))
    }

    // The two pages share one check. A manual refresh never forks a duplicate worker.
    pub fn start_diagnostic(self: &Arc<Self>, refresh: bool) -> SessionResult<Value> {
        let mut slot = self.diagnostic.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(current) = slot.as_ref()
            && (!refresh || current.get("state").and_then(Value::as_str) == Some("checking"))
        {
            return Ok(current.clone());
        }
        let shared = Arc::clone(self);
        std::thread::Builder::new().name("environment-check".into()).spawn(move || {
            let report = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                let _gpu = shared.reserve_inference()?;
                run(false)
            }));
            let result = match report {
                Ok(Ok(value)) => value,
                Ok(Err(e)) => failed(&e.message),
                Err(_) => failed("진단이 중단되었습니다. 다시 검사하세요."),
            };
            *shared.diagnostic.lock().unwrap_or_else(|e| e.into_inner()) = Some(result);
        }).map_err(io_error)?;
        *slot = Some(state("checking"));
        Ok(state("checking"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn two_pages_share_diagnostics_and_refresh_during_check_is_idempotent() {
        let gpu = Arc::new(GpuTraining::default());
        assert_eq!(gpu.diagnostic_status().get("state").and_then(Value::as_str), Some("idle"));
        for (name, refresh) in [("checking", true), ("ready", false), ("error", false)] {
            *gpu.diagnostic.lock().unwrap() = Some(state(name));
            let report = gpu.start_diagnostic(refresh).unwrap();
            assert_eq!(report.get("state").and_then(Value::as_str), Some(name));
        }
    }
}
