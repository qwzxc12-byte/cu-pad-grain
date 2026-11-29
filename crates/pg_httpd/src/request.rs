//! 요청: 메서드, 경로, 질의, 머리말, 본문. 그리고 요청 머리 부분(요청 줄 + 머리말)의 해석.
//!
//! 이 파일의 해석 함수는 소켓을 모른다. 바이트를 받아 결과나 거절([`Reject`])을 돌려줄 뿐이라
//! 소켓 없이 시험할 수 있다. 어떤 입력에도 panic하지 않는다.

use std::fmt;

use crate::response::{Reject, is_forbidden_value_byte, is_token_byte};

/// 서버가 받는 요청 방식. 이 밖의 방식은 핸들러에 오지 않고 405로 거절된다.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Method {
    /// 읽기.
    Get,
    /// 읽기와 같지만 응답 본문을 보내지 않는다. 핸들러는 GET처럼 답하면 되고, 본문은 서버가 뺀다.
    Head,
    /// 본문을 실어 보내는 요청.
    Post,
}

impl Method {
    /// `"GET"`, `"HEAD"`, `"POST"`.
    pub fn as_str(self) -> &'static str {
        match self {
            Method::Get => "GET",
            Method::Head => "HEAD",
            Method::Post => "POST",
        }
    }

    fn from_token(token: &str) -> Option<Method> {
        match token {
            "GET" => Some(Method::Get),
            "HEAD" => Some(Method::Head),
            "POST" => Some(Method::Post),
            _ => None,
        }
    }
}

impl fmt::Display for Method {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// 핸들러가 받는 요청. 서버의 검사(Host, Origin, 세션 토큰, 크기 한도)를 모두 통과한 것만 온다.
#[derive(Clone)]
pub struct Request {
    /// 요청 방식.
    pub method: Method,
    /// 퍼센트 디코드한 경로. 늘 `/`로 시작한다. 예: `/api/파일`
    pub path: String,
    /// 디코드한 질의 `(이름, 값)` 목록. 받은 순서 그대로다.
    pub query: Vec<(String, String)>,
    /// 본문 전체. 본문이 없으면 비어 있다.
    pub body: Vec<u8>,
    headers: Vec<(String, String)>,
}

impl Request {
    /// 소켓 없이 요청을 만든다. 핸들러를 직접 불러 시험할 때 쓴다.
    ///
    /// `target`은 브라우저가 보내는 것과 같은 `/경로?질의` 꼴이다(퍼센트 인코딩 가능).
    ///
    /// ```
    /// use pg_httpd::{Method, Request};
    /// let request = Request::new(Method::Get, "/api/list?page=2&name=%ED%8C%A8%EB%93%9C").unwrap();
    /// assert_eq!(request.path, "/api/list");
    /// assert_eq!(request.query_get("name"), Some("패드"));
    /// ```
    pub fn new(method: Method, target: &str) -> Result<Request, String> {
        let (path, query) = parse_target(target.as_bytes()).map_err(|reject| reject.message)?;
        Ok(Request {
            method,
            path,
            query,
            body: Vec::new(),
            headers: Vec::new(),
        })
    }

    /// 머리말 하나를 덧붙인다(시험용).
    pub fn with_header(mut self, name: &str, value: &str) -> Request {
        self.headers.push((name.to_string(), value.to_string()));
        self
    }

    /// 본문을 정한다(시험용).
    pub fn with_body(mut self, body: Vec<u8>) -> Request {
        self.body = body;
        self
    }

    pub(crate) fn from_parts(
        method: Method,
        path: String,
        query: Vec<(String, String)>,
        headers: Vec<(String, String)>,
        body: Vec<u8>,
    ) -> Request {
        Request {
            method,
            path,
            query,
            body,
            headers,
        }
    }

    /// 머리말 값. 이름은 대소문자를 가리지 않는다. 같은 이름이 여럿이면 첫 번째 값이다.
    ///
    /// 값은 앞뒤 공백을 뗀 것이다. ASCII가 아닌 글자를 머리말로 받으려면 보내는 쪽에서 퍼센트
    /// 인코딩하고 [`percent_decode`]로 푼다(브라우저의 fetch는 머리말에 한글을 그대로 싣지 못한다).
    pub fn header(&self, name: &str) -> Option<&str> {
        find_header(&self.headers, name)
    }

    /// 받은 머리말 전부(받은 순서, 이름은 받은 대소문자 그대로).
    pub fn headers(&self) -> &[(String, String)] {
        &self.headers
    }

    /// 질의 값. 같은 이름이 여럿이면 첫 번째 값이다. 이름은 대소문자를 가린다.
    pub fn query_get(&self, name: &str) -> Option<&str> {
        self.query
            .iter()
            .find(|(key, _)| key == name)
            .map(|(_, value)| value.as_str())
    }
}

impl fmt::Debug for Request {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        // 본문은 수백 MB일 수 있어 길이만 보인다.
        f.debug_struct("Request")
            .field("method", &self.method)
            .field("path", &self.path)
            .field("query", &self.query)
            .field("headers", &self.headers)
            .field("body_len", &self.body.len())
            .finish()
    }
}

fn find_header<'a>(headers: &'a [(String, String)], name: &str) -> Option<&'a str> {
    headers
        .iter()
        .find(|(key, _)| key.eq_ignore_ascii_case(name))
        .map(|(_, value)| value.as_str())
}

/// 해석을 마친 요청 머리 부분.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Head {
    /// 받은 그대로의 메서드 글자(예: `GET`, `PUT`).
    pub method: String,
    /// HTTP/1.1이면 참, HTTP/1.0이면 거짓.
    pub http11: bool,
    /// 디코드한 경로.
    pub path: String,
    /// 디코드한 질의.
    pub query: Vec<(String, String)>,
    /// 머리말(받은 순서).
    pub headers: Vec<(String, String)>,
}

impl Head {
    /// 머리말 값(이름 대소문자 무시, 첫 번째 것).
    pub(crate) fn header(&self, name: &str) -> Option<&str> {
        find_header(&self.headers, name)
    }

    /// 같은 이름의 머리말 값 전부.
    pub(crate) fn header_all<'a>(&'a self, name: &'a str) -> impl Iterator<Item = &'a str> + 'a {
        self.headers
            .iter()
            .filter(move |(key, _)| key.eq_ignore_ascii_case(name))
            .map(|(_, value)| value.as_str())
    }
}

/// 머리 부분이 끝나는 자리(빈 줄 바로 뒤)를 찾는다. 아직 다 오지 않았으면 `None`.
///
/// `scanned`는 지난번까지 이미 살펴본 길이다. 끝 표시가 읽기 경계에 걸쳐 올 수 있어 조금 앞에서부터
/// 다시 본다. 줄 끝은 CRLF와 LF를 모두 받는다.
pub(crate) fn find_head_end(buffer: &[u8], scanned: usize) -> Option<usize> {
    let start = scanned.saturating_sub(2);
    let mut index = start;
    while let Some(offset) = buffer.get(index..)?.iter().position(|&b| b == b'\n') {
        let newline = index + offset;
        match (buffer.get(newline + 1), buffer.get(newline + 2)) {
            (Some(b'\n'), _) => return Some(newline + 2),
            (Some(b'\r'), Some(b'\n')) => return Some(newline + 3),
            _ => index = newline + 1,
        }
    }
    None
}

fn bad_request(message: &str) -> Reject {
    Reject::new(400, message)
}

/// 요청 머리 부분(빈 줄까지)을 해석한다.
pub(crate) fn parse_head(bytes: &[u8], max_header_count: usize) -> Result<Head, Reject> {
    let mut lines = bytes
        .split(|&b| b == b'\n')
        .map(|line| line.strip_suffix(b"\r").unwrap_or(line));
    let (method, target, http11) = parse_request_line(lines.next().unwrap_or_default())?;
    let (path, query) = parse_target(target)?;

    let mut headers: Vec<(String, String)> = Vec::new();
    for line in lines {
        if line.is_empty() {
            break;
        }
        if headers.len() >= max_header_count {
            return Err(Reject::new(
                431,
                format!("요청 머리말이 너무 많습니다(최대 {max_header_count}개)."),
            ));
        }
        headers.push(parse_header_line(line)?);
    }
    for name in ["Host", "Content-Length"] {
        let count = headers
            .iter()
            .filter(|(key, _)| key.eq_ignore_ascii_case(name))
            .count();
        if count > 1 {
            return Err(bad_request(&format!(
                "요청에 {name} 머리말이 두 번 이상 들어 있습니다."
            )));
        }
    }
    Ok(Head {
        method,
        http11,
        path,
        query,
        headers,
    })
}

/// 요청 줄 `METHOD SP target SP HTTP/1.x`를 나눈다.
fn parse_request_line(line: &[u8]) -> Result<(String, &[u8], bool), Reject> {
    let malformed = || bad_request("요청의 첫 줄 형식이 잘못되었습니다.");
    if line.is_empty() || line.iter().any(|&b| b < 0x20 || b == 0x7f) {
        return Err(malformed());
    }
    let mut parts = line.split(|&b| b == b' ');
    let (Some(method), Some(target), Some(version), None) =
        (parts.next(), parts.next(), parts.next(), parts.next())
    else {
        return Err(malformed());
    };
    if method.is_empty() || target.is_empty() || !method.iter().copied().all(is_token_byte) {
        return Err(malformed());
    }
    let http11 = match version {
        b"HTTP/1.1" => true,
        b"HTTP/1.0" => false,
        [b'H', b'T', b'T', b'P', b'/', major, b'.', minor]
            if major.is_ascii_digit() && minor.is_ascii_digit() =>
        {
            return Err(Reject::new(505, "HTTP/1.0과 HTTP/1.1만 지원합니다."));
        }
        _ => return Err(malformed()),
    };
    Ok((String::from_utf8_lossy(method).into_owned(), target, http11))
}

/// 머리말 한 줄 `이름: 값`을 나눈다.
fn parse_header_line(line: &[u8]) -> Result<(String, String), Reject> {
    let malformed = || bad_request("요청 머리말 형식이 잘못되었습니다.");
    // 공백으로 시작하는 줄은 앞 줄에 이어 붙이는 옛 표기다. 받지 않는다.
    let colon = line.iter().position(|&b| b == b':').ok_or_else(malformed)?;
    let (name, rest) = line.split_at(colon);
    let value = rest.get(1..).unwrap_or_default().trim_ascii();
    if name.is_empty() || !name.iter().copied().all(is_token_byte) {
        return Err(malformed());
    }
    if value.iter().copied().any(is_forbidden_value_byte) {
        return Err(malformed());
    }
    Ok((
        String::from_utf8_lossy(name).into_owned(),
        String::from_utf8_lossy(value).into_owned(),
    ))
}

/// 요청 대상 `/경로?질의`를 경로와 질의로 나누고 퍼센트 디코드한다.
pub(crate) fn parse_target(target: &[u8]) -> Result<(String, Vec<(String, String)>), Reject> {
    if target.first() != Some(&b'/') {
        return Err(bad_request("요청 주소는 /로 시작하는 경로여야 합니다."));
    }
    if target.iter().any(|&b| b <= 0x20 || b == 0x7f) {
        return Err(bad_request(
            "요청 주소에 공백이나 제어 문자를 그대로 쓸 수 없습니다.",
        ));
    }
    let (raw_path, raw_query) = match target.iter().position(|&b| b == b'?') {
        Some(mark) => (&target[..mark], &target[mark + 1..]),
        None => (target, &[][..]),
    };
    let bad_encoding = || bad_request("요청 주소의 % 표기가 잘못되었습니다.");
    let path = decode_component(raw_path, false).ok_or_else(bad_encoding)?;
    if path.chars().any(char::is_control) {
        return Err(bad_request("요청 경로에 제어 문자를 쓸 수 없습니다."));
    }
    // `/`뿐 아니라 `\`로 나눈 조각도 본다. Windows에서는 `\`도 폴더를 나누는 글자라서, 경로를 파일
    // 이름으로 쓰는 핸들러가 있다면 `..\`로 위 폴더를 가리킬 수 있다.
    if path
        .split(['/', '\\'])
        .any(|segment| segment == "." || segment == "..")
    {
        return Err(bad_request("요청 경로에 . 또는 .. 조각을 쓸 수 없습니다."));
    }
    let query = parse_query(raw_query).ok_or_else(bad_encoding)?;
    Ok((path, query))
}

/// `a=1&b=%ED%95%9C` 꼴의 질의를 `(이름, 값)` 목록으로 바꾼다. `+`는 공백으로 읽는다.
fn parse_query(raw: &[u8]) -> Option<Vec<(String, String)>> {
    let mut pairs = Vec::new();
    for piece in raw.split(|&b| b == b'&') {
        if piece.is_empty() {
            continue;
        }
        let (name, value) = match piece.iter().position(|&b| b == b'=') {
            Some(equals) => (&piece[..equals], &piece[equals + 1..]),
            None => (piece, &[][..]),
        };
        pairs.push((
            decode_component(name, true)?,
            decode_component(value, true)?,
        ));
    }
    Some(pairs)
}

fn hex_value(byte: u8) -> Option<u8> {
    match byte {
        b'0'..=b'9' => Some(byte - b'0'),
        b'a'..=b'f' => Some(byte - b'a' + 10),
        b'A'..=b'F' => Some(byte - b'A' + 10),
        _ => None,
    }
}

/// 퍼센트 디코드한 뒤 UTF-8로 읽는다. `%` 뒤가 16진수 두 자리가 아니거나 UTF-8이 아니면 `None`.
fn decode_component(raw: &[u8], plus_is_space: bool) -> Option<String> {
    let mut out = Vec::with_capacity(raw.len());
    let mut bytes = raw.iter().copied();
    while let Some(byte) = bytes.next() {
        match byte {
            b'%' => {
                let high = hex_value(bytes.next()?)?;
                let low = hex_value(bytes.next()?)?;
                out.push(high * 16 + low);
            }
            b'+' if plus_is_space => out.push(b' '),
            other => out.push(other),
        }
    }
    String::from_utf8(out).ok()
}

/// 퍼센트 인코딩(`%ED%95%9C` 꼴)을 푼다. 표기가 잘못되었거나 결과가 UTF-8이 아니면 `None`.
///
/// `+`는 공백으로 바꾸지 않는다. 머리말에 실려 온 파일 이름 등을 풀 때 쓴다.
///
/// ```
/// assert_eq!(pg_httpd::percent_decode("Cu%20pad%20%EC%82%AC%EC%A7%84.tif").as_deref(), Some("Cu pad 사진.tif"));
/// assert_eq!(pg_httpd::percent_decode("100%"), None);
/// ```
pub fn percent_decode(text: &str) -> Option<String> {
    decode_component(text.as_bytes(), false)
}

/// 퍼센트 인코딩한다. 영문자, 숫자, `-` `.` `_` `~`만 그대로 두고 나머지는 UTF-8 바이트마다 `%XX`로 바꾼다.
///
/// JavaScript의 `encodeURIComponent`보다 조금 더 많이 바꾸지만 [`percent_decode`]나
/// `decodeURIComponent`로 똑같이 풀린다.
///
/// ```
/// assert_eq!(pg_httpd::percent_encode("Cu pad 사진.tif"), "Cu%20pad%20%EC%82%AC%EC%A7%84.tif");
/// ```
pub fn percent_encode(text: &str) -> String {
    const HEX: &[u8; 16] = b"0123456789ABCDEF";
    let mut out = String::with_capacity(text.len());
    for byte in text.bytes() {
        if byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'.' | b'_' | b'~') {
            out.push(char::from(byte));
        } else {
            out.push('%');
            out.push(char::from(HEX[usize::from(byte >> 4)]));
            out.push(char::from(HEX[usize::from(byte & 0x0f)]));
        }
    }
    out
}

/// 받아야 할 본문 길이를 정한다. 본문을 읽기 전에 부른다.
///
/// - `Transfer-Encoding`이 있으면 501(길이를 `Content-Length`로만 받는다).
/// - `Content-Length`가 숫자가 아니면 400.
/// - POST·PUT인데 `Content-Length`가 없으면 411.
/// - 길이가 한도를 넘으면 413(본문은 읽지 않는다).
pub(crate) fn body_length(head: &Head, max_body_bytes: usize) -> Result<usize, Reject> {
    if head.header("Transfer-Encoding").is_some() {
        return Err(Reject::new(
            501,
            "Transfer-Encoding으로 나눠 보낸 본문은 받지 않습니다. Content-Length로 크기를 알려 주세요.",
        ));
    }
    let declared = match head.header("Content-Length") {
        Some(text) => Some(parse_content_length(text).ok_or_else(|| {
            bad_request("Content-Length 머리말이 숫자가 아닙니다.")
                .with_detail(format!("Content-Length: {text}"))
        })?),
        None => None,
    };
    let length = match declared {
        Some(length) => length,
        None if head.method == "POST" || head.method == "PUT" => {
            return Err(Reject::new(
                411,
                "본문 크기(Content-Length)가 없어 요청을 받을 수 없습니다.",
            ));
        }
        None => 0,
    };
    match usize::try_from(length) {
        Ok(length) if length <= max_body_bytes => Ok(length),
        _ => Err(Reject::new(
            413,
            format!(
                "보낸 내용이 너무 큽니다. 한 번에 {}까지만 받을 수 있습니다.",
                human_size(max_body_bytes)
            ),
        )
        .with_detail(format!("Content-Length: {length}"))),
    }
}

/// 10진수 숫자만으로 된 길이를 읽는다. 너무 커서 넘치면 가장 큰 값으로 친다(어차피 413이 된다).
fn parse_content_length(text: &str) -> Option<u64> {
    if text.is_empty() || !text.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let mut value: u64 = 0;
    for digit in text.bytes() {
        value = value
            .saturating_mul(10)
            .saturating_add(u64::from(digit - b'0'));
    }
    Some(value)
}

/// 서버가 받는 요청 방식인지 본다. 아니면 405.
pub(crate) fn known_method(head: &Head) -> Result<Method, Reject> {
    Method::from_token(&head.method).ok_or_else(|| {
        Reject::new(
            405,
            "지원하지 않는 요청 방식입니다. GET, HEAD, POST만 받습니다.",
        )
        .with_allow("GET, HEAD, POST")
    })
}

/// 바이트 수를 사람이 읽기 쉬운 크기로 적는다. 예: `256 MiB`, `1.5 MiB`, `16 KiB`, `300바이트`.
pub(crate) fn human_size(bytes: usize) -> String {
    const KIB: u128 = 1024;
    const MIB: u128 = 1024 * 1024;
    const GIB: u128 = 1024 * 1024 * 1024;
    let bytes = bytes as u128;
    let (unit, name) = if bytes >= GIB {
        (GIB, "GiB")
    } else if bytes >= MIB {
        (MIB, "MiB")
    } else if bytes >= KIB {
        (KIB, "KiB")
    } else {
        return format!("{bytes}바이트");
    };
    // 소수 첫째 자리까지 내림한다.
    let tenths = bytes * 10 / unit;
    if tenths.is_multiple_of(10) {
        format!("{} {name}", tenths / 10)
    } else {
        format!("{}.{} {name}", tenths / 10, tenths % 10)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn head(text: &str) -> Result<Head, Reject> {
        parse_head(text.as_bytes(), 100)
    }

    fn status_of(text: &str) -> u16 {
        head(text).expect_err("거절되어야 한다").status
    }

    #[test]
    fn head_end_is_found_for_crlf_and_lf() {
        assert_eq!(find_head_end(b"GET / HTTP/1.1\r\n\r\n", 0), Some(18));
        assert_eq!(find_head_end(b"GET / HTTP/1.1\r\n\r\nBODY", 0), Some(18));
        assert_eq!(find_head_end(b"GET / HTTP/1.1\n\n", 0), Some(16));
        assert_eq!(
            find_head_end(b"GET / HTTP/1.1\r\nA: b\r\n\r\n", 0),
            Some(24)
        );
        assert_eq!(find_head_end(b"GET / HTTP/1.1\nA: b\r\n\n", 0), Some(22));
        assert_eq!(find_head_end(b"GET / HTTP/1.1\r\n", 0), None);
        assert_eq!(find_head_end(b"GET / HTTP/1.1\r\n\r", 0), None);
        assert_eq!(find_head_end(b"", 0), None);
        assert_eq!(find_head_end(b"\n", 5), None);
    }

    #[test]
    fn head_end_is_found_when_split_at_any_point() {
        let full = b"GET /x HTTP/1.1\r\nHost: a\r\n\r\nrest";
        let end = 28;
        for cut in 0..end {
            // cut 바이트까지 받아 살펴봤지만 끝을 못 찾았고, 그 뒤 나머지가 도착한 상황.
            assert_eq!(find_head_end(&full[..cut], 0), None, "cut={cut}");
            assert_eq!(find_head_end(full, cut), Some(end), "cut={cut}");
        }
        // 한 바이트씩 도착해도 같은 자리를 찾는다.
        let mut scanned = 0;
        let mut found = None;
        for received in 1..=full.len() {
            found = find_head_end(&full[..received], scanned);
            if found.is_some() {
                break;
            }
            scanned = received;
        }
        assert_eq!(found, Some(end));
    }

    #[test]
    fn simple_get_is_parsed() {
        let parsed =
            head("GET /index.html HTTP/1.1\r\nHost: 127.0.0.1:8080\r\nAccept: */*\r\n\r\n")
                .expect("정상 요청");
        assert_eq!(parsed.method, "GET");
        assert!(parsed.http11);
        assert_eq!(parsed.path, "/index.html");
        assert!(parsed.query.is_empty());
        assert_eq!(parsed.header("host"), Some("127.0.0.1:8080"));
        assert_eq!(parsed.header("ACCEPT"), Some("*/*"));
        assert_eq!(parsed.header("Missing"), None);
    }

    #[test]
    fn http_1_0_and_bare_lf_are_accepted() {
        let parsed = head("GET / HTTP/1.0\nHost: localhost:1\n\n").expect("정상 요청");
        assert!(!parsed.http11);
        assert_eq!(parsed.header("Host"), Some("localhost:1"));
    }

    #[test]
    fn header_values_are_trimmed_and_names_keep_their_case() {
        let parsed =
            head("GET / HTTP/1.1\r\nX-One:   spaced value \t\r\nx-two:\r\nX-Three:v\r\n\r\n")
                .expect("정상 요청");
        assert_eq!(parsed.header("X-One"), Some("spaced value"));
        assert_eq!(parsed.header("X-Two"), Some(""));
        assert_eq!(parsed.header("X-Three"), Some("v"));
        assert_eq!(parsed.headers[1].0, "x-two");
    }

    #[test]
    fn repeated_headers_are_all_visible() {
        let parsed = head("GET / HTTP/1.1\r\nOrigin: a\r\norigin: b\r\n\r\n").expect("정상 요청");
        assert_eq!(parsed.header("Origin"), Some("a"));
        assert_eq!(parsed.header_all("ORIGIN").collect::<Vec<_>>(), ["a", "b"]);
    }

    #[test]
    fn malformed_request_lines_are_rejected() {
        for text in [
            "\r\n\r\n",
            "GET\r\n\r\n",
            "GET /\r\n\r\n",
            "GET / HTTP/1.1 extra\r\n\r\n",
            "GET  / HTTP/1.1\r\n\r\n",
            " GET / HTTP/1.1\r\n\r\n",
            "GET / http/1.1\r\n\r\n",
            "GET / HTTP/1\r\n\r\n",
            "GET / HTTP/11.1\r\n\r\n",
            "GET / FTP/1.1\r\n\r\n",
            "G\tET / HTTP/1.1\r\n\r\n",
            "GET /a\tb HTTP/1.1\r\n\r\n",
            "GE(T / HTTP/1.1\r\n\r\n",
            "GET /\0 HTTP/1.1\r\n\r\n",
            "GET / HTTP/1.1\rHost: a\r\n\r\n",
            "쓰레기\r\n\r\n",
            "",
        ] {
            assert_eq!(status_of(text), 400, "{text:?}");
        }
    }

    #[test]
    fn other_http_versions_get_505() {
        for text in [
            "GET / HTTP/2.0\r\n\r\n",
            "GET / HTTP/0.9\r\n\r\n",
            "GET / HTTP/1.2\r\n\r\n",
            "GET / HTTP/3.0\r\n\r\n",
        ] {
            assert_eq!(status_of(text), 505, "{text:?}");
        }
    }

    #[test]
    fn targets_must_be_plain_paths() {
        for text in [
            "GET * HTTP/1.1\r\n\r\n",
            "GET http://127.0.0.1/ HTTP/1.1\r\n\r\n",
            "GET index.html HTTP/1.1\r\n\r\n",
            "GET ?a=1 HTTP/1.1\r\n\r\n",
        ] {
            assert_eq!(status_of(text), 400, "{text:?}");
        }
    }

    #[test]
    fn malformed_headers_are_rejected() {
        for text in [
            "GET / HTTP/1.1\r\nNoColon\r\n\r\n",
            "GET / HTTP/1.1\r\n: empty-name\r\n\r\n",
            "GET / HTTP/1.1\r\nBad Name: v\r\n\r\n",
            "GET / HTTP/1.1\r\nName : v\r\n\r\n",
            "GET / HTTP/1.1\r\nA: b\r\n folded\r\n\r\n",
            "GET / HTTP/1.1\r\nA: b\r\n\tfolded\r\n\r\n",
            "GET / HTTP/1.1\r\nA: b\0c\r\n\r\n",
            "GET / HTTP/1.1\r\nA: b\rc\r\n\r\n",
            "GET / HTTP/1.1\r\nA: b\x7fc\r\n\r\n",
            "GET / HTTP/1.1\r\n한글: v\r\n\r\n",
        ] {
            assert_eq!(status_of(text), 400, "{text:?}");
        }
    }

    #[test]
    fn non_utf8_header_value_is_kept_lossily() {
        let mut bytes = b"GET / HTTP/1.1\r\nX-Latin: caf".to_vec();
        bytes.push(0xe9);
        bytes.extend_from_slice(b"\r\n\r\n");
        let parsed = parse_head(&bytes, 100).expect("정상 요청");
        assert_eq!(parsed.header("X-Latin"), Some("caf\u{fffd}"));
    }

    #[test]
    fn duplicate_host_or_content_length_is_rejected() {
        assert_eq!(
            status_of("GET / HTTP/1.1\r\nHost: a\r\nhost: a\r\n\r\n"),
            400
        );
        assert_eq!(
            status_of("POST / HTTP/1.1\r\nContent-Length: 1\r\nCONTENT-LENGTH: 1\r\n\r\n"),
            400
        );
    }

    #[test]
    fn header_count_limit_is_exact() {
        let build = |count: usize| {
            let mut text = String::from("GET / HTTP/1.1\r\n");
            for index in 0..count {
                text.push_str(&format!("X-{index}: v\r\n"));
            }
            text.push_str("\r\n");
            text
        };
        assert!(parse_head(build(5).as_bytes(), 5).is_ok());
        assert_eq!(
            parse_head(build(6).as_bytes(), 5).expect_err("거절").status,
            431
        );
        assert!(parse_head(build(100).as_bytes(), 100).is_ok());
        assert_eq!(
            parse_head(build(101).as_bytes(), 100)
                .expect_err("거절")
                .status,
            431
        );
    }

    #[test]
    fn query_is_split_and_decoded() {
        let parsed = head(
            "GET /search?a=1&b=two+words&c=%ED%95%9C%EA%B8%80&flag&empty=&a=again&&x=1%3D2%26 HTTP/1.1\r\n\r\n",
        )
        .expect("정상 요청");
        assert_eq!(parsed.path, "/search");
        let expected: Vec<(String, String)> = [
            ("a", "1"),
            ("b", "two words"),
            ("c", "한글"),
            ("flag", ""),
            ("empty", ""),
            ("a", "again"),
            ("x", "1=2&"),
        ]
        .iter()
        .map(|(k, v)| (k.to_string(), v.to_string()))
        .collect();
        assert_eq!(parsed.query, expected);
    }

    #[test]
    fn korean_path_and_query_are_decoded() {
        // "/시료/Cu 패드.tif?이름=구리 패드&조건=A+B"
        let parsed = head(
            "GET /%EC%8B%9C%EB%A3%8C/Cu%20%ED%8C%A8%EB%93%9C.tif?%EC%9D%B4%EB%A6%84=%EA%B5%AC%EB%A6%AC+%ED%8C%A8%EB%93%9C&%EC%A1%B0%EA%B1%B4=A%2BB HTTP/1.1\r\n\r\n",
        )
        .expect("정상 요청");
        assert_eq!(parsed.path, "/시료/Cu 패드.tif");
        assert_eq!(
            parsed.query,
            vec![
                ("이름".to_string(), "구리 패드".to_string()),
                ("조건".to_string(), "A+B".to_string()),
            ]
        );
    }

    #[test]
    fn raw_utf8_in_target_is_accepted() {
        let parsed = head("GET /한글?키=값 HTTP/1.1\r\n\r\n").expect("정상 요청");
        assert_eq!(parsed.path, "/한글");
        assert_eq!(parsed.query, vec![("키".to_string(), "값".to_string())]);
    }

    #[test]
    fn plus_stays_plus_in_the_path() {
        let parsed = head("GET /a+b?c=d+e HTTP/1.1\r\n\r\n").expect("정상 요청");
        assert_eq!(parsed.path, "/a+b");
        assert_eq!(parsed.query, vec![("c".to_string(), "d e".to_string())]);
    }

    #[test]
    fn bad_percent_encoding_is_rejected() {
        for target in [
            "/%",
            "/%4",
            "/%zz",
            "/%4g",
            "/100%",
            "/ok?a=%",
            "/ok?a=%2",
            "/ok?%zz=1",
            // UTF-8이 아닌 바이트
            "/%ff",
            "/%ED%95",
            "/ok?a=%ff",
            // 디코드하면 제어 문자가 되는 경로
            "/a%00b",
            "/a%0d%0ab",
            "/a%7fb",
            // 디코드하면 . 또는 .. 조각이 되는 경로
            "/a/../b",
            "/a/./b",
            "/..",
            "/%2e%2e/secret",
            "/a/%2E",
            // Windows의 폴더 구분자(\)로 나눈 조각도 마찬가지다
            "/a/..\\b",
            "/a/..%5Cb",
            "/a\\..\\..\\b",
            "/a%5c%2e%2e%5cb",
            "/a\\.",
        ] {
            let text = format!("GET {target} HTTP/1.1\r\n\r\n");
            assert_eq!(status_of(&text), 400, "{target}");
        }
    }

    #[test]
    fn dots_inside_names_are_fine() {
        let parsed = head("GET /a..b/.hidden/c.tar.gz/... HTTP/1.1\r\n\r\n").expect("정상 요청");
        assert_eq!(parsed.path, "/a..b/.hidden/c.tar.gz/...");
        // 역슬래시 자체는 막지 않는다. 조각이 . 이나 .. 일 때만 막는다.
        let parsed = head("GET /a\\b..c%5C.d HTTP/1.1\r\n\r\n").expect("정상 요청");
        assert_eq!(parsed.path, "/a\\b..c\\.d");
    }

    #[test]
    fn query_values_may_hold_control_characters() {
        let parsed = head("GET /note?text=line1%0Aline2 HTTP/1.1\r\n\r\n").expect("정상 요청");
        assert_eq!(parsed.query[0].1, "line1\nline2");
    }

    #[test]
    fn percent_helpers_round_trip() {
        for text in [
            "",
            "abc-._~XYZ019",
            "Cu pad 사진 (1).tif",
            "a+b=c&d/e?f#g%h",
            "줄\n바꿈\t탭",
            "😀",
        ] {
            let encoded = percent_encode(text);
            assert!(
                encoded
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b"-._~%".contains(&b)),
                "{encoded}"
            );
            assert_eq!(percent_decode(&encoded).as_deref(), Some(text));
        }
        assert_eq!(percent_decode("a+b").as_deref(), Some("a+b"));
        assert_eq!(percent_decode("%41%42c").as_deref(), Some("ABc"));
        assert_eq!(percent_decode("%4a%4A").as_deref(), Some("JJ"));
        assert_eq!(percent_decode("%"), None);
        assert_eq!(percent_decode("%1"), None);
        assert_eq!(percent_decode("%GG"), None);
        assert_eq!(percent_decode("%ff"), None);
    }

    fn head_with(method: &str, headers: &[(&str, &str)]) -> Head {
        Head {
            method: method.to_string(),
            http11: true,
            path: "/".to_string(),
            query: Vec::new(),
            headers: headers
                .iter()
                .map(|(k, v)| (k.to_string(), v.to_string()))
                .collect(),
        }
    }

    #[test]
    fn body_length_follows_content_length() {
        let limit = 1000;
        assert_eq!(body_length(&head_with("GET", &[]), limit), Ok(0));
        assert_eq!(body_length(&head_with("HEAD", &[]), limit), Ok(0));
        assert_eq!(
            body_length(&head_with("POST", &[("Content-Length", "0")]), limit),
            Ok(0)
        );
        assert_eq!(
            body_length(&head_with("POST", &[("content-length", "1000")]), limit),
            Ok(1000)
        );
        assert_eq!(
            body_length(&head_with("GET", &[("Content-Length", "7")]), limit),
            Ok(7)
        );
        assert_eq!(
            body_length(&head_with("POST", &[("Content-Length", "007")]), limit),
            Ok(7)
        );
    }

    #[test]
    fn body_length_rejections_have_the_right_status() {
        let limit = 1000;
        let status = |head: Head| body_length(&head, limit).expect_err("거절").status;
        // 길이 없음
        assert_eq!(status(head_with("POST", &[])), 411);
        assert_eq!(status(head_with("PUT", &[])), 411);
        // 한도 초과
        assert_eq!(
            status(head_with("POST", &[("Content-Length", "1001")])),
            413
        );
        assert_eq!(status(head_with("GET", &[("Content-Length", "1001")])), 413);
        assert_eq!(
            status(head_with(
                "POST",
                &[("Content-Length", "99999999999999999999999999999999")]
            )),
            413
        );
        // 숫자가 아님
        for text in ["", "abc", "-1", "+1", "1 2", "1,1", "0x10", "1.0", "１２"] {
            assert_eq!(
                status(head_with("POST", &[("Content-Length", text)])),
                400,
                "{text:?}"
            );
        }
        // Transfer-Encoding은 다른 조건보다 먼저 본다.
        assert_eq!(
            status(head_with("POST", &[("Transfer-Encoding", "chunked")])),
            501
        );
        assert_eq!(
            status(head_with(
                "POST",
                &[("transfer-encoding", "identity"), ("Content-Length", "1")]
            )),
            501
        );
        assert_eq!(
            status(head_with("GET", &[("Transfer-Encoding", "chunked")])),
            501
        );
    }

    #[test]
    fn too_large_message_names_the_limit() {
        let reject = body_length(
            &head_with("POST", &[("Content-Length", "300000000")]),
            256 * 1024 * 1024,
        )
        .expect_err("거절");
        assert!(reject.message.contains("256 MiB"), "{}", reject.message);
    }

    #[test]
    fn only_get_head_post_are_known() {
        assert_eq!(known_method(&head_with("GET", &[])), Ok(Method::Get));
        assert_eq!(known_method(&head_with("HEAD", &[])), Ok(Method::Head));
        assert_eq!(known_method(&head_with("POST", &[])), Ok(Method::Post));
        for method in [
            "PUT", "DELETE", "PATCH", "OPTIONS", "TRACE", "CONNECT", "get", "Post",
        ] {
            let reject = known_method(&head_with(method, &[])).expect_err("거절");
            assert_eq!(reject.status, 405, "{method}");
            assert_eq!(reject.allow, Some("GET, HEAD, POST"));
        }
    }

    #[test]
    fn human_size_reads_naturally() {
        assert_eq!(human_size(0), "0바이트");
        assert_eq!(human_size(300), "300바이트");
        assert_eq!(human_size(1024), "1 KiB");
        assert_eq!(human_size(16 * 1024), "16 KiB");
        assert_eq!(human_size(1536), "1.5 KiB");
        assert_eq!(human_size(1024 * 1024), "1 MiB");
        assert_eq!(human_size(256 * 1024 * 1024), "256 MiB");
        assert_eq!(human_size(1024 * 1024 * 3 / 2), "1.5 MiB");
        assert_eq!(human_size(2 * 1024 * 1024 * 1024), "2 GiB");
        // 넘침 없이 끝까지 간다.
        assert!(human_size(usize::MAX).ends_with("GiB"));
    }

    #[test]
    fn request_builder_parses_target_like_the_server() {
        let request = Request::new(Method::Post, "/api/%ED%8C%8C%EC%9D%BC?x=1+2")
            .expect("정상 주소")
            .with_header("X-Session-Token", "abc")
            .with_header("content-type", "application/octet-stream")
            .with_body(vec![1, 2, 3]);
        assert_eq!(request.method, Method::Post);
        assert_eq!(request.path, "/api/파일");
        assert_eq!(request.query_get("x"), Some("1 2"));
        assert_eq!(request.query_get("X"), None);
        assert_eq!(request.header("x-session-token"), Some("abc"));
        assert_eq!(
            request.header("Content-Type"),
            Some("application/octet-stream")
        );
        assert_eq!(request.headers().len(), 2);
        assert_eq!(request.body, vec![1, 2, 3]);
        assert!(Request::new(Method::Get, "no-slash").is_err());
        assert!(Request::new(Method::Get, "/%zz").is_err());
        assert!(Request::new(Method::Get, "/a b").is_err());
    }

    #[test]
    fn request_debug_shows_body_length_only() {
        let request = Request::new(Method::Post, "/x")
            .expect("정상 주소")
            .with_body(vec![7; 100_000]);
        let text = format!("{request:?}");
        assert!(text.contains("body_len: 100000"), "{text}");
        assert!(text.len() < 300, "{text}");
    }

    #[test]
    fn method_text_round_trips() {
        for method in [Method::Get, Method::Head, Method::Post] {
            assert_eq!(Method::from_token(method.as_str()), Some(method));
            assert_eq!(method.to_string(), method.as_str());
        }
    }

    #[test]
    fn parsers_never_panic_on_arbitrary_bytes() {
        // 결정적인 의사난수(xorshift)로 만든 바이트열과, 정상 요청을 조금씩 망가뜨린 것을 넣어 본다.
        let mut state: u64 = 0x9e37_79b9_7f4a_7c15;
        let mut next = move || {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            state
        };
        let seed = b"POST /a%20b/c?d=e&f=%ED%95%9C HTTP/1.1\r\nHost: 127.0.0.1:1\r\nContent-Length: 12\r\nOrigin: http://127.0.0.1:1\r\n\r\n";
        for round in 0..20_000 {
            let mut bytes = if round % 2 == 0 {
                seed.to_vec()
            } else {
                (0..(next() % 200)).map(|_| (next() >> 32) as u8).collect()
            };
            for _ in 0..(next() % 4) {
                if bytes.is_empty() {
                    break;
                }
                let at = (next() as usize) % bytes.len();
                match next() % 3 {
                    0 => bytes[at] = (next() >> 24) as u8,
                    1 => {
                        bytes.remove(at);
                    }
                    _ => bytes.insert(at, (next() >> 24) as u8),
                }
            }
            let _ = find_head_end(&bytes, (next() as usize) % (bytes.len() + 3));
            if let Ok(parsed) = parse_head(&bytes, 100) {
                assert!(parsed.path.starts_with('/'));
                let _ = body_length(&parsed, 1 << 20);
                let _ = known_method(&parsed);
            }
            let _ = parse_target(&bytes);
            let _ = decode_component(&bytes, round % 3 == 0);
        }
    }
}
