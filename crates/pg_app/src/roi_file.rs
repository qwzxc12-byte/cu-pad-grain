//! ROI 설정 파일(`roi-settings.txt`): 다시 빌드하지 않고 ROI 찾기만 조절한다.
//!
//! 값의 이름·범위·설명은 `pg_pad`의 `roi/settings.rs`에 있다. 파일이 없으면 기본값이다.

use std::io::{Read, Write};
use std::path::{Path, PathBuf};

use pg_pad::CuRoiParams;

/// 실행 파일 폴더에서 찾는 파일 이름.
pub const FILE_NAME: &str = "roi-settings.txt";
/// 읽는 최대 크기(바이트). 설정 파일은 몇 KB다.
const MAX_BYTES: u64 = 64 * 1024;

/// 기본 자리: 실행 파일과 같은 폴더의 [`FILE_NAME`].
pub fn default_path() -> Option<PathBuf> {
    let exe = std::env::current_exe().ok()?;
    Some(exe.parent()?.join(FILE_NAME))
}

/// 설정 파일을 읽는다. 파일이 없으면 기본값이다. 읽지 못하거나 틀린 줄이 있으면 사용자에게 보일 글이 오류다.
pub fn read(path: &Path) -> Result<CuRoiParams, String> {
    let file = match std::fs::File::open(path) {
        Ok(f) => f,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(CuRoiParams::default()),
        Err(e) => {
            return Err(format!(
                "ROI 설정 파일({})을 읽지 못했습니다: {e}",
                path.display()
            ));
        }
    };
    let mut bytes = Vec::new();
    file.take(MAX_BYTES + 1)
        .read_to_end(&mut bytes)
        .map_err(|e| format!("ROI 설정 파일({})을 읽지 못했습니다: {e}", path.display()))?;
    let text = std::str::from_utf8(&bytes).map_err(|_| {
        format!(
            "ROI 설정 파일({})의 글자를 읽을 수 없습니다. 메모장에서 인코딩을 UTF-8로 저장해 주세요.",
            path.display()
        )
    })?;
    CuRoiParams::from_text(text).map_err(|errors| {
        format!(
            "ROI 설정 파일({FILE_NAME})에 틀린 줄이 있어 이미지를 받지 않았습니다. 고친 뒤 다시 넣어 주세요. {}",
            errors.join(" ")
        )
    })
}

/// 설정 파일의 틀을 실행 파일 폴더에 만든다. 이미 있으면 건드리지 않는다.
pub fn write_template() -> Result<PathBuf, String> {
    let path = default_path().ok_or("실행 파일의 폴더를 알 수 없습니다.")?;
    write_template_to(&path)?;
    Ok(path)
}

/// 찾은 설정을 저장한다. 이미 있는 파일은 지우지 않고 `roi-settings-이전-N.txt`로 이름을 바꿔 둔다.
/// 돌려주는 값: 이름을 바꿔 둔 옛 파일(있었으면).
pub fn save(path: &Path, params: &CuRoiParams) -> Result<Option<PathBuf>, String> {
    let mut kept = None;
    if path.exists() {
        let stem = path
            .file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or("roi-settings");
        let to = (1..10_000)
            .map(|n| path.with_file_name(format!("{stem}-이전-{n}.txt")))
            .find(|p| !p.exists())
            .ok_or("옛 설정 파일이 너무 많아 이름을 정할 수 없습니다.")?;
        std::fs::rename(path, &to)
            .map_err(|e| format!("옛 설정 파일의 이름을 바꾸지 못했습니다: {e}"))?;
        kept = Some(to);
    }
    if let Err(why) = write_text(path, &params.to_text()) {
        // 새로 쓰지 못했으면 옛 파일을 제자리로 돌려놓는다.
        if let Some(to) = &kept {
            let _ = std::fs::rename(to, path);
        }
        return Err(why);
    }
    Ok(kept)
}

fn write_template_to(path: &Path) -> Result<(), String> {
    write_text(path, &CuRoiParams::template())
}

/// 새 파일을 만들어 쓴다(이미 있으면 오류).
fn write_text(path: &Path, text: &str) -> Result<(), String> {
    let mut file = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(path)
        .map_err(|e| {
            if e.kind() == std::io::ErrorKind::AlreadyExists {
                format!(
                    "이미 있는 파일은 덮어쓰지 않습니다: {}. 지우거나 이름을 바꾼 뒤 다시 해 주세요.",
                    path.display()
                )
            } else {
                format!("{}을 만들지 못했습니다: {e}", path.display())
            }
        })?;
    // 메모장이 UTF-8로 알아보게 BOM을 앞에 둔다. 줄 끝은 Windows 꼴로 쓴다.
    let text = format!("\u{feff}{}", text.replace('\n', "\r\n"));
    file.write_all(text.as_bytes())
        .map_err(|e| format!("{}에 쓰지 못했습니다: {e}", path.display()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn template_file_reads_back_and_is_never_overwritten() {
        let dir = std::env::temp_dir().join(format!("pg_app_roi_{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join(FILE_NAME);
        assert_eq!(read(&path), Ok(CuRoiParams::default()), "없으면 기본값");
        write_template_to(&path).unwrap();
        assert_eq!(read(&path), Ok(CuRoiParams::default()));
        assert!(write_template_to(&path).is_err());
        // 저장하면 옛 파일은 이름을 바꿔 남고, 새 값이 읽힌다.
        let p = CuRoiParams {
            inset_px: 1.0,
            ..CuRoiParams::default()
        };
        let kept = save(&path, &p).unwrap().expect("옛 파일");
        assert_eq!(read(&kept), Ok(CuRoiParams::default()));
        assert_eq!(read(&path), Ok(p.clone()));
        let again = save(&path, &p).unwrap().expect("옛 파일");
        assert_ne!(kept, again);
        std::fs::write(&path, "inset_px = 세").unwrap();
        assert!(read(&path).unwrap_err().contains("1번째 줄"));
        std::fs::write(&path, [0xc0, 0xaf, 0xff]).unwrap();
        assert!(read(&path).unwrap_err().contains("UTF-8"));
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
