//! 실제 브라우저로 `pg_httpd`를 확인하는 개발용 예제. 배포하는 실행 파일에는 들어가지 않는다.
//!
//! ```text
//! cargo run -p pg_httpd --example browser_check              주소만 알려 준다(브라우저에 직접 넣는다)
//! cargo run -p pg_httpd --example browser_check -- --open    기본 브라우저를 연다(open_in_browser 확인)
//! cargo run -p pg_httpd --example browser_check -- --seconds 30   30초 뒤 스스로 끝난다(기본 120초)
//! cargo run -p pg_httpd --example browser_check -- --csp "default-src * 'unsafe-inline'"
//!                                                            CSP를 바꿔 띄운다("다른 사이트" 역할)
//! ```
//!
//! 화면이 열리면 화면의 스크립트가 서버에 여러 요청을 보내 보고 결과를 "통과/실패"로 보여 준다.
//! 브라우저가 붙이는 Host·Origin을 서버가 받아 주는지, 세션 토큰 검사, 한글 주소, 큰 올리기,
//! 한도 초과(413) 응답이 화면까지 전달되는지, 기본 CSP에서 화면이 정상으로 뜨는지를 본다.
//!
//! 다른 사이트가 이 서버를 부르려 할 때 막히는지 보려면 서버를 두 개 띄운다.
//!
//! 1. 하나는 그대로 띄운다(지키는 쪽). 알려 준 주소의 포트를 적어 둔다. 예: 50001
//! 2. 하나는 `--csp "default-src * 'unsafe-inline' data: blob:"`를 붙여 띄운다(다른 사이트 역할).
//! 3. 브라우저에서 2번 서버를 `http://127.0.0.1:<2번 포트>/?victim=50001`로 연다. 화면이 1번 서버에
//!    여러 방법(fetch, sendBeacon, `<img>`, `<script>`, WebSocket)으로 요청을 보내 보고 결과를 보여 준다.
//! 4. 화면의 항목이 모두 '통과'(= 응답을 읽지 못함)이고, 1번 서버의 콘솔에 `[거절]` 줄이 찍혔으며,
//!    1번 서버가 계속 돌고 있으면(종료 요청이 통하지 않았으면) 정상이다.

use std::process::ExitCode;
use std::sync::Arc;
use std::thread;
use std::time::Duration;

use pg_httpd::{
    Handler, LogKind, Method, Request, Response, Server, ServerConfig, ShutdownHandle, json_string,
    open_in_browser,
};

const INDEX: &str = include_str!("index.html");
const SCRIPT: &str = include_str!("check.js");
const STYLE: &str = include_str!("check.css");

/// 이 예제가 받는 본문 한도. 화면의 스크립트가 이 값을 넘겨 보내 413을 확인한다.
const MAX_BODY: usize = 16 * 1024 * 1024;

struct CheckApp {
    token: String,
    shutdown: ShutdownHandle,
}

impl Handler for CheckApp {
    fn handle(&self, request: &Request) -> Response {
        match (request.method, request.path.as_str()) {
            (Method::Get | Method::Head, "/") => {
                Response::html(INDEX.replace("{{TOKEN}}", &self.token))
            }
            (Method::Get | Method::Head, "/check.js") => Response::javascript(SCRIPT),
            (Method::Get | Method::Head, "/check.css") => Response::css(STYLE),
            (Method::Get, "/시료/Cu 패드.tif") => Response::text(200, request.path.clone()),
            (Method::Get, "/panic") => panic!("확인용 panic: 예제가 일부러 냈습니다"),
            (Method::Post, "/api/echo") => Response::json(200, describe(request)),
            (Method::Post, "/api/quit") => {
                self.shutdown.request();
                Response::json(200, "{\"ok\":true}".to_string())
            }
            _ => Response::not_found(),
        }
    }
}

/// 받은 요청을 JSON으로 적는다: 본문 크기와 합, 브라우저가 붙인 Origin·Host, 질의.
fn describe(request: &Request) -> String {
    let sum: u64 = request.body.iter().map(|&byte| u64::from(byte)).sum();
    let query: Vec<String> = request
        .query
        .iter()
        .map(|(name, value)| format!("{}:{}", json_string(name), json_string(value)))
        .collect();
    format!(
        "{{\"bytes\":{},\"sum\":{},\"origin\":{},\"host\":{},\"query\":{{{}}}}}",
        request.body.len(),
        sum,
        json_string(request.header("Origin").unwrap_or("")),
        json_string(request.header("Host").unwrap_or("")),
        query.join(",")
    )
}

fn main() -> ExitCode {
    let arguments: Vec<String> = std::env::args().skip(1).collect();
    let open = arguments.iter().any(|argument| argument == "--open");
    let seconds = arguments
        .iter()
        .position(|argument| argument == "--seconds")
        .and_then(|index| arguments.get(index + 1))
        .and_then(|text| text.parse::<u64>().ok())
        .unwrap_or(120);
    let csp = arguments
        .iter()
        .position(|argument| argument == "--csp")
        .and_then(|index| arguments.get(index + 1));

    let defaults = ServerConfig::default();
    let config = ServerConfig {
        max_body_bytes: MAX_BODY,
        csp: csp.cloned().unwrap_or(defaults.csp.clone()),
        log: Some(Arc::new(|kind, line: &str| {
            let label = match kind {
                LogKind::Access => "요청",
                LogKind::Rejected => "거절",
                LogKind::Error => "오류",
            };
            eprintln!("[{label}] {line}");
        })),
        ..defaults
    };
    let server = match Server::bind(config) {
        Ok(server) => server,
        Err(error) => {
            eprintln!("{error}");
            return ExitCode::FAILURE;
        }
    };
    let url = server.base_url();
    let shutdown = server.shutdown_handle();
    let app = Arc::new(CheckApp {
        token: server.token().to_string(),
        shutdown: shutdown.clone(),
    });

    println!("{url}");
    if open {
        match open_in_browser(&url) {
            Ok(()) => println!("기본 브라우저를 열었습니다."),
            Err(why) => println!("{why}"),
        }
    } else {
        println!(
            "브라우저 주소창에 위 주소를 넣어 주세요. (--open 을 붙이면 기본 브라우저를 엽니다)"
        );
    }
    println!("{seconds}초 뒤 또는 화면의 '확인 서버 종료'를 누르면 끝납니다.");

    // 잊고 켜 둔 채로 남지 않게 정한 시간이 지나면 스스로 끝낸다.
    thread::spawn(move || {
        thread::sleep(Duration::from_secs(seconds));
        shutdown.request();
    });

    match server.serve(app) {
        Ok(()) => {
            println!("확인 서버를 끝냈습니다.");
            ExitCode::SUCCESS
        }
        Err(error) => {
            eprintln!("{error}");
            ExitCode::FAILURE
        }
    }
}
