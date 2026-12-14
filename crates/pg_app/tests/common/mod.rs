//! 시험 공용: 실제 서버를 포트 0으로 띄우고 HTTP로 부르는 작은 클라이언트.

#![allow(dead_code)]

pub mod png;
pub mod tiffs;

use std::io::{Read, Write};
use std::net::{SocketAddr, TcpStream};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use pg_app::cli::ServeOptions;
use pg_base::Value;

/// 응답.
#[derive(Debug, Clone)]
pub struct Reply {
    pub status: u16,
    pub headers: Vec<(String, String)>,
    pub body: Vec<u8>,
}

impl Reply {
    pub fn header(&self, name: &str) -> Option<&str> {
        self.headers
            .iter()
            .find(|(k, _)| k.eq_ignore_ascii_case(name))
            .map(|(_, v)| v.as_str())
    }

    pub fn json(&self) -> Value {
        let text = std::str::from_utf8(&self.body).expect("UTF-8");
        Value::parse(text).unwrap_or_else(|e| panic!("JSON이 아닙니다({e}): {text}"))
    }

    pub fn text(&self) -> String {
        String::from_utf8_lossy(&self.body).into_owned()
    }
}

/// 띄운 서버.
pub struct TestServer {
    pub addr: SocketAddr,
    pub token: String,
    join: Option<JoinHandle<()>>,
}

impl TestServer {
    pub fn start() -> TestServer {
        TestServer::start_with(2)
    }

    /// 분석 스레드 수를 정해 띄운다.
    pub fn start_with(threads: usize) -> TestServer {
        TestServer::start_with_roi(threads, None)
    }

    /// ROI 설정 파일을 주고 띄운다.
    pub fn start_with_roi(threads: usize, roi_settings: Option<std::path::PathBuf>) -> TestServer {
        let opts = ServeOptions {
            no_browser: true,
            port: 0,
            ui_dir: None,
            threads,
            roi_settings,
        };
        let (server, app, handle) = pg_app::prepare(&opts, None).expect("서버 준비");
        let addr = server.addr();
        let token = server.token().to_string();
        let join = std::thread::spawn(move || {
            let h: std::sync::Arc<dyn pg_httpd::Handler> = app;
            let _ = server.serve(h);
            handle.stop();
        });
        TestServer {
            addr,
            token,
            join: Some(join),
        }
    }

    /// 요청을 보낸다. `api`면 토큰을 붙이고, POST면 Origin을 붙인다.
    pub fn raw(&self, method: &str, path: &str, headers: &[(&str, &str)], body: &[u8]) -> Reply {
        let mut s = TcpStream::connect(self.addr).expect("연결");
        s.set_read_timeout(Some(Duration::from_secs(120))).unwrap();
        let mut head = format!("{method} {path} HTTP/1.1\r\n");
        for (k, v) in headers {
            head.push_str(&format!("{k}: {v}\r\n"));
        }
        if method == "POST" {
            head.push_str(&format!("Content-Length: {}\r\n", body.len()));
        }
        head.push_str("Connection: close\r\n\r\n");
        s.write_all(head.as_bytes()).unwrap();
        s.write_all(body).unwrap();
        let mut buf = Vec::new();
        s.read_to_end(&mut buf).expect("응답 읽기");
        let split = buf
            .windows(4)
            .position(|w| w == b"\r\n\r\n")
            .expect("머리 끝");
        let head = String::from_utf8_lossy(&buf[..split]).into_owned();
        let mut lines = head.split("\r\n");
        let status_line = lines.next().unwrap();
        let status: u16 = status_line.split(' ').nth(1).unwrap().parse().unwrap();
        let headers: Vec<(String, String)> = lines
            .filter_map(|l| l.split_once(':'))
            .map(|(k, v)| (k.trim().to_string(), v.trim().to_string()))
            .collect();
        Reply {
            status,
            headers,
            body: buf[split + 4..].to_vec(),
        }
    }

    fn host(&self) -> String {
        format!("127.0.0.1:{}", self.addr.port())
    }

    fn origin(&self) -> String {
        format!("http://127.0.0.1:{}", self.addr.port())
    }

    pub fn get(&self, path: &str) -> Reply {
        let host = self.host();
        self.raw(
            "GET",
            path,
            &[("Host", &host), ("X-Session-Token", &self.token)],
            &[],
        )
    }

    pub fn post(&self, path: &str, body: &str) -> Reply {
        let host = self.host();
        let origin = self.origin();
        self.raw(
            "POST",
            path,
            &[
                ("Host", &host),
                ("Origin", &origin),
                ("X-Session-Token", &self.token),
                ("Content-Type", "application/json"),
            ],
            body.as_bytes(),
        )
    }

    pub fn post_json(&self, path: &str, body: &Value) -> Reply {
        self.post(path, &body.to_json())
    }

    pub fn upload(&self, bytes: &[u8], name: &str, rel: &str) -> Reply {
        let host = self.host();
        let origin = self.origin();
        let n = pg_httpd::percent_encode(name);
        let r = pg_httpd::percent_encode(rel);
        self.raw(
            "POST",
            "/api/upload",
            &[
                ("Host", &host),
                ("Origin", &origin),
                ("X-Session-Token", &self.token),
                ("Content-Type", "application/octet-stream"),
                ("X-File-Name", &n),
                ("X-Rel-Path", &r),
            ],
            bytes,
        )
    }

    /// 모델이 필요 없는 HTTP 회귀 시험은 명시적으로 Canny를 선택한다.
    pub fn select_canny(&self) {
        let v = self.get("/api/view").json();
        let plan = v.get("edge_sensitivity").unwrap();
        for case in ["case1", "case2"] {
            if plan.get("cases").unwrap().get(case).is_some() {
                let body = format!(r#"{{"case":"{case}","value":40,"method":"canny"}}"#);
                let response = self.post("/api/settings/edge-sensitivity", &body);
                assert_eq!(response.status, 200, "{}", response.text());
            }
        }
    }

    /// 분석이 끝날 때까지 세션 보기를 다시 읽는다.
    pub fn wait_idle(&self) -> Value {
        let deadline = Instant::now() + Duration::from_secs(300);
        loop {
            let v = self.get("/api/view").json();
            let running = v
                .get("progress")
                .and_then(|p| p.get("running"))
                .and_then(Value::as_bool)
                .unwrap_or(false);
            if !running {
                return v;
            }
            assert!(Instant::now() < deadline, "분석이 끝나지 않습니다");
            std::thread::sleep(Duration::from_millis(100));
        }
    }

    /// 서버를 끝낸다.
    pub fn close(mut self) {
        let r = self.post("/api/close", "{}");
        assert_eq!(r.status, 200, "{}", r.text());
        if let Some(j) = self.join.take() {
            let _ = j.join();
        }
    }
}

/// 오류 응답의 꼴 `{ "error": { "code", "message" } }`을 검사하고 코드를 돌려준다.
pub fn error_code(r: &Reply) -> String {
    let v = r.json();
    let e = v
        .get("error")
        .unwrap_or_else(|| panic!("오류 꼴이 아닙니다: {}", r.text()));
    let msg = e.get("message").and_then(Value::as_str).unwrap();
    assert!(!msg.is_empty());
    e.get("code").and_then(Value::as_str).unwrap().to_string()
}
