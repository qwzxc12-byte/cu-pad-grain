//! 개발용: TIFF 파일 하나를 읽어 입력 단계의 판단을 JSON으로 찍는다.
//!
//! 쓰는 법: `cargo run -p pg_input --example inspect_input -- <파일.tif> [<파일.tif> ...]`

use pg_base::Obj;
use pg_input::{LoadOptions, Overrides, Rules, decide, load};

fn main() {
    let paths: Vec<String> = std::env::args().skip(1).collect();
    if paths.is_empty() {
        eprintln!("쓰는 법: inspect_input <파일.tif> [<파일.tif> ...]");
        std::process::exit(2);
    }
    for path in paths {
        let bytes = match std::fs::read(&path) {
            Ok(b) => b,
            Err(e) => {
                eprintln!("{path}: 파일을 읽지 못했습니다: {e}");
                continue;
            }
        };
        match load(&bytes, &path, &LoadOptions::default()) {
            Ok(image) => {
                let decision = decide(&image.meta, &Overrides::default(), &Rules::default());
                let out = Obj::new()
                    .put("image", image.to_json())
                    .put("decision", decision.to_json())
                    .build();
                println!("{}", out.to_json_pretty());
            }
            Err(e) => println!("{path}: {}", e.message()),
        }
    }
}
