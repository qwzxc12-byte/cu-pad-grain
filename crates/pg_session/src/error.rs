//! 세션 동작의 오류: 영문 코드, 한국어 문장, 알맞은 HTTP 상태 코드.

use std::fmt;

/// 세션 동작이 실패한 이유.
///
/// `code`는 화면이 분기에 쓰는 영문 이름이고, `message`는 그대로 보여 줄 한국어 문장이다(무엇이 문제이고
/// 무엇을 하면 되는지). `status`는 HTTP 층이 그대로 쓰는 상태 코드다.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SessionError {
    /// 영문 코드. 예: `"wrong_stage"`.
    pub code: &'static str,
    /// 한국어 문장.
    pub message: String,
    /// HTTP 상태 코드.
    pub status: u16,
}

impl SessionError {
    fn new(code: &'static str, status: u16, message: impl Into<String>) -> SessionError {
        SessionError {
            code,
            message: message.into(),
            status,
        }
    }

    /// 요청 꼴이나 값이 잘못됐다(400).
    pub fn bad_request(message: impl Into<String>) -> SessionError {
        SessionError::new("bad_request", 400, message)
    }

    /// 지금 단계에서는 할 수 없는 동작이다(409).
    pub fn wrong_stage(message: impl Into<String>) -> SessionError {
        SessionError::new("wrong_stage", 409, message)
    }

    /// 같은 폴더 경로·같은 내용의 파일을 이미 올렸다(409). 화면은 '건너뜀'으로 보인다.
    pub fn already_uploaded(message: impl Into<String>) -> SessionError {
        SessionError::new("already_uploaded", 409, message)
    }

    /// 다음 단계로 갈 조건이 채워지지 않았다(409).
    pub fn not_ready(message: impl Into<String>) -> SessionError {
        SessionError::new("not_ready", 409, message)
    }

    /// 확정 전이라 결과를 줄 수 없다(403).
    pub fn not_confirmed() -> SessionError {
        SessionError::new(
            "not_confirmed",
            403,
            "설정을 확정하기 전에는 결과 수치를 볼 수 없습니다. '3 설정 확정'에서 확정한 뒤 다시 열어 주세요.",
        )
    }

    /// 가림 단계라 줄 수 없는 자료다(403).
    pub fn blind(message: impl Into<String>) -> SessionError {
        SessionError::new("blind", 403, message)
    }

    /// 확인하려던 접합선 후보가 그사이 바뀌었다(409).
    pub fn candidate_changed() -> SessionError {
        SessionError::new(
            "candidate_changed",
            409,
            "접합선 후보가 바뀌어 다시 확인이 필요합니다.",
        )
    }

    /// 대상이 없다(404).
    pub fn not_found(message: impl Into<String>) -> SessionError {
        SessionError::new("not_found", 404, message)
    }

    /// 한도를 넘었다(413).
    pub fn too_large(message: impl Into<String>) -> SessionError {
        SessionError::new("too_large", 413, message)
    }

    /// 파일을 읽지 못했다(422).
    pub fn unreadable(message: impl Into<String>) -> SessionError {
        SessionError::new("unreadable_file", 422, message)
    }

    /// 자료 폴더에 읽고 쓰지 못했다(500).
    pub fn storage(message: impl Into<String>) -> SessionError {
        SessionError::new("storage", 500, message)
    }

    /// 프로그램 결함(500).
    pub fn internal(message: impl Into<String>) -> SessionError {
        SessionError::new("internal", 500, message)
    }

    /// 아직 연결되지 않은 기능(501).
    pub fn not_connected(message: impl Into<String>) -> SessionError {
        SessionError::new("not_connected", 501, message)
    }
}

impl fmt::Display for SessionError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.message)
    }
}

impl std::error::Error for SessionError {}

/// 세션 동작의 결과.
pub type SessionResult<T> = Result<T, SessionError>;
