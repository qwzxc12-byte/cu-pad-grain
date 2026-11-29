//! 응답 만들기와, 응답 머리 부분의 직렬화.

use std::fmt;
use std::fmt::Write as _;

const TYPE_JSON: &str = "application/json; charset=utf-8";
const TYPE_HTML: &str = "text/html; charset=utf-8";
const TYPE_TEXT: &str = "text/plain; charset=utf-8";
const TYPE_JAVASCRIPT: &str = "text/javascript; charset=utf-8";
const TYPE_CSS: &str = "text/css; charset=utf-8";

/// 서버가 모든 응답에 붙이는 보안 머리말(Content-Security-Policy는 설정값이라 따로 붙인다).
const DEFAULT_HEADERS: [(&str, &str); 6] = [
    ("Cache-Control", "no-store"),
    ("X-Content-Type-Options", "nosniff"),
    ("Referrer-Policy", "no-referrer"),
    ("X-Frame-Options", "DENY"),
    ("Cross-Origin-Resource-Policy", "same-origin"),
    ("Cross-Origin-Opener-Policy", "same-origin"),
];

/// 서버가 직접 정하는 머리말. 핸들러가 주어도 쓰지 않는다.
const SERVER_OWNED_HEADERS: [&str; 3] = ["Content-Length", "Connection", "Transfer-Encoding"];

/// 핸들러가 돌려주는 응답.
///
/// 보안 머리말(`Cache-Control: no-store`, `X-Content-Type-Options: nosniff`, CSP 등)과
/// `Content-Length`, `Connection: close`는 서버가 붙인다. 핸들러는 상태, 내용 형식, 본문만 정하면 된다.
#[derive(Clone, PartialEq, Eq)]
pub struct Response {
    status: u16,
    headers: Vec<(String, String)>,
    body: Vec<u8>,
}

impl Response {
    fn with_type(status: u16, content_type: &str, body: Vec<u8>) -> Response {
        Response {
            status,
            headers: vec![("Content-Type".to_string(), content_type.to_string())],
            body,
        }
    }

    /// JSON 본문. `body`는 이미 직렬화된 JSON 문자열이다.
    pub fn json(status: u16, body: String) -> Response {
        Response::with_type(status, TYPE_JSON, body.into_bytes())
    }

    /// HTML 본문(상태 200).
    pub fn html(body: impl Into<String>) -> Response {
        Response::with_type(200, TYPE_HTML, body.into().into_bytes())
    }

    /// 일반 글 본문.
    pub fn text(status: u16, body: impl Into<String>) -> Response {
        Response::with_type(status, TYPE_TEXT, body.into().into_bytes())
    }

    /// JavaScript 파일(상태 200).
    pub fn javascript(body: impl Into<String>) -> Response {
        Response::with_type(200, TYPE_JAVASCRIPT, body.into().into_bytes())
    }

    /// CSS 파일(상태 200).
    pub fn css(body: impl Into<String>) -> Response {
        Response::with_type(200, TYPE_CSS, body.into().into_bytes())
    }

    /// 임의 형식의 바이트 본문(상태 200). 예: `Response::bytes("image/png", png)`
    pub fn bytes(content_type: &str, body: Vec<u8>) -> Response {
        Response::with_type(200, content_type, body)
    }

    /// 본문 없는 응답. 예: `Response::empty(204)`
    pub fn empty(status: u16) -> Response {
        Response {
            status,
            headers: Vec::new(),
            body: Vec::new(),
        }
    }

    /// 오류 응답. 본문은 `{"error":"메시지"}`이고 메시지는 화면에 그대로 보여 줄 한국어 문장이다.
    pub fn error_json(status: u16, message: &str) -> Response {
        Response::json(status, format!("{{\"error\":{}}}", json_string(message)))
    }

    /// 404 오류 응답.
    pub fn not_found() -> Response {
        Response::error_json(404, "요청한 주소를 찾을 수 없습니다.")
    }

    /// 머리말 하나를 정한다. 같은 이름(대소문자 무시)이 이미 있으면 값을 바꾼다.
    ///
    /// 서버가 붙이는 보안 머리말과 같은 이름을 주면 이 응답에서는 그 값이 대신 쓰인다.
    /// `Content-Length`, `Connection`, `Transfer-Encoding`은 서버가 정하므로 무시된다.
    /// 이름이나 값에 줄바꿈 같은 제어 문자가 있으면 보낼 때 그 머리말을 버린다(응답 분할 방지).
    pub fn with_header(mut self, name: &str, value: &str) -> Response {
        match self
            .headers
            .iter_mut()
            .find(|(existing, _)| existing.eq_ignore_ascii_case(name))
        {
            Some(slot) => slot.1 = value.to_string(),
            None => self.headers.push((name.to_string(), value.to_string())),
        }
        self
    }

    /// 상태 코드를 바꾼다.
    pub fn with_status(mut self, status: u16) -> Response {
        self.status = status;
        self
    }

    /// 상태 코드.
    pub fn status(&self) -> u16 {
        self.status
    }

    /// 핸들러가 정한 머리말 값(이름은 대소문자 무시).
    pub fn header(&self, name: &str) -> Option<&str> {
        self.headers
            .iter()
            .find(|(existing, _)| existing.eq_ignore_ascii_case(name))
            .map(|(_, value)| value.as_str())
    }

    /// 핸들러가 정한 머리말 전부. 서버가 붙이는 기본 머리말은 들어 있지 않다.
    pub fn headers(&self) -> &[(String, String)] {
        &self.headers
    }

    /// 본문.
    pub fn body(&self) -> &[u8] {
        &self.body
    }

    /// 본문을 꺼낸다.
    pub fn into_body(self) -> Vec<u8> {
        self.body
    }

    /// 이 상태 코드로 본문을 보낼 수 있는가. 204와 304는 본문을 실을 수 없다.
    pub(crate) fn may_carry_body(&self) -> bool {
        !matches!(self.status, 204 | 304)
    }

    /// 상태 줄과 머리말(끝의 빈 줄까지)을 만든다. 돌려주는 수는 버린 머리말 개수다.
    ///
    /// `Content-Length`는 HEAD 요청에도 본문 길이 그대로 적는다(본문을 보내지 않는 것은 호출자가 한다).
    pub(crate) fn encode_head(&self, csp: &str) -> (Vec<u8>, usize) {
        let mut fields: Vec<(&str, &str)> = DEFAULT_HEADERS.to_vec();
        fields.push(("Content-Security-Policy", csp));
        let mut dropped = 0;
        for (name, value) in &self.headers {
            if !is_safe_header(name, value) {
                dropped += 1;
                continue;
            }
            if SERVER_OWNED_HEADERS
                .iter()
                .any(|owned| owned.eq_ignore_ascii_case(name))
            {
                continue;
            }
            match fields
                .iter_mut()
                .find(|(existing, _)| existing.eq_ignore_ascii_case(name))
            {
                Some(slot) => slot.1 = value,
                None => fields.push((name, value)),
            }
        }

        let mut head = String::with_capacity(640);
        let _ = write!(
            head,
            "HTTP/1.1 {} {}\r\n",
            self.status,
            reason_phrase(self.status)
        );
        for (name, value) in fields {
            let _ = write!(head, "{name}: {value}\r\n");
        }
        if self.may_carry_body() {
            let _ = write!(head, "Content-Length: {}\r\n", self.body.len());
        }
        // keep-alive는 지원하지 않는다. 응답 하나를 보내고 연결을 닫는다.
        head.push_str("Connection: close\r\n\r\n");
        (head.into_bytes(), dropped)
    }
}

impl fmt::Debug for Response {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        // 본문은 수백 MB일 수 있어 길이만 보인다.
        f.debug_struct("Response")
            .field("status", &self.status)
            .field("headers", &self.headers)
            .field("body_len", &self.body.len())
            .finish()
    }
}

/// 머리말 이름에 쓸 수 있는 글자(RFC 9110의 token).
pub(crate) fn is_token_byte(byte: u8) -> bool {
    byte.is_ascii_alphanumeric() || b"!#$%&'*+-.^_`|~".contains(&byte)
}

/// 머리말 값에 쓸 수 없는 바이트: 탭을 뺀 제어 문자(줄바꿈, NUL 포함)와 DEL.
pub(crate) fn is_forbidden_value_byte(byte: u8) -> bool {
    (byte < 0x20 && byte != b'\t') || byte == 0x7f
}

/// 핸들러가 준 머리말을 그대로 내보내도 되는가.
fn is_safe_header(name: &str, value: &str) -> bool {
    !name.is_empty()
        && name.bytes().all(is_token_byte)
        && !value.bytes().any(is_forbidden_value_byte)
}

/// 상태 코드의 영어 설명 문구. 브라우저는 이 문구를 쓰지 않지만 형식상 붙인다.
pub(crate) fn reason_phrase(status: u16) -> &'static str {
    match status {
        200 => "OK",
        201 => "Created",
        202 => "Accepted",
        204 => "No Content",
        206 => "Partial Content",
        301 => "Moved Permanently",
        302 => "Found",
        303 => "See Other",
        304 => "Not Modified",
        307 => "Temporary Redirect",
        308 => "Permanent Redirect",
        400 => "Bad Request",
        401 => "Unauthorized",
        403 => "Forbidden",
        404 => "Not Found",
        405 => "Method Not Allowed",
        406 => "Not Acceptable",
        408 => "Request Timeout",
        409 => "Conflict",
        410 => "Gone",
        411 => "Length Required",
        412 => "Precondition Failed",
        413 => "Content Too Large",
        414 => "URI Too Long",
        415 => "Unsupported Media Type",
        416 => "Range Not Satisfiable",
        417 => "Expectation Failed",
        422 => "Unprocessable Content",
        429 => "Too Many Requests",
        431 => "Request Header Fields Too Large",
        500 => "Internal Server Error",
        501 => "Not Implemented",
        503 => "Service Unavailable",
        505 => "HTTP Version Not Supported",
        507 => "Insufficient Storage",
        // 표에 없는 코드는 백의 자리로 뭉뚱그린다.
        other => match other / 100 {
            2 => "OK",
            3 => "Redirection",
            4 => "Client Error",
            _ => "Server Error",
        },
    }
}

/// 문자열을 JSON 문자열 표기(양쪽 큰따옴표 포함)로 바꾼다.
///
/// 큰따옴표, 역슬래시, 제어 문자를 이스케이프한다. 한글 같은 글자는 그대로 둔다.
/// JavaScript에서 줄바꿈으로 읽히는 U+2028·U+2029도 이스케이프한다.
///
/// ```
/// assert_eq!(pg_httpd::json_string("가\"나\n"), "\"가\\\"나\\n\"");
/// ```
pub fn json_string(text: &str) -> String {
    let mut out = String::with_capacity(text.len() + 2);
    out.push('"');
    for ch in text.chars() {
        match ch {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            '\u{08}' => out.push_str("\\b"),
            '\u{0c}' => out.push_str("\\f"),
            other
                if u32::from(other) < 0x20
                    || matches!(other, '\u{7f}' | '\u{2028}' | '\u{2029}') =>
            {
                let _ = write!(out, "\\u{:04x}", u32::from(other));
            }
            other => out.push(other),
        }
    }
    out.push('"');
    out
}

/// 서버가 핸들러에 넘기지 않고 스스로 답하는 거절.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Reject {
    /// 응답 상태 코드.
    pub status: u16,
    /// 응답 본문(`{"error": ...}`)에 싣는 한국어 설명.
    pub message: String,
    /// 로그에만 남기는 덧붙임(받은 값 등). 응답에는 싣지 않는다.
    pub detail: String,
    /// 405 응답에 붙이는 `Allow` 값.
    pub allow: Option<&'static str>,
}

impl Reject {
    pub(crate) fn new(status: u16, message: impl Into<String>) -> Reject {
        Reject {
            status,
            message: message.into(),
            detail: String::new(),
            allow: None,
        }
    }

    pub(crate) fn with_detail(mut self, detail: impl Into<String>) -> Reject {
        self.detail = detail.into();
        self
    }

    pub(crate) fn with_allow(mut self, methods: &'static str) -> Reject {
        self.allow = Some(methods);
        self
    }

    pub(crate) fn to_response(&self) -> Response {
        let response = Response::error_json(self.status, &self.message);
        match self.allow {
            Some(methods) => response.with_header("Allow", methods),
            None => response,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn head_text(response: &Response) -> String {
        let (head, _) = response.encode_head("default-src 'none'");
        String::from_utf8(head).expect("머리 부분은 UTF-8")
    }

    #[test]
    fn helpers_set_status_type_and_body() {
        let json = Response::json(201, "{\"a\":1}".to_string());
        assert_eq!(json.status(), 201);
        assert_eq!(json.header("content-type"), Some(TYPE_JSON));
        assert_eq!(json.body(), b"{\"a\":1}");

        let html = Response::html("<p>안녕</p>");
        assert_eq!(html.status(), 200);
        assert_eq!(html.header("Content-Type"), Some(TYPE_HTML));
        assert_eq!(html.body(), "<p>안녕</p>".as_bytes());

        let text = Response::text(404, "없음");
        assert_eq!(text.status(), 404);
        assert_eq!(text.header("Content-Type"), Some(TYPE_TEXT));

        assert_eq!(
            Response::javascript("1").header("Content-Type"),
            Some(TYPE_JAVASCRIPT)
        );
        assert_eq!(Response::css("a{}").header("Content-Type"), Some(TYPE_CSS));

        let bytes = Response::bytes("image/png", vec![1, 2, 3]);
        assert_eq!(bytes.status(), 200);
        assert_eq!(bytes.header("Content-Type"), Some("image/png"));
        assert_eq!(bytes.clone().into_body(), vec![1, 2, 3]);

        let empty = Response::empty(204);
        assert_eq!(empty.status(), 204);
        assert!(empty.headers().is_empty());
        assert!(empty.body().is_empty());

        assert_eq!(Response::not_found().status(), 404);
        assert_eq!(Response::empty(200).with_status(202).status(), 202);
    }

    #[test]
    fn error_json_escapes_the_message() {
        let response = Response::error_json(400, "따옴표 \" 역슬래시 \\ 줄바꿈 \n 탭 \t 끝");
        assert_eq!(
            String::from_utf8(response.body().to_vec()).expect("UTF-8"),
            "{\"error\":\"따옴표 \\\" 역슬래시 \\\\ 줄바꿈 \\n 탭 \\t 끝\"}"
        );
        assert_eq!(response.header("Content-Type"), Some(TYPE_JSON));
    }

    #[test]
    fn json_string_escapes_every_control_character() {
        assert_eq!(json_string(""), "\"\"");
        assert_eq!(json_string("한글 abc"), "\"한글 abc\"");
        assert_eq!(json_string("\u{08}\u{0c}\r"), "\"\\b\\f\\r\"");
        assert_eq!(
            json_string("\u{00}\u{1f}\u{7f}"),
            "\"\\u0000\\u001f\\u007f\""
        );
        assert_eq!(json_string("\u{2028}\u{2029}"), "\"\\u2028\\u2029\"");
        // 이스케이프한 결과에는 날것의 제어 문자가 하나도 남지 않는다.
        let all: String = (0u8..0x20).map(char::from).collect();
        assert!(json_string(&all).chars().all(|c| u32::from(c) >= 0x20));
        // 그림 문자(BMP 밖)도 그대로 둔다.
        assert_eq!(json_string("😀"), "\"😀\"");
    }

    #[test]
    fn head_has_every_default_header_once() {
        let text = head_text(&Response::text(200, "가나다"));
        assert!(text.starts_with("HTTP/1.1 200 OK\r\n"), "{text}");
        assert!(text.ends_with("Connection: close\r\n\r\n"), "{text}");
        for line in [
            "Cache-Control: no-store\r\n",
            "X-Content-Type-Options: nosniff\r\n",
            "Referrer-Policy: no-referrer\r\n",
            "X-Frame-Options: DENY\r\n",
            "Cross-Origin-Resource-Policy: same-origin\r\n",
            "Cross-Origin-Opener-Policy: same-origin\r\n",
            "Content-Security-Policy: default-src 'none'\r\n",
            "Content-Type: text/plain; charset=utf-8\r\n",
            "Content-Length: 9\r\n",
            "Connection: close\r\n",
        ] {
            assert_eq!(text.matches(line).count(), 1, "{line:?} in {text}");
        }
    }

    #[test]
    fn handler_header_replaces_default_but_never_framing() {
        let response = Response::text(200, "x")
            .with_header("cache-control", "max-age=60")
            .with_header("Content-Security-Policy", "default-src 'self'")
            .with_header("Content-Length", "999")
            .with_header("connection", "keep-alive")
            .with_header("Transfer-Encoding", "chunked")
            .with_header("X-Extra", "1");
        let text = head_text(&response);
        assert!(text.contains("Cache-Control: max-age=60\r\n"), "{text}");
        assert!(!text.contains("no-store"), "{text}");
        assert!(
            text.contains("Content-Security-Policy: default-src 'self'\r\n"),
            "{text}"
        );
        assert!(!text.contains("default-src 'none'"), "{text}");
        assert!(text.contains("Content-Length: 1\r\n"), "{text}");
        assert!(!text.contains("999"), "{text}");
        assert!(!text.to_ascii_lowercase().contains("keep-alive"), "{text}");
        assert!(
            !text.to_ascii_lowercase().contains("transfer-encoding"),
            "{text}"
        );
        assert!(text.contains("X-Extra: 1\r\n"), "{text}");
        assert_eq!(text.matches("Connection:").count(), 1, "{text}");
    }

    #[test]
    fn headers_with_line_breaks_or_bad_names_are_dropped() {
        let response = Response::text(200, "x")
            .with_header("X-Split", "a\r\nSet-Cookie: stolen=1")
            .with_header("X-Lf", "a\nb")
            .with_header("X-Cr", "a\rb")
            .with_header("X-Nul", "a\0b")
            .with_header("Bad Name", "v")
            .with_header("Bad:Name", "v")
            .with_header("Bad\r\nName", "v")
            .with_header("", "v")
            .with_header("X-Tab", "a\tb")
            .with_header("X-Korean", "한글 값");
        let (head, dropped) = response.encode_head("default-src 'none'");
        let text = String::from_utf8(head).expect("UTF-8");
        assert_eq!(dropped, 8, "{text}");
        assert!(!text.contains("Set-Cookie"), "{text}");
        assert!(!text.contains("X-Split"), "{text}");
        assert!(!text.contains("Bad"), "{text}");
        assert!(text.contains("X-Tab: a\tb\r\n"), "{text}");
        assert!(text.contains("X-Korean: 한글 값\r\n"), "{text}");
        // 머리 부분의 모든 줄은 "이름: 값" 꼴이거나 상태 줄이거나 빈 줄이다.
        for line in text.split("\r\n").skip(1) {
            assert!(line.is_empty() || line.contains(": "), "{line:?}");
            assert!(!line.contains('\n') && !line.contains('\r'), "{line:?}");
        }
    }

    #[test]
    fn with_header_replaces_same_name_ignoring_case() {
        let response = Response::html("x")
            .with_header("content-type", "text/plain")
            .with_header("X-A", "1")
            .with_header("x-a", "2");
        assert_eq!(response.headers().len(), 2);
        assert_eq!(response.header("Content-Type"), Some("text/plain"));
        assert_eq!(response.header("X-A"), Some("2"));
    }

    #[test]
    fn no_content_responses_have_no_length() {
        let text = head_text(&Response::empty(204));
        assert!(text.starts_with("HTTP/1.1 204 No Content\r\n"), "{text}");
        assert!(!text.contains("Content-Length"), "{text}");
        let text = head_text(&Response::empty(304));
        assert!(!text.contains("Content-Length"), "{text}");
        let text = head_text(&Response::empty(200));
        assert!(text.contains("Content-Length: 0\r\n"), "{text}");
    }

    #[test]
    fn reason_phrases_cover_what_the_server_sends() {
        for (status, phrase) in [
            (200, "OK"),
            (400, "Bad Request"),
            (403, "Forbidden"),
            (404, "Not Found"),
            (405, "Method Not Allowed"),
            (408, "Request Timeout"),
            (411, "Length Required"),
            (413, "Content Too Large"),
            (414, "URI Too Long"),
            (417, "Expectation Failed"),
            (431, "Request Header Fields Too Large"),
            (500, "Internal Server Error"),
            (501, "Not Implemented"),
            (503, "Service Unavailable"),
            (505, "HTTP Version Not Supported"),
        ] {
            assert_eq!(reason_phrase(status), phrase);
        }
        assert_eq!(reason_phrase(299), "OK");
        assert_eq!(reason_phrase(399), "Redirection");
        assert_eq!(reason_phrase(499), "Client Error");
        assert_eq!(reason_phrase(599), "Server Error");
    }

    #[test]
    fn reject_becomes_error_json_with_allow() {
        let reject = Reject::new(405, "안 됩니다")
            .with_detail("PUT")
            .with_allow("GET, HEAD, POST");
        let response = reject.to_response();
        assert_eq!(response.status(), 405);
        assert_eq!(response.header("Allow"), Some("GET, HEAD, POST"));
        assert_eq!(response.body(), "{\"error\":\"안 됩니다\"}".as_bytes());
    }

    #[test]
    fn debug_shows_body_length_only() {
        let text = format!(
            "{:?}",
            Response::bytes("application/octet-stream", vec![0; 5000])
        );
        assert!(text.contains("body_len: 5000"), "{text}");
        assert!(text.len() < 300, "{text}");
    }
}
