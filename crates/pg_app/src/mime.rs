// 확장자 → MIME 형식. build.rs와 ui 모듈이 함께 쓴다(build.rs가 `include!`로 읽는다).

/// 파일 이름의 확장자로 MIME 형식을 정한다. 모르는 확장자면 `None`(그 파일은 내주지 않는다).
pub fn mime_for(name: &str) -> Option<&'static str> {
    let ext = name.rsplit('.').next()?.to_ascii_lowercase();
    Some(match ext.as_str() {
        "html" | "htm" => "text/html; charset=utf-8",
        "css" => "text/css; charset=utf-8",
        "js" | "mjs" => "text/javascript; charset=utf-8",
        "json" => "application/json; charset=utf-8",
        "svg" => "image/svg+xml",
        "png" => "image/png",
        "jpg" | "jpeg" => "image/jpeg",
        "gif" => "image/gif",
        "ico" => "image/x-icon",
        "webp" => "image/webp",
        "woff2" => "font/woff2",
        "woff" => "font/woff",
        // 화면 폴더의 설명 문서(README.md)는 실행 파일에 넣지 않는다.
        "txt" => "text/plain; charset=utf-8",
        _ => return None,
    })
}

/// 화면 파일 경로 조각으로 쓸 수 있는 이름인지: 영문·숫자·`.`·`_`·`-`만, 점으로 시작하지 않음, 128자 이하.
pub fn safe_segment(seg: &str) -> bool {
    !seg.is_empty()
        && seg.len() <= 128
        && !seg.starts_with('.')
        && seg
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-'))
}
