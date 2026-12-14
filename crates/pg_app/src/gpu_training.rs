//! Launches the local CUDA training worker and retains its results outside the analysis session.
use std::ffi::OsString;
use std::fs::{self, File};
use std::io::{Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::{Arc, Mutex, MutexGuard, TryLockError};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use pg_base::{Obj, Value};
use pg_session::{EdgeMethod, SessionError, SessionResult};
use pg_session::session::{BoundaryCheckpoint, CheckpointDetector};

const WORKER: &str = include_str!("../../../tools/grain_nn.py");
const R3_FILE: &str = "r3-ds384.pt";
const R3_SHA: &str = "8fd592b7127aec6eb057455bf4aad46b26ccfa147d7171175f87704993e8db9f";
const FINAL_FILE: &str = "cu-grain-0.4.33-final.pt";
const FINAL_SHA: &str = include_str!("../../../models/cu-0.4.33/final.sha256");
mod diagnostics;
mod evaluation;

fn io_error(e: std::io::Error) -> SessionError { SessionError::storage(e.to_string()) }

fn app_dir() -> SessionResult<PathBuf> {
    std::env::current_exe().map_err(io_error)?.parent().map(Path::to_owned)
        .ok_or_else(|| SessionError::storage("실행 파일 폴더를 찾을 수 없습니다."))
}

fn project(dir: &Path) -> Option<&Path> {
    dir.ancestors().find(|p| p.join("tools/grain_nn.py").is_file() && p.join("crates/pg_app").is_dir())
}

fn sample_dataset(dir: &Path) -> Option<PathBuf> {
    project(dir).map(|p| p.join("target/grain-nn-synthetic-balanced/manifest.json")).filter(|p| p.is_file())
}

fn public_cu(dir: &Path) -> Option<PathBuf> {
    let file = dir.join(concat!("Cu-grain-real-boundaries-", env!("CARGO_PKG_VERSION"), ".zip"));
    file.is_file().then_some(file)
}

fn python_path(dir: &Path) -> SessionResult<PathBuf> {
    let root = project(dir);
    let python = if let Some(path) = std::env::var_os("CU_GRAIN_PYTHON") {
        Some(PathBuf::from(path)).filter(|p| p.is_absolute() && p.is_file())
    } else {
        let env_python = std::env::var_os("VIRTUAL_ENV").map(|p| PathBuf::from(p).join("Scripts/python.exe"));
        [Some(dir.join("python-env/Scripts/python.exe")),root.map(|p| p.join("target/grain-nn-venv/Scripts/python.exe")),env_python]
            .into_iter().flatten().find(|p| p.is_absolute() && p.is_file())
            .or_else(|| std::env::var_os("PATH").and_then(|paths| std::env::split_paths(&paths)
                .filter(|p| p.is_absolute() && !p.ends_with("WindowsApps")).map(|p| p.join("python.exe")).find(|p| p.is_file())))
    }.ok_or_else(|| SessionError::not_ready("PyTorch가 설치된 로컬 Python 실행 파일 경로를 CU_GRAIN_PYTHON에 설정하세요."))?;
    Ok(python)
}

fn preprocess_path(dir: &Path) -> PathBuf {
    let root = project(dir);
    let prep = dir.join(concat!("cu-grain-preprocess-",env!("CARGO_PKG_VERSION"),".exe"));
    if prep.is_file() { return prep; }
    root.map(|p| p.join("target/agent-grain-nn/release/examples/grain_nn.exe")).filter(|p| p.is_file()).unwrap_or(prep)
}

fn runtime(dir: &Path) -> SessionResult<(PathBuf,PathBuf)> {
    let python = python_path(dir)?;
    let runner = preprocess_path(dir);
    if !runner.is_file() {
        return Err(SessionError::not_ready("전처리 실행 파일을 분석기와 같은 폴더에 두세요."));
    }
    Ok((python,runner))
}

fn user_data_dir() -> PathBuf {
    std::env::var_os("LOCALAPPDATA").map(PathBuf::from).unwrap_or_else(std::env::temp_dir)
        .join("CuPadGrain")
}

fn unique_dir(parent: &Path) -> SessionResult<PathBuf> {
    fs::create_dir_all(parent).map_err(io_error)?;
    let time = SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default().as_millis();
    for seq in 0..100 {
        let path = parent.join(format!("{time}-{}-{seq}",std::process::id()));
        match fs::create_dir(&path) {
            Ok(()) => return Ok(path),
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(io_error(e)),
        }
    }
    Err(SessionError::storage("새 작업 폴더를 만들 수 없습니다."))
}

/// Training results stay here after the program ends. Each folder holds inputs.json.
fn run_dir() -> SessionResult<PathBuf> {
    unique_dir(&user_data_dir().join("training-runs"))
}

/// File a scratch folder's owner keeps open for its whole lifetime.
const IN_USE: &str = ".in-use";
/// A scratch folder without its in-use file is half-created or comes from an older build.
const UNMARKED_SCRATCH_AGE: Duration = Duration::from_secs(60 * 60);
/// Versions up to 0.4.23 kept inference copies in training-runs. They never hold inputs.json.
const LEGACY_SCRATCH_AGE: Duration = Duration::from_secs(24 * 60 * 60);

/// Opens `path` for writing without sharing, so another open fails while this handle lives (Windows).
fn open_exclusive(path: &Path, create: bool) -> std::io::Result<File> {
    let mut options = fs::OpenOptions::new();
    options.write(true).create(create);
    #[cfg(windows)] {
        use std::os::windows::fs::OpenOptionsExt;
        options.share_mode(0);
    }
    options.open(path)
}

fn older_than(path: &Path, age: Duration) -> bool {
    fs::metadata(path).and_then(|m| m.modified()).ok()
        .and_then(|time| time.elapsed().ok())
        .is_some_and(|elapsed| elapsed > age)
}

/// Removes work folders left behind by processes that ended without cleanup.
///
/// Closing the console window ends the program without running destructors, which used to leave a
/// 260 MB checkpoint copy per session. A running process keeps its in-use file open, so its folders stay.
pub fn remove_stale_scratch() {
    if !cfg!(windows) {
        return;
    }
    if let Ok(entries) = fs::read_dir(user_data_dir().join("scratch")) {
        for dir in entries.flatten().map(|entry| entry.path()) {
            let stale = match open_exclusive(&dir.join(IN_USE), false) {
                Ok(_) => true,
                Err(e) => e.kind() == std::io::ErrorKind::NotFound && older_than(&dir, UNMARKED_SCRATCH_AGE),
            };
            if stale {
                let _ = fs::remove_dir_all(&dir);
            }
        }
    }
    if let Ok(entries) = fs::read_dir(user_data_dir().join("training-runs")) {
        for dir in entries.flatten().map(|entry| entry.path()) {
            if dir.is_dir() && !dir.join("inputs.json").exists() && older_than(&dir, LEGACY_SCRATCH_AGE) {
                let _ = fs::remove_dir_all(&dir);
            }
        }
    }
}

struct Job {
    child: Child,
    dir: PathBuf,
    checkpoint: Option<String>,
    initial_model: Option<CheckpointCopy>,
}

fn weights(dir: &Path) -> SessionResult<(PathBuf,PathBuf)> {
    let mut folder = dir.join("cu-ds-model");
    if !folder.exists() && let Some(root) = project(dir) {
        folder = root.join("dist/cu-ds-model");
    }
    let base = folder.join("DS.pt");
    let head = folder.join("best-head.pt");
    if !base.is_file() || !head.is_file() {
        return Err(SessionError::not_ready("실행 파일 옆 cu-ds-model 폴더에 DS.pt와 best-head.pt가 필요합니다."));
    }
    Ok((base,head))
}

fn checkpoint_dir() -> SessionResult<PathBuf> {
    let dir = app_dir()?;
    let packaged = dir.join("cu-ds-model/checkpoints");
    if !packaged.is_dir() && let Some(root) = project(&dir) {
        return Ok(root.join("dist/cu-ds-model/checkpoints"));
    }
    Ok(packaged)
}

fn checkpoint_catalog() -> std::collections::BTreeMap<String, PathBuf> {
    let mut entries = std::collections::BTreeMap::new();
    let library = user_data_dir().join("checkpoints");
    // Use a versioned folder outside the shared R3 catalog. A previous release
    // must never advertise an incompatible checkpoint as a local R3 file.
    if let Some(path) = checkpoint_dir().ok().and_then(|dir| {
        dir.parent()?.parent().map(|dist| dist.join("cu-0.4.33").join(FINAL_FILE))
    }).filter(|file| file.is_file()) {
        entries.insert(FINAL_FILE.to_owned(), path);
    }
    for (prefix, folder) in [("", checkpoint_dir().ok()), ("local/", Some(library))] {
        let Some(files) = folder.and_then(|dir| fs::read_dir(dir).ok()) else { continue };
        for item in files.flatten().filter(|e| e.file_type().is_ok_and(|t| t.is_file())) {
            if let Ok(name) = item.file_name().into_string()
                && name.to_ascii_lowercase().ends_with(".pt")
                && !name.eq_ignore_ascii_case(FINAL_FILE)
            {
                entries.insert(format!("{prefix}{name}"), item.path());
            }
        }
    }
    entries
}

pub fn checkpoint_files() -> Vec<String> {
    checkpoint_catalog().into_keys().collect()
}

fn catalog_path(key: &str) -> SessionResult<PathBuf> {
    checkpoint_catalog().remove(key)
        .ok_or_else(|| SessionError::bad_request(format!("목록에서 가중치 {key}을(를) 찾을 수 없습니다.")))
}

struct DsRuntime {
    python: PathBuf,
    weights: Option<(PathBuf, PathBuf)>,
}

fn ds_runtime(method: EdgeMethod) -> SessionResult<DsRuntime> {
    let dir = app_dir()?;
    let python = python_path(&dir)?;
    let weights = match method {
        EdgeMethod::DsUnetInitial | EdgeMethod::DsCheckpoint => None,
        EdgeMethod::DsUnetAdapted => Some(weights(&dir)?),
        _ => return Err(SessionError::bad_request("DS U-Net 가중치를 선택하세요.")),
    };
    Ok(DsRuntime { python, weights })
}

pub fn check_edge_method(method: EdgeMethod) -> SessionResult<()> {
    if matches!(method, EdgeMethod::DsUnetInitial | EdgeMethod::DsUnetAdapted) {
        ds_runtime(method)?;
    }
    Ok(())
}

fn write_modules(dir: &Path) -> SessionResult<()> {
    fs::create_dir_all(dir.join("label192")).map_err(io_error)?;
    for (name,source) in [
        ("grain_nn.py",WORKER),
        ("grain_links.py", include_str!("../../../tools/grain_links.py")),
        ("grain_cu.py", include_str!("../../../tools/grain_cu.py")),
        ("grain_contours.py", include_str!("../../../tools/grain_contours.py")),
        ("cu_affinity.py", include_str!("../../../tools/cu_affinity.py")),
        ("grain_splits.py", include_str!("../../../tools/grain_splits.py")),
        ("grain_public_splits.json", include_str!("../../../tools/grain_public_splits.json")),
        ("label192/arch192.py",include_str!("../../../tools/label192/arch192.py")),
        ("grain_annotation.py",include_str!("../../../tools/grain_annotation.py")),
        ("grain_s4_candidates.py",include_str!("../../../tools/grain_s4_candidates.py")),
        ("grain_zpr19.py",include_str!("../../../tools/grain_zpr19.py")),
        ("grain_finetune_s4.py",include_str!("../../../tools/grain_finetune_s4.py")),
    ] { fs::write(dir.join(name),source).map_err(io_error)?; }
    Ok(())
}

fn write_pair_modules(dir: &Path) -> SessionResult<PathBuf> {
    let package = dir.join("r3_pair");
    fs::create_dir_all(&package).map_err(io_error)?;
    for (name, source) in [
        ("__init__.py", include_str!("../../../tools/r3_pair/__init__.py")),
        ("detect.py", include_str!("../../../tools/r3_pair/detect.py")),
        ("model.py", include_str!("../../../tools/r3_pair/model.py")),
        ("graph.py", include_str!("../../../tools/r3_pair/graph.py")),
        ("regions.py", include_str!("../../../tools/r3_pair/regions.py")),
        ("pair-lr-ds-fold0.json", include_str!("../../../tools/r3_pair/pair-lr-ds-fold0.json")),
    ] {
        fs::write(package.join(name), source).map_err(io_error)?;
    }
    Ok(package.join("detect.py"))
}

#[test]
fn default_r3_is_the_checkpoint_used_for_pair_calibration() {
    let model = Value::parse(include_str!("../../../tools/r3_pair/pair-lr-ds-fold0.json")).unwrap();
    assert_eq!(
        model.get("cnn").unwrap().get("phase6_checkpoint_sha256").and_then(Value::as_str),
        Some(R3_SHA)
    );
    assert_eq!(model.get("pair_threshold").and_then(Value::as_f64), Some(0.4));
}

fn verify_pair_checkpoint(dir: &Path) -> SessionResult<()> {
    let flag = fs::read(dir.join("pair_compatible.txt")).map_err(io_error)?;
    if flag != b"1" {
        return Err(SessionError::bad_request("R3 DS 배포 가중치 또는 해당 모델에서 이어 학습한 DS 후보를 선택하세요."));
    }
    Ok(())
}

fn training_command(
    python: &Path, runner: &Path, output: &Path, epochs: u64, batch: u64,
    model: Option<&(PathBuf, PathBuf)>,
) -> SessionResult<Command> {
    write_modules(output)?;
    write_pair_modules(output)?;
    let mut cmd = Command::new(python);
    cmd.args(["-E", "-P", "-X", "utf8", "-u"]).arg(output.join("grain_nn.py")).arg("window")
        .arg("--dataset").arg(output.join("inputs.json")).arg("--run").arg(output)
        .arg("--runner").arg(runner).arg("--epochs").arg(epochs.to_string())
        .arg("--batch").arg(batch.to_string()).arg("--watch-parent")
        .current_dir(output).stdin(Stdio::piped());
    if let Some((base, head)) = model {
        cmd.arg("--ds-base").arg(base).arg("--ds-head").arg(head);
    }
    Ok(cmd)
}

/// Foreground entry point used by the portable Windows launcher.
pub fn training_cli(args: &[OsString]) -> SessionResult<()> {
    const USAGE: &str = "check  · Python, GPU, 전처리 실행 파일과 가중치 점검\nrun \"데이터셋.zip 또는 manifest.json\" [--epochs 12] [--batch 4] [--checkpoint MODEL.pt] [--existing-dataset 기존학습.zip]  · DS / ConvNeXt 재학습\ncompare --dataset DATASET --before BASE.pt --after MODEL.pt --mode pair|s5 --output DIR  · 회사 검증 데이터에서 비교";
    let bad = || SessionError::bad_request(USAGE);
    match args.first().and_then(|s| s.to_str()) {
        None | Some("help" | "--help" | "-h") => { println!("{USAGE}"); Ok(()) }
        Some("compare") => {
            let dir = app_dir()?;
            let (python, runner) = runtime(&dir)?;
            let script = dir.join("tools/company_compare.py");
            let script = if script.is_file() { script } else {
                project(&dir).map(|root| root.join("tools/company_compare.py")).filter(|path| path.is_file())
                    .ok_or_else(|| SessionError::not_ready("실행 파일 옆 tools/company_compare.py를 찾을 수 없습니다."))?
            };
            let status = Command::new(python).args(["-E", "-X", "utf8", "-u"]).arg(script)
                .args(&args[1..]).arg("--runner").arg(runner).status().map_err(io_error)?;
            if !status.success() {
                return Err(SessionError::bad_request(format!("회사 데이터 비교가 실패했습니다 ({status}).")));
            }
            Ok(())
        }
        Some("check") if args.len() == 1 => diagnostics::check_cli(),
        Some("run") if args.len() >= 2 => {
            let input = Path::new(&args[1]).canonicalize().map_err(io_error)?;
            let ext = input.extension().and_then(|s| s.to_str()).unwrap_or("");
            if !input.is_file() { return Err(bad()); }
            let path = input.to_str().ok_or_else(bad)?;
            let mut request = if ext.eq_ignore_ascii_case("json") {
                Obj::new().put("manifest", path)
            } else if ext.eq_ignore_ascii_case("zip") {
                Obj::new().put("archive", path)
            } else { return Err(bad()); };
            let mut epochs = None;
            let mut batch = None;
            let mut checkpoint = None;
            let mut existing = None;
            for pair in args[2..].chunks(2) {
                if pair[0] == "--checkpoint" {
                    let arg = pair.get(1).ok_or_else(bad)?;
                    let path = Path::new(arg);
                    let (key, path) = if path.is_file() {
                        let path = path.canonicalize().map_err(io_error)?;
                        let key = checkpoint_catalog().into_iter().find(|(_, src)| src.canonicalize().ok().as_ref() == Some(&path))
                            .map(|(key, _)| key).unwrap_or_else(|| path.file_name().unwrap_or_default().to_string_lossy().into_owned());
                        (key, path)
                    } else {
                        let key = arg.to_str().ok_or_else(bad)?;
                        (key.to_owned(), catalog_path(key)?)
                    };
                    if checkpoint.replace(path).is_some() { return Err(bad()); }
                    request.set("checkpoint", key);
                    continue;
                }
                if pair[0] == "--existing-dataset" {
                    let path = Path::new(pair.get(1).ok_or_else(bad)?).canonicalize().map_err(io_error)?;
                    if !path.is_file() || existing.replace(path).is_some() { return Err(bad()); }
                    continue;
                }
                let (slot, max) = match pair[0].to_str() {
                    Some("--epochs") => (&mut epochs, 1000),
                    Some("--batch") => (&mut batch, 4),
                    _ => return Err(bad()),
                };
                let n = pair.get(1).and_then(|s| s.to_str()).and_then(|s| s.parse::<u64>().ok())
                    .filter(|n| (1..=max).contains(n)).ok_or_else(bad)?;
                if slot.replace(n).is_some() { return Err(bad()); }
            }
            let dir = app_dir()?;
            let (python, runner) = runtime(&dir)?;
            let model = if checkpoint.is_none() { Some(weights(&dir)?) } else { None };
            let initial_model = checkpoint.as_deref().map(CheckpointCopy::copy_from).transpose()?;
            let output = run_dir()?;
            println!("학습 결과 폴더 · {}", output.display());
            fs::write(output.join("inputs.json"), request.build().to_json()).map_err(io_error)?;
            let mut cmd = training_command(&python, &runner, &output, epochs.unwrap_or(12),
                batch.unwrap_or(4), model.as_ref())?;
            if let Some(copy) = &initial_model { cmd.arg("--ds-checkpoint").arg(copy.path()); }
            // 기존 학습 데이터 ZIP은 훈련에만 섞고, 검증은 DATASET의 tune 샘플로만 한다.
            if let Some(path) = existing { cmd.arg("--existing-dataset").arg(path); }
            let mut child = cmd.spawn().map_err(io_error)?;
            // Child::wait closes its own stdin. Retain the writer until the worker exits.
            let _parent_pipe = child.stdin.take();
            if !child.wait().map_err(io_error)?.success() {
                return Err(SessionError::not_ready("학습이 중단됐습니다. 위 오류와 결과 폴더를 확인하세요."));
            }
            println!("학습 완료 · {}", output.join("unet.pt").display());
            Ok(())
        }
        _ => Err(bad()),
    }
}

/// Private work folder deleted on drop. Its open in-use file marks the owner as alive for
/// [`remove_stale_scratch`] in later runs.
struct Scratch {
    dir: PathBuf,
    in_use: Option<File>,
}

impl Scratch {
    fn new() -> SessionResult<Self> {
        let dir = unique_dir(&user_data_dir().join("scratch"))?;
        let in_use = open_exclusive(&dir.join(IN_USE), true).map_err(io_error)?;
        Ok(Scratch { dir, in_use: Some(in_use) })
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        // Close the unshared handle first. Windows refuses to delete a file that is open without sharing.
        drop(self.in_use.take());
        let _ = fs::remove_dir_all(&self.dir);
    }
}

/// A private snapshot held for the lifetime of its consumer. On Windows the open
/// read handle also excludes writers and deletion while Python is using the file.
struct CheckpointCopy {
    _reader: File,
    work: Scratch,
}

impl CheckpointCopy {
    fn copy_from(source: &Path) -> SessionResult<Self> {
        if !source.extension().is_some_and(|ext| ext.eq_ignore_ascii_case("pt")) {
            return Err(SessionError::bad_request("전체 가중치 파일(.pt)을 선택하세요."));
        }
        let mut input = Self::reader(source)?;
        let meta = input.metadata().map_err(io_error)?;
        if !meta.is_file() || meta.len() == 0 {
            return Err(SessionError::bad_request("내용이 있는 전체 가중치 파일(.pt)을 선택하세요."));
        }
        // 기준 파일은 해시와 함께 크기도 고정돼 있다. 잘못된 대용량 파일을 읽기 전에 거른다.
        let r3 = source.file_name().is_some_and(|name| name.eq_ignore_ascii_case(R3_FILE));
        if r3 && meta.len() != 260_604_323 {
            return Err(SessionError::bad_request("R3 DS 기본 모델의 크기가 다릅니다. 배포본의 r3-ds384.pt를 복원하세요."));
        }
        let work = Scratch::new()?;
        let mut output = File::create(work.dir.join("model.pt")).map_err(io_error)?;
        if std::io::copy(&mut input, &mut output).map_err(io_error)? != meta.len() {
            return Err(SessionError::bad_request("가중치를 복사하는 동안 파일 크기가 바뀌었습니다."));
        }
        drop(output);
        let copy = Self::open(work)?;
        let expected = if r3 {
            Some((R3_SHA, "R3 DS 기본 모델의 SHA-256이 다릅니다. 배포본의 r3-ds384.pt를 복원하세요."))
        } else if source.file_name().is_some_and(|name| name.eq_ignore_ascii_case(FINAL_FILE)) {
            Some((FINAL_SHA.trim(), "0.4.33 최종 모델의 SHA-256이 다릅니다. 배포본의 cu-0.4.33 폴더에서 원본을 복원하세요."))
        } else {
            None
        };
        if let Some((sha256, message)) = expected
            && pg_input::sha256_hex(&fs::read(copy.path()).map_err(io_error)?) != sha256
        {
            return Err(SessionError::bad_request(message));
        }
        Ok(copy)
    }

    fn reader(path: &Path) -> SessionResult<File> {
        let mut options = fs::OpenOptions::new();
        options.read(true);
        #[cfg(windows)] {
            use std::os::windows::fs::OpenOptionsExt;
            options.share_mode(1); // FILE_SHARE_READ
        }
        options.open(path).map_err(io_error)
    }

    fn open(work: Scratch) -> SessionResult<Self> {
        let reader = Self::reader(&work.dir.join("model.pt"))?;
        Ok(Self { _reader: reader, work })
    }

    fn path(&self) -> PathBuf {
        self.work.dir.join("model.pt")
    }
}

// 연구에서 고정한 추론 모듈은 그대로 두고, 같은 Python 프로세스에서 먼저 CUDA를 검증한다.
// 단순 ZIP 처리와 가중치 형식 검사는 신경망을 실행하지 않으므로 대상에서 뺀다.
fn run_inference(python: PathBuf, script: &Path, args: &[&Path], work: &Path) -> SessionResult<()> {
    let launcher = work.join("grain_diagnostics.py");
    fs::write(&launcher, diagnostics::CHECKER).map_err(io_error)?;
    let mut argv = vec![Path::new("--inference"), script];
    argv.extend_from_slice(args);
    run_local(python, &launcher, &argv, work)
}

fn run_local(python: PathBuf, script: &Path, args: &[&Path], work: &Path) -> SessionResult<()> {
    let mut command = Command::new(python);
    command.args(["-E","-P","-X","utf8","-u"]).arg(script).args(args).current_dir(work).stdin(Stdio::null());
    #[cfg(windows)] {
        use std::os::windows::process::CommandExt;
        command.creation_flags(0x08000000);
    }
    let out = command.output().map_err(io_error)?;
    if !out.status.success() {
        let err = String::from_utf8_lossy(&out.stderr);
        return Err(SessionError::bad_request(format!("처리 실패 · {}",err.lines().last().unwrap_or("실행 환경을 확인하세요."))));
    }
    Ok(())
}

fn write_pgm(path: &Path, width: usize, height: usize, pixels: &[u8]) -> SessionResult<()> {
    if width == 0 || height == 0 || width.checked_mul(height) != Some(pixels.len()) {
        return Err(SessionError::bad_request("입력 영상 크기와 화소 수가 다릅니다."));
    }
    let mut file = File::create(path).map_err(io_error)?;
    write!(file, "P5\n{width} {height}\n255\n").map_err(io_error)?;
    file.write_all(pixels).map_err(io_error)
}

fn read_region_ids(path: &Path, count: usize) -> SessionResult<Vec<u32>> {
    let bad = || SessionError::bad_request("R3 영역 지도는 화소당 4바이트여야 합니다.");
    let size = count.checked_mul(4).ok_or_else(bad)?;
    let mut file = File::open(path).map_err(io_error)?;
    let meta = file.metadata().map_err(io_error)?;
    if !meta.is_file() || meta.len() != size as u64 { return Err(bad()); }
    // Decode in bounded chunks so a large field needs only one full label buffer.
    let mut ids = Vec::with_capacity(count);
    let mut block = [0u8; 16384];
    while ids.len() < count {
        let len = ((count - ids.len()) * 4).min(block.len());
        file.read_exact(&mut block[..len]).map_err(io_error)?;
        ids.extend(block[..len].as_chunks::<4>().0.iter().copied().map(u32::from_le_bytes));
    }
    if file.read(&mut block[..1]).map_err(io_error)? != 0 { return Err(bad()); }
    Ok(ids)
}

pub fn dataset_archive(mut bytes: &[u8]) -> SessionResult<Vec<u8>> {
    let work = Scratch::new()?;
    let bad = || SessionError::bad_request("샘플 ZIP 묶음의 크기가 잘못되었습니다.");
    let mut index = 0;
    while !bytes.is_empty() {
        let size = bytes.get(..4).and_then(|v| <[u8;4]>::try_from(v).ok()).map(u32::from_le_bytes).ok_or_else(bad)? as usize;
        if index>=500 || size == 0 || size > bytes.len()-4 { return Err(bad()); }
        fs::write(work.dir.join(format!("input-{index:04}.zip")),&bytes[4..4+size]).map_err(io_error)?;
        bytes = &bytes[4+size..]; index += 1;
    }
    let script = work.dir.join("dataset.py");
    fs::write(work.dir.join("grain_splits.py"), include_str!("../../../tools/grain_splits.py")).map_err(io_error)?;
    fs::write(&script,include_str!("../../../tools/grain_dataset_zip.py")).map_err(io_error)?;
    run_local(python_path(&app_dir()?)?,&script,&[&work.dir],&work.dir)?;
    fs::read(work.dir.join("dataset.zip")).map_err(io_error)
}

fn log_tail(path: &Path) -> SessionResult<String> {
    let mut log = File::open(path).map_err(io_error)?;
    let end = log.metadata().map_err(io_error)?.len();
    log.seek(SeekFrom::Start(end.saturating_sub(8192))).map_err(io_error)?;
    let mut bytes = Vec::new();
    log.take(8192).read_to_end(&mut bytes).map_err(io_error)?;
    Ok(String::from_utf8_lossy(&bytes).into_owned())
}

impl Job {
    fn state(&mut self) -> SessionResult<&'static str> {
        let Some(exit) = self.child.try_wait().map_err(io_error)? else { return Ok("running"); };
        self.initial_model = None;
        Ok(if exit.success() && self.dir.join("training-result.json").is_file() && self.dir.join("unet.pt").is_file() {
            "done"
        } else { "failed" })
    }
}

#[derive(Default)]
pub struct GpuTraining {
    job: Mutex<Option<Job>>,
    diagnostic: Mutex<Option<Value>>,
    evaluation: Mutex<Option<evaluation::Evaluation>>,
    /// Held for each DS U-Net inference. Status polling only takes `job` briefly, so it neither waits
    /// for inference nor makes an analysis fail.
    inference: Mutex<()>,
}

impl GpuTraining {
    /// 입력·학습 창을 열 때는 추론용 사본을 만들지 않는다. 첫 분석에서 원본의 전용 사본을 검증하고
    /// 두 CASE가 이를 공유한다. 실패는 저장하지 않아 파일을 복원한 뒤 다시 시도할 수 있다.
    pub(super) fn configure_analysis(self: &Arc<Self>, session: &mut pg_session::Session) {
        session.set_checkpoint_choices(checkpoint_files());
        let training = Arc::clone(self);
        let snapshot = Mutex::new(None::<Arc<CheckpointCopy>>);
        session.set_initial_pair_model(R3_FILE, R3_SHA, Arc::new(move |raw, contrast, roi| {
            let copy = {
                let mut slot = snapshot.lock().unwrap_or_else(|e| e.into_inner());
                if let Some(copy) = slot.as_ref() {
                    Arc::clone(copy)
                } else {
                    let source = catalog_path(R3_FILE).map_err(|_| {
                        "R3 DS 기본 모델이 없습니다. cu-ds-model/checkpoints/r3-ds384.pt를 복원하거나 다른 분석 방법을 선택하세요.".to_owned()
                    })?;
                    let copy = Arc::new(CheckpointCopy::copy_from(&source).map_err(|e| e.message)?);
                    *slot = Some(Arc::clone(&copy));
                    copy
                }
            };
            training.pair_regions((raw.w, raw.h), &raw.data, &contrast.data, &roi.data, &copy.path())
                .map_err(|e| e.message)
        }));
    }

    fn job_slot(&self) -> MutexGuard<'_, Option<Job>> {
        self.job.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Waits for earlier DS U-Net inference so analyses and CNN drafts take turns on the GPU.
    fn reserve_inference(&self) -> SessionResult<MutexGuard<'_, ()>> {
        let gpu = self.inference.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(training) = self.job_slot().as_mut() && training.state()? == "running" {
            return Err(SessionError::not_ready("학습이 끝난 뒤 DS U-Net을 실행하세요."));
        }
        self.check_evaluation_idle()?;
        Ok(gpu)
    }

    pub fn prepare_checkpoint(self: &Arc<Self>, name: &str, pair: bool) -> SessionResult<BoundaryCheckpoint<CheckpointDetector>> {
        let copy = CheckpointCopy::copy_from(&catalog_path(name)?)?;
        self.bind_checkpoint(copy, name, false, pair)
    }

    pub fn import_checkpoint(self: &Arc<Self>, name: &str, bytes: Vec<u8>, pair: bool) -> SessionResult<BoundaryCheckpoint<CheckpointDetector>> {
        if !name.to_ascii_lowercase().ends_with(".pt") || bytes.is_empty() {
            return Err(SessionError::bad_request("DS / ConvNeXt 전체 가중치(.pt)를 선택하세요."));
        }
        let snapshot = Scratch::new()?;
        fs::write(snapshot.dir.join("model.pt"), bytes).map_err(io_error)?;
        self.bind_checkpoint(CheckpointCopy::open(snapshot)?, name, true, pair)
    }

    fn bind_checkpoint(self: &Arc<Self>, copy: CheckpointCopy, name: &str, imported: bool, pair: bool) -> SessionResult<BoundaryCheckpoint<CheckpointDetector>> {
        let model = copy.path();
        let dir = &copy.work.dir;
        write_modules(dir)?;
        let python = python_path(&app_dir()?)?;
        run_local(python, &dir.join("grain_annotation.py"),
            &[Path::new("--inspect-checkpoint"), Path::new("--checkpoint"), &model, Path::new("--work"), dir], dir)?;
        let sha256 = fs::read_to_string(dir.join("sha256.txt")).map_err(io_error)?;
        if sha256.len() != 64 || !sha256.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b)) {
            return Err(SessionError::bad_request("가중치 SHA-256을 확인할 수 없습니다."));
        }
        if pair { verify_pair_checkpoint(dir)?; }
        let name = if imported {
            let stem = Path::new(name).file_stem().and_then(|s| s.to_str()).unwrap_or("model");
            let stem: String = stem.chars().take(64).map(|c| {
                if c.is_alphanumeric() || matches!(c, '-' | '_' | ' ') { c } else { '_' }
            }).collect();
            let filename = format!("{sha256}--{stem}.pt");
            let library = user_data_dir().join("checkpoints");
            fs::create_dir_all(&library).map_err(io_error)?;
            // Publish a complete independent copy. Windows readers keep using their own snapshot.
            let dest = library.join(&filename);
            if !dest.is_file() {
                let staged = dir.join("validated.pt");
                fs::copy(&model, &staged).map_err(io_error)?;
                if let Err(err) = fs::rename(&staged, &dest) && !dest.is_file() {
                    return Err(io_error(err));
                }
            }
            format!("local/{filename}")
        } else { name.to_owned() };
        let training = Arc::clone(self);
        let detector = if pair {
            CheckpointDetector::Pair(Arc::new(move |raw, contrast, roi| {
                training.pair_regions((raw.w, raw.h), &raw.data, &contrast.data, &roi.data, &copy.path())
                    .map_err(|err| err.message)
            }))
        } else {
            CheckpointDetector::Edges(Arc::new(move |method, image, roi, cutoff| {
                training.boundaries_with_model(method, (image.w, image.h), &image.data, &roi.data, cutoff,
                    Some(&copy.path())).map_err(|e| e.message)
            }))
        };
        Ok(BoundaryCheckpoint { name, sha256, detector })
    }

    pub fn boundaries(
        &self, method: EdgeMethod, (width, height): (usize, usize),
        contrast: &[u8], roi: &[u8], cutoff: f64,
    ) -> SessionResult<Vec<u8>> {
        self.boundaries_with_model(method, (width, height), contrast, roi, cutoff, None)
    }

    fn pair_regions(&self, (width, height): (usize, usize), raw: &[u8], contrast: &[u8],
        roi: &[u8], model: &Path) -> SessionResult<Vec<u32>> {
        if raw.len() != roi.len() || !roi.iter().any(|&v| v != 0) {
            return Err(SessionError::bad_request("R3 분석 영역 크기와 내용을 확인하세요."));
        }
        let _slot = self.reserve_inference()?;
        let work = Scratch::new()?;
        write_modules(&work.dir)?;
        let worker = write_pair_modules(&work.dir)?;
        write_pgm(&work.dir.join("image.pgm"), width, height, raw)?;
        write_pgm(&work.dir.join("contrast.pgm"), width, height, contrast)?;
        fs::write(work.dir.join("roi.raw"), roi).map_err(io_error)?;
        run_inference(python_path(&app_dir()?)?, &worker, &[
            Path::new("--work"), &work.dir, Path::new("--checkpoint"), model,
            Path::new("--pair-threshold"), Path::new("0.4"),
        ], &work.dir)?;
        read_region_ids(&work.dir.join("regions.u32le"), raw.len())
    }

    fn boundaries_with_model(
        &self, method: EdgeMethod, (width, height): (usize, usize), contrast: &[u8],
        roi: &[u8], cutoff: f64, checkpoint: Option<&Path>,
    ) -> SessionResult<Vec<u8>> {
        let runtime = ds_runtime(method)?;
        let _slot = self.reserve_inference()?;
        let work = Scratch::new()?;
        write_modules(&work.dir)?;
        write_pgm(&work.dir.join("contrast.pgm"), width, height, contrast)?;
        fs::write(work.dir.join("roi.raw"), roi).map_err(io_error)?;
        let cutoff = cutoff.to_string();
        let mut args = vec![Path::new("--detect"), Path::new(method.id()), Path::new("--work"), &work.dir,
            Path::new("--threshold"), Path::new(&cutoff)];
        if let Some(model) = checkpoint {
            args.extend([Path::new("--checkpoint"), model]);
        }
        if let Some((base, head)) = &runtime.weights {
            args.extend([Path::new("--base"), base.as_path(), Path::new("--head"), head.as_path()]);
        }
        run_inference(runtime.python, &work.dir.join("grain_annotation.py"), &args, &work.dir)?;
        let output = File::open(work.dir.join("edges.raw")).map_err(io_error)?;
        let mut bytes = Vec::with_capacity(contrast.len());
        output.take(contrast.len() as u64 + 1).read_to_end(&mut bytes).map_err(io_error)?;
        Ok(bytes)
    }

    pub fn cnn(&self, body: &[u8], w_nm: Option<f64>, h_nm: Option<f64>) -> SessionResult<Vec<u8>> {
        let job = pg_session::training::exchange::LabelJob::parse(body).map_err(SessionError::bad_request)?;
        let (Some(w_nm),Some(h_nm)) = (w_nm,h_nm) else { return Err(SessionError::bad_request("가로·세로 화소 크기를 입력하세요.")); };
        let dir = app_dir()?;
        let (python,runner) = runtime(&dir)?;
        let (base,head) = weights(&dir)?;
        let _slot = self.reserve_inference()?;
        let work = Scratch::new()?;
        let prefix = format!("P5\n{} {}\n255\n",job.width,job.height).into_bytes();
        let mut gray = prefix.clone(); gray.extend_from_slice(job.gray);
        let mut roi = prefix; roi.extend(job.labels.as_chunks::<4>().0.iter().map(|w| if *w == [0;4] { 0 } else { 255 }));
        fs::write(work.dir.join("image.pgm"),gray).map_err(io_error)?;
        fs::write(work.dir.join("roi.pgm"),roi).map_err(io_error)?;
        fs::write(work.dir.join("sample.json"),Obj::new().put("px_w_nm",w_nm).put("px_h_nm",h_nm).build().to_json()).map_err(io_error)?;
        write_modules(&work.dir)?;
        run_inference(python,&work.dir.join("grain_annotation.py"),&[Path::new("--work"),&work.dir,Path::new("--runner"),&runner,
            Path::new("--base"),&base,Path::new("--head"),&head],&work.dir)?;
        let labels = fs::read(work.dir.join("proposal/labels.u32")).map_err(io_error)?;
        if labels.len()!=job.labels.len() { return Err(SessionError::internal("CNN 초안의 크기가 다릅니다.")); }
        Ok(labels)
    }

    pub fn start(&self, body: &[u8]) -> SessionResult<Value> {
        let bad = || SessionError::bad_request("데이터셋, ZIP 파일, 반복 횟수를 확인하세요.");
        let len = body.get(..4).and_then(|b| <[u8;4]>::try_from(b).ok()).map(u32::from_le_bytes).ok_or_else(bad)? as usize;
        if len > 65536 { return Err(bad()); }
        let header = std::str::from_utf8(body.get(4..4+len).ok_or_else(bad)?).map_err(|_| bad())?;
        let config = Value::parse(header).map_err(|_| bad())?;
        let epochs = config.get("epochs").and_then(Value::as_u64).filter(|n| (1..=1000).contains(n)).ok_or_else(bad)?;
        let payload = &body[4+len..];
        let dir = app_dir()?;
        let (python,runner) = runtime(&dir)?;
        let mut files = Vec::new();
        let mut input = match config.get("source").and_then(Value::as_str) {
            Some("zip") => {
                let sizes = config.get("sizes").and_then(Value::as_array).filter(|a| !a.is_empty() && a.len()<=500).ok_or_else(bad)?;
                let mut rest = payload;
                for size in sizes {
                    let n = size.as_u64().and_then(|n| usize::try_from(n).ok()).filter(|n| *n>0 && *n<=rest.len()).ok_or_else(bad)?;
                    let (file,next) = rest.split_at(n);
                    if !file.starts_with(b"PK\x03\x04") { return Err(bad()); }
                    files.push(file);
                    rest = next;
                }
                if !rest.is_empty() { return Err(bad()); }
                Obj::new().put("zip_count", files.len())
            }
            Some(source @ ("manifest" | "example")) if payload.is_empty() => {
                let path = if source=="example" { sample_dataset(&dir) } else {
                    config.get("path").and_then(Value::as_str).map(PathBuf::from)
                }.filter(|p| p.is_absolute() && p.extension().is_some_and(|ext| ext.eq_ignore_ascii_case("json")) && p.is_file())
                    .ok_or_else(|| SessionError::bad_request("로컬 데이터셋 JSON 파일의 전체 경로를 확인하세요."))?;
                Obj::new().put("manifest",path.to_string_lossy())
            }
            _ => return Err(bad()),
        };
        let mut slot = self.job_slot();
        if let Some(job) = slot.as_mut() && job.state()? == "running" {
            return Err(SessionError::not_ready("GPU 학습이 이미 진행 중입니다."));
        }
        // Held until the worker starts, so no inference begins in between.
        let _gpu = match self.inference.try_lock() {
            Ok(guard) => guard,
            Err(TryLockError::Poisoned(e)) => e.into_inner(),
            Err(TryLockError::WouldBlock) => {
                return Err(SessionError::not_ready("AI 환경 진단 또는 DS U-Net 분석이 끝난 뒤 학습을 시작하세요."));
            }
        };
        self.check_evaluation_idle()?;
        let checkpoint = match config.get("checkpoint") {
            None | Some(Value::Null) => None,
            Some(Value::Str(key)) if !key.is_empty() => Some(key.clone()),
            _ => return Err(SessionError::bad_request("가중치 목록에서 시작 파일을 선택하세요.")),
        };
        let (model, initial_model) = match (config.get("model").and_then(Value::as_str), checkpoint.as_deref()) {
            (Some("ds-unet"), Some(key)) => {
                input.set("checkpoint", key);
                (None, Some(CheckpointCopy::copy_from(&catalog_path(key)?)?))
            }
            (Some("ds-unet"), None) => (Some(weights(&dir)?), None),
            (None | Some("local-unet"), None) => (None, None),
            _ => return Err(SessionError::bad_request("지원하지 않는 학습 모델입니다.")),
        };
        let supplement = match config.get("public_cu") {
            None | Some(Value::Bool(false)) => None,
            Some(Value::Bool(true)) if model.is_some() || initial_model.is_some() => {
                input.set("public_cu", true);
                Some(public_cu(&dir).ok_or_else(|| SessionError::bad_request("실행 파일 옆의 공개 구리 학습 ZIP을 확인하세요."))?)
            }
            _ => return Err(SessionError::bad_request("공개 구리 자료는 DS 또는 ConvNeXt 전이학습에서만 사용합니다.")),
        };
        let output = run_dir()?;
        for (i,file) in files.iter().enumerate() {
            fs::write(output.join(format!("input-{i}.zip")),file).map_err(io_error)?;
        }
        let data = output.join("inputs.json");
        fs::write(&data,input.build().to_json()).map_err(io_error)?;
        let mut command = training_command(&python, &runner, &output, epochs, 8, model.as_ref())?;
        if let Some(copy) = &initial_model { command.arg("--ds-checkpoint").arg(copy.path()); }
        if let Some(archive) = supplement { command.arg("--existing-dataset").arg(archive); }
        let log = File::create(output.join("training.log")).map_err(io_error)?;
        command.stderr(Stdio::from(log.try_clone().map_err(io_error)?)).stdout(Stdio::from(log));
        #[cfg(windows)] {
            use std::os::windows::process::CommandExt;
            command.creation_flags(0x08000000);
        }
        let child = command.spawn().map_err(io_error)?;
        *slot = Some(Job { child, dir: output, checkpoint, initial_model });
        Ok(Obj::new().put("ok",true).build())
    }

    pub fn status(&self) -> SessionResult<Value> {
        let dir = app_dir()?;
        let mut info = Obj::new().put("example",sample_dataset(&dir).is_some())
            .put("public_cu",public_cu(&dir).is_some());
        let mut slot = self.job_slot();
        if let Some(job) = slot.as_mut() {
            let state = job.state()?;
            let log = log_tail(&job.dir.join("training.log"))?;
            info = info.put("state",state).put("log",log).put("dir",job.dir.to_string_lossy())
                .put("id",job.dir.file_name().map(|n| n.to_string_lossy()));
            if let Some(key) = &job.checkpoint { info.set("checkpoint", key); }
            if state=="done" {
                let result = fs::read_to_string(job.dir.join("training-result.json")).map_err(io_error)?;
                let mut result = Value::parse(&result).map_err(|e| SessionError::storage(e.to_string()))?;
                if let (Some(key), Value::Obj(fields)) = (&job.checkpoint, &mut result) {
                    fields.retain(|(name, _)| name != "checkpoint");
                    fields.push(("checkpoint".into(), Value::from(key)));
                }
                info = info.put("result",result);
            }
        } else { info = info.put("state","idle"); }
        Ok(info.build())
    }

    fn finished_file(&self, id: Option<&str>, file: &str) -> SessionResult<Vec<u8>> {
        let mut slot = self.job_slot();
        if let Some(job) = slot.as_mut() && id.is_some() && id == job.dir.file_name().and_then(|n| n.to_str())
            && job.state()? == "done" {
            return fs::read(job.dir.join(file)).map_err(io_error);
        }
        Err(SessionError::not_ready("학습이 완료되면 받을 수 있습니다."))
    }

    pub fn checkpoint(&self, id: Option<&str>) -> SessionResult<Vec<u8>> {
        self.finished_file(id, "unet.pt")
    }

    /// Validation sample panels: label boundaries, current Canny, pre-training DS U-Net, trained model.
    pub fn overlay(&self, id: Option<&str>) -> SessionResult<Vec<u8>> {
        self.finished_file(id, "validation-overlay.png")
    }
}
