//! 본 프로그램 `cu-pad-grain.exe`의 HTTP 층과 실행 준비. 실행 파일(`main.rs`)과 시험이 함께 쓴다.
//!
//! - [`app`]: 경로마다의 처리(요청 JSON → pg_session 동작 → 응답 JSON). 경로와 꼴은 `API.md`.
//! - [`ui`]: 화면 파일(build.rs가 `ui/` 폴더를 훑어 넣은 표, 또는 개발용 `--ui-dir`).
//! - [`cli`]: 명령줄 인수.
//! - [`roi_file`]: ROI 설정 파일(`roi-settings.txt`) 읽기.
//!
//! 서버는 127.0.0.1에만 묶이고, Host·Origin·세션 토큰 검사는 pg_httpd가 한다.

pub mod app;
pub mod cli;
mod gpu_training;
pub mod label_agent;
mod mime;
pub mod roi_file;
mod tune;
pub mod ui;

use std::sync::Arc;

use pg_httpd::{LogFn, PortChoice, Server, ServerConfig};
use pg_session::{Session, SessionConfig, SessionHandle, SessionLimits};

pub use app::App;
pub use gpu_training::{remove_stale_scratch, training_cli};

/// 프로그램 버전.
pub const VERSION: &str = env!("CARGO_PKG_VERSION");

/// 서버를 띄울 준비를 한다(아직 요청을 받지 않는다). 돌려주는 값: (서버, 앱, 세션 손잡이).
///
/// 분석 작업 스레드도 여기서 띄운다. 서버가 끝나면 [`SessionHandle::stop`]으로 멈춘다.
pub fn prepare(
    opts: &cli::ServeOptions,
    log: Option<LogFn>,
) -> Result<(Server, Arc<App>, SessionHandle), String> {
    let limits = SessionLimits::default();
    let config = ServerConfig {
        port: if opts.port == 0 {
            PortChoice::Any
        } else {
            PortChoice::Preferred(vec![opts.port])
        },
        max_body_bytes: usize::try_from(limits.max_file_bytes).unwrap_or(usize::MAX),
        log,
        ..ServerConfig::default()
    };
    let server = Server::bind(config).map_err(|e| {
        format!(
            "이 PC(127.0.0.1)에 분석 화면용 포트를 열 수 없습니다: {e}. 잠시 뒤 다시 실행해 주세요."
        )
    })?;
    let mut cfg = SessionConfig::new(VERSION);
    cfg.threads = opts.threads;
    cfg.limits = limits;
    let handle = SessionHandle::new(Session::new(cfg));
    handle
        .spawn_worker()
        .map_err(|e| format!("분석 작업 스레드를 띄우지 못했습니다: {e}"))?;
    let ui = match &opts.ui_dir {
        Some(d) => ui::UiSource::Dir(d.clone()),
        None => ui::UiSource::Embedded,
    };
    let app = Arc::new(
        App::new(
            handle.clone(),
            server.token(),
            server.shutdown_handle(),
            ui,
            VERSION,
        )
        .with_roi_file(opts.roi_settings.clone()),
    );
    Ok((server, app, handle))
}
