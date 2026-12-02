//! 본 프로그램 `cu-pad-grain.exe`: FIB 채널링 콘트라스트 Cu pad grain size 분석기.
//!
//! 인수 없이 실행하면 127.0.0.1에서만 접속되는 분석 화면을 띄우고 브라우저를 연다. 표준 출력 첫 줄은 서버
//! 주소다. 콘솔 출력은 `println!`으로만 쓴다(Windows 콘솔에서 한글이 깨지지 않게).

use std::io::{self, IsTerminal, Write};
use std::panic::{self, AssertUnwindSafe};
use std::process::ExitCode;
use std::sync::Arc;

use pg_app::cli::{self, Command, ServeOptions};
use pg_httpd::LogKind;

fn flush() {
    let _ = io::stdout().flush();
}

/// panic이 나면 한국어 한 줄을 콘솔에 쓴다.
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
        let mut out = io::stdout();
        let _ = writeln!(out, "내부 오류: {message}{place}");
        let _ = out.flush();
    }));
}

fn run_server(opts: &ServeOptions, training: bool) -> Result<(), String> {
    // 지난 실행이 콘솔 창 닫기로 끝나며 남긴 임시 작업 폴더를 지운다. 화면을 늦게 열지 않게 따로 돈다.
    let _ = std::thread::Builder::new()
        .name("scratch-cleanup".into())
        .spawn(pg_app::remove_stale_scratch);
    let log: pg_httpd::LogFn = Arc::new(|kind: LogKind, message: &str| match kind {
        LogKind::Access => {}
        LogKind::Rejected => println!("[거절] {message}"),
        LogKind::Error => println!("[서버 오류] {message}"),
    });
    let (server, app, handle) = pg_app::prepare(opts, Some(log))?;
    let mut url = server.base_url();
    if training { url.push_str("training.html"); }
    println!("{url}");
    println!(
        "Cu pad 분석 {} — 이 PC 안(127.0.0.1)에서만 열리는 분석 화면입니다.",
        pg_app::VERSION
    );
    println!(
        "분석을 마칠 때까지 이 검은 창을 닫지 마세요. 이 창을 닫으면 올린 이미지와 결과가 사라집니다."
    );
    println!("보고서를 저장한 뒤 화면 오른쪽 위의 [끝내기]를 누르거나 이 창을 닫으세요.");
    if opts.no_browser {
        println!("브라우저를 열지 않았습니다(--no-browser). 위 주소를 브라우저 주소창에 넣으세요.");
    } else {
        println!(
            "브라우저에 분석 화면이 열립니다. 열리지 않으면 위 주소를 브라우저 주소창에 넣으세요."
        );
    }
    if opts.port != 0 && server.port() != opts.port {
        println!(
            "포트 {}를 쓸 수 없어 {}번 포트를 씁니다.",
            opts.port,
            server.port()
        );
    }
    if let Some(d) = &opts.ui_dir {
        println!("개발용: 화면 파일을 {}에서 읽습니다.", d.display());
    }
    if let Some(p) = opts.roi_settings.as_deref().filter(|p| p.exists()) {
        match pg_app::roi_file::read(p) {
            Ok(r) => println!(
                "ROI 설정 파일: {} (기본값과 다른 값 {}개)",
                p.display(),
                r.changes().len()
            ),
            Err(why) => println!("{why}"),
        }
    }
    println!("이 프로그램은 이 PC 밖으로 아무것도 보내지 않습니다.");
    flush();
    if !opts.no_browser
        && let Err(why) = pg_httpd::open_in_browser(&url)
    {
        println!("{why}");
        println!("위 주소({url})를 브라우저 주소창에 직접 넣어 주세요.");
        flush();
    }
    let handler: Arc<dyn pg_httpd::Handler> = app;
    let result = server.serve(handler);
    handle.stop();
    result.map_err(|e| format!("서버가 멈췄습니다: {e}"))?;
    println!("프로그램을 끝냈습니다. 이 창을 닫아도 됩니다.");
    flush();
    Ok(())
}

/// 두 번 눌러 띄운 콘솔이 오류를 보이자마자 닫히지 않게 엔터를 기다린다.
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
            wait_for_enter();
            return ExitCode::from(2);
        }
    };
    let training = matches!(&command, Command::Training(_));
    match command {
        Command::Train(args) => match pg_app::training_cli(&args) {
            Ok(()) => ExitCode::SUCCESS,
            Err(err) => {
                eprintln!("학습 명령 실패 · {err}");
                ExitCode::FAILURE
            }
        },
        Command::Labels(args) => match pg_app::label_agent::run(&args) {
            Ok(value) => {
                println!("{}", value.to_json_pretty());
                ExitCode::SUCCESS
            }
            Err(message) => {
                eprintln!("{}", pg_base::Obj::new().put("error", message).build().to_json());
                ExitCode::from(2)
            }
        },
        Command::Help => {
            print!("{}", cli::help_text());
            flush();
            ExitCode::SUCCESS
        }
        Command::Version => {
            println!("cu-pad-grain {}", pg_app::VERSION);
            flush();
            ExitCode::SUCCESS
        }
        Command::WriteRoiSettings => match pg_app::roi_file::write_template() {
            Ok(path) => {
                println!("ROI 설정 파일을 만들었습니다: {}", path.display());
                flush();
                ExitCode::SUCCESS
            }
            Err(why) => {
                println!("오류: {why}");
                flush();
                wait_for_enter();
                ExitCode::FAILURE
            }
        },
        Command::Serve(mut opts) | Command::Training(mut opts) => {
            match &opts.roi_settings {
                Some(p) if !p.exists() => {
                    println!("오류: ROI 설정 파일이 없습니다: {}", p.display());
                    flush();
                    wait_for_enter();
                    return ExitCode::from(2);
                }
                Some(_) => {}
                None => opts.roi_settings = pg_app::roi_file::default_path(),
            }
            let result = panic::catch_unwind(AssertUnwindSafe(|| run_server(&opts, training)))
                .unwrap_or_else(|_| {
                    Err("프로그램 내부 오류로 분석 화면을 멈췄습니다. 위의 '내부 오류' 줄을 적어 주세요.".to_string())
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
