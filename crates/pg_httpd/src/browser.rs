//! 기본 브라우저로 이 PC의 주소 열기.

/// 열 수 있는 주소의 머리 부분. 이 둘로 시작하지 않으면 열지 않는다.
const LOCAL_PREFIXES: [&str; 2] = ["http://127.0.0.1:", "http://localhost:"];

/// 주소 최대 길이. 이보다 긴 주소를 열 일은 없다.
const MAX_URL_LEN: usize = 2048;

/// 포트 뒤(경로·질의)에 쓸 수 있는 문장 부호. 영문자와 숫자는 따로 허용한다.
const SAFE_PUNCTUATION: &str = "-._~/?&=%#+,:;";

/// 기본 브라우저로 주소를 연다. 이 PC의 주소(`http://127.0.0.1:포트/...`, `http://localhost:포트/...`)만 받는다.
///
/// 보통 [`Server::base_url`](crate::Server::base_url)이 돌려준 주소를 그대로 넘긴다.
/// 실패하면 사용자에게 보여 줄 한국어 설명을 돌려준다. 그때는 주소를 화면에 적어 주고
/// 브라우저 주소창에 직접 넣게 안내하면 된다.
///
/// # 임의 명령 실행에 쓰이지 않게 하는 장치
///
/// 운영체제에 "이것을 열어라"고 넘기는 함수이므로, 넘기는 글자를 좁게 제한한다.
/// - `http://127.0.0.1:` 또는 `http://localhost:`로 시작해야 한다.
/// - 바로 뒤는 포트 숫자(1~65535)이고, 그 뒤는 끝이거나 `/` `?` `#`이어야 한다
///   (`http://127.0.0.1:80@다른.사이트/`처럼 다른 곳을 가리키는 주소를 막는다).
/// - 나머지는 영문자, 숫자, `-._~/?&=%#+,:;`만 쓸 수 있다. 공백, 따옴표, 역슬래시 등은 받지 않는다.
///
/// Windows에서만 동작한다. 다른 운영체제에서는 오류를 돌려준다.
pub fn open_in_browser(url: &str) -> Result<(), String> {
    check_local_url(url)?;
    open_checked_url(url)
}

/// 주소가 [`open_in_browser`]에 넘겨도 되는 꼴인지 본다.
pub(crate) fn check_local_url(url: &str) -> Result<(), String> {
    let refuse = |why: &str| {
        Err(format!(
            "브라우저로 열 수 없는 주소입니다({why}). http://127.0.0.1:포트/ 또는 http://localhost:포트/ 로 시작하는 이 PC의 주소만 열 수 있습니다."
        ))
    };
    if url.len() > MAX_URL_LEN {
        return refuse("주소가 너무 깁니다");
    }
    let Some(rest) = LOCAL_PREFIXES
        .iter()
        .find_map(|prefix| url.strip_prefix(prefix))
    else {
        return refuse("이 PC의 주소가 아닙니다");
    };
    let digits = rest.bytes().take_while(u8::is_ascii_digit).count();
    let (port_text, tail) = rest.split_at(digits);
    let port_ok = (1..=5).contains(&digits)
        && port_text
            .parse::<u32>()
            .is_ok_and(|port| (1..=65535).contains(&port));
    if !port_ok {
        return refuse("포트 번호가 없거나 잘못되었습니다");
    }
    if !(tail.is_empty() || tail.starts_with(['/', '?', '#'])) {
        return refuse("포트 번호 뒤에 다른 글자가 있습니다");
    }
    if tail
        .chars()
        .any(|ch| !(ch.is_ascii_alphanumeric() || SAFE_PUNCTUATION.contains(ch)))
    {
        return refuse("쓸 수 없는 글자가 들어 있습니다");
    }
    Ok(())
}

#[cfg(windows)]
fn open_checked_url(url: &str) -> Result<(), String> {
    let first = match shell_execute_open(url) {
        Ok(()) => return Ok(()),
        Err(why) => why,
    };
    // 한 번 더: rundll32로 같은 일을 시킨다.
    let second = match rundll32_open(url) {
        Ok(()) => return Ok(()),
        Err(why) => why,
    };
    Err(format!(
        "브라우저를 열지 못했습니다. 브라우저 주소창에 {url} 을 직접 입력해 주세요. (원인: {first} / {second})"
    ))
}

#[cfg(not(windows))]
fn open_checked_url(url: &str) -> Result<(), String> {
    Err(format!(
        "이 운영체제에서는 브라우저를 자동으로 열 수 없습니다(Windows 전용). 브라우저 주소창에 {url} 을 직접 입력해 주세요."
    ))
}

/// Windows 셸에 주소를 "열기"로 넘긴다. 기본 브라우저가 뜬다.
///
/// cmd나 PowerShell을 거치지 않는다. 넘기는 문자열은 [`check_local_url`]을 통과한 것이어야 한다.
#[cfg(windows)]
// unsafe를 쓰는 이유: 표준 라이브러리에는 "기본 브라우저로 주소 열기"가 없어 Windows API인
// shell32.dll의 ShellExecuteW를 직접 불러야 한다. 외부 함수 선언과 그 호출은 unsafe로만 쓸 수 있다.
// 이 crate에서 unsafe는 이 함수 하나뿐이다.
#[allow(unsafe_code)]
fn shell_execute_open(target: &str) -> Result<(), String> {
    use std::ffi::c_void;
    use std::ptr;

    #[link(name = "shell32")]
    unsafe extern "system" {
        /// `HINSTANCE ShellExecuteW(HWND, LPCWSTR, LPCWSTR, LPCWSTR, LPCWSTR, INT)`
        fn ShellExecuteW(
            hwnd: *mut c_void,
            operation: *const u16,
            file: *const u16,
            parameters: *const u16,
            directory: *const u16,
            show_command: i32,
        ) -> *mut c_void;
    }
    /// 창을 보통 크기로 보인다.
    const SW_SHOWNORMAL: i32 = 1;

    // Windows API는 0으로 끝나는 UTF-16 문자열을 받는다. 중간에 0이 있으면 거기서 잘리므로 미리 거른다.
    if target.contains('\0') {
        return Err("주소에 NUL 문자가 들어 있습니다".to_string());
    }
    let operation: Vec<u16> = "open".encode_utf16().chain(std::iter::once(0)).collect();
    let file: Vec<u16> = target.encode_utf16().chain(std::iter::once(0)).collect();

    // SAFETY: `operation`과 `file`은 이 호출이 끝날 때까지 살아 있는, 0으로 끝나는 UTF-16 버퍼다.
    // 나머지 포인터 인수는 문서상 NULL이 허용된다(부모 창 없음, 인수 없음, 작업 폴더 기본값).
    // 함수 모양은 Windows SDK의 선언과 같다(포인터 5개와 INT, 반환은 포인터 크기의 HINSTANCE).
    // 이 함수는 넘긴 버퍼를 읽기만 하고 붙잡아 두지 않는다.
    let result = unsafe {
        ShellExecuteW(
            ptr::null_mut(),
            operation.as_ptr(),
            file.as_ptr(),
            ptr::null(),
            ptr::null(),
            SW_SHOWNORMAL,
        )
    };
    // 반환값은 진짜 핸들이 아니라 숫자다. 32보다 크면 성공, 32 이하면 오류 번호다.
    let code = result.addr();
    if code > 32 {
        Ok(())
    } else {
        Err(format!("ShellExecuteW 오류 {code}"))
    }
}

/// `rundll32.exe url.dll,FileProtocolHandler <주소>`로 연다. [`shell_execute_open`]이 실패했을 때만 쓴다.
#[cfg(windows)]
fn rundll32_open(url: &str) -> Result<(), String> {
    use std::process::{Command, Stdio};

    let Some(program) = rundll32_path() else {
        return Err("rundll32.exe를 찾을 수 없습니다".to_string());
    };
    Command::new(program)
        .arg("url.dll,FileProtocolHandler")
        .arg(url)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .map(|_child| ())
        .map_err(|error| format!("rundll32.exe 실행 실패: {error}"))
}

/// Windows 폴더 안의 `System32\rundll32.exe` 전체 경로. 파일이 없으면 `None`.
///
/// 이름만으로 부르면 실행 파일 옆이나 PATH에 놓인 같은 이름의 다른 파일이 대신 실행될 수 있어
/// 전체 경로를 쓴다.
#[cfg(windows)]
fn rundll32_path() -> Option<std::path::PathBuf> {
    use std::path::PathBuf;

    let windows_dir = std::env::var_os("SystemRoot")
        .or_else(|| std::env::var_os("windir"))
        .map(PathBuf::from)
        .filter(|dir| dir.is_absolute())
        .unwrap_or_else(|| PathBuf::from(r"C:\Windows"));
    let program = windows_dir.join("System32").join("rundll32.exe");
    program.is_file().then_some(program)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn local_urls_are_accepted() {
        for url in [
            "http://127.0.0.1:8080/",
            "http://127.0.0.1:8080",
            "http://localhost:8080/",
            "http://127.0.0.1:1/",
            "http://127.0.0.1:65535/",
            "http://127.0.0.1:49152/index.html",
            "http://127.0.0.1:49152/a/b-c_d.e~f/",
            "http://127.0.0.1:49152/?page=2&name=%ED%8C%A8%EB%93%9C",
            "http://127.0.0.1:49152?x=1",
            "http://127.0.0.1:49152#top",
            "http://localhost:3000/report;v=1,2:3+4",
        ] {
            assert_eq!(check_local_url(url), Ok(()), "{url}");
        }
    }

    #[test]
    fn everything_else_is_refused() {
        let too_long = format!("http://127.0.0.1:8080/{}", "a".repeat(MAX_URL_LEN));
        for url in [
            "",
            "http://",
            "127.0.0.1:8080",
            "//127.0.0.1:8080/",
            // 다른 곳
            "http://example.com/",
            "https://127.0.0.1:8080/",
            "http://127.0.0.2:8080/",
            "http://127.0.0.1.evil.example:8080/",
            "http://localhost.evil.example:8080/",
            "http://[::1]:8080/",
            "HTTP://127.0.0.1:8080/",
            "http://LOCALHOST:8080/",
            " http://127.0.0.1:8080/",
            // 포트가 없거나 이상함
            "http://127.0.0.1/",
            "http://127.0.0.1:/",
            "http://127.0.0.1:0/",
            "http://127.0.0.1:65536/",
            "http://127.0.0.1:123456/",
            "http://127.0.0.1:-1/",
            "http://127.0.0.1:80a/",
            // 포트 자리에 비밀번호를 넣어 다른 사이트로 보내는 꼴
            "http://127.0.0.1:80@evil.example/",
            "http://127.0.0.1:pass@evil.example/",
            "http://localhost:8080@evil.example/",
            "http://127.0.0.1:8080.evil.example/",
            // 다른 종류의 주소나 파일
            "file:///C:/Windows/System32/calc.exe",
            "C:\\Windows\\System32\\calc.exe",
            "calc.exe",
            "javascript:alert(1)",
            "ms-settings:",
            "\\\\server\\share\\x.exe",
            // 명령줄에서 뜻이 달라질 수 있는 글자
            "http://127.0.0.1:8080/ --flag",
            "http://127.0.0.1:8080/\"quoted\"",
            "http://127.0.0.1:8080/'single'",
            "http://127.0.0.1:8080/a\\b",
            "http://127.0.0.1:8080/a|b",
            "http://127.0.0.1:8080/a^b",
            "http://127.0.0.1:8080/a<b>",
            "http://127.0.0.1:8080/a`b",
            "http://127.0.0.1:8080/$(x)",
            "http://127.0.0.1:8080/a!b",
            "http://127.0.0.1:8080/a@b",
            "http://127.0.0.1:8080/a\nb",
            "http://127.0.0.1:8080/a\tb",
            "http://127.0.0.1:8080/a\0b",
            "http://127.0.0.1:8080/한글",
            too_long.as_str(),
        ] {
            assert!(check_local_url(url).is_err(), "{url:?}");
        }
    }

    #[test]
    fn open_in_browser_refuses_before_touching_the_system() {
        // 검사에서 걸리는 주소만 넣는다. 통과하는 주소를 넣으면 실제로 브라우저가 뜬다.
        for url in [
            "https://example.com/",
            "file:///C:/Windows/System32/calc.exe",
            "http://127.0.0.1:80@evil.example/",
            "calc.exe",
        ] {
            let error = open_in_browser(url).expect_err("거절되어야 한다");
            assert!(error.contains("이 PC의 주소만"), "{error}");
        }
    }

    #[cfg(windows)]
    #[test]
    fn rundll32_is_found_by_full_path() {
        // 실행하지는 않는다. 두 번째 방법이 쓸 프로그램이 이 PC에 있는지만 본다.
        let program = rundll32_path().expect("rundll32.exe가 있어야 한다");
        assert!(program.is_absolute(), "{program:?}");
        assert!(program.ends_with("System32\\rundll32.exe"), "{program:?}");
    }

    /// ShellExecuteW를 실제로 불러 본다(브라우저는 뜨지 않는다).
    ///
    /// 없는 파일을 "열기"로 넘기면 아무것도 실행되지 않고 오류 번호 2(파일 없음) 또는 3(경로 없음)이
    /// 돌아와야 한다. 선언한 함수 모양과 연결(link)이 맞는지 확인하는 용도다.
    /// 운영체제 셸을 건드리므로 평소에는 돌리지 않는다:
    /// `cargo test -p pg_httpd -- --ignored shell_execute`
    #[cfg(windows)]
    #[test]
    #[ignore = "Windows 셸을 실제로 부른다. 필요할 때만 --ignored로 돌린다."]
    fn shell_execute_reports_missing_file_without_opening_anything() {
        let missing = std::env::temp_dir()
            .join(format!("pg_httpd-없는-폴더-{}", crate::random_token()))
            .join("없는-파일.htm");
        assert!(!missing.exists());
        let error = shell_execute_open(&missing.to_string_lossy()).expect_err("실패해야 한다");
        assert!(
            error == "ShellExecuteW 오류 2" || error == "ShellExecuteW 오류 3",
            "{error}"
        );
    }
}
