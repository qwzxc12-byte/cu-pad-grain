//! A held-out comparison is separate from the current training job and never changes analysis settings.
use super::*;

fn bad() -> SessionError {
    SessionError::bad_request("최종 평가 자료와 두 가중치의 형식 및 크기를 확인하세요.")
}

fn take_part<'a>(body: &mut &'a [u8], size: &Value) -> SessionResult<&'a [u8]> {
    let len = size.as_u64().and_then(|n| usize::try_from(n).ok())
        .filter(|&n| n > 0 && n <= body.len()).ok_or_else(bad)?;
    let (part, rest) = body.split_at(len);
    *body = rest;
    Ok(part)
}

enum ModelSource<'a> {
    Catalog(String),
    Training(String),
    File(String, &'a [u8]),
}

fn model_source<'a>(spec: &Value, payload: &mut &'a [u8]) -> SessionResult<ModelSource<'a>> {
    let text = |k| spec.get(k).and_then(Value::as_str)
        .filter(|s| !s.is_empty() && s.len() <= 1024 && !s.chars().any(char::is_control))
        .map(str::to_owned).ok_or_else(bad);
    match spec.get("kind").and_then(Value::as_str) {
        Some("catalog") => Ok(ModelSource::Catalog(text("key")?)),
        Some("training") => Ok(ModelSource::Training(text("id")?)),
        Some("file") => {
            let name = text("name")?;
            if name.contains(['/', '\\', ':']) || !name.to_ascii_lowercase().ends_with(".pt") {
                return Err(bad());
            }
            Ok(ModelSource::File(name, take_part(payload, spec.get("size").ok_or_else(bad)?)?))
        }
        _ => Err(bad()),
    }
}

struct Inputs<'a> {
    pair: bool,
    dataset: bool,
    archives: Vec<&'a [u8]>,
    before: ModelSource<'a>,
    after: ModelSource<'a>,
}

fn parse(body: &[u8]) -> SessionResult<Inputs<'_>> {
    let prefix = body.get(..4).ok_or_else(bad)?;
    let n = u32::from_le_bytes(prefix.try_into().map_err(|_| bad())?) as usize;
    if !(1..=65536).contains(&n) || n > body.len()-4 { return Err(bad()); }
    let (raw, mut payload) = body[4..].split_at(n);
    let header = Value::parse(std::str::from_utf8(raw).map_err(|_| bad())?).map_err(|_| bad())?;
    let pair = match header.get("mode").and_then(Value::as_str) {
        Some("pair") => true, Some("s5") => false, _ => return Err(bad()),
    };
    let dataset = match header.get("source").and_then(Value::as_str) {
        Some("dataset") => true, Some("samples") => false, _ => return Err(bad()),
    };
    let sizes = header.get("sizes").and_then(Value::as_array)
        .filter(|s| (1..=500).contains(&s.len()) && (!dataset || s.len() == 1)).ok_or_else(bad)?;
    let mut archives = Vec::with_capacity(sizes.len());
    for size in sizes {
        let part = take_part(&mut payload, size)?;
        if !part.starts_with(b"PK\x03\x04") { return Err(bad()); }
        archives.push(part);
    }
    let before = model_source(header.get("before").ok_or_else(bad)?, &mut payload)?;
    let after = model_source(header.get("after").ok_or_else(bad)?, &mut payload)?;
    if !payload.is_empty() { return Err(bad()); }
    Ok(Inputs { pair, dataset, archives, before, after })
}

pub(super) struct Evaluation {
    child: Child,
    dir: PathBuf,
    inputs: Option<Scratch>,
    models: Option<[CheckpointCopy; 2]>,
}

impl Evaluation {
    fn state(&mut self) -> SessionResult<&'static str> {
        let Some(exit) = self.child.try_wait().map_err(io_error)? else { return Ok("running"); };
        self.inputs = None;
        if exit.success() && self.dir.join("report/comparison.json").is_file()
            && self.dir.join("report/report.zip").is_file() {
            return Ok("done");
        }
        self.models = None;
        Ok("failed")
    }

    fn id(&self) -> &str {
        self.dir.file_name().and_then(|s| s.to_str()).unwrap_or_default()
    }
}

/// 화면과 명령줄 모두 이 실행 파일을 만들 때 검증한 평가 코드를 사용한다.
pub(super) fn prepare_worker() -> SessionResult<Scratch> {
    let work = Scratch::new()?;
    write_modules(&work.dir)?;
    write_pair_modules(&work.dir)?;
    for (name, code) in [
        ("company_compare.py", include_str!("../../../../tools/company_compare.py")),
        ("grain_assessment.py", include_str!("../../../../tools/grain_assessment.py")),
        ("grain_assessment_report.py", include_str!("../../../../tools/grain_assessment_report.py")),
    ] {
        fs::write(work.dir.join(name), code).map_err(io_error)?;
    }
    Ok(work)
}

impl GpuTraining {
    fn evaluation_slot(&self) -> MutexGuard<'_, Option<Evaluation>> {
        self.evaluation.lock().unwrap_or_else(|e| e.into_inner())
    }

    pub(super) fn check_evaluation_idle(&self) -> SessionResult<()> {
        if let Some(job) = self.evaluation_slot().as_mut() && job.state()? == "running" {
            return Err(SessionError::not_ready("최종 평가가 끝난 뒤 다시 시도하세요."));
        }
        Ok(())
    }

    // Snapshots stay available for explicit backup. The uploaded dataset and Python worker
    // are in a separate scratch directory released on completion.
    fn snapshot(&self, source: ModelSource<'_>) -> SessionResult<(String, CheckpointCopy)> {
        match source {
            ModelSource::Catalog(key) => {
                let copy = CheckpointCopy::copy_from(&catalog_path(&key)?)?;
                Ok((key, copy))
            }
            ModelSource::Training(id) => {
                if let Some(job) = self.job_slot().as_mut()
                    && job.dir.file_name().and_then(|s| s.to_str()) == Some(&id)
                    && job.state()? == "done" {
                    let copy = CheckpointCopy::copy_from(&job.dir.join("unet.pt"))?;
                    return Ok((format!("학습 결과 {id} · unet.pt"), copy));
                }
                Err(SessionError::not_ready("학습 결과가 바뀌었습니다. 가중치를 다시 선택하세요."))
            }
            ModelSource::File(name, data) => {
                let work = Scratch::new()?;
                fs::write(work.dir.join("model.pt"), data).map_err(io_error)?;
                Ok((name, CheckpointCopy::open(work)?))
            }
        }
    }

    pub fn start_evaluation(&self, body: &[u8]) -> SessionResult<Value> {
        let input = parse(body)?;
        // Hold the inference lock until the running job is visible to training and analysis.
        let _gpu = match self.inference.try_lock() {
            Ok(guard) => guard,
            Err(TryLockError::Poisoned(e)) => e.into_inner(),
            Err(TryLockError::WouldBlock) => return Err(SessionError::not_ready(
                "AI 환경 진단 또는 분석이 끝난 뒤 최종 평가를 시작하세요.")),
        };
        if let Some(job) = self.job_slot().as_mut() && job.state()? == "running" {
            return Err(SessionError::not_ready("GPU 학습이 끝난 뒤 최종 평가를 시작하세요."));
        }
        self.check_evaluation_idle()?;
        let (python, runner) = runtime(&app_dir()?)?;
        let (before_name, before) = self.snapshot(input.before)?;
        let (after_name, after) = self.snapshot(input.after)?;
        let work = prepare_worker()?;
        let dataset = if input.dataset {
            let path = work.dir.join("selected.zip");
            fs::write(&path, input.archives[0]).map_err(io_error)?;
            path
        } else {
            for (i, bytes) in input.archives.iter().enumerate() {
                fs::write(work.dir.join(format!("input-{i:04}.zip")), bytes).map_err(io_error)?;
            }
            work.dir.clone()
        };
        let history = user_data_dir().join("evaluation-runs");
        let dir = unique_dir(&history)?;
        let log = File::create(dir.join("evaluation.log")).map_err(io_error)?;
        let mut command = Command::new(python);
        command.args(["-I", "-B", "-X", "utf8", "-u"]).arg(work.dir.join("company_compare.py"))
            .arg("--runner").arg(runner).arg("--dataset").arg(dataset)
            .arg("--before").arg(before.path()).arg(format!("--before-name={before_name}"))
            .arg("--after").arg(after.path()).arg(format!("--after-name={after_name}"))
            .arg("--mode").arg(if input.pair { "pair" } else { "s5" })
            .arg("--history").arg(history).arg("--output").arg(dir.join("report"))
            .args(["--device", "cuda", "--report-zip", "--watch-parent"]).current_dir(&work.dir)
            .stdin(Stdio::piped()).stderr(Stdio::from(log.try_clone().map_err(io_error)?)).stdout(log);
        #[cfg(windows)] {
            use std::os::windows::process::CommandExt;
            command.creation_flags(0x08000000);
        }
        let child = command.spawn().map_err(io_error)?;
        let job = Evaluation { child, dir, inputs: Some(work), models: Some([before, after]) };
        let started = Obj::new().put("id", job.id()).put("state", "running").build();
        *self.evaluation_slot() = Some(job);
        Ok(started)
    }

    pub fn evaluation_status(&self) -> SessionResult<Value> {
        let mut slot = self.evaluation_slot();
        let Some(job) = slot.as_mut() else { return Ok(Obj::new().put("state", "idle").build()) };
        let state = job.state()?;
        let mut status = Obj::new().put("id", job.id()).put("state", state)
            .put("log", log_tail(&job.dir.join("evaluation.log"))?);
        if state == "done" {
            let folder = job.dir.join("report");
            let json = fs::read_to_string(folder.join("comparison.json")).map_err(io_error)?;
            let result = Value::parse(&json).map_err(|e| SessionError::storage(e.to_string()))?;
            status.set("dir", folder.to_string_lossy()).set("result", result);
        }
        Ok(status.build())
    }

    pub fn evaluation_file(&self, id: Option<&str>, kind: &str, index: Option<&str>) -> SessionResult<Vec<u8>> {
        let mut slot = self.evaluation_slot();
        let Some(job) = slot.as_mut() else { return Err(bad()) };
        if Some(job.id()) != id || job.state()? != "done" {
            return Err(SessionError::not_ready("현재 완료한 최종 평가의 결과만 열 수 있습니다."));
        }
        let folder = job.dir.join("report");
        let path = match kind {
            "report" => folder.join("report.zip"),
            "before" | "after" => job.models.as_ref().ok_or_else(bad)?[usize::from(kind == "after")].path(),
            "overlays" | "errors" | "weak" => {
                let i = index.and_then(|n| n.parse::<u32>().ok()).filter(|n| (1..=500).contains(n)).ok_or_else(bad)?;
                folder.join(kind).join(format!("field-{i:04}.png"))
            }
            _ => return Err(bad()),
        };
        if !path.is_file() { return Err(bad()); }
        fs::read(path).map_err(io_error)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const HEADER: &str = r#"{"mode":"pair","source":"dataset","sizes":[4],"before":{"kind":"catalog","key":"r3-ds384.pt"},"after":{"kind":"file","name":"시험.pt","size":3}}"#;
    const DATA: &[u8] = b"PK\x03\x04abc";

    fn framed(header: &str, bytes: &[u8]) -> Vec<u8> {
        let mut v = (header.len() as u32).to_le_bytes().to_vec();
        v.extend_from_slice(header.as_bytes());
        v.extend_from_slice(bytes);
        v
    }

    #[test]
    fn exact_sizes_and_two_uploads() {
        let request = framed(HEADER, DATA);
        let cmp = parse(&request).unwrap();
        assert!(cmp.pair && cmp.dataset && cmp.archives == [&DATA[..4]]);
        assert!(matches!(cmp.before, ModelSource::Catalog(ref k) if k == "r3-ds384.pt"));
        assert!(matches!(cmp.after, ModelSource::File(ref n, b"abc") if n == "시험.pt"));
        let header = HEADER.replace("pair","s5")
            .replace(r#""kind":"catalog","key":"r3-ds384.pt""#,r#""kind":"file","name":"A.pt","size":2"#);
        let request = framed(&header, b"PK\x03\x04aaabc");
        let cmp = parse(&request).unwrap();
        assert!(!cmp.pair);
        assert!(matches!(cmp.before, ModelSource::File(_, b"aa")));
        assert!(matches!(cmp.after, ModelSource::File(_, b"abc")));
    }

    #[test]
    fn rejects_missing_or_ambiguous_parts() {
        for header in [
            HEADER.replace("pair", "unknown"),
            HEADER.replace("시험.pt", "../model.pt"),
            HEADER.replace("시험.pt", "model.bin"),
            HEADER.replace("[4]", "[3]"),
            HEADER.replace("[4]", "[4,4]"),
            HEADER.replace(":3}", ":3.2}"),
            HEADER.replace(":3}", ":4}"),
            HEADER.replace(":3}", ":0}"),
        ] {
            assert!(parse(&framed(&header,DATA)).is_err(),"{header}");
        }
        assert!(parse(&framed(HEADER,b"PK\x03\x04abcd")).is_err());
        assert!(parse(&[0xff;4]).is_err());
        assert!(parse(&[]).is_err());
    }

    #[test]
    fn evaluation_cannot_use_a_missing_training_run() {
        let gpu = GpuTraining::default();
        assert!(gpu.snapshot(ModelSource::Training("missing".to_string())).is_err());
        assert!(gpu.evaluation_file(None, "before",None).is_err());
        assert!(gpu.check_evaluation_idle().is_ok());
        let idle = gpu.evaluation_status().unwrap();
        assert_eq!(idle.get("state").and_then(Value::as_str),Some("idle"));
    }
}
