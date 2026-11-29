//! 실행 파일 자체: 버전·도움말·잘못된 인수, 그리고 --no-browser --port 0으로 띄워 첫 줄 주소로 접속한 뒤 끝내기.

use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpStream;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

fn exe() -> Command {
    Command::new(env!("CARGO_BIN_EXE_cu-pad-grain"))
}

#[test]
fn version_help_and_bad_arguments() {
    let out = exe().arg("--version").output().unwrap();
    assert!(out.status.success());
    assert!(String::from_utf8_lossy(&out.stdout).starts_with("cu-pad-grain "));
    let out = exe().arg("--help").output().unwrap();
    let text = String::from_utf8_lossy(&out.stdout).into_owned();
    assert!(
        text.contains("--ui-dir") && text.contains("--threads") && !text.contains("--data-dir")
    );
    assert!(text.contains("사라집니다"));
    let out = exe().arg("--모름").stdin(Stdio::null()).output().unwrap();
    assert_eq!(out.status.code(), Some(2));
    assert!(String::from_utf8_lossy(&out.stdout).contains("모르는 인수"));
}

fn http(port: u16, method: &str, path: &str, extra: &[(&str, &str)], body: &[u8]) -> String {
    let mut s = TcpStream::connect(("127.0.0.1", port)).unwrap();
    s.set_read_timeout(Some(Duration::from_secs(30))).unwrap();
    let mut head =
        format!("{method} {path} HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nConnection: close\r\n");
    for (k, v) in extra {
        head.push_str(&format!("{k}: {v}\r\n"));
    }
    if method == "POST" {
        head.push_str(&format!("Content-Length: {}\r\n", body.len()));
    }
    head.push_str("\r\n");
    s.write_all(head.as_bytes()).unwrap();
    s.write_all(body).unwrap();
    let mut buf = Vec::new();
    let _ = s.read_to_end(&mut buf);
    String::from_utf8_lossy(&buf).into_owned()
}

#[test]
fn server_starts_prints_address_and_closes() {
    let mut child = exe()
        .args(["--no-browser", "--port", "0", "--threads", "1"])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let stdout = child.stdout.take().unwrap();
    let mut lines = BufReader::new(stdout).lines();
    let first = lines.next().unwrap().unwrap();
    assert!(first.starts_with("http://127.0.0.1:"), "{first}");
    let port: u16 = first
        .trim_start_matches("http://127.0.0.1:")
        .trim_end_matches('/')
        .parse()
        .unwrap();
    let mut rest = Vec::new();
    for _ in 0..3 {
        if let Some(Ok(l)) = lines.next() {
            rest.push(l);
        }
    }
    assert!(rest.join("\n").contains("사라집니다"), "{rest:?}");
    // 화면 파일에서 토큰을 읽어 API를 부른다.
    let page = http(port, "GET", "/dev.html", &[], &[]);
    let marker = "name=\"session-token\" content=\"";
    let start = page.find(marker).unwrap() + marker.len();
    let token = &page[start..start + page[start..].find('"').unwrap()];
    let view = http(port, "GET", "/api/view", &[("X-Session-Token", token)], &[]);
    assert!(view.starts_with("HTTP/1.1 200"), "{view}");
    let origin = format!("http://127.0.0.1:{port}");
    let close = http(
        port,
        "POST",
        "/api/close",
        &[("X-Session-Token", token), ("Origin", &origin)],
        b"{}",
    );
    assert!(close.starts_with("HTTP/1.1 200"), "{close}");
    // 끝날 때까지 기다린다(이 시험이 띄운 프로세스만 끝낸다).
    let deadline = Instant::now() + Duration::from_secs(30);
    loop {
        if let Some(status) = child.try_wait().unwrap() {
            assert!(status.success());
            break;
        }
        if Instant::now() > deadline {
            let _ = child.kill();
            panic!("실행 파일이 끝나지 않았습니다");
        }
        std::thread::sleep(Duration::from_millis(50));
    }
}

/// 이 PC의 바깥쪽 주소(루프백이 아닌 것). UDP 소켓을 '연결'만 해서 경로를 묻는다(패킷은 보내지 않는다).
fn non_loopback_ip() -> Option<std::net::IpAddr> {
    let s = std::net::UdpSocket::bind("0.0.0.0:0").ok()?;
    s.connect("192.0.2.1:9").ok()?; // 문서용 주소(TEST-NET-1). 연결만 하고 보내지 않는다.
    let ip = s.local_addr().ok()?.ip();
    (!ip.is_loopback() && !ip.is_unspecified()).then_some(ip)
}

/// 완료 기준 (g): 실행 파일을 한글·공백 폴더에 복사해 실행하면 127.0.0.1 화면이 열리고, 다른 주소로는 접속되지 않는다.
#[test]
fn copied_exe_in_korean_folder_serves_only_loopback() {
    let base = std::env::temp_dir().join(format!("pg_app 한글 폴더 {}", std::process::id()));
    let _ = std::fs::remove_dir_all(&base);
    let bin = base.join("회사 PC 복사본");
    std::fs::create_dir_all(&bin).unwrap();
    let exe_path = bin.join("cu-pad-grain.exe");
    std::fs::copy(env!("CARGO_BIN_EXE_cu-pad-grain"), &exe_path).unwrap();
    let mut child = Command::new(&exe_path)
        .args(["--no-browser", "--port", "0"])
        .current_dir(&bin)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let stdout = child.stdout.take().unwrap();
    let mut lines = BufReader::new(stdout).lines();
    let first = lines.next().unwrap().unwrap();
    assert!(first.starts_with("http://127.0.0.1:"), "{first}");
    let port: u16 = first
        .trim_start_matches("http://127.0.0.1:")
        .trim_end_matches('/')
        .parse()
        .unwrap();
    // 첫 화면(index.html)이 열리고 토큰과 버전이 심겨 있다.
    let page = http(port, "GET", "/", &[], &[]);
    assert!(page.starts_with("HTTP/1.1 200"), "{page}");
    assert!(page.contains("Content-Security-Policy"));
    assert!(!page.contains("__SESSION_TOKEN__") && !page.contains("__APP_VERSION__"));
    for asset in [
        "/js/main.js",
        "/js/lib/api.js",
        "/css/base.css",
        "/js/screens/input.js",
    ] {
        let r = http(port, "GET", asset, &[], &[]);
        assert!(
            r.starts_with("HTTP/1.1 200"),
            "{asset}: {}",
            &r[..r.len().min(200)]
        );
    }
    // 다른 Host 이름으로는 거절된다.
    let mut s = TcpStream::connect(("127.0.0.1", port)).unwrap();
    s.set_read_timeout(Some(Duration::from_secs(10))).unwrap();
    s.write_all(b"GET / HTTP/1.1\r\nHost: example.com\r\nConnection: close\r\n\r\n")
        .unwrap();
    let mut buf = Vec::new();
    let _ = s.read_to_end(&mut buf);
    assert!(String::from_utf8_lossy(&buf).starts_with("HTTP/1.1 403"));
    // 바깥쪽 주소로는 연결 자체가 되지 않는다(127.0.0.1에만 묶임).
    if let Some(ip) = non_loopback_ip() {
        let r = TcpStream::connect_timeout(
            &std::net::SocketAddr::new(ip, port),
            Duration::from_secs(2),
        );
        assert!(r.is_err(), "{ip}:{port}로 연결되었습니다");
    }
    let marker = "name=\"session-token\" content=\"";
    let start = page.find(marker).unwrap() + marker.len();
    let token = &page[start..start + page[start..].find('"').unwrap()];
    let origin = format!("http://127.0.0.1:{port}");
    let close = http(
        port,
        "POST",
        "/api/close",
        &[("X-Session-Token", token), ("Origin", &origin)],
        b"{}",
    );
    assert!(close.starts_with("HTTP/1.1 200"), "{close}");
    let deadline = Instant::now() + Duration::from_secs(30);
    while child.try_wait().unwrap().is_none() {
        if Instant::now() > deadline {
            let _ = child.kill();
            panic!("실행 파일이 끝나지 않았습니다");
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    let _ = std::fs::remove_dir_all(&base);
}
