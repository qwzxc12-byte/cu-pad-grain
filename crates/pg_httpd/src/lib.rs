//! 127.0.0.1 전용 작은 HTTP 서버, 브라우저 열기, 세션 토큰.
//!
//! 외부 crate 없이 표준 라이브러리만 쓴다. TIFF 확인 exe와 본 프로그램이 같은 코드를 쓴다.
//!
//! # 쓰는 법
//!
//! ```no_run
//! use std::sync::Arc;
//! use pg_httpd::{Handler, Method, Request, Response, Server, ServerConfig, ShutdownHandle};
//!
//! struct App {
//!     token: String,
//!     shutdown: ShutdownHandle,
//! }
//!
//! impl Handler for App {
//!     fn handle(&self, request: &Request) -> Response {
//!         match (request.method, request.path.as_str()) {
//!             // 화면에 세션 토큰을 심어 준다. 화면의 스크립트는 /api/ 요청마다 이 값을 머리말로 보낸다.
//!             (Method::Get | Method::Head, "/") => Response::html(format!(
//!                 "<!doctype html><meta name=\"session-token\" content=\"{}\"><script src=\"/app.js\"></script>",
//!                 self.token
//!             )),
//!             (Method::Get | Method::Head, "/app.js") => Response::javascript("\"use strict\";"),
//!             (Method::Post, "/api/quit") => {
//!                 self.shutdown.request();
//!                 Response::json(200, "{\"ok\":true}".to_string())
//!             }
//!             _ => Response::not_found(),
//!         }
//!     }
//! }
//!
//! fn main() -> std::io::Result<()> {
//!     let server = Server::bind(ServerConfig::default())?;
//!     let url = server.base_url();
//!     let app = Arc::new(App {
//!         token: server.token().to_string(),
//!         shutdown: server.shutdown_handle(),
//!     });
//!     println!("{url}");
//!     if let Err(why) = pg_httpd::open_in_browser(&url) {
//!         eprintln!("{why}");
//!     }
//!     server.serve(app) // 종료를 요청할 때까지 돌아오지 않는다
//! }
//! ```
//!
//! # 서버가 스스로 지키는 것
//!
//! 핸들러에 넘기기 전에 서버가 직접 검사하고, 걸리면 `{"error":"한국어 설명"}` 본문으로 답한다.
//!
//! | 조건 | 응답 |
//! |---|---|
//! | Host가 `127.0.0.1:<포트>`·`localhost:<포트>`가 아니거나 없음 | 403 |
//! | GET·HEAD가 아닌데 Origin이 없음, 또는 Origin이 이 서버가 아님(GET·HEAD 포함) | 403 |
//! | 경로가 `/api/`로 시작하는데 `X-Session-Token`이 서버 토큰과 다르거나 없음 | 403 |
//! | GET·HEAD·POST가 아닌 요청 방식 | 405 |
//! | `Transfer-Encoding`으로 보낸 본문 | 501 |
//! | POST·PUT인데 `Content-Length`가 없음 | 411 |
//! | `Content-Length`가 한도보다 큼(본문을 메모리에 받지 않는다) | 413 |
//! | `/api/` 밖으로 가는 POST의 본문이 64 KiB보다 큼(본문을 읽지 않는다) | 413 |
//! | GET·HEAD에 본문이 있음(`Content-Length`가 0보다 큼) | 400 |
//! | 본문이 `Content-Length`보다 일찍 끝남, 요청 줄·머리말 형식 오류, 잘못된 `%` 표기, Host·Content-Length 중복 | 400 |
//! | 경로를 풀었을 때 제어 문자가 있거나 `/`·`\`로 나눈 조각이 `.`·`..`임, 주소가 `/`로 시작하지 않음 | 400 |
//! | 요청 주소가 너무 김 / 머리말이 너무 크거나 많음 | 414 / 431 |
//! | 요청이 제시간에 다 오지 않음(아무것도 오지 않았으면 응답 없이 닫는다). 본문은 읽기 시간 제한 + 길이 ÷ 64 KiB/s 안에 다 와야 한다 | 408 |
//! | `100-continue`가 아닌 `Expect` | 417 |
//! | HTTP/1.0·1.1이 아닌 버전 | 505 |
//! | 종료가 요청된 뒤에 도착한 요청 / 본문을 받을 메모리가 없음 | 503 |
//! | 핸들러 안의 panic, 핸들러가 200~599 밖의 상태 코드를 돌려줌 | 500 (서버는 계속 돈다) |
//!
//! 검사 순서는 본문 길이(501·400·411·413) → 요청 방식(405) → Host → Origin → 세션 토큰 →
//! 본문이 맞는 요청인지(400·413)이고, 본문은 모든 검사를 통과한 뒤에만 읽는다. 본문을 받을 자리는
//! 실제로 온 만큼 늘려 가므로, `Content-Length`만 크게 적고 본문을 보내지 않는 요청은 메모리를 잡지 못한다.
//!
//! 로그 콜백은 응답을 다 보낸 뒤에 부른다(거절 포함). 콜백이 멈춰도 응답은 상대에게 먼저 도착한다.
//!
//! 본문을 읽지 않고 거절한 경우(413·403 등)에도 응답은 상대에게 도착한다. 응답을 보낸 뒤 상대가
//! 계속 보내는 데이터를 읽어서 버리고(저장하지 않는다) 나서 연결을 닫기 때문이다. 바로 닫으면
//! 브라우저는 응답 대신 "연결이 끊겼다"는 오류만 보게 된다.
//!
//! 모든 응답에는 `Cache-Control: no-store`, `X-Content-Type-Options: nosniff`,
//! `Referrer-Policy: no-referrer`, `X-Frame-Options: DENY`,
//! `Cross-Origin-Resource-Policy: same-origin`, `Cross-Origin-Opener-Policy: same-origin`,
//! `Content-Security-Policy`([`DEFAULT_CSP`]), `Connection: close`, `Content-Length`가 붙는다.
//!
//! # 핸들러를 쓸 때 알아 둘 것
//!
//! - 상태를 바꾸는 동작은 POST로, `/api/` 아래에 둔다. 다른 사이트가 `<img src>` 같은 것으로 GET을
//!   보내게 할 수는 있으므로(응답은 읽지 못한다) GET은 읽기만 해야 한다.
//! - `/api/` 아래는 `<img src>`, `<a href>`로 부를 수 없다(토큰 머리말을 붙일 수 없어 403). fetch로
//!   받아서 쓴다. 기본 CSP가 `img-src`에 `blob:`를 허용하는 까닭이다.
//! - 화면에서 POST는 `fetch(주소, {method: "POST", ...})`로 보내고 `mode`는 따로 주지 않는다. 이렇게
//!   보내면 Fetch 표준에 따라 브라우저가 Origin을 정확히 붙인다(Chromium에서 확인했다. Origin을
//!   붙이지 않는 아주 오래된 브라우저에서는 POST가 403이 된다). 창을 닫을 때 보내는 요청도
//!   `sendBeacon` 대신 `fetch(주소, {method: "POST", keepalive: true, headers: {...}})`를 쓴다(토큰
//!   머리말을 붙일 수 있다). `navigator.sendBeacon`과 `mode: "no-cors"`·`"same-origin"`은
//!   Chromium에서는 받아지는 것을 확인했지만, `Referrer-Policy: no-referrer`인 화면에서는 Fetch
//!   표준대로라면 `Origin: null`이 되므로 다른 브라우저에서는 403이 될 수 있다(확인하지 못했다).
//!   `Origin: null`은 다른 사이트도 보낼 수 있어서 받아 주지 않는다. `<form>` 제출은 기본
//!   CSP(`form-action 'none'`)가 막는다.
//! - 기본 CSP는 인라인 `<script>`, `<style>`, `style="..."`을 막는다. 스크립트와 스타일은 별도
//!   주소(`/app.js`, `/app.css`)로 내준다.
//! - 요청 경로를 디스크의 파일 이름으로 그대로 쓰지 않는다. 서버가 `.`·`..` 조각은 막지만
//!   Windows의 장치 이름(`CON`, `NUL`)이나 `C:` 같은 표기까지 거르지는 않는다. 화면 파일은 실행
//!   파일에 넣어 두고(`include_str!`) 정해 둔 경로와 비교해서 내준다.
//! - 연결 하나에 요청 하나만 처리한다(keep-alive 없음). 브라우저는 요청마다 새로 연결한다.
//!   작은 요청 하나는 개발 PC의 Chromium에서 2 ms 안팎이 걸렸다.
//! - 응답은 본문을 다 만든 뒤 한 번에 보낸다. 조금씩 흘려 보내기(Server-Sent Events 등)와
//!   WebSocket은 지원하지 않는다. 오래 걸리는 작업의 진행 상황은 화면이 주기적으로(예: 0.5초마다)
//!   물어보게 한다. 핸들러가 오래 걸려도 서버가 끊지는 않으며, 그동안 다른 요청은 다른 스레드에서
//!   처리된다.
//! - 핸들러는 요청을 `&Request`로 받는다([`Handler::handle`]). 큰 올리기는 `request.body`를 빌려서
//!   그대로 해석하면 복사 없이 쓸 수 있다. 본문을 보관해야 하면 `clone()`하지 말고
//!   [`Handler::handle_owned`]를 구현해 요청을 소유권째 받아 `request.body`를 옮긴다.
//! - `/api/` 밖의 경로(토큰 검사가 없다)로는 POST 본문을 64 KiB까지만 받는다. 파일 올리기는 `/api/` 아래에 둔다.
//! - 화면은 `http://127.0.0.1:포트/`로 연다([`Server::base_url`]). `http://localhost:포트/`로 열어도
//!   된다(Host와 Origin 검사가 두 이름을 모두 받는다).
//! - 날짜(`Date`) 머리말은 보내지 않는다.

mod browser;
mod checks;
mod config;
mod request;
mod response;
mod server;
mod token;

pub use browser::open_in_browser;
pub use checks::{API_PREFIX, TOKEN_HEADER};
pub use config::{DEFAULT_CSP, LogFn, LogKind, PortChoice, ServerConfig};
pub use request::{Method, Request, percent_decode, percent_encode};
pub use response::{Response, json_string};
pub use server::{Handler, Server, ShutdownHandle, handler_fn};
pub use token::random_token;
