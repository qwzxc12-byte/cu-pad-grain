//! fib-tiff-inspector: FIB TIFF의 장비 정보를 보여 주는 확인 프로그램(v0.2).
//!
//! - 인수 없음: 127.0.0.1에 서버를 띄우고 브라우저를 연다.
//! - 파일 경로 인수(탐색기에서 끌어 놓기 포함): 그 파일을 미리 읽어 화면에 올린 채로 연다.
//! - `--cli FILE...`: 텍스트 보고를 표준 출력에 쓰고 끝낸다.
//! - `--write-samples DIR`: 합성 예시 TIFF를 쓴다.
//!
//! 콘솔 출력은 `println!`/`print!`로만 쓴다(Windows 콘솔에서 한글이 깨지지 않게 표준 라이브러리가
//! 콘솔 API로 쓴다). 표준 출력 첫 줄은 서버 주소다.

mod blocks;
mod cdfind;
mod cli;
mod numsearch;
mod preview;
mod render;
mod report;
mod samples;
mod transcribe;
mod web;

use std::fs;
use std::io::{self, IsTerminal, Write};
use std::panic::{self, AssertUnwindSafe};
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::sync::Arc;

use pg_httpd::{LogKind, PortChoice, Server, ServerConfig};

use cli::Command;

fn flush() {
    let _ = io::stdout().flush();
}

fn file_label(path: &Path) -> String {
    path.file_name()
        .map_or_else(|| path.to_string_lossy(), |n| n.to_string_lossy())
        .into_owned()
}

/// 파일을 읽는다. 올리기 한도를 넘는 파일은 읽지 않는다.
fn read_file(path: &Path) -> Result<Vec<u8>, String> {
    let meta = fs::metadata(path).map_err(|e| {
        format!(
            "파일을 열 수 없습니다({}): {e}. 경로가 맞는지 확인해 주세요.",
            path.display()
        )
    })?;
    if !meta.is_file() {
        return Err(format!("파일이 아닙니다: {}", path.display()));
    }
    if meta.len() > web::MAX_UPLOAD_BYTES as u64 {
        return Err(format!(
            "파일이 1 GiB보다 커서 읽지 않습니다({}바이트).",
            meta.len()
        ));
    }
    fs::read(path).map_err(|e| format!("파일을 읽을 수 없습니다({}): {e}", path.display()))
}

/// 파일 하나를 읽다 프로그램 내부 오류(panic)가 났을 때의 안내.
const INTERNAL_ERROR: &str = "이 파일을 읽는 중 프로그램 내부 오류가 났습니다. 이 문장과 파일 형식(장비·저장 방법)을 적어 주세요.";

/// `work`를 돌리다 panic이 나면 프로그램을 멈추지 않고 [`INTERNAL_ERROR`]를 돌려준다.
///
/// 파일 하나를 읽고 검사하는 일을 감싼다. 이상한 TIFF 하나 때문에 콘솔이 바로 닫히지 않게 하려는 것이다.
fn guarded<T>(work: impl FnOnce() -> Result<T, String>) -> Result<T, String> {
    match panic::catch_unwind(AssertUnwindSafe(work)) {
        Ok(result) => result,
        Err(_) => Err(INTERNAL_ERROR.to_string()),
    }
}

/// panic이 나면 한국어 한 줄을 콘솔에 쓴다(기본 영어 안내 대신).
fn install_panic_hook() {
    panic::set_hook(Box::new(|info| {
        let payload = info.payload();
        let message = payload
            .downcast_ref::<&str>()
            .map(|s| (*s).to_string())
            .or_else(|| payload.downcast_ref::<String>().cloned())
            .unwrap_or_else(|| "알 수 없는 오류".to_string());
        let place = info
            .location()
            .map_or_else(String::new, |l| format!(" ({}:{})", l.file(), l.line()));
        // 콘솔에 쓸 수 없어도 여기서 다시 panic하지 않게 결과를 버린다.
        let mut out = io::stdout();
        let _ = writeln!(out, "내부 오류: {message}{place}");
        let _ = out.flush();
    }));
}

/// `--cli` 보고 글을 차례로 `emit`에 넘기고, 읽지 못한 파일 수를 돌려준다.
fn cli_report(files: &[PathBuf], raw: bool, mut emit: impl FnMut(&str)) -> usize {
    let mut failed = 0_usize;
    for (i, path) in files.iter().enumerate() {
        if i > 0 {
            emit("\n");
        }
        let name = file_label(path);
        let result = guarded(|| {
            let bytes = read_file(path)?;
            let r = report::inspect(&name, &bytes, false).map_err(|e| e.to_string())?;
            Ok(render::render_text(&r, raw))
        });
        match result {
            Ok(text) => emit(&text),
            Err(why) => {
                failed += 1;
                emit(&format!("==== {name} ====\n오류: {why}\n"));
            }
        }
    }
    if files.len() > 1 {
        emit(&format!(
            "\n모두 {}개 · 성공 {}개 · 실패 {failed}개\n",
            files.len(),
            files.len() - failed
        ));
    }
    failed
}

/// UTF-8 BOM을 붙여 새 파일에 쓴다. 이미 있으면 덮어쓰지 않고 오류를 돌려준다.
fn write_new_utf8_file(path: &Path, text: &str) -> Result<(), String> {
    let mut file = fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(path)
        .map_err(|e| {
            if e.kind() == io::ErrorKind::AlreadyExists {
                format!(
                    "{}은(는) 이미 있는 파일입니다. 덮어쓰지 않으니 다른 이름을 적어 주세요.",
                    path.display()
                )
            } else {
                format!(
                    "보고 파일을 만들 수 없습니다({}): {e}. 쓸 수 있는 폴더인지 확인해 주세요.",
                    path.display()
                )
            }
        })?;
    let mut bytes = Vec::with_capacity(text.len().saturating_add(3));
    bytes.extend_from_slice(b"\xEF\xBB\xBF");
    bytes.extend_from_slice(text.as_bytes());
    file.write_all(&bytes)
        .and_then(|()| file.flush())
        .map_err(|e| format!("보고 파일에 쓰지 못했습니다({}): {e}", path.display()))
}

/// `--cli`: 모두 성공하면 0, 하나라도 실패하면 1. `out`이 있으면 보고를 그 파일에 쓴다.
fn run_cli(files: &[PathBuf], raw: bool, out: Option<&Path>) -> ExitCode {
    let failed = match out {
        None => {
            let failed = cli_report(files, raw, |text| {
                print!("{text}");
                flush();
            });
            flush();
            failed
        }
        Some(path) => {
            let mut text = String::new();
            let failed = cli_report(files, raw, |part| text.push_str(part));
            if let Err(why) = write_new_utf8_file(path, &text) {
                println!("오류: {why}");
                flush();
                return ExitCode::FAILURE;
            }
            println!(
                "보고를 {}에 썼습니다(메모장으로 열 수 있습니다).",
                path.display()
            );
            if failed > 0 {
                println!("읽지 못한 파일 {failed}개가 있습니다. 까닭은 보고 파일에 적혀 있습니다.");
            }
            flush();
            failed
        }
    };
    if failed == 0 {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    }
}

fn run_write_samples(dir: &Path) -> Result<(), String> {
    let written = samples::write_samples(dir).map_err(|e| {
        format!(
            "예시를 쓸 수 없습니다({}): {e}. 쓸 수 있는 폴더인지 확인해 주세요.",
            dir.display()
        )
    })?;
    for (path, description) in &written {
        println!("{}  ({description})", path.display());
    }
    println!(
        "합성 예시 TIFF {}개를 썼습니다. 실제 장비 파일이 아니며 시험용입니다.",
        written.len()
    );
    Ok(())
}

/// 서버 주소 다음 줄에 쓰는 안내.
const KEEP_OPEN_NOTICE: &str =
    "확인을 마칠 때까지 이 검은 창을 닫지 마세요(닫으면 브라우저 화면도 멈춥니다).";

fn run_server(files: &[PathBuf], browser: bool, port: u16) -> Result<(), String> {
    let log: pg_httpd::LogFn = Arc::new(|kind: LogKind, message: &str| match kind {
        LogKind::Access => {}
        LogKind::Rejected => println!("[거절] {message}"),
        LogKind::Error => println!("[서버 오류] {message}"),
    });
    let config = ServerConfig {
        port: if port == 0 {
            PortChoice::Any
        } else {
            PortChoice::Preferred(vec![port])
        },
        max_body_bytes: web::MAX_UPLOAD_BYTES,
        log: Some(log),
        ..ServerConfig::default()
    };
    let server = Server::bind(config).map_err(|e| {
        format!(
            "이 PC(127.0.0.1)에 확인 화면용 포트를 열 수 없습니다: {e}. 잠시 뒤 다시 실행해 주세요."
        )
    })?;
    let url = server.base_url();
    println!("{url}");
    println!("{KEEP_OPEN_NOTICE}");
    if browser {
        println!("브라우저에 TIFF 확인 화면이 열립니다.");
        println!("열리지 않으면 위 주소를 브라우저 주소창에 넣어 주세요.");
    } else {
        println!("브라우저를 열지 않았습니다(--no-browser).");
        println!("위 주소를 브라우저 주소창에 넣어 확인 화면을 여세요.");
    }
    println!("끝내려면 화면의 [프로그램 종료]를 누르거나 이 창을 닫으세요.");
    println!("이 프로그램은 이 PC 밖으로 아무것도 보내지 않습니다.");
    if port != 0 && server.port() != port {
        println!(
            "포트 {port}를 쓸 수 없어 {}번 포트를 씁니다.",
            server.port()
        );
    }
    flush();

    let app = Arc::new(web::App::new(server.token(), server.shutdown_handle()));
    if !files.is_empty() {
        println!("파일 {}개를 읽습니다.", files.len());
    }
    for path in files {
        let name = file_label(path);
        match guarded(|| read_file(path).and_then(|bytes| app.add_file(&name, bytes, false))) {
            Ok((id, r)) => println!("  [{id}] {name}: {}", r.console_summary()),
            Err(why) => {
                app.add_failure(&name, &why);
                println!("  {name}: 읽지 못했습니다 — {why}");
            }
        }
        flush();
    }

    if browser && let Err(why) = pg_httpd::open_in_browser(&url) {
        println!("{why}");
        println!("위 주소({url})를 브라우저 주소창에 직접 넣어 주세요.");
    }
    flush();
    let handler: Arc<dyn pg_httpd::Handler> = app;
    server
        .serve(handler)
        .map_err(|e| format!("서버가 멈췄습니다: {e}"))?;
    println!("프로그램을 끝냈습니다. 이 창을 닫아도 됩니다.");
    flush();
    Ok(())
}

/// 더블클릭으로 띄운 콘솔이 오류를 보이자마자 닫히지 않게 엔터를 기다린다.
fn wait_for_enter() {
    if io::stdin().is_terminal() {
        println!("엔터를 누르면 닫힙니다.");
        flush();
        let mut line = String::new();
        let _ = io::stdin().read_line(&mut line);
    }
}

fn main() -> ExitCode {
    install_panic_hook();
    let command = match cli::parse_args(std::env::args_os().skip(1)) {
        Ok(c) => c,
        Err(why) => {
            println!("오류: {why}");
            flush();
            return ExitCode::from(2);
        }
    };
    match command {
        Command::Help => {
            print!("{}", cli::help_text());
            flush();
            ExitCode::SUCCESS
        }
        Command::Version => {
            println!("fib-tiff-inspector {}", report::VERSION);
            flush();
            ExitCode::SUCCESS
        }
        Command::Cli { files, raw, out } => run_cli(&files, raw, out.as_deref()),
        Command::WriteSamples { dir } => match run_write_samples(&dir) {
            Ok(()) => ExitCode::SUCCESS,
            Err(why) => {
                println!("오류: {why}");
                flush();
                ExitCode::FAILURE
            }
        },
        Command::Serve {
            files,
            browser,
            port,
        } => {
            // 주 스레드가 그래도 죽으면 창이 바로 닫히지 않게 엔터를 기다린다.
            let result = panic::catch_unwind(AssertUnwindSafe(|| run_server(&files, browser, port)))
                .unwrap_or_else(|_| {
                    Err("프로그램 내부 오류로 확인 화면을 멈췄습니다. 위의 '내부 오류' 줄을 적어 주세요."
                        .to_string())
                });
            match result {
                Ok(()) => ExitCode::SUCCESS,
                Err(why) => {
                    println!("오류: {why}");
                    flush();
                    wait_for_enter();
                    ExitCode::FAILURE
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn guarded_turns_a_panic_into_a_korean_error() {
        let ok: Result<u8, String> = guarded(|| Ok(3));
        assert_eq!(ok, Ok(3));
        let err: Result<u8, String> = guarded(|| Err("까닭".to_string()));
        assert_eq!(err, Err("까닭".to_string()));
        let boom: Result<u8, String> = guarded(|| panic!("시험용 panic"));
        assert_eq!(boom, Err(INTERNAL_ERROR.to_string()));
    }

    #[test]
    fn new_report_file_has_a_bom_and_is_never_overwritten() {
        let dir = std::env::temp_dir().join(format!("fib 보고 쓰기 {}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        let path = dir.join("장비 정보.txt");
        write_new_utf8_file(&path, "한글 보고").unwrap();
        let bytes = fs::read(&path).unwrap();
        assert_eq!(&bytes[..3], b"\xEF\xBB\xBF");
        assert_eq!(std::str::from_utf8(&bytes[3..]).unwrap(), "한글 보고");
        let again = write_new_utf8_file(&path, "다른 글").unwrap_err();
        assert!(again.contains("이미 있는 파일"), "{again}");
        assert_eq!(fs::read(&path).unwrap(), bytes);
        let _ = fs::remove_dir_all(&dir);
    }
}
