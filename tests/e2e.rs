//! 실행 파일을 직접 띄워 보는 끝-끝 시험.
//!
//! 서버는 `--no-browser --port 0`으로 띄우고 표준 출력 첫 줄의 주소로 `TcpStream`을 열어 HTTP 요청을 직접 쓴다.
//! 띄운 프로세스는 시험이 실패해도 `Drop`에서 끝낸다. 임시 파일은 `std::env::temp_dir()` 아래 고유 폴더에
//! 만들고 지운다. 네트워크(이 PC 밖)와 현재 시각에 기대지 않는다.

use std::fs;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpStream;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, ExitStatus, Stdio};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

use pg_base::json::Value;
use pg_base::text::percent_encode;
use pg_tiff::sample::{SampleCase, SampleSpec, sample_fei_tiff};

const EXE: &str = env!("CARGO_BIN_EXE_fib-tiff-inspector");

/// 시험이 띄운 서버 프로세스. 버려질 때 끝낸다.
struct Running {
    child: Child,
    port: u16,
    lines: Arc<Mutex<Vec<String>>>,
}

impl Drop for Running {
    fn drop(&mut self) {
        if matches!(self.child.try_wait(), Ok(None)) {
            let _ = self.child.kill();
        }
        let _ = self.child.wait();
    }
}

impl Running {
    fn start(extra: &[&std::ffi::OsStr]) -> Running {
        let mut child = Command::new(EXE)
            .arg("--no-browser")
            .arg("--port")
            .arg("0")
            .args(extra)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .expect("실행 파일을 띄운다");
        let stdout = child.stdout.take().expect("표준 출력");
        let mut reader = BufReader::new(stdout);
        let mut first = String::new();
        let read = reader.read_line(&mut first);
        let lines = Arc::new(Mutex::new(Vec::new()));
        {
            // 나머지 출력을 계속 읽어 둔다(파이프가 차서 서버가 멈추지 않게).
            let lines = Arc::clone(&lines);
            thread::spawn(move || {
                for line in reader.lines() {
                    let Ok(line) = line else { break };
                    lines.lock().unwrap().push(line);
                }
            });
        }
        let mut running = Running {
            child,
            port: 0,
            lines,
        };
        assert!(read.is_ok(), "첫 줄을 읽지 못함");
        let first = first.trim_end();
        let port = first
            .strip_prefix("http://127.0.0.1:")
            .and_then(|rest| rest.strip_suffix('/'))
            .and_then(|p| p.parse::<u16>().ok())
            .unwrap_or_else(|| panic!("첫 줄이 주소가 아님: {first:?}"));
        running.port = port;
        running
    }

    fn origin(&self) -> String {
        format!("http://127.0.0.1:{}", self.port)
    }

    fn request(&self, method: &str, path: &str, headers: &[(&str, &str)], body: &[u8]) -> Reply {
        let host = format!("127.0.0.1:{}", self.port);
        let mut has_host = false;
        let mut head = format!("{method} {path} HTTP/1.1\r\n");
        for (name, value) in headers {
            if name.eq_ignore_ascii_case("host") {
                has_host = true;
            }
            head.push_str(&format!("{name}: {value}\r\n"));
        }
        if !has_host {
            head.push_str(&format!("Host: {host}\r\n"));
        }
        head.push_str(&format!(
            "Content-Length: {}\r\nConnection: close\r\n\r\n",
            body.len()
        ));
        let mut stream = TcpStream::connect(&host).expect("연결");
        stream
            .set_read_timeout(Some(Duration::from_secs(60)))
            .unwrap();
        stream.write_all(head.as_bytes()).unwrap();
        stream.write_all(body).unwrap();
        let mut raw = Vec::new();
        stream.read_to_end(&mut raw).expect("응답 읽기");
        Reply::parse(&raw)
    }

    fn token(&self) -> String {
        let page = self.request("GET", "/", &[], b"");
        assert_eq!(page.status, 200);
        let html = page.text();
        let marker = "<meta name=\"session-token\" content=\"";
        let start = html.find(marker).expect("토큰 meta") + marker.len();
        let end = start + html[start..].find('"').expect("따옴표");
        html[start..end].to_string()
    }

    fn api(
        &self,
        method: &str,
        path: &str,
        token: &str,
        extra: &[(&str, &str)],
        body: &[u8],
    ) -> Reply {
        let origin = self.origin();
        let mut headers: Vec<(&str, &str)> = vec![("X-Session-Token", token)];
        if method == "POST" {
            headers.push(("Origin", origin.as_str()));
        }
        headers.extend_from_slice(extra);
        self.request(method, path, &headers, body)
    }

    /// 표준 출력에 `needle`이 든 줄이 나올 때까지 기다린다(출력을 읽는 스레드가 따라잡을 때까지).
    fn wait_for_line(&self, needle: &str) -> bool {
        let start = Instant::now();
        while start.elapsed() < Duration::from_secs(10) {
            if self
                .lines
                .lock()
                .unwrap()
                .iter()
                .any(|l| l.contains(needle))
            {
                return true;
            }
            thread::sleep(Duration::from_millis(20));
        }
        false
    }

    fn wait_exit(&mut self, limit: Duration) -> ExitStatus {
        let start = Instant::now();
        loop {
            if let Ok(Some(status)) = self.child.try_wait() {
                return status;
            }
            assert!(start.elapsed() < limit, "프로세스가 끝나지 않음");
            thread::sleep(Duration::from_millis(50));
        }
    }
}

struct Reply {
    status: u16,
    headers: Vec<(String, String)>,
    body: Vec<u8>,
}

impl Reply {
    fn parse(raw: &[u8]) -> Reply {
        let split = raw
            .windows(4)
            .position(|w| w == b"\r\n\r\n")
            .expect("머리말 끝");
        let head = String::from_utf8_lossy(&raw[..split]).into_owned();
        let mut lines = head.split("\r\n");
        let status = lines
            .next()
            .and_then(|l| l.split(' ').nth(1))
            .and_then(|s| s.parse().ok())
            .expect("상태 줄");
        let headers = lines
            .filter_map(|l| l.split_once(':'))
            .map(|(k, v)| (k.trim().to_string(), v.trim().to_string()))
            .collect();
        Reply {
            status,
            headers,
            body: raw[split + 4..].to_vec(),
        }
    }

    fn header(&self, name: &str) -> Option<&str> {
        self.headers
            .iter()
            .find(|(k, _)| k.eq_ignore_ascii_case(name))
            .map(|(_, v)| v.as_str())
    }

    fn text(&self) -> String {
        String::from_utf8(self.body.clone()).expect("UTF-8 본문")
    }

    fn json(&self) -> Value {
        Value::parse(&self.text()).expect("JSON 본문")
    }
}

/// `std::env::temp_dir()` 아래의 고유 폴더(한글·공백 포함). 버려질 때 지운다.
struct TempDir(PathBuf);

impl TempDir {
    fn new(tag: &str) -> TempDir {
        static COUNTER: AtomicUsize = AtomicUsize::new(0);
        let n = COUNTER.fetch_add(1, Ordering::SeqCst);
        let path =
            std::env::temp_dir().join(format!("fib 확인 시험 {tag} {}-{n}", std::process::id()));
        let _ = fs::remove_dir_all(&path);
        fs::create_dir_all(&path).unwrap();
        TempDir(path)
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn get<'a>(v: &'a Value, path: &[&str]) -> &'a Value {
    let mut cur = v;
    for key in path {
        cur = cur
            .get(key)
            .unwrap_or_else(|| panic!("{key} 없음 ({path:?})"));
    }
    cur
}

fn num(v: &Value, path: &[&str]) -> f64 {
    get(v, path)
        .as_f64()
        .unwrap_or_else(|| panic!("{path:?}는 숫자가 아님"))
}

fn text<'a>(v: &'a Value, path: &[&str]) -> &'a str {
    get(v, path)
        .as_str()
        .unwrap_or_else(|| panic!("{path:?}는 글자가 아님"))
}

fn check_sample_report(report: &Value, case: &str, tilt_deg: f64) {
    assert_eq!(text(report, &["facts", "beam", "kind"]), "ion");
    assert_eq!(text(report, &["facts", "case", "code"]), case);
    let tilt = num(report, &["facts", "case", "stage_tilt", "degrees"]);
    assert!((tilt - tilt_deg).abs() < 1e-6, "{tilt}");
    let nm = num(report, &["facts", "pixel", "width_nm"]);
    assert!((nm - 3.37).abs() < 1e-9, "{nm}");
    assert_eq!(num(report, &["databar", "meta_height"]), 140.0);
    assert_eq!(num(report, &["databar", "pixel", "height"]), 140.0);
    assert_eq!(get(report, &["databar", "agree"]).as_bool(), Some(true));
    assert_eq!(get(report, &["file", "synthetic"]).as_bool(), Some(true));
}

#[test]
fn server_api_end_to_end() {
    let mut server = Running::start(&[]);

    // (a) 첫 화면에 토큰이 들어 있다.
    let token = server.token();
    assert_eq!(token.len(), 32);
    assert!(token.bytes().all(|b| b.is_ascii_hexdigit()));
    // 스크립트가 돌지 않을 때 보일 안내가 첫 화면에 있다.
    let page = server.request("GET", "/", &[], b"").text();
    assert!(page.contains("id=\"boot-note\""), "boot-note 없음");
    assert!(page.contains("<noscript>"), "noscript 없음");
    assert!(page.contains("Edge나 Chrome"));
    assert!(page.contains("href=\"#checklist\""));
    assert_eq!(server.request("GET", "/app.js", &[], b"").status, 200);
    assert_eq!(server.request("GET", "/style.css", &[], b"").status, 200);

    // (b) 토큰 없는 /api/files는 403.
    let no_token = server.request("GET", "/api/files", &[], b"");
    assert_eq!(no_token.status, 403);
    assert!(no_token.json().get("error").is_some());
    let files = server.api("GET", "/api/files", &token, &[], b"");
    assert_eq!(files.status, 200);
    assert_eq!(files.json().as_array().map(<[Value]>::len), Some(0));

    // (c) Host가 다른 요청은 403.
    let evil_host = format!("evil.example:{}", server.port);
    let foreign = server.request("GET", "/", &[("Host", &evil_host)], b"");
    assert_eq!(foreign.status, 403);

    // (d) 합성 예시 CASE 1·2.
    let case1 = server.api("POST", "/api/sample?kind=case1", &token, &[], b"");
    assert_eq!(case1.status, 200, "{}", case1.text());
    let case1 = case1.json();
    check_sample_report(get(&case1, &["report"]), "case1", 52.0);
    // 옮겨 적을 줄 맨 앞은 CD 자리다.
    let first_line = get(&case1, &["report", "transcribe_lines"])
        .at(0)
        .expect("옮겨 적을 줄");
    assert_eq!(text(first_line, &["kind"]), "cd");
    assert_eq!(
        text(first_line, &["copy"]),
        "[User] UserText=SAMPLE synthetic CD=512.3nm"
    );
    let case2 = server
        .api("POST", "/api/sample?kind=case2", &token, &[], b"")
        .json();
    check_sample_report(get(&case2, &["report"]), "case2", 0.0);
    let bad_kind = server.api("POST", "/api/sample?kind=case9", &token, &[], b"");
    assert_eq!(bad_kind.status, 400);

    // (e) 한글·공백 파일 이름으로 올리기.
    let bytes = sample_fei_tiff(&SampleSpec {
        width: 1024,
        height: 729,
        ..SampleSpec::default()
    });
    let name = "한글 이름 CASE1 대표.tif";
    let encoded = percent_encode(name);
    let up = server.api(
        "POST",
        "/api/inspect",
        &token,
        &[
            ("X-File-Name", &encoded),
            ("Content-Type", "application/octet-stream"),
        ],
        &bytes,
    );
    assert_eq!(up.status, 200, "{}", up.text());
    let up = up.json();
    let id = get(&up, &["id"]).as_u64().expect("id");
    assert_eq!(text(&up, &["report", "file", "name"]), name);
    assert_eq!(num(&up, &["report", "file", "size"]), bytes.len() as f64);
    assert_eq!(
        get(&up, &["report", "file", "synthetic"]).as_bool(),
        Some(false)
    );
    assert_eq!(text(&up, &["report", "facts", "case", "code"]), "case1");

    // (f) 미리보기의 머리말과 크기.
    let first_id = get(&case1, &["id"]).as_u64().unwrap();
    let preview = server.api(
        "GET",
        &format!("/api/preview?id={first_id}&max=800"),
        &token,
        &[],
        b"",
    );
    assert_eq!(preview.status, 200);
    assert_eq!(
        preview.header("Content-Type"),
        Some("application/octet-stream")
    );
    let body = &preview.body;
    assert_eq!(&body[..4], b"PGPV");
    let w = u32::from_le_bytes(body[4..8].try_into().unwrap()) as usize;
    let h = u32::from_le_bytes(body[8..12].try_into().unwrap()) as usize;
    let scale = f32::from_le_bytes(body[12..16].try_into().unwrap());
    assert_eq!((w, h, scale), (768, 547, 4.0));
    assert_eq!(body.len(), 16 + w * h);
    let small = server.api("GET", &format!("/api/preview?id={id}"), &token, &[], b"");
    assert_eq!(small.status, 200);
    let sw = u32::from_le_bytes(small.body[4..8].try_into().unwrap());
    assert_eq!(sw, 1024);
    let missing = server.api("GET", "/api/preview?id=9999", &token, &[], b"");
    assert_eq!(missing.status, 404);

    // (g) 숫자 찾기로 UserText의 512.3을 찾는다.
    let query =
        format!("{{\"id\":{id},\"value\":512.3,\"unit\":\"nm\",\"tolerance_percent\":0.5}}");
    let found = server.api(
        "POST",
        "/api/search-number",
        &token,
        &[("Content-Type", "application/json")],
        query.as_bytes(),
    );
    assert_eq!(found.status, 200, "{}", found.text());
    let found = found.json();
    let first = get(&found, &["matches"]).at(0).expect("결과 하나 이상");
    assert_eq!(
        text(first, &["raw_line"]),
        "UserText=SAMPLE synthetic CD=512.3nm"
    );
    assert_eq!(text(first, &["token"]), "512.3");
    assert_eq!(num(first, &["relative_error"]), 0.0);
    let zero = server.api(
        "POST",
        "/api/search-number",
        &token,
        &[],
        format!("{{\"id\":{id},\"value\":0}}").as_bytes(),
    );
    assert_eq!(zero.status, 400);

    // (h) TIFF가 아닌 파일은 한국어 오류.
    let not_tiff = server.api(
        "POST",
        "/api/inspect",
        &token,
        &[("X-File-Name", "memo.txt")],
        "이것은 TIFF가 아닙니다".as_bytes(),
    );
    assert_eq!(not_tiff.status, 422);
    let message = not_tiff.json();
    let message = text(&message, &["error"]);
    assert!(message.contains("TIFF로 읽을 수 없습니다"), "{message}");

    // 지금 메모리에 있는 파일: 예시 둘과 올린 하나.
    let listed = server.api("GET", "/api/files", &token, &[], b"").json();
    assert_eq!(listed.as_array().map(<[Value]>::len), Some(3));
    assert!(
        listed
            .as_array()
            .unwrap()
            .iter()
            .all(|e| e.get("in_memory").and_then(Value::as_bool) == Some(true))
    );

    // (i) /api/close 뒤 프로세스가 끝난다.
    let closed = server.api("POST", "/api/close", &token, &[], b"");
    assert_eq!(closed.status, 200);
    let status = server.wait_exit(Duration::from_secs(20));
    assert!(status.success(), "{status:?}");
    assert!(server.wait_for_line("PC 밖으로 아무것도 보내지 않습니다"));
    assert!(server.wait_for_line("위 주소를 브라우저 주소창에 넣어"));
    assert!(server.wait_for_line("[프로그램 종료]"));
    // 주소 다음 줄은 "검은 창을 닫지 마세요" 안내다.
    let lines = server.lines.lock().unwrap().clone();
    assert!(
        lines.first().is_some_and(
            |l| l.contains("검은 창을 닫지 마세요") && l.contains("브라우저 화면도 멈춥니다")
        ),
        "{lines:#?}"
    );
}

#[test]
fn old_files_lose_only_their_preview() {
    let server = Running::start(&[]);
    let token = server.token();
    let bytes = sample_fei_tiff(&SampleSpec {
        width: 64,
        height: 46,
        ..SampleSpec::default()
    });
    let mut ids = Vec::new();
    for i in 0..9 {
        let name = format!("작은 파일 {i}.tif");
        let encoded = percent_encode(&name);
        let up = server.api(
            "POST",
            "/api/inspect",
            &token,
            &[("X-File-Name", &encoded)],
            &bytes,
        );
        assert_eq!(up.status, 200, "{}", up.text());
        ids.push(get(&up.json(), &["id"]).as_u64().unwrap());
    }
    let listed = server.api("GET", "/api/files", &token, &[], b"").json();
    let listed = listed.as_array().unwrap();
    assert_eq!(listed.len(), 9);
    assert_eq!(
        listed[0].get("in_memory").and_then(Value::as_bool),
        Some(false)
    );
    assert!(listed[0].get("report").is_some());
    let gone = server.api(
        "GET",
        &format!("/api/preview?id={}", ids[0]),
        &token,
        &[],
        b"",
    );
    assert_eq!(gone.status, 410);
    assert!(text(&gone.json(), &["error"]).contains("다시 열면"));
    let kept = server.api(
        "GET",
        &format!("/api/preview?id={}", ids[8]),
        &token,
        &[],
        b"",
    );
    assert_eq!(kept.status, 200);
}

#[test]
fn cli_out_writes_a_utf8_file_with_bom() {
    let dir = TempDir::new("보고 파일");
    let tif = dir.0.join("CASE1 대표.tif");
    fs::write(
        &tif,
        sample_fei_tiff(&SampleSpec {
            width: 640,
            height: 456,
            ..SampleSpec::default()
        }),
    )
    .unwrap();
    let out = dir.0.join("장비 정보.txt");
    let (code, console) = run(&[
        "--cli".as_ref(),
        "--raw".as_ref(),
        os(&tif),
        "--out".as_ref(),
        os(&out),
    ]);
    assert_eq!(code, 0, "{console}");
    assert!(
        console.contains("보고를 ") && console.contains("썼습니다"),
        "{console}"
    );
    assert!(!console.contains("[옮겨 적을 줄]"), "{console}");
    let bytes = fs::read(&out).unwrap();
    assert_eq!(&bytes[..3], b"\xEF\xBB\xBF");
    let body = std::str::from_utf8(&bytes[3..]).expect("UTF-8");
    assert!(body.starts_with("==== CASE1 대표.tif ("), "{body}");
    assert!(body.contains("[옮겨 적을 줄]"));
    assert!(body.contains("[장비 정보 전체 텍스트]"));
    // 이미 있는 파일은 덮어쓰지 않는다.
    let (code, console) = run(&["--cli".as_ref(), os(&tif), "--out".as_ref(), os(&out)]);
    assert_eq!(code, 1, "{console}");
    assert!(console.contains("이미 있는 파일"), "{console}");
    assert_eq!(fs::read(&out).unwrap(), bytes);
    // --cli 없이 --out만 쓰면 오류.
    let (code, console) = run(&["--out".as_ref(), os(&out)]);
    assert_eq!(code, 2, "{console}");
    assert!(console.contains("--out은 --cli와 함께"), "{console}");
}

fn run(args: &[&std::ffi::OsStr]) -> (i32, String) {
    let out = Command::new(EXE)
        .args(args)
        .stdin(Stdio::null())
        .output()
        .expect("실행");
    (
        out.status.code().unwrap_or(-1),
        String::from_utf8(out.stdout).expect("UTF-8 출력"),
    )
}

fn os(p: &Path) -> &std::ffi::OsStr {
    p.as_os_str()
}

#[test]
fn write_samples_then_cli() {
    let dir = TempDir::new("예시");
    let (code, out) = run(&["--write-samples".as_ref(), os(&dir.0)]);
    assert_eq!(code, 0, "{out}");
    let case1 = dir.0.join("sample_case1_8bit_databar.tif");
    let case2 = dir.0.join("sample_case2_16bit_databar.tif");
    assert!(case1.is_file() && case2.is_file(), "{out}");
    assert_eq!(fs::read_dir(&dir.0).unwrap().count(), 5);

    let (code, out) = run(&["--cli".as_ref(), os(&case1), os(&case2)]);
    assert_eq!(code, 0, "{out}");
    assert!(
        out.starts_with("==== sample_case1_8bit_databar.tif ("),
        "{out}"
    );
    assert!(out.contains("TIFF 구조: TIFF(II) 1쪽 · 3072x2188 · 8비트"));
    assert!(out.contains("  CASE: CASE 1(정면 90° 관찰)"));
    assert!(out.contains("  CASE: CASE 2(52° 비스듬히 관찰)"));
    assert!(out.contains("[옮겨 적을 줄]"));
    assert!(out.contains("[Stage] StageT=0.907571211037051"));
    assert!(out.contains("TiltCorrectionIsOn → 없음"));
    assert!(out.contains("모두 2개 · 성공 2개 · 실패 0개"));
    assert!(!out.contains("[장비 정보 전체 텍스트]"));

    let (code, raw) = run(&["--cli".as_ref(), "--raw".as_ref(), os(&case1)]);
    assert_eq!(code, 0);
    assert!(raw.contains("[장비 정보 전체 텍스트]"));
    assert!(raw.contains(" | UserText=SAMPLE synthetic CD=512.3nm"));

    let not_tiff = dir.0.join("메모 파일.txt");
    fs::write(&not_tiff, "TIFF 아님").unwrap();
    let missing = dir.0.join("없는 파일.tif");
    let (code, out) = run(&["--cli".as_ref(), os(&case1), os(&not_tiff), os(&missing)]);
    assert_eq!(code, 1, "{out}");
    assert!(out.contains("==== 메모 파일.txt ====\n오류: "), "{out}");
    assert!(
        out.contains("==== 없는 파일.tif ====\n오류: 파일을 열 수 없습니다"),
        "{out}"
    );
    assert!(out.contains("성공 1개 · 실패 2개"));
}

#[test]
fn file_arguments_are_preloaded() {
    let dir = TempDir::new("미리 올리기");
    let good = dir.0.join("CASE2 대표 이미지.tif");
    fs::write(
        &good,
        sample_fei_tiff(&SampleSpec {
            case: SampleCase::Case2,
            width: 640,
            height: 456,
            ..SampleSpec::default()
        }),
    )
    .unwrap();
    let bad = dir.0.join("깨진 파일.tif");
    fs::write(&bad, b"II*\0\0\0\0\0").unwrap();

    let mut server = Running::start(&[os(&good), os(&bad)]);
    let token = server.token();
    let list = server.api("GET", "/api/files", &token, &[], b"").json();
    let list = list.as_array().expect("목록");
    assert_eq!(list.len(), 2);
    assert_eq!(
        text(&list[0], &["report", "file", "name"]),
        "CASE2 대표 이미지.tif"
    );
    assert_eq!(
        text(&list[0], &["report", "facts", "case", "code"]),
        "case2"
    );
    assert_eq!(text(&list[1], &["name"]), "깨진 파일.tif");
    assert!(!text(&list[1], &["error"]).is_empty());
    assert!(server.wait_for_line("CASE2 대표 이미지.tif: TIFF(II)"));
    assert!(server.wait_for_line("깨진 파일.tif: 읽지 못했습니다"));

    assert_eq!(
        server.api("POST", "/api/close", &token, &[], b"").status,
        200
    );
    assert!(server.wait_exit(Duration::from_secs(20)).success());
}

#[test]
fn options_version_and_help() {
    let (code, out) = run(&["--version".as_ref()]);
    assert_eq!(code, 0);
    assert_eq!(out.trim(), "fib-tiff-inspector 0.2.0");
    let (code, out) = run(&["--help".as_ref()]);
    assert_eq!(code, 0);
    assert!(out.contains("사용 예:") && out.contains("--write-samples"));
    assert!(out.contains("Windows 10/11 64비트용"));
    // "/?"는 파일이 아니라 도움말이다(서버를 띄우지 않고 끝난다).
    let (code, out) = run(&["--no-browser".as_ref(), "/?".as_ref()]);
    assert_eq!(code, 0, "{out}");
    assert!(out.contains("사용 예:"), "{out}");
    let (code, out) = run(&["--없는-선택지".as_ref()]);
    assert_eq!(code, 2);
    assert!(out.starts_with("오류: 모르는 선택지입니다"), "{out}");
    let (code, _) = run(&["--cli".as_ref()]);
    assert_eq!(code, 2);
}
