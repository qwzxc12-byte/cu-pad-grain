//! 큰 시트의 시간과 크기를 잰다(개발용).
//!
//! 쓰는 법: `cargo run --release -p pg_xlsx --example bench -- [행 수] [출력.xlsx]`
//! 기본은 100000행 x 10열(숫자 8열 + 문자열 2열)이다.

use std::time::Instant;

use pg_xlsx::{Cell, NumFmt, Workbook};

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let rows: u32 = args.first().and_then(|s| s.parse().ok()).unwrap_or(100_000);
    let out = args.get(1);

    let t0 = Instant::now();
    let mut wb = Workbook::new();
    let i = match wb.add_sheet("grain별 ECD") {
        Ok(i) => i,
        Err(e) => {
            eprintln!("{e}");
            return;
        }
    };
    if let Some(s) = wb.sheet_mut(i) {
        let mut header = Vec::new();
        for c in 0..10 {
            header.push(Cell::text(format!("열 {c}")).header());
        }
        s.append_row(header);
        s.freeze_rows(1);
        for r in 0..rows {
            let mut cells = Vec::with_capacity(10);
            cells.push(Cell::text(format!("조건 {}", r % 13)));
            cells.push(Cell::text(format!("die_{:05}.tif", r / 50)));
            for c in 0..8u32 {
                let v = f64::from(r) * 0.001_37 + f64::from(c) / 3.0;
                cells.push(Cell::number(v).fmt(NumFmt::Fixed(3)));
            }
            s.append_row(cells);
        }
        s.autofilter(0, 0, rows, 9);
    }
    let t1 = Instant::now();
    let bytes = match wb.to_bytes() {
        Ok(b) => b,
        Err(e) => {
            eprintln!("{e}");
            return;
        }
    };
    let t2 = Instant::now();
    println!(
        "{rows}행 x 10열: 칸 채우기 {:.3}초, to_bytes {:.3}초, 파일 {} 바이트",
        (t1 - t0).as_secs_f64(),
        (t2 - t1).as_secs_f64(),
        bytes.len()
    );
    if let Some(path) = out
        && let Err(e) = std::fs::write(path, &bytes)
    {
        eprintln!("'{path}'에 쓰지 못했습니다: {e}");
    }
}
