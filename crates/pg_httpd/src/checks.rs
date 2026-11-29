//! 핸들러에 넘기기 전에 서버가 직접 하는 검사: Host, Origin, 세션 토큰.
//!
//! 이 서버는 이 PC의 브라우저에서 연 이 프로그램의 화면만 상대한다. 다른 웹사이트가 브라우저를
//! 시켜 이 서버를 부르는 일을 세 겹으로 막는다.
//!
//! 1. **Host**: 다른 도메인 이름이 127.0.0.1을 가리키게 바꿔치기하는 공격(DNS rebinding)에서는
//!    Host 머리말에 그 도메인 이름이 남는다. 이 PC 주소가 아니면 거절한다.
//! 2. **Origin**: 브라우저는 다른 사이트의 화면이 보낸 요청에 그 사이트의 Origin을 붙인다.
//!    화면의 스크립트는 이 머리말을 바꿀 수 없다.
//! 3. **세션 토큰**: `/api/` 아래는 이 프로그램의 화면만 아는 토큰을 머리말로 보내야 한다.
//!    다른 사이트는 응답을 읽을 수 없어 토큰을 알 수 없고, 사용자 지정 머리말도 붙일 수 없다.

use crate::request::{Head, Method};
use crate::response::Reject;
use crate::token::constant_time_eq;

/// 세션 토큰을 싣는 요청 머리말 이름.
pub const TOKEN_HEADER: &str = "X-Session-Token";

/// 이 접두사로 시작하는 경로는 세션 토큰이 있어야 한다.
pub const API_PREFIX: &str = "/api/";

/// `이름:포트` 꼴에서 포트가 이 서버의 포트인지 본다. 포트가 80일 때만 생략을 받는다.
fn port_matches(given: Option<&str>, port: u16) -> bool {
    match given {
        Some(digits) => digits == port.to_string(),
        None => port == 80,
    }
}

fn split_host_port(text: &str) -> (&str, Option<&str>) {
    match text.rsplit_once(':') {
        Some((name, digits)) => (name, Some(digits)),
        None => (text, None),
    }
}

/// Host 머리말 값이 `127.0.0.1:<포트>` 또는 `localhost:<포트>`인가. `localhost`는 대소문자를 가리지 않는다.
pub(crate) fn host_allowed(host: &str, port: u16) -> bool {
    let (name, given_port) = split_host_port(host);
    (name == "127.0.0.1" || name.eq_ignore_ascii_case("localhost"))
        && port_matches(given_port, port)
}

/// Origin 머리말 값이 `http://127.0.0.1:<포트>` 또는 `http://localhost:<포트>`와 정확히 같은가.
pub(crate) fn origin_allowed(origin: &str, port: u16) -> bool {
    let Some(rest) = origin.strip_prefix("http://") else {
        return false;
    };
    let (name, given_port) = split_host_port(rest);
    (name == "127.0.0.1" || name == "localhost") && port_matches(given_port, port)
}

/// Host가 이 서버의 주소가 아니면 403.
pub(crate) fn check_host(head: &Head, port: u16) -> Result<(), Reject> {
    let message = format!(
        "이 주소로는 열 수 없습니다. 프로그램이 알려 준 주소(http://127.0.0.1:{port}/)로 열어 주세요."
    );
    match head.header("Host") {
        Some(host) if host_allowed(host, port) => Ok(()),
        Some(host) => Err(Reject::new(403, message).with_detail(format!("Host: {host}"))),
        None => Err(Reject::new(403, message).with_detail("Host 머리말 없음")),
    }
}

/// GET·HEAD가 아닌 요청은 Origin이 반드시 있고 이 서버여야 한다. GET·HEAD도 Origin이 있으면 이 서버여야 한다.
pub(crate) fn check_origin(head: &Head, method: Method, port: u16) -> Result<(), Reject> {
    let message =
        "이 프로그램의 화면에서 보낸 요청만 받습니다. 프로그램이 연 화면에서 다시 시도해 주세요.";
    let mut seen = false;
    for origin in head.header_all("Origin") {
        seen = true;
        if !origin_allowed(origin, port) {
            return Err(Reject::new(403, message).with_detail(format!("Origin: {origin}")));
        }
    }
    if !seen && !matches!(method, Method::Get | Method::Head) {
        return Err(Reject::new(403, message).with_detail("Origin 머리말 없음"));
    }
    Ok(())
}

/// 경로가 `/api/`로 시작하면 `X-Session-Token`이 서버 토큰과 같아야 한다.
pub(crate) fn check_token(head: &Head, token: &str) -> Result<(), Reject> {
    if !head.path.starts_with(API_PREFIX) {
        return Ok(());
    }
    let message = "세션 토큰이 없거나 맞지 않습니다. 화면을 새로 고친 뒤 다시 시도해 주세요.";
    match head.header(TOKEN_HEADER) {
        Some(given) if constant_time_eq(given.as_bytes(), token.as_bytes()) => Ok(()),
        Some(_) => Err(Reject::new(403, message).with_detail("세션 토큰 불일치")),
        None => Err(Reject::new(403, message).with_detail("세션 토큰 없음")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn head(method: &str, path: &str, headers: &[(&str, &str)]) -> Head {
        Head {
            method: method.to_string(),
            http11: true,
            path: path.to_string(),
            query: Vec::new(),
            headers: headers
                .iter()
                .map(|(k, v)| (k.to_string(), v.to_string()))
                .collect(),
        }
    }

    #[test]
    fn host_must_name_this_machine_and_port() {
        for good in [
            "127.0.0.1:8080",
            "localhost:8080",
            "LOCALHOST:8080",
            "LocalHost:8080",
        ] {
            assert!(host_allowed(good, 8080), "{good}");
        }
        for bad in [
            "",
            "127.0.0.1",
            "localhost",
            "127.0.0.1:8081",
            "127.0.0.1:08080",
            "127.0.0.1:+8080",
            "127.0.0.1:8080 ",
            "127.0.0.1:",
            "127.0.0.2:8080",
            "127.1:8080",
            "0.0.0.0:8080",
            "[::1]:8080",
            "localhost.:8080",
            "evil.example:8080",
            "127.0.0.1.evil.example:8080",
            "evil.example",
            "localhost:8080.evil.example",
            "127.0.0.1:8080@evil.example",
            "user@127.0.0.1:8080",
            "127.0.0.1:8080:8080",
        ] {
            assert!(!host_allowed(bad, 8080), "{bad}");
        }
    }

    #[test]
    fn port_may_be_omitted_only_for_port_80() {
        assert!(host_allowed("127.0.0.1", 80));
        assert!(host_allowed("localhost", 80));
        assert!(host_allowed("127.0.0.1:80", 80));
        assert!(origin_allowed("http://127.0.0.1", 80));
        assert!(origin_allowed("http://localhost:80", 80));
        assert!(!host_allowed("127.0.0.1", 8080));
        assert!(!origin_allowed("http://localhost", 8080));
    }

    #[test]
    fn origin_must_match_exactly() {
        for good in ["http://127.0.0.1:8080", "http://localhost:8080"] {
            assert!(origin_allowed(good, 8080), "{good}");
        }
        for bad in [
            "",
            "null",
            "http://127.0.0.1:8081",
            "https://127.0.0.1:8080",
            "http://127.0.0.1:8080/",
            "http://LOCALHOST:8080",
            "HTTP://localhost:8080",
            "http://evil.example",
            "http://evil.example:8080",
            "http://127.0.0.1:8080.evil.example",
            "http://localhost:8080@evil.example",
            "http://[::1]:8080",
            "127.0.0.1:8080",
            "file://",
            " http://127.0.0.1:8080",
        ] {
            assert!(!origin_allowed(bad, 8080), "{bad}");
        }
    }

    #[test]
    fn host_check_gives_403_for_wrong_or_missing() {
        assert!(check_host(&head("GET", "/", &[("Host", "127.0.0.1:9")]), 9).is_ok());
        assert!(check_host(&head("GET", "/", &[("host", "localhost:9")]), 9).is_ok());
        let wrong =
            check_host(&head("GET", "/", &[("Host", "evil.example:9")]), 9).expect_err("거절");
        assert_eq!(wrong.status, 403);
        assert!(wrong.detail.contains("evil.example"), "{}", wrong.detail);
        assert!(!wrong.message.contains("evil.example"), "{}", wrong.message);
        let missing = check_host(&head("GET", "/", &[]), 9).expect_err("거절");
        assert_eq!(missing.status, 403);
    }

    #[test]
    fn origin_is_required_for_post_and_checked_for_get() {
        let ok = [("Origin", "http://127.0.0.1:9")];
        let foreign = [("Origin", "http://evil.example")];
        assert!(check_origin(&head("POST", "/", &ok), Method::Post, 9).is_ok());
        assert!(check_origin(&head("GET", "/", &ok), Method::Get, 9).is_ok());
        assert!(check_origin(&head("GET", "/", &[]), Method::Get, 9).is_ok());
        assert!(check_origin(&head("HEAD", "/", &[]), Method::Head, 9).is_ok());
        for (method, headers) in [
            (Method::Post, &foreign[..]),
            (Method::Post, &[][..]),
            (Method::Get, &foreign[..]),
            (Method::Head, &foreign[..]),
            (Method::Post, &[("Origin", "null")][..]),
        ] {
            let reject =
                check_origin(&head(method.as_str(), "/", headers), method, 9).expect_err("거절");
            assert_eq!(reject.status, 403, "{method} {headers:?}");
        }
    }

    #[test]
    fn every_origin_header_must_match() {
        let mixed = [
            ("Origin", "http://127.0.0.1:9"),
            ("Origin", "http://evil.example"),
        ];
        assert!(check_origin(&head("POST", "/", &mixed), Method::Post, 9).is_err());
        let both = [
            ("Origin", "http://127.0.0.1:9"),
            ("origin", "http://localhost:9"),
        ];
        assert!(check_origin(&head("POST", "/", &both), Method::Post, 9).is_ok());
    }

    #[test]
    fn token_is_needed_only_under_api() {
        let token = "0123456789abcdef0123456789abcdef";
        let with = [(TOKEN_HEADER, token)];
        assert!(check_token(&head("GET", "/", &[]), token).is_ok());
        assert!(check_token(&head("GET", "/app.js", &[]), token).is_ok());
        assert!(check_token(&head("GET", "/api", &[]), token).is_ok());
        assert!(check_token(&head("GET", "/apix/y", &[]), token).is_ok());
        assert!(check_token(&head("GET", "/api/info", &with), token).is_ok());
        assert!(check_token(&head("POST", "/api/", &[("x-session-token", token)]), token).is_ok());
        for headers in [
            &[][..],
            &[(TOKEN_HEADER, "")][..],
            &[(TOKEN_HEADER, "0123456789abcdef0123456789abcdee")][..],
            &[(TOKEN_HEADER, "0123456789abcdef0123456789abcde")][..],
            &[(TOKEN_HEADER, "0123456789abcdef0123456789abcdef0")][..],
            &[(TOKEN_HEADER, "0123456789ABCDEF0123456789ABCDEF")][..],
        ] {
            let reject = check_token(&head("GET", "/api/info", headers), token).expect_err("거절");
            assert_eq!(reject.status, 403, "{headers:?}");
            assert!(!reject.message.contains(token));
            assert!(!reject.detail.contains(token));
        }
    }
}
