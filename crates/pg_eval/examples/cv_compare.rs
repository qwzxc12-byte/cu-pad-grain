//! OpenCV 대조용 작은 실행 예제: PGM(P5) 영상 하나에 잡음 제거·CLAHE·Canny 가운데 하나를 적용해 PGM으로 쓴다.
//!
//! `tools/judge_cv_compare.py`가 새 무작위 영상을 만들어 이 예제와 python cv2의 출력을 화소 단위로 견준다.
//!
//! 실행:
//! - `cv_compare nlm   in.pgm out.pgm <h> <template> <search> <threads>`
//! - `cv_compare clahe in.pgm out.pgm <clip> <tiles_x> <tiles_y>`
//! - `cv_compare canny in.pgm out.pgm <low> <high> <l2: 0|1>` (출력은 경계 255, 나머지 0)

use pg_eval::grain_eval::parse_pgm;
use pg_img::Gray8;

fn pgm_bytes(g: &Gray8) -> Vec<u8> {
    let mut out = format!("P5\n{} {}\n255\n", g.w, g.h).into_bytes();
    out.extend_from_slice(&g.data);
    out
}

fn num<T: std::str::FromStr>(args: &[String], i: usize, name: &str) -> Result<T, String> {
    args.get(i)
        .ok_or_else(|| format!("인자가 모자란다: {name}"))?
        .parse()
        .map_err(|_| format!("{name} 값을 읽지 못했다"))
}

fn run(args: &[String]) -> Result<(), String> {
    let op = args.first().ok_or("연산 이름(nlm, clahe, canny)이 없다")?;
    let input: String = num(args, 1, "입력 파일")?;
    let output: String = num(args, 2, "출력 파일")?;
    let bytes = std::fs::read(&input).map_err(|e| format!("입력 파일을 읽지 못했다: {e}"))?;
    let src = parse_pgm(&bytes)?;
    let out = match op.as_str() {
        "nlm" => {
            let h: f32 = num(args, 3, "h")?;
            let t: u32 = num(args, 4, "template")?;
            let s: u32 = num(args, 5, "search")?;
            let th: usize = num(args, 6, "threads")?;
            pg_filter::nl_means(&src, h, t, s, th).map_err(|e| format!("잡음 제거 실패: {e}"))?
        }
        "clahe" => {
            let clip: f64 = num(args, 3, "clip")?;
            let tx: u32 = num(args, 4, "tiles_x")?;
            let ty: u32 = num(args, 5, "tiles_y")?;
            pg_edge::clahe(&src, clip, tx, ty).map_err(|e| format!("CLAHE 실패: {e}"))?
        }
        "canny" => {
            let low: f64 = num(args, 3, "low")?;
            let high: f64 = num(args, 4, "high")?;
            let l2: u32 = num(args, 5, "l2")?;
            let m =
                pg_edge::canny(&src, low, high, l2 != 0).map_err(|e| format!("Canny 실패: {e}"))?;
            let data = m
                .data
                .iter()
                .map(|&v| if v != 0 { 255 } else { 0 })
                .collect();
            Gray8::from_vec(m.w, m.h, data).map_err(|_| "출력 크기가 맞지 않는다".to_string())?
        }
        other => return Err(format!("모르는 연산: {other}")),
    };
    std::fs::write(&output, pgm_bytes(&out)).map_err(|e| format!("출력 파일을 쓰지 못했다: {e}"))
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if let Err(e) = run(&args) {
        eprintln!("오류: {e}");
        std::process::exit(2);
    }
}
