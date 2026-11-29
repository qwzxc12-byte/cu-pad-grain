//! 확인용 예제 Excel 파일을 만든다. `tools/check_xlsx.py`가 이 파일을 openpyxl로 읽어 대조한다.
//!
//! 쓰는 법: `cargo run -p pg_xlsx --example sample -- <출력.xlsx> [--rows N]`
//!
//! - `--rows N`: '큰 표' 시트의 자료 행 수(기본 2000). 내용을 바꾸면 `tools/check_xlsx.py`의 기대값도 함께 바꾼다.

use std::process::ExitCode;

use pg_xlsx::{Cell, NumFmt, Workbook, XlsxError};

/// '특수 문자 & 숫자' 시트의 B열 값. A열에는 순번 이름을 적는다.
fn special_cells() -> Vec<(&'static str, Cell)> {
    let long_ga = "가".repeat(32_767);
    let long_emoji = format!("{}😀", "a".repeat(32_765));
    vec![
        ("수식처럼 보이는 글 =", Cell::text("=SUM(A1:A2)")),
        ("수식처럼 보이는 글 +", Cell::text("+1")),
        ("수식처럼 보이는 글 -", Cell::text("-1")),
        ("수식처럼 보이는 글 @", Cell::text("@SUM(1)")),
        ("앞뒤 공백", Cell::text("  앞뒤 공백  ")),
        ("탭으로 시작", Cell::text("\t탭으로 시작")),
        ("줄바꿈", Cell::text("줄\n바꿈").wrap()),
        ("CR LF", Cell::text("CR\r\nLF")),
        ("제어 문자", Cell::text("제어\u{1}\u{8}\u{B}\u{1F}문자")),
        ("_x 꼴 그대로", Cell::text("_x0041_ 그대로")),
        ("_x005F_ 그대로", Cell::text("_x005F_")),
        ("이모지", Cell::text("😀👍🏽 이모지")),
        ("XML 특수 글자", Cell::text("<b>&amp;\"'</b> ]]>")),
        ("U+FFFE", Cell::text("\u{FFFE}")),
        ("32767자 한글", Cell::text(long_ga)),
        ("32767자 이모지 포함", Cell::text(long_emoji)),
        ("0.1", Cell::number(0.1)),
        ("1/3", Cell::number(1.0 / 3.0)),
        ("1e300", Cell::number(1e300)),
        ("-1e-300", Cell::number(-1e-300)),
        ("f64 최대", Cell::number(f64::MAX)),
        ("f64 최소 정규", Cell::number(f64::MIN_POSITIVE)),
        ("-0", Cell::number(-0.0)),
        ("큰 수", Cell::number(123_456_789_012_345.0)),
        ("2^53", Cell::int(9_007_199_254_740_992)),
        ("음의 정수", Cell::int(-42)),
        ("Fixed(0)", Cell::number(2.5).fmt(NumFmt::Fixed(0))),
        ("Fixed(2)", Cell::number(2.5).fmt(NumFmt::Fixed(2))),
        ("Fixed(5)", Cell::number(2.5).fmt(NumFmt::Fixed(5))),
        ("Fixed(31)", Cell::number(2.5).fmt(NumFmt::Fixed(31))),
        ("Percent(0)", Cell::number(0.125).fmt(NumFmt::Percent(0))),
        ("Percent(2)", Cell::number(0.125).fmt(NumFmt::Percent(2))),
        ("Thousands", Cell::number(-1234567.0).fmt(NumFmt::Thousands)),
        ("거짓", Cell::boolean(false)),
        ("꾸밈만 있는 빈 칸", Cell::empty().warn()),
        (
            "굵게+오른쪽+줄바꿈",
            Cell::text("모두").bold().align_right().wrap(),
        ),
        ("머리글+주의", Cell::text("주황 배경").header().warn()),
    ]
}

fn build(big_rows: u32) -> Result<Workbook, XlsxError> {
    let mut wb = Workbook::new();
    wb.set_properties("Cu pad grain size 예제", "pg_xlsx 예제");
    wb.set_created("2026-11-27T09:30:00Z")?;

    // 1. 조건 요약: 병합 제목, 머리글, 고정 행, 자동 필터, 열 폭, 여러 표시 형식
    let i = wb.add_sheet("조건 요약")?;
    let s = wb.sheet_mut(i).ok_or(XlsxError::NoSheets)?;
    for (col, w) in [(0, 18.0), (1, 8.0), (2, 14.0), (3, 12.0), (4, 30.0)] {
        s.set_col_width(col, w);
    }
    s.set(
        0,
        0,
        Cell::text("Cu pad grain size 비교 (합성 예제)").bold(),
    );
    s.merge(0, 0, 0, 4);
    s.set_row_cells(
        1,
        ["조건", "die 수", "평균 절편 (µm)", "기준 대비", "판정"]
            .map(|h| Cell::text(h).header())
            .to_vec(),
    );
    // (조건, die 수, 평균 절편, 기준 대비, 판정). 값이 없으면 None.
    type Row<'a> = (&'a str, i64, Option<f64>, Option<f64>, &'a str);
    let rows: [Row; 4] = [
        ("기준 (A)", 12, Some(1.23456), Some(0.0), "기준"),
        ("B: 어닐 300°C", 10, Some(1.5), Some(0.2150449), "커짐"),
        ("C: 어닐 350°C", 8, Some(1.75), Some(0.4175), "커짐"),
        ("D", 0, None, None, "die 없음"),
    ];
    for (name, dies, mean, diff, verdict) in rows {
        let mean = match mean {
            Some(v) => Cell::number(v).fmt(NumFmt::Fixed(3)),
            None => Cell::text("미산출").warn(),
        };
        let diff = match diff {
            Some(v) => Cell::number(v).fmt(NumFmt::Percent(1)),
            None => Cell::empty(),
        };
        let verdict = if dies == 0 {
            Cell::text(verdict).warn()
        } else {
            Cell::text(verdict).wrap()
        };
        s.append_row(vec![Cell::text(name), Cell::int(dies), mean, diff, verdict]);
    }
    s.freeze_rows(2);
    s.autofilter(1, 0, 5, 4);
    s.set(6, 0, Cell::text("주: 줄바꿈이\n있는 메모").wrap());
    s.merge(6, 0, 6, 4);
    s.set(7, 2, Cell::number(1_234_567.891).fmt(NumFmt::Thousands));
    s.set(7, 3, Cell::text("오른쪽").align_right());
    s.set(7, 4, Cell::boolean(true));

    // 2. 특수 문자 & 숫자
    let i = wb.add_sheet("특수 문자 & 숫자")?;
    let s = wb.sheet_mut(i).ok_or(XlsxError::NoSheets)?;
    s.set_col_width(0, 24.0);
    s.set_col_width(1, 40.0);
    s.append_row(vec![Cell::text("항목").header(), Cell::text("값").header()]);
    for (label, cell) in special_cells() {
        s.append_row(vec![Cell::text(label), cell]);
    }

    // 3. 큰 표: 머리글 + big_rows행 x 10열
    let i = wb.add_sheet("큰 표")?;
    let s = wb.sheet_mut(i).ok_or(XlsxError::NoSheets)?;
    let mut header = vec![Cell::text("번호").header()];
    for c in 1..10 {
        header.push(Cell::text(format!("값{c}")).header());
    }
    s.append_row(header);
    s.freeze_rows(1);
    for r in 1..=big_rows {
        let mut cells = Vec::with_capacity(10);
        cells.push(Cell::int(i64::from(r)));
        for c in 1..10u32 {
            if c == 9 && r % 7 == 0 {
                cells.push(Cell::text(format!("t{r}")));
            } else {
                let v = f64::from(r) * 10.0 + f64::from(c);
                cells.push(Cell::number(v / 8.0).fmt(NumFmt::Fixed(3)));
            }
        }
        s.append_row(cells);
    }
    s.autofilter(0, 0, big_rows, 9);

    // 4. 빈 시트
    wb.add_sheet("빈 시트")?;
    Ok(wb)
}

/// 행 하나를 A열부터 채우는 작은 도우미(예제 안에서만 쓴다).
trait SetRow {
    fn set_row_cells(&mut self, row: u32, cells: Vec<Cell>);
}

impl SetRow for pg_xlsx::Sheet {
    fn set_row_cells(&mut self, row: u32, cells: Vec<Cell>) {
        for (col, cell) in (0u32..).zip(cells) {
            self.set(row, col, cell);
        }
    }
}

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let mut out = None;
    let mut rows = 2000u32;
    let mut it = args.iter();
    while let Some(a) = it.next() {
        if a == "--rows" {
            match it.next().and_then(|v| v.parse::<u32>().ok()) {
                Some(n) if n < pg_xlsx::MAX_ROWS => rows = n,
                _ => {
                    eprintln!("--rows 뒤에는 0~1048575 사이의 정수를 주세요.");
                    return ExitCode::from(2);
                }
            }
        } else {
            out = Some(a.clone());
        }
    }
    let Some(out) = out else {
        eprintln!("쓰는 법: sample <출력.xlsx> [--rows N]");
        return ExitCode::from(2);
    };
    let bytes = match build(rows).and_then(|wb| wb.to_bytes()) {
        Ok(b) => b,
        Err(e) => {
            eprintln!("예제 파일을 만들지 못했습니다: {e}");
            return ExitCode::from(1);
        }
    };
    if let Err(e) = std::fs::write(&out, &bytes) {
        eprintln!("'{out}'에 쓰지 못했습니다: {e}");
        return ExitCode::from(1);
    }
    println!("{out}: {} 바이트", bytes.len());
    ExitCode::SUCCESS
}
