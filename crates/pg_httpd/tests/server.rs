//! 서버를 실제로 띄워서 하는 시험.
//!
//! 모두 포트 0(운영체제가 고른 임의 포트)으로 띄우고, 클라이언트는 `TcpStream`으로 요청 글자를
//! 직접 써 보낸다. 브라우저는 띄우지 않는다.

use std::io::{self, ErrorKind, Read, Write};
use std::net::{Shutdown, SocketAddr, TcpListener, TcpStream};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::mpsc::{self, Receiver};
use std::sync::{Arc, Barrier, Mutex};
use std::thread;
use std::time::{Duration, Instant};

use pg_httpd::{
    DEFAULT_CSP, Handler, LogKind, PortChoice, Request, Response, Server, ServerConfig,
    ShutdownHandle, handler_fn,
};

const PAGE: &str = "<!doctype html><title>시험</title><p>안녕하세요</p>";

/// 시험용 핸들러.
struct TestApp {
    calls: AtomicUsize,
    shutdown: ShutdownHandle,
}

impl Handler for TestApp {
    fn handle(&self, request: &Request) -> Response {
        self.calls.fetch_add(1, Ordering::SeqCst);
        match request.path.as_str() {
            "/" => Response::html(PAGE),
            "/echo" | "/api/echo" => {
                Response::bytes("application/octet-stream", request.body.clone())
            }
            "/describe" | "/api/describe" => Response::text(200, describe(request)),
            "/panic" => panic!("시험용 panic: 핸들러가 일부러 냈습니다"),
            "/api/quit" => {
                self.shutdown.request();
                Response::json(200, "{\"ok\":true}".to_string())
            }
            "/split" => Response::text(200, "split")
                .with_header("X-Bad", "a\r\nX-Injected: 1")
                .with_header("X-Good", "ok"),
            "/override" => Response::text(200, "override")
                .with_header("Cache-Control", "max-age=60")
                .with_header("Content-Length", "999")
                .with_header("Connection", "keep-alive"),
            "/no-content" => Response::empty(204).with_header("X-Note", "empty"),
            "/bad-status" => Response::text(99, "x"),
            path if path.starts_with("/시료/") => Response::text(200, describe(request)),
            _ => Response::not_found(),
        }
    }
}

/// 요청을 사람이 읽을 수 있는 글로 적는다(시험에서 비교하려고).
fn describe(request: &Request) -> String {
    let query: Vec<String> = request
        .query
        .iter()
        .map(|(name, value)| format!("{name}={value}"))
        .collect();
    format!(
        "method={}\npath={}\nquery={}\nbody={}\nx-test={}",
        request.method,
        request.path,
        query.join("|"),
        request.body.len(),
        request.header("X-Test").unwrap_or("-"),
    )
}

/// 띄워 둔 서버 하나. 버려질 때 종료를 요청하고 끝나기를 기다린다.
struct TestServer {
    addr: SocketAddr,
    port: u16,
    token: String,
    shutdown: ShutdownHandle,
    app: Arc<TestApp>,
    done: Mutex<Receiver<io::Result<()>>>,
}

impl TestServer {
    fn start() -> TestServer {
        TestServer::start_with(|_| {})
    }

    fn start_with(adjust: impl FnOnce(&mut ServerConfig)) -> TestServer {
        let mut config = ServerConfig {
            read_timeout: Duration::from_secs(10),
            write_timeout: Duration::from_secs(10),
            ..ServerConfig::default()
        };
        adjust(&mut config);
        let server = Server::bind(config).expect("포트 열기");
        let addr = server.addr();
        let token = server.token().to_string();
        let shutdown = server.shutdown_handle();
        let app = Arc::new(TestApp {
            calls: AtomicUsize::new(0),
            shutdown: shutdown.clone(),
        });
        let handler: Arc<dyn Handler> = app.clone();
        let (sender, done) = mpsc::channel();
        thread::spawn(move || {
            let _ = sender.send(server.serve(handler));
        });
        TestServer {
            addr,
            port: addr.port(),
            token,
            shutdown,
            app,
            done: Mutex::new(done),
        }
    }

    fn host(&self) -> String {
        format!("127.0.0.1:{}", self.port)
    }

    fn origin(&self) -> String {
        format!("http://127.0.0.1:{}", self.port)
    }

    /// 핸들러가 불린 횟수.
    fn calls(&self) -> usize {
        self.app.calls.load(Ordering::SeqCst)
    }

    /// 요청 글자를 그대로 보내고 응답을 받는다.
    fn raw(&self, request: &str) -> Reply {
        exchange(self.addr, request.as_bytes())
    }

    fn get(&self, target: &str) -> Reply {
        self.raw(&format!(
            "GET {target} HTTP/1.1\r\nHost: {}\r\n\r\n",
            self.host()
        ))
    }

    /// Host, Origin, Content-Length를 제대로 붙인 POST.
    fn post(&self, target: &str, extra: &[(&str, &str)], body: &[u8]) -> Reply {
        exchange(self.addr, &self.post_bytes(target, extra, body))
    }

    fn post_bytes(&self, target: &str, extra: &[(&str, &str)], body: &[u8]) -> Vec<u8> {
        let mut head = format!(
            "POST {target} HTTP/1.1\r\nHost: {}\r\nOrigin: {}\r\nContent-Length: {}\r\n",
            self.host(),
            self.origin(),
            body.len()
        );
        for (name, value) in extra {
            head.push_str(&format!("{name}: {value}\r\n"));
        }
        head.push_str("\r\n");
        let mut bytes = head.into_bytes();
        bytes.extend_from_slice(body);
        bytes
    }

    /// serve가 돌아올 때까지 기다린다.
    fn wait_until_stopped(&self, limit: Duration) -> io::Result<()> {
        self.done
            .lock()
            .expect("잠금")
            .recv_timeout(limit)
            .expect("serve가 제시간에 돌아오지 않았다")
    }

    /// 종료를 요청하고, serve가 돌아올 때까지 걸린 시간을 돌려준다.
    fn stop(self) -> Duration {
        let started = Instant::now();
        self.shutdown.request();
        self.wait_until_stopped(Duration::from_secs(20))
            .expect("serve는 Ok로 끝나야 한다");
        started.elapsed()
    }
}

impl Drop for TestServer {
    fn drop(&mut self) {
        self.shutdown.request();
        if let Ok(done) = self.done.lock() {
            let _ = done.recv_timeout(Duration::from_secs(20));
        }
    }
}

/// 받은 응답.
#[derive(Debug)]
struct Reply {
    status: u16,
    headers: Vec<(String, String)>,
    body: Vec<u8>,
}

impl Reply {
    fn header(&self, name: &str) -> Option<&str> {
        self.headers
            .iter()
            .find(|(key, _)| key.eq_ignore_ascii_case(name))
            .map(|(_, value)| value.as_str())
    }

    fn header_count(&self, name: &str) -> usize {
        self.headers
            .iter()
            .filter(|(key, _)| key.eq_ignore_ascii_case(name))
            .count()
    }

    fn text(&self) -> String {
        String::from_utf8(self.body.clone()).expect("본문은 UTF-8")
    }
}

fn connect(addr: SocketAddr) -> TcpStream {
    // 이 PC에서 직전에 연결을 아주 많이 열고 닫았으면(시험을 연달아 수십 번 돌린 뒤 등) 새 연결에 쓸
    // 임시 포트가 잠깐 바닥나 AddrInUse(Windows 오류 10048)가 난다. 서버와 상관없는 일이므로 조금
    // 기다렸다가 다시 해 본다. 다른 오류는 바로 실패로 친다.
    let mut waited = 0;
    let stream = loop {
        match TcpStream::connect(addr) {
            Ok(stream) => break stream,
            Err(error) if error.kind() == ErrorKind::AddrInUse && waited < 150 => {
                waited += 1;
                thread::sleep(Duration::from_millis(100));
            }
            Err(error) => panic!("연결: {error:?}"),
        }
    };
    stream
        .set_read_timeout(Some(Duration::from_secs(20)))
        .expect("읽기 시간 제한");
    stream
        .set_write_timeout(Some(Duration::from_secs(20)))
        .expect("쓰기 시간 제한");
    stream
}

/// 상대가 닫을 때까지 읽는다. 중간에 오류가 나면 그때까지 받은 것을 돌려준다.
fn read_all(stream: &mut TcpStream) -> Vec<u8> {
    let mut received = Vec::new();
    let mut chunk = vec![0u8; 256 * 1024];
    loop {
        match stream.read(&mut chunk) {
            Ok(0) => break,
            Ok(count) => received.extend_from_slice(&chunk[..count]),
            Err(error) if error.kind() == ErrorKind::Interrupted => {}
            Err(_) => break,
        }
    }
    received
}

fn parse_reply(raw: Vec<u8>) -> Reply {
    let split = raw
        .windows(4)
        .position(|window| window == b"\r\n\r\n")
        .unwrap_or_else(|| panic!("응답 머리 부분이 없다: {:?}", String::from_utf8_lossy(&raw)));
    let head = String::from_utf8(raw[..split].to_vec()).expect("머리 부분은 UTF-8");
    let mut lines = head.split("\r\n");
    let status_line = lines.next().expect("상태 줄");
    let mut parts = status_line.splitn(3, ' ');
    assert_eq!(parts.next(), Some("HTTP/1.1"), "{status_line}");
    let status: u16 = parts
        .next()
        .and_then(|code| code.parse().ok())
        .unwrap_or_else(|| panic!("상태 코드가 없다: {status_line}"));
    let headers = lines
        .map(|line| {
            let (name, value) = line
                .split_once(": ")
                .unwrap_or_else(|| panic!("머리말 형식이 이상하다: {line:?}"));
            (name.to_string(), value.to_string())
        })
        .collect();
    Reply {
        status,
        headers,
        body: raw[split + 4..].to_vec(),
    }
}

/// 연결해서 요청을 보내고, 서버가 닫을 때까지 응답을 읽는다.
fn exchange(addr: SocketAddr, request: &[u8]) -> Reply {
    let mut stream = connect(addr);
    stream.write_all(request).expect("요청 보내기");
    parse_reply(read_all(&mut stream))
}

/// 조건이 참이 될 때까지 잠깐씩 기다린다.
fn wait_for(what: &str, mut condition: impl FnMut() -> bool) {
    let deadline = Instant::now() + Duration::from_secs(10);
    while !condition() {
        assert!(Instant::now() < deadline, "기다리다 시간 초과: {what}");
        thread::sleep(Duration::from_millis(10));
    }
}

/// 결정적인 의사난수 바이트열(시험 본문용).
fn pattern(length: usize) -> Vec<u8> {
    let mut state: u64 = 0x2545_f491_4f6c_dd1d;
    let mut bytes = Vec::with_capacity(length + 8);
    while bytes.len() < length {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        bytes.extend_from_slice(&state.to_le_bytes());
    }
    bytes.truncate(length);
    bytes
}

// ───────────────────────── 정상 동작 ─────────────────────────

#[test]
fn get_returns_page_with_security_headers() {
    let server = TestServer::start();
    let reply = server.get("/");
    assert_eq!(reply.status, 200);
    assert_eq!(reply.text(), PAGE);
    let length = PAGE.len().to_string();
    for (name, value) in [
        ("Content-Type", "text/html; charset=utf-8"),
        ("Content-Length", length.as_str()),
        ("Cache-Control", "no-store"),
        ("X-Content-Type-Options", "nosniff"),
        ("Referrer-Policy", "no-referrer"),
        ("X-Frame-Options", "DENY"),
        ("Cross-Origin-Resource-Policy", "same-origin"),
        ("Cross-Origin-Opener-Policy", "same-origin"),
        ("Content-Security-Policy", DEFAULT_CSP),
        ("Connection", "close"),
    ] {
        assert_eq!(reply.header(name), Some(value), "{name}");
        assert_eq!(reply.header_count(name), 1, "{name}");
    }
    assert_eq!(server.calls(), 1);
}

#[test]
fn error_replies_carry_the_same_security_headers() {
    let server = TestServer::start();
    let reply = server.raw("GET / HTTP/1.1\r\nHost: evil.example\r\n\r\n");
    assert_eq!(reply.status, 403);
    assert_eq!(
        reply.header("Content-Type"),
        Some("application/json; charset=utf-8")
    );
    for (name, value) in [
        ("Cache-Control", "no-store"),
        ("X-Content-Type-Options", "nosniff"),
        ("Referrer-Policy", "no-referrer"),
        ("X-Frame-Options", "DENY"),
        ("Cross-Origin-Resource-Policy", "same-origin"),
        ("Cross-Origin-Opener-Policy", "same-origin"),
        ("Content-Security-Policy", DEFAULT_CSP),
        ("Connection", "close"),
    ] {
        assert_eq!(reply.header(name), Some(value), "{name}");
    }
    assert!(
        reply.text().starts_with("{\"error\":\""),
        "{}",
        reply.text()
    );
}

#[test]
fn post_echoes_body() {
    let server = TestServer::start();
    let body = "한글 본문과 \0 바이트 \r\n\r\n 줄바꿈".as_bytes();
    let reply = server.post("/echo", &[], body);
    assert_eq!(reply.status, 200);
    assert_eq!(reply.body, body);
    assert_eq!(
        reply.header("Content-Type"),
        Some("application/octet-stream")
    );

    // 빈 본문도 된다.
    let reply = server.post("/echo", &[], b"");
    assert_eq!(reply.status, 200);
    assert!(reply.body.is_empty());
    assert_eq!(reply.header("Content-Length"), Some("0"));
}

#[test]
fn head_sends_length_without_body() {
    let server = TestServer::start();
    let reply = server.raw(&format!(
        "HEAD / HTTP/1.1\r\nHost: {}\r\n\r\n",
        server.host()
    ));
    assert_eq!(reply.status, 200);
    assert!(reply.body.is_empty());
    assert_eq!(
        reply.header("Content-Length"),
        Some(PAGE.len().to_string().as_str())
    );
    assert_eq!(
        reply.header("Content-Type"),
        Some("text/html; charset=utf-8")
    );

    // 오류 응답도 HEAD에는 본문 없이 간다.
    let reply = server.raw(&format!(
        "HEAD /missing HTTP/1.1\r\nHost: {}\r\n\r\n",
        server.host()
    ));
    assert_eq!(reply.status, 404);
    assert!(reply.body.is_empty());
    assert_ne!(reply.header("Content-Length"), Some("0"));

    // 서버가 거절한 HEAD도 마찬가지다.
    let reply = server.raw("HEAD / HTTP/1.1\r\nHost: evil.example\r\n\r\n");
    assert_eq!(reply.status, 403);
    assert!(reply.body.is_empty());
}

#[test]
fn query_is_split_and_decoded() {
    let server = TestServer::start();
    let reply = server.get("/describe?a=1&b=two+words&flag&empty=&a=again&x=1%3D2%26");
    assert_eq!(reply.status, 200);
    assert_eq!(
        reply.text(),
        "method=GET\npath=/describe\nquery=a=1|b=two words|flag=|empty=|a=again|x=1=2&\nbody=0\nx-test=-"
    );
}

#[test]
fn korean_path_and_query_are_decoded() {
    let server = TestServer::start();
    // "/시료/Cu 패드.tif?이름=구리 패드&조건=A+B" 를 브라우저가 보내는 꼴로.
    let reply = server.raw(&format!(
        "GET /%EC%8B%9C%EB%A3%8C/Cu%20%ED%8C%A8%EB%93%9C.tif?%EC%9D%B4%EB%A6%84=%EA%B5%AC%EB%A6%AC+%ED%8C%A8%EB%93%9C&%EC%A1%B0%EA%B1%B4=A%2BB HTTP/1.1\r\nHost: {}\r\nX-Test: %ED%95%9C%EA%B8%80\r\n\r\n",
        server.host()
    ));
    assert_eq!(reply.status, 200);
    assert_eq!(
        reply.text(),
        "method=GET\npath=/시료/Cu 패드.tif\nquery=이름=구리 패드|조건=A+B\nbody=0\nx-test=%ED%95%9C%EA%B8%80"
    );
    assert_eq!(
        pg_httpd::percent_decode("%ED%95%9C%EA%B8%80").as_deref(),
        Some("한글")
    );
}

#[test]
fn large_body_round_trip() {
    const SIZE: usize = 40 * 1024 * 1024;
    let server = TestServer::start_with(|config| config.max_body_bytes = 64 * 1024 * 1024);
    let body = pattern(SIZE);
    let request = server.post_bytes(
        "/api/echo",
        &[("X-Session-Token", server.token.as_str())],
        &body,
    );

    let started = Instant::now();
    let mut stream = connect(server.addr);
    stream.write_all(&request).expect("요청 보내기");
    drop(request);
    let raw = read_all(&mut stream);
    let elapsed = started.elapsed();

    let reply = parse_reply(raw);
    assert_eq!(reply.status, 200);
    assert_eq!(
        reply.header("Content-Length"),
        Some(SIZE.to_string().as_str())
    );
    assert_eq!(reply.body.len(), SIZE);
    assert!(reply.body == body, "돌아온 본문이 보낸 것과 다르다");
    let megabytes = (SIZE / (1024 * 1024)) as f64;
    eprintln!(
        "[측정] 큰 본문 왕복: {megabytes} MiB 올리고 {megabytes} MiB 내려받기 {:.0} ms (왕복 합산 {:.0} MiB/s)",
        elapsed.as_secs_f64() * 1000.0,
        2.0 * megabytes / elapsed.as_secs_f64()
    );
}

/// 수백 MB 본문을 받는 시험. 메모리를 300 MiB쯤(자리를 마지막으로 늘리는 순간에는 잠깐 560 MiB쯤)
/// 쓰므로 평소에는 돌리지 않는다:
/// `cargo test -p pg_httpd --test server -- --ignored huge_body --nocapture`
#[test]
#[ignore = "메모리를 300~560 MiB쯤 쓴다. 필요할 때만 --ignored로 돌린다."]
fn huge_body_ends_in_an_exact_allocation() {
    const MIB: usize = 1024 * 1024;
    const SIZE: usize = 300 * MIB;
    let server = Server::bind(ServerConfig {
        max_body_bytes: 512 * MIB,
        ..ServerConfig::default()
    })
    .expect("포트 열기");
    let addr = server.addr();
    let shutdown = server.shutdown_handle();
    let token = server.token().to_string();
    let handler = handler_fn(|request: &Request| {
        let sum: u64 = request.body.iter().map(|&byte| u64::from(byte)).sum();
        Response::text(
            200,
            format!("{} {} {sum}", request.body.len(), request.body.capacity()),
        )
    });
    let serving = thread::spawn(move || server.serve(handler));

    // 1 MiB 조각을 300번 보낸다(클라이언트가 300 MiB를 한꺼번에 쥐지 않게).
    let piece = pattern(MIB);
    let piece_sum: u64 = piece.iter().map(|&byte| u64::from(byte)).sum();
    let started = Instant::now();
    let mut stream = connect(addr);
    let head = format!(
        // /api/ 밖으로는 64 KiB까지만 보낼 수 있으므로 토큰을 붙여 /api/ 아래로 보낸다.
        "POST /api/upload HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nOrigin: http://127.0.0.1:{port}\r\nX-Session-Token: {token}\r\nContent-Length: {SIZE}\r\n\r\n",
        port = addr.port()
    );
    stream.write_all(head.as_bytes()).expect("머리 부분 보내기");
    for _ in 0..(SIZE / MIB) {
        stream.write_all(&piece).expect("본문 보내기");
    }
    let reply = parse_reply(read_all(&mut stream));
    let elapsed = started.elapsed();
    assert_eq!(reply.status, 200);
    // 받은 길이 = 잡은 자리 = 보낸 길이. 자리는 받은 만큼 두 배씩 늘리다가 마지막에 길이에 딱 맞춘다.
    assert_eq!(
        reply.text(),
        format!("{SIZE} {SIZE} {}", piece_sum * (SIZE / MIB) as u64)
    );
    eprintln!(
        "[측정] 300 MiB 올리기(받아서 합 계산까지) {:.0} ms ({:.0} MiB/s)",
        elapsed.as_secs_f64() * 1000.0,
        300.0 / elapsed.as_secs_f64()
    );
    shutdown.request();
    serving
        .join()
        .expect("서버 스레드")
        .expect("serve는 Ok로 끝나야 한다");
}

#[test]
fn body_exactly_at_the_limit_is_accepted() {
    let server = TestServer::start_with(|config| config.max_body_bytes = 1000);
    let reply = server.post("/echo", &[], &pattern(1000));
    assert_eq!(reply.status, 200);
    assert_eq!(reply.body, pattern(1000));
    let reply = server.post("/echo", &[], &pattern(1001));
    assert_eq!(reply.status, 413);
    assert_eq!(server.calls(), 1);
}

#[test]
fn many_concurrent_requests() {
    const CLIENTS: usize = 48;
    let server = Arc::new(TestServer::start());
    let barrier = Arc::new(Barrier::new(CLIENTS));
    let workers: Vec<_> = (0..CLIENTS)
        .map(|index| {
            let server = Arc::clone(&server);
            let barrier = Arc::clone(&barrier);
            thread::spawn(move || {
                barrier.wait();
                let body = pattern(1000 + index * 37);
                let reply = server.post(
                    &format!("/api/echo?i={index}"),
                    &[("X-Session-Token", server.token.as_str())],
                    &body,
                );
                assert_eq!(reply.status, 200, "{index}번");
                assert!(reply.body == body, "{index}번 본문이 섞였다");
                let reply = server.get(&format!("/describe?i={index}"));
                assert_eq!(reply.status, 200, "{index}번");
                assert!(
                    reply.text().contains(&format!("query=i={index}\n")),
                    "{index}번: {}",
                    reply.text()
                );
            })
        })
        .collect();
    for worker in workers {
        worker.join().expect("클라이언트 스레드");
    }
    assert_eq!(server.calls(), CLIENTS * 2);
}

#[test]
fn http_1_0_and_bare_lf_are_accepted() {
    let server = TestServer::start();
    let reply = server.raw(&format!("GET / HTTP/1.0\nHost: {}\n\n", server.host()));
    assert_eq!(reply.status, 200);
    assert_eq!(reply.text(), PAGE);
}

#[test]
fn no_content_and_bad_status_are_normalized() {
    let server = TestServer::start();
    let reply = server.get("/no-content");
    assert_eq!(reply.status, 204);
    assert!(reply.body.is_empty());
    assert_eq!(reply.header("Content-Length"), None);
    assert_eq!(reply.header("X-Note"), Some("empty"));
    assert_eq!(reply.header("Connection"), Some("close"));

    // 핸들러가 쓸 수 없는 상태 코드를 주면 500으로 바꾼다.
    let reply = server.get("/bad-status");
    assert_eq!(reply.status, 500);
    assert!(
        reply.text().starts_with("{\"error\":\""),
        "{}",
        reply.text()
    );
}

#[test]
fn token_and_base_url_look_right() {
    let first = Server::bind(ServerConfig::default()).expect("포트 열기");
    let second = Server::bind(ServerConfig::default()).expect("포트 열기");
    for server in [&first, &second] {
        assert_eq!(server.addr().ip().to_string(), "127.0.0.1");
        assert_ne!(server.port(), 0);
        assert_eq!(server.addr().port(), server.port());
        assert_eq!(
            server.base_url(),
            format!("http://127.0.0.1:{}/", server.port())
        );
        let token = server.token();
        assert_eq!(token.len(), 32);
        assert!(
            token
                .bytes()
                .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
        );
        // Debug 출력에 토큰이 새지 않는다.
        assert!(!format!("{server:?}").contains(token));
    }
    assert_ne!(first.token(), second.token());
    assert_ne!(first.port(), second.port());
}

#[test]
fn public_types_can_cross_threads() {
    fn assert_send<T: Send>() {}
    fn assert_send_sync<T: Send + Sync>() {}
    assert_send::<Server>();
    assert_send_sync::<ShutdownHandle>();
    assert_send_sync::<ServerConfig>();
    assert_send_sync::<Request>();
    assert_send_sync::<Response>();
    assert_send_sync::<Arc<dyn Handler>>();
}

/// 본문을 소유권째 받아 복사 없이 보관하는 핸들러.
#[derive(Default)]
struct KeepBody {
    /// 보관한 본문들.
    kept: Mutex<Vec<Vec<u8>>>,
    /// 서버가 넘겨준 요청 본문의 주소(as_ptr).
    handed_over: Mutex<Vec<usize>>,
}

impl Handler for KeepBody {
    fn handle(&self, _request: &Request) -> Response {
        Response::text(500, "서버가 handle_owned 대신 handle을 불렀다")
    }

    fn handle_owned(&self, mut request: Request) -> Response {
        self.handed_over
            .lock()
            .expect("잠금")
            .push(request.body.as_ptr() as usize);
        let body = std::mem::take(&mut request.body);
        let length = body.len();
        self.kept.lock().expect("잠금").push(body);
        Response::text(200, format!("{length}"))
    }
}

#[test]
fn handler_can_take_the_body_without_a_copy() {
    let server = Server::bind(ServerConfig::default()).expect("포트 열기");
    let addr = server.addr();
    let token = server.token().to_string();
    let shutdown = server.shutdown_handle();
    let app = Arc::new(KeepBody::default());
    let handler: Arc<dyn Handler> = app.clone();
    let serving = thread::spawn(move || server.serve(handler));

    let body = pattern(3 * 1024 * 1024 + 7);
    let mut request = format!(
        "POST /api/keep HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nOrigin: http://127.0.0.1:{port}\r\nX-Session-Token: {token}\r\nContent-Length: {}\r\n\r\n",
        body.len(),
        port = addr.port()
    )
    .into_bytes();
    request.extend_from_slice(&body);
    let reply = exchange(addr, &request);
    assert_eq!(reply.status, 200, "{}", reply.text());
    assert_eq!(reply.text(), body.len().to_string());

    let kept = app.kept.lock().expect("잠금");
    let handed_over = app.handed_over.lock().expect("잠금");
    assert_eq!(kept.len(), 1);
    assert!(kept[0] == body, "보관한 본문이 보낸 것과 다르다");
    // 보관한 Vec이 서버가 받은 바로 그 자리다(복사본이 아니다).
    assert_eq!(kept[0].as_ptr() as usize, handed_over[0]);
    drop(kept);
    drop(handed_over);

    shutdown.request();
    serving
        .join()
        .expect("서버 스레드")
        .expect("serve는 Ok로 끝나야 한다");
}

#[test]
fn default_handle_owned_lends_the_request_to_handle() {
    // handle만 구현한 핸들러(확인 exe의 App 등)는 예전처럼 &Request로 불린다.
    let handler = handler_fn(|request: &Request| Response::text(200, request.path.clone()));
    let response = handler.handle_owned(Request::new(pg_httpd::Method::Get, "/빌림").unwrap());
    assert_eq!(response.body(), "/빌림".as_bytes());
}

// ───────────────────────── Host · Origin · 세션 토큰 ─────────────────────────

#[test]
fn host_must_be_this_machine() {
    let server = TestServer::start();
    let port = server.port;
    // 받아 주는 Host
    for host in [
        format!("127.0.0.1:{port}"),
        format!("localhost:{port}"),
        format!("LOCALHOST:{port}"),
    ] {
        let reply = server.raw(&format!("GET / HTTP/1.1\r\nHost: {host}\r\n\r\n"));
        assert_eq!(reply.status, 200, "{host}");
    }
    assert_eq!(server.calls(), 3);
    // 거절하는 Host
    for host in [
        "evil.example".to_string(),
        format!("evil.example:{port}"),
        format!("127.0.0.1.evil.example:{port}"),
        "127.0.0.1".to_string(),
        format!("127.0.0.1:{}", port.wrapping_add(1)),
        format!("127.0.0.2:{port}"),
        format!("[::1]:{port}"),
        format!("127.0.0.1:{port}@evil.example"),
        String::new(),
    ] {
        let reply = server.raw(&format!("GET / HTTP/1.1\r\nHost: {host}\r\n\r\n"));
        assert_eq!(reply.status, 403, "{host:?}");
        assert!(reply.text().contains("127.0.0.1"), "{}", reply.text());
    }
    // Host가 아예 없음
    let reply = server.raw("GET / HTTP/1.1\r\nAccept: */*\r\n\r\n");
    assert_eq!(reply.status, 403);
    let reply = server.raw("GET / HTTP/1.0\r\n\r\n");
    assert_eq!(reply.status, 403);
    // Host가 두 번
    let reply = server.raw(&format!(
        "GET / HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nHost: 127.0.0.1:{port}\r\n\r\n"
    ));
    assert_eq!(reply.status, 400);
    let reply = server.raw(&format!(
        "GET / HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nhost: evil.example\r\n\r\n"
    ));
    assert_eq!(reply.status, 400);
    // 거절한 요청은 핸들러에 가지 않았다.
    assert_eq!(server.calls(), 3);
}

#[test]
fn post_requires_matching_origin() {
    let server = TestServer::start();
    let port = server.port;
    let post = |origin_line: &str| {
        server.raw(&format!(
            "POST /echo HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\n{origin_line}Content-Length: 4\r\n\r\nbody"
        ))
    };
    // 받아 주는 Origin
    for origin in [
        format!("http://127.0.0.1:{port}"),
        format!("http://localhost:{port}"),
    ] {
        let reply = post(&format!("Origin: {origin}\r\n"));
        assert_eq!(reply.status, 200, "{origin}");
        assert_eq!(reply.body, b"body");
    }
    assert_eq!(server.calls(), 2);
    // Origin 없음
    let reply = post("");
    assert_eq!(reply.status, 403);
    // 다른 Origin
    for origin in [
        "http://evil.example".to_string(),
        format!("http://evil.example:{port}"),
        format!("https://127.0.0.1:{port}"),
        format!("http://127.0.0.1:{}", port.wrapping_add(1)),
        format!("http://127.0.0.1:{port}/"),
        format!("http://127.0.0.1:{port}.evil.example"),
        "null".to_string(),
        String::new(),
    ] {
        let reply = post(&format!("Origin: {origin}\r\n"));
        assert_eq!(reply.status, 403, "{origin:?}");
        assert!(reply.text().contains("화면"), "{}", reply.text());
    }
    // 맞는 Origin과 다른 Origin을 함께 보내도 거절한다.
    let reply = post(&format!(
        "Origin: http://127.0.0.1:{port}\r\nOrigin: http://evil.example\r\n"
    ));
    assert_eq!(reply.status, 403);
    assert_eq!(server.calls(), 2);
}

#[test]
fn get_with_foreign_origin_is_rejected() {
    let server = TestServer::start();
    let port = server.port;
    let get = |origin: &str| {
        server.raw(&format!(
            "GET / HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nOrigin: {origin}\r\n\r\n"
        ))
    };
    assert_eq!(get(&format!("http://127.0.0.1:{port}")).status, 200);
    assert_eq!(get(&format!("http://localhost:{port}")).status, 200);
    assert_eq!(get("http://evil.example").status, 403);
    assert_eq!(get("null").status, 403);
    let reply = server.raw(&format!(
        "HEAD / HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nOrigin: http://evil.example\r\n\r\n"
    ));
    assert_eq!(reply.status, 403);
    assert_eq!(server.calls(), 2);
}

/// 다른 사이트의 화면이 브라우저를 시켜 보낼 수 있는 요청들. 실제 Chromium이 보낸 머리말을 옮겨 적었다.
/// 어느 것도 핸들러까지 가지 않아야 한다.
#[test]
fn requests_a_foreign_page_can_trigger_never_reach_the_handler() {
    let server = TestServer::start();
    let port = server.port;
    let other = format!("http://127.0.0.1:{}", port.wrapping_add(1));
    let host = server.host();
    let requests = [
        // WebSocket 연결 시도: GET인데 Origin이 붙는다. CORS 검사를 받지 않는 요청이라 서버가 막아야 한다.
        (
            403,
            format!(
                "GET /api/echo HTTP/1.1\r\nHost: {host}\r\nConnection: Upgrade\r\nUpgrade: websocket\r\nOrigin: {other}\r\nSec-WebSocket-Version: 13\r\nSec-WebSocket-Key: dGhlIHNhbXBsZSBub25jZQ==\r\n\r\n"
            ),
        ),
        // <form method=post> 제출: Referrer-Policy가 no-referrer인 화면에서는 Origin이 null로 온다.
        (
            403,
            format!(
                "POST /api/quit HTTP/1.1\r\nHost: {host}\r\nOrigin: null\r\nContent-Type: application/x-www-form-urlencoded\r\nContent-Length: 0\r\nSec-Fetch-Site: same-site\r\nSec-Fetch-Mode: navigate\r\n\r\n"
            ),
        ),
        // navigator.sendBeacon, fetch(mode: "no-cors"): 그 사이트의 Origin이 붙는다.
        (
            403,
            format!(
                "POST /api/quit HTTP/1.1\r\nHost: {host}\r\nOrigin: {other}\r\nContent-Type: text/plain;charset=UTF-8\r\nContent-Length: 1\r\nSec-Fetch-Site: same-site\r\nSec-Fetch-Mode: no-cors\r\n\r\nx"
            ),
        ),
        // <img src>: Origin 없이 오는 GET. /api/ 아래는 토큰이 없어 막힌다.
        (
            403,
            format!(
                "GET /api/echo HTTP/1.1\r\nHost: {host}\r\nSec-Fetch-Site: same-site\r\nSec-Fetch-Mode: no-cors\r\nSec-Fetch-Dest: image\r\n\r\n"
            ),
        ),
        // 토큰 머리말을 붙인 fetch 앞에 브라우저가 먼저 보내는 확인 요청(preflight).
        (
            405,
            format!(
                "OPTIONS /api/echo HTTP/1.1\r\nHost: {host}\r\nOrigin: {other}\r\nAccess-Control-Request-Method: POST\r\nAccess-Control-Request-Headers: x-session-token\r\n\r\n"
            ),
        ),
    ];
    for (expected, request) in &requests {
        let reply = server.raw(request);
        assert_eq!(reply.status, *expected, "{request}");
        // 다른 사이트가 응답을 읽어도 된다는 머리말은 어떤 경우에도 붙지 않는다.
        assert!(
            reply
                .headers
                .iter()
                .all(|(name, _)| !name.to_ascii_lowercase().starts_with("access-control-")),
            "{:?}",
            reply.headers
        );
        assert_eq!(
            reply.header("Cross-Origin-Resource-Policy"),
            Some("same-origin")
        );
    }
    assert_eq!(server.calls(), 0);
    assert!(!server.shutdown.is_requested());

    // 이 서버의 화면이 같은 방식으로 보낸 요청은 보통 GET으로 다룬다(WebSocket은 지원하지 않는다).
    let reply = server.raw(&format!(
        "GET /describe HTTP/1.1\r\nHost: {host}\r\nConnection: Upgrade\r\nUpgrade: websocket\r\nOrigin: http://{host}\r\n\r\n"
    ));
    assert_eq!(reply.status, 200);
    assert_eq!(reply.header("Connection"), Some("close"));
    assert_eq!(reply.header("Upgrade"), None);
}

#[test]
fn api_requires_session_token() {
    let server = TestServer::start();
    let token = server.token.clone();
    let get = |token_line: &str| {
        server.raw(&format!(
            "GET /api/describe HTTP/1.1\r\nHost: {}\r\n{token_line}\r\n",
            server.host()
        ))
    };
    // 맞는 토큰
    assert_eq!(get(&format!("X-Session-Token: {token}\r\n")).status, 200);
    assert_eq!(get(&format!("x-session-token:{token}\r\n")).status, 200);
    assert_eq!(server.calls(), 2);
    // 없음
    let reply = get("");
    assert_eq!(reply.status, 403);
    assert!(reply.text().contains("세션 토큰"), "{}", reply.text());
    // 틀림
    let mut wrong_last = token.clone().into_bytes();
    let last = wrong_last.len() - 1;
    wrong_last[last] = if wrong_last[last] == b'0' { b'1' } else { b'0' };
    let wrong_last = String::from_utf8(wrong_last).expect("ASCII");
    for bad in [
        wrong_last.as_str(),
        &token[..31],
        &format!("{token}0"),
        &token
            .to_ascii_uppercase()
            .replace(|c: char| c.is_ascii_digit(), "A"),
        "",
        "0",
    ] {
        let reply = get(&format!("X-Session-Token: {bad}\r\n"));
        assert_eq!(reply.status, 403, "{bad:?}");
        assert!(!reply.text().contains(&token));
    }
    // POST도 같다(Origin이 맞아도 토큰이 없으면 거절).
    assert_eq!(server.post("/api/echo", &[], b"x").status, 403);
    assert_eq!(
        server
            .post("/api/echo", &[("X-Session-Token", token.as_str())], b"x")
            .status,
        200
    );
    // 퍼센트 인코딩으로 /api/를 숨겨도 같은 검사를 받는다.
    let reply = server.get("/%61pi/describe");
    assert_eq!(reply.status, 403);
    // /api/ 밖은 토큰이 없어도 된다.
    assert_eq!(server.get("/describe").status, 200);
    assert_eq!(server.calls(), 4);
}

// ───────────────────────── 본문 길이와 요청 형식 ─────────────────────────

#[test]
fn body_over_limit_is_rejected_without_reading() {
    let server = TestServer::start_with(|config| config.max_body_bytes = 1024 * 1024);
    // 본문은 한 바이트도 보내지 않는다. 서버가 본문을 기다린다면 이 시험은 시간 제한(10초)에 걸린다.
    let started = Instant::now();
    let reply = server.raw(&format!(
        "POST /echo HTTP/1.1\r\nHost: {}\r\nOrigin: {}\r\nContent-Length: 1048577\r\n\r\n",
        server.host(),
        server.origin()
    ));
    assert_eq!(reply.status, 413);
    assert!(reply.text().contains("1 MiB"), "{}", reply.text());
    assert!(
        started.elapsed() < Duration::from_secs(5),
        "{:?}",
        started.elapsed()
    );

    // 터무니없이 큰 길이
    let reply = server.raw(&format!(
        "POST /echo HTTP/1.1\r\nHost: {}\r\nOrigin: {}\r\nContent-Length: 99999999999999999999999999\r\n\r\n",
        server.host(),
        server.origin()
    ));
    assert_eq!(reply.status, 413);
    assert_eq!(server.calls(), 0);
}

#[test]
fn large_body_to_an_open_path_is_refused_without_waiting() {
    // 세션 토큰 검사를 받지 않는 경로(/api/ 밖)에 큰 본문을 선언하면, 본문을 기다리거나 그만큼 자리를
    // 잡지 않고 바로 413이다. 전체 한도(max_body_bytes)는 일부러 크게 잡아 둔다.
    let server = TestServer::start_with(|config| config.max_body_bytes = 1usize << 31);
    let started = Instant::now();
    let reply = server.raw(&format!(
        "POST /x HTTP/1.1\r\nHost: {}\r\nOrigin: {}\r\nContent-Length: 1073741824\r\n\r\nab",
        server.host(),
        server.origin()
    ));
    assert_eq!(reply.status, 413, "{}", reply.text());
    assert!(reply.text().contains("64 KiB"), "{}", reply.text());
    assert!(
        started.elapsed() < Duration::from_secs(5),
        "{:?}",
        started.elapsed()
    );
    assert_eq!(server.calls(), 0);

    // 한도 안쪽은 그대로 받는다.
    let reply = server.post("/echo", &[], &pattern(64 * 1024));
    assert_eq!(reply.status, 200);
    assert!(reply.body == pattern(64 * 1024));
    let reply = server.post("/echo", &[], &pattern(64 * 1024 + 1));
    assert_eq!(reply.status, 413);
    // /api/ 아래(토큰이 맞는 요청)는 64 KiB를 넘어도 받는다.
    let body = pattern(300 * 1024);
    let reply = server.post(
        "/api/echo",
        &[("X-Session-Token", server.token.as_str())],
        &body,
    );
    assert_eq!(reply.status, 200);
    assert!(reply.body == body);
    assert_eq!(server.calls(), 2);
}

#[test]
fn get_or_head_with_a_body_gets_400() {
    let server = TestServer::start();
    for method in ["GET", "HEAD"] {
        let reply = server.raw(&format!(
            "{method} / HTTP/1.1\r\nHost: {}\r\nContent-Length: 10\r\n\r\n0123456789",
            server.host()
        ));
        assert_eq!(reply.status, 400, "{method}");
        if method == "GET" {
            assert!(reply.text().contains("본문"), "{}", reply.text());
        }
    }
    assert_eq!(server.calls(), 0);
    // 길이 0은 본문이 없는 것과 같다.
    let reply = server.raw(&format!(
        "GET / HTTP/1.1\r\nHost: {}\r\nContent-Length: 0\r\n\r\n",
        server.host()
    ));
    assert_eq!(reply.status, 200);
}

#[test]
fn rejected_upload_still_delivers_the_answer() {
    // 한도를 넘는 본문을 실제로 끝까지 보내는 클라이언트(브라우저가 이렇게 한다)도 413 응답을 받아야 한다.
    let server = TestServer::start_with(|config| config.max_body_bytes = 1024 * 1024);
    let body = vec![b'x'; 8 * 1024 * 1024];
    let mut stream = connect(server.addr);
    let head = format!(
        "POST /echo HTTP/1.1\r\nHost: {}\r\nOrigin: {}\r\nContent-Length: {}\r\n\r\n",
        server.host(),
        server.origin(),
        body.len()
    );
    stream.write_all(head.as_bytes()).expect("머리 부분 보내기");
    let wrote = stream.write_all(&body);
    let reply = parse_reply(read_all(&mut stream));
    assert_eq!(reply.status, 413);
    assert!(
        wrote.is_ok(),
        "서버가 남은 본문을 받아 버려 주어야 한다: {wrote:?}"
    );
    assert_eq!(server.calls(), 0);
}

#[test]
fn extra_bytes_after_request_do_not_break_the_answer() {
    let server = TestServer::start();
    let mut request = format!("GET / HTTP/1.1\r\nHost: {}\r\n\r\n", server.host()).into_bytes();
    request.extend(std::iter::repeat_n(b'Z', 300_000));
    let reply = exchange(server.addr, &request);
    assert_eq!(reply.status, 200);
    assert_eq!(reply.text(), PAGE);

    // 본문 뒤에 더 붙어 온 것도 버린다.
    let mut request = server.post_bytes("/echo", &[], b"12345");
    request.extend_from_slice(b"GET /panic HTTP/1.1\r\n\r\n");
    let reply = exchange(server.addr, &request);
    assert_eq!(reply.status, 200);
    assert_eq!(reply.body, b"12345");
    assert_eq!(server.calls(), 2);
}

#[test]
fn post_without_length_gets_411() {
    let server = TestServer::start();
    for method in ["POST", "PUT"] {
        let reply = server.raw(&format!(
            "{method} /echo HTTP/1.1\r\nHost: {}\r\nOrigin: {}\r\n\r\n",
            server.host(),
            server.origin()
        ));
        assert_eq!(reply.status, 411, "{method}");
        assert!(reply.text().contains("Content-Length"), "{}", reply.text());
    }
    assert_eq!(server.calls(), 0);
}

#[test]
fn transfer_encoding_gets_501() {
    let server = TestServer::start();
    for encoding in ["chunked", "gzip, chunked", "identity"] {
        let reply = server.raw(&format!(
            "POST /echo HTTP/1.1\r\nHost: {}\r\nOrigin: {}\r\nTransfer-Encoding: {encoding}\r\n\r\n5\r\nhello\r\n0\r\n\r\n",
            server.host(),
            server.origin()
        ));
        assert_eq!(reply.status, 501, "{encoding}");
    }
    // Content-Length가 함께 있어도 받지 않는다.
    let reply = server.raw(&format!(
        "POST /echo HTTP/1.1\r\nHost: {}\r\nOrigin: {}\r\nContent-Length: 5\r\nTransfer-Encoding: chunked\r\n\r\nhello",
        server.host(),
        server.origin()
    ));
    assert_eq!(reply.status, 501);
    assert_eq!(server.calls(), 0);
}

#[test]
fn unknown_methods_get_405() {
    let server = TestServer::start();
    for method in [
        "DELETE", "PATCH", "OPTIONS", "TRACE", "CONNECT", "get", "BREW",
    ] {
        let reply = server.raw(&format!(
            "{method} / HTTP/1.1\r\nHost: {}\r\nOrigin: {}\r\n\r\n",
            server.host(),
            server.origin()
        ));
        assert_eq!(reply.status, 405, "{method}");
        assert_eq!(reply.header("Allow"), Some("GET, HEAD, POST"), "{method}");
    }
    // PUT은 길이가 있으면 405다(길이가 없으면 411).
    let reply = server.raw(&format!(
        "PUT /echo HTTP/1.1\r\nHost: {}\r\nOrigin: {}\r\nContent-Length: 2\r\n\r\nhi",
        server.host(),
        server.origin()
    ));
    assert_eq!(reply.status, 405);
    // 다른 사이트의 화면이 보내는 사전 확인 요청(CORS preflight)도 여기서 막힌다.
    let reply = server.raw(&format!(
        "OPTIONS /api/echo HTTP/1.1\r\nHost: {}\r\nOrigin: http://evil.example\r\nAccess-Control-Request-Method: POST\r\nAccess-Control-Request-Headers: x-session-token\r\n\r\n",
        server.host()
    ));
    assert_eq!(reply.status, 405);
    assert_eq!(reply.header("Access-Control-Allow-Origin"), None);
    assert_eq!(server.calls(), 0);
}

#[test]
fn malformed_request_lines_get_400() {
    let server = TestServer::start();
    let host = server.host();
    for request_line in [
        "GARBAGE",
        "GET /",
        "GET",
        "GET / HTTP/1.1 extra",
        "GET  / HTTP/1.1",
        "GET / http/1.1",
        "GET / HTTP/1",
        "GET index.html HTTP/1.1",
        "GET * HTTP/1.1",
        "GET http://127.0.0.1/ HTTP/1.1",
        "GE(T / HTTP/1.1",
        "GET /a\tb HTTP/1.1",
        "",
    ] {
        let reply = server.raw(&format!("{request_line}\r\nHost: {host}\r\n\r\n"));
        assert_eq!(reply.status, 400, "{request_line:?}");
        assert!(
            reply.text().starts_with("{\"error\":\""),
            "{}",
            reply.text()
        );
    }
    // 지원하지 않는 HTTP 버전
    for version in ["HTTP/2.0", "HTTP/0.9", "HTTP/1.2"] {
        let reply = server.raw(&format!("GET / {version}\r\nHost: {host}\r\n\r\n"));
        assert_eq!(reply.status, 505, "{version}");
    }
    // 머리말 형식 오류
    for header_line in [
        "NoColon",
        ": no-name",
        "Bad Name: v",
        " folded: v",
        "X: a\0b",
    ] {
        let reply = server.raw(&format!(
            "GET / HTTP/1.1\r\nHost: {host}\r\n{header_line}\r\n\r\n"
        ));
        assert_eq!(reply.status, 400, "{header_line:?}");
    }
    assert_eq!(server.calls(), 0);
}

#[test]
fn bad_percent_encoding_gets_400() {
    let server = TestServer::start();
    for target in [
        "/%",
        "/%zz",
        "/100%",
        "/%ff",
        "/%ED%95",
        "/describe?a=%",
        "/describe?a=%ff",
        "/a%00b",
        "/a%0d%0aX-Injected:%201",
        "/a/../b",
        "/%2e%2e/secret",
        "/a/..%5C..%5Csecret",
    ] {
        let reply = server.get(target);
        assert_eq!(reply.status, 400, "{target}");
    }
    assert_eq!(server.calls(), 0);
}

#[test]
fn too_many_or_too_large_headers_get_431() {
    let server = TestServer::start();
    let host = server.host();
    let with_headers = |count: usize| {
        let mut request = format!("GET / HTTP/1.1\r\nHost: {host}\r\n");
        for index in 1..count {
            request.push_str(&format!("X-Fill-{index}: v\r\n"));
        }
        request.push_str("\r\n");
        request
    };
    // 딱 100개(Host 포함)는 받고, 101개는 거절한다.
    assert_eq!(server.raw(&with_headers(100)).status, 200);
    assert_eq!(server.raw(&with_headers(101)).status, 431);

    // 머리 부분 전체가 16 KiB를 넘으면 거절한다.
    let big = format!(
        "GET / HTTP/1.1\r\nHost: {host}\r\nX-Big: {}\r\n\r\n",
        "a".repeat(17 * 1024)
    );
    assert_eq!(server.raw(&big).status, 431);
    // 한도 바로 아래는 받는다.
    let prefix = format!("GET / HTTP/1.1\r\nHost: {host}\r\nX-Big: ");
    let fits = format!(
        "{prefix}{}\r\n\r\n",
        "a".repeat(16 * 1024 - prefix.len() - 4)
    );
    assert_eq!(fits.len(), 16 * 1024);
    assert_eq!(server.raw(&fits).status, 200);
    let over = format!(
        "{prefix}{}\r\n\r\n",
        "a".repeat(16 * 1024 - prefix.len() - 3)
    );
    assert_eq!(over.len(), 16 * 1024 + 1);
    assert_eq!(server.raw(&over).status, 431);

    // 첫 줄(주소)만으로 한도를 넘으면 414다.
    let long_target = format!(
        "GET /{} HTTP/1.1\r\nHost: {host}\r\n\r\n",
        "a".repeat(20 * 1024)
    );
    assert_eq!(server.raw(&long_target).status, 414);

    // 끝없이 머리말만 보내는 상대도 한도에서 끊긴다.
    let mut stream = connect(server.addr);
    stream
        .write_all(format!("GET / HTTP/1.1\r\nHost: {host}\r\n").as_bytes())
        .expect("보내기");
    let filler = format!("X-Fill: {}\r\n", "b".repeat(1000));
    for _ in 0..64 {
        if stream.write_all(filler.as_bytes()).is_err() {
            break;
        }
    }
    let reply = parse_reply(read_all(&mut stream));
    assert_eq!(reply.status, 431);
    assert_eq!(server.calls(), 2);
}

#[test]
fn duplicate_or_invalid_content_length_gets_400() {
    let server = TestServer::start();
    let send = |length_lines: &str| {
        server.raw(&format!(
            "POST /echo HTTP/1.1\r\nHost: {}\r\nOrigin: {}\r\n{length_lines}\r\nhello",
            server.host(),
            server.origin()
        ))
    };
    assert_eq!(send("Content-Length: 5\r\n").status, 200);
    assert_eq!(
        send("Content-Length: 5\r\nContent-Length: 5\r\n").status,
        400
    );
    assert_eq!(
        send("Content-Length: 5\r\ncontent-length: 50\r\n").status,
        400
    );
    for value in ["abc", "-5", "+5", "5, 5", "5 5", "0x5", "5.0", ""] {
        let reply = send(&format!("Content-Length: {value}\r\n"));
        assert_eq!(reply.status, 400, "{value:?}");
    }
    assert_eq!(server.calls(), 1);
}

#[test]
fn body_cut_short_gets_400() {
    let server = TestServer::start();
    let mut stream = connect(server.addr);
    let head = format!(
        "POST /echo HTTP/1.1\r\nHost: {}\r\nOrigin: {}\r\nContent-Length: 100\r\n\r\n",
        server.host(),
        server.origin()
    );
    stream.write_all(head.as_bytes()).expect("보내기");
    stream.write_all(b"0123456789").expect("보내기");
    // 더 보내지 않겠다고 알린다(보내는 쪽만 닫는다).
    stream.shutdown(Shutdown::Write).expect("닫기");
    let reply = parse_reply(read_all(&mut stream));
    assert_eq!(reply.status, 400);
    assert!(reply.text().contains("끊겼습니다"), "{}", reply.text());

    // 머리 부분이 끝나기 전에 닫아도 400이다.
    let mut stream = connect(server.addr);
    stream
        .write_all(b"GET / HTTP/1.1\r\nHost: 127.0.0")
        .expect("보내기");
    stream.shutdown(Shutdown::Write).expect("닫기");
    let reply = parse_reply(read_all(&mut stream));
    assert_eq!(reply.status, 400);
    assert_eq!(server.calls(), 0);
}

#[test]
fn garbage_requests_always_get_an_answer() {
    // 망가진 요청을 160가지 보내도 서버가 죽거나 멈추지 않고, 매번 형식에 맞는 응답을 준다.
    // 난수는 고정된 씨앗으로 만들어 매번 같은 입력이 나온다. 해석 함수만 따로 2만 번 흔드는 시험은
    // src/request.rs에 있다. 여기서는 횟수를 늘리지 않는다: 연결 하나마다 이 PC의 임시 포트 하나가
    // 2분쯤 묶이므로(Windows의 TIME_WAIT), 너무 많이 열면 다른 시험의 연결이 실패할 수 있다.
    let server = TestServer::start();
    let valid = server.post_bytes(
        "/api/echo?x=1&y=%ED%95%9C",
        &[("X-Session-Token", server.token.as_str())],
        b"0123456789",
    );
    let mut state: u64 = 0x1234_5678_9abc_def1;
    let mut next = move || {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        state
    };
    let mut statuses = std::collections::BTreeMap::new();
    for round in 0..160 {
        let mut bytes: Vec<u8> = if round % 4 == 0 {
            (0..(1 + next() % 300))
                .map(|_| (next() >> 32) as u8)
                .collect()
        } else {
            valid.clone()
        };
        for _ in 0..(1 + next() % 4) {
            if bytes.is_empty() {
                break;
            }
            let at = (next() as usize) % bytes.len();
            match next() % 4 {
                0 => bytes[at] = (next() >> 24) as u8,
                1 => {
                    bytes.remove(at);
                }
                2 => bytes.insert(at, (next() >> 24) as u8),
                _ => bytes.truncate(at),
            }
        }
        if bytes.is_empty() {
            bytes.push(b'G');
        }
        let mut stream = connect(server.addr);
        let _ = stream.write_all(&bytes);
        // 더 보낼 것이 없다고 알린다. 서버는 시간 제한을 기다리지 않고 바로 답해야 한다.
        let _ = stream.shutdown(Shutdown::Write);
        let raw = read_all(&mut stream);
        assert!(
            !raw.is_empty(),
            "{round}번째 요청에 응답이 없다: {:?}",
            String::from_utf8_lossy(&bytes)
        );
        let reply = parse_reply(raw);
        assert!(
            (200..=599).contains(&reply.status),
            "{round}번째: {}",
            reply.status
        );
        assert_eq!(reply.header("Connection"), Some("close"));
        assert_eq!(reply.header("X-Content-Type-Options"), Some("nosniff"));
        if !reply.body.is_empty() {
            assert_eq!(
                reply.header("Content-Length"),
                Some(reply.body.len().to_string().as_str()),
                "{round}번째"
            );
        }
        *statuses.entry(reply.status).or_insert(0usize) += 1;
    }
    // 여러 갈래의 거절이 실제로 일어났는지 본다(시험이 한 가지 길만 밟지 않았다는 확인).
    assert!(statuses.len() >= 3, "{statuses:?}");
    assert!(statuses.contains_key(&400), "{statuses:?}");
    // 서버는 여전히 정상이다.
    assert_eq!(server.get("/").status, 200);
    let reply = exchange(server.addr, &valid);
    assert_eq!(reply.status, 200);
    assert_eq!(reply.body, b"0123456789");
}

// ───────────────────────── 시간 제한 ─────────────────────────

#[test]
fn silent_connection_is_dropped_after_timeout() {
    let server = TestServer::start_with(|config| config.read_timeout = Duration::from_millis(400));
    let started = Instant::now();
    let mut stream = connect(server.addr);
    // 아무것도 보내지 않고 기다린다. 서버가 응답 없이 연결을 닫아야 한다.
    let received = read_all(&mut stream);
    let waited = started.elapsed();
    assert!(
        received.is_empty(),
        "{:?}",
        String::from_utf8_lossy(&received)
    );
    assert!(waited >= Duration::from_millis(300), "{waited:?}");
    assert!(waited < Duration::from_secs(6), "{waited:?}");
    assert_eq!(server.calls(), 0);
    // 그 뒤에도 서버는 정상이다.
    assert_eq!(server.get("/").status, 200);
}

#[test]
fn stalled_head_gets_408() {
    let server = TestServer::start_with(|config| config.read_timeout = Duration::from_millis(400));
    let started = Instant::now();
    let mut stream = connect(server.addr);
    stream
        .write_all(format!("GET / HTTP/1.1\r\nHost: {}\r\n", server.host()).as_bytes())
        .expect("보내기");
    // 빈 줄을 보내지 않고 기다린다.
    let reply = parse_reply(read_all(&mut stream));
    let waited = started.elapsed();
    assert_eq!(reply.status, 408);
    assert!(waited >= Duration::from_millis(300), "{waited:?}");
    assert!(waited < Duration::from_secs(6), "{waited:?}");
    assert_eq!(server.calls(), 0);
}

#[test]
fn slow_drip_cannot_hold_the_head_open_forever() {
    // 제한 시간보다 짧은 간격으로 한 글자씩 보내도, 머리 부분 전체에 걸린 시간 제한에 걸린다.
    let server = TestServer::start_with(|config| config.read_timeout = Duration::from_millis(600));
    let started = Instant::now();
    let mut stream = connect(server.addr);
    stream.write_all(b"GET / HTTP/1.1\r\n").expect("보내기");
    let dripper = {
        let mut stream = stream.try_clone().expect("복제");
        thread::spawn(move || {
            for _ in 0..80 {
                if stream.write_all(b"X").is_err() {
                    break;
                }
                thread::sleep(Duration::from_millis(100));
            }
        })
    };
    let reply = parse_reply(read_all(&mut stream));
    let waited = started.elapsed();
    assert_eq!(reply.status, 408);
    assert!(waited < Duration::from_secs(8), "{waited:?}");
    drop(stream);
    dripper.join().expect("흘려 보내는 스레드");
}

#[test]
fn stalled_body_gets_408() {
    let server = TestServer::start_with(|config| config.read_timeout = Duration::from_millis(400));
    let mut stream = connect(server.addr);
    let head = format!(
        "POST /echo HTTP/1.1\r\nHost: {}\r\nOrigin: {}\r\nContent-Length: 100\r\n\r\n0123456789",
        server.host(),
        server.origin()
    );
    stream.write_all(head.as_bytes()).expect("보내기");
    let reply = parse_reply(read_all(&mut stream));
    assert_eq!(reply.status, 408);
    assert_eq!(server.calls(), 0);
}

#[test]
fn slow_drip_cannot_hold_the_body_open_forever() {
    // 읽기 시간 제한보다 짧은 간격(20 ms)으로 한 바이트씩 보내도, 본문 전체에 걸린 시한
    // (읽기 시간 제한 + 길이를 최소 전송률로 나눈 시간)에 걸려 408이다. 예전에는 1000바이트를 다
    // 보낼 때까지(20초) 연결이 붙잡혀 있었다.
    let server = TestServer::start_with(|config| config.read_timeout = Duration::from_millis(300));
    let started = Instant::now();
    let mut stream = connect(server.addr);
    stream.set_nodelay(true).expect("nodelay");
    let head = format!(
        "POST /api/echo HTTP/1.1\r\nHost: {}\r\nOrigin: {}\r\nX-Session-Token: {}\r\nContent-Length: 1000\r\n\r\n",
        server.host(),
        server.origin(),
        server.token
    );
    stream.write_all(head.as_bytes()).expect("보내기");
    let dripper = {
        let mut stream = stream.try_clone().expect("복제");
        thread::spawn(move || {
            for _ in 0..1000 {
                if stream.write_all(b"x").is_err() {
                    break;
                }
                thread::sleep(Duration::from_millis(20));
            }
        })
    };
    let reply = parse_reply(read_all(&mut stream));
    let waited = started.elapsed();
    assert_eq!(reply.status, 408, "{}", reply.text());
    assert!(waited < Duration::from_secs(5), "{waited:?}");
    assert_eq!(server.calls(), 0);
    drop(stream);
    dripper.join().expect("흘려 보내는 스레드");
}

// ───────────────────────── 핸들러 오류 ─────────────────────────

#[test]
fn handler_panic_becomes_500_and_server_survives() {
    let server = TestServer::start();
    for _ in 0..3 {
        let reply = server.get("/panic");
        assert_eq!(reply.status, 500);
        assert_eq!(
            reply.header("Content-Type"),
            Some("application/json; charset=utf-8")
        );
        assert!(
            reply.text().starts_with("{\"error\":\""),
            "{}",
            reply.text()
        );
        // panic 문구가 응답에 새지 않는다.
        assert!(!reply.text().contains("시험용"), "{}", reply.text());
    }
    // 서버는 계속 돈다.
    let reply = server.get("/");
    assert_eq!(reply.status, 200);
    assert_eq!(reply.text(), PAGE);
    assert_eq!(
        server.post("/echo", &[], b"still alive").body,
        b"still alive"
    );
    assert_eq!(server.calls(), 5);
}

#[test]
fn header_with_line_break_is_dropped() {
    let server = TestServer::start();
    let reply = server.get("/split");
    assert_eq!(reply.status, 200);
    assert_eq!(reply.text(), "split");
    assert_eq!(reply.header("X-Good"), Some("ok"));
    assert_eq!(reply.header("X-Bad"), None);
    assert_eq!(reply.header("X-Injected"), None);
}

#[test]
fn handler_can_replace_default_headers_but_not_framing() {
    let server = TestServer::start();
    let reply = server.get("/override");
    assert_eq!(reply.status, 200);
    assert_eq!(reply.text(), "override");
    assert_eq!(reply.header("Cache-Control"), Some("max-age=60"));
    assert_eq!(reply.header_count("Cache-Control"), 1);
    assert_eq!(reply.header("Content-Length"), Some("8"));
    assert_eq!(reply.header_count("Content-Length"), 1);
    assert_eq!(reply.header("Connection"), Some("close"));
    assert_eq!(reply.header_count("Connection"), 1);
}

#[test]
fn expect_100_continue_is_answered() {
    let server = TestServer::start();
    let mut stream = connect(server.addr);
    let head = format!(
        "POST /echo HTTP/1.1\r\nHost: {}\r\nOrigin: {}\r\nContent-Length: 5\r\nExpect: 100-continue\r\n\r\n",
        server.host(),
        server.origin()
    );
    stream.write_all(head.as_bytes()).expect("보내기");
    let mut interim = [0u8; 25];
    stream.read_exact(&mut interim).expect("100 Continue 받기");
    assert_eq!(&interim, b"HTTP/1.1 100 Continue\r\n\r\n");
    stream.write_all(b"hello").expect("본문 보내기");
    let reply = parse_reply(read_all(&mut stream));
    assert_eq!(reply.status, 200);
    assert_eq!(reply.body, b"hello");

    // 거절할 요청에는 100 Continue 없이 바로 답한다.
    let reply = server.raw(&format!(
        "POST /echo HTTP/1.1\r\nHost: {}\r\nOrigin: http://evil.example\r\nContent-Length: 5\r\nExpect: 100-continue\r\n\r\n",
        server.host()
    ));
    assert_eq!(reply.status, 403);

    // 모르는 Expect 값
    let reply = server.raw(&format!(
        "POST /echo HTTP/1.1\r\nHost: {}\r\nOrigin: {}\r\nContent-Length: 5\r\nExpect: something-else\r\n\r\nhello",
        server.host(),
        server.origin()
    ));
    assert_eq!(reply.status, 417);
    assert_eq!(server.calls(), 1);
}

// ───────────────────────── 종료 ─────────────────────────

#[test]
fn shutdown_from_another_thread_ends_serve() {
    let server = TestServer::start();
    assert_eq!(server.get("/").status, 200);
    let addr = server.addr;
    let shutdown = server.shutdown.clone();
    assert!(!shutdown.is_requested());
    let took = server.stop();
    assert!(took < Duration::from_secs(3), "{took:?}");
    assert!(shutdown.is_requested());
    // 여러 번 불러도 되고, 끝난 뒤에 불러도 된다.
    shutdown.request();
    shutdown.request();
    // serve가 돌아온 뒤에는 포트가 닫혀 있어 같은 포트를 다시 열 수 있다.
    let reopened = TcpListener::bind(addr);
    assert!(reopened.is_ok(), "{reopened:?}");
}

#[test]
fn shutdown_requested_before_serve_returns_immediately() {
    let server = Server::bind(ServerConfig::default()).expect("포트 열기");
    let shutdown = server.shutdown_handle();
    shutdown.request();
    let started = Instant::now();
    server
        .serve(handler_fn(|_request: &Request| Response::empty(204)))
        .expect("serve");
    assert!(started.elapsed() < Duration::from_secs(3));
}

#[test]
fn shutdown_from_handler_still_answers_then_ends_serve() {
    let server = TestServer::start();
    let reply = server.post(
        "/api/quit",
        &[("X-Session-Token", server.token.as_str())],
        b"",
    );
    // 종료를 부른 요청의 응답은 끝까지 온다.
    assert_eq!(reply.status, 200);
    assert_eq!(reply.text(), "{\"ok\":true}");
    server
        .wait_until_stopped(Duration::from_secs(5))
        .expect("serve는 Ok로 끝나야 한다");
    assert!(server.shutdown.is_requested());
}

#[test]
fn shutdown_does_not_wait_for_idle_connections() {
    // 브라우저는 요청 없이 연결만 미리 열어 두곤 한다. 그런 연결 때문에 종료가 늦어지면 안 된다.
    let server = TestServer::start_with(|config| {
        config.read_timeout = Duration::from_secs(30);
        config.shutdown_grace = Duration::from_secs(15);
    });
    let mut idle_one = connect(server.addr);
    let mut idle_two = connect(server.addr);
    // 뒤따라 보낸 요청이 처리됐다면 앞의 두 연결은 이미 서버가 받아 둔 것이다.
    assert_eq!(server.get("/").status, 200);
    let took = server.stop();
    assert!(took < Duration::from_secs(3), "{took:?}");
    // 가만히 있던 연결은 응답 없이 끊겼다.
    assert!(read_all(&mut idle_one).is_empty());
    assert!(read_all(&mut idle_two).is_empty());
}

#[test]
fn shutdown_gives_up_on_stuck_connections_after_grace() {
    let server = TestServer::start_with(|config| {
        config.read_timeout = Duration::from_secs(30);
        config.shutdown_grace = Duration::from_millis(500);
    });
    // 요청을 보내다 만 연결. 서버는 나머지를 기다리는 중이다.
    let mut stuck = connect(server.addr);
    stuck.write_all(b"GET / HTTP/1.1\r\n").expect("보내기");
    assert_eq!(server.get("/").status, 200);
    // 서버가 위 조각을 읽을 시간을 준다.
    thread::sleep(Duration::from_millis(300));
    let took = server.stop();
    // 유예 시간만큼은 기다려 주고, 그 뒤에는 강제로 닫고 돌아온다.
    assert!(took >= Duration::from_millis(400), "{took:?}");
    assert!(took < Duration::from_secs(5), "{took:?}");
    assert!(read_all(&mut stuck).is_empty());
}

#[test]
fn in_flight_request_finishes_during_shutdown() {
    // 처리 중이던 요청은 유예 시간 안에 끝나면 응답을 받는다.
    let server = Server::bind(ServerConfig::default()).expect("포트 열기");
    let addr = server.addr();
    let shutdown = server.shutdown_handle();
    let (entered_tx, entered_rx) = mpsc::channel();
    let entered_tx = Mutex::new(entered_tx);
    let handler = handler_fn(move |_request: &Request| {
        let _ = entered_tx.lock().expect("잠금").send(());
        thread::sleep(Duration::from_millis(600));
        Response::text(200, "늦은 응답")
    });
    let (done_tx, done_rx) = mpsc::channel();
    thread::spawn(move || {
        let _ = done_tx.send(server.serve(handler));
    });
    let client = thread::spawn(move || {
        exchange(
            addr,
            format!(
                "GET /slow HTTP/1.1\r\nHost: 127.0.0.1:{}\r\n\r\n",
                addr.port()
            )
            .as_bytes(),
        )
    });
    entered_rx
        .recv_timeout(Duration::from_secs(10))
        .expect("핸들러가 불려야 한다");
    shutdown.request();
    let reply = client.join().expect("클라이언트 스레드");
    assert_eq!(reply.status, 200);
    assert_eq!(reply.text(), "늦은 응답");
    done_rx
        .recv_timeout(Duration::from_secs(10))
        .expect("serve가 돌아와야 한다")
        .expect("serve는 Ok로 끝나야 한다");
}

#[test]
fn slow_handler_is_not_cut_off_and_does_not_block_other_requests() {
    // 분석처럼 오래 걸리는 핸들러: 읽기·쓰기 시간 제한보다 오래 걸려도 응답이 그대로 간다.
    // 그동안 들어온 다른 요청은 기다리지 않고 처리된다.
    let server = Server::bind(ServerConfig {
        read_timeout: Duration::from_millis(150),
        write_timeout: Duration::from_millis(150),
        ..ServerConfig::default()
    })
    .expect("포트 열기");
    let addr = server.addr();
    let host = format!("127.0.0.1:{}", addr.port());
    let shutdown = server.shutdown_handle();
    let (entered_tx, entered_rx) = mpsc::channel();
    let entered_tx = Mutex::new(entered_tx);
    // 느린 핸들러는 시험이 "이제 끝내라"고 알릴 때까지 붙잡혀 있다(시간에 기대지 않고 순서를 정한다).
    let (release_tx, release_rx) = mpsc::channel::<()>();
    let release_rx = Mutex::new(release_rx);
    let handler = handler_fn(move |request: &Request| {
        if request.path == "/slow" {
            let _ = entered_tx.lock().expect("잠금").send(());
            let _ = release_rx
                .lock()
                .expect("잠금")
                .recv_timeout(Duration::from_secs(15));
        }
        Response::text(200, request.path.clone())
    });
    let serving = thread::spawn(move || server.serve(handler));

    let slow = {
        let host = host.clone();
        thread::spawn(move || {
            exchange(
                addr,
                format!("GET /slow HTTP/1.1\r\nHost: {host}\r\n\r\n").as_bytes(),
            )
        })
    };
    entered_rx
        .recv_timeout(Duration::from_secs(10))
        .expect("핸들러가 불려야 한다");

    // 느린 요청이 아직 처리 중인데도 다른 요청은 답을 받는다.
    let quick = exchange(
        addr,
        format!("GET /quick HTTP/1.1\r\nHost: {host}\r\n\r\n").as_bytes(),
    );
    assert_eq!(quick.status, 200);
    assert_eq!(quick.text(), "/quick");
    assert!(!slow.is_finished(), "느린 요청은 아직 끝나지 않았어야 한다");

    // 시간 제한(150 ms)보다 훨씬 오래 붙잡아 둔 뒤 풀어 준다.
    thread::sleep(Duration::from_millis(500));
    assert!(!slow.is_finished(), "시간 제한이 핸들러를 끊으면 안 된다");
    release_tx.send(()).expect("풀어 주기");
    let reply = slow.join().expect("클라이언트 스레드");
    assert_eq!(reply.status, 200);
    assert_eq!(reply.text(), "/slow");

    shutdown.request();
    serving
        .join()
        .expect("서버 스레드")
        .expect("serve는 Ok로 끝나야 한다");
}

#[test]
fn handler_is_not_called_after_shutdown_is_requested() {
    // 종료가 요청된 뒤에 요청이 마저 도착하면 핸들러를 부르지 않고 503으로 답한다.
    let server = Server::bind(ServerConfig {
        shutdown_grace: Duration::from_secs(15),
        ..ServerConfig::default()
    })
    .expect("포트 열기");
    let addr = server.addr();
    let host = format!("127.0.0.1:{}", addr.port());
    let shutdown = server.shutdown_handle();
    let calls = Arc::new(AtomicUsize::new(0));
    let (entered_tx, entered_rx) = mpsc::channel();
    let entered_tx = Mutex::new(entered_tx);
    let handler = {
        let calls = Arc::clone(&calls);
        handler_fn(move |request: &Request| {
            calls.fetch_add(1, Ordering::SeqCst);
            if request.path == "/slow" {
                let _ = entered_tx.lock().expect("잠금").send(());
                thread::sleep(Duration::from_millis(800));
            }
            Response::text(200, request.path.clone())
        })
    };
    let (done_tx, done_rx) = mpsc::channel();
    thread::spawn(move || {
        let _ = done_tx.send(server.serve(handler));
    });

    // 요청을 보내다 만 연결(서버가 먼저 받아 둔다)과, 오래 걸리는 요청 하나.
    let mut late = connect(addr);
    late.write_all(format!("GET /late HTTP/1.1\r\nHost: {host}\r\n").as_bytes())
        .expect("보내기");
    let slow = {
        let host = host.clone();
        thread::spawn(move || {
            exchange(
                addr,
                format!("GET /slow HTTP/1.1\r\nHost: {host}\r\n\r\n").as_bytes(),
            )
        })
    };
    entered_rx
        .recv_timeout(Duration::from_secs(10))
        .expect("핸들러가 불려야 한다");
    // 서버가 /late의 앞부분을 읽을 시간을 준다.
    thread::sleep(Duration::from_millis(200));

    let started = Instant::now();
    shutdown.request();
    // 종료 요청 뒤에 /late 요청이 마저 도착한다.
    late.write_all(b"\r\n").expect("보내기");
    let reply = parse_reply(read_all(&mut late));
    assert_eq!(reply.status, 503);
    assert!(reply.text().contains("종료"), "{}", reply.text());

    // 이미 처리 중이던 요청은 응답을 받는다.
    let reply = slow.join().expect("클라이언트 스레드");
    assert_eq!(reply.status, 200);
    assert_eq!(reply.text(), "/slow");
    done_rx
        .recv_timeout(Duration::from_secs(10))
        .expect("serve가 돌아와야 한다")
        .expect("serve는 Ok로 끝나야 한다");
    // 처리 중이던 요청이 끝나자마자 돌아온다(유예 시간 15초를 다 쓰지 않는다).
    assert!(
        started.elapsed() < Duration::from_secs(5),
        "{:?}",
        started.elapsed()
    );
    assert_eq!(calls.load(Ordering::SeqCst), 1);
}

// ───────────────────────── 연결 상한 ─────────────────────────

#[test]
fn connection_limit_makes_extra_connections_wait() {
    // 정한 동작: 상한에 이르면 503으로 거절하지 않고, 자리가 날 때까지 받지 않고 기다리게 한다.
    let server = TestServer::start_with(|config| config.max_connections = 2);
    let partial = format!("GET / HTTP/1.1\r\nHost: {}\r\n", server.host());
    let complete = format!(
        "GET /describe?who=third HTTP/1.1\r\nHost: {}\r\n\r\n",
        server.host()
    );

    // 요청을 끝내지 않은 연결 둘이 자리를 모두 차지한다.
    let mut held_one = connect(server.addr);
    held_one.write_all(partial.as_bytes()).expect("보내기");
    let mut held_two = connect(server.addr);
    held_two.write_all(partial.as_bytes()).expect("보내기");

    // 세 번째 연결은 요청을 다 보냈지만 서버가 아직 받지 않는다.
    let (sender, receiver) = mpsc::channel();
    let addr = server.addr;
    let third = thread::spawn(move || {
        let reply = exchange(addr, complete.as_bytes());
        let _ = sender.send(reply.status);
        reply
    });
    assert!(
        receiver.recv_timeout(Duration::from_millis(700)).is_err(),
        "자리가 없는데 세 번째 요청이 처리되었다"
    );
    assert_eq!(server.calls(), 0);

    // 붙잡고 있던 연결 하나가 끝나면 자리가 나고, 기다리던 요청이 처리된다.
    held_one.write_all(b"\r\n").expect("보내기");
    let first = parse_reply(read_all(&mut held_one));
    assert_eq!(first.status, 200);
    drop(held_one);
    assert_eq!(receiver.recv_timeout(Duration::from_secs(10)), Ok(200));
    let reply = third.join().expect("세 번째 클라이언트");
    assert!(reply.text().contains("query=who=third"), "{}", reply.text());

    held_two.write_all(b"\r\n").expect("보내기");
    assert_eq!(parse_reply(read_all(&mut held_two)).status, 200);
    assert_eq!(server.calls(), 3);
}

#[test]
fn shutdown_works_while_the_connection_limit_is_reached() {
    let server = TestServer::start_with(|config| {
        config.max_connections = 1;
        config.read_timeout = Duration::from_secs(30);
        config.shutdown_grace = Duration::from_millis(300);
    });
    let mut held = connect(server.addr);
    held.write_all(b"GET / HTTP/1.1\r\n").expect("보내기");
    let mut waiting = connect(server.addr);
    thread::sleep(Duration::from_millis(200));
    let took = server.stop();
    assert!(took < Duration::from_secs(5), "{took:?}");
    assert!(read_all(&mut held).is_empty());
    assert!(read_all(&mut waiting).is_empty());
}

// ───────────────────────── 포트 고르기와 설정 ─────────────────────────

#[test]
fn preferred_ports_are_tried_in_order_then_any() {
    // 다른 프로그램이 쓰는 포트를 흉내 낸다.
    let blocker = TcpListener::bind("127.0.0.1:0").expect("포트 열기");
    let busy = blocker.local_addr().expect("주소").port();

    // 후보가 모두 쓰이는 중이면 운영체제가 고른 포트로 연다.
    let server = Server::bind(ServerConfig {
        port: PortChoice::Preferred(vec![busy]),
        ..ServerConfig::default()
    })
    .expect("포트 열기");
    assert_ne!(server.port(), busy);
    assert_ne!(server.port(), 0);
    assert!(server.addr().ip().is_loopback());
    drop(server);

    // 쓰이는 후보는 건너뛰고 다음 후보를 쓴다. (방금 비운 포트를 다른 프로그램이 그새 가져가는
    // 드문 경우에 대비해 몇 번 다시 해 본다.)
    let mut used_preferred = false;
    for _ in 0..10 {
        let free = {
            let probe = TcpListener::bind("127.0.0.1:0").expect("포트 열기");
            probe.local_addr().expect("주소").port()
        };
        let server = Server::bind(ServerConfig {
            port: PortChoice::Preferred(vec![busy, free]),
            ..ServerConfig::default()
        })
        .expect("포트 열기");
        if server.port() == free {
            assert_eq!(server.base_url(), format!("http://127.0.0.1:{free}/"));
            used_preferred = true;
            break;
        }
    }
    assert!(used_preferred, "비어 있는 후보 포트를 쓰지 않았다");

    // 후보 목록이 비어 있어도 된다.
    let server = Server::bind(ServerConfig {
        port: PortChoice::Preferred(Vec::new()),
        ..ServerConfig::default()
    })
    .expect("포트 열기");
    assert_ne!(server.port(), 0);
    drop(blocker);
}

#[test]
fn invalid_config_is_refused() {
    for config in [
        ServerConfig {
            max_connections: 0,
            ..ServerConfig::default()
        },
        ServerConfig {
            read_timeout: Duration::ZERO,
            ..ServerConfig::default()
        },
        ServerConfig {
            csp: "default-src 'none'\r\nSet-Cookie: a=b".to_string(),
            ..ServerConfig::default()
        },
    ] {
        let error = Server::bind(config).expect_err("거절되어야 한다");
        assert_eq!(error.kind(), ErrorKind::InvalidInput);
        assert!(error.to_string().contains("서버 설정"), "{error}");
    }
}

#[test]
fn huge_timeouts_do_not_break_the_server() {
    // "시간 제한 없음"의 뜻으로 아주 큰 값을 넣어도 계산이 넘치지 않고 정상으로 돈다.
    let server = TestServer::start_with(|config| {
        config.read_timeout = Duration::MAX;
        config.write_timeout = Duration::MAX;
        config.shutdown_grace = Duration::MAX;
    });
    assert_eq!(server.get("/").status, 200);
    assert_eq!(server.post("/echo", &[], b"abc").body, b"abc");
    let took = server.stop();
    assert!(took < Duration::from_secs(5), "{took:?}");
}

#[test]
fn custom_csp_is_sent() {
    let server = TestServer::start_with(|config| {
        config.csp = "default-src 'self'; style-src 'self' 'unsafe-inline'".to_string();
    });
    let reply = server.get("/");
    assert_eq!(
        reply.header("Content-Security-Policy"),
        Some("default-src 'self'; style-src 'self' 'unsafe-inline'")
    );
}

#[test]
fn log_callback_receives_access_rejections_and_errors() {
    let lines: Arc<Mutex<Vec<(LogKind, String)>>> = Arc::new(Mutex::new(Vec::new()));
    let sink = Arc::clone(&lines);
    let server = TestServer::start_with(move |config| {
        config.log = Some(Arc::new(move |kind, message: &str| {
            sink.lock().expect("잠금").push((kind, message.to_string()));
        }));
    });
    let has =
        |kind: LogKind, needles: &[&str]| {
            lines.lock().expect("잠금").iter().any(|(k, message)| {
                *k == kind && needles.iter().all(|needle| message.contains(needle))
            })
        };

    assert_eq!(server.get("/describe?secret=1").status, 200);
    wait_for("접근 기록", || {
        has(LogKind::Access, &["GET /describe", "200"])
    });
    // 질의는 기록하지 않는다.
    assert!(!has(LogKind::Access, &["secret"]));

    let reply = server.raw("GET /x HTTP/1.1\r\nHost: evil.example\r\n\r\n");
    assert_eq!(reply.status, 403);
    wait_for("거절 기록", || {
        has(LogKind::Rejected, &["GET /x", "403", "evil.example"])
    });

    assert_eq!(server.raw("GARBAGE\r\n\r\n").status, 400);
    wait_for("해석 실패 기록", || has(LogKind::Rejected, &["400"]));

    assert_eq!(server.get("/panic").status, 500);
    wait_for("오류 기록", || {
        has(LogKind::Error, &["panic", "시험용"])
    });

    assert_eq!(server.get("/split").status, 200);
    wait_for("버린 머리말 기록", || {
        has(LogKind::Error, &["머리말 1개"])
    });

    // 로그에 토큰이 찍히지 않는다.
    let token = server.token.clone();
    let _ = server.post("/api/echo", &[("X-Session-Token", "wrong")], b"");
    wait_for("토큰 거절 기록", || {
        has(LogKind::Rejected, &["/api/echo", "403"])
    });
    assert!(
        lines
            .lock()
            .expect("잠금")
            .iter()
            .all(|(_, message)| !message.contains(&token))
    );
}

#[test]
fn response_ends_before_the_log_callback_runs() {
    // 서버는 응답을 다 쓰면 로그를 남기기 전에 "응답 끝"(FIN)부터 보낸다. 로그 콜백이 느려도 상대는
    // 응답의 끝을 바로 본다. (FIN을 로그 뒤로 미루면 브라우저가 먼저 연결을 닫게 되어, 요청마다
    // PC의 임시 포트가 2분씩 묶인다. src/server.rs의 end_of_response 설명 참고.)
    let (entered_tx, entered_rx) = mpsc::channel();
    let (release_tx, release_rx) = mpsc::channel::<()>();
    let entered_tx = Mutex::new(entered_tx);
    let release_rx = Mutex::new(release_rx);
    let server = TestServer::start_with(move |config| {
        config.log = Some(Arc::new(move |kind, _message: &str| {
            if kind == LogKind::Access {
                // 시험이 풀어 줄 때까지 로그 콜백을 붙잡아 둔다.
                let _ = entered_tx.lock().expect("잠금").send(());
                let _ = release_rx
                    .lock()
                    .expect("잠금")
                    .recv_timeout(Duration::from_secs(15));
            }
        }));
    });

    let started = Instant::now();
    // 서버가 닫을 때까지(응답의 끝까지) 읽는다.
    let reply = server.get("/");
    let took = started.elapsed();
    assert_eq!(reply.status, 200);
    entered_rx
        .recv_timeout(Duration::from_secs(10))
        .expect("로그 콜백이 불려야 한다");
    // 로그 콜백은 아직 붙잡혀 있는데(최대 15초) 응답은 이미 끝까지 왔다.
    assert!(took < Duration::from_secs(5), "{took:?}");
    release_tx.send(()).expect("풀어 주기");
}

#[test]
fn rejection_reaches_the_client_before_the_log_callback_runs() {
    // 거절 로그도 응답을 다 보낸 뒤에 남긴다. 로그 콜백이 멈춰 있어도(예: Windows 콘솔에서 글자를
    // 선택하는 중이라 println!이 멈춤) 거절 응답은 바로 도착해야 한다.
    let (entered_tx, entered_rx) = mpsc::channel::<String>();
    let (release_tx, release_rx) = mpsc::channel::<()>();
    let entered_tx = Mutex::new(entered_tx);
    let release_rx = Mutex::new(release_rx);
    let server = TestServer::start_with(move |config| {
        config.log = Some(Arc::new(move |kind, message: &str| {
            if kind == LogKind::Rejected {
                let _ = entered_tx.lock().expect("잠금").send(message.to_string());
                let _ = release_rx
                    .lock()
                    .expect("잠금")
                    .recv_timeout(Duration::from_secs(15));
            }
        }));
    });

    let started = Instant::now();
    let reply = server.raw("GET /x HTTP/1.1\r\nHost: evil.example\r\n\r\n");
    let took = started.elapsed();
    assert_eq!(reply.status, 403);
    let line = entered_rx
        .recv_timeout(Duration::from_secs(10))
        .expect("거절 로그 콜백이 불려야 한다");
    assert!(
        line.contains("GET /x") && line.contains("403") && line.contains("evil.example"),
        "{line}"
    );
    // 로그 콜백은 아직 붙잡혀 있는데(최대 15초) 거절 응답은 이미 끝까지 왔다.
    assert!(took < Duration::from_secs(5), "{took:?}");
    release_tx.send(()).expect("풀어 주기");
    assert_eq!(server.calls(), 0);
}

#[test]
fn panicking_log_callback_does_not_stop_the_server() {
    let server = TestServer::start_with(|config| {
        config.log = Some(Arc::new(|_kind, _message: &str| {
            panic!("시험용 panic: 로그 콜백")
        }));
    });
    assert_eq!(server.get("/").status, 200);
    assert_eq!(server.get("/").status, 200);
    let reply = server.raw("GET / HTTP/1.1\r\nHost: evil.example\r\n\r\n");
    assert_eq!(reply.status, 403);
}
