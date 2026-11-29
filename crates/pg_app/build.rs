//! 화면 파일 표 만들기: `ui/` 아래 파일을 정렬된 순서로 훑어 `(경로, 바이트, MIME)` 표를 만든다.
//!
//! 화면 파일을 더하거나 고쳐도 Rust 코드를 고칠 필요가 없다. `ui/`가 비어 있거나 없어도 빌드된다.
//! 경로 조각이 영문·숫자·`.`·`_`·`-`가 아니거나 점으로 시작하는 파일, 모르는 확장자의 파일은 넣지 않는다.

use std::fmt::Write as _;
use std::fs;
use std::path::{Path, PathBuf};

include!("src/mime.rs");

fn walk(dir: &Path, rel: &str, out: &mut Vec<(String, PathBuf)>) {
    let Ok(read) = fs::read_dir(dir) else {
        return;
    };
    let mut entries: Vec<(String, PathBuf, bool)> = read
        .filter_map(Result::ok)
        .filter_map(|e| {
            let name = e.file_name().into_string().ok()?;
            let is_dir = e.file_type().ok()?.is_dir();
            Some((name, e.path(), is_dir))
        })
        .collect();
    entries.sort_by(|a, b| a.0.cmp(&b.0));
    for (name, path, is_dir) in entries {
        if !safe_segment(&name) {
            continue;
        }
        let child = if rel.is_empty() {
            name.clone()
        } else {
            format!("{rel}/{name}")
        };
        if is_dir {
            walk(&path, &child, out);
        } else if mime_for(&name).is_some() {
            out.push((child, path));
        }
    }
}

fn main() {
    let manifest = std::env::var("CARGO_MANIFEST_DIR").unwrap_or_else(|_| ".".to_string());
    let ui = Path::new(&manifest).join("ui");
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-changed=src/mime.rs");
    println!("cargo:rerun-if-changed={}", ui.display());
    let mut files = Vec::new();
    walk(&ui, "", &mut files);
    files.sort();
    let mut code = String::new();
    code.push_str(
        "/// 실행 파일에 넣은 화면 파일: (경로, 바이트, MIME). 경로 순서로 정렬돼 있다.\n",
    );
    code.push_str("pub static UI_FILES: &[(&str, &[u8], &str)] = &[\n");
    for (rel, path) in &files {
        println!("cargo:rerun-if-changed={}", path.display());
        let abs = fs::canonicalize(path).unwrap_or_else(|_| path.clone());
        let abs = abs.display().to_string();
        let abs = abs.strip_prefix(r"\\?\").unwrap_or(&abs).to_string();
        let mime = mime_for(rel).unwrap_or("application/octet-stream");
        let _ = writeln!(code, "    ({rel:?}, include_bytes!({abs:?}), {mime:?}),");
    }
    code.push_str("];\n");
    let out = PathBuf::from(std::env::var("OUT_DIR").unwrap_or_else(|_| ".".to_string()));
    if let Err(e) = fs::write(out.join("ui_files.rs"), code) {
        panic!("화면 파일 표를 쓰지 못했습니다: {e}");
    }
}
