//! 서버 설정.

use std::fmt;
use std::io;
use std::sync::Arc;
use std::time::Duration;

/// 기본 Content-Security-Policy.
///
/// 같은 서버에서 온 스크립트·스타일·글꼴·이미지와, 같은 서버로 보내는 fetch만 허용한다.
/// 인라인 `<script>`, 인라인 `<style>`, `style="..."` 속성은 막힌다. 화면은 스크립트와 스타일을
/// 별도 파일로 두어야 한다. `img-src`의 `blob:`·`data:`는 fetch로 받은 이미지를 보여 주기 위한 것이다.
pub const DEFAULT_CSP: &str = concat!(
    "default-src 'none'; ",
    "script-src 'self'; ",
    "style-src 'self'; ",
    "img-src 'self' blob: data:; ",
    "connect-src 'self'; ",
    "font-src 'self'; ",
    "frame-ancestors 'none'; ",
    "base-uri 'none'; ",
    "form-action 'none'",
);

/// 포트를 고르는 방법. 주소는 언제나 `127.0.0.1`이며 바꿀 수 없다.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub enum PortChoice {
    /// 운영체제가 비어 있는 포트를 고른다.
    #[default]
    Any,
    /// 적힌 순서대로 시도하고, 모두 쓸 수 없으면 운영체제가 고른 포트를 쓴다.
    Preferred(Vec<u16>),
}

/// 로그 한 줄의 종류.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum LogKind {
    /// 핸들러까지 간 요청과 그 응답 상태. 예: `GET /app.js → 200 (1 ms)`
    Access,
    /// 서버가 핸들러에 넘기지 않고 거절한 요청(Host·Origin·토큰 불일치, 형식 오류, 크기 초과 등).
    Rejected,
    /// 서버 쪽 문제(핸들러 panic, 연결 받기 실패 등).
    Error,
}

/// 로그 콜백. 여러 연결 스레드에서 동시에 불린다. 메시지는 한국어 한 줄이다.
pub type LogFn = Arc<dyn Fn(LogKind, &str) + Send + Sync>;

/// 서버 설정. 바꿀 항목만 적고 나머지는 `..ServerConfig::default()`로 채운다.
///
/// ```
/// use pg_httpd::{PortChoice, ServerConfig};
/// let config = ServerConfig {
///     port: PortChoice::Preferred(vec![47600, 47601]),
///     max_body_bytes: 512 * 1024 * 1024,
///     ..ServerConfig::default()
/// };
/// assert_eq!(config.max_connections, 64);
/// ```
#[derive(Clone)]
pub struct ServerConfig {
    /// 포트 고르기. 기본은 운영체제가 고른 임의 포트.
    pub port: PortChoice,
    /// 요청 본문 최대 크기(바이트). 넘으면 본문을 읽지 않고 413으로 답한다. 기본 256 MiB.
    pub max_body_bytes: usize,
    /// 요청 줄과 머리말을 합친 최대 크기(바이트). 기본 16 KiB.
    pub max_header_bytes: usize,
    /// 머리말 최대 개수. 기본 100.
    pub max_header_count: usize,
    /// 읽기 시간 제한. 요청 줄과 머리말은 이 시간 안에 **모두** 도착해야 하고,
    /// 본문은 이 시간 동안 한 바이트도 오지 않으면 끊는다. 본문 전체는 이 시간 + 길이 ÷ 64 KiB/s
    /// 안에 와야 한다(256 MiB면 30초 + 약 68분). 넘으면 408이다. 기본 30초.
    pub read_timeout: Duration,
    /// 쓰기 시간 제한. 상대가 이 시간 동안 응답을 조금도 받아 가지 않으면 끊는다. 기본 30초.
    pub write_timeout: Duration,
    /// 동시에 처리하는 연결 수의 상한. 꽉 차면 자리가 날 때까지 새 연결을 받지 않는다
    /// (기다리는 연결은 운영체제의 대기열에 머문다). 기본 64.
    pub max_connections: usize,
    /// 모든 응답에 붙이는 Content-Security-Policy 값. 기본은 [`DEFAULT_CSP`].
    pub csp: String,
    /// 로그 콜백. 없으면 아무것도 남기지 않는다.
    pub log: Option<LogFn>,
    /// 종료 요청 뒤, 처리 중인 요청이 응답을 다 보내기를 기다려 주는 최대 시간. 기본 3초.
    /// 처리 중인 요청이 없으면 기다리지 않는다. 이 시간이 지나면 남은 연결을 닫고 `serve`가 돌아온다.
    pub shutdown_grace: Duration,
}

impl Default for ServerConfig {
    fn default() -> Self {
        ServerConfig {
            port: PortChoice::Any,
            max_body_bytes: 256 * 1024 * 1024,
            max_header_bytes: 16 * 1024,
            max_header_count: 100,
            read_timeout: Duration::from_secs(30),
            write_timeout: Duration::from_secs(30),
            max_connections: 64,
            csp: DEFAULT_CSP.to_string(),
            log: None,
            shutdown_grace: Duration::from_secs(3),
        }
    }
}

impl fmt::Debug for ServerConfig {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ServerConfig")
            .field("port", &self.port)
            .field("max_body_bytes", &self.max_body_bytes)
            .field("max_header_bytes", &self.max_header_bytes)
            .field("max_header_count", &self.max_header_count)
            .field("read_timeout", &self.read_timeout)
            .field("write_timeout", &self.write_timeout)
            .field("max_connections", &self.max_connections)
            .field("csp", &self.csp)
            .field("log", &self.log.as_ref().map(|_| "콜백"))
            .field("shutdown_grace", &self.shutdown_grace)
            .finish()
    }
}

impl ServerConfig {
    /// 서버가 멈추거나 모든 요청을 거절하게 되는 값을 미리 걸러 낸다.
    pub(crate) fn validate(&self) -> io::Result<()> {
        let problem = if self.max_header_bytes < 64 {
            "머리말 최대 크기(max_header_bytes)는 64바이트 이상이어야 합니다."
        } else if self.max_header_count == 0 {
            "머리말 최대 개수(max_header_count)는 1 이상이어야 합니다."
        } else if self.max_connections == 0 {
            "동시 연결 상한(max_connections)은 1 이상이어야 합니다."
        } else if self.read_timeout.is_zero() {
            "읽기 시간 제한(read_timeout)은 0보다 커야 합니다."
        } else if self.write_timeout.is_zero() {
            "쓰기 시간 제한(write_timeout)은 0보다 커야 합니다."
        } else if self.csp.trim().is_empty() {
            "CSP 문자열(csp)이 비어 있습니다."
        } else if self.csp.bytes().any(|b| !(0x20..0x7f).contains(&b)) {
            "CSP 문자열(csp)에는 줄바꿈이나 ASCII가 아닌 글자를 쓸 수 없습니다."
        } else {
            return Ok(());
        };
        Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            format!("서버 설정이 잘못되었습니다: {problem}"),
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_csp_matches_the_agreed_text() {
        assert_eq!(
            DEFAULT_CSP,
            "default-src 'none'; script-src 'self'; style-src 'self'; img-src 'self' blob: data:; connect-src 'self'; font-src 'self'; frame-ancestors 'none'; base-uri 'none'; form-action 'none'"
        );
    }

    #[test]
    fn defaults_are_the_documented_values() {
        let config = ServerConfig::default();
        assert_eq!(config.port, PortChoice::Any);
        assert_eq!(config.max_body_bytes, 256 * 1024 * 1024);
        assert_eq!(config.max_header_bytes, 16 * 1024);
        assert_eq!(config.max_header_count, 100);
        assert_eq!(config.read_timeout, Duration::from_secs(30));
        assert_eq!(config.write_timeout, Duration::from_secs(30));
        assert_eq!(config.max_connections, 64);
        assert_eq!(config.csp, DEFAULT_CSP);
        assert!(config.log.is_none());
        assert!(config.validate().is_ok());
    }

    #[test]
    fn broken_values_are_refused() {
        /// 설정 하나를 망가뜨리는 함수.
        type Breakage = Box<dyn Fn(&mut ServerConfig)>;
        let cases: Vec<Breakage> = vec![
            Box::new(|c| c.max_header_bytes = 10),
            Box::new(|c| c.max_header_count = 0),
            Box::new(|c| c.max_connections = 0),
            Box::new(|c| c.read_timeout = Duration::ZERO),
            Box::new(|c| c.write_timeout = Duration::ZERO),
            Box::new(|c| c.csp = "  ".to_string()),
            Box::new(|c| c.csp = "default-src 'none'\r\nX-Injected: 1".to_string()),
            Box::new(|c| c.csp = "default-src 'none'; 한글".to_string()),
        ];
        for (index, breakage) in cases.iter().enumerate() {
            let mut config = ServerConfig::default();
            breakage(&mut config);
            let error = config.validate().expect_err("거절되어야 한다");
            assert_eq!(error.kind(), io::ErrorKind::InvalidInput, "{index}번");
        }
    }

    #[test]
    fn debug_output_does_not_need_the_callback_to_be_debug() {
        let config = ServerConfig {
            log: Some(Arc::new(|_, _| {})),
            ..ServerConfig::default()
        };
        let text = format!("{config:?}");
        assert!(text.contains("max_connections: 64"), "{text}");
    }
}
