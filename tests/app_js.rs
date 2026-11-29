//! 화면 스크립트(src/app.js)의 순수 함수를 node로 점검한다(`tests/app_pure.js`).
//!
//! node는 이 프로그램의 실행 조건이 아니므로, 이 PC에 node가 없으면 알리고 건너뛴다.

use std::path::Path;
use std::process::Command;

#[test]
fn app_js_pure_functions() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let script = root.join("tests").join("app_pure.js");
    let app = root.join("src").join("app.js");
    let output = match Command::new("node").arg(&script).arg(&app).output() {
        Ok(o) => o,
        Err(e) => {
            println!("node를 찾지 못해 app.js 점검을 건너뜁니다: {e}");
            return;
        }
    };
    let stdout = String::from_utf8_lossy(&output.stdout);
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        output.status.success(),
        "app.js 순수 함수 시험 실패\n{stdout}\n{stderr}"
    );
    assert!(stdout.contains("통과"), "{stdout}\n{stderr}");
}
