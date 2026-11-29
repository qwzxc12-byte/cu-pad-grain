//! 화면 파일 내주기: 실행 파일에 넣은 표(build.rs가 만든다) 또는 개발용 `--ui-dir` 폴더.
//!
//! 요청 경로를 디스크 파일 이름으로 그대로 쓰지 않는다. 경로 조각마다 영문·숫자·`.`·`_`·`-`만 받고, 점으로
//! 시작하는 조각과 모르는 확장자는 거절한다(Windows 장치 이름·드라이브 표기가 끼어들 수 없다).

use std::borrow::Cow;
use std::path::PathBuf;

pub use crate::mime::{mime_for, safe_segment};

include!(concat!(env!("OUT_DIR"), "/ui_files.rs"));

/// 화면 파일 하나의 최대 크기(디스크에서 읽을 때).
pub const MAX_UI_FILE_BYTES: u64 = 32 * 1024 * 1024;

/// 화면 파일을 어디서 읽을지.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum UiSource {
    /// 실행 파일에 넣은 표.
    Embedded,
    /// 개발용: 디스크 폴더에서 바로 읽는다(다시 빌드하지 않고 화면을 고칠 수 있게).
    Dir(PathBuf),
}

/// 요청 경로(`/css/base.css`)를 표의 경로(`css/base.css`)로 바꾼다. 쓸 수 없는 경로면 `None`.
pub fn normalize(path: &str) -> Option<String> {
    let p = path.strip_prefix('/')?;
    let p = if p.is_empty() { "index.html" } else { p };
    let segs: Vec<&str> = p.split('/').collect();
    if segs.iter().all(|s| safe_segment(s)) && mime_for(p).is_some() {
        Some(segs.join("/"))
    } else {
        None
    }
}

impl UiSource {
    /// 화면 파일을 찾는다. 돌려주는 값: (바이트, MIME).
    pub fn get(&self, rel: &str) -> Option<(Cow<'static, [u8]>, &'static str)> {
        let mime = mime_for(rel)?;
        match self {
            UiSource::Embedded => UI_FILES
                .iter()
                .find(|(p, _, _)| *p == rel)
                .map(|(_, b, m)| (Cow::Borrowed(*b), *m)),
            UiSource::Dir(dir) => {
                let mut path = dir.clone();
                for seg in rel.split('/') {
                    if !safe_segment(seg) {
                        return None;
                    }
                    path.push(seg);
                }
                let meta = std::fs::metadata(&path).ok()?;
                if !meta.is_file() || meta.len() > MAX_UI_FILE_BYTES {
                    return None;
                }
                std::fs::read(&path).ok().map(|b| (Cow::Owned(b), mime))
            }
        }
    }

    /// 화면 파일 경로 목록(넣은 표만. 폴더에서 읽을 때는 비어 있다).
    pub fn embedded_paths() -> Vec<&'static str> {
        UI_FILES.iter().map(|(p, _, _)| *p).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn paths_are_checked() {
        assert_eq!(normalize("/").as_deref(), Some("index.html"));
        assert_eq!(normalize("/css/base.css").as_deref(), Some("css/base.css"));
        assert_eq!(
            normalize("/js/screens/a-b_c.js").as_deref(),
            Some("js/screens/a-b_c.js")
        );
        for bad in [
            "css/base.css",
            "/../x.js",
            "/.hidden.js",
            "/a//b.js",
            "/C:x.js",
            "/한글.js",
            "/x.exe",
            "/NUL",
        ] {
            assert_eq!(normalize(bad), None, "{bad}");
        }
    }

    #[test]
    fn embedded_table_is_sorted() {
        let paths = UiSource::embedded_paths();
        let mut sorted = paths.clone();
        sorted.sort();
        assert_eq!(paths, sorted);
    }
}
